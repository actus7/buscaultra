//! `grep`: linhas que casam, com contexto, em qualquer arquivo de texto do projeto.

use std::fmt::Write as _;
use std::path::Path;

use buscaultra_code::grep::{self, Options};
use buscaultra_core::search::SortField;
use serde_json::Value;

use super::{connect, flag, flag_or, number, par_map, required, text_arg, Project};

/// Sem trecho obrigatório na regex, o próprio `bu` lê os arquivos: com teto.
const MAX_SCAN: usize = 20_000;
const MAX_CANDIDATES: usize = 50_000;

/// `ext: "rs;ts"` ou `"*.rs"` vira o filtro `ext:` do BuscaUltra.
fn ext_filter(ext: &str) -> Result<String, String> {
    let list: Vec<&str> = ext.split([';', ',', ' ']).map(|e| e.trim().trim_start_matches("*.").trim_start_matches('.')).filter(|e| !e.is_empty()).collect();
    if list.iter().any(|e| !e.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')) {
        return Err("ext aceita só extensões, ex.: \"rs;ts\"".into());
    }
    Ok(if list.is_empty() { String::new() } else { format!("ext:{}", list.join(";")) })
}

pub fn grep(args: &Value) -> Result<String, String> {
    let pattern = args.get("pattern").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or("informe pattern")?;
    let o = Options { regex: flag(args, "regex")?, case: flag(args, "case_sensitive")?, whole_word: flag(args, "whole_word")? };
    let re = grep::matcher(pattern, o)?;
    let context = number(args, "context", 0, 0..=5)?;
    let max = number(args, "max_matches", 100, 1..=2000)?;
    let per_file = number(args, "max_per_file", 20, 1..=500)?;
    let extra = ext_filter(text_arg(args, "ext")?)?;
    let needle = if o.regex { grep::required_literal(pattern).unwrap_or_default() } else { pattern.to_owned() };

    let mut client = connect()?;
    let project = Project::open(&mut client, required(args, "project")?, flag_or(args, "respect_gitignore", true)?)?;
    let cap = if needle.is_empty() { MAX_SCAN } else { MAX_CANDIDATES };
    let (rows, cut) = project.files(&mut client, &extra, &needle, SortField::Path, cap)?;
    let paths: Vec<String> = rows.iter().map(|r| r.full_path()).collect();
    let found = par_map(&paths, |p| grep::read_text(Path::new(p)).map(|t| grep::search(&t, &re, context, per_file)).unwrap_or_default());

    let total: usize = found.iter().map(Vec::len).sum();
    let files = found.iter().filter(|h| !h.is_empty()).count();
    let mut text = format!("{total} linha(s) em {files} arquivo(s)\n");
    let mut shown = 0;
    for (path, hits) in paths.iter().zip(&found).filter(|(_, h)| !h.is_empty()) {
        if shown >= max {
            break;
        }
        let _ = writeln!(text, "{}", project.rel(path));
        let mut last = 0;
        for hit in hits.iter().take(max - shown) {
            for (n, line) in &hit.lines {
                if *n <= last {
                    continue; // contexto já mostrado pelo trecho anterior
                }
                if last != 0 && *n > last + 1 {
                    text.push_str("  --\n");
                }
                let mark = if *n == hit.line { ':' } else { '-' };
                let _ = writeln!(text, "  {n}{mark} {line}");
                last = *n;
            }
            shown += 1;
        }
    }
    if total > shown {
        let _ = writeln!(text, "… mais {}; refine o padrão, use ext ou aumente max_matches", total - shown);
    }
    if cut {
        let _ = writeln!(text, "Aviso: só os primeiros {cap} arquivos foram lidos; restrinja project ou use ext.");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_become_a_filter() {
        assert_eq!(ext_filter("").unwrap(), "");
        assert_eq!(ext_filter("rs; *.ts, .py").unwrap(), "ext:rs;ts;py");
        assert!(ext_filter("rs\" !x").is_err());
    }
}
