//! Menu de contexto da lista e menu de favoritos/recentes.

use eframe::egui::{self, RichText};

use super::dialogs::Dialog;
use super::App;
use buscaultra_core::search::Row;

use crate::actions::{Action, TextKind};
use crate::prefs::{SavedSearch, Tab};
use crate::theme::{self, icon};
use crate::widgets::{entries_ui, menu_item as item, MenuEntry};

const CONTEXT_MENU_W: f32 = 260.0;

// Ícones do menu de resultado (constantes de `theme::icon` ou Segoe Fluent).
const ICON_OPEN: &str = "\u{E8E5}";
const ICON_OPEN_WITH: &str = "\u{E8A7}";
const ICON_ADMIN: &str = "\u{E83D}";
const ICON_TERMINAL: &str = "\u{E756}";
const ICON_CUT: &str = "\u{E8C6}";
const ICON_RENAME: &str = "\u{E8AC}";
const ICON_PROPERTIES: &str = "\u{E946}";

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

/// Ação do menu de resultado. `Copy` para caber em `MenuEntry`; vira `MenuChoice` em `to_choice`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ResultAct {
    Open,
    OpenWith,
    Admin,
    Reveal,
    Terminal,
    Copy,
    Cut,
    CopyFull,
    CopyName,
    CopyFolder,
    SearchIn,
    SpaceOf,
    ShowProcess,
    WhoUses,
    Rename,
    Delete,
    DeletePermanent,
    Properties,
}

fn entry(id: ResultAct, label: &'static str, icon: &'static str, shortcut: Option<&'static str>) -> MenuEntry<ResultAct> {
    MenuEntry::Item { id, label, icon, shortcut, danger: false, enabled: true }
}

/// Abrir, abrir com, administrador, mostrar na pasta e terminal.
fn open_entries(single: Option<&Row>) -> Vec<MenuEntry<ResultAct>> {
    let mut v = vec![entry(ResultAct::Open, "Abrir", ICON_OPEN, Some("Enter"))];
    if let Some(r) = single {
        if !r.is_dir {
            v.push(entry(ResultAct::OpenWith, "Abrir com…", ICON_OPEN_WITH, None));
        }
        if !r.is_dir && App::is_runnable(&r.name) {
            v.push(entry(ResultAct::Admin, "Executar como administrador", ICON_ADMIN, None));
        }
    }
    v.push(entry(ResultAct::Reveal, "Mostrar na pasta", icon::FOLDER_OPEN, Some("Ctrl+Enter")));
    if single.is_some() {
        v.push(entry(ResultAct::Terminal, "Abrir terminal aqui", ICON_TERMINAL, None));
    }
    v
}

fn copy_entries() -> Vec<MenuEntry<ResultAct>> {
    vec![
        entry(ResultAct::Copy, "Copiar", icon::COPY, Some("Ctrl+C")),
        entry(ResultAct::Cut, "Recortar", ICON_CUT, Some("Ctrl+X")),
        entry(ResultAct::CopyFull, "Copiar caminho completo", icon::COPY, Some("Ctrl+Shift+C")),
        entry(ResultAct::CopyName, "Copiar nome", icon::COPY, None),
        entry(ResultAct::CopyFolder, "Copiar caminho da pasta", icon::COPY, None),
    ]
}

/// Itens que dependem de um único resultado: pasta, espaço, processo, "quem usa" e renomear.
fn single_entries(r: &Row) -> Vec<MenuEntry<ResultAct>> {
    let search_label = if r.is_dir { "Buscar dentro desta pasta" } else { "Buscar na mesma pasta" };
    let mut v = vec![
        entry(ResultAct::SearchIn, search_label, icon::SEARCH, None),
        entry(ResultAct::SpaceOf, "Espaço da pasta", icon::DRIVE, None),
    ];
    if !r.is_dir && buscaultra_view::format::ext_of(&r.name) == "exe" {
        v.push(entry(ResultAct::ShowProcess, "Mostrar processo", icon::BOLT, None));
    }
    v.push(entry(ResultAct::WhoUses, "Quem está usando", icon::LOCK, None));
    v.push(entry(ResultAct::Rename, "Renomear", ICON_RENAME, Some("F2")));
    v
}

/// Todas as ações do menu de resultado, na ordem visual (separadores entre grupos).
/// `single` = o item, quando só um está selecionado; sem ele, as ações de item somem.
pub(super) fn result_entries(single: Option<&Row>) -> Vec<MenuEntry<ResultAct>> {
    let mut v = open_entries(single);
    v.push(MenuEntry::Separator);
    v.extend(copy_entries());
    if let Some(r) = single {
        v.push(MenuEntry::Separator);
        v.extend(single_entries(r));
    }
    v.push(MenuEntry::Item { id: ResultAct::Delete, label: "Excluir", icon: icon::DELETE, shortcut: Some("Del"), danger: true, enabled: true });
    v.push(MenuEntry::Item {
        id: ResultAct::DeletePermanent,
        label: "Excluir permanentemente",
        icon: icon::DELETE,
        shortcut: Some("Shift+Del"),
        danger: true,
        enabled: true,
    });
    if single.is_some() {
        v.push(MenuEntry::Separator);
        v.push(entry(ResultAct::Properties, "Propriedades", ICON_PROPERTIES, Some("Alt+Enter")));
    }
    v
}

