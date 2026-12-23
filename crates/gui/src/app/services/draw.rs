//! Tabela da aba Serviços: linhas filtradas, seleção, menu por linha e exportação. Devolve a
//! ação pedida; quem aplica é `services.rs`.

use std::collections::HashMap;
use std::sync::Arc;

use buscaultra_sys::services::ServiceState;
use eframe::egui;

use super::columns::{self, ServiceRows};
use super::menu::{ServiceAct, service_menu};
use super::worker::{Link, Notice};
use crate::app::export;
use crate::table::{self, TableConfig, TableEvent, csv};
use crate::theme;

const TABLE_ID: &str = "servicos";

/// Tabela com menu de contexto por linha. `export` vem da barra; o menu também pode pedir.
pub fn table(
    ui: &mut egui::Ui,
    link: &mut Link,
    widths: &mut HashMap<String, f32>,
    filter: &str,
    row_h: f32,
    export_wanted: bool,
    notices: &mut Vec<Notice>,
) -> Option<ServiceAct> {
    let order = visible_order(link, filter);
    let cols = columns::columns(ui.available_width());
    let cfg = TableConfig {
        id: TABLE_ID,
        cols: &cols,
        sort: &link.sort,
        row_h,
    };
    let src = ServiceRows {
        rows: &link.rows,
        order: &order,
        selected: link.selected.as_deref(),
    };
    let rows = &link.rows;
    let (events, mut pick) =
        table::show_with_menu(ui, &mut link.table, &cfg, &src, widths, |target| {
            let service = target
                .rows
                .first()
                .and_then(|&row| order.get(row))
                .map(|&i| &rows[i]);
            service_menu(service)
        });
    if export_wanted {
        let result = csv::save_dialog("servicos.csv", &cols, &src, &theme::palette(ui.ctx()));
        if let Some((text, error)) = export::message(result) {
            notices.push(Notice { text, error });
        }
    }
    for event in events {
        match event {
            TableEvent::Pressed { row, .. } | TableEvent::SecondaryClicked(row) => {
                select(link, &order, row)
            }
            TableEvent::Sort(key) => link.sort.cycle(key),
            TableEvent::Activated { row, .. } => {
                select(link, &order, row);
                let stopped = link
                    .selected_service()
                    .is_some_and(|s| s.state != ServiceState::Running);
                pick = stopped.then_some(ServiceAct::Start).or(pick);
            }
            _ => {}
        }
    }
    pick
}

fn select(link: &mut Link, order: &[usize], row: usize) {
    link.selected = order.get(row).map(|&i| link.rows[i].name.clone());
}

/// Índices filtrados e ordenados, refeitos só quando chega amostra nova, o filtro ou a ordem mudam.
fn visible_order(link: &mut Link, filter: &str) -> Arc<[usize]> {
    if let Some((rows, typed, sort, order)) = &link.order {
        if Arc::ptr_eq(rows, &link.rows) && typed == filter && *sort == link.sort {
            return Arc::clone(order);
        }
    }
    let query = filter.to_lowercase();
    let order: Arc<[usize]> = columns::visible(&link.rows, &query, &link.sort).into();
    link.order = Some((
        Arc::clone(&link.rows),
        filter.to_owned(),
        link.sort.clone(),
        Arc::clone(&order),
    ));
    order
}
