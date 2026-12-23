//! Serviços do Windows pelo Service Control Manager. O status de todos vem de uma chamada
//! `EnumServicesStatusExW`; a configuração (tipo de início, caminho, conta, descrição) custa
//! várias chamadas por serviço, então fica em cache por 60 s.

use std::collections::HashMap;
use std::mem::{size_of, size_of_val};
use std::slice;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegLoadMUIStringW, RegOpenKeyExW};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService, ENUM_SERVICE_STATUS_PROCESSW, ENUM_SERVICE_TYPE, EnumServicesStatusExW,
    OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfig2W, QueryServiceConfigW, QueryServiceStatusEx, SC_ENUM_PROCESS_INFO, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG, SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
    SERVICE_CONFIG_DESCRIPTION, SERVICE_CONTROL_STOP, SERVICE_DELAYED_AUTO_START_INFO, SERVICE_DESCRIPTIONW, SERVICE_ERROR, SERVICE_NO_CHANGE,
    SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_START, SERVICE_START_TYPE, SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STATUS_PROCESS, SERVICE_STOP,
    SERVICE_WIN32, StartServiceW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::error::SysError;
use crate::process::identity::win32_code;

const CONFIG_TTL: Duration = Duration::from_secs(60);
const STOP_TIMEOUT: Duration = Duration::from_secs(20);
const STOP_POLL: Duration = Duration::from_millis(200);
/// Buffer inicial da enumeração em palavras de 64 bits (alinhamento dos ponteiros); cresce se preciso.
const ENUM_WORDS: usize = 32 * 1024;
/// `QueryServiceConfigW` documenta 8 KiB como máximo, strings incluídas.
const CONFIG_WORDS: usize = 1024;
const MUI_BUF_UNITS: usize = 2048;

const ERROR_MORE_DATA: u32 = 234;
const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
/// Parar um serviço que já está parado.
const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
/// Código do Windows para "o serviço não respondeu a tempo" (espera de parada).
const ERROR_SERVICE_REQUEST_TIMEOUT: u32 = 1053;

const SERVICE_AUTO_START: u32 = 2;
const SERVICE_DEMAND_START: u32 = 3;
const SERVICE_DISABLED: u32 = 4;
const SERVICE_STOPPED_CODE: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Stopped,
    StartPending,
    StopPending,
    Running,
    PausePending,
    Paused,
    ContinuePending,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartType {
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// Nome interno (chave para as ações).
    pub name: String,
    pub display_name: String,
    /// Descrição (MUI quando houver).
    pub description: String,
    pub state: ServiceState,
    pub start_type: StartType,
    /// 0 quando parado.
    pub pid: u32,
    pub account: String,
    pub image_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    SetStartType(StartType),
}

/// Amostra da lista. Com `error`, a lista é parcial (ou vazia) e a falha vai para a interface.
pub struct Sample {
    pub services: Vec<Service>,
    pub error: Option<SysError>,
}

/// Coletor da lista de serviços, com o cache de configuração.
#[derive(Default)]
pub struct ServicesCollector {
    configs: HashMap<String, Config>,
    loaded_at: Option<Instant>,
}

impl ServicesCollector {
    /// Todos os serviços Win32, ordenados pelo nome de exibição.
    pub fn sample(&mut self) -> Sample {
        let scm = match open_scm(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) {
            Ok(scm) => scm,
            Err(error) => return Sample { services: Vec::new(), error: Some(error) },
        };
        if self.loaded_at.is_none_or(|t| t.elapsed() > CONFIG_TTL) {
            self.configs.clear();
            self.loaded_at = Some(Instant::now());
        }
        let (mut services, error) = self.enumerate(&scm);
        services.sort_by_cached_key(|s| s.display_name.to_lowercase());
        Sample { services, error }
    }

    /// Inicia, para, reinicia (espera a parada) ou muda o tipo de início de um serviço.
    pub fn control(&mut self, name: &str, action: ServiceAction) -> Result<(), SysError> {
        let scm = open_scm(SC_MANAGER_CONNECT)?;
        match action {
            ServiceAction::Start => start(&scm, name),
            ServiceAction::Stop => stop(&scm, name, false),
            ServiceAction::Restart => stop(&scm, name, true).and_then(|()| start(&scm, name)),
            ServiceAction::SetStartType(start) => self.set_start_type(&scm, name, start),
        }
    }

