//! Menu de contexto de "Quem está usando": função pura sobre o processo da linha.

use buscaultra_sys::filelock::Holder;

use crate::theme::icon;
use crate::widgets::MenuEntry;

/// Ações sobre um processo que segura o arquivo ou a pasta.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LockAct {
    Show,
    End,
    CopyPath,
}

/// Entradas do menu. Sem processo (ou sem o dado), o item fica desabilitado, não some.
pub fn holder_menu(holder: Option<&Holder>) -> Vec<MenuEntry<LockAct>> {
    let named = holder.is_some_and(|h| !h.name.is_empty());
    let has_path = holder.is_some_and(|h| h.image_path.is_some());
    vec![
        MenuEntry::Item {
            id: LockAct::Show,
            label: "Mostrar processo",
            icon: icon::PREVIEW,
            shortcut: None,
            danger: false,
            enabled: named,
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            id: LockAct::End,
            label: "Encerrar processo",
            icon: icon::CLEAR,
            shortcut: None,
            danger: true,
            enabled: holder.is_some(),
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            id: LockAct::CopyPath,
            label: "Copiar caminho",
            icon: icon::COPY,
            shortcut: None,
            danger: false,
            enabled: has_path,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::filelock::Detection;

    fn holder(name: &str, path: Option<&str>) -> Holder {
        Holder {
            pid: 7,
            birth: 1,
            name: name.into(),
            image_path: path.map(Into::into),
            via: Detection::RestartManager,
        }
    }

    fn enabled(entries: &[MenuEntry<LockAct>], want: LockAct) -> bool {
        entries
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { id, enabled, .. } if *id == want && *enabled))
    }

    #[test]
    fn without_holder_every_action_is_disabled() {
        let entries = holder_menu(None);
        assert!(!enabled(&entries, LockAct::Show));
        assert!(!enabled(&entries, LockAct::End));
        assert!(!enabled(&entries, LockAct::CopyPath));
    }

    #[test]
    fn named_holder_with_path_enables_everything() {
        let h = holder("Editor.exe", Some(r"C:\Editor.exe"));
        let entries = holder_menu(Some(&h));
        assert!(
            enabled(&entries, LockAct::Show)
                && enabled(&entries, LockAct::End)
                && enabled(&entries, LockAct::CopyPath)
        );
    }

    #[test]
    fn nameless_holder_without_path_disables_show_and_copy() {
        let h = holder("", None);
        let entries = holder_menu(Some(&h));
        assert!(!enabled(&entries, LockAct::Show));
        assert!(!enabled(&entries, LockAct::CopyPath));
        assert!(enabled(&entries, LockAct::End));
    }
}
