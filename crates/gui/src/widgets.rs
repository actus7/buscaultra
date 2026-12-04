//! Controles no estilo do macOS/iOS: interruptor, controle segmentado,
//! pílulas de filtro e cápsulas de tipo.

use eframe::egui::{self, Color32, FontId, RichText, Sense, Stroke};

use crate::theme::{self, radius, Tone};

mod action_bar;
mod dialog;
mod menu;
mod metrics;
mod states;

#[allow(unused_imports)] // API pública para as abas; some quando todas migrarem.
pub use action_bar::{action_bar, fit_count, visible_count, Action, Variant};
#[allow(unused_imports)] // primary/secondary/sheet: adotados pelas subjanelas aos poucos.
pub use dialog::{confirm_modal, info_modal, primary_button, secondary_button, sheet, Ask, Sheet};
pub use menu::{context_menu, entries_ui, MenuEntry};
#[allow(unused_imports)]
pub use metrics::{metric_card, page_header, Metric};
#[allow(unused_imports)]
pub use states::{state_view, StateKind};

const ANIM: f32 = 0.15;
const SWITCH: egui::Vec2 = egui::vec2(34.0, 20.0);
const KNOB_R: f32 = 8.0;
const SEGMENT_PAD: f32 = 14.0;

/// Interruptor liga/desliga; a resposta vem com `changed()` quando muda.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(SWITCH, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let value = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), value, ""));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = theme::palette(ui.ctx());
    let t = ui.ctx().animate_bool_with_time(resp.id, value, ANIM);
    let fill = p.switch_off.lerp_to_gamma(p.accent, t);
    let fill = if ui.is_enabled() { fill } else { fill.gamma_multiply(0.5) };
    let painter = ui.painter();
    painter.rect_filled(rect, rect.height() / 2.0, fill);
    let x = egui::lerp((rect.left() + rect.height() / 2.0)..=(rect.right() - rect.height() / 2.0), t);
    let center = egui::pos2(x, rect.center().y);
    painter.circle_filled(center + egui::vec2(0.0, 0.5), KNOB_R + 0.5, Color32::from_black_alpha(40));
    painter.circle_filled(center, KNOB_R, p.knob);
    focus_ring(ui, &resp, rect.height() / 2.0);
    resp
}

/// Anel de foco do teclado (Tab) em volta do controle.
fn focus_ring(ui: &egui::Ui, resp: &egui::Response, radius: f32) {
    if resp.has_focus() {
        let p = theme::palette(ui.ctx());
        ui.painter().rect_stroke(resp.rect.expand(2.0), radius + 2.0, Stroke::new(2.0, p.accent_line), egui::StrokeKind::Outside);
    }
}

/// Controle segmentado (`[ Nome | Conteúdo ]`); o fundo da opção escolhida desliza.
pub fn segmented(ui: &mut egui::Ui, selected: &mut usize, labels: &[&str], height: f32) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let font = FontId::proportional(12.5);
    let widest = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap((*l).to_string(), font.clone(), Color32::PLACEHOLDER).size().x)
        .fold(0.0, f32::max);
    let seg_w = widest + 2.0 * SEGMENT_PAD;
    let inset = 3.0;
    let size = egui::vec2(seg_w * labels.len() as f32 + 2.0 * inset, height);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        // Pelo teclado (Espaço/Enter) não há ponteiro: passa para a próxima opção.
        let i = match resp.interact_pointer_pos() {
            Some(pos) => (((pos.x - rect.left() - inset) / seg_w) as usize).min(labels.len() - 1),
            None => (*selected + 1) % labels.len(),
        };
        if i != *selected {
            *selected = i;
            resp.mark_changed();
        }
    }
    let current = *selected;
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::RadioGroup, ui.is_enabled(), labels[current]));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let dark = ui.visuals().dark_mode;
    let x = ui.ctx().animate_value_with_time(resp.id, current as f32, ANIM);
    let painter = ui.painter();
    let radius = 9.0;
    painter.rect_filled(rect, radius, if dark { p.surface2 } else { p.surface3 });
    let knob = egui::Rect::from_min_size(
        egui::pos2(rect.left() + inset + x * seg_w, rect.top() + inset),
        egui::vec2(seg_w, rect.height() - 2.0 * inset),
    );
    painter.rect_filled(knob.translate(egui::vec2(0.0, 0.5)), radius - 2.0, Color32::from_black_alpha(if dark { 60 } else { 22 }));
    painter.rect_filled(knob, radius - 2.0, p.segment_knob);
    for (i, label) in labels.iter().enumerate() {
        let color = if i == current { p.text } else { p.text2 };
        let galley = painter.layout_no_wrap((*label).to_string(), font.clone(), color);
        let cell = egui::Rect::from_min_size(egui::pos2(rect.left() + inset + i as f32 * seg_w, rect.top()), egui::vec2(seg_w, rect.height()));
        painter.galley(cell.center() - galley.size() / 2.0, galley, color);
    }
    focus_ring(ui, &resp, radius);
    resp
}

/// Botão-pílula de filtro ("Data ⌄"); ativo fica tingido do destaque.
pub fn pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let mut job = egui::text::LayoutJob::default();
    let color = if active { p.accent } else { p.text2 };
    RichText::new(label).color(color).append_to(&mut job, ui.style(), egui::FontSelection::Default, egui::Align::Center);
    RichText::new(format!("  {}", theme::icon::CHEVRON)).font(theme::icon_font(9.0)).color(color).append_to(
        &mut job,
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    let (fill, stroke) = if active { (p.accent_soft, p.accent_line) } else { (p.surface, p.line) };
    let resp = ui.add(egui::Button::new(job).fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(radius::PILL));
    focus_ring(ui, &resp, radius::PILL);
    resp
}

/// Pílula de estado (texto tingido pelo tom), usada em status e rótulos.
pub fn status_pill(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let color = theme::tone_color(&p, tone);
    let fill = color.gamma_multiply(0.14);
    let label = RichText::new(text).color(color).font(theme::text_font(theme::TextRole::Label));
    ui.add(egui::Button::new(label).fill(fill).stroke(Stroke::NONE).corner_radius(radius::PILL).sense(Sense::hover()))
}

/// "✕" pequeno ao lado de uma pílula ativa.
pub fn clear_button(ui: &mut egui::Ui, tip: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let text = RichText::new(theme::icon::CLEAR).font(theme::icon_font(9.0)).color(p.text3);
    ui.add(egui::Button::new(text).frame(false)).on_hover_text(tip).clicked()
}

/// Cápsula de tipo ("Documentos"): só texto; a escolhida fica tingida.
pub fn capsule(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let text = RichText::new(label).color(if on { p.accent } else { p.text2 });
    let fill = if on { p.accent_soft } else { Color32::TRANSPARENT };
    let resp = ui.add(egui::Button::new(text).fill(fill).stroke(Stroke::NONE).corner_radius(radius::PILL));
    focus_ring(ui, &resp, radius::PILL);
    resp
}

/// Item de menu com atalho à direita.
pub fn menu_item(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>, shortcut: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let resp = ui.add(egui::Button::new(label).frame(false).shortcut_text(RichText::new(shortcut).color(p.text3)).min_size(egui::vec2(ui.available_width(), 26.0)));
    resp.clicked()
}