    fn enumerate(&mut self, scm: &Handle) -> (Vec<Service>, Option<SysError>) {
        let mut out = Vec::new();
        let mut resume = 0u32;
        let mut words = vec![0u64; ENUM_WORDS];
        loop {
            let (mut needed, mut count) = (0u32, 0u32);
            let result = unsafe {
                EnumServicesStatusExW(
                    scm.0,
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    Some(as_bytes_mut(&mut words)),
                    &mut needed,
                    &mut count,
                    Some(&mut resume),
                    PCWSTR::null(),
                )
            };
            // SAFETY: o Windows devolveu `count` entradas inteiras dentro do buffer.
            let entries = unsafe { slice::from_raw_parts(words.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) };
            out.extend(entries.iter().map(|entry| self.describe(scm, entry)));
            match result {
                Ok(()) => return (out, None),
                Err(error) if win32_code(&error) == ERROR_MORE_DATA => words.resize(needed.div_ceil(8) as usize + 1024, 0),
                Err(error) => return (out, Some(os("EnumServicesStatusExW", error))),
            }
        }
    }

    fn describe(&mut self, scm: &Handle, entry: &ENUM_SERVICE_STATUS_PROCESSW) -> Service {
        // SAFETY: ponteiros da enumeração, válidos enquanto o buffer existe (aqui).
        let name = unsafe { pwstr(entry.lpServiceName) }.unwrap_or_default();
        let display_name = unsafe { pwstr(entry.lpDisplayName) }.unwrap_or_else(|| name.clone());
        let status = &entry.ServiceStatusProcess;
        let config = self.config(scm, &name);
        Service {
            display_name,
            description: config.description.clone(),
            state: state_of(status.dwCurrentState.0),
            start_type: config.start_type,
            pid: status.dwProcessId,
            account: config.account.clone(),
            image_path: config.path.clone(),
            name,
        }
    }

    fn config(&mut self, scm: &Handle, name: &str) -> &Config {
        self.configs.entry(name.to_owned()).or_insert_with(|| query_config(scm, name).unwrap_or_else(Config::unreadable))
    }

    fn set_start_type(&mut self, scm: &Handle, name: &str, start: StartType) -> Result<(), SysError> {
        let code = match start {
            StartType::Automatic | StartType::AutomaticDelayed => SERVICE_AUTO_START,
            StartType::Manual => SERVICE_DEMAND_START,
            StartType::Disabled => SERVICE_DISABLED,
            StartType::Unknown => return Err(SysError::Unsupported),
        };
        let svc = open_service(scm, name, SERVICE_CHANGE_CONFIG)?;
        unsafe {
            ChangeServiceConfigW(
                svc.0,
                ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                SERVICE_START_TYPE(code),
                SERVICE_ERROR(SERVICE_NO_CHANGE),
                PCWSTR::null(),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )
        }
        .map_err(|e| os("ChangeServiceConfigW", e))?;
        if matches!(start, StartType::Automatic | StartType::AutomaticDelayed) {
            let info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: (start == StartType::AutomaticDelayed).into() };
            unsafe { ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&info as *const SERVICE_DELAYED_AUTO_START_INFO).cast())) }
                .map_err(|e| os("ChangeServiceConfig2W", e))?;
        }
        self.configs.remove(name);
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct Config {
    description: String,
    start_type: StartType,
    path: String,
    account: String,
}

impl Config {
    fn unreadable() -> Self {
        Self { description: String::new(), start_type: StartType::Unknown, path: String::new(), account: String::new() }
    }
}

/// Fecha um handle do SCM ou de serviço ao sair de escopo.
struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

/// Fecha uma chave do registro ao sair de escopo.
struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Erro do Windows traduzido: serviço inexistente vira `NotFound`; acesso negado, `AccessDenied`.
fn os(call: &'static str, error: windows::core::Error) -> SysError {
    match win32_code(&error) {
        ERROR_SERVICE_DOES_NOT_EXIST => SysError::NotFound,
        code => SysError::from_win32(call, code),
    }
}

fn open_scm(access: u32) -> Result<Handle, SysError> {
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }.map(Handle).map_err(|e| os("OpenSCManagerW", e))
}

fn open_service(scm: &Handle, name: &str, access: u32) -> Result<Handle, SysError> {
    let w = wide(name);
    unsafe { OpenServiceW(scm.0, PCWSTR(w.as_ptr()), access) }.map(Handle).map_err(|e| os("OpenServiceW", e))
}

