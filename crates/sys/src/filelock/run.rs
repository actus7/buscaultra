//! Roda o helper de handles como processo filho, dentro de um job object (morre junto com a GUI)
//! e com prazo: se travar num NtQueryObject, é morto e o que já saiu fica como resultado parcial.

use std::io::{BufRead, BufReader};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::PCWSTR;

use super::wire::{self, Line};
use crate::error::SysError;

/// Intervalo de checagem do helper enquanto ele roda.
const POLL: Duration = Duration::from_millis(25);
/// Código de saída ao matar o helper pelo prazo.
const KILLED: u32 = 1;

/// Resultado de uma varredura: eventos recebidos e se o helper chegou ao fim.
pub struct Scan {
    pub hits: Vec<Line>,
    pub denied: usize,
    pub done: bool,
}

/// Varre handles de `target` com o helper em `exe`. Bloqueia até o fim ou o prazo.
pub fn scan(exe: &Path, target: &Path, timeout: Duration) -> Result<Scan, SysError> {
    let mut child = Command::new(exe)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map_err(|e| SysError::from_io(e, "iniciar o helper de handles"))?;
    let job = match Job::with_child(&child) {
        Ok(job) => job,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let stdout = child.stdout.take().ok_or(SysError::Failed)?;
    let reader = thread::spawn(move || {
        BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| wire::parse(&line))
            .collect::<Vec<Line>>()
    });
    wait_or_kill(&mut child, &job, Instant::now() + timeout)?;
    let lines = reader.join().map_err(|_| SysError::Failed)?;
    Ok(summarize(lines))
}

/// Espera o helper; passado o prazo, derruba o job inteiro. Falha de espera também derruba.
fn wait_or_kill(child: &mut Child, job: &Job, deadline: Instant) -> Result<(), SysError> {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if Instant::now() >= deadline => {
                job.terminate();
                let _ = child.wait();
                return Ok(());
            }
            Ok(None) => thread::sleep(POLL),
            Err(e) => {
                job.terminate();
                return Err(SysError::from_io(e, "esperar o helper de handles"));
            }
        }
    }
}

fn summarize(lines: Vec<Line>) -> Scan {
    let mut scan = Scan {
        hits: Vec::new(),
        denied: 0,
        done: false,
    };
    for line in lines {
        match line {
            Line::Done { denied, .. } => {
                scan.denied = denied;
                scan.done = true;
            }
            hit @ Line::Hit { .. } => scan.hits.push(hit),
        }
    }
    scan
}

/// Job object com "fecha ao fechar": se a GUI morrer, o helper morre junto.
struct Job(HANDLE);

impl Job {
    fn with_child(child: &Child) -> Result<Self, SysError> {
        // SAFETY: nome nulo cria um job anônimo; o handle devolvido é fechado no Drop.
        let handle =
            unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|e| SysError::Os {
                call: "CreateJobObjectW",
                code: e.code().0 as u32,
            })?;
        let job = Self(handle);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` é do tipo que a classe pede e tem o tamanho informado.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|e| SysError::Os {
            call: "SetInformationJobObject",
            code: e.code().0 as u32,
        })?;
        // SAFETY: o handle do filho está vivo (o `Child` ainda existe) e o job é válido.
        unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) }.map_err(|e| {
            SysError::Os {
                call: "AssignProcessToJobObject",
                code: e.code().0 as u32,
            }
        })?;
        Ok(job)
    }

    fn terminate(&self) {
        // SAFETY: o job é válido enquanto `self` existe.
        let _ = unsafe { TerminateJobObject(self.0, KILLED) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: fechamento único do handle do job. Com "fecha ao fechar", mata o que restou.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_keeps_hits_and_reads_done() {
        let lines = vec![
            Line::Hit {
                pid: 1,
                birth: 2,
                image: "a".into(),
                file: "f".into(),
                count: 1,
            },
            Line::Done {
                checked: 9,
                denied: 4,
            },
        ];
        let scan = summarize(lines);
        assert_eq!(scan.hits.len(), 1);
        assert!(scan.done);
        assert_eq!(scan.denied, 4);
    }

    #[test]
    fn missing_without_done_is_incomplete() {
        let scan = summarize(Vec::new());
        assert!(!scan.done);
        assert!(scan.hits.is_empty());
    }
}
