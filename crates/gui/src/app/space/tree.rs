//! Árvore lateral do modo Espaço: pastas e arquivos do maior para o menor, com barra de percentual.

use std::collections::HashSet;

use buscaultra_core::space::SpaceNode;
use buscaultra_view::format;
use eframe::egui::{self, Pos2, Rect, RichText, Sense};

use super::menu::{choice_for, space_menu, SpaceAct};
use super::style::{category_color, child_path, percent};
use super::{row_of, App};
use crate::app::menu::MenuChoice;
use crate::theme;
use crate::widgets;
use buscaultra_core::search::Row;

const TREE_ROW_H: f32 = 24.0;
/// Itens por nível na árvore lateral (o resto vira "…").
const TREE_MAX_KIDS: usize = 200;

pub(super) enum TreeAction {
    Select(String),
    Open(String),
    Menu((MenuChoice, Row)),
    /// Expandir ou recolher a pasta (só pelo menu da árvore).
    Toggle(String),
}

/// Abre a pasta se estiver fechada, fecha se estiver aberta.
fn alternate(open: &mut HashSet<String>, path: String) {
    if !open.remove(&path) {
        open.insert(path);
    }
}

impl App {
    /// Árvore lateral: pastas e arquivos do maior para o menor.
    pub(super) fn space_tree(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.space.data.take() else {
            return;
        };
        let mut action: Option<TreeAction> = self.space_highlights(ui);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let base = data.path.clone();
                self.tree_node(ui, &data.root, &base, 0, data.root.size, &mut action);
            });
        self.space.data = Some(data);
        match action {
            Some(TreeAction::Select(path)) => self.space.selected = Some(path),
            Some(TreeAction::Open(path)) => self.space_open(path, true),
            Some(TreeAction::Menu(row)) => self.space_menu_choice(row),
            Some(TreeAction::Toggle(path)) => alternate(&mut self.space.open, path),
            None => {}
        }
    }

    fn tree_node(
        &mut self,
        ui: &mut egui::Ui,
        node: &SpaceNode,
        path: &str,
        depth: usize,
        total: u64,
        action: &mut Option<TreeAction>,
    ) {
        let p = theme::palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let expandable = !node.children.is_empty();
        let open = depth == 0 || self.space.open.contains(path);
        let selected = self.space.selected.as_deref() == Some(path);
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), TREE_ROW_H), Sense::click());
        if selected {
            ui.painter().rect_filled(rect, 4.0, p.sel);
            if std::mem::take(&mut self.space.scroll_to_selected) {
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 4.0, p.hover);
        }
        let x = rect.min.x + 4.0 + depth as f32 * 14.0;
        if expandable && depth > 0 {
            let glyph = if open {
                theme::icon::CHEVRON
            } else {
                theme::icon::CHEVRON_RIGHT
            };
            ui.painter().text(
                Pos2::new(x + 5.0, rect.center().y),
                egui::Align2::CENTER_CENTER,
                glyph,
                theme::icon_font(9.0),
                p.text3,
            );
        }
        // Barra do percentual por trás do nome.
        let frac = if total > 0 {
            node.size as f32 / total as f32
        } else {
            0.0
        };
        let bar = Rect::from_min_size(
            Pos2::new(rect.max.x - 64.0, rect.center().y - 3.0),
            egui::vec2(56.0, 6.0),
        );
        ui.painter().rect_filled(bar, 3.0, p.surface3);
        let color = if node.dir {
            p.accent
        } else {
            category_color(node.cat, dark)
        };
        ui.painter().rect_filled(
            Rect::from_min_size(bar.min, egui::vec2(bar.width() * frac, bar.height())),
            3.0,
            color,
        );
        let size = format::size(node.size);
        let size_w = 70.0;
        ui.painter().text(
            Pos2::new(bar.min.x - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            &size,
            egui::FontId::proportional(12.0),
            p.text2,
        );
        let name_rect = Rect::from_min_max(
            Pos2::new(x + 14.0, rect.min.y),
            Pos2::new(bar.min.x - size_w - 8.0, rect.max.y),
        );
        let glyph = if node.dir { theme::icon::FOLDER } else { "" };
        let label = if glyph.is_empty() {
            node.name.clone()
        } else {
            format!("{glyph} {}", node.name)
        };
        let galley = ui.painter().layout(
            label,
            egui::FontId::proportional(13.0),
            p.text,
            f32::INFINITY,
        );
        ui.painter().with_clip_rect(name_rect).galley(
            Pos2::new(name_rect.min.x, rect.center().y - galley.size().y / 2.0),
            galley,
            p.text,
        );

        if resp.clicked() {
            if expandable && depth > 0 {
                if open {
                    self.space.open.remove(path);
                } else {
                    self.space.open.insert(path.to_owned());
                }
            }
            *action = Some(TreeAction::Select(path.to_owned()));
        }
        if resp.double_clicked() && node.dir && depth > 0 {
            *action = Some(TreeAction::Open(path.to_owned()));
        }
        let row = row_of(path, node.size, node.dir);
        let resp = resp.on_hover_text(format!(
            "{path}
{} · {}",
            format::size(node.size),
            percent(node.size, total)
        ));
        let expanded = (expandable && depth > 0).then_some(open);
        if let Some(act) = widgets::context_menu(&resp, &space_menu(node.dir, expanded)) {
            *action = match act {
                SpaceAct::Expand | SpaceAct::Collapse => Some(TreeAction::Toggle(path.to_owned())),
                other => {
                    choice_for(other, &row).map(|choice| TreeAction::Menu((choice, row.clone())))
                }
            };
        }
        if !open {
            return;
        }
        for child in node.children.iter().take(TREE_MAX_KIDS) {
            let child_path = child_path(path, &child.name);
            self.tree_node(ui, child, &child_path, depth + 1, total, action);
        }
        self.tree_more(ui, node, depth);
    }

    /// Linhas "N itens menores" e "N itens excluídos da busca" no fim de uma pasta aberta.
    fn tree_more(&self, ui: &mut egui::Ui, node: &SpaceNode, depth: usize) {
        let p = theme::palette(ui.ctx());
        let more = node.children.len().saturating_sub(TREE_MAX_KIDS) as u64
            + node.rest.map_or(0, |r| r.count);
        let more_size: u64 = node
            .children
            .iter()
            .skip(TREE_MAX_KIDS)
            .map(|c| c.size)
            .sum::<u64>()
            + node.rest.map_or(0, |r| r.size);
        let indent = 18.0 + (depth + 1) as f32 * 14.0;
        for (count, size, label) in [
            (more, more_size, "itens menores"),
            (
                node.hidden.map_or(0, |h| h.count),
                node.hidden.map_or(0, |h| h.size),
                "itens excluídos da busca",
            ),
        ] {
            if count > 0 {
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    ui.label(
                        RichText::new(format!("{count} {label} · {}", format::size(size)))
                            .small()
                            .color(p.text3),
                    );
                });
            }
        }
    }
}
