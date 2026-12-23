//! Visões planas: lista, Apps (por categoria) e Usuários. Cada seção tem cabeçalho com totais.

use buscaultra_sys::process::{Category, Process};

use super::collation::natural_cmp;
use super::order::sort_indices;
use super::{Row, SortKey};
use crate::sort::SortSpec;

const NO_USER: &str = "Sem usuário";
const APP_SECTIONS: [(Category, &str); 3] = [
    (Category::App, "Aplicativos"),
    (Category::Background, "Processos em segundo plano"),
    (Category::Windows, "Processos do Windows"),
];

fn shown_indices(shown: &[bool]) -> Vec<usize> {
    shown
        .iter()
        .enumerate()
        .filter_map(|(i, &s)| s.then_some(i))
        .collect()
}

fn leaf(index: usize) -> Row {
    Row::Process {
        index,
        depth: 0,
        has_children: false,
        expanded: false,
    }
}

fn header(procs: &[Process], title: &str, members: &[usize]) -> Row {
    Row::Header {
        title: title.to_owned(),
        count: members.len(),
        cpu_percent: members.iter().map(|&i| procs[i].cpu_percent).sum(),
        memory_bytes: members.iter().map(|&i| procs[i].private_bytes).sum(),
    }
}

/// Cabeçalho + linhas da seção, ordenadas. Seção vazia não gera nada.
fn push_section(
    out: &mut Vec<Row>,
    procs: &[Process],
    title: &str,
    mut part: Vec<usize>,
    sort: &SortSpec<SortKey>,
) {
    if part.is_empty() {
        return;
    }
    out.push(header(procs, title, &part));
    sort_indices(procs, &mut part, sort);
    out.extend(part.into_iter().map(leaf));
}

/// Lista simples, sem cabeçalhos.
pub(super) fn list(procs: &[Process], shown: &[bool], sort: &SortSpec<SortKey>) -> Vec<Row> {
    let mut idx = shown_indices(shown);
    sort_indices(procs, &mut idx, sort);
    idx.into_iter().map(leaf).collect()
}

/// Apps / Segundo plano / Windows, nesta ordem.
pub(super) fn apps(procs: &[Process], shown: &[bool], sort: &SortSpec<SortKey>) -> Vec<Row> {
    let all = shown_indices(shown);
    let mut out = Vec::new();
    for (category, title) in APP_SECTIONS {
        let part = all
            .iter()
            .copied()
            .filter(|&i| procs[i].category() == category)
            .collect();
        push_section(&mut out, procs, title, part, sort);
    }
    out
}

/// Um cabeçalho por usuário, em ordem natural de nome.
pub(super) fn users(procs: &[Process], shown: &[bool], sort: &SortSpec<SortKey>) -> Vec<Row> {
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for i in shown_indices(shown) {
        let name = procs[i].user.as_deref().unwrap_or(NO_USER);
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, members)) => members.push(i),
            None => groups.push((name, vec![i])),
        }
    }
    groups.sort_by(|(a, _), (b, _)| natural_cmp(a, b));
    let mut out = Vec::new();
    for (name, part) in groups {
        push_section(&mut out, procs, name, part, sort);
    }
    out
}
