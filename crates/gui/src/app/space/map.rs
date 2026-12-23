//! Treemap do modo Espaço: textura com o relevo, rótulos que só aparecem quando cabem e
//! interação (seleção, duplo clique, destaques da busca e menu de contexto).

use buscaultra_view::format;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Vec2};

use super::menu::{choice_for, space_menu};
use super::style::{cell_fill, ink_for, percent};
use super::{row_of, App};
use crate::app::menu::MenuChoice;
use crate::theme;
use crate::treemap::{Kind, Map};
use crate::widgets;
use buscaultra_core::search::Row;

/// Destaques da busca desenhados no mapa.
const MAX_MARKS: usize = 3000;
const MAX_TEXTURE: f32 = 4096.0;
/// Bloco mínimo para receber rótulo (px) e folga interna do texto.
const MIN_W: f32 = 90.0;
const MIN_H: f32 = 34.0;
const TEXT_PAD: f32 = 8.0;
/// Altura da faixa do nome da pasta do primeiro nível (rótulos abaixo dela não sobem).
const HEADER: f32 = 22.0;

/// Cabe o texto de `text` dentro de `room` (px)? Texto que não cabe fica oculto, sem quebra.
pub fn label_fits(text: Vec2, room: Vec2) -> bool {
    text.x + TEXT_PAD <= room.x && text.y <= room.y
}

/// Converte um retângulo do mapa (em pixels físicos) para a tela.
fn to_screen(origin: Pos2, ppp: f32, r: Rect) -> Rect {
    Rect::from_min_max(
        origin + r.min.to_vec2() / ppp,
        origin + r.max.to_vec2() / ppp,
    )
}

/// Y, na tela, logo abaixo do nome da pasta do primeiro nível que contém o bloco `i`.
fn header_bottom(map: &Map, i: usize, origin: Pos2, ppp: f32) -> Option<f32> {
    let mut top = map.cells[i].parent;
    while let Some(t) = top.filter(|&t| map.cells[t].depth > 1) {
        top = map.cells[t].parent;
    }
    let t = top.filter(|&t| map.cells[i].depth > 1 && map.cells[t].depth == 1)?;
    Some(to_screen(origin, ppp, map.cells[t].rect).min.y + HEADER)
}

/// Nome e tamanho sobre o mapa: pastas do primeiro nível no canto, arquivos e blocos
/// grandes no centro. Texto sem sombra, preto ou branco conforme a cor do bloco.
fn map_labels(ui: &egui::Ui, map: &Map, rect: Rect, ppp: f32, dark: bool) {
    let painter = ui.painter_at(rect);
    let font = egui::FontId::proportional(12.0);
    let bold = theme::semibold(12.5);
    for (i, c) in map.cells.iter().enumerate() {
        let mut r = to_screen(rect.min, ppp, c.rect);
        if c.depth == 0 || r.width() < MIN_W || r.height() < MIN_H {
            continue;
        }
        let text = format!("{}  {}", c.name, format::size(c.size));
        let ink = ink_for(cell_fill(c, dark));
        if c.leaf {
            if let Some(y) = header_bottom(map, i, rect.min, ppp) {
                r.min.y = r.min.y.max(y);
            }
            if r.height() < MIN_H / 2.0 {
                continue;
            }
            let galley = painter.layout(text, font.clone(), ink, f32::INFINITY);
            if label_fits(galley.size(), r.size()) {
                let pos = egui::Align2::CENTER_CENTER
                    .anchor_size(r.center(), galley.size())
                    .min;
                painter.galley(pos, galley, ink);
            }
        } else if c.depth == 1 {
            let galley = painter.layout(text, bold.clone(), ink, f32::INFINITY);
            if label_fits(galley.size(), r.size() - egui::vec2(12.0, 0.0)) {
                painter.galley(r.min + egui::vec2(6.0, 4.0), galley, ink);
            }
        }
    }
}

