//! Linhas da tabela de inicialização: colunas, rótulos em pt-BR e filtro.

use std::cmp::Ordering;
use std::path::Path;
use std::sync::Arc;

use buscaultra_core::search::natural_cmp;
use buscaultra_sys::startup::{StartupEntry, StartupSource};
use buscaultra_view::sort::SortSpec;
use eframe::egui::FontId;

use crate::table::{fit_columns, Cell, Column, TableSource, simple_job};
use crate::theme::Palette;

const TEXT_SIZE: f32 = 13.0;

/// Colunas da tabela. `min_w` e `prio` (0 some primeiro) decidem o que cabe em `visible_cols`.
fn all_cols() -> Vec<Column> {
    vec![
        Column { key: "name", title: "Nome", default: 240.0, numeric: false, min_w: 180.0, prio: u8::MAX },
        Column { key: "source", title: "Origem", default: 200.0, numeric: false, min_w: 96.0, prio: 3 },
        Column { key: "state", title: "Estado", default: 110.0, numeric: false, min_w: 150.0, prio: 2 },
        Column { key: "command", title: "Comando", default: 460.0, numeric: false, min_w: 200.0, prio: 1 },
    ]
}

/// Colunas que cabem na largura disponível, na ordem original.
pub(super) fn visible_cols(avail_w: f32) -> Vec<Column> {
    fit_columns(all_cols(), avail_w)
}

/// Nome exibido: sem extensão na pasta, último trecho na tarefa, o próprio valor no registro.
pub(super) fn display_name(entry: &StartupEntry) -> String {
    match entry.source {
        StartupSource::StartupFolder { .. } => Path::new(&entry.name).file_stem().map_or_else(
            || entry.name.clone(),
            |stem| stem.to_string_lossy().into_owned(),
        ),
        StartupSource::ScheduledTask => entry
            .name
            .rsplit('\\')
            .next()
            .unwrap_or(&entry.name)
            .to_owned(),
        _ => entry.name.clone(),
    }
}

pub(super) fn source_label(source: StartupSource) -> &'static str {
    match source {
        StartupSource::Registry {
            machine: false,
            once: false,
            ..
        } => "Registro do usuário",
        StartupSource::Registry {
            machine: true,
            once: false,
            ..
        } => "Registro (todos os usuários)",
        StartupSource::Registry {
            machine: false,
            once: true,
            ..
        } => "RunOnce do usuário",
        StartupSource::Registry {
            machine: true,
            once: true,
            ..
        } => "RunOnce (todos os usuários)",
        StartupSource::StartupFolder { all_users: false } => "Pasta do usuário",
        StartupSource::StartupFolder { all_users: true } => "Pasta (todos os usuários)",
        StartupSource::ScheduledTask => "Tarefa agendada",
        StartupSource::MsixTask => "Aplicativo da Store",
    }
}

/// Rótulo curto da origem para a célula (o completo vai no tooltip).
pub(super) fn short_source_label(source: StartupSource) -> &'static str {
    match source {
        StartupSource::Registry { machine: false, .. }
        | StartupSource::StartupFolder { all_users: false } => "Usuário",
        StartupSource::Registry { machine: true, .. }
        | StartupSource::StartupFolder { all_users: true } => "Todos os usuários",
        StartupSource::ScheduledTask => "Tarefa",
        StartupSource::MsixTask => "Store",
    }
}

/// Total, habilitados e desabilitados: um passe por snapshot, usado no cabeçalho.
pub(super) fn counts(entries: &[StartupEntry]) -> (usize, usize, usize) {
    let enabled = entries.iter().filter(|entry| entry.enabled).count();
    (entries.len(), enabled, entries.len() - enabled)
}

/// Habilitar e desabilitar não se aplica a RunOnce (roda uma vez) nem a pacotes MSIX.
pub(super) fn can_toggle(source: StartupSource) -> bool {
    !matches!(
        source,
        StartupSource::Registry { once: true, .. } | StartupSource::MsixTask
    )
}

/// Ordem exibida (índices de `entries`), com o filtro e as colunas que a produziram.
pub(super) struct Order {
    filter: String,
    sort: SortSpec<&'static str>,
    rows: Arc<[usize]>,
}

