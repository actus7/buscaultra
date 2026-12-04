//! "Quem pesou" no intervalo selecionado: tabela de processos e ações (ir para o processo, buscar).

use buscaultra_view::sort::SortSpec;
use buscaultra_sys::history::process_key;
use buscaultra_sys::process::ProcessKey;
use buscaultra_sys::snapshot::{Roster, Snapshot};
use buscaultra_view::format;
use buscaultra_view::history::{order_by, ProcUse, Sort};
use eframe::egui::{self, FontId};

use super::menu::{proc_menu, HistAct};
use crate::app::App;
use crate::table::{
    self, simple_job, Cell, Column, MenuTarget, TableConfig, TableEvent, TableSource,
};
use crate::theme::{self, Palette};
use crate::widgets::{action_bar, Action as BarAction, Variant};

const TABLE_ID: &str = "historico";
const TABLE_H: f32 = 260.0;
const ROW_H: f32 = 24.0;
const TEXT_SIZE: f32 = 12.5;

const COLUMNS: [Column; 4] = [
    Column { key: "nome", title: "Processo", default: 40.0, numeric: false, min_w: 0.0, prio: 0 },
    Column { key: "cpu", title: "CPU média", default: 18.0, numeric: true, min_w: 0.0, prio: 0 },
    Column { key: "memoria", title: "Memória máx.", default: 20.0, numeric: true, min_w: 0.0, prio: 0 },
    Column { key: "disco", title: "Disco médio", default: 22.0, numeric: true, min_w: 0.0, prio: 0 },
];

/// Tabela de `ProcUse` já ordenados; a seleção é uma linha só.
struct Rows<'a> {
    rows: &'a [ProcUse],
    selected: Option<usize>,
}

impl TableSource for Rows<'_> {
    fn total(&self) -> usize {
        self.rows.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.selected == Some(row)
    }

    fn cursor(&self) -> Option<usize> {
        self.selected
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let r = self.rows.get(row)?;
        let (text, right) = match key {
            "nome" => (r.name.clone(), false),
            "cpu" => (format!("{:.1}%", r.cpu_percent).replace('.', ","), true),
            "memoria" => (format::size(r.memory_bytes), true),
            "disco" => (format!("{}/s", format::size(r.disk_bytes_per_sec)), true),
            _ => return None,
        };
        let job = simple_job(&text, FontId::proportional(TEXT_SIZE), p.text);
        Some(Cell {
            job,
            right,
            lead: None,
        })
    }
}

/// Linha copiável: nome, CPU, memória e disco (separados por tab, para colar em planilha).
pub(super) fn row_text(p: &ProcUse) -> String {
    format!(
        "{}	{}	{}	{}/s",
        p.name,
        format!("{:.1}%", p.cpu_percent).replace('.', ","),
        format::size(p.memory_bytes),
        format::size(p.disk_bytes_per_sec)
    )
}

/// Chave atual do processo, se ele ainda está vivo no snapshot (mesmo nome de chave).
pub(super) fn live_in(snap: Option<&Snapshot>, proc: &ProcUse) -> Option<ProcessKey> {
    let Roster::Ready(procs) = &snap?.roster else {
        return None;
    };
    procs
        .iter()
        .find(|p| process_key(p.key) == proc.key)
        .map(|p| p.key)
}

/// Chave do cabeçalho de cada coluna ordenável.
fn column_key(sort: Sort) -> &'static str {
    match sort {
        Sort::Cpu => "cpu",
        Sort::Memory => "memoria",
        Sort::Disk => "disco",
    }
}

fn column_sort(key: &str) -> Option<Sort> {
    match key {
        "cpu" => Some(Sort::Cpu),
        "memoria" => Some(Sort::Memory),
        "disco" => Some(Sort::Disk),
        _ => None,
    }
}

/// Ordenação da tabela (várias colunas), guardada na memória do egui: vale enquanto o programa roda.
/// Começa vazia (Padrão = ranking por CPU decrescente, ver `order_by`).
fn spec_id() -> egui::Id {
    egui::Id::unique("historico-processos-ordem")
}

fn stored_spec(ctx: &egui::Context) -> SortSpec<Sort> {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<SortSpec<Sort>>(spec_id()).clone())
}

