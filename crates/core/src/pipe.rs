use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    BOOL, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Pipes::ConnectNamedPipe;
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, INFINITE};
use windows_sys::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
};

/// Pipe aberto com FILE_FLAG_OVERLAPPED. Há uma única operação por vez no handle.
pub struct Pipe {
    handle: OwnedHandle,
    event: OwnedHandle,
    deadline: Option<Instant>,
}

impl Pipe {
    pub fn new(handle: OwnedHandle) -> io::Result<Self> {
        // SAFETY: evento privado, sem herança, com reset manual.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        Ok(Self {
            handle,
            event,
            deadline: None,
        })
    }

    pub fn raw(&self) -> HANDLE {
        self.handle.as_raw_handle()
    }

    pub fn connect(&self) -> io::Result<()> {
        match self.run(|overlapped| unsafe { ConnectNamedPipe(self.raw(), overlapped) }) {
            Ok(_) => Ok(()),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.deadline = Some(Instant::now() + timeout);
    }

    fn run(&self, start: impl FnOnce(*mut OVERLAPPED) -> BOOL) -> io::Result<usize> {
        let timeout = match self.deadline {
            None => INFINITE,
            Some(deadline) => deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .map(|left| left.as_millis().max(1).min(u128::from(INFINITE - 1)) as u32)
                .ok_or(io::ErrorKind::TimedOut)?,
        };
        let mut op: OVERLAPPED = unsafe { std::mem::zeroed() };
        op.hEvent = self.event.as_raw_handle();
        // SAFETY: o evento, OVERLAPPED e buffers da chamada vivem até a conclusão ou cancelamento.
        unsafe {
            if ResetEvent(op.hEvent) == 0 {
                return Err(io::Error::last_os_error());
            }
            if start(&mut op) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                    return Err(e);
                }
            }
            let mut transferred = 0;
            if GetOverlappedResultEx(self.raw(), &op, &mut transferred, timeout, 0) != 0 {
                return Ok(transferred as usize);
            }
            let e = io::Error::last_os_error();
            CancelIoEx(self.raw(), &op);
            // Aguarda a conclusão antes de liberar o OVERLAPPED ou o buffer.
            GetOverlappedResult(self.raw(), &op, &mut transferred, 1);
            if e.raw_os_error() == Some(WAIT_TIMEOUT as i32) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Err(e)
        }
    }
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = buffer.len().min(u32::MAX as usize) as u32;
        match self
            .run(|op| unsafe { ReadFile(self.raw(), buffer.as_mut_ptr(), count, null_mut(), op) })
        {
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
            result => result,
        }
    }
}

impl Write for Pipe {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let count = buffer.len().min(u32::MAX as usize) as u32;
        self.run(|op| unsafe { WriteFile(self.raw(), buffer.as_ptr(), count, null_mut(), op) })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
