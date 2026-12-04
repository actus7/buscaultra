//! Menu de contexto e barra de ação da aba Serviços. Funções puras: a interface só desenha o
//! resultado e aplica a escolha (`services.rs`). Todas as ações aparecem no menu; as que não se
//! aplicam ao serviço escolhido ficam desabilitadas.

use std::path::Path;

use buscaultra_sys::services::{Service, ServiceState, StartType};

use crate::theme::icon;
use crate::widgets::{Action, MenuEntry, Variant};

/// Tipos de início oferecidos, na ordem do menu.
pub const START_CHOICES: [(StartType, &str); 4] = [
    (StartType::Automatic, "Automático"),
    (StartType::AutomaticDelayed, "Automático (atrasado)"),
    (StartType::Manual, "Manual"),
    (StartType::Disabled, "Desativado"),
];

/// Ação sobre um serviço ou sobre a lista.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceAct {
    Start,
    Stop,
    Restart,
    SetStart(StartType),
    GoToProcess,
    CopyName,
    OpenFolder,
    OpenMsc,
    Properties,
    /// Só da barra: exportar a lista e reabrir como administrador.
    Export,
    Elevate,
}

pub const ID_START: &str = "start";
pub const ID_STOP: &str = "stop";
pub const ID_RESTART: &str = "restart";
pub const ID_MSC: &str = "msc";
pub const ID_EXPORT: &str = "export";
pub const ID_ADMIN: &str = "admin";

const BUSY_REASON: &str = "Aguarde a ação em andamento.";

pub fn is_running(service: &Service) -> bool {
    service.state == ServiceState::Running
}

/// Liga o id de botão da barra à ação correspondente.
pub fn act_for_id(id: &str) -> Option<ServiceAct> {
    Some(match id {
        ID_START => ServiceAct::Start,
        ID_STOP => ServiceAct::Stop,
        ID_RESTART => ServiceAct::Restart,
        ID_MSC => ServiceAct::OpenMsc,
        ID_EXPORT => ServiceAct::Export,
        ID_ADMIN => ServiceAct::Elevate,
        _ => return None,
    })
}

fn entry(id: ServiceAct, label: &'static str, icon: &'static str, shortcut: Option<&'static str>, enabled: bool) -> MenuEntry<ServiceAct> {
    MenuEntry::Item { id, label, icon, shortcut, danger: false, enabled }
}

/// Menu do serviço escolhido. Sem serviço, as ações de serviço aparecem desabilitadas.
pub fn service_menu(service: Option<&Service>) -> Vec<MenuEntry<ServiceAct>> {
    let has = service.is_some();
    let running = service.is_some_and(is_running);
    let stopped = has && !running;
    let start_choices = START_CHOICES
        .iter()
        .map(|&(start, label)| entry(ServiceAct::SetStart(start), label, "", None, has))
        .collect();
    vec![
        entry(ServiceAct::Start, "Iniciar", icon::BOLT, Some("Enter"), stopped),
        MenuEntry::Item { id: ServiceAct::Stop, label: "Parar", icon: icon::CLEAR, shortcut: None, danger: true, enabled: running },
        entry(ServiceAct::Restart, "Reiniciar", icon::BACK, None, running),
        MenuEntry::Separator,
        MenuEntry::Submenu { label: "Tipo de início", icon: icon::OPTIONS, items: start_choices },
        MenuEntry::Separator,
        entry(ServiceAct::GoToProcess, "Ir para o processo", icon::PC, None, service.is_some_and(|s| s.pid != 0)),
        entry(ServiceAct::CopyName, "Copiar nome", icon::COPY, None, has),
        entry(ServiceAct::Properties, "Propriedades", icon::DOC, None, has),
        entry(ServiceAct::OpenFolder, "Abrir local do executável", icon::FOLDER_OPEN, None, service.is_some_and(|s| folder_of(s).is_some())),
        MenuEntry::Separator,
        entry(ServiceAct::OpenMsc, "Abrir no Serviços do Windows", icon::OPTIONS, None, true),
    ]
}

/// Pasta do executável do serviço (sem argumentos e sem aspas), se houver.
pub fn folder_of(service: &Service) -> Option<String> {
    Path::new(image_exe(&service.image_path))
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.display().to_string())
}

/// Caminho do executável em `ImagePath`: entre aspas, ou até o primeiro espaço.
fn image_exe(image: &str) -> &str {
    let image = image.trim();
    match image.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or_default(),
        None => image.split_whitespace().next().unwrap_or_default(),
    }
}