fn start(scm: &Handle, name: &str) -> Result<(), SysError> {
    let svc = open_service(scm, name, SERVICE_START)?;
    unsafe { StartServiceW(svc.0, None) }.map_err(|e| os("StartServiceW", e))
}

/// Pede a parada; com `wait`, espera até o serviço estar parado (antes de reiniciar).
fn stop(scm: &Handle, name: &str, wait: bool) -> Result<(), SysError> {
    let svc = open_service(scm, name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let mut status = SERVICE_STATUS::default();
    match unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) } {
        // Já parado: nada a pedir, e a espera abaixo confirma o estado.
        Ok(()) => {}
        Err(e) if win32_code(&e) == ERROR_SERVICE_NOT_ACTIVE => {}
        Err(e) => return Err(os("ControlService", e)),
    }
    if !wait {
        return Ok(());
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    while Instant::now() < deadline {
        if current_state(&svc)? == SERVICE_STOPPED_CODE {
            return Ok(());
        }
        std::thread::sleep(STOP_POLL);
    }
    Err(SysError::Os { call: "ControlService", code: ERROR_SERVICE_REQUEST_TIMEOUT })
}

fn current_state(svc: &Handle) -> Result<u32, SysError> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    // SAFETY: `status` tem o tamanho exato de SERVICE_STATUS_PROCESS e vive até o fim da chamada.
    let bytes = unsafe { slice::from_raw_parts_mut((&mut status as *mut SERVICE_STATUS_PROCESS).cast::<u8>(), size_of::<SERVICE_STATUS_PROCESS>()) };
    let mut needed = 0u32;
    unsafe { QueryServiceStatusEx(svc.0, SC_STATUS_PROCESS_INFO, Some(bytes), &mut needed) }.map_err(|e| os("QueryServiceStatusEx", e))?;
    Ok(status.dwCurrentState.0)
}

fn query_config(scm: &Handle, name: &str) -> Option<Config> {
    let svc = open_service(scm, name, SERVICE_QUERY_CONFIG).ok()?;
    let words = basic_config(&svc)?;
    // SAFETY: `words` está alinhado a 64 bits e é maior que a estrutura; os ponteiros dela apontam
    // para o próprio buffer, lido antes de `words` sair de escopo.
    let c = unsafe { &*words.as_ptr().cast::<QUERY_SERVICE_CONFIGW>() };
    let delayed = query_config2(&svc, SERVICE_CONFIG_DELAYED_AUTO_START_INFO).is_some_and(|w| {
        let info = unsafe { &*w.as_ptr().cast::<SERVICE_DELAYED_AUTO_START_INFO>() };
        info.fDelayedAutostart.as_bool()
    });
    Some(Config {
        start_type: start_type_of(c.dwStartType.0, delayed),
        path: unsafe { pwstr(c.lpBinaryPathName) }.unwrap_or_default(),
        account: unsafe { pwstr(c.lpServiceStartName) }.unwrap_or_default(),
        description: description(&svc, name),
    })
}

/// Descrição no idioma da interface quando o serviço tem recurso MUI; senão a do próprio SCM.
fn description(svc: &Handle, name: &str) -> String {
    mui_description(name)
        .or_else(|| {
            let words = query_config2(svc, SERVICE_CONFIG_DESCRIPTION)?;
            // SAFETY: mesma regra de `query_config`: ponteiro dentro de `words`, lido agora.
            let d = unsafe { &*words.as_ptr().cast::<SERVICE_DESCRIPTIONW>() };
            unsafe { pwstr(d.lpDescription) }
        })
        .unwrap_or_default()
}

fn mui_description(name: &str) -> Option<String> {
    let path = wide(&format!(r"SYSTEM\CurrentControlSet\Services\{name}"));
    let mut hkey = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(path.as_ptr()), None, KEY_READ, &mut hkey) }.ok().ok()?;
    let key = RegKey(hkey);
    let value = wide("Description");
    let mut buf = vec![0u16; MUI_BUF_UNITS];
    let mut len = 0u32;
    let result = unsafe {
        RegLoadMUIStringW(key.0, PCWSTR(value.as_ptr()), Some(PWSTR(buf.as_mut_ptr())), (buf.len() * size_of::<u16>()) as u32, Some(&mut len), 0, PCWSTR::null())
    };
    let text = from_wide(&buf);
    (result == ERROR_SUCCESS && !text.is_empty()).then_some(text)
}

