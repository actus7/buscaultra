//! Menu de contexto do gráfico de Desempenho. Funções puras; a ação é aplicada em `performance.rs`.

use crate::theme::icon;
use crate::widgets::MenuEntry;

/// Ações do gráfico de um dispositivo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PerfAct {
    CopyValues,
    ShowProcesses,
    OpenResourceMonitor,
}

/// Entradas do menu do gráfico: copiar, ir para processos e abrir o Monitor de Recursos.
pub fn chart_menu() -> Vec<MenuEntry<PerfAct>> {
    vec![
        MenuEntry::Item {
            id: PerfAct::CopyValues,
            label: "Copiar valores",
            icon: icon::COPY,
            shortcut: None,
            danger: false,
            enabled: true,
        },
        MenuEntry::Item {
            id: PerfAct::ShowProcesses,
            label: "Ver processos",
            icon: icon::BOLT,
            shortcut: None,
            danger: false,
            enabled: true,
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            id: PerfAct::OpenResourceMonitor,
            label: "Abrir Monitor de Recursos",
            icon: icon::PC,
            shortcut: None,
            danger: false,
            enabled: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_comes_first_and_monitor_last() {
        let entries = chart_menu();
        assert!(matches!(
            entries.first(),
            Some(MenuEntry::Item {
                id: PerfAct::CopyValues,
                ..
            })
        ));
        assert!(matches!(
            entries.last(),
            Some(MenuEntry::Item {
                id: PerfAct::OpenResourceMonitor,
                ..
            })
        ));
    }
}
