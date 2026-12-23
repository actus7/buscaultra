//! Confere que o pipe é atendido pelo processo do serviço registrado no SCM.
//! Sem isso, um programa que tomasse o nome do pipe receberia os pedidos de ação.

use std::io;
use std::ptr::null;

use buscaultra_core::protocol::{Client, SERVICE_NAME};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
    SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_STATUS_PROCESS,
};

/// Ok só se o servidor do pipe é o processo do serviço instalado e em execução.
pub fn check(client: &Client) -> io::Result<()> {
    let server = client.server_pid()?;
    let service = service_pid()?;
    if is_service_pipe(server, service) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "o pipe não é atendido pelo serviço",
        ))
    }
}

/// Regra pura: PID 0 significa serviço parado, nunca confere.
pub fn is_service_pipe(server_pid: u32, service_pid: u32) -> bool {
    service_pid != 0 && server_pid == service_pid
}

/// Handle do SCM ou de serviço, fechado ao sair do escopo.
struct ScHandle(*mut std::ffi::c_void);

impl Drop for ScHandle {
    fn drop(&mut self) {
        // SAFETY: handle obtido de OpenSCManagerW/OpenServiceW e ainda não fechado.
        unsafe { CloseServiceHandle(self.0) };
    }
}

/// PID do processo do serviço BuscaUltra segundo o SCM (0 se parado).
fn service_pid() -> io::Result<u32> {
    let name: Vec<u16> = SERVICE_NAME.encode_utf16().chain([0]).collect();
    // SAFETY: ponteiros nulos = máquina local e banco padrão; direito só de conexão.
    let scm = ScHandle(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) });
    if scm.0.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: nome terminado em zero e handle do SCM válido.
    let service = ScHandle(unsafe { OpenServiceW(scm.0, name.as_ptr(), SERVICE_QUERY_STATUS) });
    if service.0.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut status = SERVICE_STATUS_PROCESS {
        dwServiceType: 0,
        dwCurrentState: 0,
        dwControlsAccepted: 0,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 0,
        dwProcessId: 0,
        dwServiceFlags: 0,
    };
    let mut needed = 0;
    // SAFETY: buffer do tamanho exato de SERVICE_STATUS_PROCESS; ponteiro de saída válido.
    let ok = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(status.dwProcessId)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_served_by_the_registered_service_is_accepted() {
        assert!(is_service_pipe(4242, 4242));
    }

    #[test]
    fn impostor_pid_is_refused() {
        assert!(!is_service_pipe(9999, 4242), "outro processo atende o pipe");
    }

    #[test]
    fn stopped_service_never_matches() {
        assert!(
            !is_service_pipe(0, 0),
            "serviço parado e PID zero não confere"
        );
        assert!(!is_service_pipe(7, 0));
    }
}
