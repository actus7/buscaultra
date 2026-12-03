//! Modo Espaço: treemap com relevo da unidade (ou pasta), árvore de pastas por
//! tamanho e legenda por tipo. Atualiza sozinho quando o índice muda.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use buscaultra_core::protocol::SpaceResponse;
use buscaultra_core::search::Row;
use buscaultra_core::space::{Category, SpaceNode};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense};

use super::dialogs::Dialog;
use super::menu::{self, MenuChoice};
use super::App;
use crate::actions::{self, Action, RowSource};
use crate::service::Job;
use crate::treemap::{Kind, Map};
use crate::{format, theme};

/// Intervalo mínimo entre atualizações ao vivo.
const LIVE_EVERY: Duration = Duration::from_secs(2);
const TREE_W: f32 = 320.0;
const TREE_ROW_H: f32 = 24.0;
/// Itens por nível na árvore lateral (o resto vira "…").
const TREE_MAX_KIDS: usize = 200;
/// Destaques da busca desenhados no mapa.
const MAX_MARKS: usize = 3000;
const MAX_TEXTURE: f32 = 4096.0;

#[derive(Default)]
pub(super) struct SpaceView {
    seq: u64,
    pending: bool,
    requested_at: Option<Instant>,
    data: Option<SpaceResponse>,
    /// Conta as respostas recebidas (invalida layout e textura).
    version: u64,
    error: Option<String>,
    /// Pastas anteriores (botão Voltar).
    back: Vec<String>,
    map: Option<Map>,
    /// Caminho de cada célula do mapa e o inverso.
    paths: Vec<String>,
    by_path: HashMap<String, usize>,
    map_key: (u64, [usize; 2]),
    texture: Option<egui::TextureHandle>,
    texture_key: (u64, [usize; 2], bool),
    selected: Option<String>,
    open: HashSet<String>,
    scroll_to_selected: bool,
}

fn category_color(cat: Category, dark: bool) -> Color32 {
    let hex = match cat {
        Category::Video => 0x8b5cf6,
        Category::Image => 0x22c55e,
        Category::Audio => 0xec4899,
        Category::Document => 0x3b82f6,
        Category::Code => 0x06b6d4,
        Category::Archive => 0xf59e0b,
        Category::Program => 0xef4444,
        Category::System => 0x64748b,
        Category::Other => 0xa3a3a3,
        Category::Folder => 0x94a3b8,
    };
    let c = Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    if dark { c } else { c.gamma_multiply(0.92) }
}

fn rest_color(dark: bool) -> Color32 {
    if dark { Color32::from_gray(90) } else { Color32::from_gray(170) }
}

fn percent(part: u64, total: u64) -> String {
    if total == 0 {
        return "—".into();
    }
    let p = part as f64 * 100.0 / total as f64;
    if p >= 10.0 { format!("{p:.0}%") } else { format!("{p:.1}%").replace('.', ",") }
}

/// Nome e tamanho sobre o mapa: pastas do primeiro nível no canto, arquivos e
/// blocos grandes no centro. Texto claro com sombra, legível sobre qualquer cor.
fn map_labels(ui: &egui::Ui, map: &Map, rect: Rect, ppp: f32) {
    const MIN_W: f32 = 90.0;
    const MIN_H: f32 = 34.0;
    let painter = ui.painter_at(rect);
    let font = egui::FontId::proportional(12.0);
    let bold = theme::semibold(12.5);
    let shadow = Color32::from_black_alpha(170);
    let put = |pos: Pos2, align: egui::Align2, text: String, font: egui::FontId, max_w: f32| {
        let galley = painter.layout(text, font, Color32::WHITE, max_w);
        let r = align.anchor_size(pos, galley.size());
        painter.galley(r.min + egui::vec2(1.0, 1.0), galley.clone(), shadow);
        painter.galley(r.min, galley, Color32::WHITE);
    };
    const HEADER: f32 = 22.0;
    let screen = |r: Rect| Rect::from_min_max(rect.min + r.min.to_vec2() / ppp, rect.min + r.max.to_vec2() / ppp);
    for c in &map.cells {
        let mut r = screen(c.rect);
        if r.width() < MIN_W || r.height() < MIN_H || c.depth == 0 {
            continue;
        }
        let text = format!("{}  {}", c.name, format::size(c.size));
        if c.leaf {
            // Encostado no topo da pasta do primeiro nível: fica abaixo do nome dela.
            let mut top = c.parent;
            while let Some(t) = top.filter(|&t| map.cells[t].depth > 1) {
                top = map.cells[t].parent;
            }
            if let Some(t) = top.filter(|&t| c.depth > 1 && map.cells[t].depth == 1) {
                let header = screen(map.cells[t].rect).min.y + HEADER;
                if r.min.y < header {
                    r.min.y = header;
                }
            }
            if r.height() < MIN_H / 2.0 {
                continue;
            }
            put(r.center(), egui::Align2::CENTER_CENTER, text, font.clone(), r.width() - 8.0);
        } else if c.depth == 1 {
            put(r.min + egui::vec2(6.0, 4.0), egui::Align2::LEFT_TOP, text, bold.clone(), r.width() - 12.0);
        }
    }
}

