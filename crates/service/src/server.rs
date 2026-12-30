//! Servidor de named pipe. Uma thread por cliente; cada cliente mantém em cache
//! o último resultado para paginação rápida (rolagem da lista).

use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use buscaultra_core::protocol::{
    read_frame, write_frame, Request, Response, SearchParams, SearchResponse, MAX_REQUEST, MAX_ROWS, PROTOCOL_VERSION, pipe_name,
    SEARCH_CANCELLED,
};
use buscaultra_core::search::{self, ContentTerm, ResultId};
use windows_sys::Win32::Foundation::{LocalFree, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};

use crate::log;
use crate::manager::Manager;
use buscaultra_core::pipe::Pipe;
use crate::security::{Caller, ClientIdentity};

#[cfg(all(feature = "test-pipe", not(debug_assertions)))]
compile_error!("a feature test-pipe afrouxa o pipe e não pode ir para release");

const MAX_CLIENTS: usize = 32;
static ACTIVE_CLIENTS: AtomicUsize = AtomicUsize::new(0);

struct ClientSlot;

impl ClientSlot {
    fn acquire() -> Option<Self> {
        // Reserva e desfaz se passou do limite (o excesso dura só este instante).
        if ACTIVE_CLIENTS.fetch_add(1, Ordering::Relaxed) < MAX_CLIENTS {
            Some(Self)
        } else {
            ACTIVE_CLIENTS.fetch_sub(1, Ordering::Relaxed);
            None
        }
    }
}

impl Drop for ClientSlot {
    fn drop(&mut self) {
        ACTIVE_CLIENTS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// DACL: SYSTEM e Administradores total; usuários autenticados leitura/escrita.
fn security_attributes() -> std::io::Result<SECURITY_ATTRIBUTES> {
    // GR | GW sem FILE_CREATE_PIPE_INSTANCE para usuários autenticados.
    // ponytail: build de teste (console sem elevação) precisa criar a instância seguinte do pipe.
    const SDDL: &str = if cfg!(feature = "test-pipe") {
        "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;AU)"
    } else {
        "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019b;;;AU)"
    };
    let sddl: Vec<u16> = SDDL.encode_utf16().chain([0]).collect();
    let mut sd = std::ptr::null_mut();
    // SAFETY: SDDL terminado em zero e ponteiro de saída válido.
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 })
}

pub fn create_pipe(first: bool) -> std::io::Result<Pipe> {
    let sa = security_attributes()?;
    let name: Vec<u16> = pipe_name().encode_utf16().chain([0]).collect();
    let flags = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: nome terminado em zero e descritor válido durante a chamada.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(), flags,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            (MAX_CLIENTS + 2) as u32, 1 << 16, 1 << 16, 0, &sa,
        )
    };
    let error = (handle == INVALID_HANDLE_VALUE).then(std::io::Error::last_os_error);
    unsafe { LocalFree(sa.lpSecurityDescriptor) };
    if let Some(error) = error {
        return Err(error);
    }
    // SAFETY: assumimos a posse do handle recém-criado.
    Pipe::new(unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub fn serve(mgr: Arc<Manager>, mut pipe: Pipe) {
    loop {
        let connected = pipe.connect();
        // Mantém o nome reservado enquanto prepara a próxima instância.
        let next = loop {
            match create_pipe(false) {
                Ok(next) => break next,
                Err(e) => {
                    log(&format!("Não foi possível preparar o pipe: {e}"));
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        };
        let client = std::mem::replace(&mut pipe, next);
        if connected.is_err() {
            continue;
        }
        let Some(slot) = ClientSlot::acquire() else {
            // Recusa com motivo antes de fechar, para o cliente não ficar esperando.
            let mut client = client;
            let _ = write_frame(&mut client, &Response::Error { message: "Serviço ocupado; tente de novo.".into() });
            continue;
        };
        let mgr = mgr.clone();
        if let Err(e) = std::thread::Builder::new().spawn(move || {
            let _slot = slot;
            handle_client(mgr, client);
        }) {
            log(&format!("Não foi possível atender um cliente: {e}"));
        }
    }
}

struct Cached {
    params: SearchParams,
    ids: Vec<ResultId>,
    highlights: Vec<String>,
    elapsed_ms: f64,
    generation: u64,
    snapshot: String,
}

/// Ociosidade máxima de um cliente antes de liberar a vaga (evita segurar slots à toa).
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

fn handle_client(mgr: Arc<Manager>, mut pipe: Pipe) {
    let raw = pipe.raw() as isize;
    let caller = Caller::new(raw);
    let mut cache: Option<Cached> = None;
    loop {
        pipe.set_timeout(IDLE_TIMEOUT);
        let req: Request = match read_frame(&mut pipe, MAX_REQUEST) {
            Ok(r) => r,
            Err(_) => return,
        };
        let resp = match req {
            Request::Hello { .. } => Response::Hello { proto: PROTOCOL_VERSION, version: env!("CARGO_PKG_VERSION").into() },
            Request::SetConfig { .. } | Request::Rescan if caller.authorize().is_err() => Response::Error {
                message: "Esta operação exige administrador ou a conta autorizada na instalação.".into(),
            },
            Request::Search(p) => search(&mgr, raw, p, &mut cache),
            Request::Cancel { key } => {
                cancel(key);
                Response::Ok
            }
            Request::Status => Response::Status(mgr.status(caller.authorize().is_ok())),
            Request::Space { path, budget } => match crate::space::space(&mgr.index, &path, budget) {
                Ok(s) => Response::Space(s),
                Err(message) => Response::Error { message },
            },
            Request::GetConfig => Response::Config { config: mgr.config() },
            Request::SetConfig { config } => match mgr.set_config(config) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: format!("Não foi possível salvar a configuração: {e}") },
            },
            Request::Rescan => {
                mgr.request_rescan();
                Response::Ok
            }
            req @ (Request::AccessPolicyGet
            | Request::AccessPolicySet { .. }
            | Request::AccessOpen { .. }
            | Request::AccessWait { .. }
            | Request::AccessList
            | Request::AccessDecide { .. }
            | Request::AccessRecord { .. }
            | Request::AccessLog { .. }) => crate::agent_access::handle(&caller, req),
            other => crate::ops::handle(&caller, other),
        };
        pipe.set_timeout(Duration::from_secs(30));
        if write_frame(&mut pipe, &resp).is_err() {
            return;
        }
    }
}

fn same_query(a: &SearchParams, b: &SearchParams) -> bool {
    a.query == b.query && a.filter_query == b.filter_query && a.options == b.options && a.sort == b.sort && a.descending == b.descending && a.then_by == b.then_by
}

/// Buscas canceláveis em andamento: a mais recente de cada `cancel_key`.
static CANCELS: Mutex<Vec<(u64, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

/// Registra uma busca; com chave, substitui a anterior da mesma chave.
fn begin_cancellable(key: Option<u64>) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(key) = key {
        let mut all = CANCELS.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|(k, _)| *k != key);
        all.push((key, stop.clone()));
    }
    stop
}

