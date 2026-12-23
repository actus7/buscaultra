//! Barra de abas no topo e troca de aba.

use eframe::egui::{self, Color32, RichText};

use super::{layout::empty_view, App, SEARCH_BOX_H};
use crate::prefs::Tab;
use crate::theme;

const TAB_H: f32 = 30.0;
/// Respiro lateral do texto dentro de cada aba.
const TAB_PAD_X: f32 = 12.0;
/// Espaço entre abas dentro do trilho.
const TAB_GAP: f32 = 2.0;
/// Folga entre o trilho e as abas.
const TRACK_PAD: f32 = 3.0;
const TRACK_RADIUS: u8 = 10;
const KNOB_RADIUS: u8 = 7;
/// Duração do deslize da pílula ativa (Fluent: 167 ms).
const SLIDE_SECS: f32 = 0.167;

/// Glifo Segoe Fluent de cada aba.
fn icon(tab: Tab) -> &'static str {
    match tab {
        Tab::Busca => theme::icon::SEARCH,
        Tab::Espaco => theme::icon::DRIVE,
        Tab::Processos => "\u{E9D9}",
        Tab::Desempenho => "\u{E9F3}",
        Tab::Historico => "\u{E81C}",
        Tab::Conexoes => "\u{E774}",
        Tab::Servicos => "\u{E713}",
        Tab::Inicializacao => "\u{E7E8}",
    }
}

/// Abas que mostram a caixa de busca (Busca e Espaço, onde o texto destaca o mapa).
pub(super) fn has_search_box(tab: Tab) -> bool {
    matches!(tab, Tab::Busca | Tab::Espaco)
}

/// Largura do botão ⋯ (mesma do botão de ferramenta da barra).
const OVERFLOW_W: f32 = 32.0;

/// Quantas abas cabem em `avail`, reservando `more_w` para o ⋯ quando alguma fica de fora.
pub(super) fn fit_count(widths: &[f32], avail: f32, more_w: f32) -> usize {
    if widths.iter().sum::<f32>() <= avail {
        return widths.len();
    }
    let mut used = more_w;
    let mut count = 0;
    for w in widths {
        if used + w > avail {
            break;
        }
        used += w;
        count += 1;
    }
    count
}

/// Ícone, e rótulo se `with_label`, na mesma linha, com fontes diferentes.
fn tab_job(ui: &egui::Ui, tab: Tab, color: Color32, with_label: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let align = egui::Align::Center;
    RichText::new(icon(tab)).font(theme::icon_font(13.0)).color(color).append_to(&mut job, ui.style(), egui::FontSelection::Default, align);
    if with_label {
        RichText::new(format!("  {}", tab.label())).color(color).append_to(&mut job, ui.style(), egui::FontSelection::Default, align);
    }
    job
}

/// Largura de uma aba, com o espaço até a próxima.
fn tab_width(ui: &egui::Ui, tab: Tab, with_label: bool) -> f32 {
    let text = ui.painter().layout_job(tab_job(ui, tab, Color32::TRANSPARENT, with_label)).size().x;
    text + 2.0 * TAB_PAD_X + TAB_GAP
}

/// Cor do trilho: um degrau acima do fundo nos dois temas.
fn track_fill(ui: &egui::Ui) -> Color32 {
    let p = theme::palette(ui.ctx());
    if ui.visuals().dark_mode { p.surface2 } else { p.surface3 }
}

/// Reserva o espaço de uma aba; o desenho vem depois, por cima da pílula.
fn tab_slot(ui: &mut egui::Ui, tab: Tab, active: bool, with_label: bool) -> egui::Response {
    let size = egui::vec2(tab_width(ui, tab, with_label) - TAB_GAP, TAB_H);
    let (_, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let number = Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0) + 1;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, tab.label()));
    resp.on_hover_text(format!("{} (Ctrl+{number})", tab.label()))
}

/// Pílula da aba ativa, deslizando da posição anterior.
fn paint_knob(ui: &egui::Ui, target: egui::Rect) {
    let p = theme::palette(ui.ctx());
    let id = egui::Id::unique("aba-ativa");
    let left = ui.ctx().animate_value_with_time(id.with("x"), target.left(), SLIDE_SECS);
    let width = ui.ctx().animate_value_with_time(id.with("w"), target.width(), SLIDE_SECS);
    let knob = egui::Rect::from_min_size(egui::pos2(left, target.top()), egui::vec2(width, target.height()));
    // Sombra curta embaixo: dá volume sem borda.
    ui.painter().rect_filled(knob.translate(egui::vec2(0.0, 1.0)), KNOB_RADIUS, Color32::from_black_alpha(40));
    ui.painter().rect_filled(knob, KNOB_RADIUS, p.accent);
}

