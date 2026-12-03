//! "Em:": restringe a busca (por nome e por conteúdo) a uma pasta e subpastas.
//!
//! O escopo vira um filtro de caminho no serviço (`"E:\projetos\"`), que corta
//! os candidatos antes de qualquer leitura de arquivo.

use eframe::egui::{self, RichText};

use super::App;
use crate::theme;

/// Pasta sem aspas, sem `\.` do Explorer e sem barra final (`C:\` → `C:`).
pub(super) fn normalize(folder: &str) -> Option<String> {
    let f = folder.trim().trim_matches('"');
    let f = f.strip_suffix("\\.").unwrap_or(f).trim_end_matches(['\\', '/']);
    (!f.is_empty()).then(|| f.replace('/', "\\"))
}

/// Filtro do serviço para a pasta e subpastas.
pub(super) fn filter(folder: &str) -> String {
    format!("\"{folder}\\\"")
}

/// Nome curto para o botão: última parte do caminho, ou a unidade.
pub(super) fn display_name(folder: &str) -> &str {
    folder.rsplit('\\').find(|s| !s.is_empty()).unwrap_or(folder)
}

enum Choice {
    Set(Option<String>),
    Pick,
    Pin(String),
    Unpin(String),
}

/// Linha do menu: rótulo à esquerda; devolve se foi clicada.
fn entry(ui: &mut egui::Ui, glyph: &str, label: &str, tip: &str, current: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let text = RichText::new(format!("{glyph}   {label}")).color(if current { p.accent } else { p.text });
    let resp = ui.add(egui::Button::new(text).frame(false).min_size(egui::vec2(ui.available_width(), 26.0)));
    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
    resp.clicked()
}

impl App {
    /// Define a pasta da busca (`None` = todo o computador) e busca de novo.
    pub(super) fn set_scope(&mut self, folder: Option<&str>) {
        let folder = folder.and_then(normalize);
        if let Some(f) = &folder {
            self.prefs.push_recent_scope(f);
        }
        self.prefs.scope = folder;
        self.save_prefs();
        self.focus_search = true;
        self.search(false);
    }

    /// Pílula "Em: …" com o menu de locais.
    pub(super) fn scope_button(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let label = match &self.prefs.scope {
            Some(f) => format!("{}  {}", theme::icon::FOLDER, display_name(f)),
            None => format!("{}  Todo o computador", theme::icon::PC),
        };
        let active = self.prefs.scope.is_some();
        let text = RichText::new(format!("{label}  {}", theme::icon::CHEVRON)).color(if active { p.accent } else { p.text2 });
        let fill = if active { p.accent_soft } else { p.surface };
        let button = egui::Button::new(text).fill(fill).stroke(egui::Stroke::new(1.0, if active { p.accent_line } else { p.line })).corner_radius(14);
        let resp = ui.add(button);
        let resp = match &self.prefs.scope {
            Some(f) => resp.on_hover_text(format!("Procurando em {f}\nArraste outra pasta para a janela para trocar")),
            None => resp.on_hover_text("Onde procurar. Também dá para arrastar uma pasta para a janela."),
        };
        if active {
            let clear = egui::Button::new(RichText::new(theme::icon::CLEAR).font(theme::icon_font(9.0)).color(p.text2)).frame(false);
            if ui.add(clear).on_hover_text("Procurar em todo o computador").clicked() {
                self.set_scope(None);
                return;
            }
        }
        let mut choice = None;
        egui::Popup::menu(&resp).width(280.0).show(|ui| choice = self.scope_menu(ui));
        match choice {
            Some(Choice::Set(f)) => {
                egui::Popup::close_all(ui.ctx());
                self.set_scope(f.as_deref());
            }
            Some(Choice::Pick) => {
                egui::Popup::close_all(ui.ctx());
                let start = self.prefs.scope.clone().map(|f| format!("{f}\\"));
                let mut dialog = rfd::FileDialog::new().set_title("Procurar em…");
                if let Some(s) = start {
                    dialog = dialog.set_directory(s);
                }
                if let Some(f) = dialog.pick_folder() {
                    self.set_scope(Some(&f.to_string_lossy()));
                }
            }
            Some(Choice::Pin(f)) => {
                if !self.prefs.pinned_folders.iter().any(|x| x.eq_ignore_ascii_case(&f)) {
                    self.prefs.pinned_folders.push(f);
                    self.save_prefs();
                }
            }
            Some(Choice::Unpin(f)) => {
                self.prefs.pinned_folders.retain(|x| !x.eq_ignore_ascii_case(&f));
                self.save_prefs();
            }
            None => {}
        }
    }