impl App {
    /// O treemap, desenhado como textura (o relevo é calculado por pixel).
    pub(super) fn space_map(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let ppp = ui.ctx().pixels_per_point();
        let px = [
            (rect.width() * ppp).clamp(1.0, MAX_TEXTURE) as usize,
            (rect.height() * ppp).clamp(1.0, MAX_TEXTURE) as usize,
        ];
        let Some(data) = &self.space.data else { return };
        if self.space.map_key != (self.space.version, px) {
            let map = Map::layout(&data.root, px[0] as f32, px[1] as f32);
            self.space.paths = (0..map.cells.len())
                .map(|i| map.path(&data.path, i))
                .collect();
            self.space.by_path = self
                .space
                .paths
                .iter()
                .enumerate()
                .map(|(i, p)| (p.to_ascii_lowercase(), i))
                .collect();
            self.space.map = Some(map);
            self.space.map_key = (self.space.version, px);
        }
        let Some(taken) = self.space.map.take() else {
            return;
        };
        let map = &taken;
        if self.space.texture_key != (self.space.version, px, dark) || self.space.texture.is_none()
        {
            let img = map.render(px[0], px[1], p.surface, |c| cell_fill(c, dark));
            self.space.texture = Some(ui.ctx().load_texture(
                "espaco-mapa",
                img,
                egui::TextureOptions::NEAREST,
            ));
            self.space.texture_key = (self.space.version, px, dark);
        }
        if let Some(tex) = &self.space.texture {
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        map_labels(ui, map, rect, ppp, dark);
        let hovered = resp
            .hover_pos()
            .and_then(|pos| map.leaf_at(Pos2::ZERO + (pos - rect.min) * ppp));
        self.space_marks(ui, map, rect, ppp);
        let selected = self
            .space
            .selected
            .as_ref()
            .and_then(|s| self.space.by_path.get(&s.to_ascii_lowercase()).copied());
        if let Some(i) = selected {
            let r = to_screen(rect.min, ppp, map.cells[i].rect);
            ui.painter_at(rect).rect_stroke(
                r,
                0.0,
                egui::Stroke::new(2.5, p.accent),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(i) = hovered {
            self.space_hover(ui, map, rect, ppp, i);
        }
        let menu_row = self.space_clicks(&resp, map, hovered);
        self.space.map = Some(taken);
        if let Some(choice) = menu_row {
            self.space_menu_choice(choice);
        }
    }

    /// Contorno branco nos itens que batem com a busca.
    fn space_marks(&self, ui: &egui::Ui, map: &Map, rect: Rect, ppp: f32) {
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        let painter = ui.painter_at(rect);
        let hit = |c: &&crate::treemap::Cell| {
            c.depth > 0 && c.kind != Kind::Rest && c.name.to_lowercase().contains(&needle)
        };
        for c in map.cells.iter().filter(hit).take(MAX_MARKS) {
            painter.rect_stroke(
                to_screen(rect.min, ppp, c.rect),
                0.0,
                egui::Stroke::new(2.0, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
    }

    /// Contorno e dica do item sob o mouse.
    fn space_hover(&self, ui: &egui::Ui, map: &Map, rect: Rect, ppp: f32, i: usize) {
        let Some(data) = &self.space.data else { return };
        let c = &map.cells[i];
        ui.painter_at(rect).rect_stroke(
            to_screen(rect.min, ppp, c.rect),
            0.0,
            egui::Stroke::new(1.5, Color32::from_white_alpha(200)),
            egui::StrokeKind::Inside,
        );
        let path = &self.space.paths[i];
        let what = match c.kind {
            Kind::Rest => format!(
                "{}\n{} em {} itens",
                path.rsplit_once('\\').map_or(path.as_str(), |x| x.0),
                format::size(c.size),
                c.count
            ),
            Kind::Folder => format!(
                "{path}\n{} · {} da pasta · {} arquivos",
                format::size(c.size),
                percent(c.size, data.root.size),
                format::count(c.files as usize)
            ),
            Kind::File => format!(
                "{path}\n{} · {} da pasta",
                format::size(c.size),
                percent(c.size, data.root.size)
            ),
        };
        egui::Tooltip::always_open(
            ui.ctx().clone(),
            ui.layer_id(),
            egui::Id::unique("espaco-dica"),
            egui::PopupAnchor::Pointer,
        )
        .show(|ui| ui.label(what));
    }

    /// Clique seleciona, duplo clique entra na pasta (ou abre o arquivo) e o botão direito
    /// deixa o item sob o mouse selecionado. Devolve o menu a executar, se houver.
    fn space_clicks(
        &mut self,
        resp: &egui::Response,
        map: &Map,
        hovered: Option<usize>,
    ) -> Option<(MenuChoice, Row)> {
        let mut menu_row: Option<(MenuChoice, Row)> = None;
        if let Some(i) = hovered {
            let c = &map.cells[i];
            let path = self.space.paths[i].clone();
            if resp.clicked() && c.kind != Kind::Rest {
                self.space.selected = Some(path.clone());
                self.space.scroll_to_selected = true;
                // Abre na árvore as pastas até o item.
                for &a in map.chain(i).iter().skip(1) {
                    self.space.open.insert(self.space.paths[a].clone());
                }
            }
            if resp.double_clicked() {
                match c.kind {
                    Kind::Folder => {
                        self.space_open(path, true);
                        return None;
                    }
                    Kind::File => {
                        menu_row = Some((
                            MenuChoice::Act(crate::actions::Action::Open { reveal: false }),
                            row_of(&path, c.size, false),
                        ))
                    }
                    Kind::Rest => {}
                }
            }
            if resp.secondary_clicked() && c.kind != Kind::Rest {
                self.space.selected = Some(path);
            }
        }
        let target = self
            .space
            .selected
            .as_ref()
            .and_then(|s| self.space.by_path.get(&s.to_ascii_lowercase()).copied());
        if let Some(i) = target {
            let c = &map.cells[i];
            let row = row_of(&self.space.paths[i], c.size, c.kind == Kind::Folder);
            if let Some(act) = widgets::context_menu(resp, &space_menu(row.is_dir, None)) {
                menu_row = choice_for(act, &row).map(|choice| (choice, row.clone()));
            }
        }
        menu_row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_is_shown_only_when_text_and_padding_fit() {
        let room = Vec2::new(100.0, 20.0);
        assert!(label_fits(Vec2::new(80.0, 14.0), room));
        assert!(
            !label_fits(Vec2::new(95.0, 14.0), room),
            "sem folga para o preenchimento"
        );
        assert!(
            !label_fits(Vec2::new(40.0, 24.0), room),
            "mais alto que o bloco"
        );
    }
}
