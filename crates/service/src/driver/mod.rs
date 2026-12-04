//! Driver PawnIO: detecção do estado e instalação (ainda não liberada).
//! Detecção não altera nada no sistema. A instalação será ação explícita do usuário, com
//! download de URL e SHA-256 fixados (ver `vendor/pawnio/installer.json`).

use std::ptr;

use buscaultra_core::privileged::{DriverState, DriverStatus};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
    GENERIC_READ, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

/// Dispositivo criado pelo driver PawnIO.
const DEVICE_PATH: &str = r"\\.\PawnIO";

/// Estado atual do driver. Não instala nem altera nada.
// ponytail: a versão só sai do registro/arquivo do driver; add quando a tela mostrar versão.
#[allow(dead_code)] // ponytail: ligado quando ops.rs despachar DriverStatus
pub fn status() -> DriverStatus {
    DriverStatus {
        state: probe(),
        version: None,
    }
}

/// Instalação do PawnIO. Ainda não liberada: exige aprovação do dono antes de ligar.
#[allow(dead_code)] // ponytail: ligado quando ops.rs despachar DriverInstall
pub fn install() -> Result<(), buscaultra_core::privileged::ActionError> {
    Err(buscaultra_core::privileged::ActionError::new(
        buscaultra_core::privileged::ActionErrorKind::Unsupported,
        "Instalação do PawnIO ainda não liberada neste build.",
    ))
}

/// Abre o dispositivo só para checar existência. Mapeamento de erros a validar com driver real.
fn probe() -> DriverState {
    let wide: Vec<u16> = DEVICE_PATH
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` é UTF-16 terminado em nulo e vive durante a chamada; sem atributos de segurança.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if handle != INVALID_HANDLE_VALUE {
        // SAFETY: `handle` foi devolvido por CreateFileW e é válido.
        unsafe { CloseHandle(handle) };
        return DriverState::Installed;
    }
    // SAFETY: lê o erro da chamada anterior na mesma thread.
    match unsafe { GetLastError() } {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => DriverState::Missing,
        // Existe, mas restrito (só o serviço SYSTEM abre): conta como instalado.
        ERROR_ACCESS_DENIED => DriverState::Installed,
        _ => DriverState::Blocked,
    }
}
