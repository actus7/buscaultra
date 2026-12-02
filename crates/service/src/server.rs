//! Servidor de named pipe. Uma thread por cliente; cada cliente mantém em cache
//! o último resultado para paginação rápida (rolagem da lista).

use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::Arc;

use buscaultra_core::protocol::{
    read_frame, write_frame, Request, Response, SearchParams, SearchResponse, MAX_REQUEST, MAX_ROWS, PIPE_NAME,
};
use buscaultra_core::search::{self, ContentTerm, ResultId};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::{RevertToSelf, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::log;
use crate::manager::Manager;

/// Máximo de caminhos devolvidos numa exportação.
const MAX_EXPORT: usize = 2_000_000;

/// DACL: SYSTEM e Administradores total; usuários autenticados leitura/escrita.
fn security_attributes() -> SECURITY_ATTRIBUTES {
    let sddl: Vec<u16> = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)".encode_utf16().chain([0]).collect();
    let mut sd = std::ptr::null_mut();
    // SAFETY: SDDL válido terminado em zero; o descritor é mantido pelo processo inteiro (vazado de propósito).
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()) };
    SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 }
}

pub fn serve(mgr: Arc<Manager>) {
    let mut sa = security_attributes();
    let name: Vec<u16> = PIPE_NAME.encode_utf16().chain([0]).collect();
    let mut first = true;
    loop {
        let flags = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        // SAFETY: nome terminado em zero; `sa` vive durante a chamada.
        let h = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                flags,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                1 << 16,
                1 << 16,
                0,
                &mut sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            log(&format!("CreateNamedPipe falhou: {}", std::io::Error::last_os_error()));
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        first = false;
        // SAFETY: handle de pipe válido recém-criado.
        let connected = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        // SAFETY: assumimos a posse do handle; File o fecha ao sair de escopo.
        let pipe = unsafe { File::from_raw_handle(h as _) };
        if !connected {
            continue;
        }
        let mgr = mgr.clone();
        std::thread::spawn(move || handle_client(mgr, pipe));
    }
}

struct Cached {
    params: SearchParams,
    ids: Vec<ResultId>,
    highlights: Vec<String>,
    elapsed_ms: f64,
    generation: u64,
}

fn handle_client(mgr: Arc<Manager>, mut pipe: File) {
    let raw = pipe.as_raw_handle() as isize;
    let mut cache: Option<Cached> = None;
    loop {
        let req: Request = match read_frame(&mut pipe, MAX_REQUEST) {
            Ok(r) => r,
            Err(_) => return,
        };
        let resp = match req {
            Request::Search(p) => search(&mgr, raw, p, &mut cache),
            Request::Export(p) => export(&mgr, raw, p),
            Request::Status => Response::Status(mgr.status()),
            Request::GetConfig => Response::Config { config: mgr.config() },
            Request::SetConfig { config } => match mgr.set_config(config) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: format!("Não foi possível salvar a configuração: {e}") },
            },
            Request::Rescan => {
                mgr.request_rescan();
                Response::Ok
            }
        };
        if write_frame(&mut pipe, &resp).is_err() {
            return;
        }
    }
}

fn same_query(a: &SearchParams, b: &SearchParams) -> bool {
    a.query == b.query && a.options == b.options && a.sort == b.sort && a.descending == b.descending
}

fn run(mgr: &Manager, raw: isize, p: &SearchParams) -> Result<Cached, String> {
    let content = move |terms: &[ContentTerm], items: Vec<(ResultId, String)>| content_as_client(raw, terms, items);
    let out = search::execute(&mgr.index, &p.query, &p.options, p.sort, p.descending, &content)
        .map_err(|e| e.to_string())?;
    Ok(Cached {
        params: p.clone(),
        ids: out.ids,
        highlights: out.highlights,
        elapsed_ms: out.elapsed_ms,
        generation: mgr.index.generation(),
    })
}

fn search(mgr: &Manager, raw: isize, p: SearchParams, cache: &mut Option<Cached>) -> Response {
    // offset 0 = nova busca (ou atualização); offset > 0 com a mesma consulta = rolagem, usa o cache.
    let reuse = p.offset > 0 && cache.as_ref().is_some_and(|c| same_query(&c.params, &p));
    if !reuse {
        match run(mgr, raw, &p) {
            Ok(c) => *cache = Some(c),
            Err(message) => return Response::Error { message },
        }
    }
    let Some(c) = cache.as_ref() else { return Response::Error { message: "sem resultado".into() } };
    let start = p.offset.min(c.ids.len());
    let end = (start + p.count.min(MAX_ROWS)).min(c.ids.len());
    Response::Search(SearchResponse {
        total: c.ids.len(),
        offset: start,
        rows: search::rows(&mgr.index, &c.ids[start..end]),
        highlights: c.highlights.clone(),
        elapsed_ms: c.elapsed_ms,
        generation: c.generation,
    })
}

fn export(mgr: &Manager, raw: isize, p: SearchParams) -> Response {
    match run(mgr, raw, &p) {
        Ok(c) => {
            let ids = &c.ids[..c.ids.len().min(MAX_EXPORT)];
            let paths = search::rows(&mgr.index, ids).into_iter().map(|r| r.full_path()).collect();
            Response::Export { paths }
        }
        Err(message) => Response::Error { message },
    }
}

/// Busca por conteúdo lendo os arquivos COM AS PERMISSÕES DO CLIENTE
/// (personificação do pipe): o serviço roda como SYSTEM e não pode vazar
/// conteúdo de arquivos que o usuário não conseguiria abrir.
fn content_as_client(raw: isize, terms: &[ContentTerm], items: Vec<(ResultId, String)>) -> Vec<ResultId> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let chunk = items.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    // SAFETY: o handle do pipe continua aberto enquanto a requisição é atendida.
                    if unsafe { ImpersonateNamedPipeClient(raw as _) } == 0 {
                        return Vec::new(); // sem personificação, nega acesso
                    }
                    let found: Vec<ResultId> =
                        part.iter().filter(|(_, p)| search::file_contains(p, terms)).map(|(id, _)| *id).collect();
                    // SAFETY: desfaz a personificação desta thread.
                    unsafe { RevertToSelf() };
                    found
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}
