//! Modo Espaço: treemap com relevo da unidade (ou pasta), árvore de pastas por
//! tamanho e legenda por tipo. Atualiza sozinho quando o índice muda.

mod highlights;
mod legend;
mod map;
mod menu;
mod style;
mod summary;
mod tree;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use buscaultra_core::protocol::SpaceResponse;
use buscaultra_core::search::Row;
use buscaultra_view::format;
use eframe::egui::{self, Rect, RichText, Sense};

use super::dialogs::Dialog;
use super::menu::MenuChoice;
use super::App;
use crate::actions::{self, Action, RowSource};
use crate::prefs::Tab;
use crate::service::Job;
use crate::theme;
use crate::treemap::Map;

/// Intervalo mínimo entre atualizações ao vivo.
const LIVE_EVERY: Duration = Duration::from_secs(15);
const TREE_W: f32 = 320.0;

#[derive(Default)]
pub(super) struct SpaceView {
    seq: u64,
    pending: bool,
    requested_at: Option<Instant>,
    data: Option<SpaceResponse>,
    /// Maiores pastas e arquivos da resposta atual (calculado uma vez por resposta).
    summary: summary::Summary,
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

/// Linha para as ações (abrir, Lixeira...) a partir de um caminho.
fn row_of(path: &str, size: u64, is_dir: bool) -> Row {
    let (dir, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let dir = if dir.len() == 2 {
        format!("{dir}\\")
    } else {
        dir.to_owned()
    };
    Row {
        name: name.to_owned(),
        path: dir,
        size,
        modified: 0,
        created: 0,
        attrs: 0,
        is_dir,
    }
}

impl App {
    pub(super) fn space_mode(&self) -> bool {
        self.prefs.tab == Tab::Espaco
    }

    /// Abre a aba Espaço na última pasta vista (ou na unidade padrão).
    pub(super) fn enter_space(&mut self) {
        let path = self
            .space
            .data
            .as_ref()
            .map(|d| d.path.clone())
            .or_else(|| self.prefs.space_root.clone());
        self.space_open(path.unwrap_or_else(|| self.default_drive()), false);
    }

    fn default_drive(&self) -> String {
        let drives: Vec<&str> = self
            .status
            .iter()
            .flat_map(|s| s.volumes.iter())
            .filter(|v| v.root.len() == 2)
            .map(|v| v.root.as_str())
            .collect();
        drives
            .iter()
            .find(|d| d.eq_ignore_ascii_case("C:"))
            .or(drives.first())
            .map_or("C:", |d| d)
            .to_owned()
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
        self.worker.send(Job::Space {
            seq: self.space.seq,
            path,
        });
    }

    /// Atualiza a pasta atual (ao vivo, F5, depois de excluir).
    pub(super) fn space_refresh(&mut self) {
        if let Some(path) = self.space.data.as_ref().map(|d| d.path.clone()) {
            self.space_open(path, false);
        }
    }

    /// Índice mudou: pede de novo, no máximo a cada [`LIVE_EVERY`].
    pub(super) fn space_live(&mut self, generation: u64) {
        let stale = self
            .space
            .data
            .as_ref()
            .is_some_and(|d| d.generation != generation);
        let due = self
            .space
            .requested_at
            .is_none_or(|t| t.elapsed() >= LIVE_EVERY);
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
                self.count_text = format!(
                    "{} · {} arquivos",
                    format::size(data.root.size),
                    format::count(data.root.files as usize)
                );
                self.time_text = format!("{:.0} ms", data.elapsed_ms);
                self.space.summary = summary::summarize(&data.root, &data.path);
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
            let path = self
                .prefs
                .space_root
                .clone()
                .unwrap_or_else(|| self.default_drive());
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
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 0,
                right: 8,
                top: 0,
                bottom: 0,
            }))
            .show(ui, |ui| self.space_tree(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| self.space_map(ui));
    }

