//! Operações privilegiadas do serviço (processo, serviço, conexão, handles, sensores,
//! driver, Gerenciador de Tarefas, início como administrador). Ordem de cada pedido:
//! leitura só-status sem autorização; demais: autorização do chamador, validação dos
//! campos, depois a ação com prazo. Toda ação de processo passa pelo `sys`, que
//! confere PID + horário de criação e recusa crítico/lsass/o próprio app e serviço.

mod errors;

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use buscaultra_core::privileged::{
    ActionError, ActionErrorKind, HandleHolder, HandleReport, PriorityLevel, ProcessRef, ServiceOp,
    ServiceStartKind,
};
use buscaultra_core::protocol::{ForceOutcome, Request, Response, SERVICE_NAME};
use buscaultra_sys::actions;
use buscaultra_sys::connections::{close_tcp, ConnectionsCollector};
use buscaultra_sys::error::Refusal;
use buscaultra_sys::filelock;
use buscaultra_sys::process::collect::ProcessCollector;
use buscaultra_sys::process::{PriorityClass, ProcessKey};
use buscaultra_sys::services::{ServiceAction, ServicesCollector, StartType};
use buscaultra_sys::startup::{self, StartupCollector};

use crate::admin;
use crate::disk;
use crate::driver;
use crate::force_delete::{self, Guard, WinSteps};
use crate::security::Caller;
use crate::sensors;
use crate::taskmgr;
use errors::{process_error, refused, sys_error};

/// Prazo de uma ação comum. Passou disso, a resposta é `Timeout` (a ação pode ter terminado).
const ACTION_TIMEOUT: Duration = Duration::from_secs(15);
/// Prazo da instalação do driver: download de até 120 s (curl) mais a execução do instalador.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(240);
/// Prazo da varredura de handles (cada caminho pode levar até ~15 s no helper).
const SCAN_TIMEOUT: Duration = Duration::from_secs(60);
/// Caminhos por pedido de handles; mais que isso é recusado.
const MAX_PATHS: usize = 4;
/// Prazo da exclusão forçada: pastas grandes levam tempo. Abaixo do prazo do cliente (90 s),
/// para a resposta "demorou demais" chegar antes de ele desistir.
const FORCE_TIMEOUT: Duration = Duration::from_secs(80);
/// Tamanho máximo de um caminho (limite do Windows para caminhos longos).
const MAX_PATH_CHARS: usize = 32_767;
/// Tamanho máximo do nome de um serviço do Windows.
const MAX_SERVICE_NAME: usize = 256;
/// Serviços essenciais do Windows: parar ou desabilitar um deles derruba o sistema.
const PROTECTED_SERVICES: &[&str] = &[
    "RpcSs",
    "RpcEptMapper",
    "DcomLaunch",
    "LSM",
    "SamSs",
    "EventLog",
    "PlugPlay",
    "Power",
    "BrokerInfrastructure",
];

/// Pedidos que só leem status: qualquer cliente do pipe pode fazer. `NetworkSnapshot` fica
/// de fora porque abre uma sessão ETW privilegiada.
fn is_read_only(req: &Request) -> bool {
    matches!(
        req,
        Request::DriverStatus | Request::TaskManagerStatus | Request::AdminStartupStatus
    )
}

/// Atende um pedido privilegiado. `caller` identifica quem pediu (personificação do pipe).
pub fn handle(caller: &Caller, req: Request) -> Response {
    if is_read_only(&req) {
        return match req {
            Request::DriverStatus => Response::Driver(driver::status()),
            Request::TaskManagerStatus => Response::TaskManager(taskmgr::status()),
            _ => Response::AdminStartup(admin::status()),
        };
    }
    if let Err(error) = caller.authorize() {
        return Response::Failed { error };
    }
    let sid = caller.sid();
    bounded(timeout_of(&req), move || act(req, sid))
}

fn timeout_of(req: &Request) -> Duration {
    match req {
        Request::FindHandles { .. } => SCAN_TIMEOUT,
        Request::ForceDelete { .. } => FORCE_TIMEOUT,
        Request::DriverInstall => INSTALL_TIMEOUT,
        _ => ACTION_TIMEOUT,
    }
}

/// Uma ação privilegiada por vez: uma ação que passou do prazo ainda roda na thread,
/// então sem isso um cliente autorizado empilharia threads.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Libera a vaga quando a thread da ação termina (mesmo após o prazo).
struct Slot;

