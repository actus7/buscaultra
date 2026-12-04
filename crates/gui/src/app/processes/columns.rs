//! Colunas da aba Processos e o adaptador `TableSource` sobre as linhas do modelo.

use buscaultra_sys::process::{Process, ProcessKey};
use buscaultra_view::format;
use buscaultra_view::process_model::{Row, Sort, SortKey};
use eframe::egui::FontId;

use super::selection::Selection;
use crate::table::{simple_job, Cell, Column, Lead, TableSource};
use crate::theme::{self, Palette};

/// Recuo por nível da árvore (espaços; a fonte proporcional não tem tabulação).
const NAME_INDENT: &str = "   ";
const TEXT_SIZE: f32 = 12.5;

/// Coluna com a chave da tabela, o rótulo e o critério de ordenação.
struct Col {
    key: &'static str,
    title: &'static str,
    default: f32,
    numeric: bool,
    sort: SortKey,
}

/// Ordem da tabela. Larguras padrão em partes relativas.
const COLS: [Col; 7] = [
    Col { key: "name", title: "Nome", default: 34.0, numeric: false, sort: SortKey::Name },
    Col { key: "pid", title: "PID", default: 8.0, numeric: true, sort: SortKey::Pid },
    Col { key: "cpu", title: "CPU", default: 9.0, numeric: true, sort: SortKey::Cpu },
    Col { key: "memory", title: "Memória", default: 12.0, numeric: true, sort: SortKey::Memory },
    Col { key: "user", title: "Usuário", default: 19.0, numeric: false, sort: SortKey::User },
    Col { key: "threads", title: "Threads", default: 9.0, numeric: true, sort: SortKey::Threads },
    Col { key: "handles", title: "Identificadores", default: 13.0, numeric: true, sort: SortKey::Handles },
];

/// Colunas para o `TableConfig`.
pub fn columns() -> Vec<Column> {
    COLS.iter().map(|c| Column { key: c.key, title: c.title, default: c.default, numeric: c.numeric }).collect()
}

/// Coluna ordenada e sentido, para o cabeçalho.
pub fn sort_column(sort: Sort) -> Option<(&'static str, bool)> {
    COLS.iter().find(|c| c.sort == sort.key).map(|c| (c.key, sort.descending))
}

/// Clicar numa coluna: a mesma inverte; outra começa pelo sentido natural
/// (numérica decrescente, texto crescente).
pub fn next_sort(current: Sort, column: &str) -> Option<Sort> {
    let col = COLS.iter().find(|c| c.key == column)?;
    if current.key == col.sort {
        return Some(Sort { key: col.sort, descending: !current.descending });
    }
    Some(Sort { key: col.sort, descending: col.numeric })
}

/// Porcentagem com vírgula decimal: `3,2%` abaixo de 10, `42%` acima.
pub fn percent(value: f32) -> String {
    if value < 10.0 {
        format!("{value:.1}%").replace('.', ",")
    } else {
        format!("{value:.0}%")
    }
}

/// Texto de uma célula, sem cor. O cabeçalho de grupo leva título e contagem na coluna de nome.
pub fn text(row: &Row, procs: &[Process], key: &str) -> String {
    match row {
        Row::Header { title, count, cpu_percent, memory_bytes } => match key {
            "name" => format!("{title} ({})", format::count(*count)),
            "cpu" => percent(*cpu_percent),
            "memory" => format::size(*memory_bytes),
            _ => String::new(),
        },
        Row::Process { index, depth, .. } => match procs.get(*index) {
            Some(p) => process_text(p, *depth, key),
            None => String::new(),
        },
    }
}

fn process_text(p: &Process, depth: u8, key: &str) -> String {
    match key {
        "name" => format!("{}{}", NAME_INDENT.repeat(usize::from(depth)), p.name),
        "pid" => p.key.pid.to_string(),
        "cpu" => percent(p.cpu_percent),
        "memory" => format::size(p.working_set_bytes),
        "user" => p.user.as_deref().unwrap_or("—").to_owned(),
        "threads" => p.threads.to_string(),
        "handles" => p.handles.to_string(),
        _ => String::new(),
    }
}

/// Seta da árvore na coluna de nome (aberta ou recolhida), só em processos com filhos.
fn lead_for(key: &str, row: &Row, p: &Palette) -> Option<Lead> {
    match row {
        Row::Process { has_children: true, expanded, .. } if key == "name" => {
            let glyph = if *expanded { theme::icon::CHEVRON } else { theme::icon::CHEVRON_RIGHT };
            Some(Lead::Glyph(glyph, p.text3))
        }
        _ => None,
    }
}

