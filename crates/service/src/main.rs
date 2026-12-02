//! `buscaultra-service.exe` — serviço Windows do BuscaUltra.
//!
//! Uso:
//! ```text
//! buscaultra-service install     instala e inicia o serviço (admin)
//! buscaultra-service uninstall   para e remove o serviço (admin)
//! buscaultra-service console     roda em primeiro plano (depuração)
//! buscaultra-service --service   ponto de entrada usado pelo SCM
//! ```
//!
//! O serviço roda como LocalSystem para ler a MFT e o USN Journal; os
//! clientes (interface e `bu.exe`) rodam sem privilégios e conversam com ele
//! pelo named pipe `\\.\pipe\buscaultra`.

#![cfg(windows)]

mod manager;
mod server;

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::sync::mpsc;
use std::time::Duration;

use buscaultra_core::config::ServiceConfig;
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState,
    ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

pub const SERVICE_NAME: &str = "BuscaUltra";
const DISPLAY_NAME: &str = "BuscaUltra - Indexador de arquivos";
const DESCRIPTION: &str = "Mantém o índice de arquivos do BuscaUltra atualizado em tempo real (MFT/USN Journal).";

static CONSOLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Registra uma linha em `%ProgramData%\BuscaUltra\service.log` (girando em 5 MB).
pub fn log(msg: &str) {
    let line = format!("{} {msg}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    if CONSOLE.load(std::sync::atomic::Ordering::Relaxed) {
        eprint!("{line}");
    }
    let dir = ServiceConfig::dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("service.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 5 << 20) {
        let _ = std::fs::rename(&path, dir.join("service.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn start_engine() {
    let mgr = manager::Manager::new();
    log(&format!("iniciando v{} (administrador: {})", env!("CARGO_PKG_VERSION"), mgr.elevated));
    let m = mgr.clone();
    std::thread::spawn(move || server::serve(m));
    std::thread::spawn(move || mgr.run());
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    if let Err(e) = run_service() {
        log(&format!("erro no serviço: {e}"));
    }
}

fn run_service() -> windows_service::Result<()> {
    let (tx, rx) = mpsc::channel();
    let handler = move |ev| match ev {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = tx.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status = service_control_handler::register(SERVICE_NAME, handler)?;
    let set = |state, accept| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::from_secs(5),
        process_id: None,
    };
    status.set_service_status(set(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN))?;
    start_engine();
    let _ = rx.recv();
    log("parando");
    status.set_service_status(set(ServiceState::Stopped, ServiceControlAccept::empty()))?;
    // Threads de varredura/pipe são bloqueantes; encerra o processo de uma vez.
    std::process::exit(0);
}

fn install() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let exe = std::env::current_exe().map_err(windows_service::Error::Winapi)?;
    let info = ServiceInfo {
        name: SERVICE_NAME.into(),
        display_name: DISPLAY_NAME.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec!["--service".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::STOP | ServiceAccess::QUERY_STATUS;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(s) => {
            s.change_config(&info)?;
            s
        }
        Err(_) => manager.create_service(&info, access)?,
    };
    service.set_description(DESCRIPTION)?;
    let restart = ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(5) };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })?;
    if service.query_status()?.current_state != ServiceState::Running {
        service.start(&[] as &[&OsStr])?;
    }
    Ok(())
}

fn uninstall() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = manager.open_service(SERVICE_NAME, ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS)?;
    if service.query_status()?.current_state != ServiceState::Stopped {
        let _ = service.stop();
        for _ in 0..50 {
            if service.query_status()?.current_state == ServiceState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    service.delete()
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let result = match arg.as_str() {
        "--service" => service_dispatcher::start(SERVICE_NAME, ffi_service_main).map_err(|e| e.to_string()),
        "install" => install().map_err(|e| format!("{e} ({:?})", std::error::Error::source(&e))),
        "uninstall" => uninstall().map_err(|e| format!("{e} ({:?})", std::error::Error::source(&e))),
        "console" => {
            CONSOLE.store(true, std::sync::atomic::Ordering::Relaxed);
            start_engine();
            loop {
                std::thread::park();
            }
        }
        _ => {
            println!("BuscaUltra Service {}\n\nUso: buscaultra-service <install|uninstall|console>", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("erro: {e}");
        log(&format!("{arg}: {e}"));
        std::process::exit(1);
    }
}
