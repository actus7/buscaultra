//! Restart Manager: quem está com o arquivo aberto, sem varredura e sem administrador
//! (só enxerga os processos que o usuário pode consultar).

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::core::{PCWSTR, PWSTR};

use super::{Detection, Holder};
use crate::error::SysError;

/// Pasta com mais arquivos que isto é cortada: o Restart Manager fica lento.
const MAX_FILES: usize = 5_000;
/// Arquivos por registro (uma chamada por lote).
const REGISTER_BATCH: usize = 500;
/// Tentativas de `RmGetList` quando a lista cresce entre duas chamadas.
const LIST_ATTEMPTS: usize = 5;

#[derive(Debug, Default)]
pub struct Found {
    pub holders: Vec<Holder>,
    /// Arquivos que o Restart Manager recusou (em geral DLL de processo protegido).
    pub unchecked: usize,
    pub truncated: bool,
}

/// Por que uma consulta falhou: a sessão não abriu (erro do sistema) ou o conjunto de arquivos
/// foi recusado (vale dividir e tentar de novo).
enum Failure {
    Session(WIN32_ERROR),
    Files,
}

/// Quem usa `path` (arquivo, ou tudo dentro da pasta até o limite).
pub fn holders(path: &Path) -> Result<Found, SysError> {
    if !path.exists() {
        return Err(SysError::NotFound);
    }
    let (files, truncated) = collect(path);
    let wides: Vec<Vec<u16>> = files.iter().map(|f| wide(&f.to_string_lossy())).collect();
    let mut infos = Vec::new();
    let mut unchecked = 0;
    query_split(&wides, &mut infos, &mut unchecked)?;
    let mut holders: Vec<Holder> = infos.iter().map(holder_of).collect();
    holders.sort_by_key(|h| (h.pid, h.birth));
    holders.dedup_by_key(|h| (h.pid, h.birth));
    Ok(Found {
        holders,
        unchecked,
        truncated,
    })
}

/// Arquivos de `path` (sem seguir links). `(arquivos, cortado)`.
fn collect(path: &Path) -> (Vec<PathBuf>, bool) {
    if !path.is_dir() {
        return (vec![path.to_path_buf()], false);
    }
    let mut files = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            } else {
                files.push(entry.path());
                if files.len() >= MAX_FILES {
                    return (files, true);
                }
            }
        }
    }
    (files, false)
}

/// Consulta `files`. Se o conjunto for recusado (um arquivo em uso por processo que o Restart
/// Manager não inspeciona), divide ao meio: um arquivo ruim não esconde os outros. Arquivo único
/// recusado conta em `unchecked`. Falha ao abrir a sessão é erro de verdade.
fn query_split(
    files: &[Vec<u16>],
    out: &mut Vec<RM_PROCESS_INFO>,
    unchecked: &mut usize,
) -> Result<(), SysError> {
    if files.is_empty() {
        return Ok(());
    }
    match query(files) {
        Ok(infos) => {
            out.extend(infos);
            Ok(())
        }
        Err(Failure::Session(code)) => Err(SysError::from_win32("RmStartSession", code.0)),
        Err(Failure::Files) if files.len() == 1 => {
            *unchecked += 1;
            Ok(())
        }
        Err(Failure::Files) => {
            let (a, b) = files.split_at(files.len() / 2);
            query_split(a, out, unchecked)?;
            query_split(b, out, unchecked)
        }
    }
}

/// Uma sessão nova por consulta: o registro de um lote recusado não pode vazar para a próxima.
fn query(files: &[Vec<u16>]) -> Result<Vec<RM_PROCESS_INFO>, Failure> {
    let session = Session::start().map_err(Failure::Session)?;
    for chunk in files.chunks(REGISTER_BATCH) {
        let names: Vec<PCWSTR> = chunk.iter().map(|w| PCWSTR(w.as_ptr())).collect();
        // SAFETY: cada PCWSTR aponta para um vetor de `files`, vivo durante a chamada.
        let r = unsafe { RmRegisterResources(session.0, Some(&names), None, None) };
        if r != ERROR_SUCCESS {
            return Err(Failure::Files);
        }
    }
    let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
    for _ in 0..LIST_ATTEMPTS {
        let (mut needed, mut count, mut reasons) = (0u32, infos.len() as u32, 0u32);
        // SAFETY: `infos` tem `count` elementos inicializados (ou é vazio, com ponteiro nulo).
        let r = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut count,
                (!infos.is_empty()).then_some(infos.as_mut_ptr()),
                &mut reasons,
            )
        };
        if r == ERROR_SUCCESS {
            infos.truncate(count as usize);
            return Ok(infos);
        }
        if r != ERROR_MORE_DATA {
            return Err(Failure::Files);
        }
        // A lista cresce entre as chamadas: sobra espaço.
        // SAFETY: RM_PROCESS_INFO é plain-old-data; zero é um valor válido.
        infos = vec![unsafe { std::mem::zeroed() }; needed as usize + 4];
    }
    Err(Failure::Files)
}

/// Sessão do Restart Manager, encerrada ao sair de escopo.
struct Session(u32);

impl Session {
    fn start() -> Result<Self, WIN32_ERROR> {
        let mut handle = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        // SAFETY: `handle` e `key` são válidos para escrita; a chave tem o tamanho exigido pela API.
        let r = unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) };
        if r == ERROR_SUCCESS {
            Ok(Self(handle))
        } else {
            Err(r)
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: a sessão foi aberta por `start` e é encerrada uma única vez, aqui.
        let _ = unsafe { RmEndSession(self.0) };
    }
}

fn holder_of(info: &RM_PROCESS_INFO) -> Holder {
    let ticks = (u64::from(info.Process.ProcessStartTime.dwHighDateTime) << 32)
        | u64::from(info.Process.ProcessStartTime.dwLowDateTime);
    let name = from_wide(&info.strAppName);
    let service = from_wide(&info.strServiceShortName);
    Holder {
        pid: info.Process.dwProcessId,
        birth: ticks,
        name: if name.is_empty() { service } else { name },
        image_path: None,
        via: Detection::RestartManager,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Texto de um buffer UTF-16 terminado em NUL (ou no fim do buffer).
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_wide_stops_at_nul() {
        assert_eq!(from_wide(&[b'a' as u16, b'b' as u16, 0, b'c' as u16]), "ab");
        assert_eq!(from_wide(&[]), "");
    }

    #[test]
    fn missing_path_is_not_found() {
        let missing = std::env::temp_dir().join("buscaultra-nao-existe-rm-teste");
        assert!(matches!(holders(&missing), Err(SysError::NotFound)));
    }

    #[test]
    fn lists_the_test_process_holding_its_own_temp_file() {
        let path = std::env::temp_dir().join(format!("buscaultra-rm-{}.tmp", std::process::id()));
        let _held = std::fs::File::create(&path).expect("cria o arquivo de teste");
        let found = holders(&path);
        let _ = std::fs::remove_file(&path);
        let found = found.expect("Restart Manager responde");
        assert_eq!(found.unchecked, 0);
        assert!(found.holders.iter().any(|h| h.pid == std::process::id()));
    }
}
