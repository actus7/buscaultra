//! Barra de abas no topo e troca de aba.

use eframe::egui::{self, Color32, RichText};

use super::{layout::empty_view, App, SEARCH_BOX_H};
use crate::prefs::Tab;
use crate::theme;

const TAB_H: f32 = 30.0;
/// Recuo do sublinhado da aba ativa, dos dois lados.
const UNDERLINE_INSET: f32 = 8.0;
const UNDERLINE_H: f32 = 2.0;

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

/// Ícone e rótulo na mesma linha, com fontes diferentes.
fn tab_text(ui: &egui::Ui, tab: Tab, color: Color32) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    RichText::new(icon(tab)).font(theme::icon_font(13.0)).color(color).append_to(
        &mut job,
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    RichText::new(format!("  {}", tab.label())).color(color).append_to(&mut job, ui.style(), egui::FontSelection::Default, egui::Align::Center);
    job.into()
}

/// Aba ainda sem conteúdo nesta versão.
pub(super) fn placeholder(ui: &mut egui::Ui, tab: Tab) {
    empty_view(ui, icon(tab), "Em construção", &format!("{} chega nas próximas versões.", tab.label()), None);
}

impl App {
    /// Linha de abas; a ativa leva o acento e um sublinhado. Ctrl+1..8 mostra o atalho.
    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut picked = None;
        ui.horizontal(|ui| {
            for (i, tab) in Tab::ALL.into_iter().enumerate() {
                let active = tab == self.prefs.tab;
                let color = if active { p.accent } else { p.text2 };
                let button = egui::Button::new(tab_text(ui, tab, color)).frame(false).min_size(egui::vec2(0.0, TAB_H));
                let resp = ui.add(button).on_hover_text(format!("{} (Ctrl+{})", tab.label(), i + 1));
                if active {
                    let r = resp.rect;
                    let line = egui::Rect::from_min_max(
                        egui::pos2(r.left() + UNDERLINE_INSET, r.bottom() - UNDERLINE_H),
                        egui::pos2(r.right() - UNDERLINE_INSET, r.bottom()),
                    );
                    ui.painter().rect_filled(line, 1.0, p.accent);
                }
                if resp.clicked() {
                    picked = Some(tab);
                }
            }
        });
        if let Some(tab) = picked {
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
