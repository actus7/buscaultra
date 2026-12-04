//! Reiniciar o shell (explorer.exe) da sessão atual.

use std::path::PathBuf;
use std::process::Command;

use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;

use super::end::terminate;
use super::win::os_error;
use crate::error::SysError;
use crate::process::collect::ProcessCollector;

const EXPLORER: &str = "explorer.exe";

/// Encerra os explorer.exe da sessão atual e inicia um novo a partir de %WINDIR%.
pub fn restart_explorer() -> Result<(), SysError> {
    let session = current_session()?;
    let shells = ProcessCollector::new().sample()?;
    for shell in shells
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(EXPLORER) && p.session_id == session)
    {
        match terminate(shell.key) {
            Ok(()) | Err(SysError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    let windir = std::env::var_os("WINDIR").ok_or(SysError::Failed)?;
    Command::new(PathBuf::from(windir).join(EXPLORER))
        .spawn()
        .map(drop)
        .map_err(|error| {
            eprintln!("falha ao iniciar o explorer: {error}");
            SysError::Failed
        })
}

fn current_session() -> Result<u32, SysError> {
    let mut session = 0u32;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }
        .map_err(|error| os_error("ProcessIdToSessionId", error))?;
    Ok(session)
}
