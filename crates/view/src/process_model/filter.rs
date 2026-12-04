//! Filtro de texto da aba: casa com nome, PID, usuário e caminho (quando o cache tem).

use std::collections::HashMap;

use buscaultra_sys::process::{Process, ProcessKey};

/// Texto digitado, sem espaços nas pontas e em minúsculas. Vazio significa sem filtro.
pub(super) fn needle(filter: &str) -> String {
    filter.trim().to_lowercase()
}

fn contains(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(needle)
}

pub(super) fn matches(p: &Process, needle: &str, path: Option<&str>) -> bool {
    needle.is_empty()
        || contains(&p.name, needle)
        || p.key.pid.to_string().contains(needle)
        || p.user.as_deref().is_some_and(|u| contains(u, needle))
        || path.is_some_and(|s| contains(s, needle))
}

/// Uma marca por processo: `true` quando passa no filtro.
pub(super) fn mask(
    procs: &[Process],
    needle: &str,
    paths: &HashMap<ProcessKey, String>,
) -> Vec<bool> {
    procs
        .iter()
        .map(|p| matches(p, needle, paths.get(&p.key).map(String::as_str)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::process;
    use super::*;

    #[test]
    fn empty_filter_matches_everything() {
        assert_eq!(needle("   "), "");
        assert!(matches(&process(4, 0, "x.exe"), "", None));
    }

    #[test]
    fn matches_name_ignoring_case() {
        let p = process(10, 0, "Explorer.exe");
        assert!(matches(&p, &needle("EXPLO"), None));
        assert!(!matches(&p, &needle("chrome"), None));
    }

    #[test]
    fn matches_pid_digits() {
        let p = process(1234, 0, "a.exe");
        assert!(matches(&p, "23", None));
        assert!(!matches(&p, "99", None));
    }

    #[test]
    fn matches_user_and_path_when_known() {
        let mut p = process(7, 0, "a.exe");
        p.user = Some(r"CONTOSO\alex".into());
        assert!(matches(&p, "contoso", None));
        assert!(!matches(&p, r"c:\apps", None));
        assert!(matches(&p, r"c:\apps", Some(r"C:\Apps\a.exe")));
    }

    #[test]
    fn mask_reads_paths_by_key() {
        let p = process(7, 0, "a.exe");
        let mut paths = HashMap::new();
        paths.insert(p.key, r"D:\tools\a.exe".to_owned());
        assert_eq!(mask(&[p], "tools", &paths), vec![true]);
    }
}