/// Linha para as ações (abrir, Lixeira...) a partir de um caminho.
fn row_of(path: &str, size: u64, is_dir: bool) -> Row {
    let (dir, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let dir = if dir.len() == 2 { format!("{dir}\\") } else { dir.to_owned() };
    Row { name: name.to_owned(), path: dir, size, modified: 0, created: 0, attrs: 0, is_dir }
}

impl App {
    pub(super) fn space_mode(&self) -> bool {
        self.prefs.space_mode
    }

    /// Entra ou sai do modo Espaço (o seletor Nome/Conteúdo/Espaço).
    pub(super) fn set_space_mode(&mut self, on: bool) {
        if self.prefs.space_mode == on {
            return;
        }
        self.prefs.space_mode = on;
        self.save_prefs();
        if on {
            let path = self.space.data.as_ref().map(|d| d.path.clone()).or_else(|| self.prefs.space_root.clone());
            self.space_open(path.unwrap_or_else(|| self.default_drive()), false);
        } else {
            self.search(false);
        }
    }

    fn default_drive(&self) -> String {
        let drives: Vec<&str> =
            self.status.iter().flat_map(|s| s.volumes.iter()).filter(|v| v.root.len() == 2).map(|v| v.root.as_str()).collect();
        drives.iter().find(|d| d.eq_ignore_ascii_case("C:")).or(drives.first()).map_or("C:", |d| d).to_owned()
    }

    /// Pede a árvore de `path`; `remember` guarda a pasta atual para o Voltar.
    pub(super) fn space_open(&mut self, path: String, remember: bool) {
        if remember {
            if let Some(d) = &self.space.data {
                if !d.path.eq_ignore_ascii_case(&path) {
                    self.space.back.push(d.path.clone());
                }
            }
        }
        self.space.seq += 1;
        self.space.pending = true;
        self.space.requested_at = Some(Instant::now());
        self.worker.send(Job::Space { seq: self.space.seq, path });
    }

    /// Atualiza a pasta atual (ao vivo, F5, depois de excluir).
    pub(super) fn space_refresh(&mut self) {
        if let Some(path) = self.space.data.as_ref().map(|d| d.path.clone()) {
            self.space_open(path, false);
        }
    }

    /// Índice mudou: pede de novo, no máximo a cada [`LIVE_EVERY`].
    pub(super) fn space_live(&mut self, generation: u64) {
        let stale = self.space.data.as_ref().is_some_and(|d| d.generation != generation);
        let due = self.space.requested_at.is_none_or(|t| t.elapsed() >= LIVE_EVERY);
        if self.space_mode() && self.visible && stale && due && !self.space.pending {
            self.space_refresh();
        }
    }

    pub(super) fn on_space(&mut self, seq: u64, result: Result<SpaceResponse, String>) {
        if seq != self.space.seq {
            return;
        }
        self.space.pending = false;
        match result {
            Ok(data) => {
                let root = data.path.get(..2).unwrap_or(&data.path).to_owned();
                if self.prefs.space_root.as_deref() != Some(root.as_str()) {
                    self.prefs.space_root = Some(root);
                    self.save_prefs();
                }
                self.count_text = format!("{} · {} arquivos", format::size(data.root.size), format::count(data.root.files as usize));
                self.time_text = format!("{:.0} ms", data.elapsed_ms);
                self.space.data = Some(data);
                self.space.version += 1;
                self.space.error = None;
            }
            Err(e) => {
                // Com um mapa na tela o erro não apareceria: avisa (ex.: serviço antigo, unidade fora do índice).
                if self.space.data.is_some() {
                    self.toast_error(format!("Não foi possível abrir: {e}"));
                }
                self.space.error = Some(e);
            }
        }
    }

    pub(super) fn space_view(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        // Aberto já no modo Espaço (preferência salva): o primeiro pedido sai daqui.
        if self.space.data.is_none() && !self.space.pending && self.space.error.is_none() {
            let path = self.prefs.space_root.clone().unwrap_or_else(|| self.default_drive());
            self.space_open(path, false);
        }
        self.space_header(ui);
        ui.add_space(6.0);
        if self.space.data.is_none() {
            let text = match (&self.space.error, self.space.pending) {
                (Some(e), _) => e.clone(),
                (None, true) => "Calculando o espaço…".into(),
                (None, false) => "Escolha uma unidade.".into(),
            };
            ui.centered_and_justified(|ui| ui.label(RichText::new(text).color(p.text2)));
            return;
        }
        egui::Panel::bottom("espaco-legenda")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| self.space_legend(ui));
        egui::Panel::left("espaco-arvore")
            .resizable(true)
            .default_size(TREE_W)
            .size_range(200.0..=600.0)
            .frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 8, top: 0, bottom: 0 }))
            .show(ui, |ui| self.space_tree(ui));
        egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| self.space_map(ui));
    }

    /// Unidade, capacidade, Voltar e o caminho em migalhas.
    fn space_header(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut go: Option<(String, bool)> = None;
        ui.horizontal(|ui| {
            let current = self.space.data.as_ref().map(|d| d.path.clone()).unwrap_or_default();
            let drive = current.get(..2).unwrap_or_default().to_owned();
            let drives: Vec<(String, String)> = self
                .status
                .iter()
                .flat_map(|s| s.volumes.iter())
                .filter(|v| v.root.len() == 2)
                .map(|v| {
                    let name = if v.label.is_empty() { format!("Disco local ({})", v.root) } else { format!("{} ({})", v.label, v.root) };
                    (v.root.clone(), name)
                })
                .collect();
            let shown = drives.iter().find(|(d, _)| d.eq_ignore_ascii_case(&drive)).map_or(drive.clone(), |(_, n)| n.clone());
            egui::ComboBox::from_id_salt("espaco-unidade").selected_text(format!("{}  {shown}", theme::icon::DRIVE)).show_ui(ui, |ui| {
                for (d, name) in &drives {
                    if ui.selectable_label(d.eq_ignore_ascii_case(&drive), name).clicked() {
                        go = Some((d.clone(), true));
                    }
                }
            });
            let back = ui.add_enabled(!self.space.back.is_empty(), egui::Button::new(RichText::new(theme::icon::BACK).font(theme::icon_font(13.0))));
            if back.on_hover_text("Voltar (Backspace)").clicked() {
                if let Some(prev) = self.space.back.pop() {
                    go = Some((prev, false));
                }
            }
            // Migalhas: C: › Users › ana
            let mut acc = String::new();
            for (i, part) in current.split('\\').filter(|s| !s.is_empty()).enumerate() {
                if i > 0 {
                    ui.label(RichText::new("›").color(p.text3));
                    acc.push('\\');
                }
                acc.push_str(part);
                let last = acc.len() == current.trim_end_matches('\\').len();
                let text = RichText::new(part).color(if last { p.text } else { p.text2 });
                if ui.add(egui::Button::new(text).frame(false)).clicked() && !last {
                    go = Some((acc.clone(), true));
                }
            }
            if self.space.pending {
                ui.add(egui::Spinner::new().size(14.0));
            }
            if let Some(d) = self.space.data.as_ref().filter(|d| d.capacity > 0) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let used = d.capacity.saturating_sub(d.free);
                    ui.label(
                        RichText::new(format!("{} livres de {}", format::size(d.free), format::size(d.capacity))).color(p.text2),
                    );
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(140.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, p.surface3);
                    let frac = used as f32 / d.capacity as f32;
                    let fill = if frac > 0.9 { p.danger } else { p.accent };
                    ui.painter().rect_filled(Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac, rect.height())), 4.0, fill);
                });
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Backspace)) && !ui.ctx().egui_wants_keyboard_input() {
            if let Some(prev) = self.space.back.pop() {
                go = Some((prev, false));
            }
        }
        if let Some((path, remember)) = go {
            self.space_open(path, remember);
        }
    }

    fn space_legend(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let Some(d) = &self.space.data else { return };
        let total: u64 = d.categories.iter().map(|c| c.size).sum();
        ui.horizontal_wrapped(|ui| {
            for c in &d.categories {
                // Um rótulo indivisível por item: a quebra acontece entre itens, nunca dentro.
                let mut job = egui::text::LayoutJob::default();
                let style = |color| egui::TextFormat { font_id: egui::FontId::proportional(13.0), color, ..Default::default() };
                job.append("■ ", 0.0, style(category_color(c.category, dark)));
                job.append(c.category.label(), 0.0, style(p.text));
                job.append(&format!("  {} · {}", format::size(c.size), percent(c.size, total)), 0.0, style(p.text3));
                ui.add(egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend));
                ui.add_space(10.0);
            }
        });
    }

    /// Árvore lateral: pastas e arquivos do maior para o menor.
    fn space_tree(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.space.data.take() else { return };
        let mut action: Option<TreeAction> = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let base = data.path.clone();
            self.tree_node(ui, &data.root, &base, 0, data.root.size, &mut action);
        });
        self.space.data = Some(data);
        match action {
            Some(TreeAction::Select(path)) => self.space.selected = Some(path),
            Some(TreeAction::Open(path)) => self.space_open(path, true),
            Some(TreeAction::Menu(row)) => self.space_menu_choice(row),
            None => {}
        }
    }

    fn tree_node(&mut self, ui: &mut egui::Ui, node: &SpaceNode, path: &str, depth: usize, total: u64, action: &mut Option<TreeAction>) {
        let p = theme::palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let expandable = !node.children.is_empty();
        let open = depth == 0 || self.space.open.contains(path);
        let selected = self.space.selected.as_deref() == Some(path);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TREE_ROW_H), Sense::click());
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
            let glyph = if open { theme::icon::CHEVRON } else { theme::icon::CHEVRON_RIGHT };
            ui.painter().text(Pos2::new(x + 5.0, rect.center().y), egui::Align2::CENTER_CENTER, glyph, theme::icon_font(9.0), p.text3);
        }
        // Barra do percentual por trás do nome.
        let frac = if total > 0 { node.size as f32 / total as f32 } else { 0.0 };
        let bar = Rect::from_min_size(Pos2::new(rect.max.x - 64.0, rect.center().y - 3.0), egui::vec2(56.0, 6.0));
        ui.painter().rect_filled(bar, 3.0, p.surface3);
        let color = if node.dir { p.accent } else { category_color(node.cat, dark) };
        ui.painter().rect_filled(Rect::from_min_size(bar.min, egui::vec2(bar.width() * frac, bar.height())), 3.0, color);
        let size = format::size(node.size);
        let size_w = 70.0;
        ui.painter().text(Pos2::new(bar.min.x - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, &size, egui::FontId::proportional(12.0), p.text2);
        let name_rect = Rect::from_min_max(Pos2::new(x + 14.0, rect.min.y), Pos2::new(bar.min.x - size_w - 8.0, rect.max.y));
        let glyph = if node.dir { theme::icon::FOLDER } else { "" };
        let label = if glyph.is_empty() { node.name.clone() } else { format!("{glyph} {}", node.name) };
        let galley = ui.painter().layout(label, egui::FontId::proportional(13.0), p.text, f32::INFINITY);
        ui.painter().with_clip_rect(name_rect).galley(Pos2::new(name_rect.min.x, rect.center().y - galley.size().y / 2.0), galley, p.text);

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
        resp.on_hover_text(format!("{path}\n{} · {}", format::size(node.size), percent(node.size, total))).context_menu(|ui| {
            if let Some(choice) = menu::context_menu(ui, Some(&row)) {
                *action = Some(TreeAction::Menu((choice, row.clone())));
                ui.close();
            }
        });
        if !open {
            return;
        }
        for child in node.children.iter().take(TREE_MAX_KIDS) {
            let child_path = format!("{}\\{}", path.trim_end_matches('\\'), child.name);
            self.tree_node(ui, child, &child_path, depth + 1, total, action);
        }
        let more = node.children.len().saturating_sub(TREE_MAX_KIDS) as u64 + node.rest.map_or(0, |r| r.count);
        let more_size: u64 = node.children.iter().skip(TREE_MAX_KIDS).map(|c| c.size).sum::<u64>() + node.rest.map_or(0, |r| r.size);
        let indent = 18.0 + (depth + 1) as f32 * 14.0;
        for (count, size, label) in [(more, more_size, "itens menores"), (node.hidden.map_or(0, |h| h.count), node.hidden.map_or(0, |h| h.size), "itens excluídos da busca")] {
            if count > 0 {
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    ui.label(RichText::new(format!("{count} {label} · {}", format::size(size))).small().color(p.text3));
                });
            }
        }
    }

    /// O treemap, desenhado como textura (o relevo é calculado por pixel).
    fn space_map(&mut self, ui: &mut egui::Ui) {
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
            self.space.paths = (0..map.cells.len()).map(|i| map.path(&data.path, i)).collect();
            self.space.by_path = self.space.paths.iter().enumerate().map(|(i, p)| (p.to_ascii_lowercase(), i)).collect();
            self.space.map = Some(map);
            self.space.map_key = (self.space.version, px);
        }
        let Some(map) = &self.space.map else { return };
        if self.space.texture_key != (self.space.version, px, dark) || self.space.texture.is_none() {
            let rest = rest_color(dark);
            let img = map.render(px[0], px[1], p.surface, |c| if c.kind == Kind::Rest { rest } else { category_color(c.cat, dark) });
            self.space.texture = Some(ui.ctx().load_texture("espaco-mapa", img, egui::TextureOptions::NEAREST));
            self.space.texture_key = (self.space.version, px, dark);
        }
        if let Some(tex) = &self.space.texture {
            ui.painter().image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        let to_screen = |r: Rect| Rect::from_min_max(rect.min + r.min.to_vec2() / ppp, rect.min + r.max.to_vec2() / ppp);
        map_labels(ui, map, rect, ppp);
        let hovered = resp.hover_pos().and_then(|pos| map.leaf_at(Pos2::ZERO + (pos - rect.min) * ppp));

        // Destaques: busca, seleção e item sob o mouse.
        let needle = self.query.trim().to_lowercase();
        if !needle.is_empty() {
            let painter = ui.painter_at(rect);
            // Arquivos e pastas (a pasta destacada contorna tudo o que está dentro).
            let hit = |c: &&crate::treemap::Cell| c.depth > 0 && c.kind != Kind::Rest && c.name.to_lowercase().contains(&needle);
            for c in map.cells.iter().filter(hit).take(MAX_MARKS) {
                painter.rect_stroke(to_screen(c.rect), 0.0, egui::Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Inside);
            }
        }
        let selected = self.space.selected.as_ref().and_then(|s| self.space.by_path.get(&s.to_ascii_lowercase()).copied());
        if let Some(i) = selected {
            let r = to_screen(map.cells[i].rect);
            ui.painter_at(rect).rect_stroke(r, 0.0, egui::Stroke::new(2.5, p.accent), egui::StrokeKind::Inside);
        }
        if let Some(i) = hovered {
            let c = &map.cells[i];
            ui.painter_at(rect).rect_stroke(to_screen(c.rect), 0.0, egui::Stroke::new(1.5, Color32::from_white_alpha(200)), egui::StrokeKind::Inside);
            let path = &self.space.paths[i];
            let what = match c.kind {
                Kind::Rest => format!("{}\n{} em {} itens", path.rsplit_once('\\').map_or(path.as_str(), |x| x.0), format::size(c.size), c.count),
                Kind::Folder => format!(
                    "{path}\n{} · {} da pasta · {} arquivos",
                    format::size(c.size),
                    percent(c.size, data.root.size),
                    format::count(c.files as usize)
                ),
                Kind::File => format!("{path}\n{} · {} da pasta", format::size(c.size), percent(c.size, data.root.size)),
            };
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::unique("espaco-dica"), egui::PopupAnchor::Pointer)
                .show(|ui| ui.label(what));
        }

        // Clique seleciona; duplo clique entra na pasta (ou abre o arquivo).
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
                        return;
                    }
                    Kind::File => menu_row = Some((MenuChoice::Act(Action::Open { reveal: false }), row_of(&path, c.size, false))),
                    Kind::Rest => {}
                }
            }
            if resp.secondary_clicked() && c.kind != Kind::Rest {
                self.space.selected = Some(path);
            }
        }
        let target = self.space.selected.as_ref().and_then(|s| self.space.by_path.get(&s.to_ascii_lowercase()).copied());
        if let Some(i) = target {
            let c = &map.cells[i];
            let row = row_of(&self.space.paths[i], c.size, c.kind == Kind::Folder);
            resp.context_menu(|ui| {
                if let Some(choice) = menu::context_menu(ui, Some(&row)) {
                    menu_row = Some((choice, row.clone()));
                    ui.close();
                }
            });
        }
        if let Some(choice) = menu_row {
            self.space_menu_choice(choice);
        }
    }

    /// Ações do menu sobre um item do mapa ou da árvore.
    fn space_menu_choice(&mut self, (choice, row): (MenuChoice, Row)) {
        match choice {
            MenuChoice::SearchIn(folder) => {
                self.prefs.space_mode = false;
                self.search_in(&folder);
            }
            MenuChoice::Act(Action::Rename(_)) => self.toast("Para renomear, use a busca por nome."),
            MenuChoice::Act(action @ Action::Delete { permanent }) => {
                let what = format!("\"{}\" ({})", row.name, format::size(row.size));
                let (title, text, ok) = if permanent {
                    ("Excluir permanentemente", format!("Excluir {what} para sempre? Isso não pode ser desfeito."), "Excluir")
                } else {
                    ("Mover para a Lixeira", format!("Mover {what} para a Lixeira?"), "Mover para a Lixeira")
                };
                self.dialog = Some(Dialog::ConfirmRows { title: title.into(), text, ok: ok.into(), danger: true, action, rows: vec![row] });
            }
            MenuChoice::Act(action) => self.run_rows(action, vec![row]),
        }
    }

    /// Executa uma ação sobre linhas prontas (sem passar pelos resultados da busca).
    pub(super) fn run_rows(&mut self, action: Action, rows: Vec<Row>) {
        let source = RowSource { params: None, indices: (0..rows.len()).collect(), loaded: rows.into_iter().enumerate().collect() };
        actions::spawn(&self.ctx, &self.outcomes_tx, source, action, self.hwnd);
    }
}

enum TreeAction {
    Select(String),
    Open(String),
    Menu((MenuChoice, Row)),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_from_paths_and_percentages() {
        let r = row_of(r"C:\Users\ana\video.mp4", 10, false);
        assert_eq!((r.name.as_str(), r.path.as_str()), ("video.mp4", r"C:\Users\ana"));
        assert_eq!(row_of(r"C:\pagefile.sys", 1, false).path, r"C:\");
        assert_eq!(percent(1, 3), "33%");
        assert_eq!(percent(1, 200), "0,5%");
        assert_eq!(percent(1, 0), "—");
    }
}