/// Índices da ordem exibida, refeitos só quando filtro ou colunas mudam (a coleta zera `slot`).
pub(super) fn cached_order(
    slot: &mut Option<Order>,
    entries: &[StartupEntry],
    filter: &str,
    sort: &SortSpec<&'static str>,
) -> Arc<[usize]> {
    if let Some(cached) = slot.as_ref().filter(|c| c.filter == filter && c.sort == *sort) {
        return Arc::clone(&cached.rows);
    }
    let rows: Arc<[usize]> = order(entries, filter, sort).into();
    *slot = Some(Order { filter: filter.to_owned(), sort: sort.clone(), rows: Arc::clone(&rows) });
    rows
}

/// Índices de `entries` que casam com o filtro (nome, origem ou comando), sem diferenciar
/// maiúsculas, ordenados pelas colunas de `sort` (vazia = ordem da coleta).
pub(super) fn order(entries: &[StartupEntry], filter: &str, sort: &SortSpec<&'static str>) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    let mut rows: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            needle.is_empty()
                || [
                    display_name(entry),
                    source_label(entry.source).to_owned(),
                    entry.command.clone(),
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&needle))
        })
        .map(|(index, _)| index)
        .collect();
    if !sort.is_empty() {
        rows.sort_by(|&a, &b| sort.compare(&entries[a], &entries[b], compare));
    }
    rows
}

/// Ordem crescente de uma coluna: texto em ordem natural e sem caixa; habilitados primeiro.
fn compare(key: &str, a: &StartupEntry, b: &StartupEntry) -> Ordering {
    match key {
        "state" => b.enabled.cmp(&a.enabled),
        _ => natural_cmp(&sort_text(a, key).to_lowercase(), &sort_text(b, key).to_lowercase()),
    }
}

fn sort_text(entry: &StartupEntry, key: &str) -> String {
    match key {
        "source" => source_label(entry.source).to_owned(),
        "command" => entry.command.clone(),
        _ => display_name(entry),
    }
}

/// Seleção depois de um clique na linha `row` (posição em `order`). Ctrl alterna a linha, Shift
/// seleciona do âncora até ela, sem modificador fica só ela. Devolve índices de `entries`, em ordem.
pub(super) fn click_selection(
    selected: &[usize],
    anchor: Option<usize>,
    order: &[usize],
    row: usize,
    ctrl: bool,
    shift: bool,
) -> Vec<usize> {
    let Some(&hit) = order.get(row) else {
        return selected.to_vec();
    };
    let mut out: Vec<usize> = if shift {
        let from = anchor.and_then(|a| order.iter().position(|&i| i == a)).unwrap_or(row);
        let (lo, hi) = (from.min(row), from.max(row));
        order[lo..=hi].to_vec()
    } else if ctrl {
        let mut kept: Vec<usize> = selected.iter().copied().filter(|&i| i != hit).collect();
        if !selected.contains(&hit) {
            kept.push(hit);
        }
        kept
    } else {
        vec![hit]
    };
    out.sort_unstable();
    out.dedup();
    out
}

/// Fonte de linhas para a tabela genérica: `order` aponta para `entries`.
pub(super) struct StartupRows<'a> {
    pub entries: &'a [StartupEntry],
    pub order: &'a [usize],
    pub selected: &'a [usize],
}

impl StartupRows<'_> {
    fn entry(&self, row: usize) -> Option<&StartupEntry> {
        self.entries.get(*self.order.get(row)?)
    }
}

