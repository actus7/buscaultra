//! Aba Inicialização: programas que iniciam com o Windows. A coleta e as ações rodam em threads
//! próprias (`state.rs`); aqui só se desenha o último snapshot e se trata a seleção (várias
//! linhas, com Ctrl e Shift). Delete desabilita a seleção, com confirmação.

mod confirm;
mod menu;
mod rows;
mod state;

use std::path::Path;
use std::process::Command;

use buscaultra_sys::elevation;
use buscaultra_sys::startup::{self, StartupEntry};
use eframe::egui;

use super::App;
use crate::prefs::Tab;
use crate::table::{self, TableConfig, TableEvent, csv};
use crate::theme::{self, Tone};
use crate::widgets::{Metric, StateKind, action_bar, info_modal, page_header, state_view};
use menu::{StartupAct, act_for_id, startup_actions, startup_menu};
use rows::{StartupRows, click_selection, can_toggle, display_name, source_label, visible_cols};
use state::Shared;

const TABLE_ID: &str = "inicializacao";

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
        self.startup_notices(&shared);
        let counts = state::lock(&shared).entries.as_deref().map(rows::counts);
        let Some((total, enabled, disabled)) = counts else {
            state_view(ui, StateKind::Loading, "Inicialização", "Coletando itens de inicialização…", None);
            return;
        };
        if total == 0 {
            state_view(ui, StateKind::Empty, "Nenhum programa inicia com o Windows", "Itens que iniciam com o Windows aparecem aqui.", None);
            return;
        }
        let (enabled_txt, disabled_txt) = (enabled.to_string(), disabled.to_string());
        let metrics = [
            Metric { title: "Habilitados", value: &enabled_txt, sub: None, tone: Tone::Success, spark: None },
            Metric { title: "Desabilitados", value: &disabled_txt, sub: None, tone: Tone::Neutral, spark: None },
        ];
        let subtitle = format!("{total} programas iniciam com o Windows");
        page_header(ui, "Inicialização", &subtitle, &metrics);
        let bar_pick = self.startup_bar(ui, &shared);
        ui.add_space(theme::space::S2);
        let row_h = self.prefs.density.row_height();
        let export = bar_pick == Some(StartupAct::Export);
        let table_pick = self.startup_table(ui, &ctx, &shared, row_h, export);
        confirm::disable_items(&ctx, &shared);
        props_modal(&ctx, &shared);
        if let Some(act) = bar_pick.filter(|act| *act != StartupAct::Export).or(table_pick) {
            self.apply_startup(&ctx, &shared, act);
        }
    }

    fn startup_notices(&mut self, shared: &Shared) {
        if let Some((text, error)) = state::lock(shared).notice.take() {
            if error {
                self.toast_error(text);
            } else {
                self.toast(text);
            }
        }
    }

    /// Barra de ação: Habilitar/Desabilitar e Abrir local, com Atualizar, Exportar e administrador à direita.
    fn startup_bar(&self, ui: &mut egui::Ui, shared: &Shared) -> Option<StartupAct> {
        let (items, busy) = {
            let st = state::lock(shared);
            (selected_items(&st), st.busy)
        };
        let (leading, trailing) = startup_actions(&items, elevation::is_elevated(), busy);
        action_bar(ui, &leading, &trailing).and_then(act_for_id)
    }

    /// Ação sobre a seleção. Desabilitar pede confirmação antes.
    fn apply_startup(&mut self, ctx: &egui::Context, shared: &Shared, act: StartupAct) {
        let items = selected_items(&state::lock(shared));
        let one = match items.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        };
        match act {
            StartupAct::Refresh => state::refresh(ctx, shared),
            StartupAct::Toggle => toggle_items(ctx, shared, items, false),
            StartupAct::Disable => toggle_items(ctx, shared, items, true),
            StartupAct::OpenLocation => {
                open_in_explorer(self, one.as_ref().and_then(startup::location).as_deref())
            }
            StartupAct::FindExecutable => {
                let folder = one
                    .as_ref()
                    .and_then(startup::location)
                    .and_then(|p| p.parent().map(|d| d.display().to_string()));
                if let Some(folder) = folder {
                    self.search_in(&folder);
                    self.set_tab(Tab::Busca);
                }
            }
            StartupAct::Properties => state::lock(shared).props = one,
            StartupAct::CopyCommand => ctx.copy_text(one.map(|i| i.command).unwrap_or_default()),
            StartupAct::CopyName => ctx.copy_text(one.map(|i| display_name(&i)).unwrap_or_default()),
            StartupAct::ReopenAdmin => self.reopen_startup_elevated(),
            StartupAct::Export => {}
        }
    }

    /// Reabre o BuscaUltra como administrador (HKLM e pasta de todos os usuários exigem).
    fn reopen_startup_elevated(&mut self) {
        if crate::shell::relaunch_elevated("--tab inicializacao").is_err() {
            self.toast_error("Permissão de administrador não concedida");
        }
    }

    /// Tabela com seleção (Ctrl/Shift), menu de contexto por linha, Enter (duplo clique) e Delete.
    /// Devolve a ação pedida pelo menu ou pelo teclado; `export` vem da barra.
    fn startup_table(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        shared: &Shared,
        row_h: f32,
        export: bool,
    ) -> Option<StartupAct> {
        let mut guard = state::lock(shared);
        let st = &mut *guard;
        let entries = st.entries.as_deref().unwrap_or_default();
        let order = rows::cached_order(&mut st.order, entries, &self.startup_filter, &st.sort);
        let cols = visible_cols(ui.available_width());
        let cfg = TableConfig { id: TABLE_ID, cols: &cols, sort: &st.sort, row_h };
        // Cópia da seleção para a fonte da tabela: a seleção real muda nos eventos abaixo.
        let selected_now = st.selected.clone();
        let src = StartupRows { entries, order: &order, selected: &selected_now };
        let elevated = elevation::is_elevated();
        let busy = st.busy;
        let (events, menu_pick) = table::show_with_menu(ui, &mut st.table, &cfg, &src, &mut self.prefs.widths, |target| {
            let items: Vec<StartupEntry> = target.rows.iter().filter_map(|&row| order.get(row)).filter_map(|&i| entries.get(i)).cloned().collect();
            startup_menu(&items, elevated, busy)
        });
        let mut pick = menu_pick;
        for event in events {
            match event {
                TableEvent::Sort(key) => st.sort.cycle(key),
                TableEvent::Pressed { row, ctrl, shift } => {
                    st.selected = click_selection(&st.selected, st.anchor, &order, row, ctrl, shift);
                    if !shift {
                        st.anchor = order.get(row).copied();
                    }
                }
                TableEvent::SecondaryClicked(row) => select_if_outside(&mut st.selected, &mut st.anchor, &order, row),
                TableEvent::Activated { row, .. } => {
                    select_only(&mut st.selected, &mut st.anchor, &order, row);
                    pick = Some(StartupAct::Toggle);
                }
                _ => {}
            }
        }
        if pick.is_none() && st.table.focused && ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            pick = Some(StartupAct::Disable);
        }
        if export || pick == Some(StartupAct::Export) {
            let result = csv::save_dialog("inicializacao.csv", &cols, &src, &theme::palette(ctx));
            self.after_export(result);
            return None;
        }
        pick
    }
}

