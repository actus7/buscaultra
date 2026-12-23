//! Auxiliares Win32 compartilhados pelas ações: tradução de erro, nome da imagem e criticidade.

use windows::Win32::System::Threading::{GetExitCodeProcess, IsProcessCritical};
use windows::core::BOOL;

use crate::error::SysError;
use crate::process::identity::{image_path, win32_code, ProcessHandle};

/// Traduz um erro do crate `windows` para `SysError` (mesma regra de HRESULT de `identity`).
pub(super) fn os_error(call: &'static str, error: windows::core::Error) -> SysError {
    SysError::from_win32(call, win32_code(&error))
}

/// Nome do arquivo da imagem (sem pasta), a partir de um handle com `QUERY_LIMITED_INFORMATION`.
pub(super) fn image_name(handle: &ProcessHandle) -> Result<String, SysError> {
    let path = image_path(handle)?;
    Ok(path.rsplit('\\').next().unwrap_or_default().to_owned())
}

/// Se o processo é crítico. Erro na consulta é erro (não "não é crítico"): falha fechada.
pub(super) fn is_critical(handle: &ProcessHandle) -> Result<bool, SysError> {
    let mut critical = BOOL::default();
    unsafe { IsProcessCritical(handle.raw(), &mut critical) }
        .map_err(|error| os_error("IsProcessCritical", error))?;
    Ok(critical.as_bool())
}

/// `STILL_ACTIVE`: código de saída de processo que ainda não terminou.
const STILL_ACTIVE: u32 = 259;

/// Se o processo já terminou (ainda pode haver handle aberto para ele depois do fim).
pub(super) fn has_exited(handle: &ProcessHandle) -> Result<bool, SysError> {
    let mut code = 0u32;
    unsafe { GetExitCodeProcess(handle.raw(), &mut code) }
        .map_err(|error| os_error("GetExitCodeProcess", error))?;
    Ok(code != STILL_ACTIVE)
}
