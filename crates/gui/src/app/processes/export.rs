//! Menu ⋯ "Exportar lista…": grava em CSV as linhas da visão atual de Processos.

use std::io;

use buscaultra_sys::process::ProcessKey;
use buscaultra_view::process_model::Row;
use eframe::egui::{self, TextureId};

use super::columns::{self, ProcRows};
use super::state::ProcessesState;
use crate::table::csv;
use crate::theme;

const DEFAULT_FILE: &str = "processos.csv";

/// Pede o arquivo e grava a lista. `Ok(None)` se o usuário cancelou; senão, quantas linhas.
pub(super) fn save_csv(ctx: &egui::Context, st: &ProcessesState) -> io::Result<Option<usize>> {
    // Sem ícones no arquivo: o CSV leva só o texto das células.
    let no_icon = |_: ProcessKey| -> Option<TextureId> { None };
    // Só processos: sem cabeçalhos de grupo e sem o recuo da árvore.
    let (rows, order): (Vec<Row>, Vec<Option<ProcessKey>>) = st
        .rows
        .iter()
        .zip(&st.order)
        .filter_map(|(row, key)| match row {
            Row::Process { index, has_children, expanded, .. } => {
                Some((Row::Process { index: *index, depth: 0, has_children: *has_children, expanded: *expanded }, *key))
            }
            Row::Header { .. } => None,
        })
        .unzip();
    let src = ProcRows {
        rows: &rows,
        procs: &st.procs,
        order: &order,
        selection: &st.selection,
        labels: &st.labels,
        icon: &no_icon,
        peak_memory: st.totals.peak_working_set,
        net_tip: "",
    };
    csv::save_dialog(DEFAULT_FILE, &columns::columns(f32::INFINITY), &src, &theme::palette(ctx))
}
