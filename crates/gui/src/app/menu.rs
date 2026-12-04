//! Menu de contexto da lista e menu de favoritos/recentes.

use eframe::egui::{self, RichText};

use super::dialogs::Dialog;
use super::App;
use buscaultra_core::search::Row;

use crate::actions::{Action, TextKind};
use crate::prefs::{SavedSearch, Tab};
use crate::theme;

use crate::widgets::menu_item as item;

const CONTEXT_MENU_W: f32 = 260.0;

/// O que o menu de contexto pediu (aplicado depois, fora do empréstimo da lista).
pub(super) enum MenuChoice {
    Act(Action),
    SearchIn(String),
    /// Abre a aba Processos com o executável (pelo nome) selecionado.
    ShowProcess(String),
    /// Abre o Espaço na pasta.
    SpaceOf(String),
    /// Abre o diálogo "Quem está usando" para o arquivo ou pasta.
    WhoUses(String),
}

/// Monta o menu de contexto. `single` = o item, quando só um está selecionado.
pub(super) fn context_menu(ui: &mut egui::Ui, single: Option<&Row>) -> Option<MenuChoice> {
    let p = theme::palette(ui.ctx());
    let mut choice = None;
    let mut pick = |c: MenuChoice| choice = Some(c);
    // Largura fixa: os itens ocupam a largura disponível e o menu cresceria.
    ui.set_width(CONTEXT_MENU_W);
    if item(ui, "Abrir", "Enter") {
        pick(MenuChoice::Act(Action::Open { reveal: false }));
    }
    if let Some(r) = single {
        if !r.is_dir && item(ui, "Abrir com…", "") {
            pick(MenuChoice::Act(Action::OpenWith));
        }
        if !r.is_dir && App::is_runnable(&r.name) && item(ui, "Executar como administrador", "") {
            pick(MenuChoice::Act(Action::Admin));
        }
    }
    if item(ui, "Mostrar na pasta", "Ctrl+Enter") {
        pick(MenuChoice::Act(Action::Open { reveal: true }));
    }
    if single.is_some() && item(ui, "Abrir terminal aqui", "") {
        pick(MenuChoice::Act(Action::Terminal));
    }
    ui.separator();
    if item(ui, "Copiar", "Ctrl+C") {
        pick(MenuChoice::Act(Action::CopyFiles { cut: false }));
    }
    if item(ui, "Recortar", "Ctrl+X") {
        pick(MenuChoice::Act(Action::CopyFiles { cut: true }));
    }
    if item(ui, "Copiar caminho completo", "Ctrl+Shift+C") {
        pick(MenuChoice::Act(Action::CopyText(TextKind::FullPath)));
    }
    if item(ui, "Copiar nome", "") {
        pick(MenuChoice::Act(Action::CopyText(TextKind::Name)));
    }
    if item(ui, "Copiar caminho da pasta", "") {
        pick(MenuChoice::Act(Action::CopyText(TextKind::Folder)));
    }
    ui.separator();
    if let Some(r) = single {
        let (label, folder) = if r.is_dir { ("Buscar dentro desta pasta", r.full_path()) } else { ("Buscar na mesma pasta", r.path.clone()) };
        if item(ui, label, "") {
            pick(MenuChoice::SearchIn(folder.clone()));
        }
        if item(ui, "Espaço da pasta", "") {
            pick(MenuChoice::SpaceOf(folder));
        }
        if !r.is_dir && buscaultra_view::format::ext_of(&r.name) == "exe" && item(ui, "Mostrar processo", "") {
            pick(MenuChoice::ShowProcess(r.name.clone()));
        }
        if item(ui, "Quem está usando", "") {
            pick(MenuChoice::WhoUses(r.full_path()));
        }
        if item(ui, "Renomear", "F2") {
            pick(MenuChoice::Act(Action::Rename(String::new())));
        }
    }
    if item(ui, RichText::new("Excluir").color(p.danger), "Del") {
        pick(MenuChoice::Act(Action::Delete { permanent: false }));
    }
    if single.is_some() {
        ui.separator();
        if item(ui, "Propriedades", "Alt+Enter") {
            pick(MenuChoice::Act(Action::Properties));
        }
    }
    choice
}

/// O que o menu de favoritos pediu.
pub(super) enum FavChoice {
    Save,
    Apply(SavedSearch),
    Remove(String),
    Recent(String),
    ClearRecent,
}

pub(super) fn favorites_menu(ui: &mut egui::Ui, app: &App) -> Option<FavChoice> {
    let p = theme::palette(ui.ctx());
    let mut choice = None;
    ui.set_min_width(260.0);
    if item(ui, "Salvar busca atual…", "Ctrl+D") {
        choice = Some(FavChoice::Save);
    }
    if !app.prefs.favorites.is_empty() {
        ui.separator();
        for fav in &app.prefs.favorites {
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new(theme::icon::CLEAR).font(theme::icon_font(9.0))).frame(false)).on_hover_text("Remover").clicked() {
                    choice = Some(FavChoice::Remove(fav.name.clone()));
                }
                let label = egui::Button::new(&fav.name).frame(false).min_size(egui::vec2(ui.available_width(), 0.0));
                if ui.add(label).on_hover_text(&fav.query).clicked() {
                    choice = Some(FavChoice::Apply(fav.clone()));
                }
            });
        }
    }
    ui.separator();
    ui.label(RichText::new("Recentes").color(p.text3).small());
    if app.prefs.history.is_empty() {
        ui.label(RichText::new("Nenhuma busca recente").color(p.text3));
    }
    for q in &app.prefs.history {
        if ui.add(egui::Button::new(q).frame(false)).clicked() {
            choice = Some(FavChoice::Recent(q.clone()));
        }
    }
    if !app.prefs.history.is_empty() && item(ui, "Limpar recentes", "") {
        choice = Some(FavChoice::ClearRecent);
    }
    choice
}

impl App {
    pub(super) fn apply_menu(&mut self, choice: MenuChoice) {
        match choice {
            MenuChoice::Act(action) => self.act(action),
            MenuChoice::SearchIn(folder) => self.search_in(&folder),
            MenuChoice::ShowProcess(name) => {
                self.processes.focus_name = Some(name);
                self.set_tab(Tab::Processos);
            }
            MenuChoice::SpaceOf(folder) => {
                self.set_tab(Tab::Espaco);
                self.space_open(folder, true);
            }
            MenuChoice::WhoUses(path) => self.filelock.open(&self.ctx, path.into()),
        }
    }

    pub(super) fn apply_favorite_choice(&mut self, choice: FavChoice) {
        match choice {
            FavChoice::Save => self.dialog = Some(Dialog::SaveFavorite { name: self.query.trim().to_string(), fresh: true }),
            FavChoice::Apply(fav) => {
                self.query = fav.query;
                self.chip = fav.chip;
                self.date_filter = fav.date;
                self.size_filter = fav.size;
                self.prefs.search_content = fav.search_content;
                self.set_scope(fav.scope.as_deref());
            }
            FavChoice::Remove(name) => {
                self.prefs.remove_favorite(&name);
                self.save_prefs();
            }
            FavChoice::Recent(q) => {
                self.query = q;
                self.focus_search = true;
                self.search(false);
            }
            FavChoice::ClearRecent => {
                self.prefs.history.clear();
                self.save_prefs();
            }
        }
    }
}
