//! "Quem pesou" no intervalo selecionado: tabela de processos e ações (ir para o processo, buscar).

use buscaultra_sys::history::process_key;
use buscaultra_sys::process::ProcessKey;
use buscaultra_sys::snapshot::Roster;
use buscaultra_view::format;
use buscaultra_view::history::{ProcUse, Sort};
use eframe::egui::{self, FontId};

use crate::app::App;
use crate::prefs::Tab;
use crate::table::{self, simple_job, Cell, Column, TableConfig, TableEvent, TableSource};
use crate::theme::Palette;

const TABLE_ID: &str = "historico";
const TABLE_H: f32 = 260.0;
const ROW_H: f32 = 24.0;
const TEXT_SIZE: f32 = 12.5;

const COLUMNS: [Column; 4] = [
    Column { key: "nome", title: "Processo", default: 40.0, numeric: false },
    Column { key: "cpu", title: "CPU média", default: 18.0, numeric: true },
    Column { key: "memoria", title: "Memória máx.", default: 20.0, numeric: true },
    Column { key: "disco", title: "Disco médio", default: 22.0, numeric: true },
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
        Some(Cell { job, right, lead: None })
    }
}

/// Chave da coluna que ordena por `sort`.
fn sort_key(sort: Sort) -> &'static str {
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

impl App {
    pub(super) fn history_procs(&mut self, ui: &mut egui::Ui) {
        if self.history.procs.is_empty() {
            return;
        }
        let events = self.history_table(ui);
        for event in events {
            match event {
                TableEvent::Sort(key) => {
                    if let Some(sort) = column_sort(key) {
                        self.history.sort = sort;
                    }
                }
                TableEvent::Pressed { row, .. } => self.history.proc_row = Some(row),
                _ => {}
            }
        }
        self.history_proc_actions(ui);
    }

    fn history_table(&mut self, ui: &mut egui::Ui) -> Vec<TableEvent> {
        let sort = sort_key(self.history.sort);
        let cfg = TableConfig { id: TABLE_ID, cols: &COLUMNS, sort: Some((sort, true)), row_h: ROW_H };
        let src = Rows { rows: &self.history.procs, selected: self.history.proc_row };
        let mut events = Vec::new();
        ui.allocate_ui(egui::vec2(ui.available_width(), TABLE_H), |ui| {
            events = table::show(ui, &mut self.history.table, &cfg, &src, &mut self.prefs.widths, |_| {});
        });
        events
    }

    /// Processo selecionado vivo agora: a chave atual, se ele ainda existe com o mesmo nome.
    fn live_key(&self, proc: &ProcUse) -> Option<ProcessKey> {
        let snap = self.sampler.latest()?;
        let Roster::Ready(procs) = &snap.roster else {
            return None;
        };
        procs.iter().find(|p| process_key(p.key) == proc.key).map(|p| p.key)
    }

    fn history_proc_actions(&mut self, ui: &mut egui::Ui) {
        let selected = self.history.proc_row.and_then(|i| self.history.procs.get(i)).cloned();
        let live = selected.as_ref().and_then(|p| self.live_key(p));
        ui.horizontal(|ui| {
            if ui.add_enabled(live.is_some(), egui::Button::new("Ir para o processo")).clicked() {
                if let Some(key) = live {
                    self.processes.selection.only(key);
                    self.set_tab(Tab::Processos);
                }
            }
            if ui.add_enabled(selected.is_some(), egui::Button::new("Localizar na Busca")).clicked() {
                if let Some(p) = &selected {
                    self.query.clone_from(&p.name);
                    self.set_tab(Tab::Busca);
                }
            }
        });
    }
}
