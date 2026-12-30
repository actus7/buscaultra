//! Minidump completo de um processo (MiniDumpWriteDump).

use std::fs::{self, File};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{MiniDumpWithFullMemory, MiniDumpWriteDump};
use windows::Win32::System::Threading::{PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};

use super::guard::open_checked;
use super::win::os_error;
use crate::error::SysError;
use crate::process::identity::ProcessHandle;
use crate::process::ProcessKey;

/// Grava `path` com a memória inteira do processo. Bloqueante: chamar fora da thread de UI.
/// Escreve num arquivo parcial e só o renomeia para `path` quando a escrita terminar: falha não
/// deixa um `.dmp` truncado nem apaga um dump anterior.
pub fn dump(key: ProcessKey, path: &Path) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_QUERY_INFORMATION.0 | PROCESS_VM_READ.0)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| SysError::from_io(error, "criar a pasta do dump"))?;
    }
    let partial = path.with_extension("partial");
    if let Err(error) = write_dump(&handle, key.pid, &partial) {
        let _ = fs::remove_file(&partial);
        return Err(error);
    }
    fs::rename(&partial, path).map_err(|error| {
        let _ = fs::remove_file(&partial);
        SysError::from_io(error, "concluir o dump")
    })
}

fn write_dump(handle: &ProcessHandle, pid: u32, path: &Path) -> Result<(), SysError> {
    let file = File::create(path).map_err(|error| SysError::from_io(error, "criar o arquivo do dump"))?;
    unsafe {
        MiniDumpWriteDump(
            handle.raw(),
            pid,
            HANDLE(file.as_raw_handle()),
            MiniDumpWithFullMemory,
            None,
            None,
            None,
        )
    }
    .map_err(|error| os_error("MiniDumpWriteDump", error))
}

/// `%LOCALAPPDATA%\BuscaUltra\dumps\<pid>-<segundos>.dmp` (fora disso, a pasta temporária).
/// O instante no nome evita sobrescrever o dump anterior do mesmo PID.
pub fn dump_path(key: ProcessKey) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    base.join("BuscaUltra").join("dumps").join(format!("{}-{stamp}.dmp", key.pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dump_goes_to_a_per_pid_file_under_buscaultra() {
        let path = dump_path(ProcessKey { pid: 42, birth: 1 });
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        assert!(name.starts_with("42-") && name.ends_with(".dmp"), "{name}");
        assert!(path.to_string_lossy().contains("BuscaUltra"));
    }
}
