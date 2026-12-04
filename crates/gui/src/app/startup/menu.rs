//! Menu de contexto e barra de ação da Inicialização. Funções puras: a interface só desenha o
//! resultado e aplica a escolha (`startup.rs`). Todas as ações aparecem; as que não se aplicam
//! à seleção ficam desabilitadas, com o motivo na barra.

use std::path::Path;

use buscaultra_sys::startup::{self, StartupEntry};

use super::rows::can_toggle;
use crate::theme::icon;
use crate::widgets::{Action, MenuEntry, Variant};

/// Ação escolhida no menu, na barra ou pelo teclado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartupAct {
    Refresh,
    /// Inverte o estado dos itens selecionados (pelo primeiro).
    Toggle,
    /// Só desabilita (Delete), com confirmação.
    Disable,
    OpenLocation,
    FindExecutable,
    Properties,
    CopyCommand,
    CopyName,
    Export,
    ReopenAdmin,
}

pub const ID_TOGGLE: &str = "toggle";
pub const ID_LOCATION: &str = "location";
pub const ID_ADMIN: &str = "admin";
pub const ID_REFRESH: &str = "refresh";
pub const ID_EXPORT: &str = "export";

const BUSY_REASON: &str = "Aguarde a ação em andamento.";

/// Liga o id de botão da barra à ação correspondente.
pub fn act_for_id(id: &str) -> Option<StartupAct> {
    Some(match id {
        ID_TOGGLE => StartupAct::Toggle,
        ID_LOCATION => StartupAct::OpenLocation,
        ID_REFRESH => StartupAct::Refresh,
        ID_EXPORT => StartupAct::Export,
        ID_ADMIN => StartupAct::ReopenAdmin,
        _ => return None,
    })
}

/// O item, só quando exatamente um está selecionado.
fn single(items: &[StartupEntry]) -> Option<&StartupEntry> {
    match items {
        [one] => Some(one),
        _ => None,
    }
}

/// Pasta do executável (ou da própria pasta de inicialização), se houver caminho conhecido.
fn folder_of(item: &StartupEntry) -> Option<String> {
    startup::location(item)
        .as_deref()
        .and_then(Path::parent)
        .map(|dir| dir.display().to_string())
}

fn toggle_label(items: &[StartupEntry]) -> &'static str {
    match items.first() {
        Some(first) if first.enabled => "Desabilitar",
        _ => "Habilitar",
    }
}

/// Atalho exibido: Delete desabilita; Enter habilita.
fn toggle_shortcut(items: &[StartupEntry]) -> &'static str {
    match items.first() {
        Some(first) if first.enabled => "Del",
        _ => "Enter",
    }
}

/// Motivo de Habilitar/Desabilitar não se aplicar (`None` = pode).
fn toggle_reason(items: &[StartupEntry], busy: bool) -> Option<&'static str> {
    if busy {
        return Some(BUSY_REASON);
    }
    if items.is_empty() {
        return Some("Selecione um item da lista.");
    }
    if !items.iter().any(|item| can_toggle(item.source)) {
        return Some("Este tipo de item não pode ser alterado aqui.");
    }
    None
}

/// Motivo de "Abrir local" não se aplicar: precisa de um único item com local conhecido.
fn location_reason(items: &[StartupEntry], busy: bool) -> Option<&'static str> {
    if busy {
        return Some(BUSY_REASON);
    }
    match single(items) {
        None => Some("Selecione um único item."),
        Some(item) if startup::location(item).is_none() => Some("Este item não tem local conhecido."),
        Some(_) => None,
    }
}

fn entry(id: StartupAct, label: &'static str, icon: &'static str, shortcut: Option<&'static str>, enabled: bool) -> MenuEntry<StartupAct> {
    MenuEntry::Item { id, label, icon, shortcut, danger: false, enabled }
}

/// Menu da seleção. Sem seleção, as ações de item aparecem desabilitadas.
pub fn startup_menu(items: &[StartupEntry], elevated: bool, busy: bool) -> Vec<MenuEntry<StartupAct>> {
    let one = single(items);
    vec![
        entry(StartupAct::Toggle, toggle_label(items), icon::CHECK, Some(toggle_shortcut(items)), toggle_reason(items, busy).is_none()),
        entry(StartupAct::OpenLocation, "Abrir local", icon::FOLDER_OPEN, None, location_reason(items, busy).is_none()),
        entry(StartupAct::FindExecutable, "Buscar executável", icon::SEARCH, None, one.is_some_and(|i| folder_of(i).is_some())),
        entry(StartupAct::Properties, "Propriedades", icon::OPTIONS, None, one.is_some()),
        MenuEntry::Separator,
        entry(StartupAct::CopyCommand, "Copiar comando", icon::COPY, None, one.is_some()),
        entry(StartupAct::CopyName, "Copiar nome", icon::COPY, None, one.is_some()),
        MenuEntry::Separator,
        entry(StartupAct::Refresh, "Atualizar", icon::BOLT, None, !busy),
        entry(StartupAct::Export, "Exportar lista…", icon::DOC, None, true),
        entry(StartupAct::ReopenAdmin, "Reabrir como administrador", icon::LOCK, None, !elevated),
    ]
}

