//! Montagem de cada quadro: barras, painel central de cada aba e a lista da Busca.

use eframe::egui::{self, RichText};

use super::{menu, preview, App};
use crate::list::{self, ListInput};
use crate::prefs::Tab;
use crate::theme;

const EMPTY_ICON: f32 = 64.0;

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
    fn results_body(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        if self.prefs.show_preview {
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
                    self.empty_state(ui);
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
}
