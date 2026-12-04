//! Ações do Histórico (menus e barra): copiar valores e período, ir para o processo, buscar.

use buscaultra_sys::history::{Bucket, Range};
use buscaultra_view::history as hist;
use eframe::egui;

use super::chart::Lane;
use super::menu::HistAct;
use super::procs;
use crate::app::App;
use crate::prefs::Tab;

/// "dd/mm HH:MM:SS até dd/mm HH:MM:SS" do intervalo.
pub fn period_label(range: Range) -> String {
    format!(
        "{} até {}",
        hist::clock(range.from_unix),
        hist::clock(range.to_unix)
    )
}

/// Texto de um ponto do gráfico: "CPU · 14/12 10:00:00 · 12%". `None` se o bucket é lacuna.
pub fn point_text(lane: &Lane<'_>, slot: usize) -> Option<String> {
    let bucket: Bucket = lane.series.get(slot).copied().flatten()?;
    Some(format!(
        "{} · {} · {}",
        lane.title,
        hist::clock(bucket.start_unix),
        (lane.format)(bucket.avg)
    ))
}

impl App {
    /// Período que está em foco: a seleção, senão a janela inteira.
    fn period_text(&self) -> Option<String> {
        let range = self
            .history
            .selected_range()
            .or_else(|| self.history.loaded.as_ref().map(|l| l.range))?;
        Some(period_label(range))
    }

    /// Ação de menu de um gráfico (o valor já foi capturado no clique direito).
    pub(super) fn lane_act(&self, ctx: &egui::Context, act: HistAct) {
        match act {
            HistAct::CopyValue => {
                if let Some(text) = &self.history.menu_value {
                    ctx.copy_text(text.clone());
                }
            }
            HistAct::CopyPeriod => {
                if let Some(text) = self.period_text() {
                    ctx.copy_text(text);
                }
            }
            HistAct::GoProcess | HistAct::Search | HistAct::CopyRow => {}
        }
    }

    /// Ação sobre o processo da linha selecionada na tabela "Quem pesou".
    pub(super) fn proc_act(&mut self, ctx: &egui::Context, act: HistAct) {
        let Some(proc) = self
            .history
            .proc_row
            .and_then(|i| self.history.procs.get(i))
            .cloned()
        else {
            return;
        };
        match act {
            HistAct::GoProcess => {
                if let Some(key) = self.live_key(&proc) {
                    self.processes.selection.only(key);
                    self.set_tab(Tab::Processos);
                }
            }
            HistAct::Search => {
                self.query.clone_from(&proc.name);
                self.set_tab(Tab::Busca);
            }
            HistAct::CopyRow => ctx.copy_text(procs::row_text(&proc)),
            HistAct::CopyValue | HistAct::CopyPeriod => {}
        }
    }
}
