//! Aba Geral das Configurações: aparência, comportamento (atalhos e
//! inicialização) e monitores. Os dois atalhos globais usam o mesmo editor.

use eframe::egui::{self, RichText};

use super::widgets::{field, group, switch};
use super::Settings;
use crate::actions::Outcome;
use crate::prefs::{Density, Theme};
use crate::{autostart, theme};
use super::super::App;

/// Atalho global em edição nas Configurações.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HotkeyKind {
    Search,
    Tasks,
}

impl HotkeyKind {
    fn label(self) -> &'static str {
        match self {
            Self::Search => "Atalho global",
            Self::Tasks => "Atalho de tarefas",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Search => "Mostra/oculta o BuscaUltra de qualquer lugar. Clique e pressione as teclas; Backspace remove.",
            Self::Tasks => "Abre a aba Processos de qualquer lugar, ou esconde a janela. Clique e pressione as teclas; Backspace remove.",
        }
    }
}

/// Nome do acelerador no formato aceito pelo `global-hotkey` (ex.: `Ctrl+Alt+Space`).
fn accelerator(key: egui::Key, mods: egui::Modifiers) -> Option<String> {
    use egui::Key;
    let name = match key {
        Key::Space => "Space".to_string(),
        Key::Comma => "Comma".into(),
        Key::Period => "Period".into(),
        Key::Minus => "Minus".into(),
        Key::Slash => "Slash".into(),
        Key::Semicolon => "Semicolon".into(),
        Key::Backtick => "Backquote".into(),
        k => {
            let n = k.name();
            let ok = (n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()))
                || (n.starts_with('F') && n[1..].parse::<u8>().is_ok_and(|f| (1..=24).contains(&f)));
            if !ok {
                return None;
            }
            n.to_string()
        }
    };
    let is_fn = name.starts_with('F') && name.len() > 1;
    let parts: Vec<&str> =
        [(mods.ctrl, "Ctrl"), (mods.alt, "Alt"), (mods.shift, "Shift")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect();
    if parts.is_empty() && !is_fn {
        return None;
    }
    Some(parts.into_iter().chain(std::iter::once(name.as_str())).collect::<Vec<_>>().join("+"))
}

