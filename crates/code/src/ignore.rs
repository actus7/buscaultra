//! Raiz do projeto e regras do `.gitignore` (inclusive os aninhados).
//!
//! Os arquivos `.gitignore` são achados pelo índice do BuscaUltra (sem varrer
//! pastas); aqui só se monta o casamento, com o motor do ripgrep.

use std::path::{Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// Pasta acima (ou a própria) que tem `.git`; sem repositório, a própria pasta.
pub fn project_root(dir: &Path) -> PathBuf {
    dir.ancestors().find(|d| d.join(".git").exists()).unwrap_or(dir).to_path_buf()
}

/// Caminho relativo a `base`, comparando sem diferenciar maiúsculas (Windows).
pub fn relative<'a>(path: &'a str, base: &str) -> Option<&'a str> {
    let base = base.trim_end_matches(['\\', '/']);
    let head = path.get(..base.len())?;
    if !head.eq_ignore_ascii_case(base) {
        return None;
    }
    match path[base.len()..].strip_prefix(['\\', '/']) {
        Some(rest) => Some(rest),
        None if path.len() == base.len() => Some(""),
        None => None,
    }
}

pub struct Rules {
    /// (pasta do `.gitignore`, regras), da mais funda para a mais rasa.
    sets: Vec<(String, Gitignore)>,
}

impl Rules {
    /// `files`: caminhos completos dos `.gitignore` do projeto (mais `.git\info\exclude`).
    pub fn new(root: &Path, files: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut sets: Vec<(String, Gitignore)> = files
            .into_iter()
            .chain(std::iter::once(root.join(".git").join("info").join("exclude")))
            .filter_map(|file| {
                let dir = if file.ends_with(Path::new(".git").join("info").join("exclude")) {
                    root.to_path_buf()
                } else {
                    file.parent()?.to_path_buf()
                };
                let mut b = GitignoreBuilder::new(&dir);
                b.case_insensitive(cfg!(windows)).ok()?;
                if b.add(&file).is_some() && !file.exists() {
                    return None;
                }
                let gi = b.build().ok()?;
                (!gi.is_empty()).then(|| (dir.to_string_lossy().into_owned(), gi))
            })
            .collect();
        sets.sort_by_key(|(dir, _)| std::cmp::Reverse(dir.len()));
        Self { sets }
    }

    /// Sem regras (projeto sem `.gitignore` ou filtro desligado).
    pub fn none() -> Self {
        Self { sets: Vec::new() }
    }

    /// O item está ignorado? A pasta `.git` sempre está.
    pub fn ignored(&self, path: &str, is_dir: bool) -> bool {
        if path.split(['\\', '/']).any(|part| part.eq_ignore_ascii_case(".git")) {
            return true;
        }
        for (dir, gi) in &self.sets {
            let Some(rel) = relative(path, dir).filter(|r| !r.is_empty()) else { continue };
            let m = gi.matched_path_or_any_parents(rel.replace('\\', "/"), is_dir);
            if m.is_ignore() {
                return true;
            }
            if m.is_whitelist() {
                return false;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_rules_negation_and_case() {
        let tmp = std::env::temp_dir().join(format!("bu-ignore-{}", std::process::id()));
        let sub = tmp.join("web");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(tmp.join(".gitignore"), "target/\n*.log\n!keep.log\n").unwrap();
        std::fs::write(sub.join(".gitignore"), "dist\n").unwrap();
        let rules = Rules::new(&tmp, [tmp.join(".gitignore"), sub.join(".gitignore")]);
        let p = |rel: &str| format!("{}\\{rel}", tmp.display());

        assert!(rules.ignored(&p(r"target\debug\bu.exe"), false));
        assert!(rules.ignored(&p("TARGET"), true), "Windows ignora maiúsculas");
        assert!(rules.ignored(&p("a.log"), false));
        assert!(!rules.ignored(&p("keep.log"), false));
        assert!(rules.ignored(&p(r"web\dist\app.js"), false));
        assert!(!rules.ignored(&p(r"dist\app.js"), false), "regra de web\\ não vale na raiz");
        assert!(rules.ignored(&p(r".git\config"), false));
        assert!(!rules.ignored(&p(r"src\main.rs"), false));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn relative_paths() {
        assert_eq!(relative(r"C:\Proj\src\a.rs", r"c:\proj\"), Some(r"src\a.rs"));
        assert_eq!(relative(r"C:\Projeto\a.rs", r"C:\Proj"), None);
        assert_eq!(relative(r"C:\Proj", r"C:\Proj"), Some(""));
    }
}
