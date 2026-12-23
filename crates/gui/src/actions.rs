//! Ações sobre os itens selecionados (abrir, copiar, excluir...).
//!
//! Rodam numa thread própria: a seleção pode incluir linhas de páginas ainda
//! não carregadas (Ctrl+A), que são buscadas com o mesmo `snapshot`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Sender;

use buscaultra_core::protocol::SearchParams;
use buscaultra_core::search::Row;
use eframe::egui;

use crate::results::PAGE;
use crate::service::Service;
use crate::shell;

/// Linhas a reunir: as já carregadas e o necessário para buscar as demais.
pub struct RowSource {
    pub params: Option<SearchParams>,
    pub indices: Vec<usize>,
    pub loaded: HashMap<usize, Row>,
}

impl RowSource {
    /// Todas as linhas, na ordem dos índices. Busca no serviço as que faltam.
    pub fn gather(mut self, svc: &mut Service) -> Result<Vec<Row>, String> {
        let missing: Vec<usize> = self.indices.iter().copied().filter(|i| !self.loaded.contains_key(i)).collect();
        if !missing.is_empty() {
            let params = self.params.as_ref().ok_or("Resultado indisponível")?;
            let mut pages: Vec<usize> = missing.iter().map(|i| i / PAGE).collect();
            pages.dedup();
            for page in pages {
                let p = SearchParams { offset: page * PAGE, count: PAGE, ..params.clone() };
                let res = svc.search(p).map_err(|e| {
                    if e == "search_snapshot_expired" { "O índice mudou. Tente novamente.".to_string() } else { e }
                })?;
                for (k, row) in res.rows.into_iter().enumerate() {
                    self.loaded.insert(page * PAGE + k, row);
                }
            }
        }
        self.indices
            .iter()
            .map(|i| self.loaded.remove(i).ok_or_else(|| "Item fora do resultado atual".to_string()))
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextKind {
    FullPath,
    Name,
    Folder,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    Open { reveal: bool },
    OpenWith,
    Terminal,
    Admin,
    Properties,
    CopyFiles { cut: bool },
    CopyText(TextKind),
    Delete { permanent: bool },
    Rename(String),
}

pub enum Outcome {
    Info(String),
    Error(String),
    /// Texto para a área de transferência + aviso.
    Clipboard(String, String),
    /// Algo mudou no disco: atualizar a busca (preservando a seleção).
    Refresh(String),
    /// Exclusão recusada por arquivo em uso: oferecer a exclusão forçada destes caminhos.
    Locked { paths: Vec<String>, message: String },
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn run(action: Action, rows: Vec<Row>, hwnd: isize) -> Outcome {
    let paths: Vec<String> = rows.iter().map(Row::full_path).collect();
    let first = || rows.first().ok_or_else(|| "Nada selecionado".to_string());
    let result: Result<Outcome, String> = (|| match action {
        Action::Open { reveal } => {
            let errors: Vec<String> =
                paths.iter().filter_map(|p| if reveal { shell::reveal(p) } else { shell::open(p) }.err()).collect();
            errors.into_iter().next().map_or(Ok(Outcome::Info(String::new())), Err)
        }
        Action::OpenWith => shell::open_with(&first()?.full_path()).map(|_| Outcome::Info(String::new())),
        Action::Admin => shell::run_as_admin(&first()?.full_path()).map(|_| Outcome::Info(String::new())),
        Action::Properties => shell::properties(&first()?.full_path()).map(|_| Outcome::Info(String::new())),
        Action::Terminal => {
            let r = first()?;
            let dir = if r.is_dir { r.full_path() } else { r.path.clone() };
            shell::open_terminal(&dir).map(|_| Outcome::Info(String::new()))
        }
        Action::CopyFiles { cut } => {
            shell::copy_files(hwnd, &paths, cut)?;
            let what = plural(paths.len(), "item", "itens");
            Ok(Outcome::Info(format!("{what} {} — cole no Explorer", if cut { "recortado(s)" } else { "copiado(s)" })))
        }
        Action::CopyText(kind) => {
            let text: Vec<String> = rows
                .iter()
                .map(|r| match kind {
                    TextKind::FullPath => r.full_path(),
                    TextKind::Name => r.name.clone(),
                    TextKind::Folder => r.path.clone(),
                })
                .collect();
            let info = if text.len() == 1 {
                format!("Copiado: {}", text[0])
            } else if kind == TextKind::Name {
                format!("{} nomes copiados", text.len())
            } else {
                format!("{} caminhos copiados", text.len())
            };
            Ok(Outcome::Clipboard(text.join("\r\n"), info))
        }
        Action::Delete { permanent } => match shell::delete(&paths, permanent) {
            Ok(deleted) => {
                let info = if !deleted { String::new() } else if permanent { "Excluído".into() } else { "Movido para a Lixeira".into() };
                Ok(Outcome::Refresh(info))
            }
            // Em uso: a interface oferece a exclusão forçada só para o que ainda existe.
            Err(failure) if failure.locked => {
                let still_there = paths.into_iter().filter(|p| Path::new(p).exists()).collect();
                Ok(Outcome::Locked { paths: still_there, message: failure.message })
            }
            Err(failure) => Err(failure.message),
        },
        Action::Rename(name) => shell::rename(&first()?.full_path(), &name).map(|_| Outcome::Refresh("Renomeado".into())),
    })();
    result.unwrap_or_else(Outcome::Error)
}

/// Executa `action` numa thread; o resultado chega por `tx` e acorda a interface.
pub fn spawn(ctx: &egui::Context, tx: &Sender<Outcome>, source: RowSource, action: Action, hwnd: isize) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let mut svc = Service::default();
        let outcome = match source.gather(&mut svc) {
            Ok(rows) => run(action, rows, hwnd),
            Err(e) => Outcome::Error(e),
        };
        let _ = tx.send(outcome);
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gather_uses_loaded_rows_without_service() {
        let row = |n: &str| Row { name: n.into(), path: r"C:\".into(), size: 0, modified: 0, created: 0, attrs: 0, is_dir: false };
        let source = RowSource { params: None, indices: vec![5, 2], loaded: HashMap::from([(2, row("b")), (5, row("e"))]) };
        let rows = source.gather(&mut Service::default()).unwrap();
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["e", "b"]);
    }

    #[test]
    fn copy_text_joins_with_crlf() {
        let row = |n: &str| Row { name: n.into(), path: r"C:\p".into(), size: 0, modified: 0, created: 0, attrs: 0, is_dir: false };
        let Outcome::Clipboard(text, info) = run(Action::CopyText(TextKind::FullPath), vec![row("a"), row("b")], 0) else {
            panic!("esperava área de transferência");
        };
        assert_eq!(text, "C:\\p\\a\r\nC:\\p\\b");
        assert_eq!(info, "2 caminhos copiados");
    }
}
