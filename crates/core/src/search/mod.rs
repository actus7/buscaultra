//! Execução de buscas: compila a árvore da consulta, filtra todas as entradas em
//! paralelo (rayon), aplica conteúdo/duplicados e ordena.
//!
//! Divisão: `matcher` (compila e avalia a consulta), `exec` (percorre o índice),
//! `sort` (ordenação e ordem natural), `rows` (linhas da interface) e `content`
//! (leitura de arquivos para o filtro de conteúdo).

mod content;
mod exec;
mod matcher;
mod rows;
mod sort;
#[cfg(test)]
mod tests;

pub use content::{content_filter_plain, content_readable, file_contains};
pub use exec::{execute, execute_with_filter, hidden};
pub use rows::rows;
pub use sort::{natural_cmp, prefix_key, sort_by_name};

use serde::{Deserialize, Serialize};

use crate::index::Volume;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    #[default]
    Name,
    Path,
    Size,
    Extension,
    Modified,
    Created,
}

/// Chaves de ordenação aceitas numa busca; as extras são ignoradas.
pub const MAX_SORT_KEYS: usize = 4;

/// Resultado: `(id do volume << 32) | índice da entrada`.
pub type ResultId = u64;

#[inline]
fn pack(vol: u32, idx: u32) -> ResultId {
    ((vol as u64) << 32) | idx as u64
}
#[inline]
pub fn unpack(id: ResultId) -> (u32, u32) {
    ((id >> 32) as u32, id as u32)
}

/// Linha enviada para a interface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Row {
    pub name: String,
    /// Pasta que contém o item (`C:\` para itens na raiz).
    pub path: String,
    pub size: u64,
    /// ms Unix (0 = desconhecido)
    pub modified: i64,
    pub created: i64,
    pub attrs: u32,
    pub is_dir: bool,
}

impl Row {
    pub fn full_path(&self) -> String {
        join_path(&self.path, &self.name)
    }
}

pub fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

/// Termo de busca por conteúdo.
#[derive(Debug, Clone)]
pub struct ContentTerm {
    pub text: String,
    pub case: bool,
}

/// O que o índice de conteúdo sabe sobre um arquivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// Indexado e pode conter os termos: precisa ser lido.
    Candidate,
    /// Indexado e com certeza não contém os termos.
    Rejected,
    /// Fora do índice (não elegível ou pendente).
    Uncovered,
}

pub type Pruner<'a> = Box<dyn Fn(&Volume, u32) -> Coverage + Sync + 'a>;

/// Índice de conteúdo consultado pela busca antes de ler arquivos.
pub trait ContentHint: Send + Sync {
    /// `None` quando o índice não restringe estes termos (curtos demais, desligado...).
    fn pruner(&self, terms: &[ContentTerm]) -> Option<Pruner<'_>>;
    /// Arquivos de `vol` que a busca vai conferir no disco: o índice pode adiantá-los.
    fn prioritize(&self, _vol: &Volume, _items: &[u32]) {}
}

type ContentFilter<'a> =
    dyn Fn(&[ContentTerm], Vec<(ResultId, String)>) -> Vec<(ResultId, String)> + Sync + 'a;

/// Saída de uma busca (antes da paginação).
pub struct Outcome {
    pub generation: u64,
    pub ids: Vec<ResultId>,
    pub highlights: Vec<String>,
    pub elapsed_ms: f64,
}
