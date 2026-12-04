//! Janelas modais do sistema, todas com a mesma moldura (Fluent 2 / folha da Apple):
//! barra de título fixa (ícone, título, subtítulo e ✕), corpo que rola sozinho por baixo
//! dela e rodapé fixo com os botões à direita (secundário antes do principal).

use eframe::egui::{self, Margin, RichText};

use crate::theme::{self, space};

const DIALOG_W: f32 = 420.0;
const INFO_W: f32 = 480.0;
pub const BUTTON_MIN: egui::Vec2 = egui::vec2(104.0, 32.0);
const HEADER_H: f32 = 52.0;
const FOOTER_H: f32 = 60.0;
const CLOSE: f32 = 32.0;
const RADIUS: u8 = 10;
const PAD: i8 = 20;

/// Moldura de uma janela. `height: None` = altura do conteúdo; `scroll: false` = o corpo
/// cuida da própria rolagem (ex.: Configurações rola só a coluna da direita).
pub struct Sheet<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub icon: Option<&'a str>,
    pub width: f32,
    pub height: Option<f32>,
    pub scroll: bool,
}

impl<'a> Sheet<'a> {
    pub fn new(id: &'a str, title: &'a str, width: f32) -> Self {
        Self { id, title, subtitle: None, icon: None, width, height: None, scroll: true }
    }
}

/// Desenha a janela. Devolve `true` quando deve fechar (✕, Esc ou clique fora).
/// `footer` recebe a linha do rodapé já em layout da direita para a esquerda.
pub fn sheet(ctx: &egui::Context, s: &Sheet<'_>, body: impl FnOnce(&mut egui::Ui), footer: Option<&mut dyn FnMut(&mut egui::Ui)>) -> bool {
    let p = theme::palette(ctx);
    let frame = egui::Frame::new().fill(p.surface).stroke(egui::Stroke::new(1.0, p.line)).corner_radius(RADIUS).inner_margin(0);
    let mut close = false;
    let has_footer = footer.is_some();
    let modal = egui::Modal::new(egui::Id::unique(s.id)).frame(frame).show(ctx, |ui| {
        ui.set_width(s.width);
        ui.spacing_mut().item_spacing.y = 0.0;
        close = header(ui, s);
        let body_h = s.height.map(|h| h - HEADER_H - if has_footer { FOOTER_H } else { 0.0 });
        egui::Frame::new().inner_margin(Margin::same(PAD)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::S2;
            match (s.scroll, body_h) {
                (true, h) => {
                    let mut area = egui::ScrollArea::vertical().auto_shrink([false, true]);
                    if let Some(h) = h {
                        area = area.max_height(h - 2.0 * f32::from(PAD));
                    }
                    area.show(ui, body);
                }
                (false, Some(h)) => {
                    ui.set_height(h - 2.0 * f32::from(PAD));
                    body(ui);
                }
                (false, None) => body(ui),
            }
        });
        if let Some(footer) = footer {
            divider(ui);
            egui::Frame::new().inner_margin(Margin::symmetric(PAD, 14)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = space::S2;
                    footer(ui);
                });
            });
        }
    });
    close || modal.should_close()
}

/// Barra de título fixa: ícone, título e subtítulo à esquerda, ✕ à direita.
fn header(ui: &mut egui::Ui, s: &Sheet<'_>) -> bool {
    let p = theme::palette(ui.ctx());
    let mut close = false;
    egui::Frame::new().inner_margin(Margin { left: PAD, right: 10, top: 0, bottom: 0 }).show(ui, |ui| {
        ui.set_height(HEADER_H);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = space::S2;
            if let Some(icon) = s.icon {
                ui.label(RichText::new(icon).font(theme::icon_font(16.0)).color(p.accent));
            }
            ui.label(RichText::new(s.title).font(theme::semibold(15.0)).color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let x = RichText::new(theme::icon::CLEAR).font(theme::icon_font(11.0)).color(p.text2);
                let button = egui::Button::new(x).frame_when_inactive(false).corner_radius(6).min_size(egui::vec2(CLOSE, CLOSE));
                close = ui.add(button).on_hover_text("Fechar (Esc)").clicked();
                if let Some(sub) = s.subtitle {
                    // Subtítulo longo (ex.: caminho) trunca no meio do espaço livre, com o texto todo na dica.
                    ui.add(egui::Label::new(RichText::new(sub).color(p.text3)).truncate()).on_hover_text(sub);
                }
            });
        });
    });
    divider(ui);
    close
}

