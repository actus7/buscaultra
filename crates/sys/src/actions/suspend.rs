//! Suspender e retomar todas as threads de um processo (NtSuspendProcess / NtResumeProcess).

use windows::Win32::System::Threading::PROCESS_SUSPEND_RESUME;

use super::guard::open_checked;
use super::nt;
use crate::error::SysError;
use crate::process::ProcessKey;

pub fn suspend(key: ProcessKey) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_SUSPEND_RESUME.0)?;
    nt::check(
        unsafe { nt::NtSuspendProcess(handle.raw()) },
        "NtSuspendProcess",
    )
}

pub fn resume(key: ProcessKey) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_SUSPEND_RESUME.0)?;
    nt::check(
        unsafe { nt::NtResumeProcess(handle.raw()) },
        "NtResumeProcess",
    )
}
