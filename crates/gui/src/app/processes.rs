//! Aba Processos: consulta, grupos (aplicativos, árvore, lista, usuários), tabela e ações.
//! A coleta roda na thread de amostragem; aqui só se desenha o último snapshot.

mod columns;
pub(crate) mod commands;
mod details;
pub(crate) mod dialog;
mod export;
mod keys;
mod menu;
pub(crate) mod net_data;
mod rules;
mod rules_dialog;
mod selection;
pub(crate) mod state;

use std::process::Command;

use buscaultra_sys::process::ProcessKey;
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
use rules::RuleForm;

pub(super) use state::ProcessesState;

const TABLE_ID: &str = "processos";
const GLYPH: &str = "\u{E9D9}";
const GROUPS: [(Grouping, &str); 4] =
    [(Grouping::Apps, "Aplicativos"), (Grouping::Tree, "Árvore"), (Grouping::List, "Lista"), (Grouping::Users, "Usuários")];

impl App {
    pub(super) fn process_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.processes.set_grouping(Grouping::from_key(&self.prefs.proc_view).unwrap_or_default());
        self.processes.drain_facts();
        self.net.touch();
        if self.net.take_changed() {
            self.processes.invalidate();
        }
        self.icons.request_keys(self.processes.take_fresh_paths().into_iter());
        if let Some(outcome) = dialog::new_task(&ctx) {
            match outcome {
                Ok(text) => self.toast(text),
                Err(text) => self.toast_error(text),
            }
        }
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
            Roster::Ready(_) => self.processes.refresh(&snap, &self.net),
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
        for event in &events {
            if let TableEvent::Visible(range) = event {
                self.processes.request_visible(&ctx, range.clone());
            }
        }
        self.handle_events(events);
        if let Some(key) = self.processes.single_key() {
            self.processes.request_facts(&ctx, key);
        }
        if let Some(text) = rules_dialog::show(&ctx, &mut self.processes) {
            self.toast_error(text);
        }
        self.confirm_pending(&ctx);
    }

    /// Caixa de filtro, troca de agrupamento, menu ⋯ e totais.
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            for (grouping, label) in GROUPS {
                if ui.selectable_label(self.processes.grouping == grouping, label).clicked() {
                    self.set_proc_view(grouping);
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
                self.more_menu(ui);
            });
        });
    }

    /// Botão ⋯: ações que não dependem da seleção.
    fn more_menu(&mut self, ui: &mut egui::Ui) {
        let more = Self::tool_button(ui, theme::icon::MORE, "Mais ações de processos");
        let mut pick = None;
        egui::Popup::menu(&more).width(240.0).show(|ui| pick = menu::more_items(ui));
        if let Some(pick) = pick {
            egui::Popup::close_all(ui.ctx());
            self.apply_pick(ui.ctx(), pick);
        }
    }

    /// Troca a visão e guarda a escolha (vale na próxima abertura do programa).
    fn set_proc_view(&mut self, grouping: Grouping) {
        self.prefs.proc_view = grouping.key().to_owned();
        self.processes.set_grouping(grouping);
    }

    /// Desenha a tabela e devolve os eventos (o menu de contexto é montado aqui).
    fn table(&mut self, ui: &mut egui::Ui, row_h: f32) -> Vec<TableEvent> {
        let cols = columns::columns();
        let cfg = TableConfig { id: TABLE_ID, cols: &cols, sort: columns::sort_column(self.processes.sort), row_h };
        let menu_ctx = self.menu_context();
        let icons = &self.icons;
        let st = &mut self.processes;
        // ponytail: o ícone sai do caminho já conhecido (fatos consultados); sem fatos, sem ícone.
        let icon = |key: ProcessKey| st.paths.get(&key).and_then(|path| icons.get_key(path));
        let src = ProcRows {
            rows: &st.rows,
            procs: &st.procs,
            order: &st.order,
            selection: &st.selection,
            labels: &st.labels,
            icon: &icon,
            peak_memory: st.totals.peak_working_set,
        };
        let mut pick: Option<Pick> = None;
        let events = table::show(ui, &mut st.table, &cfg, &src, &mut self.prefs.widths, |ui| pick = menu::draw(ui, &menu_ctx));
        if let Some(pick) = pick {
            self.apply_pick(ui.ctx(), pick);
        }
        events
    }

    /// Estado da seleção para o menu (contagem, eficiência, pasta e nome do processo único).
    fn menu_context(&self) -> MenuCtx {
        let st = &self.processes;
        let facts = st.single_key().and_then(|k| st.facts_of(k)).and_then(Option::as_ref);
        let name = st.single_key().and_then(|k| st.procs.iter().find(|p| p.key == k)).map(|p| p.name.to_string());
        MenuCtx {
            count: st.selection.len(),
            efficiency: facts.map(|f| f.efficiency_mode),
            image: facts.and_then(|f| f.image_path.clone()),
            name,
        }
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

    /// Aplica a escolha do menu (da tabela ou do ⋯).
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
            Pick::Rule(name) => self.open_rules(name),
            Pick::RestartExplorer => commands::spawn_restart_explorer(ctx, &self.processes.reply_sender()),
            Pick::NewTask => dialog::open_new_task(ctx),
            Pick::Export => {
                let result = export::save_csv(ctx, &self.processes);
                self.after_export(result);
            }
        }
    }

    /// Abre a janela de regras; com `name`, o formulário já aponta para o executável (editando a
    /// regra existente, se houver).
    fn open_rules(&mut self, name: Option<String>) {
        let st = &mut self.processes;
        st.rule_form = match name {
            Some(name) => match st.rules().iter().find(|r| r.image.eq_ignore_ascii_case(&name)) {
                Some(rule) => rules::form_of(rule),
                None => RuleForm { image: name, ..RuleForm::default() },
            },
            None => RuleForm::default(),
        };
        st.rules_open = true;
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
