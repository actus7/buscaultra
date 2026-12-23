//! Entrada na tabela: clique, arraste, rolagem pela barra e menu de contexto
//! aberto no clique direito ou pelo teclado.

use super::*;

/// Linhas afetadas por uma ação de menu e a linha do cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuTarget {
    pub rows: Vec<usize>,
    pub cursor: Option<usize>,
}

/// Se a linha clicada já está na seleção, o alvo é a seleção inteira; senão, só a linha clicada.
pub(super) fn rows_for_click(hit: usize, selected: &[usize]) -> Vec<usize> {
    if selected.contains(&hit) {
        selected.to_vec()
    } else {
        vec![hit]
    }
}

pub(super) fn target_for<S: TableSource>(hit: usize, src: &S) -> MenuTarget {
    let selected: Vec<usize> = (0..src.total()).filter(|i| src.selected(*i)).collect();
    MenuTarget { rows: rows_for_click(hit, &selected), cursor: src.cursor() }
}

/// Dica da célula da linha `row` sob o ponteiro (a coluna é a que contém o x do ponteiro).
pub(super) fn tooltip_at<S: TableSource>(ui: &egui::Ui, grid: &Grid<'_>, src: &S, row: usize) -> Option<String> {
    let x = ui.input(|i| i.pointer.interact_pos())?.x;
    let k = grid.xs.windows(2).position(|w| (w[0]..w[1]).contains(&x))?;
    src.tooltip(row, grid.cols[k].key)
}

/// Menu de contexto da tabela. Aberto pelo clique direito (`hit`) ou pelo teclado (cursor).
/// `menu` só é chamado quando o menu está aberto, uma vez por quadro.
pub(super) fn menu_ui<S: TableSource>(
    ui: &egui::Ui,
    state: &mut TableState,
    resp: &egui::Response,
    grid: &Grid<'_>,
    src: &S,
    hit: Option<usize>,
    menu: impl FnOnce(&mut egui::Ui, &MenuTarget),
) {
    let id = egui::Popup::default_response_id(resp);
    if std::mem::take(&mut state.open_menu) {
        // `open_id` não guarda posição e o menu de contexto, ancorado no
        // ponteiro, não apareceria: ancora na linha do cursor.
        let i = src.cursor().unwrap_or(grid.first).clamp(grid.first, grid.last.saturating_sub(1));
        let y = (grid.y(i) + grid.row_h).clamp(grid.rect.top(), grid.rect.bottom());
        state.menu_at = Some(egui::pos2(grid.rect.left() + MENU_INDENT, y));
        state.menu_target = src.cursor().map(|c| target_for(c, src));
        egui::Popup::open_id(ui.ctx(), id);
    }
    if resp.secondary_clicked() {
        state.menu_at = None;
        state.menu_target = hit.map(|row| target_for(row, src));
    } else if !egui::Popup::is_id_open(ui.ctx(), id) {
        state.menu_at = None;
        state.menu_target = None;
    }
    let Some(target) = state.menu_target.take() else { return };
    let popup = egui::Popup::context_menu(resp);
    let popup = match state.menu_at {
        Some(at) => popup.at_position(at),
        None => popup,
    };
    let mut menu = Some(menu);
    popup.show(|ui| {
        if let Some(f) = menu.take() {
            f(ui, &target);
        }
    });
    state.menu_target = Some(target);
}

pub(super) fn pointer(ui: &egui::Ui, resp: &egui::Response, state: &mut TableState, hit: Option<usize>, events: &mut Vec<TableEvent>) {
    let (pressed, released, mods) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.modifiers));
    if pressed && resp.hovered() {
        resp.request_focus();
        state.pressed = hit;
        if let Some(row) = hit {
            events.push(TableEvent::Pressed { row, ctrl: mods.ctrl, shift: mods.shift });
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if let Some(row) = state.pressed.take() {
            events.push(TableEvent::DragStarted(row));
        }
    }
    if released {
        if let (Some(row), Some(h)) = (state.pressed.take(), hit) {
            if row == h {
                events.push(TableEvent::Released { row, ctrl: mods.ctrl, shift: mods.shift });
            }
        }
    }
    if resp.double_clicked() {
        if let Some(row) = hit {
            events.push(TableEvent::Activated { row, ctrl: mods.ctrl });
        }
    }
    if resp.secondary_clicked() {
        resp.request_focus();
        if let Some(row) = hit {
            events.push(TableEvent::SecondaryClicked(row));
        }
    }
}

pub(super) fn scrollbar(ui: &egui::Ui, p: &Palette, body: Rect, id: &str, total: usize, state: &mut TableState, max_top: f64) {
    let track = Rect::from_min_max(egui::pos2(body.right() - SCROLLBAR_W, body.top()), body.max);
    if max_top <= 0.0 {
        return;
    }
    let thumb_h = (track.height() * state.page_rows as f32 / total as f32).max(MIN_THUMB).min(track.height());
    let room = (track.height() - thumb_h).max(1.0);
    let resp = ui.interact(track, ui.make_persistent_id(("tabela-rolagem", id)), Sense::click_and_drag());
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.drag_started() || resp.clicked() {
            let thumb_y = track.top() + room * (state.top / max_top) as f32;
            // Clique fora do polegar: pula para a posição; dentro: arrasta a partir dali.
            if !(thumb_y..=thumb_y + thumb_h).contains(&pos.y) {
                state.top = f64::from(((pos.y - track.top() - thumb_h / 2.0) / room).clamp(0.0, 1.0)) * max_top;
            }
            state.scroll_drag = Some((pos.y, state.top));
        } else if let Some((y0, top0)) = state.scroll_drag {
            state.top = top0 + f64::from((pos.y - y0) / room) * max_top;
        }
    }
    if !resp.dragged() {
        state.scroll_drag = None;
    }
    let thumb_y = track.top() + room * (state.top.clamp(0.0, max_top) / max_top) as f32;
    let thumb = Rect::from_min_size(egui::pos2(track.left() + 2.0, thumb_y), egui::vec2(SCROLLBAR_W - 4.0, thumb_h));
    let color = if resp.hovered() || resp.dragged() { p.text3 } else { p.surface3 };
    ui.painter().rect_filled(thumb, THUMB_RADIUS, color);
}

