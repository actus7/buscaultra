//! Peças visuais das Configurações: cartões, linhas, interruptores e listas.
//! Usadas pelas abas de `settings/` e pela aba Sistema (`settings_system.rs`).

use eframe::egui::{self, RichText};

use crate::theme;

/// Largura reservada ao controle à direita de cada linha.
pub(in crate::app) const CONTROL_W: f32 = 200.0;

/// Cartão arredondado com linhas separadas por traço fino (Ajustes do iOS).
pub(in crate::app) fn group<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = theme::palette(ui.ctx());
    if !title.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(title).small().color(p.text3));
    }
    let r = egui::Frame::new()
        .fill(p.surface2)
        .corner_radius(10)
        .inner_margin(egui::Margin { left: 14, right: 12, top: 10, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(10.0);
    r
}

/// Linha de cartão: título, dica opcional (desenhada por `hint`) e controle à direita.
pub(in crate::app) fn row(ui: &mut egui::Ui, title: &str, hint: Option<impl FnOnce(&mut egui::Ui)>, control: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    // Traço entre linhas do mesmo cartão (não antes da primeira).
    if ui.cursor().top() > ui.min_rect().top() + 1.0 {
        let y = ui.cursor().top() - 5.0;
        ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, p.line));
    }
    // Medido fora: dentro do `vertical` a largura disponível já é zero.
    let text_w = (ui.available_width() - CONTROL_W).max(120.0);
    ui.horizontal(|ui| {
        let title = RichText::new(title).color(p.text);
        match hint {
            Some(hint) => {
                ui.vertical(|ui| {
                    ui.set_width(text_w);
                    ui.label(title);
                    hint(ui);
                });
            }
            // Direto na linha: fica centrado na altura do controle.
            None => {
                let used = ui.label(title).rect.width();
                ui.add_space((text_w - used).max(0.0));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(4.0);
}

pub(in crate::app) fn field(ui: &mut egui::Ui, title: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    let hint = (!hint.is_empty()).then_some(|ui: &mut egui::Ui| {
        ui.label(RichText::new(hint).small().color(p.text3));
    });
    row(ui, title, hint, control);
}

/// Valor só de leitura à direita de uma linha.
pub(in crate::app) fn value(ui: &mut egui::Ui, title: &str, text: &str) {
    let p = theme::palette(ui.ctx());
    field(ui, title, "", |ui| {
        ui.label(RichText::new(text).font(theme::data_font(12.5)).color(p.text2));
    });
}

pub(in crate::app) fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    crate::widgets::switch(ui, on).changed()
}

/// Botão só com ícone, sem moldura até passar o mouse.
pub(in crate::app) fn icon_button(ui: &mut egui::Ui, icon: &str, tip: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let text = RichText::new(icon).font(theme::icon_font(12.0)).color(p.text2);
    ui.add(egui::Button::new(text).frame_when_inactive(false).min_size(egui::vec2(26.0, 26.0))).on_hover_text(tip).clicked()
}

/// Lista editável dentro de um cartão (pastas extras, exclusões). Devolve se mudou.
pub(in crate::app) fn editable_list(ui: &mut egui::Ui, id: &str, items: &mut Vec<String>, input: &mut String, placeholder: &str, empty: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let mut changed = false;
    if items.is_empty() {
        ui.label(RichText::new(empty).color(p.text3));
        ui.add_space(8.0);
    }
    let mut remove = None;
    for (i, it) in items.iter().enumerate() {
        row(ui, it, None::<fn(&mut egui::Ui)>, |ui| {
            if icon_button(ui, theme::icon::DELETE, "Remover") {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        items.remove(i);
        changed = true;
    }
    if !items.is_empty() {
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top() - 1.0, egui::Stroke::new(1.0, p.line));
        ui.add_space(6.0);
    }
    let (mut add, mut enter) = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            add = ui.add_enabled(!input.trim().is_empty(), egui::Button::new("Adicionar")).clicked();
            if ui.button("Procurar…").clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_folder() {
                    *input = f.display().to_string();
                }
            }
            // Fundo do cartão é surface2: a caixa usa surface para aparecer.
            let edit = egui::TextEdit::singleline(input).id_salt(id).hint_text(placeholder).background_color(p.surface).desired_width(ui.available_width());
            let resp = ui.add(edit);
            enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
    });
    ui.add_space(6.0);
    let t = input.trim().to_string();
    if (add || enter) && !t.is_empty() {
        if !items.contains(&t) {
            items.push(t);
            changed = true;
        }
        input.clear();
    }
    changed
}

/// Faixa das abas do índice para quem não é administrador. Devolve se pediu para desbloquear.
pub(in crate::app) fn locked_banner(ui: &mut egui::Ui) -> bool {
    let p = theme::palette(ui.ctx());
    let mut clicked = false;
    egui::Frame::new().fill(p.accent_soft).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(theme::icon::LOCK).font(theme::icon_font(16.0)).color(p.accent));
            ui.add_space(6.0);
            let text_w = (ui.available_width() - CONTROL_W).max(120.0);
            ui.vertical(|ui| {
                ui.set_width(text_w);
                ui.label(RichText::new("Somente administradores alteram o índice").color(p.text));
                ui.label(RichText::new("Ele é compartilhado por todos os usuários deste computador.").small().color(p.text2));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = egui::Button::new(RichText::new("Desbloquear…").color(p.on_accent)).fill(p.accent).min_size(egui::vec2(0.0, 28.0));
                clicked = ui.add(button).on_hover_text("Reabre o BuscaUltra como administrador").clicked();
            });
        });
    });
    ui.add_space(12.0);
    clicked
}
