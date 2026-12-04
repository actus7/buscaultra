//! Colunas da aba Processos e o adaptador `TableSource` sobre as linhas do modelo.

use std::collections::HashMap;

use buscaultra_sys::process::{Process, ProcessKey};
use buscaultra_view::format;
use buscaultra_view::process_model::columns_io::{disk_text, gpu_text, net_text};
use buscaultra_view::process_model::{heat, Row, Sort, SortKey};
use eframe::egui::{Color32, FontId, TextureId};

use super::selection::Selection;
use crate::table::{fit_columns, simple_job, Cell, Column, Lead, TableSource};
use crate::theme::{self, Palette};

/// Recuo por nível da árvore (espaços; a fonte proporcional não tem tabulação).
const NAME_INDENT: &str = "   ";
const TEXT_SIZE: f32 = 12.5;
/// Uso de CPU (em % da máquina) que já aquece a célula por inteiro.
const CPU_HEAT_SCALE: f32 = 100.0;

/// Coluna com a chave da tabela, o rótulo, o critério de ordenação e o que cabe na largura
/// (`min_w` em pixels; `prio` 0 some primeiro).
struct Col {
    key: &'static str,
    title: &'static str,
    default: f32,
    numeric: bool,
    sort: SortKey,
    min_w: f32,
    prio: u8,
}

/// Ordem da tabela. Larguras padrão em partes relativas.
const COLS: [Col; 10] = [
    Col { key: "name", title: "Nome", default: 34.0, numeric: false, sort: SortKey::Name, min_w: 180.0, prio: u8::MAX },
    Col { key: "pid", title: "PID", default: 8.0, numeric: true, sort: SortKey::Pid, min_w: 52.0, prio: 2 },
    Col { key: "cpu", title: "CPU", default: 9.0, numeric: true, sort: SortKey::Cpu, min_w: 64.0, prio: 6 },
    Col { key: "memory", title: "Memória", default: 12.0, numeric: true, sort: SortKey::Memory, min_w: 84.0, prio: 7 },
    Col { key: "user", title: "Usuário", default: 19.0, numeric: false, sort: SortKey::User, min_w: 110.0, prio: 3 },
    Col { key: "threads", title: "Threads", default: 9.0, numeric: true, sort: SortKey::Threads, min_w: 64.0, prio: 1 },
    Col { key: "handles", title: "Identificadores", default: 13.0, numeric: true, sort: SortKey::Handles, min_w: 96.0, prio: 1 },
    Col { key: "disk", title: "Disco", default: 10.0, numeric: true, sort: SortKey::Disk, min_w: 84.0, prio: 2 },
    Col { key: "net", title: "Rede", default: 10.0, numeric: true, sort: SortKey::Net, min_w: 84.0, prio: 2 },
    Col { key: "gpu", title: "GPU", default: 8.0, numeric: true, sort: SortKey::Gpu, min_w: 64.0, prio: 1 },
];

/// Colunas que cabem em `avail_w` (largura da tabela), na ordem de `COLS`.
/// `f32::INFINITY` devolve todas (exportação).
pub fn columns(avail_w: f32) -> Vec<Column> {
    let all = COLS
        .iter()
        .map(|c| Column { key: c.key, title: c.title, default: c.default, numeric: c.numeric, min_w: c.min_w, prio: c.prio })
        .collect();
    fit_columns(all, avail_w)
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
/// `labels` traz o nome amigável dos processos já consultados (sem entrada = nome do exe).
pub fn text(row: &Row, procs: &[Process], labels: &HashMap<ProcessKey, String>, key: &str) -> String {
    match row {
        Row::Header { title, count, cpu_percent, memory_bytes } => match key {
            "name" => format!("{title} ({})", format::count(*count)),
            "cpu" => percent(*cpu_percent),
            "memory" => format::size(*memory_bytes),
            _ => String::new(),
        },
        Row::Process { index, depth, .. } => match procs.get(*index) {
            Some(p) => process_text(p, *depth, labels, key),
            None => String::new(),
        },
    }
}

fn process_text(p: &Process, depth: u8, labels: &HashMap<ProcessKey, String>, key: &str) -> String {
    match key {
        "name" => {
            let name = labels.get(&p.key).map_or(p.name.as_ref(), String::as_str);
            format!("{}{name}", NAME_INDENT.repeat(usize::from(depth)))
        }
        "pid" => p.key.pid.to_string(),
        "cpu" => percent(p.cpu_percent),
        "memory" => format::size(p.working_set_bytes),
        "user" => p.user.as_deref().unwrap_or("—").to_owned(),
        "threads" => p.threads.to_string(),
        "handles" => p.handles.to_string(),
        "disk" => disk_text(p),
        "net" => net_text(p),
        "gpu" => gpu_text(p),
        _ => String::new(),
    }
}

/// Cor da célula com calor: do texto normal até o de aviso, pela intensidade de 0 a 1.
pub fn heat_color(base: Color32, hot: Color32, intensity: f32) -> Color32 {
    base.lerp_to_gamma(hot, intensity)
}

/// Seta da árvore ou ícone do processo na coluna de nome.
fn lead_for(key: &str, row: &Row, p: &Palette, icon: Option<TextureId>) -> Option<Lead> {
    if key != "name" {
        return None;
    }
    match row {
        Row::Process { has_children, expanded, .. } => {
            let chevron = has_children.then(|| {
                let glyph = if *expanded { theme::icon::CHEVRON } else { theme::icon::CHEVRON_RIGHT };
                (glyph, p.text3)
            });
            Some(Lead::Tree { chevron, icon: icon.map(|id| (id, p.text2)) })
        }
        Row::Header { .. } => None,
    }
}

/// Tudo o que a tabela precisa para desenhar um quadro. Emprestado do estado da aba.
pub struct ProcRows<'a> {
    pub rows: &'a [Row],
    pub procs: &'a [Process],
    /// Chave de cada linha (`None` no cabeçalho de grupo).
    pub order: &'a [Option<ProcessKey>],
    pub selection: &'a Selection,
    pub labels: &'a HashMap<ProcessKey, String>,
    /// Ícone de cada processo, se já carregado.
    pub icon: &'a dyn Fn(ProcessKey) -> Option<TextureId>,
    /// Maior conjunto de trabalho visível: escala do calor da coluna Memória.
    pub peak_memory: u64,
    /// Motivo de a coluna Rede estar sem dado (vai ao tooltip das células `—`).
    pub net_tip: &'a str,
}