/// Botões da barra: Iniciar, Parar e Reiniciar para a seleção; o motivo de estar desabilitado
/// vai no tooltip. À direita: Serviços do Windows, exportar e administrador (sem privilégio).
pub fn service_actions(service: Option<&Service>, elevated: bool, busy: bool) -> (Vec<Action<'static>>, Vec<Action<'static>>) {
    let busy_reason = busy.then_some(BUSY_REASON);
    let (start_reason, stop_reason) = match service {
        _ if busy_reason.is_some() => (busy_reason, busy_reason),
        None => (Some("Selecione um serviço da lista."), Some("Selecione um serviço da lista.")),
        Some(s) if is_running(s) => (Some("O serviço já está em execução."), None),
        Some(_) => (None, Some("O serviço já está parado.")),
    };
    let leading = vec![
        action(ID_START, "Iniciar", icon::BOLT, Variant::Primary, start_reason, Some("Enter")),
        action(ID_STOP, "Parar", icon::CLEAR, Variant::Danger, stop_reason, None),
        action(ID_RESTART, "Reiniciar", icon::BACK, Variant::Secondary, stop_reason, None),
    ];
    let mut trailing = vec![
        action(ID_MSC, "Serviços do Windows", icon::OPTIONS, Variant::Ghost, None, None),
        action(ID_EXPORT, "Exportar lista", icon::DOC, Variant::Ghost, None, None),
    ];
    if !elevated {
        trailing.push(action(ID_ADMIN, "Administrador", icon::LOCK, Variant::Ghost, None, None));
    }
    (leading, trailing)
}

fn action(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    variant: Variant,
    reason: Option<&'static str>,
    shortcut: Option<&'static str>,
) -> Action<'static> {
    Action { id, label, icon, variant, enabled: reason.is_none(), disabled_reason: reason, shortcut }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(state: ServiceState, pid: u32) -> Service {
        Service {
            name: "Dnscache".into(),
            display_name: "Cliente DNS".into(),
            description: String::new(),
            state,
            start_type: StartType::Automatic,
            pid,
            account: String::new(),
            image_path: r"C:\Windows\System32\svchost.exe -k NetworkService".into(),
        }
    }

    fn enabled_of(menu: &[MenuEntry<ServiceAct>], wanted: ServiceAct) -> Option<bool> {
        menu.iter().find_map(|entry| match entry {
            MenuEntry::Item { id, enabled, .. } if *id == wanted => Some(*enabled),
            _ => None,
        })
    }

    #[test]
    fn no_selection_lists_every_action_disabled_except_the_console() {
        let menu = service_menu(None);
        assert_eq!(enabled_of(&menu, ServiceAct::Start), Some(false));
        assert_eq!(enabled_of(&menu, ServiceAct::Properties), Some(false));
        assert_eq!(enabled_of(&menu, ServiceAct::OpenMsc), Some(true));
    }

    #[test]
    fn running_service_enables_stop_as_danger_and_disables_start() {
        let s = service(ServiceState::Running, 4242);
        let menu = service_menu(Some(&s));
        assert!(matches!(menu[1], MenuEntry::Item { id: ServiceAct::Stop, danger: true, enabled: true, .. }));
        assert_eq!(enabled_of(&menu, ServiceAct::Start), Some(false));
        assert_eq!(enabled_of(&menu, ServiceAct::GoToProcess), Some(true));
    }

    #[test]
    fn stopped_service_without_pid_enables_start_and_disables_process_jump() {
        let s = service(ServiceState::Stopped, 0);
        let menu = service_menu(Some(&s));
        assert_eq!(enabled_of(&menu, ServiceAct::Start), Some(true));
        assert_eq!(enabled_of(&menu, ServiceAct::Stop), Some(false));
        assert_eq!(enabled_of(&menu, ServiceAct::GoToProcess), Some(false));
    }

    #[test]
    fn bar_disables_start_while_running_and_stop_with_reason() {
        let s = service(ServiceState::Running, 1);
        let (leading, _) = service_actions(Some(&s), true, false);
        assert!(!leading[0].enabled);
        assert_eq!(leading[0].disabled_reason, Some("O serviço já está em execução."));
        assert!(leading[1].enabled);
    }

    #[test]
    fn folder_of_ignores_quotes_and_arguments() {
        let mut s = service(ServiceState::Stopped, 0);
        s.image_path = r#""C:\Programas\App\app.exe" --service"#.into();
        assert_eq!(folder_of(&s).as_deref(), Some(r"C:\Programas\App"));
        s.image_path = r"C:\Windows\System32\svchost.exe -k NetworkService".into();
        assert_eq!(folder_of(&s).as_deref(), Some(r"C:\Windows\System32"));
        s.image_path = String::new();
        assert_eq!(folder_of(&s), None);
    }
}
