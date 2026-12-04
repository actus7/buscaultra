//! Exportação da tabela para CSV. UTF-8 com BOM e separador `;`, para o Excel em português abrir direto.

use std::io;
use std::path::Path;

use super::{Column, TableSource};
use crate::theme::Palette;

const SEPARATOR: char = ';';
const BOM: char = '\u{FEFF}';

/// Início que o Excel leria como fórmula (ou DDE): recebe um `'` na frente.
const FORMULA_STARTS: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// Campo com aspas quando tem separador, aspas ou quebra de linha (aspas dobradas dentro).
/// Campo que começa com fórmula ganha `'` antes, para não ser executado.
fn push_field(out: &mut String, text: &str) {
    let guarded = text.starts_with(FORMULA_STARTS).then(|| format!("'{text}"));
    let text = guarded.as_deref().unwrap_or(text);
    if text.contains([SEPARATOR, '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(text);
    }
}

/// CSV com cabeçalho (títulos das colunas) e uma linha por `row_text(i, key)`, para `i` em `0..total`.
pub fn to_csv(cols: &[Column], total: usize, row_text: impl Fn(usize, &str) -> String) -> String {
    let mut out = String::new();
    out.push(BOM);
    for (k, col) in cols.iter().enumerate() {
        if k > 0 {
            out.push(SEPARATOR);
        }
        push_field(&mut out, col.title);
    }
    out.push_str("\r\n");
    for i in 0..total {
        for (k, col) in cols.iter().enumerate() {
            if k > 0 {
                out.push(SEPARATOR);
            }
            push_field(&mut out, &row_text(i, col.key));
        }
        out.push_str("\r\n");
    }
    out
}

/// Pede o arquivo (diálogo de salvar) e grava a fonte. `Ok(None)` se o usuário cancelou; senão, quantas linhas.
pub fn save_dialog<S: TableSource>(file_name: &str, cols: &[Column], src: &S, p: &Palette) -> io::Result<Option<usize>> {
    let Some(path) = rfd::FileDialog::new().set_file_name(file_name).add_filter("CSV", &["csv"]).save_file() else {
        return Ok(None);
    };
    export(&path, cols, src, p).map(Some)
}

/// Exporta todas as linhas da fonte. Linhas ainda não carregadas saem vazias.
pub fn export<S: TableSource>(path: &Path, cols: &[Column], src: &S, p: &Palette) -> io::Result<usize> {
    let total = src.total();
    let csv = to_csv(cols, total, |i, key| src.cell(i, key, p).map(|c| c.job.text).unwrap_or_default());
    std::fs::write(path, csv)?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols() -> Vec<Column> {
        vec![
            Column { key: "name", title: "Nome", default: 1.0, numeric: false },
            Column { key: "pid", title: "PID", default: 1.0, numeric: true },
        ]
    }

    #[test]
    fn starts_with_bom_and_uses_semicolon_between_fields() {
        let csv = to_csv(&cols(), 1, |_, key| if key == "name" { "svchost".into() } else { "7".into() });
        assert!(csv.starts_with('\u{FEFF}'));
        assert_eq!(csv, "\u{FEFF}Nome;PID\r\nsvchost;7\r\n");
    }

    #[test]
    fn quotes_fields_with_separator_quotes_or_newlines() {
        let csv = to_csv(&cols(), 1, |_, key| if key == "name" { "a;b \"c\"\nd".into() } else { String::new() });
        assert!(csv.contains("\"a;b \"\"c\"\"\nd\";\r\n"));
    }

    #[test]
    fn formula_like_fields_get_a_leading_apostrophe() {
        let csv = to_csv(&cols(), 1, |_, key| if key == "name" { "=HYPERLINK(\"x\")".into() } else { "-5".into() });
        assert_eq!(csv, "\u{FEFF}Nome;PID\r\n\"'=HYPERLINK(\"\"x\"\")\";'-5\r\n");
    }

    #[test]
    fn empty_table_has_only_the_header() {
        let csv = to_csv(&cols(), 0, |_, _| String::new());
        assert_eq!(csv, "\u{FEFF}Nome;PID\r\n");
    }
}