impl TableSource for StartupRows<'_> {
    fn total(&self) -> usize {
        self.order.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.order
            .get(row)
            .is_some_and(|index| self.selected.contains(index))
    }

    fn cursor(&self) -> Option<usize> {
        self.order
            .iter()
            .position(|index| self.selected.contains(index))
    }

    /// Texto completo de origem e comando, quando a célula está abreviada ou cortada.
    fn tooltip(&self, row: usize, key: &str) -> Option<String> {
        let entry = self.entry(row)?;
        match key {
            "source" => Some(source_label(entry.source).to_owned()),
            "command" => Some(entry.command.clone()),
            _ => None,
        }
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let entry = self.entry(row)?;
        let (text, color) = match key {
            "name" => (display_name(entry), p.text),
            "source" => (short_source_label(entry.source).to_owned(), p.text2),
            "state" if entry.enabled => ("Habilitado".to_owned(), p.ok),
            "state" => ("Desabilitado".to_owned(), p.text3),
            _ => (entry.command.clone(), p.text2),
        };
        Some(Cell {
            job: simple_job(&text, FontId::proportional(TEXT_SIZE), color),
            right: false,
            lead: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn item(name: &str, command: &str, source: StartupSource) -> StartupEntry {
        StartupEntry {
            name: name.into(),
            command: command.into(),
            source,
            enabled: true,
        }
    }

    #[test]
    fn filter_matches_name_source_or_command_ignoring_case() {
        let run = StartupSource::Registry {
            machine: false,
            once: false,
            wow64: false,
        };
        let entries = [
            item("Discord", r"C:\Discord\Update.exe", run),
            item("Outro", r"C:\x\y.exe", run),
        ];
        assert_eq!(order(&entries, "DISCORD", &SortSpec::default()), vec![0]);
        assert_eq!(order(&entries, "x\\y", &SortSpec::default()), vec![1]);
        assert_eq!(order(&entries, "registro", &SortSpec::default()), vec![0, 1]);
        assert_eq!(order(&entries, "  ", &SortSpec::default()), vec![0, 1]);
    }

    #[test]
    fn ctrl_click_toggles_and_shift_click_selects_the_range() {
        let order = [4, 7, 9, 2];
        assert_eq!(click_selection(&[], None, &order, 1, false, false), vec![7]);
        assert_eq!(click_selection(&[7], Some(7), &order, 2, true, false), vec![7, 9]);
        assert_eq!(click_selection(&[7, 9], Some(7), &order, 1, true, false), vec![9]);
        assert_eq!(click_selection(&[7], Some(7), &order, 3, false, true), vec![2, 7, 9]);
    }

    #[test]
    fn folder_name_drops_the_extension_and_task_name_keeps_the_last_segment() {
        let folder = item(
            "Atalho.lnk",
            "",
            StartupSource::StartupFolder { all_users: false },
        );
        assert_eq!(display_name(&folder), "Atalho");
        let task = item(r"\Meu\Backup", "", StartupSource::ScheduledTask);
        assert_eq!(display_name(&task), "Backup");
    }

    #[test]
    fn run_once_and_msix_cannot_be_toggled() {
        assert!(!can_toggle(StartupSource::Registry {
            machine: false,
            once: true,
            wow64: false
        }));
        assert!(!can_toggle(StartupSource::MsixTask));
        assert!(can_toggle(StartupSource::ScheduledTask));
    }

    #[test]
    fn counts_split_enabled_and_disabled_in_one_pass() {
        let run = StartupSource::StartupFolder { all_users: false };
        let mut off = item("Off", "", run);
        off.enabled = false;
        assert_eq!(counts(&[item("On", "", run), off]), (2, 1, 1));
        assert_eq!(counts(&[]), (0, 0, 0));
    }

    #[test]
    fn short_origin_keeps_only_scope_and_full_label_stays_for_tooltip() {
        let all = StartupSource::Registry {
            machine: true,
            once: false,
            wow64: false,
        };
        assert_eq!(short_source_label(all), "Todos os usuários");
        assert_eq!(source_label(all), "Registro (todos os usuários)");
        assert_eq!(short_source_label(StartupSource::ScheduledTask), "Tarefa");
    }

    #[test]
    fn narrow_width_keeps_name_and_state_and_wide_keeps_all_columns() {
        let titles = |w: f32| visible_cols(w).iter().map(|c| c.key).collect::<Vec<_>>();
        assert_eq!(titles(560.0), vec!["name", "source", "state"]);
        assert_eq!(titles(1180.0), vec!["name", "source", "state", "command"]);
    }

    #[test]
    fn enabled_sorts_first_and_name_breaks_the_tie() {
        let run = StartupSource::StartupFolder { all_users: false };
        let mut off = item("Alfa", "", run);
        off.enabled = false;
        let entries = [off, item("Beta", "", run), item("alfa", "", run)];
        let mut sort = SortSpec::default();
        sort.cycle("state");
        sort.cycle("name");
        assert_eq!(order(&entries, "", &sort), vec![2, 1, 0]);
    }

    #[test]
    fn cached_order_is_rebuilt_only_when_filter_or_sort_change() {
        let run = StartupSource::StartupFolder { all_users: false };
        let entries = [item("b", "", run), item("a", "", run)];
        let mut slot = None;
        let mut sort = SortSpec::default();
        let first = cached_order(&mut slot, &entries, "", &sort);
        assert!(Arc::ptr_eq(&first, &cached_order(&mut slot, &entries, "", &sort)));
        sort.cycle("name");
        assert_eq!(&*cached_order(&mut slot, &entries, "", &sort), &[1, 0]);
    }
}
