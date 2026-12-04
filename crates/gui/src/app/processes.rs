//! Aba Processos: consulta, grupos (aplicativos, árvore, lista, usuários), tabela e ações.
//! A coleta roda na thread de amostragem; aqui só se desenha o último snapshot.

mod columns;
mod commands;
mod details;
mod dialog;
mod keys;
mod menu;
mod selection;
mod state;

use std::process::Command;

use buscaultra_sys::snapshot::Roster;
use buscaultra_view::format;
use buscaultra_view::process_model::Grouping;
use eframe::egui::{self, RichText};

use super::layout::empty_view;
use super::App;
use crate::prefs::Tab;
use crate::table::{self, TableConfig, TableEvent};
use crate::theme;
use columns::ProcRows;
use menu::{MenuCtx, Pick};

pub(super) use state::ProcessesState;

const TABLE_ID: &str = "processos";
const GLYPH: &str = "\u{E9D9}";
const FILTER_W: f32 = 260.0;
const GROUPS: [(Grouping, &str); 4] =
    [(Grouping::Apps, "Aplicativos"), (Grouping::Tree, "Árvore"), (Grouping::List, "Lista"), (Grouping::Users, "Usuários")];

impl App {
    pub(super) fn process_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.processes.drain_facts();
        for reply in self.processes.drain_replies() {
            self.processes.forget_facts(&reply.keys);
            if reply.error {
                self.toast_error(reply.text);
            } else {
                self.toast(reply.text);
            }
        }
        let Some(snap) = self.sampler.latest() else {
            empty_view(ui, GLYPH, "Processos", "Coletando processos…", None);
            return;
        };
        match &snap.roster {
            Roster::Ready(_) => self.processes.refresh(&snap),
            Roster::NotCollected => {
                empty_view(ui, GLYPH, "Processos", "Coletando processos…", None);
                return;
            }
            Roster::Failed(_) => {
                empty_view(ui, GLYPH, "Processos", "Não foi possível listar os processos. Veja o registro.", None);
                return;
            }
        }
        self.toolbar(ui);
        ui.add_space(6.0);
        details::details(ui, &self.processes);
        let row_h = self.prefs.density.row_height();
        let events = self.table(ui, row_h);
        self.handle_events(events);
        if let Some(key) = self.processes.single_key() {
            self.processes.request_facts(&ctx, key);
        }
        self.confirm_pending(&ctx);
    }

    /// Caixa de filtro, troca de agrupamento e totais.
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            let filter =
                egui::TextEdit::singleline(&mut self.processes.filter).hint_text("Filtrar por nome, PID, usuário ou caminho").desired_width(FILTER_W);
            if ui.add(filter).changed() {
                self.processes.invalidate();
            }
            ui.add_space(8.0);
            for (grouping, label) in GROUPS {
                if ui.selectable_label(self.processes.grouping == grouping, label).clicked() && self.processes.grouping != grouping {
                    self.processes.grouping = grouping;
                    self.processes.invalidate();
                }
            }
            let t = self.processes.totals;
            let text = format!(
                "{} processos · CPU {} · Memória {}",
                format::count(t.processes),
                columns::percent(t.cpu_percent),
                format::size(t.private_bytes),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(text).color(p.text2).font(theme::data_font(11.5)));
            });
        });
    }

    /// Desenha a tabela e devolve os eventos (o menu de contexto é montado aqui).
    fn table(&mut self, ui: &mut egui::Ui, row_h: f32) -> Vec<TableEvent> {
        let cols = columns::columns();
        let cfg = TableConfig { id: TABLE_ID, cols: &cols, sort: columns::sort_column(self.processes.sort), row_h };
        let menu_ctx = self.menu_context();
        let st = &mut self.processes;
        let src = ProcRows { rows: &st.rows, procs: &st.procs, order: &st.order, selection: &st.selection };
        let mut pick: Option<Pick> = None;
        let events = table::show(ui, &mut st.table, &cfg, &src, &mut self.prefs.widths, |ui| pick = menu::draw(ui, &menu_ctx));
        if let Some(pick) = pick {
            self.apply_pick(ui.ctx(), pick);
        }
        events
    }

    /// Estado da seleção para o menu (contagem, eficiência e pasta do processo único).
    fn menu_context(&self) -> MenuCtx {
        let st = &self.processes;
        let facts = st.single_key().and_then(|k| st.facts_of(k)).and_then(Option::as_ref);
        MenuCtx { count: st.selection.len(), efficiency: facts.map(|f| f.efficiency_mode), image: facts.and_then(|f| f.image_path.clone()) }
    }

    /// Traduz eventos da tabela em seleção e ordenação.
    fn handle_events(&mut self, events: Vec<TableEvent>) {
        let st = &mut self.processes;
        for ev in events {
            match ev {
                TableEvent::Sort(column) => {
                    if let Some(sort) = columns::next_sort(st.sort, column) {
                        st.sort = sort;
                        st.invalidate();
                    }
                }
                TableEvent::Pressed { row, ctrl, shift } => st.selection.press(&st.order, row, ctrl, shift),
                TableEvent::Released { row, ctrl, shift } => st.selection.release(&st.order, row, ctrl, shift),
                TableEvent::SecondaryClicked(row) => {
                    if let Some(Some(key)) = st.order.get(row) {
                        if !st.selection.contains(*key) {
                            st.selection.only(*key);
                        }
                    }
                }
                TableEvent::Visible(_) | TableEvent::DragStarted(_) | TableEvent::Activated { .. } => {}
            }
        }
    }

    /// Aplica a escolha do menu.
    fn apply_pick(&mut self, ctx: &egui::Context, pick: Pick) {
        match pick {
            Pick::Verb(verb) => self.processes.request(ctx, verb, false),
            Pick::Locate(folder) => {
                self.search_in(&folder);
                self.set_tab(Tab::Busca);
            }
            Pick::Reveal(path) => {
                if let Err(e) = Command::new("explorer").arg(format!("/select,{path}")).spawn() {
                    self.toast_error(format!("Não foi possível abrir o Explorer: {e}"));
                }
            }
            Pick::SpaceOf(folder) => {
                self.set_tab(Tab::Espaco);
                self.space_open(folder, true);
            }
        }
    }

    /// Mostra o diálogo de confirmação e, se confirmado, dispara a ação.
    fn confirm_pending(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.processes.confirm.as_ref() else { return };
        match dialog::confirm(ctx, pending) {
            Some(true) => {
                if let Some(c) = self.processes.confirm.take() {
                    self.processes.run(ctx, c.verb, c.keys);
                }
            }
            Some(false) => self.processes.confirm = None,
            None => {}
        }
    }
}