    fn scope_menu(&self, ui: &mut egui::Ui) -> Option<Choice> {
        let p = theme::palette(ui.ctx());
        let current = self.prefs.scope.as_deref();
        let is = |f: &str| current.is_some_and(|c| c.eq_ignore_ascii_case(f));
        let section = |ui: &mut egui::Ui, title: &str| {
            ui.add_space(4.0);
            ui.label(RichText::new(title).small().color(p.text3));
        };
        let mut choice = None;
        if entry(ui, theme::icon::PC, "Todo o computador", "", current.is_none()) {
            choice = Some(Choice::Set(None));
        }
        let drives: Vec<&str> = self.status.iter().flat_map(|s| s.volumes.iter()).map(|v| v.root.as_str()).filter(|r| r.len() == 2).collect();
        for d in drives {
            if entry(ui, theme::icon::DRIVE, d, "", is(d)) {
                choice = Some(Choice::Set(Some(d.to_string())));
            }
        }
        if !self.prefs.pinned_folders.is_empty() {
            section(ui, "Fixadas");
            for f in &self.prefs.pinned_folders {
                ui.horizontal(|ui| {
                    let unpin = egui::Button::new(RichText::new(theme::icon::UNPIN).font(theme::icon_font(11.0)).color(p.text3)).frame(false);
                    if ui.add(unpin).on_hover_text("Desafixar").clicked() {
                        choice = Some(Choice::Unpin(f.clone()));
                    }
                    if entry(ui, theme::icon::FOLDER, display_name(f), f, is(f)) {
                        choice = Some(Choice::Set(Some(f.clone())));
                    }
                });
            }
        }
        let recent: Vec<&String> =
            self.prefs.recent_scopes.iter().filter(|f| !self.prefs.pinned_folders.iter().any(|x| x.eq_ignore_ascii_case(f))).filter(|f| f.len() > 2).collect();
        if !recent.is_empty() {
            section(ui, "Recentes");
            for f in recent {
                ui.horizontal(|ui| {
                    let pin = egui::Button::new(RichText::new(theme::icon::PIN).font(theme::icon_font(11.0)).color(p.text3)).frame(false);
                    if ui.add(pin).on_hover_text("Fixar").clicked() {
                        choice = Some(Choice::Pin(f.clone()));
                    }
                    if entry(ui, theme::icon::FOLDER, display_name(f), f, is(f)) {
                        choice = Some(Choice::Set(Some(f.clone())));
                    }
                });
            }
        }
        ui.separator();
        if entry(ui, theme::icon::FOLDER_OPEN, "Escolher pasta…", "", false) {
            choice = Some(Choice::Pick);
        }
        choice
    }

    /// Pasta arrastada do Explorer para a janela vira o escopo.
    pub(super) fn handle_dropped(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| p.is_dir()));
        if let Some(folder) = dropped {
            self.set_scope(Some(&folder.to_string_lossy()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_explorer_suffix_quotes_and_trailing_slash() {
        assert_eq!(normalize(r"C:\.").as_deref(), Some("C:"));
        assert_eq!(normalize(r#""E:\Teste A\.""#).as_deref(), Some(r"E:\Teste A"));
        assert_eq!(normalize(r"E:\projetos\").as_deref(), Some(r"E:\projetos"));
        assert_eq!(normalize("E:/projetos/app").as_deref(), Some(r"E:\projetos\app"));
        assert_eq!(normalize("  "), None);
    }

    #[test]
    fn filter_matches_folder_and_subfolders() {
        assert_eq!(filter("C:"), r#""C:\""#);
        assert_eq!(filter(r"E:\Teste A"), r#""E:\Teste A\""#);
    }

    #[test]
    fn display_name_is_last_component() {
        assert_eq!(display_name("C:"), "C:");
        assert_eq!(display_name(r"E:\projetos\app"), "app");
        assert_eq!(display_name(r"\\nas\fotos"), "fotos");
    }
}