/// Ícone e rótulo de uma aba, com hover e anel de foco.
fn paint_tab(ui: &egui::Ui, resp: &egui::Response, tab: Tab, active: bool, with_label: bool) {
    let p = theme::palette(ui.ctx());
    let rect = resp.rect;
    if !active && resp.hovered() {
        ui.painter().rect_filled(rect, KNOB_RADIUS, p.hover);
    }
    let color = match (active, resp.hovered()) {
        (true, _) => p.on_accent,
        (false, true) => p.text,
        (false, false) => p.text2,
    };
    let galley = ui.painter().layout_job(tab_job(ui, tab, color, with_label));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(1.0), KNOB_RADIUS, egui::Stroke::new(2.0, p.accent_line), egui::StrokeKind::Outside);
    }
}

/// Aba ainda sem conteúdo nesta versão.
pub(super) fn placeholder(ui: &mut egui::Ui, tab: Tab) {
    empty_view(ui, icon(tab), "Em construção", &format!("{} chega nas próximas versões.", tab.label()), None);
}

impl App {
    /// Linha de abas. Sem espaço, some o rótulo; sem espaço nem para os ícones, o resto vai para o ⋯.
    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_width() - 2.0 * TRACK_PAD;
        let full: Vec<f32> = Tab::ALL.iter().map(|t| tab_width(ui, *t, true)).collect();
        let icons: Vec<f32> = Tab::ALL.iter().map(|t| tab_width(ui, *t, false)).collect();
        let (with_label, shown) = if full.iter().sum::<f32>() <= avail {
            (true, Tab::ALL.len())
        } else if icons.iter().sum::<f32>() + OVERFLOW_W <= avail {
            (false, Tab::ALL.len())
        } else {
            (false, fit_count(&icons, avail, OVERFLOW_W))
        };
        let current = self.prefs.tab;
        let mut picked = None;
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(track_fill(ui))
                .corner_radius(TRACK_RADIUS)
                .inner_margin(TRACK_PAD)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = TAB_GAP;
                    // Reserva tudo antes de pintar: a pílula fica embaixo dos textos.
                    let slots: Vec<(Tab, egui::Response)> = Tab::ALL
                        .into_iter()
                        .take(shown)
                        .map(|tab| (tab, tab_slot(ui, tab, tab == current, with_label)))
                        .collect();
                    if let Some((_, r)) = slots.iter().find(|(t, _)| *t == current) {
                        paint_knob(ui, r.rect);
                    }
                    for (tab, resp) in &slots {
                        paint_tab(ui, resp, *tab, *tab == current, with_label);
                        if resp.clicked() {
                            picked = Some(*tab);
                        }
                    }
                });
            if shown < Tab::ALL.len() {
                let more = Self::tool_button(ui, theme::icon::MORE, "Mais abas");
                egui::Popup::menu(&more).width(200.0).show(|ui| {
                    for tab in Tab::ALL.into_iter().skip(shown) {
                        if crate::widgets::menu_item(ui, tab.label(), "") {
                            picked = Some(tab);
                        }
                    }
                });
            }
        });
        if let Some(tab) = picked {
            egui::Popup::close_all(ui.ctx());
            self.set_tab(tab);
        }
    }

    /// Troca de aba. Entrar em Espaço abre o mapa; voltar à Busca refaz a busca.
    pub(super) fn set_tab(&mut self, tab: Tab) {
        if self.prefs.tab == tab {
            return;
        }
        if self.prefs.tab == Tab::Desempenho {
            self.desempenho.mark_gap();
        }
        self.prefs.tab = tab;
        self.save_prefs();
        match tab {
            Tab::Espaco => self.enter_space(),
            Tab::Busca => {
                self.focus_search = true;
                self.search(false);
            }
            _ => {}
        }
    }

    /// Atalhos de busca (Ctrl+F, Alt+T...) levam à Busca quando a aba atual não tem caixa.
    pub(super) fn show_search_tab(&mut self) {
        if !has_search_box(self.prefs.tab) {
            self.set_tab(Tab::Busca);
        }
    }

    /// Conteúdo de uma aba que não é Busca nem Espaço.
    pub(super) fn tab_content(&mut self, ui: &mut egui::Ui, tab: Tab) {
        match tab {
            Tab::Desempenho => self.performance_view(ui),
            Tab::Processos => self.process_view(ui),
            Tab::Historico => self.history_view(ui),
            Tab::Conexoes => self.connections_view(ui),
            Tab::Servicos => self.services_view(ui),
            Tab::Inicializacao => self.startup_view(ui),
            _ => placeholder(ui, tab),
        }
    }

    /// Texto do filtro da aba (Busca e Espaço: a busca). Abas sem filtro devolvem vazio.
    pub(super) fn tab_filter(&self, tab: Tab) -> &str {
        match tab {
            Tab::Busca | Tab::Espaco => &self.query,
            Tab::Processos => &self.processes.filter,
            Tab::Conexoes => &self.connections_filter,
            Tab::Servicos => &self.services_filter,
            Tab::Inicializacao => &self.startup_filter,
            Tab::Desempenho | Tab::Historico => "",
        }
    }

    /// Campo editável do filtro da aba; `None` quando a aba não filtra.
    fn tab_filter_mut(&mut self, tab: Tab) -> Option<&mut String> {
        match tab {
            Tab::Busca | Tab::Espaco => Some(&mut self.query),
            Tab::Processos => Some(&mut self.processes.filter),
            Tab::Conexoes => Some(&mut self.connections_filter),
            Tab::Servicos => Some(&mut self.services_filter),
            Tab::Inicializacao => Some(&mut self.startup_filter),
            Tab::Desempenho | Tab::Historico => None,
        }
    }

    /// Dica da caixa; `None` mostra "Sem filtro nesta aba" no lugar do campo.
    fn filter_hint(tab: Tab) -> Option<&'static str> {
        match tab {
            Tab::Processos => Some("Filtrar processos…"),
            Tab::Conexoes => Some("Filtrar conexões…"),
            Tab::Servicos => Some("Filtrar serviços…"),
            Tab::Inicializacao => Some("Filtrar inicialização…"),
            Tab::Busca | Tab::Espaco | Tab::Desempenho | Tab::Historico => None,
        }
    }

    /// Caixa de filtro da barra superior nas abas que não são Busca nem Espaço.
    pub(super) fn tab_filter_box(&mut self, ui: &mut egui::Ui, tab: Tab) {
        let p = theme::palette(ui.ctx());
        let hint = Self::filter_hint(tab);
        egui::Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(10)
            .inner_margin(egui::Margin { left: 12, right: 8, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.set_height(SEARCH_BOX_H);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(RichText::new(theme::icon::SEARCH).font(theme::icon_font(15.0)).color(p.text3));
                    match (hint, self.tab_filter_mut(tab)) {
                        (Some(hint), Some(text)) => {
                            let edit = egui::TextEdit::singleline(text)
                                .hint_text(hint)
                                .frame(egui::Frame::NONE)
                                .font(egui::FontId::proportional(15.0))
                                .desired_width(ui.available_width());
                            if ui.add(edit).changed() {
                                self.on_tab_filter_changed(tab);
                            }
                        }
                        _ => {
                            ui.label(RichText::new("Sem filtro nesta aba").color(p.text3));
                        }
                    }
                });
            });
    }

    /// Reaplica o filtro da aba depois de uma edição.
    fn on_tab_filter_changed(&mut self, tab: Tab) {
        if tab == Tab::Processos {
            self.processes.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit_count;

    #[test]
    fn fit_count_keeps_all_tabs_when_they_fit() {
        assert_eq!(fit_count(&[40.0, 40.0], 100.0, 32.0), 2);
    }

    #[test]
    fn fit_count_reserves_room_for_the_overflow_button() {
        // 4 abas de 40 px em 150 px: o ⋯ (32) reserva espaço; 32 + 40 + 40 = 112 cabe e a terceira (152) não.
        assert_eq!(fit_count(&[40.0, 40.0, 40.0, 40.0], 150.0, 32.0), 2);
        // Tudo cabe sem o ⋯: nenhuma aba vai para ele.
        assert_eq!(fit_count(&[40.0, 40.0, 40.0], 130.0, 32.0), 3);
    }

    #[test]
    fn fit_count_is_zero_when_nothing_fits_beside_overflow() {
        assert_eq!(fit_count(&[40.0], 30.0, 32.0), 0);
    }
}