    /// Unidade, capacidade, Voltar e o caminho em migalhas.
    fn space_header(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut go: Option<(String, bool)> = None;
        ui.horizontal(|ui| {
            let current = self
                .space
                .data
                .as_ref()
                .map(|d| d.path.clone())
                .unwrap_or_default();
            let drive = current.get(..2).unwrap_or_default().to_owned();
            let drives: Vec<(String, String)> = self
                .status
                .iter()
                .flat_map(|s| s.volumes.iter())
                .filter(|v| v.root.len() == 2)
                .map(|v| {
                    let name = if v.label.is_empty() {
                        format!("Disco local ({})", v.root)
                    } else {
                        format!("{} ({})", v.label, v.root)
                    };
                    (v.root.clone(), name)
                })
                .collect();
            let shown = drives
                .iter()
                .find(|(d, _)| d.eq_ignore_ascii_case(&drive))
                .map_or(drive.clone(), |(_, n)| n.clone());
            egui::ComboBox::from_id_salt("espaco-unidade")
                .selected_text(format!("{}  {shown}", theme::icon::DRIVE))
                .show_ui(ui, |ui| {
                    for (d, name) in &drives {
                        if ui
                            .selectable_label(d.eq_ignore_ascii_case(&drive), name)
                            .clicked()
                        {
                            go = Some((d.clone(), true));
                        }
                    }
                });
            let back = ui.add_enabled(
                !self.space.back.is_empty(),
                egui::Button::new(RichText::new(theme::icon::BACK).font(theme::icon_font(13.0))),
            );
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
                        RichText::new(format!(
                            "{} livres de {}",
                            format::size(d.free),
                            format::size(d.capacity)
                        ))
                        .color(p.text2),
                    );
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(140.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, p.surface3);
                    let frac = used as f32 / d.capacity as f32;
                    let fill = if frac > 0.9 { p.danger } else { p.accent };
                    ui.painter().rect_filled(
                        Rect::from_min_size(
                            rect.min,
                            egui::vec2(rect.width() * frac, rect.height()),
                        ),
                        4.0,
                        fill,
                    );
                });
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Backspace))
            && !ui.ctx().egui_wants_keyboard_input()
        {
            if let Some(prev) = self.space.back.pop() {
                go = Some((prev, false));
            }
        }
        if let Some((path, remember)) = go {
            self.space_open(path, remember);
        }
    }

    /// Ações do menu sobre um item do mapa ou da árvore.
    fn space_menu_choice(&mut self, (choice, row): (MenuChoice, Row)) {
        match choice {
            MenuChoice::SearchIn(folder) => {
                self.prefs.tab = Tab::Busca;
                self.search_in(&folder);
            }
            other @ (MenuChoice::ShowProcess(_)
            | MenuChoice::SpaceOf(_)
            | MenuChoice::WhoUses(_)) => self.apply_menu(other),
            MenuChoice::Act(Action::Rename(_)) => {
                self.toast("Para renomear, use a busca por nome.")
            }
            MenuChoice::Act(action @ Action::Delete { permanent }) => {
                let what = format!("\"{}\" ({})", row.name, format::size(row.size));
                let (title, text, ok) = if permanent {
                    (
                        "Excluir permanentemente",
                        format!("Excluir {what} para sempre? Isso não pode ser desfeito."),
                        "Excluir",
                    )
                } else {
                    (
                        "Mover para a Lixeira",
                        format!("Mover {what} para a Lixeira?"),
                        "Mover para a Lixeira",
                    )
                };
                self.dialog = Some(Dialog::ConfirmRows {
                    title: title.into(),
                    text,
                    ok: ok.into(),
                    danger: true,
                    action,
                    rows: vec![row],
                });
            }
            MenuChoice::Act(action) => self.run_rows(action, vec![row]),
        }
    }

    /// Executa uma ação sobre linhas prontas (sem passar pelos resultados da busca).
    pub(super) fn run_rows(&mut self, action: Action, rows: Vec<Row>) {
        let source = RowSource {
            params: None,
            indices: (0..rows.len()).collect(),
            loaded: rows.into_iter().enumerate().collect(),
        };
        actions::spawn(&self.ctx, &self.outcomes_tx, source, action, self.hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_from_paths() {
        let r = row_of(r"C:\Users\ana\video.mp4", 10, false);
        assert_eq!(
            (r.name.as_str(), r.path.as_str()),
            ("video.mp4", r"C:\Users\ana")
        );
        assert_eq!(row_of(r"C:\pagefile.sys", 1, false).path, r"C:\");
    }
}
