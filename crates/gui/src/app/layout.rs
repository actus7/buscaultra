//! Montagem de cada quadro: barras, painel central de cada aba e a lista da Busca.

use eframe::egui::{self, RichText};

use super::{menu, preview, App, Empty};
use crate::list::{self, ListInput};
use crate::prefs::Tab;
use crate::theme::{self, control, space};
use crate::widgets::{state_view, StateKind};

const EMPTY_ICON: f32 = 64.0;
/// Largura do trilho que recolhe o painel de detalhes na janela estreita.
const RAIL_W: f32 = 36.0;

/// Ícone num círculo suave, título, texto e um botão opcional; devolve se foi clicado.
pub(super) fn empty_view(ui: &mut egui::Ui, glyph: &str, title: &str, text: &str, button: Option<&str>) -> bool {
    let p = theme::palette(ui.ctx());
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.26);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(EMPTY_ICON, EMPTY_ICON), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), EMPTY_ICON / 2.0, p.accent_soft);
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, theme::icon_font(26.0), p.accent);
        ui.add_space(14.0);
        ui.label(RichText::new(title).font(theme::semibold(17.0)).color(p.text));
        ui.add_space(4.0);
        ui.set_max_width(460.0);
        ui.label(RichText::new(text).color(p.text2));
        if let Some(label) = button {
            ui.add_space(14.0);
            let b = egui::Button::new(RichText::new(label).color(p.on_accent)).fill(p.accent).min_size(egui::vec2(0.0, 30.0));
            clicked = ui.add(b).clicked();
        }
    });
    clicked
}

impl App {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.remember_geometry(&ctx);
        self.handle_keys(&ctx);
        self.handle_dropped(&ctx);
        self.handle_dropped_file(&ctx);
        let p = theme::palette(&ctx);
        let dark = ctx.global_style().visuals.dark_mode;
        if self.chrome_dark != Some(dark) {
            crate::chrome::apply(self.hwnd, dark, p.bg, p.line, p.text2);
            self.chrome_dark = Some(dark);
        }
        ui.painter().rect_filled(ui.max_rect(), 0.0, p.bg);
        egui::Panel::top("topo")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 8 }))
            .show(ui, |ui| {
                self.top_bar(ui);
                if self.prefs.tab == Tab::Busca {
                    ui.add_space(6.0);
                    self.filter_bar(ui);
                }
            });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(p.bg2).inner_margin(egui::Margin::symmetric(12, 5)))
            .show(ui, |ui| self.status_bar(ui));
        match self.prefs.tab {
            Tab::Busca => self.results_body(ui, frame, &ctx),
            tab => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 8)))
                    .show(ui, |ui| if tab == Tab::Espaco { self.space_view(ui) } else { self.tab_content(ui, tab) });
            }
        }
        self.show_dialog(&ctx);
        self.show_settings(&ctx);
        self.show_toasts(&ctx);
    }

    /// Aba Busca: painel de detalhes à direita e a lista (ou o aviso de lista vazia) no centro.
    /// Janela estreita (Compact): o painel recolhe num trilho; aberto, ocupa a área da lista.
    fn results_body(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        let compact = janela_compacta(ctx);
        if compact && self.compact_preview {
            self.compact_detail(ui, ctx);
            return;
        }
        if compact {
            self.preview_rail(ui, ctx);
        } else if self.prefs.show_preview {
            self.update_preview(ctx);
            let panel = egui::Panel::right("previa")
                .resizable(true)
                .default_size(self.prefs.preview_width)
                .size_range(preview::MIN_W..=preview::MAX_W)
                .frame(egui::Frame::new().fill(p.bg2).inner_margin(egui::Margin::symmetric(14, 0)))
                .show(ui, |ui| self.preview_panel(ui));
            self.prefs.preview_width = panel.response.rect.width().clamp(preview::MIN_W, preview::MAX_W);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show(ui, |ui| {
                if self.results.total == 0 {
                    self.empty_or_loading(ui);
                    return;
                }
                let single = self.single_row().cloned();
                let mut choice = None;
                let icons = &self.icons;
                let icon = |r: &buscaultra_core::search::Row| icons.get(r);
                let input = ListInput { results: &mut self.results, prefs: &mut self.prefs, icon: &icon };
                let events = list::show(ui, &mut self.list, input, |ui| choice = menu::context_menu(ui, single.as_ref()));
                if let Some(c) = choice {
                    egui::Popup::close_all(ui.ctx());
                    self.apply_menu(c);
                }
                self.handle_list_events(events, frame);
            });
    }

    /// Lista vazia: enquanto a busca roda, carregando; senão, o aviso de vazio ou de serviço.
    fn empty_or_loading(&mut self, ui: &mut egui::Ui) {
        if self.searching && matches!(self.empty, Empty::Normal) {
            state_view(ui, StateKind::Loading, "Buscando…", "Os resultados aparecem aqui assim que chegarem.", None);
        } else {
            self.empty_state(ui);
        }
    }

    /// Trilho estreito à direita (Compact) com o botão que reabre o painel de detalhes.
    fn preview_rail(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        egui::Panel::right("previa_recolhida")
            .resizable(false)
            .default_size(RAIL_W)
            .frame(egui::Frame::new().fill(p.bg2))
            .show(ui, |ui| {
                ui.add_space(space::S2);
                let icon = RichText::new(theme::icon::PREVIEW).font(theme::icon_font(15.0)).color(p.text2);
                let button = egui::Button::new(icon).frame(false).min_size(egui::vec2(RAIL_W - space::S2, control::STD));
                if ui.add(button).on_hover_text("Mostrar detalhes").clicked() {
                    self.compact_preview = true;
                }
            });
    }

    /// Painel de detalhes em tela cheia (Compact), com "Voltar à lista".
    fn compact_detail(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        self.update_preview(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg2).inner_margin(egui::Margin::symmetric(14, 0)))
            .show(ui, |ui| {
                ui.add_space(space::S2);
                let back = egui::Button::new(RichText::new(theme::icon::BACK).font(theme::icon_font(13.0)).color(p.text2)).frame(false);
                if ui.add(back).on_hover_text("Voltar à lista").clicked() {
                    self.compact_preview = false;
                }
                self.preview_panel(ui);
            });
    }
}

/// Classe de largura da janela: decide o que cabe (rótulos, colunas, painéis).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WidthClass {
    Compact,
    Regular,
    Wide,
}

const COMPACT_MAX_W: f32 = 760.0;
const REGULAR_MAX_W: f32 = 1040.0;

/// Largura da janela na faixa Compact. Usada tanto pelo layout quanto pelo botão de detalhes,
/// para que os dois escolham o mesmo estado (`compact_preview` ou `prefs.show_preview`).
pub(super) fn janela_compacta(ctx: &egui::Context) -> bool {
    width_class(ctx.content_rect().width()) == WidthClass::Compact
}

pub fn width_class(w: f32) -> WidthClass {
    if w < COMPACT_MAX_W {
        WidthClass::Compact
    } else if w < REGULAR_MAX_W {
        WidthClass::Regular
    } else {
        WidthClass::Wide
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_class_covers_the_three_bands() {
        assert_eq!(width_class(560.0), WidthClass::Compact);
        assert_eq!(width_class(759.9), WidthClass::Compact);
        assert_eq!(width_class(760.0), WidthClass::Regular);
        assert_eq!(width_class(1039.0), WidthClass::Regular);
        assert_eq!(width_class(1040.0), WidthClass::Wide);
    }
}
