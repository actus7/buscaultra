//! Colunas da aba Serviços, rótulos em pt-BR e o adaptador `TableSource` sobre a lista filtrada.

use buscaultra_sys::services::{Service, ServiceState, StartType};
use eframe::egui::FontId;

use crate::table::{Cell, Column, Lead, TableSource, simple_job, visible_columns};
use crate::theme::{self, Palette, Tone};

const TEXT_SIZE: f32 = 12.5;

/// Largura mínima e prioridade de cada coluna de `all_columns` (prioridade 0 some primeiro).
const SPECS: [(f32, u8); 5] = [(200.0, 3), (110.0, 3), (180.0, 0), (56.0, 2), (180.0, 0)];

fn all_columns() -> [Column; 5] {
    [
        Column {
            key: "name",
            title: "Nome",
            default: 34.0,
            numeric: false,
        },
        Column {
            key: "state",
            title: "Status",
            default: 14.0,
            numeric: false,
        },
        Column {
            key: "start",
            title: "Tipo de início",
            default: 18.0,
            numeric: false,
        },
        Column {
            key: "pid",
            title: "PID",
            default: 8.0,
            numeric: true,
        },
        Column {
            key: "account",
            title: "Conta",
            default: 26.0,
            numeric: false,
        },
    ]
}

/// Colunas que cabem na largura disponível, na ordem original. Tipo de início e Conta somem primeiro.
pub fn columns(avail_w: f32) -> Vec<Column> {
    let keep = visible_columns(&SPECS, avail_w);
    all_columns()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, col)| col)
        .collect()
}

/// Serviço que deveria estar rodando (início automático) e está parado: possível falha.
pub fn is_failed(service: &Service) -> bool {
    service.state == ServiceState::Stopped && matches!(service.start_type, StartType::Automatic | StartType::AutomaticDelayed)
}

pub fn state_label(state: ServiceState) -> &'static str {
    match state {
        ServiceState::Stopped => "Parado",
        ServiceState::StartPending => "Iniciando",
        ServiceState::StopPending => "Parando",
        ServiceState::Running => "Em execução",
        ServiceState::PausePending => "Pausando",
        ServiceState::Paused => "Pausado",
        ServiceState::ContinuePending => "Retomando",
        ServiceState::Unknown => "Desconhecido",
    }
}

pub fn start_label(start: StartType) -> &'static str {
    match start {
        StartType::Automatic => "Automático",
        StartType::AutomaticDelayed => "Automático (atrasado)",
        StartType::Manual => "Manual",
        StartType::Disabled => "Desativado",
        StartType::Unknown => "—",
    }
}

/// Colunas exibidas: só o texto visível entra no filtro (a descrição não aparece na tabela).
const FILTER_KEYS: [&str; 5] = ["name", "state", "start", "pid", "account"];

/// Filtro da aba: `query` já em minúsculas; casa com o texto das colunas exibidas.
pub fn matches(service: &Service, query: &str) -> bool {
    query.is_empty()
        || FILTER_KEYS
            .iter()
            .any(|key| cell_text(service, key).to_lowercase().contains(query))
}

fn cell_text(service: &Service, key: &str) -> String {
    match key {
        "name" => service.display_name.clone(),
        "state" => state_label(service.state).to_owned(),
        "start" => start_label(service.start_type).to_owned(),
        "pid" if service.pid == 0 => "—".to_owned(),
        "pid" => service.pid.to_string(),
        "account" if service.account.is_empty() => "—".to_owned(),
        "account" => service.account.clone(),
        _ => String::new(),
    }
}

/// Linhas visíveis: `order` aponta para `rows` depois do filtro.
pub struct ServiceRows<'a> {
    pub rows: &'a [Service],
    pub order: &'a [usize],
    pub selected: Option<&'a str>,
}

impl ServiceRows<'_> {
    fn service(&self, row: usize) -> Option<&Service> {
        self.order.get(row).and_then(|&i| self.rows.get(i))
    }
}

impl TableSource for ServiceRows<'_> {
    fn total(&self) -> usize {
        self.order.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.service(row)
            .is_some_and(|s| Some(s.name.as_str()) == self.selected)
    }

    fn cursor(&self) -> Option<usize> {
        let selected = self.selected?;
        self.order
            .iter()
            .position(|&i| self.rows[i].name == selected)
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let service = self.service(row)?;
        let failed = is_failed(service);
        let color = if failed {
            theme::tone_color(p, Tone::Danger)
        } else if service.state == ServiceState::Running {
            p.text
        } else {
            p.text2
        };
        // Falha em destaque: o nome ganha um aviso à esquerda e o status fica em vermelho.
        let lead = (failed && key == "name").then_some(Lead::Glyph(theme::icon::WARN, color));
        Some(Cell {
            job: simple_job(&cell_text(service, key), FontId::proportional(TEXT_SIZE), color),
            right: key == "pid",
            lead,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str, display: &str, description: &str) -> Service {
        Service {
            name: name.into(),
            display_name: display.into(),
            description: description.into(),
            state: ServiceState::Stopped,
            start_type: StartType::Manual,
            pid: 0,
            account: String::new(),
            image_path: String::new(),
        }
    }

    #[test]
    fn filter_matches_visible_columns_ignoring_case_but_not_description() {
        let s = service("Dnscache", "Cliente DNS", "Resolve nomes");
        assert!(matches(&s, "dns"));
        assert!(
            !matches(&s, "dnscache"),
            "o nome interno não aparece na tabela"
        );
        assert!(!matches(&s, "resolve"), "a descrição não aparece na tabela");
        assert!(!matches(&s, "spooler"));
    }

    #[test]
    fn empty_filter_matches_everything() {
        assert!(matches(&service("a", "b", ""), ""));
    }

    #[test]
    fn start_type_labels_are_in_portuguese() {
        assert_eq!(
            start_label(StartType::AutomaticDelayed),
            "Automático (atrasado)"
        );
        assert_eq!(start_label(StartType::Unknown), "—");
    }

    #[test]
    fn narrow_width_hides_start_type_and_account_first() {
        let keys = |w: f32| columns(w).iter().map(|c| c.key).collect::<Vec<_>>();
        assert_eq!(keys(536.0), vec!["name", "state", "pid"]);
        assert_eq!(
            keys(1000.0),
            vec!["name", "state", "start", "pid", "account"]
        );
    }
}
