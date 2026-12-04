//! Diálogos modais compartilhados: confirmação de ação que muda o sistema (perigosa, em
//! vermelho) e painel de propriedades (só leitura). Usados por Inicialização e Serviços.

use eframe::egui::{self, RichText};

use crate::theme::{self, space};

const DIALOG_W: f32 = 400.0;
const INFO_W: f32 = 460.0;
const BUTTON_MIN: egui::Vec2 = egui::vec2(120.0, 30.0);

/// Texto do pedido: título, explicação e o verbo do botão de confirmação.
pub struct Ask<'a> {
    pub id: &'static str,
    pub title: &'a str,
    pub text: &'a str,
    pub ok: &'a str,
}

/// Desenha o pedido modal. `Some(true)` confirmou, `Some(false)` cancelou, `None` segue aberto.
pub fn confirm_modal(ctx: &egui::Context, ask: &Ask<'_>) -> Option<bool> {
    let p = theme::palette(ctx);
    let mut answer = None;
    egui::Modal::new(egui::Id::unique(ask.id)).show(ctx, |ui| {
        ui.set_width(DIALOG_W);
        ui.label(RichText::new(ask.title).font(theme::semibold(15.0)).color(p.text));
        ui.add_space(space::S2);
        ui.label(RichText::new(ask.text).color(p.text2));
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new("Cancelar").min_size(BUTTON_MIN)).clicked() {
                answer = Some(false);
            }
            let ok = egui::Button::new(RichText::new(ask.ok).color(p.on_accent)).fill(p.danger).min_size(BUTTON_MIN);
            if ui.add(ok).clicked() {
                answer = Some(true);
            }
        });
    });
    answer
}

/// Painel de propriedades: título e pares "rótulo: valor" em grade, com botão Fechar.
/// Devolve `true` quando deve fechar (botão ou Esc).
pub fn info_modal(ctx: &egui::Context, id: &'static str, title: &str, rows: &[(&str, String)]) -> bool {
    let p = theme::palette(ctx);
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(INFO_W);
        ui.label(RichText::new(title).font(theme::semibold(15.0)).color(p.text));
        ui.add_space(space::S3);
        egui::Grid::new(id).num_columns(2).spacing([space::S3, space::S2]).show(ui, |ui| {
            for (key, value) in rows {
                ui.label(RichText::new(*key).color(p.text3));
                ui.add(egui::Label::new(RichText::new(value.as_str()).color(p.text)).wrap());
                ui.end_row();
            }
        });
        ui.add_space(space::S4);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = ui.add(egui::Button::new("Fechar").min_size(BUTTON_MIN)).clicked();
        });
    });
    close || modal.should_close()
}
