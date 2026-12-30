//! Atalhos de teclado. Rodam antes dos widgets para que a caixa de busca não
//! consuma setas, Enter e Esc.

use eframe::egui::{self, Key, Modifiers};

use super::App;
use crate::actions::{Action, TextKind};
use crate::prefs::Tab;

const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };
/// Ctrl+1..8, na ordem de `Tab::ALL`.
const TAB_KEYS: [Key; 8] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];

fn take(ctx: &egui::Context, mods: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| i.consume_key(mods, key))
}

/// Tecla de navegação pressionada (qualquer Shift); devolve (tecla, shift).
fn take_nav(ctx: &egui::Context) -> Option<(Key, bool)> {
    const NAV: [Key; 6] = [Key::ArrowUp, Key::ArrowDown, Key::PageUp, Key::PageDown, Key::Home, Key::End];
    NAV.into_iter().find_map(|k| {
        if take(ctx, Modifiers::SHIFT, k) {
            Some((k, true))
        } else if take(ctx, Modifiers::NONE, k) {
            Some((k, false))
        } else {
            None
        }
    })
}

impl App {
    pub(super) fn handle_keys(&mut self, ctx: &egui::Context) {
        // Com um pedido de agente na tela, Enter, Delete e afins não agem na lista de trás.
        if self.dialog.is_some() || self.approvals.is_open() {
            return;
        }
        self.global_keys(ctx);
        if self.prefs.tab == Tab::Processos {
            self.process_keys(ctx);
            return;
        }
        let search_focused = ctx.memory(|m| m.has_focus(self.search_id));
        if self.prefs.tab != Tab::Busca {
            return;
        }
        if search_focused {
            self.search_keys(ctx);
        } else if self.list.focused {
            self.list_keys(ctx);
        }
    }

    fn global_keys(&mut self, ctx: &egui::Context) {
        if take(ctx, Modifiers::CTRL, Key::F) || take(ctx, Modifiers::CTRL, Key::L) || take(ctx, Modifiers::NONE, Key::F3) {
            self.show_search_tab();
            self.focus_search = true;
        }
        for (tab, key) in Tab::ALL.into_iter().zip(TAB_KEYS) {
            if take(ctx, Modifiers::CTRL, key) {
                self.set_tab(tab);
            }
        }
        if take(ctx, Modifiers::CTRL, Key::Q) {
            self.quit(ctx);
        }
        if take(ctx, Modifiers::CTRL, Key::E) {
            self.export();
        }
        if take(ctx, Modifiers::CTRL, Key::D) {
            self.apply_favorite_choice(super::menu::FavChoice::Save);
        }
        if take(ctx, Modifiers::NONE, Key::F5) {
            self.search(true);
        }
        if take(ctx, Modifiers::NONE, Key::F1) {
            self.open_help = true;
        }
        if take(ctx, Modifiers::CTRL, Key::Comma) {
            self.open_settings();
        }
        if take(ctx, Modifiers::ALT, Key::T) {
            self.toggle_content_mode();
        }
        if take(ctx, Modifiers::ALT, Key::P) {
            self.toggle_preview(ctx);
        }
        for (k, (_, _, key)) in super::filters::OPTIONS.iter().enumerate() {
            if take(ctx, Modifiers::ALT, *key) {
                self.toggle_option(k);
            }
        }
    }

    fn search_keys(&mut self, ctx: &egui::Context) {
        let down = take(ctx, Modifiers::NONE, Key::ArrowDown) || take(ctx, Modifiers::NONE, Key::PageDown);
        if down && self.results.total > 0 {
            if self.results.cursor.is_none() {
                self.results.select_only(0);
            }
            self.list.want_focus = true;
        }
        if take(ctx, Modifiers::CTRL, Key::Enter) {
            self.act(Action::Open { reveal: true });
        } else if take(ctx, Modifiers::NONE, Key::Enter) {
            if self.results.total == 0 { self.search(false) } else { self.act(Action::Open { reveal: false }) }
            self.focus_search = true;
        }
        if take(ctx, Modifiers::NONE, Key::Escape) {
            if !self.query.is_empty() {
                self.query.clear();
                self.search(false);
            } else if self.prefs.esc_hides {
                self.hide(ctx);
            }
            self.focus_search = true;
        }
    }

    fn list_keys(&mut self, ctx: &egui::Context) {
        if let Some((key, shift)) = take_nav(ctx) {
            self.navigate(key, shift);
        }
        let act = |app: &mut Self, mods: Modifiers, key: Key, action: Action| {
            if take(ctx, mods, key) {
                app.act(action);
            }
        };
        act(self, Modifiers::CTRL, Key::Enter, Action::Open { reveal: true });
        act(self, Modifiers::ALT, Key::Enter, Action::Properties);
        act(self, Modifiers::NONE, Key::Enter, Action::Open { reveal: false });
        act(self, Modifiers::SHIFT, Key::Delete, Action::Delete { permanent: true });
        act(self, Modifiers::NONE, Key::Delete, Action::Delete { permanent: false });
        act(self, Modifiers::NONE, Key::F2, Action::Rename(String::new()));
        act(self, CTRL_SHIFT, Key::C, Action::CopyText(TextKind::FullPath));
        // Ctrl+C/X chegam como eventos de área de transferência, não como teclas.
        let (copy, cut) = ctx.input_mut(|i| {
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let cut = i.events.iter().any(|e| matches!(e, egui::Event::Cut));
            i.events.retain(|e| !matches!(e, egui::Event::Copy | egui::Event::Cut));
            (copy, cut)
        });
        if copy {
            self.act(Action::CopyFiles { cut: false });
        }
        if cut {
            self.act(Action::CopyFiles { cut: true });
        }
        if take(ctx, Modifiers::CTRL, Key::A) {
            self.results.select_all();
        }
        // ponytail: o egui não expõe a tecla Menu; só Shift+F10 abre o menu pelo teclado.
        if take(ctx, Modifiers::SHIFT, Key::F10) {
            self.list.open_menu = true;
        }
        if take(ctx, Modifiers::NONE, Key::Escape) {
            self.focus_search = true;
        }
        // Digitar com a lista focada volta para a busca, já com o caractere.
        let typed: String = ctx.input_mut(|i| {
            let mut text = String::new();
            i.events.retain(|e| match e {
                egui::Event::Text(t) => {
                    text.push_str(t);
                    false
                }
                _ => true,
            });
            text
        });
        if !typed.is_empty() && !ctx.input(|i| i.modifiers.ctrl || i.modifiers.alt) {
            self.query.push_str(&typed);
            self.focus_search = true;
            self.search(false);
        }
    }

    fn navigate(&mut self, key: Key, shift: bool) {
        let total = self.results.total;
        if total == 0 {
            return;
        }
        let cursor = self.results.cursor.unwrap_or(0);
        let page = self.list.page_rows.saturating_sub(1).max(1);
        if key == Key::ArrowUp && cursor == 0 && !shift {
            self.focus_search = true;
            return;
        }
        let target = match key {
            Key::ArrowUp => cursor.saturating_sub(1),
            Key::ArrowDown => cursor + 1,
            Key::PageUp => cursor.saturating_sub(page),
            Key::PageDown => cursor + page,
            Key::Home => 0,
            _ => total - 1,
        };
        self.results.move_to(target, shift);
        if let Some(c) = self.results.cursor {
            self.list.ensure_visible(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_a_shortcut() {
        assert_eq!(TAB_KEYS.len(), Tab::ALL.len());
    }
}
