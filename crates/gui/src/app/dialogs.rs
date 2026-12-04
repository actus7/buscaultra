//! Diálogos modais (confirmar, renomear, salvar favorito) e avisos temporários.

use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use super::App;
use crate::actions::Action;
use crate::prefs::SavedSearch;
use crate::theme;

const TOAST_INFO: Duration = Duration::from_millis(2200);
const TOAST_ERROR: Duration = Duration::from_secs(5);
const DIALOG_W: f32 = 400.0;
const DIALOG_MARGIN: i8 = 20;
const BUTTON_SIZE: egui::Vec2 = egui::vec2(88.0, 30.0);

pub struct Toast {
    text: String,
    error: bool,
    until: Instant,
}

pub enum Dialog {
    Confirm { title: String, text: String, ok: String, danger: bool, action: Action, indices: Vec<usize> },
    /// Como `Confirm`, sobre itens fora da lista (modo Espaço).
    ConfirmRows { title: String, text: String, ok: String, danger: bool, action: Action, rows: Vec<buscaultra_core::search::Row> },
    /// `stem` = caracteres selecionados ao abrir (nome sem extensão).
    Rename { index: usize, original: String, name: String, stem: usize, fresh: bool },
    SaveFavorite { name: String, fresh: bool },
    /// Falta de administrador: oferece reabrir o BuscaUltra com `args` (relançamento elevado).
    Admin { text: String, args: &'static str },
}

enum Choice {
    None,
    Ok,
    Cancel,
}

impl App {
    pub(super) fn toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !text.is_empty() {
            self.toasts.push(Toast { text, error: false, until: Instant::now() + TOAST_INFO });
        }
    }