impl App {
    pub(super) fn general_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        ui.heading("Geral");
        ui.add_space(8.0);
        let mut theme_changed = false;
        let mut changed = false;
        group(ui, "Aparência", |ui| {
        field(ui, "Tema", "", |ui| {
            egui::ComboBox::from_id_salt("tema")
                .selected_text(match self.prefs.theme {
                    Theme::System => "Igual ao Windows",
                    Theme::Dark => "Escuro",
                    Theme::Light => "Claro",
                })
                .show_ui(ui, |ui| {
                    for (t, l) in [(Theme::System, "Igual ao Windows"), (Theme::Dark, "Escuro"), (Theme::Light, "Claro")] {
                        theme_changed |= ui.selectable_value(&mut self.prefs.theme, t, l).changed();
                    }
                });
        });
        field(ui, "Densidade da lista", "", |ui| {
            egui::ComboBox::from_id_salt("densidade")
                .selected_text(match self.prefs.density {
                    Density::Compact => "Compacta",
                    Density::Normal => "Normal",
                    Density::Comfortable => "Confortável",
                })
                .show_ui(ui, |ui| {
                    for (d, l) in [(Density::Compact, "Compacta"), (Density::Normal, "Normal"), (Density::Comfortable, "Confortável")] {
                        changed |= ui.selectable_value(&mut self.prefs.density, d, l).changed();
                    }
                });
        });
        field(ui, "Coluna \"Criado\"", "Mostra a data de criação na lista", |ui| changed |= switch(ui, &mut self.prefs.show_created));
        });
        group(ui, "Comportamento", |ui| {
        self.hotkey_field(ui, s, HotkeyKind::Search);
        self.hotkey_field(ui, s, HotkeyKind::Tasks);
        field(ui, "Iniciar com o Windows", "Abre minimizado na bandeja ao entrar", |ui| {
            if switch(ui, &mut s.autostart) {
                if let Err(e) = autostart::set(s.autostart) {
                    s.autostart = !s.autostart;
                    self.toasts_error_later(e);
                }
            }
        });
        field(ui, "Fechar envia para a bandeja", "O X da janela apenas esconde o aplicativo", |ui| {
            changed |= switch(ui, &mut self.prefs.close_to_tray);
        });
        field(ui, "Esc esconde a janela", "Com a busca vazia, Esc oculta o BuscaUltra", |ui| {
            changed |= switch(ui, &mut self.prefs.esc_hides);
        });
        });
        changed |= self.monitors_group(ui);
        changed |= theme_changed;
        if theme_changed {
            theme::apply(ui.ctx(), self.prefs.theme);
        }
        if changed {
            self.save_prefs();
        }
    }

    fn monitors_group(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        group(ui, "Monitores", |ui| {
            field(ui, "CPU no ícone da bandeja", "Atualiza a cada segundo, mesmo com a janela escondida", |ui| {
                changed |= switch(ui, &mut self.prefs.tray_cpu);
            });
            field(ui, "Monitor de área de trabalho", "Janela pequena com CPU, memória, GPU e rede", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_desktop);
            });
            field(ui, "Monitor sempre no topo", "Mantém o monitor de área de trabalho acima das outras janelas", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_desktop_on_top);
            });
            field(ui, "Monitor com clique através", "Os cliques passam para a janela de baixo", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_desktop_click_through);
            });
            field(ui, "Monitor na barra de tarefas", "Texto compacto à esquerda da bandeja", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_taskbar);
            });
        });
        changed
    }

    fn toasts_error_later(&mut self, e: String) {
        let _ = self.outcomes_tx.send(Outcome::Error(e));
    }
    fn hotkey_field(&mut self, ui: &mut egui::Ui, s: &mut Settings, kind: HotkeyKind) {
        let p = theme::palette(ui.ctx());
        let capturing = s.capturing_hotkey == Some(kind);
        let current = match kind {
            HotkeyKind::Search => &self.prefs.hotkey,
            HotkeyKind::Tasks => &self.prefs.task_hotkey,
        };
        let label = if capturing {
            "Pressione a combinação…".to_string()
        } else if current.is_empty() {
            "Nenhum".to_string()
        } else {
            current.clone()
        };
        let mut clicked = false;
        field(ui, kind.label(), kind.hint(), |ui| {
            let text = RichText::new(label).font(theme::data_font(12.5)).color(if capturing { p.accent } else { p.text });
            clicked = ui.add(egui::Button::new(text).min_size(egui::vec2(180.0, 26.0))).clicked();
        });
        if clicked {
            s.capturing_hotkey = if capturing { None } else { Some(kind) };
        }
        if s.capturing_hotkey != Some(kind) {
            return;
        }
        let pressed = ui.input_mut(|i| {
            let found = i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            });
            i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            found
        });
        let Some((key, mods)) = pressed else { return };
        let next = match key {
            egui::Key::Escape => {
                s.capturing_hotkey = None;
                return;
            }
            egui::Key::Backspace | egui::Key::Delete => String::new(),
            k => match accelerator(k, mods) {
                Some(a) => a,
                None => return,
            },
        };
        s.capturing_hotkey = None;
        let applied = match kind {
            HotkeyKind::Search => self.system.set_hotkey(&next),
            HotkeyKind::Tasks => self.system.set_task_hotkey(&next),
        };
        match applied {
            Ok(()) => {
                let msg = if next.is_empty() {
                    format!("{} removido", kind.label())
                } else {
                    format!("{} definido: {next}", kind.label())
                };
                match kind {
                    HotkeyKind::Search => self.prefs.hotkey = next,
                    HotkeyKind::Tasks => self.prefs.task_hotkey = next,
                }
                self.save_prefs();
                self.toast(msg);
            }
            Err(e) => self.toast_error(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    #[test]
    fn accelerator_needs_modifier_except_function_keys() {
        assert_eq!(accelerator(Key::Space, Modifiers { ctrl: true, alt: true, ..Default::default() }).as_deref(), Some("Ctrl+Alt+Space"));
        assert_eq!(accelerator(Key::F9, Modifiers::NONE).as_deref(), Some("F9"));
        assert_eq!(accelerator(Key::A, Modifiers::NONE), None);
        assert_eq!(accelerator(Key::K, Modifiers::SHIFT | Modifiers::CTRL).as_deref(), Some("Ctrl+Shift+K"));
    }

    #[test]
    fn accelerators_parse_as_global_hotkeys() {
        for text in ["Ctrl+Alt+Space", "F9", "Ctrl+Shift+K", "Alt+Backquote", "Ctrl+Alt+Escape"] {
            assert!(text.parse::<global_hotkey::hotkey::HotKey>().is_ok(), "{text}");
        }
    }
}