impl Slot {
    fn take() -> Option<Self> {
        IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then_some(Self)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// Roda a ação numa thread com prazo. Passou do prazo: `Timeout`; a thread termina sozinha.
fn bounded(timeout: Duration, run: impl FnOnce() -> Response + Send + 'static) -> Response {
    let Some(slot) = Slot::take() else {
        return failed(ActionErrorKind::Unavailable, "Outra ação privilegiada está em andamento.");
    };
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().spawn(move || {
        let _slot = slot;
        let _ = tx.send(run());
    });
    if spawned.is_err() {
        return failed(
            ActionErrorKind::Failed,
            "Não foi possível iniciar a operação.",
        );
    }
    match rx.recv_timeout(timeout) {
        Ok(response) => response,
        Err(_) => failed(ActionErrorKind::Timeout, "A operação demorou demais."),
    }
}

fn failed(kind: ActionErrorKind, detail: &str) -> Response {
    Response::Failed {
        error: ActionError::new(kind, detail),
    }
}

fn act(req: Request, sid: Option<String>) -> Response {
    let result = match req {
        Request::DiskDetails { index } => disk::details(index).map(Response::DiskDetails),
        Request::Terminate { target, tree } => terminate(target, tree).map(|()| Response::Ok),
        Request::Priority { target, level } => set_priority(target, level).map(|()| Response::Ok),
        Request::Efficiency { target, on } => set_efficiency(target, on).map(|()| Response::Ok),
        Request::Suspend { target, suspend } => {
            suspend_process(target, suspend).map(|()| Response::Ok)
        }
        Request::ApplyRule {
            target,
            priority,
            efficiency,
        } => apply_rule(target, priority, efficiency).map(|()| Response::Ok),
        Request::ControlService { name, op } => control_service(&name, op).map(|()| Response::Ok),
        Request::ServiceStartType { name, start } => {
            service_start_type(&name, start).map(|()| Response::Ok)
        }
        Request::CloseConnection {
            local_address,
            local_port,
            remote_address,
            remote_port,
        } => close_connection(&local_address, local_port, &remote_address, remote_port)
            .map(|()| Response::Ok),
        Request::FindHandles { paths } => find_handles(&paths).map(Response::Handles),
        Request::ForceDelete { paths, kill } => {
            delete_forced(&paths, kill, sid.as_deref()).map(|results| Response::ForceDeleted { results })
        }
        Request::SetStartup { name, source, enabled } => set_startup(&name, &source, enabled).map(|()| Response::Ok),
        Request::SensorSnapshot => Ok(Response::Sensors(sensors::sensor_snapshot())),
        Request::NetworkSnapshot => crate::network::snapshot().map(Response::Network),
        Request::DriverInstall => driver::install().map(|()| Response::Driver(driver::status())),
        Request::TaskManagerEnable => taskmgr::enable().map(|()| Response::Ok),
        Request::TaskManagerDisable => taskmgr::disable().map(|()| Response::Ok),
        Request::AdminStartupEnable => admin_startup_enable(sid.as_deref()).map(|()| Response::Ok),
        Request::AdminStartupDisable => admin::disable().map(|()| Response::Ok),
        _ => Err(ActionError::new(
            ActionErrorKind::Unsupported,
            "Operação ainda não disponível neste serviço.",
        )),
    };
    result.unwrap_or_else(|error| Response::Failed { error })
}

fn key(target: ProcessRef) -> ProcessKey {
    ProcessKey {
        pid: target.pid,
        birth: target.birth,
    }
}

fn terminate(target: ProcessRef, tree: bool) -> Result<(), ActionError> {
    let key = key(target);
    let outcome = if tree {
        actions::terminate_tree(key).map(|_| ())
    } else {
        actions::terminate(key)
    };
    outcome.map_err(|e| process_error(key, e))
}

fn set_priority(target: ProcessRef, level: PriorityLevel) -> Result<(), ActionError> {
    let key = key(target);
    actions::set_priority(key, priority_class(level)).map_err(|e| process_error(key, e))
}

fn set_efficiency(target: ProcessRef, on: bool) -> Result<(), ActionError> {
    let key = key(target);
    actions::set_efficiency(key, on).map_err(|e| process_error(key, e))
}

fn suspend_process(target: ProcessRef, suspend: bool) -> Result<(), ActionError> {
    let key = key(target);
    let outcome = if suspend {
        actions::suspend(key)
    } else {
        actions::resume(key)
    };
    outcome.map_err(|e| process_error(key, e))
}

/// Aplica prioridade e/ou eficiência de uma vez (a regra de um processo).
fn apply_rule(
    target: ProcessRef,
    priority: Option<PriorityLevel>,
    efficiency: Option<bool>,
) -> Result<(), ActionError> {
    if let Some(level) = priority {
        set_priority(target, level)?;
    }
    if let Some(on) = efficiency {
        set_efficiency(target, on)?;
    }
    Ok(())
}

fn priority_class(level: PriorityLevel) -> PriorityClass {
    match level {
        PriorityLevel::Idle => PriorityClass::Idle,
        PriorityLevel::BelowNormal => PriorityClass::BelowNormal,
        PriorityLevel::Normal => PriorityClass::Normal,
        PriorityLevel::AboveNormal => PriorityClass::AboveNormal,
        PriorityLevel::High => PriorityClass::High,
        PriorityLevel::Realtime => PriorityClass::Realtime,
    }
}

/// Nome de serviço: não vazio, sem caracteres de controle nem barras.
fn check_service_name(name: &str) -> Result<(), ActionError> {
    let bad = name.is_empty()
        || name.len() > MAX_SERVICE_NAME
        || name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\');
    if bad {
        return Err(ActionError::new(
            ActionErrorKind::Invalid,
            "Nome de serviço inválido.",
        ));
    }
    Ok(())
}

/// Serviço do próprio BuscaUltra e os essenciais do Windows não são alterados.
fn check_service_allowed(name: &str) -> Result<(), ActionError> {
    if name.eq_ignore_ascii_case(SERVICE_NAME) {
        return Err(refused(Refusal::OwnService));
    }
    if PROTECTED_SERVICES
        .iter()
        .any(|p| name.eq_ignore_ascii_case(p))
    {
        return Err(ActionError::new(
            ActionErrorKind::Refused,
            "Serviço essencial do Windows: não pode ser alterado.",
        ));
    }
    Ok(())
}

fn control_service(name: &str, op: ServiceOp) -> Result<(), ActionError> {
    check_service_name(name)?;
    check_service_allowed(name)?;
    let action = match op {
        ServiceOp::Start => ServiceAction::Start,
        ServiceOp::Stop => ServiceAction::Stop,
        ServiceOp::Restart => ServiceAction::Restart,
    };
    ServicesCollector::default()
        .control(name, action)
        .map_err(sys_error)
}

fn service_start_type(name: &str, start: ServiceStartKind) -> Result<(), ActionError> {
    check_service_name(name)?;
    check_service_allowed(name)?;
    let start = match start {
        ServiceStartKind::Automatic => StartType::Automatic,
        ServiceStartKind::AutomaticDelayed => StartType::AutomaticDelayed,
        ServiceStartKind::Manual => StartType::Manual,
        ServiceStartKind::Disabled => StartType::Disabled,
    };
    ServicesCollector::default()
        .control(name, ServiceAction::SetStartType(start))
        .map_err(sys_error)
}

/// Item de inicialização da máquina. O item é procurado numa lista nova, e os da conta do usuário
/// ficam de fora: aqui o "usuário atual" seria o SYSTEM.
fn set_startup(name: &str, source: &str, enabled: bool) -> Result<(), ActionError> {
    let entry = StartupCollector
        .sample()
        .into_iter()
        .find(|e| e.source.is_machine_wide() && e.source.id() == source && e.name == name)
        .ok_or_else(|| ActionError::new(ActionErrorKind::NotFound, "Item de inicialização não encontrado."))?;
    startup::set_enabled(&entry, enabled).map_err(sys_error)
}

fn endpoint(address: &str, port: u16) -> Result<SocketAddr, ActionError> {
    let ip: IpAddr = address
        .parse()
        .map_err(|_| ActionError::new(ActionErrorKind::Invalid, "Endereço de conexão inválido."))?;
    Ok(SocketAddr::new(ip, port))
}

/// Fecha uma conexão TCP. A conexão é procurada numa amostra nova (PID e 4-tupla),
/// então um pedido com endereço inventado não age sobre nada.
fn close_connection(
    local_address: &str,
    local_port: u16,
    remote_address: &str,
    remote_port: u16,
) -> Result<(), ActionError> {
    let local = endpoint(local_address, local_port)?;
    let remote = endpoint(remote_address, remote_port)?;
    let conns = ConnectionsCollector.sample().map_err(sys_error)?;
    let conn = conns
        .iter()
        .find(|c| c.local == local && c.remote == Some(remote))
        .ok_or_else(|| ActionError::new(ActionErrorKind::NotFound, "A conexão não existe mais."))?;
    // Conexão de processo protegido ou do próprio BuscaUltra: não é fechada.
    if conn.pid == std::process::id() {
        return Err(refused(Refusal::OwnApp));
    }
    if conn.pid <= 4 {
        return Err(refused(Refusal::Protected));
    }
    check_connection_image(conn.pid)?;
    close_tcp(conn).map_err(sys_error)
}

/// Mesma recusa de imagem das ações de processo (lsass, csrss, o próprio serviço...).
fn check_connection_image(pid: u32) -> Result<(), ActionError> {
    let processes = ProcessCollector::default().sample().map_err(sys_error)?;
    // ponytail: amostra completa só para achar a imagem; se virar gargalo, consultar por PID.
    let image = processes.iter().find(|p| p.key.pid == pid).map(|p| p.name.clone());
    match image.as_deref().and_then(actions::image_refusal) {
        Some(refusal) => Err(refused(refusal)),
        None => Ok(()),
    }
}

fn check_paths(paths: &[String]) -> Result<(), ActionError> {
    let valid = !paths.is_empty()
        && paths.len() <= MAX_PATHS
        && paths
            .iter()
            .all(|p| !p.is_empty() && p.len() <= MAX_PATH_CHARS && Path::new(p).is_absolute());
    if !valid {
        return Err(ActionError::new(
            ActionErrorKind::Invalid,
            "Caminhos inválidos para a busca de uso.",
        ));
    }
    Ok(())
}

fn find_handles(paths: &[String]) -> Result<HandleReport, ActionError> {
    check_paths(paths)?;
    let mut holders = Vec::new();
    for path in paths {
        let report = filelock::who_uses(Path::new(path)).map_err(sys_error)?;
        holders.extend(report.holders.into_iter().map(|h| {
            HandleHolder {
                pid: h.pid,
                name: h.name,
                path: h
                    .image_path
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            }
        }));
    }
    holders.sort_by_key(|h| h.pid);
    holders.dedup_by_key(|h| h.pid);
    Ok(HandleReport { holders })
}

/// Exclusão permanente à força. Autorização já conferida em `handle`. Pastas da instalação e do
/// sistema são recusadas dentro de `force_delete::run`, não só na interface.
fn delete_forced(paths: &[String], kill: bool, sid: Option<&str>) -> Result<Vec<ForceOutcome>, ActionError> {
    if paths.is_empty() || paths.len() > force_delete::MAX_PATHS {
        return Err(ActionError::new(
            ActionErrorKind::Invalid,
            "Quantidade de caminhos inválida para a exclusão forçada.",
        ));
    }
    let install = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let guard = Guard::new(install.as_deref(), sid.map(str::to_owned));
    Ok(force_delete::run(paths, kill, &guard, &WinSteps::new()))
}

/// Início como administrador para quem fez o pedido (o SID do cliente, não o do dono).
fn admin_startup_enable(sid: Option<&str>) -> Result<(), ActionError> {
    let sid = sid.ok_or_else(|| {
        ActionError::new(ActionErrorKind::Unavailable, "Não foi possível identificar quem fez o pedido.")
    })?;
    admin::enable(sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_snapshot_starts_a_privileged_session_so_it_needs_authorization() {
        assert!(!is_read_only(&Request::NetworkSnapshot));
    }

    #[test]
    fn startup_items_of_the_user_are_not_changed_as_system() {
        let error = set_startup("OneDrive", "usuario_run", false).unwrap_err();
        assert_eq!(error.kind, ActionErrorKind::NotFound);
    }

    #[test]
    fn driver_install_gets_more_time_than_its_download() {
        assert!(timeout_of(&Request::DriverInstall) > Duration::from_secs(120));
    }

    #[test]
    fn second_privileged_action_is_refused_until_the_first_ends() {
        let first = Slot::take();
        assert!(first.is_some());
        assert!(Slot::take().is_none(), "ação em voo bloqueia a seguinte");
        drop(first);
        assert!(Slot::take().is_some(), "a vaga volta quando a ação termina");
    }
}
