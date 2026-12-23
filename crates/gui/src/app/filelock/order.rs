//! Ordem das linhas de "Quem está usando": as colunas ordenadas sobre os processos do relatório.

use std::cmp::Ordering;
use std::sync::Arc;

use buscaultra_core::search::natural_cmp;
use buscaultra_sys::filelock::Holder;
use buscaultra_view::sort::SortSpec;

use super::display_name;

pub(super) fn path_text(holder: &Holder) -> String {
    holder
        .image_path
        .as_ref()
        .map_or("—".to_owned(), |p| p.display().to_string())
}

/// Índices de `holders` na ordem de `sort` (vazia = ordem do relatório).
pub(super) fn holder_order(holders: &[Holder], sort: &SortSpec<&'static str>) -> Arc<[usize]> {
    let mut order: Vec<usize> = (0..holders.len()).collect();
    if !sort.is_empty() {
        order.sort_by(|&a, &b| sort.compare(&holders[a], &holders[b], compare));
    }
    order.into()
}

/// Ordem crescente de uma coluna: PID numérico; nome e caminho em ordem natural e sem caixa.
fn compare(key: &str, a: &Holder, b: &Holder) -> Ordering {
    match key {
        "pid" => a.pid.cmp(&b.pid),
        "path" => natural_cmp(&path_text(a).to_lowercase(), &path_text(b).to_lowercase()),
        _ => natural_cmp(&display_name(a).to_lowercase(), &display_name(b).to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use buscaultra_sys::filelock::Detection;

    use super::*;

    fn holder(name: &str) -> Holder {
        Holder {
            pid: 42,
            birth: 1,
            name: name.into(),
            image_path: None,
            via: Detection::RestartManager,
        }
    }

    #[test]
    fn names_sort_naturally_and_ignore_case() {
        let holders = [holder("app10.exe"), holder("App2.exe")];
        let mut sort = SortSpec::default();
        sort.cycle("name");
        assert_eq!(&*holder_order(&holders, &sort), &[1, 0]);
        sort.cycle("name");
        assert_eq!(&*holder_order(&holders, &sort), &[0, 1]);
    }
}