/// Tira o registro, se ainda for desta busca.
fn end_cancellable(key: Option<u64>, stop: &Arc<AtomicBool>) {
    if key.is_some() {
        CANCELS.lock().unwrap_or_else(|p| p.into_inner()).retain(|(_, s)| !Arc::ptr_eq(s, stop));
    }
}

fn cancel(key: u64) {
    for (_, stop) in CANCELS.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|(k, _)| *k == key) {
        stop.store(true, Ordering::Relaxed);
    }
}

fn run(mgr: &Manager, raw: isize, p: &SearchParams) -> Result<Cached, String> {
    static NEXT_SNAPSHOT: AtomicU64 = AtomicU64::new(0);
    let stop = begin_cancellable(p.cancel_key);
    let content = |terms: &[ContentTerm], items: Vec<(ResultId, String)>| content_as_client(raw, terms, items, &stop);
    let out = search::execute_with_filter(&mgr.index, &p.query, p.filter_query.as_deref(), &p.options, &p.sort_keys(), &content);
    end_cancellable(p.cancel_key, &stop);
    if stop.load(Ordering::Relaxed) {
        return Err(SEARCH_CANCELLED.into());
    }
    let out = out.map_err(|e| e.to_string())?;
    Ok(Cached {
        params: p.clone(),
        ids: out.ids,
        highlights: out.highlights,
        elapsed_ms: out.elapsed_ms,
        generation: out.generation,
        snapshot: format!("{}-{}", std::process::id(), NEXT_SNAPSHOT.fetch_add(1, Ordering::Relaxed)),
    })
}

fn search(mgr: &Manager, raw: isize, p: SearchParams, cache: &mut Option<Cached>) -> Response {
    // Com snapshot, as páginas seguintes vêm do mesmo resultado mesmo que o
    // índice tenha mudado: com a indexação em paralelo a geração muda o tempo
    // todo, e exigir a mesma geração deixava a lista em branco ao rolar. A
    // interface refaz a busca sozinha quando a geração muda.
    let reuse = cache.as_ref().is_some_and(|c| {
        same_query(&c.params, &p)
            && match &p.snapshot {
                Some(snapshot) => &c.snapshot == snapshot,
                None => p.offset > 0 && c.generation == mgr.index.generation(),
            }
    });
    if reuse {
        if let Some(response) = cache.as_ref().and_then(|c| search_page(mgr, &p, c)) {
            return response;
        }
    }
    if p.snapshot.is_some() {
        return Response::Error { message: "search_snapshot_expired".into() };
    }
    *cache = None;
    for _ in 0..2 {
        let result = match run(mgr, raw, &p) {
            Ok(result) => result,
            Err(message) => return Response::Error { message },
        };
        if let Some(response) = search_page(mgr, &p, &result) {
            *cache = Some(result);
            return response;
        }
    }
    Response::Error { message: "search_index_changed".into() }
}