/// Botões da barra: Habilitar/Desabilitar (primário) e Abrir local; à direita, atualizar,
/// exportar e, sem privilégio, o botão de administrador. O motivo vai no tooltip.
pub fn startup_actions(items: &[StartupEntry], elevated: bool, busy: bool) -> (Vec<Action<'static>>, Vec<Action<'static>>) {
    let leading = vec![
        action(ID_TOGGLE, toggle_label(items), icon::CHECK, Variant::Primary, toggle_reason(items, busy), Some(toggle_shortcut(items))),
        action(ID_LOCATION, "Abrir local", icon::FOLDER_OPEN, Variant::Secondary, location_reason(items, busy), None),
    ];
    let mut trailing = vec![
        action(ID_REFRESH, "Atualizar", icon::BOLT, Variant::Ghost, busy.then_some(BUSY_REASON), None),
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
    use buscaultra_sys::startup::StartupSource;

    fn run_item(enabled: bool) -> StartupEntry {
        StartupEntry {
            name: "Discord".into(),
            command: r"C:\Discord\Update.exe".into(),
            source: StartupSource::Registry { machine: false, once: false, wow64: false },
            enabled,
        }
    }

    fn run_once(enabled: bool) -> StartupEntry {
        let mut item = run_item(enabled);
        item.source = StartupSource::Registry { machine: false, once: true, wow64: false };
        item
    }

    fn enabled_of(menu: &[MenuEntry<StartupAct>], wanted: StartupAct) -> Option<bool> {
        menu.iter().find_map(|entry| match entry {
            MenuEntry::Item { id, enabled, .. } if *id == wanted => Some(*enabled),
            _ => None,
        })
    }

    #[test]
    fn menu_always_lists_every_action() {
        let menu = startup_menu(&[], false, false);
        for act in [StartupAct::Toggle, StartupAct::Properties, StartupAct::CopyCommand, StartupAct::Export, StartupAct::ReopenAdmin] {
            assert!(enabled_of(&menu, act).is_some(), "falta {act:?}");
        }
    }

    #[test]
    fn empty_selection_disables_item_actions() {
        let menu = startup_menu(&[], true, false);
        assert_eq!(enabled_of(&menu, StartupAct::Toggle), Some(false));
        assert_eq!(enabled_of(&menu, StartupAct::Export), Some(true));
        assert_eq!(enabled_of(&menu, StartupAct::ReopenAdmin), Some(false));
    }

    #[test]
    fn single_enabled_item_offers_disable_and_properties() {
        let menu = startup_menu(&[run_item(true)], true, false);
        assert!(matches!(menu[0], MenuEntry::Item { label: "Desabilitar", enabled: true, .. }));
        assert_eq!(enabled_of(&menu, StartupAct::Properties), Some(true));
    }

    #[test]
    fn multi_selection_keeps_toggle_but_not_single_item_actions() {
        let items = [run_item(true), run_item(false)];
        let menu = startup_menu(&items, true, false);
        assert_eq!(enabled_of(&menu, StartupAct::Toggle), Some(true));
        assert_eq!(enabled_of(&menu, StartupAct::Properties), Some(false));
        assert_eq!(enabled_of(&menu, StartupAct::OpenLocation), Some(false));
    }

    #[test]
    fn run_once_item_cannot_toggle_and_says_so_in_bar() {
        let (leading, _) = startup_actions(&[run_once(true)], true, false);
        assert!(!leading[0].enabled);
        assert_eq!(leading[0].disabled_reason, Some("Este tipo de item não pode ser alterado aqui."));
    }

    #[test]
    fn bar_without_selection_disables_toggle_with_reason() {
        let (leading, trailing) = startup_actions(&[], false, false);
        assert!(!leading[0].enabled);
        assert_eq!(leading[0].disabled_reason, Some("Selecione um item da lista."));
        assert_eq!(trailing.last().map(|a| a.id), Some(ID_ADMIN));
    }

    #[test]
    fn busy_disables_bar_actions_with_reason() {
        let (leading, _) = startup_actions(&[run_item(true)], true, true);
        assert!(!leading[0].enabled);
        assert_eq!(leading[1].disabled_reason, Some(BUSY_REASON));
    }
}
