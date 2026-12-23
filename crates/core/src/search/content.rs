use rayon::prelude::*;

use super::{ContentTerm, ResultId};
use crate::index::Entry;

/// Filtro de conteúdo simples (sem personificação).
pub fn content_filter_plain(
    terms: &[ContentTerm],
    items: Vec<(ResultId, String)>,
) -> Vec<(ResultId, String)> {
    items
        .into_par_iter()
        .filter(|(_, p)| file_contains(p, terms))
        .collect()
}

/// Verifica se o arquivo contém todos os termos. Lê até 64 MiB; arquivos
/// binários (NUL no início, sem BOM UTF-16) são descartados. Sem `case`,
/// ignora maiúsculas e acentos.
pub fn file_contains(path: &str, terms: &[ContentTerm]) -> bool {
    const MAX: u64 = 64 << 20;
    use buscaultra_content::{doc, text};
    use std::io::Read;
    let Ok(f) = doc::open_shared(std::path::Path::new(path)) else {
        return false;
    };
    let mut buf = Vec::new();
    if f.take(MAX).read_to_end(&mut buf).is_err() {
        return false;
    }
    let Some(decoded) = text::decode(&buf) else {
        return false;
    };
    let exact: Vec<&str> = terms
        .iter()
        .filter(|t| t.case)
        .map(|t| t.text.as_str())
        .collect();
    let loose: Vec<&str> = terms
        .iter()
        .filter(|t| !t.case)
        .map(|t| t.text.as_str())
        .collect();
    (exact.is_empty() || doc::contains_all(&decoded, &exact, true))
        && (loose.is_empty() || doc::contains_all(&decoded, &loose, false))
}

/// Vale a pena abrir para procurar conteúdo? Decide só pelos metadados.
pub fn content_readable(name: &str, e: &Entry) -> bool {
    e.size > 0
        && e.attrs & buscaultra_content::doc::ATTR_DONT_OPEN == 0
        && !buscaultra_content::doc::binary_name(name)
}