fn search_page(mgr: &Manager, p: &SearchParams, c: &Cached) -> Option<Response> {
    let start = p.offset.min(c.ids.len());
    let end = (start + p.count.min(MAX_ROWS)).min(c.ids.len());
    let rows = search::rows(&mgr.index, &c.ids[start..end]);
    // ponytail: o id é a posição no MFT. Item apagado → a página falha e a busca
    // é refeita; se outro arquivo reaproveitar o registro, a linha mostra o novo
    // (visível, e é nele que as ações agem). Guardar o ctime por id se isso
    // aparecer na prática.
    if rows.len() != end - start && !p.skip_missing {
        return None;
    }
    Some(Response::Search(SearchResponse {
        total: c.ids.len(),
        offset: start,
        rows,
        highlights: c.highlights.clone(),
        elapsed_ms: c.elapsed_ms,
        generation: c.generation,
        snapshot: c.snapshot.clone(),
    }))
}

/// Busca por conteúdo lendo os arquivos COM AS PERMISSÕES DO CLIENTE
/// (personificação do pipe): o serviço roda como SYSTEM e não pode vazar
/// conteúdo de arquivos que o usuário não conseguiria abrir.
/// `stop`: cancelada (pedido do cliente); devolve o que já achou.
fn content_as_client(raw: isize, terms: &[ContentTerm], items: Vec<(ResultId, String)>, stop: &AtomicBool) -> Vec<(ResultId, String)> {
    static CONTENT_JOB: Mutex<()> = Mutex::new(());
    let _job = CONTENT_JOB.lock().unwrap_or_else(|p| p.into_inner());
    // Pode ter sido cancelada enquanto esperava a vez.
    if stop.load(Ordering::Relaxed) {
        return Vec::new();
    }
    // Leitura é E/S: até 8 threads, nunca mais que os núcleos.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8).min(items.len()).max(1);
    // Fila dinâmica: cada thread pega o próximo arquivo livre, então um arquivo
    // lento não deixa as outras paradas, e a leitura segue a ordem da MFT.
    let next = AtomicUsize::new(0);
    let scan = || {
        let Some(_identity) = ClientIdentity::impersonate(raw) else { return Vec::new() };
        let mut found = Vec::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                return found;
            }
            let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) else { return found };
            if search::file_contains(&item.1, terms) {
                found.push(item.clone());
            }
        }
    };
    let mut found = std::thread::scope(|s| {
        let handles: Vec<_> = (1..threads).filter_map(|_| std::thread::Builder::new().spawn_scoped(s, scan).ok()).collect();
        let mut found = scan();
        for handle in handles {
            found.extend(handle.join().unwrap_or_default());
        }
        found
    });
    // Ordem estável (a das threads varia).
    found.sort_unstable_by_key(|(id, _)| *id);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::RwLock;
    use crate::security::current_identity_is_admin;
    use buscaultra_core::index::{Method, Volume};
    use buscaultra_core::protocol::MAX_RESPONSE;
    use windows_sys::Win32::Storage::FileSystem::{FILE_APPEND_DATA, FILE_GENERIC_READ, FILE_GENERIC_WRITE, SECURITY_IMPERSONATION};

    #[test]
    fn windows_pipe_enforces_permissions_and_snapshots() {
        let name = format!(r"\\.\pipe\buscaultra-test-{}", std::process::id());
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let attrs = security_attributes().unwrap();
        let raw = unsafe {
            CreateNamedPipeW(wide.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS, 1, 4096, 4096, 0, &attrs)
        };
        unsafe { LocalFree(attrs.lpSecurityDescriptor) };
        assert_ne!(raw, INVALID_HANDLE_VALUE, "{}", std::io::Error::last_os_error());
        let mut server = Pipe::new(unsafe { OwnedHandle::from_raw_handle(raw) }).unwrap();
        let mut client = std::fs::OpenOptions::new()
            .access_mode((FILE_GENERIC_READ | FILE_GENERIC_WRITE) & !FILE_APPEND_DATA)
            .security_qos_flags(SECURITY_IMPERSONATION)
            .open(name).unwrap();
        server.connect().unwrap();
        server.set_timeout(Duration::from_millis(35));
        assert_eq!(server.read(&mut [0]).unwrap_err().kind(), std::io::ErrorKind::TimedOut);

        let manager = Manager::with_config(Default::default(), false);
        let mut volume = Volume::new("C:", Method::Walk, 0);
        volume.set(1, 0, "a.txt", 0);
        volume.set(2, 0, "b.txt", 0);
        let volume = Arc::new(RwLock::new(volume));
        manager.index.put_volume(volume.clone());
        let worker_manager = manager.clone();
        let worker = std::thread::spawn(move || handle_client(worker_manager, server));
        let call = |client: &mut File, request: Request| -> Response {
            write_frame(client, &request).unwrap();
            read_frame(client, MAX_RESPONSE).unwrap()
        };
        let admin = crate::security::decide(current_identity_is_admin(), crate::security::current_sid().as_deref(), crate::owner::read().as_deref());
        assert!(matches!(call(&mut client, Request::Status), Response::Status(s) if s.total == 2));
        assert!(matches!(call(&mut client, Request::Hello { proto: 0 }), Response::Hello { proto, .. } if proto == PROTOCOL_VERSION));
        assert_eq!(matches!(call(&mut client, Request::Rescan), Response::Ok), admin);
        if !admin {
            assert!(matches!(call(&mut client, Request::SetConfig { config: Default::default() }), Response::Error { .. }));
        }
        let mut params = SearchParams {
            query: String::new(), filter_query: None, options: Default::default(), sort: Default::default(), descending: false, then_by: Vec::new(),
            offset: 0, count: 1, snapshot: None, cancel_key: None, skip_missing: false,
        };
        let Response::Search(first) = call(&mut client, Request::Search(params.clone())) else { panic!("primeira página ausente") };
        assert_eq!(first.rows[0].name, "a.txt");
        params.snapshot = Some(first.snapshot);
        assert!(matches!(call(&mut client, Request::Search(params.clone())), Response::Search(s) if s.rows[0].name == "a.txt"));
        params.offset = 1;
        assert!(matches!(call(&mut client, Request::Search(params.clone())), Response::Search(s) if s.rows[0].name == "b.txt"));
        // O índice mudar (indexação em paralelo) não invalida o snapshot...
        manager.index.bump();
        assert!(matches!(call(&mut client, Request::Search(params.clone())), Response::Search(s) if s.rows[0].name == "b.txt"));
        // ...mas um item da página ter sumido, sim.
        volume.write().unwrap().remove(2);
        manager.index.bump();
        assert!(matches!(call(&mut client, Request::Search(params.clone())), Response::Error { message } if message == "search_snapshot_expired"));
        // Numa listagem longa, o item que sumiu é pulado e o resto continua.
        params.skip_missing = true;
        assert!(matches!(call(&mut client, Request::Search(params.clone())), Response::Search(s) if s.rows.is_empty() && s.total == 2));
        params.skip_missing = false;
        params.snapshot = None;
        assert!(matches!(call(&mut client, Request::Search(params)), Response::Search(s) if s.generation == manager.index.generation()));
        drop(client);
        worker.join().unwrap();
    }

    #[test]
    fn cancel_stops_only_the_latest_search_of_that_key() {
        let old = begin_cancellable(Some(7));
        let new = begin_cancellable(Some(7));
        let other = begin_cancellable(Some(8));
        let anonymous = begin_cancellable(None);
        cancel(7);
        assert!(!old.load(Ordering::Relaxed), "substituída: já não está registrada");
        assert!(new.load(Ordering::Relaxed));
        assert!(!other.load(Ordering::Relaxed));
        assert!(!anonymous.load(Ordering::Relaxed));
        end_cancellable(Some(7), &new);
        end_cancellable(Some(8), &other);
        assert!(CANCELS.lock().unwrap().iter().all(|(k, _)| *k != 7 && *k != 8));
    }

    #[test]
    fn cancelled_content_scan_reads_nothing() {
        let stop = AtomicBool::new(true);
        let items = vec![(0, r"C:
ao-existe.txt".to_string())];
        assert!(content_as_client(0, &[], items, &stop).is_empty());
    }

    #[test]
    fn oversized_request_is_refused_before_its_body_is_read() {
        // Só o cabeçalho (2 MiB declarados) e nenhum corpo: se o servidor tentasse
        // ler o corpo antes de conferir o limite, veria fim de arquivo.
        let header = ((2u32 << 20).to_le_bytes()).to_vec();
        let err = read_frame::<_, Request>(&mut header.as_slice(), MAX_REQUEST).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn cancel_request_round_trips() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &Request::Cancel { key: 42 }).unwrap();
        assert!(matches!(read_frame(&mut buf.as_slice(), MAX_REQUEST).unwrap(), Request::Cancel { key: 42 }));
    }
}
