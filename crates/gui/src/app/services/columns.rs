//! Colunas da aba Serviços, rótulos em pt-BR e o adaptador `TableSource` sobre a lista filtrada.

use std::cmp::Ordering;

use buscaultra_core::search::natural_cmp;
use buscaultra_sys::services::{Service, ServiceState, StartType};
use buscaultra_view::sort::SortSpec;
use eframe::egui::FontId;

use crate::table::{fit_columns, Cell, Column, Lead, TableSource, simple_job};
use crate::theme::{self, Palette, Tone};

const TEXT_SIZE: f32 = 12.5;

fn all_columns() -> Vec<Column> {
    vec![
        Column { key: "name", title: "Nome", default: 34.0, numeric: false, min_w: 200.0, prio: u8::MAX },
        Column { key: "state", title: "Status", default: 14.0, numeric: false, min_w: 110.0, prio: 3 },
        Column { key: "start", title: "Tipo de início", default: 18.0, numeric: false, min_w: 180.0, prio: 0 },
        Column { key: "pid", title: "PID", default: 8.0, numeric: true, min_w: 56.0, prio: 2 },
        Column { key: "account", title: "Conta", default: 26.0, numeric: false, min_w: 180.0, prio: 0 },
    ]
}

/// Colunas que cabem na largura disponível, na ordem original. Tipo de início e Conta somem primeiro.
pub fn columns(avail_w: f32) -> Vec<Column> {
    fit_columns(all_columns(), avail_w)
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

/// Índices de `rows` que casam com o filtro (`query` já em minúsculas), ordenados pelas colunas de
/// `sort`. Sem colunas, fica a ordem da coleta.
pub fn visible(rows: &[Service], query: &str, sort: &SortSpec<&'static str>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rows.len()).filter(|&i| matches(&rows[i], query)).collect();
    if !sort.is_empty() {
        order.sort_by(|&a, &b| sort.compare(&rows[a], &rows[b], compare));
    }
    order
}

/// Ordem crescente de uma coluna. Texto em ordem natural e sem caixa; PID numérico; status e tipo
/// de início na ordem lógica (rodando e automáticos primeiro).
fn compare(key: &str, a: &Service, b: &Service) -> Ordering {
    match key {
        "state" => state_rank(a.state).cmp(&state_rank(b.state)),
        "start" => start_rank(a.start_type).cmp(&start_rank(b.start_type)),
        "pid" => a.pid.cmp(&b.pid),
        _ => natural_cmp(&cell_text(a, key).to_lowercase(), &cell_text(b, key).to_lowercase()),
    }
}

fn state_rank(state: ServiceState) -> u8 {
    match state {
        ServiceState::Running => 0,
        ServiceState::StartPending | ServiceState::ContinuePending => 1,
        ServiceState::PausePending | ServiceState::StopPending => 2,
        ServiceState::Paused => 3,
        ServiceState::Stopped => 4,
        ServiceState::Unknown => 5,
    }
}

fn start_rank(start: StartType) -> u8 {
    match start {
        StartType::Automatic => 0,
        StartType::AutomaticDelayed => 1,
        StartType::Manual => 2,
        StartType::Disabled => 3,
        StartType::Unknown => 4,
    }
}

/// Linhas visíveis: `order` aponta para `rows` depois do filtro e da ordenação.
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

    #[test]
    fn second_column_breaks_ties_of_the_first() {
        let mut rows = [
            service("b", "Serviço 10", ""),
            service("a", "Serviço 2", ""),
            service("c", "Serviço 1", ""),
        ];
        rows[0].state = ServiceState::Running;
        rows[1].state = ServiceState::Running;
        let mut sort = SortSpec::default();
        sort.cycle("state");
        sort.cycle("name");
        assert_eq!(visible(&rows, "", &sort), vec![1, 0, 2]);
    }

    #[test]
    fn cycle_ascending_descending_then_collection_order() {
        let mut rows = [service("a", "a", ""), service("b", "b", ""), service("c", "c", "")];
        rows[0].pid = 30;
        rows[1].pid = 0;
        rows[2].pid = 10;
        let mut sort = SortSpec::default();
        sort.cycle("pid");
        assert_eq!(visible(&rows, "", &sort), vec![1, 2, 0]);
        sort.cycle("pid");
        assert_eq!(visible(&rows, "", &sort), vec![0, 2, 1]);
        sort.cycle("pid");
        assert_eq!(visible(&rows, "", &sort), vec![0, 1, 2]);
    }
}
