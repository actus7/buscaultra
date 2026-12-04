//! Pedido para desabilitar itens de inicialização (com confirmação, pelo diálogo compartilhado
//! de `widgets::dialog`).

use eframe::egui;

use super::rows::display_name;
use super::state::{self, Shared};
use crate::widgets::{confirm_modal, Ask};

/// Pedido para desabilitar os itens guardados em `state.confirm`; confirmado, aplica a ação.
pub(super) fn disable_items(ctx: &egui::Context, shared: &Shared) {
    let Some(items) = state::lock(shared).confirm.clone() else {
        return;
    };
    let title = match items.as_slice() {
        [one] => format!("Desabilitar “{}”?", display_name(one)),
        many => format!("Desabilitar {} itens?", many.len()),
    };
    let ask = Ask {
        id: "inicializacao-desabilitar",
        title: &title,
        text: "Eles deixam de iniciar com o Windows. Para voltar atrás, habilite de novo.",
        ok: "Desabilitar",
    };
    match confirm_modal(ctx, &ask) {
        Some(true) => {
            state::lock(shared).confirm = None;
            state::set_enabled(ctx, shared, items, false);
        }
        Some(false) => state::lock(shared).confirm = None,
        None => {}
    }
}
