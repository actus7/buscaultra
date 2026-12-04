//! Barra de ações do topo das abas. Com largura, cada botão mostra ícone e rótulo; na largura
//! compacta, só o ícone (com dica). O que não cabe vai para "⋯", de trás para frente. A primeira
//! ação `Primary` nunca é recolhida.

use eframe::egui::{self, text::LayoutJob, Color32, RichText, Stroke, TextFormat};

use crate::app::layout::{width_class, WidthClass};
use crate::theme::{self, control, radius, space, Palette, TextRole};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

pub struct Action<'a> {
    pub id: &'static str,
    pub label: &'a str,
    /// Constante de `theme::icon`.
    pub icon: &'a str,
    pub variant: Variant,
    pub enabled: bool,
    /// Explica por que está desabilitado (vira tooltip). Obrigatório quando `enabled == false`.
    pub disabled_reason: Option<&'a str>,
    pub shortcut: Option<&'a str>,
}

const ICON_SIZE: f32 = 15.0;
const MORE_ICON: &str = "\u{E712}";
/// Largura de um botão só com ícone (quadrado, altura compacta).
const ICON_ONLY_W: f32 = control::COMPACT;
const MENU_ROW_H: f32 = 26.0;
/// Folga entre botões (grade de 4 px) e entre a barra e o que vem depois dela.
const GAP: f32 = space::S2;
const EDGE: f32 = space::S3;

/// Quantas ações cabem em `avail` (larguras em ordem). Se sobrar alguma, reserva espaço para "⋯".
pub fn fit_count(widths: &[f32], avail: f32) -> usize {
    if widths.iter().sum::<f32>() <= avail {
        return widths.len();
    }
    let mut used = 0.0;
    let mut n = 0;
    for w in widths {
        if used + w + ICON_ONLY_W > avail {
            break;
        }
        used += w;
        n += 1;
    }
    n
}

/// Quantas ações ficam à mostra: `fit_count`, mas a primeira `Primary` nunca vai para "⋯".
pub fn visible_count(widths: &[f32], primary: Option<usize>, avail: f32) -> usize {
    let n = fit_count(widths, avail);
    match primary {
        Some(p) if p >= n => p + 1,
        _ => n,
    }
}

/// Desenha a barra e devolve o `id` clicado nesta passada.
pub fn action_bar(ui: &mut egui::Ui, leading: &[Action<'_>], trailing: &[Action<'_>]) -> Option<&'static str> {
    let mut clicked = None;
    let labeled = width_class(ui.available_width()) != WidthClass::Compact;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        let trailing_w: f32 = trailing.iter().map(|a| button_w(ui, a, labeled) + GAP).sum();
        let avail = ui.available_width() - trailing_w - EDGE;
        let widths: Vec<f32> = leading.iter().map(|a| button_w(ui, a, labeled)).collect();
        let primary = leading.iter().position(|a| a.variant == Variant::Primary);
        let n = visible_count(&widths, primary, avail);
        for a in &leading[..n] {
            clicked = button(ui, a, labeled).or(clicked);
        }
        if n < leading.len() {
            clicked = overflow(ui, &leading[n..]).or(clicked);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for a in trailing.iter().rev() {
                clicked = button(ui, a, labeled).or(clicked);
            }
        });
    });
    clicked
}

fn button_w(ui: &egui::Ui, a: &Action<'_>, labeled: bool) -> f32 {
    if !labeled {
        return ICON_ONLY_W;
    }
    ui.painter().layout_job(job(ui, a)).size().x + 2.0 * EDGE
}