/// Tudo o que a tabela precisa para desenhar um quadro. Emprestado do estado da aba.
pub struct ProcRows<'a> {
    pub rows: &'a [Row],
    pub procs: &'a [Process],
    /// Chave de cada linha (`None` no cabeçalho de grupo).
    pub order: &'a [Option<ProcessKey>],
    pub selection: &'a Selection,
}

impl TableSource for ProcRows<'_> {
    fn total(&self) -> usize {
        self.rows.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.order.get(row).copied().flatten().is_some_and(|k| self.selection.contains(k))
    }

    fn cursor(&self) -> Option<usize> {
        let cur = self.selection.cursor()?;
        self.order.iter().position(|k| *k == Some(cur))
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let r = self.rows.get(row)?;
        let is_header = matches!(r, Row::Header { .. });
        let color = if is_header { p.text2 } else { p.text };
        let font = if is_header && key == "name" { theme::semibold(TEXT_SIZE) } else { FontId::proportional(TEXT_SIZE) };
        let right = COLS.iter().find(|c| c.key == key).is_some_and(|c| c.numeric);
        Some(Cell { job: simple_job(&text(r, self.procs, key), font, color), right, lead: lead_for(key, r, p) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn proc(pid: u32, name: &str, cpu: f32) -> Process {
        Process {
            key: ProcessKey { pid, birth: 1 },
            parent_pid: 0,
            name: Arc::from(name),
            session_id: 1,
            user: Some(Arc::from("PC\\alex")),
            system: false,
            has_window: false,
            cpu_percent: cpu,
            cpu_time_ms: 0,
            private_bytes: 0,
            working_set_bytes: 1536,
            threads: 4,
            handles: 90,
        }
    }

    #[test]
    fn percent_uses_comma_and_one_decimal_only_when_small() {
        assert_eq!(percent(3.25), "3,2%");
        assert_eq!(percent(42.4), "42%");
    }

    #[test]
    fn clicking_same_column_flips_and_new_numeric_column_starts_descending() {
        let asc = Sort { key: SortKey::Name, descending: false };
        assert_eq!(next_sort(asc, "name"), Some(Sort { key: SortKey::Name, descending: true }));
        assert_eq!(next_sort(asc, "cpu"), Some(Sort { key: SortKey::Cpu, descending: true }));
        assert_eq!(next_sort(asc, "user"), Some(Sort { key: SortKey::User, descending: false }));
        assert_eq!(next_sort(asc, "nope"), None);
    }

    #[test]
    fn process_row_text_indents_by_depth_and_formats_values() {
        let procs = [proc(7, "svchost.exe", 1.5)];
        let row = Row::Process { index: 0, depth: 2, has_children: false, expanded: false };
        assert_eq!(text(&row, &procs, "name"), format!("{}svchost.exe", NAME_INDENT.repeat(2)));
        assert_eq!(text(&row, &procs, "user"), "PC\\alex");
        assert_eq!(text(&row, &procs, "memory"), "1,5 KB");
        assert_eq!(text(&row, &procs, "cpu"), "1,5%");
    }

    #[test]
    fn header_row_shows_count_and_totals() {
        let row = Row::Header { title: "Aplicativos".into(), count: 1200, cpu_percent: 12.0, memory_bytes: 1536 };
        assert_eq!(text(&row, &[], "name"), "Aplicativos (1.200)");
        assert_eq!(text(&row, &[], "cpu"), "12%");
        assert_eq!(text(&row, &[], "pid"), "");
    }

    #[test]
    fn selected_and_cursor_follow_keys_not_indexes() {
        let a = ProcessKey { pid: 5, birth: 1 };
        let b = ProcessKey { pid: 9, birth: 1 };
        let order = [None, Some(a), Some(b)];
        let mut sel = Selection::default();
        sel.only(b);
        let procs = [proc(5, "a", 0.0), proc(9, "b", 0.0)];
        let rows = [
            Row::Header { title: "t".into(), count: 2, cpu_percent: 0.0, memory_bytes: 0 },
            Row::Process { index: 0, depth: 0, has_children: false, expanded: false },
            Row::Process { index: 1, depth: 0, has_children: false, expanded: false },
        ];
        let src = ProcRows { rows: &rows, procs: &procs, order: &order, selection: &sel };
        assert!(!src.selected(0));
        assert!(!src.selected(1));
        assert!(src.selected(2));
        assert_eq!(src.cursor(), Some(2));
    }
}
