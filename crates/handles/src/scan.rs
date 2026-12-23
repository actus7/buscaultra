//! Varredura: entre os handles de arquivo de todos os processos, acha os que apontam para o alvo
//! (o arquivo, ou qualquer coisa dentro da pasta). Roda só no helper, que pode ser morto.

use std::collections::BTreeMap;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use buscaultra_sys::filelock::wire::Line;
use windows::Win32::Foundation::{CloseHandle, DUPLICATE_CLOSE_SOURCE, DuplicateHandle, FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileType, GetFinalPathNameByHandleW,
    OPEN_EXISTING,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::ntapi;

/// PID do processo System e o Idle: não têm handles de arquivo úteis.
pub(crate) const SYSTEM_PIDS: [u32; 2] = [0, 4];
/// Prefixo que o Windows põe nos caminhos devolvidos pelas APIs de nome.
const DEVICE_PREFIX: &str = r"\\?\";

/// Varre o sistema atrás de `target`. Cada processo com achados sai como `Line::Hit` assim que é
/// conferido (o que já saiu sobrevive se o helper for morto). No fim sai `Line::Done`.
/// `skip_pid` é ignorado na varredura (o próprio helper). Erro: a tabela não pôde ser lida.
pub fn scan(target: &Path, skip_pid: u32, emit: &mut dyn FnMut(Line)) -> Result<(), String> {
    let canonical = std::fs::canonicalize(target).map_err(|e| format!("caminho inválido: {e}"))?;
    let target_key = comparable(&canonical.to_string_lossy());
    let is_dir = target.is_dir();
    let file_type = file_type_index(target)?;
    let table = ntapi::entries()?;

    let mut by_pid: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for e in &table {
        if e.type_index == file_type {
            by_pid.entry(e.pid as u32).or_default().push(e.handle);
        }
    }

    let mut checked = 0usize;
    let mut denied = 0usize;
    for (pid, handles) in by_pid {
        if SYSTEM_PIDS.contains(&pid) || pid == skip_pid {
            continue;
        }
        let Some(process) = Process::open(pid) else {
            denied += 1;
            continue;
        };
        checked += handles.len();
        let mut count = 0usize;
        let mut first = None;
        for handle in handles {
            let Some(path) = process.file_path(handle) else {
                continue;
            };
            if matches(&comparable(&path), &target_key, is_dir) {
                count += 1;
                first.get_or_insert(path);
            }
        }
        if let (Some(file), Some((birth, image))) = (first, process.identity()) {
            emit(Line::Hit {
                pid,
                birth,
                image,
                file,
                count,
            });
        }
    }
    emit(Line::Done { checked, denied });
    Ok(())
}

/// Índice do tipo "File" na tabela de objetos, achado pelo próprio handle de `target`.
/// Pelo índice só entram handles de arquivo (pipes e consoles têm nomes que podem travar).
pub(crate) fn file_type_index(target: &Path) -> Result<u16, String> {
    let probe = Probe::open(target)?;
    let me = std::process::id() as usize;
    let file_type = ntapi::entries()?
        .iter()
        .find(|e| e.pid == me && e.handle == probe.value())
        .map(|e| e.type_index)
        .ok_or("tipo de handle de arquivo não encontrado")?;
    Ok(file_type)
}

/// Caminho pronto para comparar: sem o prefixo de dispositivo e em minúsculas.
pub(crate) fn comparable(path: &str) -> String {
    path.strip_prefix(DEVICE_PREFIX)
        .unwrap_or(path)
        .to_lowercase()
}

/// `path` é o alvo, ou está dentro dele quando o alvo é pasta. Ambos já em `comparable`.
pub(crate) fn matches(path: &str, target: &str, is_dir: bool) -> bool {
    path == target
        || (is_dir
            && path
                .strip_prefix(target)
                .is_some_and(|rest| rest.starts_with('\\')))
}

/// Handle do Windows fechado ao sair de escopo.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: o handle foi obtido de uma chamada bem-sucedida e é fechado uma única vez, aqui.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Handle do próprio helper para o alvo: serve para achar o índice de tipo "File".
struct Probe(Owned);

impl Probe {
    fn open(target: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` é terminado em NUL e vive durante a chamada.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .map_err(|e| format!("não abriu o alvo: {e}"))?;
        Ok(Self(Owned(handle)))
    }

    fn value(&self) -> usize {
        self.0.0.0.addr()
    }
}

/// Processo com handles duplicados para consulta. `None` quando não pode ser aberto.
pub(crate) struct Process {
    handle: Owned,
}

impl Process {
    pub(crate) fn open(pid: u32) -> Option<Self> {
        // SAFETY: chamada sem ponteiros; o handle devolvido é guardado em `Owned`.
        let handle = unsafe {
            OpenProcess(
                PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        }
        .ok()?;
        Some(Self {
            handle: Owned(handle),
        })
    }

    /// Caminho do arquivo de um handle deste processo. Duplica com acesso zero: só o nome importa.
    pub(crate) fn file_path(&self, value: usize) -> Option<String> {
        let mut dup = HANDLE::default();
        // SAFETY: `dup` recebe o duplicado, fechado pelo `Owned`; `value` é um handle do processo.
        unsafe {
            DuplicateHandle(
                self.handle.0,
                HANDLE(value as *mut _),
                GetCurrentProcess(),
                &mut dup,
                0,
                false,
                Default::default(),
            )
        }
        .ok()?;
        let dup = Owned(dup);
        // Pipes e consoles também são objetos "File", e o nome deles pode bloquear: só discos.
        // SAFETY: `dup` é um handle válido recém-duplicado.
        if unsafe { GetFileType(dup.0) } != FILE_TYPE_DISK {
            return None;
        }
        final_path(dup.0)
    }

    /// Fecha o handle `value` deste processo (DUPLICATE_CLOSE_SOURCE). Devolve se deu certo.
    pub(crate) fn close_source(&self, value: usize) -> bool {
        let mut dup = HANDLE::default();
        // SAFETY: `dup` recebe um duplicado de vida curta, fechado logo abaixo; a origem é fechada
        // pela própria chamada (DUPLICATE_CLOSE_SOURCE), no processo dono do handle.
        let ok = unsafe {
            DuplicateHandle(
                self.handle.0,
                HANDLE(value as *mut _),
                GetCurrentProcess(),
                &mut dup,
                0,
                false,
                DUPLICATE_CLOSE_SOURCE,
            )
        }
        .is_ok();
        if ok {
            // SAFETY: `dup` foi devolvido por DuplicateHandle com sucesso e nunca é usado de novo.
            let _ = unsafe { CloseHandle(dup) };
        }
        ok
    }

    /// Horário de criação (FILETIME) e imagem, que identificam o processo para as ações.
    pub(crate) fn identity(&self) -> Option<(u64, String)> {
        let mut creation = FILETIME::default();
        let (mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: os quatro ponteiros apontam para FILETIME locais; o handle é válido.
        unsafe {
            GetProcessTimes(
                self.handle.0,
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        }
        .ok()?;
        let birth = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        // SAFETY: `buf` tem `size` posições; a API preenche e devolve o tamanho usado.
        unsafe {
            QueryFullProcessImageNameW(
                self.handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
        }
        .ok()?;
        let image = String::from_utf16_lossy(&buf[..size as usize]);
        Some((birth, image))
    }
}

/// Caminho final de um handle de arquivo, sem o prefixo de dispositivo.
fn final_path(handle: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: `buf` tem `buf.len()` posições; a API devolve o tamanho exigido se não couber.
        let n = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, Default::default()) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return Some(String::from_utf16_lossy(&buf[..n]));
        }
        buf.resize(n + 1, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_matches_only_itself() {
        assert!(matches(r"c:\a\b.txt", r"c:\a\b.txt", false));
        assert!(!matches(r"c:\a\b.txt.bak", r"c:\a\b.txt", false));
        assert!(!matches(r"c:\a\b.txt\x", r"c:\a\b.txt", false));
    }

    #[test]
    fn folder_matches_contents_at_a_component_boundary() {
        assert!(matches(r"c:\pasta\x.txt", r"c:\pasta", true));
        assert!(!matches(r"c:\pasta2\x.txt", r"c:\pasta", true));
        assert!(!matches(r"c:\pasta\x.txt", r"c:\pasta", false));
    }

    #[test]
    fn device_prefix_is_removed_before_comparing() {
        assert_eq!(comparable(r"\\?\C:\Dados\X.txt"), r"c:\dados\x.txt");
    }

    #[test]
    fn finds_the_test_process_holding_its_own_file() {
        let path =
            std::env::temp_dir().join(format!("buscaultra-handles-{}.tmp", std::process::id()));
        let _held = std::fs::File::create(&path).expect("cria o arquivo de teste");
        let mut lines = Vec::new();
        let result = scan(&path, 0, &mut |line| lines.push(line));
        let _ = std::fs::remove_file(&path);
        result.expect("varredura roda");
        let me = std::process::id();
        assert!(
            lines
                .iter()
                .any(|l| matches!(l, Line::Hit { pid, count, .. } if *pid == me && *count >= 1))
        );
        assert!(lines.iter().any(|l| matches!(l, Line::Done { .. })));
    }
}
