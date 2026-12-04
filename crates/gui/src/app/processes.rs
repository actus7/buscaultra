//! Aba Processos: consulta, grupos (aplicativos, árvore, lista, usuários), tabela e ações.
//! A coleta roda na thread de amostragem; aqui só se desenha o último snapshot.

mod columns;
pub(crate) mod commands;
mod details;
pub(crate) mod dialog;
mod export;
mod header;
mod keys;
mod menu;
pub(crate) mod net_data;
mod rules;
mod rules_dialog;
mod selection;
pub(crate) mod state;

use buscaultra_view::sort::SortSpec;
use std::collections::HashMap;
use std::process::Command;

use buscaultra_sys::process::{Process, ProcessFacts, ProcessKey};
use buscaultra_sys::snapshot::Roster;
use buscaultra_view::format;
use buscaultra_view::process_model::Grouping;
use eframe::egui::{self, RichText};

use super::layout::empty_view;
use super::App;
use crate::prefs::Tab;
use crate::table::{self, MenuTarget, TableConfig, TableEvent};
use crate::theme;
use crate::widgets::entries_ui;
use columns::ProcRows;
use menu::{MenuCtx, ProcAct};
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
        // Sem gatilho próprio da rede: as linhas são reconstruídas uma vez por snapshot (`refresh`),
        // e `net.apply` já usa a medição mais recente nesse momento.
        self.net.touch();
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
        self.header(ui, &snap);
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

    /// Cartões de CPU, memória, disco e rede. Sem medição de rede, diz por quê.
    fn header(&mut self, ui: &mut egui::Ui, snap: &buscaultra_sys::snapshot::Snapshot) {
        let reason = self.net.unavailable();
        header::show(ui, snap, &self.processes.io, reason.as_deref(), self.processes.totals.processes);
        if let Some(reason) = reason {
            let p = theme::palette(ui.ctx());
            ui.label(RichText::new(format!("Rede por processo indisponível: {reason}")).color(p.text3).font(theme::data_font(11.5)));
        }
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
        egui::Popup::menu(&more).width(240.0).show(|ui| pick = entries_ui(ui, &menu::more_menu()));
        if let Some(act) = pick {
            egui::Popup::close_all(ui.ctx());
            self.apply_act(ui.ctx(), act, &MenuCtx::default());
        }
    }

    /// Troca a visão e guarda a escolha (vale na próxima abertura do programa).
    fn set_proc_view(&mut self, grouping: Grouping) {
        self.prefs.proc_view = grouping.key().to_owned();
        self.processes.set_grouping(grouping);
    }

    /// Desenha a tabela e devolve os eventos. O menu de contexto é montado a partir da linha
    /// clicada, e a ação escolhida é aplicada aqui com o mesmo contexto.
    fn table(&mut self, ui: &mut egui::Ui, row_h: f32) -> Vec<TableEvent> {
        let cols = columns::columns(ui.available_width());
        let cfg = TableConfig { id: TABLE_ID, cols: &cols, sort: &columns::sort_column(self.processes.sort).map_or_else(SortSpec::default, |(k, d)| SortSpec::by(k, d)), row_h };
        let net_tip = self.net.unavailable().unwrap_or_else(|| net_data::NO_DATA_TIP.to_owned());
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
            net_tip: &net_tip,
        };
        let mut used = MenuCtx::default();
        let (order, procs, facts) = (&st.order, &st.procs, &st.facts);
        let (events, pick) = table::show_with_menu(ui, &mut st.table, &cfg, &src, &mut self.prefs.widths, |target| {
            used = menu_ctx(order, procs, facts, target);
            menu::process_menu(&used)
        });
        if let Some(act) = pick {
            self.apply_act(ui.ctx(), act, &used);
        }
        events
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

    /// Aplica a ação escolhida num menu. `m` é o contexto do menu que a mostrou.
    fn apply_act(&mut self, ctx: &egui::Context, act: ProcAct, m: &MenuCtx) {
        match act {
            ProcAct::Verb(verb) => self.processes.request_for(ctx, verb, false, m.keys.clone()),
            ProcAct::Locate => {
                if let Some(folder) = m.image.as_deref().and_then(menu::parent_dir) {
                    self.search_in(&folder);
                    self.set_tab(Tab::Busca);
                }
            }
            ProcAct::Reveal => {
                if let Some(path) = &m.image {
                    if let Err(e) = Command::new("explorer").arg(format!("/select,{path}")).spawn() {
                        self.toast_error(format!("Não foi possível abrir o Explorer: {e}"));
                    }
                }
            }
            ProcAct::SpaceOf => {
                if let Some(folder) = m.image.as_deref().and_then(menu::parent_dir) {
                    self.set_tab(Tab::Espaco);
                    self.space_open(folder, true);
                }
            }
            ProcAct::Rule => self.open_rules(m.name.clone()),
            ProcAct::RulesWindow => self.open_rules(None),
            ProcAct::CopyPid => {
                if let Some(pid) = m.pid {
                    ctx.copy_text(pid.to_string());
                }
            }
            ProcAct::CopyName => copy_opt(ctx, m.name.as_deref()),
            ProcAct::CopyPath => copy_opt(ctx, m.image.as_deref()),
            ProcAct::RestartExplorer => commands::spawn_restart_explorer(ctx, &self.processes.reply_sender()),
            ProcAct::NewTask => dialog::open_new_task(ctx),
            ProcAct::Export => {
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

/// Copia o texto se houver (sem valor, a ação do menu já está desabilitada).
fn copy_opt(ctx: &egui::Context, text: Option<&str>) {
    if let Some(text) = text {
        ctx.copy_text(text.to_owned());
    }
}

/// Contexto do menu para as linhas alvo: processos, e dados do processo único quando há um só.
fn menu_ctx(order: &[Option<ProcessKey>], procs: &[Process], facts: &HashMap<ProcessKey, Option<ProcessFacts>>, target: &MenuTarget) -> MenuCtx {
    let keys: Vec<ProcessKey> = target.rows.iter().filter_map(|&row| order.get(row).copied().flatten()).collect();
    let mut m = MenuCtx { count: keys.len(), keys: keys.clone(), ..MenuCtx::default() };
    if let [key] = keys.as_slice() {
        let known = facts.get(key).and_then(Option::as_ref);
        m.pid = Some(key.pid);
        m.name = procs.iter().find(|p| p.key == *key).map(|p| p.name.to_string());
        m.efficiency = known.map(|f| f.efficiency_mode);
        m.image = known.and_then(|f| f.image_path.clone());
    }
    m
}