impl ProcRows<'_> {
    /// Intensidade do calor da célula `key` na linha, 0 quando a coluna não aquece.
    fn heat_of(&self, row: &Row, key: &str) -> f32 {
        let Row::Process { index, .. } = row else { return 0.0 };
        let Some(p) = self.procs.get(*index) else { return 0.0 };
        match key {
            "cpu" => heat(p.cpu_percent, CPU_HEAT_SCALE),
            "memory" => heat(p.working_set_bytes as f32, self.peak_memory as f32),
            _ => 0.0,
        }
    }

    fn icon_of(&self, row: &Row) -> Option<TextureId> {
        let Row::Process { index, .. } = row else { return None };
        self.procs.get(*index).and_then(|p| (self.icon)(p.key))
    }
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

    fn tooltip(&self, row: usize, key: &str) -> Option<String> {
        let Row::Process { index, .. } = self.rows.get(row)? else { return None };
        let p = self.procs.get(*index)?;
        (key == "net" && p.net_bytes_per_sec.is_none()).then(|| self.net_tip.to_owned())
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let r = self.rows.get(row)?;
        let is_header = matches!(r, Row::Header { .. });
        let heat = self.heat_of(r, key);
        let color = if is_header { p.text2 } else { heat_color(p.text, p.warn, heat) };
        let font = if is_header && key == "name" { theme::semibold(TEXT_SIZE) } else { FontId::proportional(TEXT_SIZE) };
        let right = COLS.iter().find(|c| c.key == key).is_some_and(|c| c.numeric);
        let text = text(r, self.procs, self.labels, key);
        Some(Cell { job: simple_job(&text, font, color), right, lead: lead_for(key, r, p, self.icon_of(r)) })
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
            disk_total_bytes: 0,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        }
    }

    fn no_labels() -> HashMap<ProcessKey, String> {
        HashMap::new()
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
        assert_eq!(text(&row, &procs, &no_labels(), "name"), format!("{}svchost.exe", NAME_INDENT.repeat(2)));
        assert_eq!(text(&row, &procs, &no_labels(), "user"), "PC\\alex");
        assert_eq!(text(&row, &procs, &no_labels(), "memory"), "1,5 KB");
        assert_eq!(text(&row, &procs, &no_labels(), "cpu"), "1,5%");
    }

    #[test]
    fn friendly_label_replaces_the_executable_name_when_known() {
        let procs = [proc(7, "svchost.exe", 0.0)];
        let labels = HashMap::from([(ProcessKey { pid: 7, birth: 1 }, "Host de Serviço".to_owned())]);
        let row = Row::Process { index: 0, depth: 0, has_children: false, expanded: false };
        assert_eq!(text(&row, &procs, &labels, "name"), "Host de Serviço");
    }

    #[test]
    fn header_row_shows_count_and_totals() {
        let row = Row::Header { title: "Aplicativos".into(), count: 1200, cpu_percent: 12.0, memory_bytes: 1536 };
        assert_eq!(text(&row, &[], &no_labels(), "name"), "Aplicativos (1.200)");
        assert_eq!(text(&row, &[], &no_labels(), "cpu"), "12%");
        assert_eq!(text(&row, &[], &no_labels(), "pid"), "");
    }

    #[test]
    fn heat_color_moves_from_base_toward_hot_and_keeps_base_at_zero() {
        let base = Color32::from_rgb(0, 0, 0);
        let hot = Color32::from_rgb(200, 100, 0);
        assert_eq!(heat_color(base, hot, 0.0), base);
        assert_eq!(heat_color(base, hot, 1.0), hot);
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
        let labels = no_labels();
        let no_icon = |_: ProcessKey| -> Option<TextureId> { None };
        let src = ProcRows { rows: &rows, procs: &procs, order: &order, selection: &sel, labels: &labels, icon: &no_icon, peak_memory: 0, net_tip: "" };
        assert!(!src.selected(0));
        assert!(!src.selected(1));
        assert!(src.selected(2));
        assert_eq!(src.cursor(), Some(2));
    }
}
