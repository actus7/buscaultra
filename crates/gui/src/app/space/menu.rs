//! Menu de contexto do Espaço (mapa e árvore): entradas puras e tradução para as ações já
//! existentes da Busca (`MenuChoice`), sem repetir a lógica de abrir, copiar ou excluir.

use buscaultra_core::search::Row;

use crate::actions::{Action, TextKind};
use crate::app::menu::MenuChoice;
use crate::theme::icon;
use crate::widgets::MenuEntry;

/// Ações do menu do Espaço. Expandir e recolher só existem na árvore.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpaceAct {
    Open,
    Reveal,
    Terminal,
    CopyPath,
    Search,
    SpaceOf,
    WhoUses,
    Properties,
    Delete,
    DeletePermanent,
    Expand,
    Collapse,
}

fn entry(
    id: SpaceAct,
    label: &'static str,
    glyph: &'static str,
    shortcut: Option<&'static str>,
    danger: bool,
) -> MenuEntry<SpaceAct> {
    MenuEntry::Item {
        id,
        label,
        icon: glyph,
        shortcut,
        danger,
        enabled: true,
    }
}

/// Entradas do menu de um item. `expanded` = `Some(aberta?)` só quando a pasta tem filhos na árvore.
pub fn space_menu(is_dir: bool, expanded: Option<bool>) -> Vec<MenuEntry<SpaceAct>> {
    let mut entries = vec![entry(
        SpaceAct::Open,
        "Abrir",
        icon::PREVIEW,
        Some("Enter"),
        false,
    )];
    entries.push(entry(
        SpaceAct::Reveal,
        "Abrir local",
        icon::FOLDER_OPEN,
        Some("Ctrl+Enter"),
        false,
    ));
    if is_dir {
        entries.push(entry(
            SpaceAct::Terminal,
            "Abrir terminal aqui",
            icon::PC,
            None,
            false,
        ));
    }
    entries.extend([
        MenuEntry::Separator,
        entry(
            SpaceAct::CopyPath,
            "Copiar caminho completo",
            icon::COPY,
            Some("Ctrl+Shift+C"),
            false,
        ),
        MenuEntry::Separator,
        entry(
            SpaceAct::Search,
            if is_dir {
                "Buscar nesta pasta"
            } else {
                "Buscar na mesma pasta"
            },
            icon::SEARCH,
            None,
            false,
        ),
    ]);
    if is_dir {
        entries.push(entry(
            SpaceAct::SpaceOf,
            "Espaço da pasta",
            icon::DRIVE,
            None,
            false,
        ));
    }
    entries.push(entry(
        SpaceAct::WhoUses,
        "Quem está usando",
        icon::LOCK,
        None,
        false,
    ));
    if let (true, Some(open)) = (is_dir, expanded) {
        entries.push(MenuEntry::Separator);
        let toggle = if open {
            entry(
                SpaceAct::Collapse,
                "Recolher",
                icon::CHEVRON_UP,
                None,
                false,
            )
        } else {
            entry(SpaceAct::Expand, "Expandir", icon::CHEVRON, None, false)
        };
        entries.push(toggle);
    }
    entries.extend([
        MenuEntry::Separator,
        entry(
            SpaceAct::Properties,
            "Propriedades",
            icon::OPTIONS,
            Some("Alt+Enter"),
            false,
        ),
        entry(SpaceAct::Delete, "Excluir", icon::DELETE, Some("Del"), true),
        entry(
            SpaceAct::DeletePermanent,
            "Excluir permanentemente",
            icon::DELETE,
            Some("Shift+Del"),
            true,
        ),
    ]);
    entries
}

/// Tradução da ação para o que a Busca já sabe fazer. `None` = ação só da árvore (expandir).
pub fn choice_for(act: SpaceAct, row: &Row) -> Option<MenuChoice> {
    let folder = if row.is_dir {
        row.full_path()
    } else {
        row.path.clone()
    };
    Some(match act {
        SpaceAct::Open => MenuChoice::Act(Action::Open { reveal: false }),
        SpaceAct::Reveal => MenuChoice::Act(Action::Open { reveal: true }),
        SpaceAct::Terminal => MenuChoice::Act(Action::Terminal),
        SpaceAct::CopyPath => MenuChoice::Act(Action::CopyText(TextKind::FullPath)),
        SpaceAct::Properties => MenuChoice::Act(Action::Properties),
        SpaceAct::Delete => MenuChoice::Act(Action::Delete { permanent: false }),
        SpaceAct::DeletePermanent => MenuChoice::Act(Action::Delete { permanent: true }),
        SpaceAct::Search => MenuChoice::SearchIn(folder),
        SpaceAct::SpaceOf => MenuChoice::SpaceOf(folder),
        SpaceAct::WhoUses => MenuChoice::WhoUses(row.full_path()),
        SpaceAct::Expand | SpaceAct::Collapse => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(entries: &[MenuEntry<SpaceAct>]) -> Vec<SpaceAct> {
        entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn row(is_dir: bool) -> Row {
        Row {
            name: "x".into(),
            path: r"C:\pasta".into(),
            size: 1,
            modified: 0,
            created: 0,
            attrs: 0,
            is_dir,
        }
    }

    #[test]
    fn file_menu_has_no_folder_only_actions() {
        let got = ids(&space_menu(false, None));
        assert!(got.contains(&SpaceAct::Open) && got.contains(&SpaceAct::Delete));
        assert!(!got.contains(&SpaceAct::Terminal) && !got.contains(&SpaceAct::SpaceOf));
        assert!(!got.contains(&SpaceAct::Expand));
    }

    #[test]
    fn folder_in_tree_offers_expand_or_collapse_by_state() {
        assert!(ids(&space_menu(true, Some(false))).contains(&SpaceAct::Expand));
        assert!(ids(&space_menu(true, Some(true))).contains(&SpaceAct::Collapse));
    }

    #[test]
    fn both_deletes_are_last_and_dangerous() {
        let entries = space_menu(true, Some(true));
        let n = entries.len();
        assert!(matches!(
            &entries[n - 2..],
            [
                MenuEntry::Item { id: SpaceAct::Delete, danger: true, .. },
                MenuEntry::Item { id: SpaceAct::DeletePermanent, danger: true, .. },
            ]
        ));
        assert!(matches!(choice_for(SpaceAct::DeletePermanent, &row(false)), Some(MenuChoice::Act(Action::Delete { permanent: true }))));
    }

    #[test]
    fn expand_has_no_busca_choice_and_search_uses_parent_for_files() {
        assert!(choice_for(SpaceAct::Expand, &row(true)).is_none());
        match choice_for(SpaceAct::Search, &row(false)) {
            Some(MenuChoice::SearchIn(folder)) => assert_eq!(folder, r"C:\pasta"),
            _ => panic!("esperava SearchIn"),
        }
    }
}
