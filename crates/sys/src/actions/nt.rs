//! Funções do ntdll que o crate `windows` não expõe sem a feature Wdk de processos.

use std::ffi::c_void;

use windows::Win32::Foundation::{HANDLE, NTSTATUS, STATUS_ACCESS_DENIED};

use crate::error::SysError;

/// `ProcessIoPriority` (classe de informação do processo).
pub const PROCESS_IO_PRIORITY: i32 = 33;

#[link(name = "ntdll")]
unsafe extern "system" {
    pub fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
    pub fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
    pub fn NtSetInformationProcess(
        process: HANDLE,
        class: i32,
        information: *const c_void,
        length: u32,
    ) -> NTSTATUS;
}

/// Converte um NTSTATUS: negativo é falha; acesso negado vira `AccessDenied`.
pub fn check(status: NTSTATUS, call: &'static str) -> Result<(), SysError> {
    if status.0 >= 0 {
        Ok(())
    } else if status == STATUS_ACCESS_DENIED {
        Err(SysError::AccessDenied)
    } else {
        Err(SysError::Os {
            call,
            code: status.0 as u32,
        })
    }
}
