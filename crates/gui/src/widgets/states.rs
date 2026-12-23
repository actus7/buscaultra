//! Estados de tela cheia da aba: vazio, carregando e erro, com ação opcional.

use eframe::egui;

use super::action_bar::{action_bar, Action};
use crate::theme::{self, space, TextRole};

pub enum StateKind {
    Empty,
    Loading,
    Error,
}

/// Ícone, título, dica e ação opcional, centralizados. Devolve o `id` da ação clicada.
pub fn state_view(ui: &mut egui::Ui, kind: StateKind, title: &str, hint: &str, action: Option<Action<'_>>) -> Option<&'static str> {
    let p = theme::palette(ui.ctx());
    let mut clicked = None;
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.25);
        match kind {
            StateKind::Loading => {
                ui.add(egui::Spinner::new().size(24.0).color(p.accent));
            }
            StateKind::Empty | StateKind::Error => {
                let (glyph, color) = match kind {
                    StateKind::Error => (theme::icon::ERROR, p.danger),
                    _ => (theme::icon::SEARCH, p.accent),
                };
                ui.label(egui::RichText::new(glyph).font(theme::icon_font(28.0)).color(color));
            }
        }
        ui.add_space(space::S3);
        ui.label(egui::RichText::new(title).font(theme::text_font(TextRole::Title)).color(p.text));
        ui.label(egui::RichText::new(hint).font(theme::text_font(TextRole::Body)).color(p.text2));
        if let Some(a) = action {
            ui.add_space(space::S4);
            clicked = action_bar(ui, &[a], &[]);
        }
    });
    clicked
}