/// Cores de cada variante. Primário desabilitado fica neutro (Fluent): não parece um botão ativo.
fn variant_look(p: &Palette, v: Variant, enabled: bool) -> (Color32, Color32, Stroke) {
    match v {
        Variant::Primary if !enabled => (p.surface2, p.text3, Stroke::new(1.0, p.line)),
        Variant::Primary => (p.accent, p.on_accent, Stroke::NONE),
        Variant::Secondary => (p.surface2, p.text, Stroke::new(1.0, p.line)),
        Variant::Danger => (p.surface2, p.danger, Stroke::new(1.0, p.line)),
        Variant::Ghost => (Color32::TRANSPARENT, p.text2, Stroke::NONE),
    }
}

fn job(ui: &egui::Ui, a: &Action<'_>) -> LayoutJob {
    let p = theme::palette(ui.ctx());
    let (_, fg, _) = variant_look(&p, a.variant, a.enabled);
    let mut job = LayoutJob::default();
    job.append(a.icon, 0.0, TextFormat { font_id: theme::icon_font(ICON_SIZE), color: fg, ..Default::default() });
    job.append(&format!("  {}", a.label), 0.0, TextFormat { font_id: theme::text_font(TextRole::Body), color: fg, ..Default::default() });
    job
}

/// Um botão. Com rótulo, mostra ícone + texto; sem, só ícone com tooltip completo.
fn button(ui: &mut egui::Ui, a: &Action<'_>, labeled: bool) -> Option<&'static str> {
    let p = theme::palette(ui.ctx());
    let (fill, fg, stroke) = variant_look(&p, a.variant, a.enabled);
    let content: egui::WidgetText = if labeled {
        job(ui, a).into()
    } else {
        RichText::new(a.icon).font(theme::icon_font(ICON_SIZE)).color(fg).into()
    };
    let height = if labeled { control::STD } else { control::COMPACT };
    let min_w = if labeled { 0.0 } else { ICON_ONLY_W };
    let button = egui::Button::new(content).fill(fill).stroke(stroke).corner_radius(radius::SM).min_size(egui::vec2(min_w, height));
    let resp = ui.add_enabled(a.enabled, button);
    let resp = if a.enabled {
        let tip = match a.shortcut {
            Some(s) => format!("{} ({s})", a.label),
            None => a.label.to_string(),
        };
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(a.disabled_reason.unwrap_or(a.label))
    };
    resp.clicked().then_some(a.id)
}

/// "⋯" com as ações que não couberam, como itens de menu.
fn overflow(ui: &mut egui::Ui, hidden: &[Action<'_>]) -> Option<&'static str> {
    let mut chosen = None;
    ui.menu_button(RichText::new(MORE_ICON).font(theme::icon_font(ICON_SIZE)), |ui| {
        for a in hidden {
            let row = egui::Button::new(format!("{}  {}", a.icon, a.label)).frame(false).min_size(egui::vec2(ui.available_width(), MENU_ROW_H));
            if ui.add_enabled(a.enabled, row).clicked() {
                chosen = Some(a.id);
                ui.close();
            }
        }
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_when_there_is_room() {
        assert_eq!(fit_count(&[100.0, 100.0], 300.0), 2);
    }

    #[test]
    fn overflow_keeps_room_for_more_button_and_drops_from_the_back() {
        // 3 botões de 100 px em 250 px: cabem 2 + "⋯" (2*100 + 28 = 228 <= 250).
        assert_eq!(fit_count(&[100.0, 100.0, 100.0], 250.0), 2);
        assert_eq!(fit_count(&[100.0, 100.0, 100.0], 120.0), 0);
    }

    #[test]
    fn primary_action_is_never_collapsed() {
        assert_eq!(visible_count(&[100.0, 100.0, 100.0], Some(2), 120.0), 3);
        assert_eq!(visible_count(&[100.0, 100.0, 100.0], Some(0), 250.0), 2);
    }

    #[test]
    fn disabled_primary_loses_the_accent_fill() {
        let p = theme::palette_for(true);
        assert_eq!(variant_look(&p, Variant::Primary, false).0, p.surface2);
        assert_eq!(variant_look(&p, Variant::Primary, true).0, p.accent);
    }
}
