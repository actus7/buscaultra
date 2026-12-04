//! Desenho da aba Serviços: barra de cima (contagem, Services.msc), aviso de administrador,
//! tabela filtrada e menu. Devolve a escolha; quem aplica é `services.rs`.

use std::collections::HashMap;
use std::sync::Arc;

use buscaultra_sys::services::ServiceState;
use eframe::egui::{self, RichText};

use super::columns::{self, ServiceRows};
use super::menu::{self, Pick};
use super::worker::Link;
use super::worker::Notice;
use crate::app::export;
use crate::table::{self, csv, TableConfig, TableEvent};
use crate::theme;

const TABLE_ID: &str = "servicos";

/// Barra, aviso e tabela. Eventos da tabela mudam a seleção do próprio `link`.
pub fn show(ui: &mut egui::Ui, link: &mut Link, widths: &mut HashMap<String, f32>, filter: &str, row_h: f32, notices: &mut Vec<Notice>) -> Option<Pick> {
    let mut pick = None;
    let export = toolbar(ui, link, &mut pick);
    if !link.elevated {
        banner(ui, &mut pick);
    }
    ui.add_space(6.0);
    let order = visible_order(link, filter);
    let cols = columns::columns();
    let cfg = TableConfig { id: TABLE_ID, cols: &cols, sort: None, row_h };
    let src = ServiceRows { rows: &link.rows, order: &order, selected: link.selected.as_deref() };
    let selected = link.selected.as_deref().and_then(|name| link.rows.iter().find(|s| s.name == name)).cloned();
    let events = table::show(ui, &mut link.table, &cfg, &src, widths, |ui| {
        if let Some(service) = &selected {
            menu::draw(ui, service, &mut pick);
        }
    });
    if export {
        let result = csv::save_dialog("servicos.csv", &cols, &src, &theme::palette(ui.ctx()));
        if let Some((text, error)) = export::message(result) {
            notices.push(Notice { text, error });
        }
    }
    for event in events {
        match event {
            TableEvent::Pressed { row, .. } | TableEvent::SecondaryClicked(row) => {
                link.selected = order.get(row).map(|&i| link.rows[i].name.clone());
            }
            _ => {}
        }
    }
    pick
}

/// Índices filtrados, refeitos só quando chega amostra nova ou o filtro muda.
fn visible_order(link: &mut Link, filter: &str) -> Arc<[usize]> {
    if let Some((rows, typed, order)) = &link.order {
        if Arc::ptr_eq(rows, &link.rows) && typed == filter {
            return Arc::clone(order);
        }
    }
    let query = filter.to_lowercase();
    let order: Arc<[usize]> = (0..link.rows.len()).filter(|&i| columns::matches(&link.rows[i], &query)).collect();
    link.order = Some((Arc::clone(&link.rows), filter.to_owned(), Arc::clone(&order)));
    order
}

fn toolbar(ui: &mut egui::Ui, link: &Link, pick: &mut Option<Pick>) -> bool {
    let p = theme::palette(ui.ctx());
    let running = link.rows.iter().filter(|s| s.state == ServiceState::Running).count();
    ui.horizontal(|ui| {
        let text = format!("{} serviços · {running} em execução", link.rows.len());
        ui.label(RichText::new(text).color(p.text2).font(theme::data_font(11.5)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Abrir Serviços do Windows").clicked() {
                *pick = Some(Pick::OpenMsc);
            }
            ui.button("Exportar lista…").clicked()
        })
        .inner
    })
    .inner
}

fn banner(ui: &mut egui::Ui, pick: &mut Option<Pick>) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(RichText::new("Iniciar, parar e mudar serviços exige administrador.").color(p.warn));
        if ui.button("Reabrir como administrador").clicked() {
            *pick = Some(Pick::Elevate);
        }
    });
}
