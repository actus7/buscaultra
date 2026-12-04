//! Aba Inicialização: programas que iniciam com o Windows. A coleta e as ações rodam em threads
//! próprias (`state.rs`); aqui só se desenha o último snapshot e se trata a seleção.

mod rows;
mod state;

use std::path::Path;
use std::process::Command;

use buscaultra_sys::elevation;
use buscaultra_sys::startup::{self, StartupEntry};
use eframe::egui::{self, RichText};

use super::layout::empty_view;
use super::App;
use crate::prefs::Tab;
use crate::table::{self, csv, TableConfig, TableEvent};
use crate::theme;
use rows::{can_toggle, StartupRows, COLS};
use state::Shared;

const TABLE_ID: &str = "inicializacao";
const GLYPH: &str = "\u{E7E8}";

impl App {
    pub(super) fn startup_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let shared = state::shared(&ctx);
        let loading = {
            let st = state::lock(&shared);
            st.entries.is_none() && !st.busy
        };
        if loading {
            state::refresh(&ctx, &shared);
        }
        if let Some((text, error)) = state::lock(&shared).notice.take() {
            if error {
                self.toast_error(text);
            } else {
                self.toast(text);
            }
        }
        let empty = match &state::lock(&shared).entries {
            None => Some("Coletando itens de inicialização…"),
            Some(entries) if entries.is_empty() => Some("Nenhum programa inicia com o Windows."),
            Some(_) => None,
        };
        if let Some(text) = empty {
            empty_view(ui, GLYPH, "Inicialização", text, None);
            return;
        }
        let export = self.startup_toolbar(ui, &ctx, &shared);
        ui.add_space(6.0);
        let row_h = self.prefs.density.row_height();
        self.startup_table(ui, &shared, row_h, export);
    }

    /// Ações sobre o item escolhido e a recoleta manual.
    fn startup_toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, shared: &Shared) -> bool {
        let p = theme::palette(ctx);
        let (item, busy) = {
            let st = state::lock(shared);
            (
                st.selected
                    .and_then(|i| st.entries.as_ref()?.get(i))
                    .cloned(),
                st.busy,
            )
        };
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Atualizar"))
                .clicked()
            {
                state::refresh(ctx, shared);
            }
            ui.add_enabled_ui(item.is_some() && !busy, |ui| {
                self.startup_item_actions(ui, ctx, shared, item.as_ref())
            });
            if !elevation::is_elevated() && ui.button("Reabrir como administrador").clicked() {
                self.reopen_startup_elevated();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let count = state::lock(shared).entries.as_ref().map_or(0, Vec::len);
                ui.label(RichText::new(format!("{count} itens")).color(p.text2));
                ui.button("Exportar lista…").clicked()
            })
            .inner
        })
        .inner
    }

    /// Reabre o BuscaUltra como administrador (HKLM e pasta de todos os usuários exigem).
    fn reopen_startup_elevated(&mut self) {
        if crate::shell::relaunch_elevated("--tab inicializacao").is_err() {
            self.toast_error("Permissão de administrador não concedida");
        }
    }

    /// Habilitar/desabilitar, abrir o local e ir para a Busca do executável do item escolhido.
    fn startup_item_actions(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        shared: &Shared,
        item: Option<&StartupEntry>,
    ) {
        let Some(item) = item else { return };
        let toggle_label = if item.enabled {
            "Desabilitar"
        } else {
            "Habilitar"
        };
        if ui
            .add_enabled(can_toggle(item.source), egui::Button::new(toggle_label))
            .clicked()
        {
            state::toggle(ctx, shared, item.clone());
        }
        let location = startup::location(item);
        if ui
            .add_enabled(location.is_some(), egui::Button::new("Abrir local"))
            .clicked()
        {
            open_in_explorer(self, location.as_deref());
        }
        let folder = location
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| dir.display().to_string());
        if ui
            .add_enabled(folder.is_some(), egui::Button::new("Buscar executável"))
            .clicked()
        {
            if let Some(folder) = folder {
                self.search_in(&folder);
                self.set_tab(Tab::Busca);
            }
        }
    }

    /// Tabela com seleção por clique; a ordem segue o filtro da barra superior.
    fn startup_table(&mut self, ui: &mut egui::Ui, shared: &Shared, row_h: f32, export: bool) {
        let mut guard = state::lock(shared);
        let st = &mut *guard;
        let entries = st.entries.as_deref().unwrap_or_default();
        let order = rows::order(entries, &self.startup_filter);
        let cfg = TableConfig {
            id: TABLE_ID,
            cols: &COLS,
            sort: None,
            row_h,
        };
        let src = StartupRows {
            entries,
            order: &order,
            selected: st.selected,
        };
        let events = table::show(
            ui,
            &mut st.table,
            &cfg,
            &src,
            &mut self.prefs.widths,
            |_| {},
        );
        if export {
            let result = csv::save_dialog("inicializacao.csv", &COLS, &src, &theme::palette(ui.ctx()));
            self.after_export(result);
        }
        for event in events {
            if let TableEvent::Pressed { row, .. } = event {
                st.selected = order.get(row).copied();
            }
        }
    }
}

/// Mostra o arquivo selecionado no Explorer (sem local, não faz nada).
fn open_in_explorer(app: &mut App, path: Option<&Path>) {
    let Some(path) = path else { return };
    if let Err(e) = Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn()
    {
        app.toast_error(format!("Não foi possível abrir o Explorer: {e}"));
    }
}