/// Traduz a ação escolhida no menu para a escolha aplicada pela Busca.
fn to_choice(act: ResultAct, single: Option<&Row>) -> Option<MenuChoice> {
    let folder = single.map(|r| if r.is_dir { r.full_path() } else { r.path.clone() });
    Some(match act {
        ResultAct::Open => MenuChoice::Act(Action::Open { reveal: false }),
        ResultAct::OpenWith => MenuChoice::Act(Action::OpenWith),
        ResultAct::Admin => MenuChoice::Act(Action::Admin),
        ResultAct::Reveal => MenuChoice::Act(Action::Open { reveal: true }),
        ResultAct::Terminal => MenuChoice::Act(Action::Terminal),
        ResultAct::Copy => MenuChoice::Act(Action::CopyFiles { cut: false }),
        ResultAct::Cut => MenuChoice::Act(Action::CopyFiles { cut: true }),
        ResultAct::CopyFull => MenuChoice::Act(Action::CopyText(TextKind::FullPath)),
        ResultAct::CopyName => MenuChoice::Act(Action::CopyText(TextKind::Name)),
        ResultAct::CopyFolder => MenuChoice::Act(Action::CopyText(TextKind::Folder)),
        ResultAct::SearchIn => MenuChoice::SearchIn(folder?),
        ResultAct::SpaceOf => MenuChoice::SpaceOf(folder?),
        ResultAct::ShowProcess => MenuChoice::ShowProcess(single?.name.clone()),
        ResultAct::WhoUses => MenuChoice::WhoUses(single?.full_path()),
        ResultAct::Rename => MenuChoice::Act(Action::Rename(String::new())),
        ResultAct::Delete => MenuChoice::Act(Action::Delete { permanent: false }),
        ResultAct::DeletePermanent => MenuChoice::Act(Action::Delete { permanent: true }),
        ResultAct::Properties => MenuChoice::Act(Action::Properties),
    })
}

/// Monta o menu de contexto. `single` = o item, quando só um está selecionado.
pub(super) fn context_menu(ui: &mut egui::Ui, single: Option<&Row>) -> Option<MenuChoice> {
    // Largura fixa: os itens ocupam a largura disponível e o menu cresceria.
    ui.set_width(CONTEXT_MENU_W);
    let act = entries_ui(ui, &result_entries(single))?;
    to_choice(act, single)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, path: &str, is_dir: bool) -> Row {
        Row { name: name.into(), path: path.into(), size: 0, modified: 0, created: 0, attrs: 0, is_dir }
    }

    fn ids(entries: &[MenuEntry<ResultAct>]) -> Vec<ResultAct> {
        entries.iter().filter_map(|e| match e {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        }).collect()
    }

    #[test]
    fn without_selection_only_open_copy_and_delete_are_offered() {
        let got = ids(&result_entries(None));
        assert!(got.contains(&ResultAct::Open) && got.contains(&ResultAct::Delete));
        assert!(!got.contains(&ResultAct::Properties) && !got.contains(&ResultAct::Rename));
    }

    #[test]
    fn single_exe_file_offers_process_admin_and_properties() {
        let r = row("app.exe", r"C:\x", false);
        let got = ids(&result_entries(Some(&r)));
        for id in [ResultAct::ShowProcess, ResultAct::Admin, ResultAct::WhoUses, ResultAct::Properties] {
            assert!(got.contains(&id), "falta {id:?}");
        }
    }

    #[test]
    fn folder_search_targets_the_folder_itself() {
        let r = row("docs", r"C:\", true);
        let choice = to_choice(ResultAct::SearchIn, Some(&r));
        assert!(matches!(choice, Some(MenuChoice::SearchIn(ref f)) if f == &r.full_path()));
    }

    #[test]
    fn delete_and_permanent_delete_are_both_offered_and_dangerous() {
        let got = result_entries(None);
        for (id, permanent) in [(ResultAct::Delete, false), (ResultAct::DeletePermanent, true)] {
            assert!(matches!(
                got.iter().find(|e| matches!(e, MenuEntry::Item { id: i, .. } if *i == id)),
                Some(MenuEntry::Item { danger: true, .. })
            ));
            assert!(matches!(to_choice(id, None), Some(MenuChoice::Act(Action::Delete { permanent: p })) if p == permanent));
        }
    }

    #[test]
    fn item_actions_need_a_single_row() {
        assert!(to_choice(ResultAct::SpaceOf, None).is_none());
    }
}
