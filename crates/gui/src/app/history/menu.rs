//! Menus de contexto do Histórico: processos (tabela "Quem pesou") e gráficos. Funções puras.

use crate::widgets::MenuEntry;

/// Ações do Histórico.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HistAct {
    GoProcess,
    Search,
    CopyRow,
    CopyValue,
    CopyPeriod,
}

/// Menu de um processo da tabela. `live` = o processo ainda existe no sistema.
pub fn proc_menu(live: bool) -> Vec<MenuEntry<HistAct>> {
    vec![
        MenuEntry::Item {
            id: HistAct::GoProcess,
            label: "Ir para o processo",
            icon: crate::theme::icon::PREVIEW,
            shortcut: None,
            danger: false,
            enabled: live,
        },
        MenuEntry::Item {
            id: HistAct::Search,
            label: "Localizar na Busca",
            icon: crate::theme::icon::SEARCH,
            shortcut: None,
            danger: false,
            enabled: true,
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            id: HistAct::CopyRow,
            label: "Copiar linha",
            icon: crate::theme::icon::COPY,
            shortcut: Some("Ctrl+C"),
            danger: false,
            enabled: true,
        },
    ]
}

/// Menu de um gráfico. `has_value` = há um ponto sob o ponteiro quando o menu abriu.
pub fn lane_menu(has_value: bool) -> Vec<MenuEntry<HistAct>> {
    vec![
        MenuEntry::Item {
            id: HistAct::CopyValue,
            label: "Copiar valor",
            icon: crate::theme::icon::COPY,
            shortcut: None,
            danger: false,
            enabled: has_value,
        },
        MenuEntry::Item {
            id: HistAct::CopyPeriod,
            label: "Copiar período",
            icon: crate::theme::icon::DOC,
            shortcut: None,
            danger: false,
            enabled: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(entries: &[MenuEntry<HistAct>], want: HistAct) -> bool {
        entries
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { id, enabled, .. } if *id == want && *enabled))
    }

    #[test]
    fn process_that_is_gone_cannot_be_jumped_to() {
        assert!(!enabled(&proc_menu(false), HistAct::GoProcess));
        assert!(enabled(&proc_menu(true), HistAct::GoProcess));
        assert!(enabled(&proc_menu(false), HistAct::CopyRow));
    }

    #[test]
    fn lane_copies_period_always_and_value_only_under_a_point() {
        assert!(!enabled(&lane_menu(false), HistAct::CopyValue));
        assert!(enabled(&lane_menu(true), HistAct::CopyValue));
        assert!(enabled(&lane_menu(false), HistAct::CopyPeriod));
    }
}
