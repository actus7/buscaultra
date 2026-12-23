//! Atalhos da aba Processos. Só agem com a tabela em foco e sem caixa de texto ativa.
//! Del encerra (Shift+Del sem pedir); setas movem o cursor (Shift estende); ←/→ recolhem a árvore.

use buscaultra_view::process_model::{Grouping, Row};
use eframe::egui::{self, Key, Modifiers};

use super::commands::Verb;
use crate::app::App;

/// Teclas de movimento: (tecla, passo).
const MOVES: [(Key, isize); 2] = [(Key::ArrowUp, -1), (Key::ArrowDown, 1)];

impl App {
    pub(in crate::app) fn process_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.processes.confirm.is_some() || !self.processes.table.focused {
            return;
        }
        if consume(ctx, Modifiers::SHIFT, Key::Delete) {
            self.processes.request(ctx, Verb::Terminate, true);
        } else if consume(ctx, Modifiers::NONE, Key::Delete) {
            self.processes.request(ctx, Verb::Terminate, false);
        }
        for (key, delta) in MOVES {
            if consume(ctx, Modifiers::SHIFT, key) {
                self.move_cursor(delta, true);
            } else if consume(ctx, Modifiers::NONE, key) {
                self.move_cursor(delta, false);
            }
        }
        if consume(ctx, Modifiers::NONE, Key::ArrowRight) {
            self.fold_cursor(true);
        } else if consume(ctx, Modifiers::NONE, Key::ArrowLeft) {
            self.fold_cursor(false);
        }
    }

    fn move_cursor(&mut self, delta: isize, extend: bool) {
        let st = &mut self.processes;
        st.selection.step(&st.order, delta, extend);
        if let Some(row) = st.selection.cursor().and_then(|k| st.order.iter().position(|o| *o == Some(k))) {
            st.table.ensure_visible(row);
        }
    }

    /// Abre (`expand`) ou recolhe o processo do cursor, se ele tem filhos e a visão é árvore.
    fn fold_cursor(&mut self, expand: bool) {
        let st = &mut self.processes;
        if st.grouping != Grouping::Tree {
            return;
        }
        let Some(key) = st.selection.cursor() else { return };
        let Some(row) = st.order.iter().position(|o| *o == Some(key)) else { return };
        if !matches!(st.rows.get(row), Some(Row::Process { has_children: true, .. })) {
            return;
        }
        if expand {
            st.collapsed.remove(&key);
        } else {
            st.collapsed.insert(key);
        }
        st.invalidate();
    }
}

fn consume(ctx: &egui::Context, mods: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| i.consume_key(mods, key))
}
