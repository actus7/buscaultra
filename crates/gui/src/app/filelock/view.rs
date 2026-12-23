//! Subjanela "Quem está usando": caminho no cabeçalho, avisos, estado vazio, tabela que ocupa
//! o corpo e rodapé com Fechar e Encerrar (só com processo selecionado).

use buscaultra_sys::elevation;
use buscaultra_sys::filelock::{Holder, Report};
use eframe::egui::{self, FontId, RichText};

use super::menu::holder_menu;
use super::order::path_text;
use super::{display_name, FileLock, EXPLORER};
use crate::app::dialogs::warn_bar;
use crate::table::{self, Cell, Column, TableConfig, TableEvent, TableSource};
use crate::theme::{self, space, Palette};
use crate::widgets::{primary_button, secondary_button, sheet, state_view, Sheet, StateKind};

const TABLE_ID: &str = "quem-usa";
const TITLE: &str = "Quem está usando";
const WINDOW_W: f32 = 720.0;
const WINDOW_H: f32 = 430.0;
const ROW_H: f32 = 26.0;
const TEXT_SIZE: f32 = 13.0;
const ADMIN_BUTTON: &str = "Reabrir como administrador";

const COLS: [Column; 3] = [
    Column { key: "name", title: "Processo", default: 220.0, numeric: false, min_w: 0.0, prio: 0 },
    Column { key: "pid", title: "PID", default: 80.0, numeric: true, min_w: 0.0, prio: 0 },
    Column { key: "path", title: "Caminho", default: 360.0, numeric: false, min_w: 0.0, prio: 0 },
];

/// Botão do rodapé escolhido neste quadro.
#[derive(Clone, Copy)]
enum Foot {
    End,
    Close,
    Explorer,
}

/// Motivo para Encerrar desabilitado (`None` = habilitado): precisa de um processo selecionado.
fn end_reason(has_selection: bool) -> Option<&'static str> {
    (!has_selection).then_some("Selecione um processo na lista")
}

/// Fonte das linhas: os processos do relatório na ordem `order`, com o selecionado.
struct Rows<'a> {
    holders: &'a [Holder],
    order: &'a [usize],
    /// Índice em `holders` do processo selecionado.
    selected: Option<usize>,
}

impl Rows<'_> {
    fn holder(&self, row: usize) -> Option<&Holder> {
        self.holders.get(*self.order.get(row)?)
    }
}

impl TableSource for Rows<'_> {
    fn total(&self) -> usize {
        self.order.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.selected.is_some() && self.order.get(row) == self.selected.as_ref()
    }

    fn cursor(&self) -> Option<usize> {
        let selected = self.selected?;
        self.order.iter().position(|&i| i == selected)
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let holder = self.holder(row)?;
        let (text, right, color) = match key {
            "name" => (display_name(holder), false, p.text),
            "pid" => (holder.pid.to_string(), true, p.text2),
            "path" => (path_text(holder), false, p.text2),
            _ => return None,
        };
        let font = FontId::proportional(TEXT_SIZE);
        Some(Cell {
            job: table::simple_job(&text, font, color),
            right,
            lead: None,
        })
    }
}

impl FileLock {
    /// Desenha a subjanela (se aberta) e recebe os resultados das threads.
    /// Devolve o nome do processo quando o menu pediu "Mostrar processo" (quem chama abre a aba).
    pub fn show(&mut self, ctx: &egui::Context) -> Option<String> {
        self.drain(ctx);
        let path = self.target.as_ref()?.display().to_string();
        let selected = self.selected_holder();
        let end = end_reason(selected.is_some());
        let explorer = selected.as_ref().is_some_and(|h| h.name.eq_ignore_ascii_case(EXPLORER));
        let mut foot = None;
        let s = Sheet {
            icon: Some(theme::icon::LOCK),
            subtitle: Some(path.as_str()),
            height: Some(WINDOW_H),
            scroll: false,
            ..Sheet::new("quem-esta-usando", TITLE, WINDOW_W)
        };
        let mut footer = |ui: &mut egui::Ui| {
            if primary_button(ui, "Encerrar processo", true, end.is_none(), end.unwrap_or("")) {
                foot = Some(Foot::End);
            }
            if secondary_button(ui, "Fechar") {
                foot = Some(Foot::Close);
            }
            if explorer && secondary_button(ui, "Reiniciar o Explorer") {
                foot = Some(Foot::Explorer);
            }
        };
        let closed = sheet(ctx, &s, |ui| self.body(ui, ctx), Some(&mut footer));
        match foot {
            Some(Foot::End) => self.pending_end = selected,
            Some(Foot::Close) => self.target = None,
            Some(Foot::Explorer) => self.restart_explorer(ctx),
            None => {}
        }
        if closed {
            self.target = None;
        }
        self.confirm_end(ctx);
        self.jump.take()
    }

