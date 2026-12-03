//! Linhas que casam com um padrão (literal ou regex), com contexto.

use std::io::Read;
use std::path::Path;

use buscaultra_content::{doc, text};
use regex::{Regex, RegexBuilder};
use regex_syntax::hir::literal::{ExtractKind, Extractor};

use crate::tags::clip;

/// Arquivos maiores são pulados (código gerado, dumps).
const MAX_FILE: u64 = 8 << 20;
/// Média de bytes por linha acima disso = minificado.
const MAX_AVG_LINE: usize = 500;

/// Texto de um arquivo de código/texto, ou `None` se binário, grande ou minificado.
pub fn read_text(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if doc::binary_name(name) {
        return None;
    }
    let mut raw = Vec::new();
    doc::open_shared(path).ok()?.take(MAX_FILE + 1).read_to_end(&mut raw).ok()?;
    if raw.len() as u64 > MAX_FILE {
        return None;
    }
    let decoded = text::decode(&raw)?.into_owned();
    let lines = memchr::memchr_iter(b'\n', decoded.as_bytes()).count() + 1;
    (decoded.len() <= 4096 || decoded.len() / lines <= MAX_AVG_LINE).then_some(decoded)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub regex: bool,
    pub case: bool,
    pub whole_word: bool,
}

/// Monta o padrão. Palavra inteira só põe `\b` nas pontas que são letras/dígitos.
pub fn matcher(pattern: &str, o: Options) -> Result<Regex, String> {
    let mut src = if o.regex { pattern.to_owned() } else { regex::escape(pattern) };
    if o.whole_word {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let (first, last) = (pattern.chars().next(), pattern.chars().next_back());
        if o.regex || word(first) {
            src = format!(r"\b(?:{src})");
        }
        if o.regex || word(last) {
            src = format!(r"(?:{src})\b");
        }
    }
    RegexBuilder::new(&src).case_insensitive(!o.case).size_limit(1 << 22).build().map_err(|e| format!("padrão inválido: {e}"))
}

/// Trecho que toda ocorrência da regex contém (para o filtro de conteúdo do
/// índice). `None` se não há um único trecho obrigatório com 3+ caracteres.
pub fn required_literal(pattern: &str) -> Option<String> {
    let hir = regex_syntax::ParserBuilder::new().build().parse(pattern).ok()?;
    [ExtractKind::Prefix, ExtractKind::Suffix]
        .into_iter()
        .filter_map(|kind| {
            let seq = Extractor::new().kind(kind.clone()).extract(&hir);
            // Toda ocorrência começa (ou termina) com um dos literais: o trecho comum a todos é garantido.
            let common = match kind {
                ExtractKind::Prefix => seq.longest_common_prefix()?,
                _ => seq.longest_common_suffix()?,
            };
            let s = std::str::from_utf8(common).ok()?;
            (s.trim().chars().count() >= 3).then(|| s.to_owned())
        })
        .max_by_key(String::len)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Linha (1-based) que casou.
    pub line: usize,
    /// (número, texto) das linhas mostradas: contexto antes, a linha, contexto depois.
    pub lines: Vec<(usize, String)>,
}

/// Até `max` linhas que casam, cada uma com `context` linhas em volta.
pub fn search(text: &str, re: &Regex, context: usize, max: usize) -> Vec<Hit> {
    let lines: Vec<&str> = text.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| re.is_match(l))
        .take(max)
        .map(|(i, _)| {
            let from = i.saturating_sub(context);
            let to = (i + context + 1).min(lines.len());
            Hit { line: i + 1, lines: (from..to).map(|j| (j + 1, clip(lines[j]))).collect() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_and_whole_word() {
        let re = matcher("load", Options { whole_word: true, ..Default::default() }).unwrap();
        let hits = search("a\nLoad(1)\nreload()\nb\n", &re, 1, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        assert_eq!(hits[0].lines, vec![(1, "a".into()), (2, "Load(1)".into()), (3, "reload()".into())]);
        let exact = matcher("load", Options { case: true, ..Default::default() }).unwrap();
        assert_eq!(search("Load\nreload\n", &exact, 0, 10).len(), 1);
        assert!(matcher("(", Options { regex: true, ..Default::default() }).is_err());
        assert!(matcher("a.b", Options::default()).unwrap().is_match("a.b"));
        assert!(!matcher("a.b", Options::default()).unwrap().is_match("axb"));
    }

    #[test]
    fn required_literals_feed_the_index() {
        assert_eq!(required_literal(r"fn\s+run_elevated").as_deref(), Some("run_elevated"));
        assert_eq!(required_literal(r"fn\s+\w+"), None, "2 caracteres não filtram nada");
        assert_eq!(required_literal(r"ClientSlot::\w+").as_deref(), Some("ClientSlot::"));
        assert_eq!(required_literal(r"\w+_elevated\(").as_deref(), Some("_elevated("));
        assert_eq!(required_literal(r"foo|bar"), None);
        assert_eq!(required_literal(r"\d+"), None);
    }

    #[test]
    fn reads_utf16_and_skips_minified() {
        let dir = std::env::temp_dir().join(format!("bu-grep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("olá\nmundo".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(dir.join("a.txt"), utf16).unwrap();
        std::fs::write(dir.join("min.js"), "x".repeat(10_000)).unwrap();
        assert_eq!(read_text(&dir.join("a.txt")).as_deref(), Some("olá\nmundo"));
        assert_eq!(read_text(&dir.join("min.js")), None);
        assert_eq!(read_text(&dir.join("nada.txt")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