fn divider(ui: &mut egui::Ui) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, p.line));
}

/// Botão principal (destaque) ou de perigo; desabilitado fica neutro e mostra o motivo.
pub fn primary_button(ui: &mut egui::Ui, text: &str, danger: bool, enabled: bool, disabled_reason: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let (fill, color) = match (enabled, danger) {
        (false, _) => (p.surface2, p.text3),
        (true, true) => (p.danger, p.on_danger),
        (true, false) => (p.accent, p.on_accent),
    };
    let button = egui::Button::new(RichText::new(text).color(color)).fill(fill).min_size(BUTTON_MIN);
    let resp = ui.add_enabled(enabled, button);
    let resp = if enabled { resp } else { resp.on_disabled_hover_text(disabled_reason) };
    resp.clicked()
}

pub fn secondary_button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(egui::Button::new(text).min_size(BUTTON_MIN)).clicked()
}

/// Texto do pedido: título, explicação e o verbo do botão de confirmação.
pub struct Ask<'a> {
    pub id: &'static str,
    pub title: &'a str,
    pub text: &'a str,
    pub ok: &'a str,
}

/// Pedido modal de ação perigosa. `Some(true)` confirmou, `Some(false)` cancelou, `None` segue aberto.
pub fn confirm_modal(ctx: &egui::Context, ask: &Ask<'_>) -> Option<bool> {
    let p = theme::palette(ctx);
    let mut answer = None;
    let s = Sheet { icon: Some(theme::icon::WARN), ..Sheet::new(ask.id, ask.title, DIALOG_W) };
    let mut footer = |ui: &mut egui::Ui| {
        if primary_button(ui, ask.ok, true, true, "") {
            answer = Some(true);
        }
        if secondary_button(ui, "Cancelar") {
            answer = Some(false);
        }
    };
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let closed = sheet(ctx, &s, |ui| {
        ui.label(RichText::new(ask.text).color(p.text2));
    }, Some(&mut footer));
    if closed {
        answer = Some(false);
    }
    // Enter confirma (só quando nada mais está com o foco do teclado).
    if enter && answer.is_none() && ctx.memory(|m| m.focused().is_none()) {
        answer = Some(true);
    }
    answer
}

/// Painel de propriedades: pares "rótulo: valor" em grade. Devolve `true` quando deve fechar.
pub fn info_modal(ctx: &egui::Context, id: &'static str, title: &str, rows: &[(&str, String)]) -> bool {
    let p = theme::palette(ctx);
    let mut close = false;
    let s = Sheet { icon: Some(theme::icon::INFO), height: Some(INFO_MAX_H).filter(|_| rows.len() > INFO_SCROLL_ROWS), ..Sheet::new(id, title, INFO_W) };
    let mut footer = |ui: &mut egui::Ui| close = secondary_button(ui, "Fechar");
    let closed = sheet(ctx, &s, |ui| {
        egui::Grid::new(id).num_columns(2).spacing([space::S4, space::S2]).show(ui, |ui| {
            for (key, value) in rows {
                ui.label(RichText::new(*key).color(p.text3));
                ui.add(egui::Label::new(RichText::new(value.as_str()).color(p.text)).wrap().selectable(true));
                ui.end_row();
            }
        });
    }, Some(&mut footer));
    close || closed
}

/// Acima de tantas linhas, as propriedades rolam dentro de uma altura fixa.
const INFO_SCROLL_ROWS: usize = 12;
const INFO_MAX_H: f32 = 520.0;
