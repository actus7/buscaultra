//! Menu de contexto declarativo: cada tipo de linha descreve suas ações como
//! `MenuEntry` (função pura, testável) e este módulo só desenha e devolve a escolha.

use eframe::egui::{self, text::{LayoutJob, TextFormat}, Color32, RichText};

use crate::theme::{self, icon_font};

/// Item de um menu. `T` é o identificador de ação de quem monta o menu.
pub enum MenuEntry<T: Copy> {
    Item { id: T, label: &'static str, icon: &'static str, shortcut: Option<&'static str>, danger: bool, enabled: bool },
    Separator,
    Submenu { label: &'static str, icon: &'static str, items: Vec<MenuEntry<T>> },
}

/// Desenha os itens dentro de um menu já aberto e devolve o escolhido nesta passada.
pub fn entries_ui<T: Copy>(ui: &mut egui::Ui, entries: &[MenuEntry<T>]) -> Option<T> {
    let p = theme::palette(ui.ctx());
    let mut chosen = None;
    for entry in entries {
        match entry {
            MenuEntry::Separator => {
                ui.separator();
            }
            MenuEntry::Item { id, label, icon, shortcut, danger, enabled } => {
                let color = if *danger { p.danger } else { p.text };
                let text = icon_label(ui, icon, label, color);
                let mut button = egui::Button::new(text).frame(false).min_size(egui::vec2(ui.available_width(), 26.0));
                if let Some(s) = shortcut {
                    button = button.shortcut_text(RichText::new(*s).color(p.text3));
                }
                let resp = ui.add_enabled(*enabled, button);
                if resp.clicked() {
                    chosen = Some(*id);
                    ui.close();
                }
            }
            MenuEntry::Submenu { label, icon, items } => {
                ui.menu_button(icon_label(ui, icon, label, p.text), |ui| {
                    if let Some(id) = entries_ui(ui, items) {
                        chosen = Some(id);
                    }
                });
            }
        }
    }
    chosen
}

/// Rótulo com o glifo na fonte de ícones e o texto na fonte do corpo (senão o glifo vira caixa).
fn icon_label(ui: &egui::Ui, icon: &str, label: &str, color: Color32) -> LayoutJob {
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mut job = LayoutJob::default();
    job.append(icon, 0.0, TextFormat { font_id: icon_font(13.0), color, ..Default::default() });
    job.append(&format!("  {label}"), 0.0, TextFormat { font_id: body, color, ..Default::default() });
    job
}

/// Abre o menu de contexto no `resp` (clique direito). Devolve a ação escolhida.
pub fn context_menu<T: Copy>(resp: &egui::Response, entries: &[MenuEntry<T>]) -> Option<T> {
    let mut chosen = None;
    resp.context_menu(|ui| chosen = entries_ui(ui, entries));
    chosen
}
