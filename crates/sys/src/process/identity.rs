//! Abre um processo só depois de confirmar o horário de criação (PID reuse).
//! Único caminho para abrir processo nas ações e nos fatos.

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::Security::TOKEN_QUERY;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use crate::error::SysError;
use crate::process::ProcessKey;

/// Dono de um `HANDLE` do Windows: fecha no `Drop`.
pub(crate) struct OwnedHandle(HANDLE);

impl OwnedHandle {
    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: o handle veio de uma API de criação e ainda não foi fechado (só o Drop fecha).
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Handle de processo já conferido pelo horário de criação.
pub struct ProcessHandle {
    handle: OwnedHandle,
}

impl ProcessHandle {
    pub(crate) fn raw(&self) -> HANDLE {
        self.handle.raw()
    }
}

/// Abre `key.pid` com os direitos pedidos (mais consulta limitada, sempre) e confere o horário de
/// criação. Diferente → `SysError::NotFound` (o PID foi reutilizado). Nunca devolve handle de outro processo.
pub fn open_verified(key: ProcessKey, access: u32) -> Result<ProcessHandle, SysError> {
    let rights = PROCESS_ACCESS_RIGHTS(access | PROCESS_QUERY_LIMITED_INFORMATION.0);
    // SAFETY: OpenProcess não recebe ponteiros; o handle é fechado pelo `OwnedHandle`.
    let raw = unsafe { OpenProcess(rights, false, key.pid) }.map_err(open_error)?;
    let process = ProcessHandle { handle: OwnedHandle(raw) };
    if creation_time(&process)? != key.birth {
        return Err(SysError::NotFound);
    }
    Ok(process)
}

/// `OpenProcess` com PID inexistente devolve ERROR_INVALID_PARAMETER: aí o processo já terminou.
fn open_error(error: windows::core::Error) -> SysError {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    match win32_code(&error) {
        ERROR_INVALID_PARAMETER => SysError::NotFound,
        code => SysError::from_win32("OpenProcess", code),
    }
}

/// Caminho completo do executável, a partir de um handle com consulta limitada.
pub(crate) fn image_path(process: &ProcessHandle) -> Result<String, SysError> {
    const IMAGE_PATH_CHARS: usize = 32_768;
    let mut buffer = vec![0u16; IMAGE_PATH_CHARS];
    let mut len = IMAGE_PATH_CHARS as u32;
    // SAFETY: o buffer tem `len` caracteres; o handle é válido.
    unsafe {
        QueryFullProcessImageNameW(process.raw(), PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len)
    }
    .map_err(|e| SysError::from_win32("QueryFullProcessImageNameW", win32_code(&e)))?;
    Ok(String::from_utf16_lossy(&buffer[..len as usize]))
}

/// Horário de criação (FILETIME como `u64`, 100 ns).
pub(crate) fn creation_time(process: &ProcessHandle) -> Result<u64, SysError> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: todos os ponteiros apontam para FILETIME locais; o handle é válido.
    unsafe {
        GetProcessTimes(process.raw(), &mut created, &mut exited, &mut kernel, &mut user)
    }
    .map_err(|e| SysError::from_win32("GetProcessTimes", win32_code(&e)))?;
    Ok(filetime_ticks(created))
}

fn filetime_ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Token de acesso do processo, com `CloseHandle` no `Drop`.
pub(crate) struct Token(OwnedHandle);

impl Token {
    pub(crate) fn raw(&self) -> HANDLE {
        self.0.raw()
    }
}

pub(crate) fn open_token(process: &ProcessHandle) -> Result<Token, SysError> {
    let mut token = HANDLE::default();
    // SAFETY: `token` é um slot local; o handle do processo é válido.
    unsafe { OpenProcessToken(process.raw(), TOKEN_QUERY, &mut token) }
        .map_err(|e| SysError::from_win32("OpenProcessToken", win32_code(&e)))?;
    Ok(Token(OwnedHandle(token)))
}

/// Código Win32 de um erro do `windows` crate (HRESULT com facility 7 vira o código puro).
pub(crate) fn win32_code(error: &windows::core::Error) -> u32 {
    const FACILITY_WIN32: u32 = 7;
    let hresult = error.code().0 as u32;
    if (hresult >> 16) & 0x1FFF == FACILITY_WIN32 {
        hresult & 0xFFFF
    } else {
        hresult
    }
}

/// Chave do próprio processo de teste, com o horário real (só leitura).
#[cfg(test)]
pub(crate) fn own_key() -> ProcessKey {
    // SAFETY: OpenProcess sobre o próprio PID; o handle é fechado pelo OwnedHandle.
    let raw = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, std::process::id())
    }
    .expect("abre o próprio processo");
    let process = ProcessHandle { handle: OwnedHandle(raw) };
    ProcessKey {
        pid: std::process::id(),
        birth: creation_time(&process).expect("horário de criação"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_verified_accepts_the_real_birth_time() {
        assert!(open_verified(own_key(), 0).is_ok());
    }

    #[test]
    fn open_verified_refuses_a_wrong_birth_time_as_not_found() {
        let real = own_key();
        let key = ProcessKey { birth: real.birth.wrapping_add(1), ..real };
        assert_eq!(open_verified(key, 0).err(), Some(SysError::NotFound));
    }

    #[test]
    fn win32_code_strips_the_win32_facility() {
        let error = windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_0005u32 as i32));
        assert_eq!(win32_code(&error), 5);
    }
}