    pub(super) fn toast_error(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), error: true, until: Instant::now() + TOAST_ERROR });
    }

    pub(super) fn show_toasts(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        let Some(next) = self.toasts.iter().map(|t| t.until).min() else { return };
        ctx.request_repaint_after(next - now);
        let p = theme::palette(ctx);
        egui::Area::new(egui::Id::unique("avisos"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -44.0))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| {
                for t in &self.toasts {
                    // Cápsula com ícone: ✓ concluído, ⚠ erro; "…" (em andamento) fica sem ícone.
                    let glyph = if t.error {
                        Some((theme::icon::ERROR, p.danger))
                    } else {
                        (!t.text.ends_with('…')).then_some((theme::icon::CHECK, p.ok))
                    };
                    egui::Frame::new()
                        .fill(p.surface)
                        .stroke(egui::Stroke::new(1.0, p.line))
                        .shadow(ctx.global_style().visuals.popup_shadow)
                        .corner_radius(20)
                        .inner_margin(egui::Margin::symmetric(16, 9))
                        .show(ui, |ui| {
                            ui.set_max_width(520.0);
                            ui.horizontal(|ui| {
                                if let Some((g, color)) = glyph {
                                    ui.label(RichText::new(g).font(theme::icon_font(13.0)).color(color));
                                }
                                ui.label(RichText::new(&t.text).color(p.text));
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    }
}

/// Quantos caracteres selecionar ao renomear: o nome sem a extensão (pastas: tudo).
pub(super) fn stem_chars(name: &str, is_dir: bool) -> usize {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !is_dir => name[..dot].chars().count(),
        _ => name.chars().count(),
    }
}

impl App {
    pub(super) fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let p = theme::palette(ctx);
        let mut choice = Choice::None;
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(DIALOG_MARGIN);
        let modal = egui::Modal::new(egui::Id::unique("dialogo")).frame(frame).show(ctx, |ui| {
            ui.set_width(DIALOG_W);
            let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
            match &mut dialog {
                Dialog::Confirm { title, text, ok, danger, .. } | Dialog::ConfirmRows { title, text, ok, danger, .. } => {
                    ui.horizontal(|ui| {
                        if *danger {
                            ui.label(RichText::new(theme::icon::WARN).font(theme::icon_font(16.0)).color(p.danger));
                        }
                        title_label(ui, title);
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new(text.as_str()).color(p.text2));
                    ui.add_space(18.0);
                    choice = buttons(ui, ok, *danger, enter, esc);
                }
                Dialog::Rename { name, stem, fresh, .. } => {
                    title_label(ui, "Renomear");
                    ui.add_space(10.0);
                    let id = ui.make_persistent_id("renomear");
                    let resp = ui.add(egui::TextEdit::singleline(name).id(id).background_color(p.surface2).desired_width(f32::INFINITY));
                    if std::mem::take(fresh) {
                        resp.request_focus();
                        select_chars(ui.ctx(), id, *stem);
                    }
                    ui.add_space(18.0);
                    choice = buttons(ui, "Renomear", false, enter, esc);
                }
                Dialog::Admin { text, .. } => {
                    title_label(ui, "Permissão de administrador");
                    ui.add_space(10.0);
                    ui.label(RichText::new(text.as_str()).color(p.text2));
                    ui.add_space(18.0);
                    choice = buttons(ui, "Reabrir como administrador", false, enter, esc);
                }
                Dialog::SaveFavorite { name, fresh } => {
                    title_label(ui, "Salvar busca nos favoritos");
                    ui.add_space(10.0);
                    let resp = ui.add(egui::TextEdit::singleline(name).hint_text("Nome").background_color(p.surface2).desired_width(f32::INFINITY));
                    if std::mem::take(fresh) {
                        resp.request_focus();
                    }
                    ui.add_space(18.0);
                    choice = buttons(ui, "Salvar", false, enter, esc);
                }
            }
        });
        if modal.should_close() && matches!(choice, Choice::None) {
            choice = Choice::Cancel;
        }
        match choice {
            Choice::None => self.dialog = Some(dialog),
            Choice::Cancel => self.focus_search = true,
            Choice::Ok => self.confirm(dialog),
        }
    }

    fn confirm(&mut self, dialog: Dialog) {
        match dialog {
            Dialog::Confirm { action, indices, .. } => self.run_action(action, indices),
            Dialog::ConfirmRows { action, rows, .. } => self.run_rows(action, rows),
            Dialog::Rename { index, original, name, .. } => {
                let name = name.trim().to_string();
                if !name.is_empty() && name != original {
                    self.run_action(Action::Rename(name), vec![index]);
                }
            }
            Dialog::Admin { args, .. } => {
                if crate::shell::relaunch_elevated(args).is_err() {
                    self.toast_error("Permissão de administrador não concedida");
                }
            }
            Dialog::SaveFavorite { name, .. } => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    return;
                }
                let fav = SavedSearch {
                    name,
                    query: self.query.clone(),
                    chip: self.chip.clone(),
                    date: self.date_filter.clone(),
                    size: self.size_filter.clone(),
                    search_content: self.prefs.search_content,
                    scope: self.prefs.scope.clone(),
                };
                self.prefs.add_favorite(fav);
                self.save_prefs();
                self.toast("Favorito salvo");
            }
        }
    }
}

fn title_label(ui: &mut egui::Ui, title: &str) {
    let p = theme::palette(ui.ctx());
    ui.label(RichText::new(title).font(theme::semibold(15.0)).color(p.text));
}

fn buttons(ui: &mut egui::Ui, ok: &str, danger: bool, enter: bool, esc: bool) -> Choice {
    let p = theme::palette(ui.ctx());
    let mut choice = Choice::None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let fill = if danger { p.danger } else { p.accent };
        let text = if danger { egui::Color32::WHITE } else { p.on_accent };
        let ok_btn = egui::Button::new(RichText::new(ok).color(text)).fill(fill).min_size(BUTTON_SIZE);
        if ui.add(ok_btn).clicked() || enter {
            choice = Choice::Ok;
        }
        if ui.add(egui::Button::new("Cancelar").min_size(BUTTON_SIZE)).clicked() || esc {
            choice = Choice::Cancel;
        }
    });
    choice
}

/// Seleciona os primeiros `end` caracteres da caixa de texto.
fn select_chars(ctx: &egui::Context, id: egui::Id, end: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(end));
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
}
