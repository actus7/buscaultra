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

mod content;
mod admin;
mod agent_access;
mod data_dir;
mod disk;
mod driver;
mod force_delete;
mod manager;
mod network;
mod ops;
mod owner;
mod removal;
mod security;
mod sensors;
mod server;
mod space;
mod taskmgr;

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use buscaultra_core::config::ServiceConfig;
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl,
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
static LOG_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Registra uma linha em `%ProgramData%\BuscaUltra\service.log` (girando em 5 MB).
pub fn log(msg: &str) {
    let line = format!("{} {msg}\n", jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S"));
    if CONSOLE.load(std::sync::atomic::Ordering::Relaxed) {
        eprint!("{line}");
    }
    let Some(dir) = LOG_DIR.get() else { return };
    let _guard = LOG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let path = dir.join("service.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 5 << 20) {
        let _ = std::fs::rename(&path, dir.join("service.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn start_engine() -> std::io::Result<()> {
    let pipe = server::create_pipe(true)?;
    let mgr = manager::Manager::new();
    if let Some(ci) = content::start() {
        mgr.index.set_content_hint(ci);
    }
    log(&format!("iniciando v{} (administrador: {})", env!("CARGO_PKG_VERSION"), mgr.elevated));
    // Conclui uma troca do Gerenciador de Tarefas interrompida por queda (diário pendente).
    if let Err(e) = taskmgr::recover() {
        log(&format!("Não foi possível concluir a troca do Gerenciador de Tarefas: {}", e.detail));
    }
    removal::start(mgr.clone());
    let m = mgr.clone();
    std::thread::Builder::new().spawn(move || mgr.run())?;
    std::thread::Builder::new().spawn(move || server::serve(m, pipe))?;
    Ok(())
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    if let Err(e) = run_service() {
        eprintln!("erro no serviço: {e}");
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
        checkpoint: u32::from(state == ServiceState::StartPending),
        wait_hint: if state == ServiceState::StartPending { Duration::from_secs(10) } else { Duration::ZERO },
        process_id: None,
    };
    status.set_service_status(set(ServiceState::StartPending, ServiceControlAccept::empty()))?;
    let data_dir = ServiceConfig::dir();
    let _directory = match data_dir::protect(&data_dir) {
        Ok(directory) => directory,
        Err(e) => {
            let mut stopped = set(ServiceState::Stopped, ServiceControlAccept::empty());
            stopped.exit_code = ServiceExitCode::Win32(e.raw_os_error().map_or(5, |code| code as u32));
            status.set_service_status(stopped)?;
            return Err(windows_service::Error::Winapi(e));
        }
    };
    let _ = LOG_DIR.set(data_dir);
    if let Err(e) = start_engine() {
        log(&format!("Falha ao iniciar o indexador: {e}"));
        let mut stopped = set(ServiceState::Stopped, ServiceControlAccept::empty());
        stopped.exit_code = ServiceExitCode::Win32(e.raw_os_error().map_or(1, |code| code as u32));
        status.set_service_status(stopped)?;
        return Err(windows_service::Error::Winapi(e));
    }
    status.set_service_status(set(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN))?;
    let _ = rx.recv();
    log("parando");
    if let Some(c) = content::get() {
        c.shutdown();
    }
    network::shutdown();
    status.set_service_status(set(ServiceState::Stopped, ServiceControlAccept::empty()))?;
    // Threads de varredura/pipe são bloqueantes; encerra o processo de uma vez.
    std::process::exit(0);
}

/// Grava o dono autorizado antes de criar o serviço. A pasta de dados é protegida
/// primeiro, então `owner.sid` herda SYSTEM/Administradores.
fn record_owner(sid: &str) -> std::io::Result<()> {
    let _dir = data_dir::protect(&ServiceConfig::dir())?;
    owner::write(sid)
}

/// `owner`: SID da conta autorizada; sem ele, a conta que executa a instalação.
fn install(owner: Option<String>) -> windows_service::Result<()> {
    let sid = owner
        .or_else(security::current_sid)
        .ok_or_else(|| windows_service::Error::Winapi(std::io::Error::other("não foi possível identificar a conta do instalador")))?;
    record_owner(&sid).map_err(windows_service::Error::Winapi)?;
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
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1060) => manager.create_service(&info, access)?,
        Err(e) => return Err(e),
    };
    service.set_description(DESCRIPTION)?;
    let restart = ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(5) };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })?;
    match service.query_status()?.current_state {
        ServiceState::Running | ServiceState::StartPending => {}
        ServiceState::StopPending => {
            wait_for(&service, ServiceState::Stopped)?;
            service.start(&[] as &[&OsStr])?;
        }
        _ => { service.start(&[] as &[&OsStr])?; }
    }
    wait_for(&service, ServiceState::Running)
}

fn wait_for(service: &Service, desired: ServiceState) -> windows_service::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = service.query_status()?;
        if status.current_state == desired { return Ok(()); }
        if desired == ServiceState::Running && status.current_state == ServiceState::Stopped {
            return Err(windows_service::Error::Winapi(std::io::Error::other(format!("o serviço parou ao iniciar: {:?}", status.exit_code))));
        }
        if Instant::now() >= deadline {
            return Err(windows_service::Error::Winapi(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("o serviço não atingiu o estado {desired:?}"))));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn uninstall() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS) {
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1060) => return Ok(()),
        result => result?,
    };
    match service.query_status()?.current_state {
        ServiceState::Stopped | ServiceState::StopPending => {}
        _ => { service.stop()?; }
    }
    wait_for(&service, ServiceState::Stopped)?;
    service.delete()
}

/// Desfaz o que o BuscaUltra mudou fora do serviço (chamado pelo desinstalador):
/// restaura o Gerenciador de Tarefas, remove o início como administrador e o dono.
fn cleanup() -> Result<(), String> {
    taskmgr::disable().map_err(|e| e.detail)?;
    admin::disable().map_err(|e| e.detail)?;
    owner::remove().map_err(|e| e.to_string())
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let result = match arg.as_str() {
        "--service" => service_dispatcher::start(SERVICE_NAME, ffi_service_main).map_err(|e| e.to_string()),
        "install" => install(std::env::args().nth(2)).map_err(|e| format!("{e} ({:?})", std::error::Error::source(&e))),
        "cleanup" => cleanup(),
        "uninstall" => uninstall().map_err(|e| format!("{e} ({:?})", std::error::Error::source(&e))),
        "console" => {
            CONSOLE.store(true, std::sync::atomic::Ordering::Relaxed);
            if std::env::var_os("BUSCAULTRA_DATA").is_none() {
                eprintln!("Defina BUSCAULTRA_DATA para uma pasta de desenvolvimento antes de usar o modo console.");
                std::process::exit(2);
            }
            let dir = ServiceConfig::dir();
            if let Err(e) = std::fs::create_dir_all(&dir) {
                eprintln!("Não foi possível criar a pasta de desenvolvimento: {e}");
                std::process::exit(1);
            }
            let _ = LOG_DIR.set(dir);
            if let Err(e) = start_engine() {
                eprintln!("Não foi possível iniciar o indexador: {e}");
                std::process::exit(1);
            }
            loop {
                std::thread::park();
            }
        }
        _ => {
            println!("BuscaUltra Service {}\n\nUso: buscaultra-service <install [SID]|uninstall|cleanup|console>", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("erro: {e}");
        log(&format!("{arg}: {e}"));
        std::process::exit(1);
    }
}
