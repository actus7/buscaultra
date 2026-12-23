//! Diálogos modais (confirmar, renomear, salvar favorito) e avisos temporários.

use std::time::{Duration, Instant};

use eframe::egui::{self, Button, RichText};

use super::App;
use crate::actions::Action;
use crate::prefs::SavedSearch;
use crate::theme::{self, radius, space};
use crate::widgets::{primary_button, secondary_button, sheet, Sheet};

const TOAST_INFO: Duration = Duration::from_millis(2200);
const TOAST_ERROR: Duration = Duration::from_secs(5);
const DIALOG_W: f32 = 400.0;
const WARN_ALPHA: f32 = 0.12;
const WARN_LINE_ALPHA: f32 = 0.45;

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
        match draw_dialog(ctx, &mut dialog) {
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

/// Cabeçalho e habilitação do botão principal, calculados antes do corpo (que empresta o diálogo).
struct Head {
    title: String,
    icon: Option<&'static str>,
    ok: String,
    danger: bool,
    /// `Err` com o motivo quando o botão principal está desabilitado.
    ready: Result<(), &'static str>,
}

fn head(dialog: &Dialog) -> Head {
    match dialog {
        Dialog::Confirm { title, ok, danger, .. } | Dialog::ConfirmRows { title, ok, danger, .. } => Head {
            title: title.clone(),
            icon: Some(if *danger { theme::icon::WARN } else { theme::icon::INFO }),
            ok: ok.clone(),
            danger: *danger,
            ready: Ok(()),
        },
        Dialog::Rename { original, name, .. } => Head {
            title: "Renomear".into(),
            icon: None,
            ok: "Renomear".into(),
            danger: false,
            ready: rename_ready(original, name),
        },
        Dialog::Admin { .. } => Head {
            title: "Permissão de administrador".into(),
            icon: Some(theme::icon::LOCK),
            ok: "Reabrir como administrador".into(),
            danger: false,
            ready: Ok(()),
        },
        Dialog::SaveFavorite { name, .. } => Head {
            title: "Salvar busca nos favoritos".into(),
            icon: Some(theme::icon::STAR),
            ok: "Salvar".into(),
            danger: false,
            ready: favorite_ready(name),
        },
    }
}

/// Renomear só confirma com um nome novo e não vazio.
fn rename_ready(original: &str, name: &str) -> Result<(), &'static str> {
    let name = name.trim();
    if name.is_empty() {
        Err("Digite um nome")
    } else if name == original {
        Err("O nome não mudou")
    } else {
        Ok(())
    }
}

fn favorite_ready(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        Err("Digite um nome para a busca")
    } else {
        Ok(())
    }
}

/// Desenha a subjanela do diálogo. Enter confirma (se habilitado), Esc e ✕ cancelam.
fn draw_dialog(ctx: &egui::Context, dialog: &mut Dialog) -> Choice {
    let head = head(dialog);
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let s = Sheet { icon: head.icon, ..Sheet::new("dialogo", &head.title, DIALOG_W) };
    let mut choice = Choice::None;
    let mut footer = |ui: &mut egui::Ui| choice = buttons(ui, &head.ok, head.danger, head.ready);
    let closed = sheet(ctx, &s, |ui| body(ui, dialog), Some(&mut footer));
    if enter && head.ready.is_ok() && matches!(choice, Choice::None) {
        choice = Choice::Ok;
    }
    if closed && matches!(choice, Choice::None) {
        choice = Choice::Cancel;
    }
    choice
}

/// Corpo de cada diálogo: texto ou campo de entrada.
fn body(ui: &mut egui::Ui, dialog: &mut Dialog) {
    let p = theme::palette(ui.ctx());
    match dialog {
        Dialog::Confirm { text, .. } | Dialog::ConfirmRows { text, .. } | Dialog::Admin { text, .. } => {
            ui.label(RichText::new(text.as_str()).color(p.text2));
        }
        Dialog::Rename { name, stem, fresh, .. } => {
            let id = ui.make_persistent_id("renomear");
            let resp = ui.add(egui::TextEdit::singleline(name).id(id).background_color(p.surface2).desired_width(f32::INFINITY));
            if std::mem::take(fresh) {
                resp.request_focus();
                select_chars(ui.ctx(), id, *stem);
            }
        }
        Dialog::SaveFavorite { name, fresh } => {
            let resp = ui.add(egui::TextEdit::singleline(name).hint_text("Nome").background_color(p.surface2).desired_width(f32::INFINITY));
            if std::mem::take(fresh) {
                resp.request_focus();
            }
        }
    }
}

/// Rodapé: Cancelar à esquerda do botão principal (habilitado ou com o motivo).
fn buttons(ui: &mut egui::Ui, ok: &str, danger: bool, ready: Result<(), &'static str>) -> Choice {
    let mut choice = Choice::None;
    if primary_button(ui, ok, danger, ready.is_ok(), ready.err().unwrap_or("")) {
        choice = Choice::Ok;
    }
    if secondary_button(ui, "Cancelar") {
        choice = Choice::Cancel;
    }
    choice
}

/// Barra de aviso dentro de uma subjanela: ícone, texto curto e ação opcional à direita.
/// Devolve `true` quando a ação foi clicada.
pub(crate) fn warn_bar(ui: &mut egui::Ui, text: &str, action: Option<&str>) -> bool {
    let p = theme::palette(ui.ctx());
    let mut clicked = false;
    egui::Frame::new()
        .fill(p.warn.gamma_multiply(WARN_ALPHA))
        .stroke(egui::Stroke::new(1.0, p.warn.gamma_multiply(WARN_LINE_ALPHA)))
        .corner_radius(radius::MD)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::S2;
                ui.label(RichText::new(theme::icon::WARN).font(theme::icon_font(14.0)).color(p.warn));
                ui.add(egui::Label::new(RichText::new(text).color(p.text)).wrap());
                if let Some(label) = action {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clicked = ui.add(Button::new(label).min_size(egui::vec2(0.0, 28.0))).clicked();
                    });
                }
            });
        });
    clicked
}

/// Seleciona os primeiros `end` caracteres da caixa de texto.
fn select_chars(ctx: &egui::Context, id: egui::Id, end: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(end));
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_needs_a_new_non_empty_name() {
        assert_eq!(rename_ready("a.txt", "  "), Err("Digite um nome"));
        assert_eq!(rename_ready("a.txt", " a.txt "), Err("O nome não mudou"));
        assert_eq!(rename_ready("a.txt", "b.txt"), Ok(()));
    }

    #[test]
    fn favorite_needs_a_name() {
        assert!(favorite_ready("").is_err());
        assert!(favorite_ready("  busca ").is_ok());
    }
}