impl App {
    pub(super) fn history_procs(&mut self, ui: &mut egui::Ui) {
        if self.history.procs.is_empty() {
            return;
        }
        let spec = stored_spec(ui.ctx());
        order_by(&mut self.history.procs, &spec);
        let (events, choice) = self.history_table(ui, &spec);
        for event in events {
            match event {
                TableEvent::Sort(key) => {
                    if let Some(column) = column_sort(key) {
                        self.cycle_history_sort(ui.ctx(), column);
                    }
                }
                TableEvent::Pressed { row, .. } | TableEvent::SecondaryClicked(row) => {
                    self.history.proc_row = Some(row)
                }
                _ => {}
            }
        }
        if let Some(act) = choice {
            self.proc_act(ui.ctx(), act);
        }
        self.history_proc_actions(ui);
    }

    /// Avança a coluna clicada (Padrão → Crescente → Decrescente → Padrão). A primeira coluna
    /// define o ranking dos processos; a tabela é reordenada pelo `SortSpec` inteiro.
    fn cycle_history_sort(&mut self, ctx: &egui::Context, column: Sort) {
        let mut spec = stored_spec(ctx);
        spec.cycle(column);
        self.history.sort = spec.keys().first().map_or(Sort::Cpu, |&(k, _)| k);
        // A linha escolhida era um índice da ordem antiga.
        self.history.proc_row = None;
        ctx.data_mut(|d| d.insert_temp(spec_id(), spec));
    }

    /// Tabela com menu de contexto por processo. Devolve os eventos e a ação escolhida no menu.
    fn history_table(&mut self, ui: &mut egui::Ui, spec: &SortSpec<Sort>) -> (Vec<TableEvent>, Option<HistAct>) {
        let header = spec.map(column_key);
        let cfg = TableConfig {
            id: TABLE_ID,
            cols: &COLUMNS,
            sort: &header,
            row_h: ROW_H,
        };
        let src = Rows {
            rows: &self.history.procs,
            selected: self.history.proc_row,
        };
        let snap = self.sampler.latest();
        let mut out = (Vec::new(), None);
        ui.allocate_ui(egui::vec2(ui.available_width(), TABLE_H), |ui| {
            out = table::show_with_menu(
                ui,
                &mut self.history.table,
                &cfg,
                &src,
                &mut self.prefs.widths,
                |target: &MenuTarget| {
                    let proc = target.rows.first().and_then(|&i| src.rows.get(i));
                    let live = proc.is_some_and(|p| live_in(snap.as_deref(), p).is_some());
                    proc_menu(live)
                },
            );
        });
        out
    }

    /// Barra com as duas ações do processo selecionado; o mesmo que está no menu de contexto.
    fn history_proc_actions(&mut self, ui: &mut egui::Ui) {
        let selected = self
            .history
            .proc_row
            .and_then(|i| self.history.procs.get(i))
            .cloned();
        let live = selected
            .as_ref()
            .is_some_and(|p| self.live_key(p).is_some());
        let go = BarAction {
            id: "ir",
            label: "Ir para o processo",
            icon: theme::icon::PREVIEW,
            variant: Variant::Secondary,
            enabled: live,
            disabled_reason: Some("Selecione um processo que ainda esteja ativo"),
            shortcut: None,
        };
        let search = BarAction {
            id: "buscar",
            label: "Localizar na Busca",
            icon: theme::icon::SEARCH,
            variant: Variant::Secondary,
            enabled: selected.is_some(),
            disabled_reason: Some("Selecione um processo na tabela"),
            shortcut: None,
        };
        let clicked = ui.horizontal(|ui| action_bar(ui, &[go, search], &[])).inner;
        let act = match clicked {
            Some("ir") => HistAct::GoProcess,
            Some("buscar") => HistAct::Search,
            _ => return,
        };
        self.proc_act(ui.ctx(), act);
    }

    /// Processo selecionado vivo agora: a chave atual, se ele ainda existe com o mesmo nome.
    pub(super) fn live_key(&self, proc: &ProcUse) -> Option<ProcessKey> {
        live_in(self.sampler.latest().as_deref(), proc)
    }
}