/// Seleciona só a linha `row` (e a põe como âncora).
fn select_only(selected: &mut Vec<usize>, anchor: &mut Option<usize>, order: &[usize], row: usize) {
    *selected = order.get(row).copied().into_iter().collect();
    *anchor = order.get(row).copied();
}

/// Clique direito: se a linha já faz parte da seleção, a seleção fica; senão, passa a ser só ela.
fn select_if_outside(selected: &mut Vec<usize>, anchor: &mut Option<usize>, order: &[usize], row: usize) {
    let inside = order.get(row).is_some_and(|i| selected.contains(i));
    if !inside {
        select_only(selected, anchor, order, row);
    }
}

/// Itens selecionados, em ordem da lista (cópias, para soltar o bloqueio antes das ações).
fn selected_items(st: &state::StartupState) -> Vec<StartupEntry> {
    let Some(entries) = st.entries.as_ref() else {
        return Vec::new();
    };
    st.selected.iter().filter_map(|&i| entries.get(i)).cloned().collect()
}

/// Habilita ou desabilita os itens que podem mudar e ainda não estão no estado pedido. Ao
/// desabilitar, pede confirmação antes. `disable_only` vem da tecla Delete.
fn toggle_items(ctx: &egui::Context, shared: &Shared, items: Vec<StartupEntry>, disable_only: bool) {
    let Some(first) = items.first() else {
        return;
    };
    let enable = !disable_only && !first.enabled;
    let todo: Vec<StartupEntry> = items.into_iter().filter(|i| can_toggle(i.source) && i.enabled != enable).collect();
    if todo.is_empty() {
        return;
    }
    if enable {
        state::set_enabled(ctx, shared, todo, true);
    } else {
        state::lock(shared).confirm = Some(todo);
    }
}

/// Painel de propriedades do item guardado em `state.props`.
fn props_modal(ctx: &egui::Context, shared: &Shared) {
    let Some(item) = state::lock(shared).props.clone() else {
        return;
    };
    let location = startup::location(&item).map(|p| p.display().to_string()).unwrap_or_else(|| "—".to_owned());
    let state_text = if item.enabled { "Habilitado" } else { "Desabilitado" };
    let rows = [
        ("Nome", display_name(&item)),
        ("Origem", source_label(item.source).to_owned()),
        ("Estado", state_text.to_owned()),
        ("Comando", item.command.clone()),
        ("Local", location),
    ];
    if info_modal(ctx, "inicializacao-propriedades", "Propriedades", &rows) {
        state::lock(shared).props = None;
    }
}

/// Mostra o arquivo selecionado no Explorer (sem local, não faz nada).
fn open_in_explorer(app: &mut App, path: Option<&Path>) {
    let Some(path) = path else { return };
    if let Err(e) = Command::new("explorer").arg(format!("/select,{}", path.display())).spawn() {
        app.toast_error(format!("Não foi possível abrir o Explorer: {e}"));
    }
}

/// Rodapé da aba: itens e quantos estão habilitados (só depois da primeira coleta).
pub(super) fn footer_facts(ctx: &egui::Context) -> super::status::FooterFacts {
    let shared = state::shared(ctx);
    let st = state::lock(&shared);
    let Some(entries) = &st.entries else { return super::status::FooterFacts::default() };
    let enabled = entries.iter().filter(|e| e.enabled).count();
    super::status::FooterFacts {
        items: Some(format!("{} itens · {enabled} habilitados", entries.len())),
        extra: None,
        updated_secs: None,
    }
}