    /// Corpo: procurando, ou o relatório (avisos, resultado e tabela que ocupa o resto).
    fn body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.scanning {
            state_view(ui, StateKind::Loading, "Procurando quem está usando…", "Pode levar alguns segundos.", None);
            return;
        }
        match self.report.clone() {
            Some(report) => self.report_body(ui, ctx, &report),
            None => self.notice_line(ui, &theme::palette(ctx)),
        }
    }

    fn report_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, report: &Report) {
        self.warnings(ui, ctx, report);
        if report.holders.is_empty() {
            empty_state(ui, report);
            return;
        }
        let p = theme::palette(ctx);
        ui.label(RichText::new(format!("{} processo(s) usando este caminho.", report.holders.len())).color(p.text));
        self.notice_line(ui, &p);
        self.table(ui, ctx);
    }

    /// Avisos em barras: verificação incompleta, falta de administrador e helper/pasta grande.
    fn warnings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, report: &Report) {
        if report.incomplete || report.denied > 0 {
            let text = format!("Verificação incompleta: {} processo(s) não puderam ser consultados.", report.denied);
            warn_bar(ui, &text, None);
        }
        let needs_admin = self.needs_admin || report.denied > 0;
        if needs_admin && !elevation::is_elevated() {
            let text = if self.needs_admin {
                "Esta ação precisa de administrador."
            } else {
                "Alguns processos só aparecem com administrador."
            };
            if warn_bar(ui, text, Some(ADMIN_BUTTON)) {
                self.reopen_elevated(ctx);
            }
        }
        if report.helper_missing {
            warn_bar(ui, "O helper buscaultra-handles.exe não está instalado: só o Gerenciador de Reinício foi consultado.", None);
        }
        if report.truncated {
            warn_bar(ui, "Pasta grande: só os primeiros arquivos foram verificados.", None);
        }
    }

    /// Tabela com menu de contexto. Ocupa o espaço que sobrar no corpo.
    fn table(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let holders: &[Holder] = self.report.as_ref().map_or(&[], |r| r.holders.as_slice());
        let cfg = TableConfig {
            id: TABLE_ID,
            cols: &COLS,
            sort: &self.sort,
            row_h: ROW_H,
        };
        let src = Rows {
            holders,
            order: &self.order,
            selected: self.selected,
        };
        let mut target = None;
        let size = egui::vec2(ui.available_width(), ui.available_height());
        let (events, chosen) = ui
            .allocate_ui(size, |ui| {
                table::show_with_menu(ui, &mut self.table, &cfg, &src, &mut self.widths, |t| {
                    target = t.rows.first().and_then(|&row| src.order.get(row)).copied();
                    holder_menu(target.and_then(|i| holders.get(i)))
                })
            })
            .inner;
        let target_holder = target.and_then(|i| holders.get(i)).cloned();
        let mut resort = false;
        for event in events {
            match event {
                TableEvent::Pressed { row, .. } => self.selected = self.order.get(row).copied(),
                TableEvent::Sort(key) => {
                    self.sort.cycle(key);
                    resort = true;
                }
                _ => {}
            }
        }
        if resort {
            self.reorder();
        }
        if let (Some(act), Some(holder)) = (chosen, target_holder) {
            self.apply(ctx, act, holder);
        }
    }

    fn notice_line(&self, ui: &mut egui::Ui, p: &Palette) {
        let Some((text, error)) = &self.notice else {
            return;
        };
        let color = if *error { p.danger } else { p.ok };
        ui.label(RichText::new(text.as_str()).color(color));
        ui.add_space(space::S1);
    }
}

/// Sem processos: explica o que isso significa, sem prometer o que a verificação não viu.
fn empty_state(ui: &mut egui::Ui, report: &Report) {
    let (title, hint) = if report.incomplete {
        ("Nenhum processo visível", "Reabra como administrador para ver todos os processos.")
    } else {
        ("Nenhum processo está usando este arquivo", "Você pode apagar, mover ou renomear sem fechar nada.")
    };
    state_view(ui, StateKind::Empty, title, hint, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_needs_a_selected_process() {
        assert_eq!(end_reason(false), Some("Selecione um processo na lista"));
        assert_eq!(end_reason(true), None);
    }
}