fn basic_config(svc: &Handle) -> Option<Vec<u64>> {
    let mut words = vec![0u64; CONFIG_WORDS];
    let mut needed = 0u32;
    unsafe { QueryServiceConfigW(svc.0, Some(words.as_mut_ptr().cast()), (words.len() * size_of::<u64>()) as u32, &mut needed) }.ok()?;
    Some(words)
}

fn query_config2(svc: &Handle, level: SERVICE_CONFIG) -> Option<Vec<u64>> {
    // Sem buffer, a primeira chamada só informa o tamanho.
    let mut needed = 0u32;
    let _ = unsafe { QueryServiceConfig2W(svc.0, level, None, &mut needed) };
    if needed == 0 {
        return None;
    }
    let mut words = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
    unsafe { QueryServiceConfig2W(svc.0, level, Some(as_bytes_mut(&mut words)), &mut needed) }.ok()?;
    Some(words)
}

fn state_of(code: u32) -> ServiceState {
    match code {
        1 => ServiceState::Stopped,
        2 => ServiceState::StartPending,
        3 => ServiceState::StopPending,
        4 => ServiceState::Running,
        5 => ServiceState::ContinuePending,
        6 => ServiceState::PausePending,
        7 => ServiceState::Paused,
        _ => ServiceState::Unknown,
    }
}

/// Tipo de início do registro/SCM. `delayed` só vale para início automático.
fn start_type_of(code: u32, delayed: bool) -> StartType {
    match code {
        SERVICE_AUTO_START if delayed => StartType::AutomaticDelayed,
        SERVICE_AUTO_START => StartType::Automatic,
        SERVICE_DEMAND_START => StartType::Manual,
        SERVICE_DISABLED => StartType::Disabled,
        _ => StartType::Unknown,
    }
}

/// Lê uma string terminada em nulo de ponteiro do Windows.
///
/// # Safety
/// `p` precisa apontar para uma string UTF-16 válida (ou ser nulo).
unsafe fn pwstr(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: quem chama garante a string terminada em nulo.
    let s = unsafe { p.to_string() }.ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn from_wide(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end]).trim().to_owned()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn as_bytes_mut(words: &mut [u64]) -> &mut [u8] {
    // SAFETY: cada u64 ocupa 8 bytes válidos e a fatia de bytes cobre exatamente essa memória.
    unsafe { slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), size_of_val(words)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_flag_only_applies_to_automatic_starts() {
        assert_eq!(start_type_of(SERVICE_AUTO_START, true), StartType::AutomaticDelayed);
        assert_eq!(start_type_of(SERVICE_AUTO_START, false), StartType::Automatic);
        assert_eq!(start_type_of(SERVICE_DEMAND_START, true), StartType::Manual);
        assert_eq!(start_type_of(SERVICE_DISABLED, false), StartType::Disabled);
    }

    #[test]
    fn scm_state_codes_map_to_states() {
        assert_eq!(state_of(4), ServiceState::Running);
        assert_eq!(state_of(1), ServiceState::Stopped);
        assert_eq!(state_of(99), ServiceState::Unknown);
    }

    #[test]
    fn lists_services_without_changing_them() {
        // Só leitura: deve haver pelo menos um serviço em execução numa máquina Windows.
        let services = ServicesCollector::default().sample().services;
        assert!(services.iter().any(|s| s.state == ServiceState::Running));
    }

    #[test]
    fn actions_on_a_missing_service_say_not_found() {
        // Nome que nenhum serviço real tem: nada é alterado.
        let name = format!("BuscaUltraInexistente{}", std::process::id());
        let mut collector = ServicesCollector::default();
        assert_eq!(collector.control(&name, ServiceAction::Start), Err(SysError::NotFound));
        assert_eq!(collector.control(&name, ServiceAction::SetStartType(StartType::Manual)), Err(SysError::NotFound));
    }

    #[test]
    fn unknown_start_type_is_refused_before_touching_the_service() {
        let mut collector = ServicesCollector::default();
        assert_eq!(collector.control("Dnscache", ServiceAction::SetStartType(StartType::Unknown)), Err(SysError::Unsupported));
    }
}
