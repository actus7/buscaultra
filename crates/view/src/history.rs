//! Lógica pura da aba Histórico: janelas de tempo, quem pesou num intervalo e rótulos de hora.
//! Sem janela e sem disco. A série e os processos já vêm agregados de `buscaultra_sys::history::report`.

use std::cmp::Ordering;

use buscaultra_sys::history::{Bucket, Range, TopProcess};

use crate::sort::SortSpec;

pub const HOUR_SECS: i64 = 3_600;
const DAY_SECS: i64 = 86_400;
/// Janelas do seletor: rótulo e duração em segundos.
pub const WINDOWS: [(&str, i64); 6] = [
    ("1 h", HOUR_SECS),
    ("6 h", 6 * HOUR_SECS),
    ("24 h", 24 * HOUR_SECS),
    ("3 dias", 3 * DAY_SECS),
    ("7 dias", 7 * DAY_SECS),
    ("30 dias", 30 * DAY_SECS),
];
/// Limite do intervalo personalizado, em horas (30 dias).
pub const MAX_CUSTOM_HOURS: u32 = 720;
/// Processos listados por intervalo.
pub const TOP_LIMIT: usize = 20;

/// Intervalo que termina em `now_unix` e dura `span_secs`.
pub fn range_ending_at(now_unix: i64, span_secs: i64) -> Range {
    Range { from_unix: now_unix - span_secs, to_unix: now_unix }
}

/// Duração de `1h`, `24h` ou `7d` (argumento `--hist`); `None` se não for reconhecida.
pub fn parse_span(text: &str) -> Option<i64> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit())?;
    let (digits, unit) = text.split_at(split);
    let n: i64 = digits.parse().ok().filter(|n| *n > 0)?;
    match unit {
        "h" => Some(n * HOUR_SECS),
        "d" => Some(n * DAY_SECS),
        _ => None,
    }
}

/// Instante de início do bucket `index` de uma série de `count` buckets sobre `range`.
pub fn bucket_start(range: Range, count: usize, index: usize) -> i64 {
    let span = range.to_unix - range.from_unix;
    range.from_unix + span * index as i64 / count as i64
}

/// Maior máximo da série, nunca abaixo de `floor` (escala do gráfico).
pub fn scale_max(series: &[Option<Bucket>], floor: f32) -> f32 {
    series.iter().flatten().fold(floor, |top, b| top.max(b.max))
}

/// Rótulos do eixo de tempo (início, meio e "agora") no fuso dado. Janelas de mais de um dia mostram a data.
pub fn axis_labels_in(range: Range, tz: &jiff::tz::TimeZone) -> [String; 3] {
    let span = range.to_unix - range.from_unix;
    let fmt = if span > DAY_SECS { "%d/%m %H:%M" } else { "%H:%M" };
    let at = |secs: i64| {
        jiff::Timestamp::from_second(secs)
            .map(|t| t.to_zoned(tz.clone()).strftime(fmt).to_string())
            .unwrap_or_default()
    };
    [at(range.from_unix), at(range.from_unix + span / 2), "agora".to_string()]
}

/// Rótulos do eixo de tempo no fuso do sistema.
pub fn axis_labels(range: Range) -> [String; 3] {
    axis_labels_in(range, &jiff::tz::TimeZone::system())
}

/// Ordem da lista de processos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Cpu,
    Memory,
    Disk,
}

/// Processo agregado no intervalo: CPU e disco médios no tempo (ausência conta como zero),
/// memória máxima.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcUse {
    pub key: u64,
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub disk_bytes_per_sec: u64,
}

/// Quem pesou, ordenado por `sort` e cortado em `TOP_LIMIT`. `procs` já traz as médias do intervalo.
pub fn rank_top(procs: &[TopProcess], sort: Sort) -> Vec<ProcUse> {
    let mut rows: Vec<ProcUse> = procs
        .iter()
        .map(|p| ProcUse {
            key: p.key,
            pid: p.pid,
            name: p.name.clone(),
            cpu_percent: p.cpu_percent,
            memory_bytes: p.memory_bytes,
            disk_bytes_per_sec: p.disk_bytes_per_sec,
        })
        .collect();
    rows.sort_by(|a, b| column_cmp(sort, b, a));
    rows.truncate(TOP_LIMIT);
    rows
}

/// Ordena os processos pelas colunas escolhidas: a primeira manda, as seguintes só desempatam.
/// Sem coluna escolhida (estado Padrão), volta ao ranking: CPU decrescente.
pub fn order_by(procs: &mut [ProcUse], spec: &SortSpec<Sort>) {
    if spec.is_empty() {
        procs.sort_by(|a, b| column_cmp(Sort::Cpu, b, a));
    } else {
        procs.sort_by(|a, b| spec.compare(a, b, column_cmp));
    }
}

/// Ordem crescente de uma coluna de processo.
fn column_cmp(sort: Sort, a: &ProcUse, b: &ProcUse) -> Ordering {
    match sort {
        Sort::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
        Sort::Memory => a.memory_bytes.cmp(&b.memory_bytes),
        Sort::Disk => a.disk_bytes_per_sec.cmp(&b.disk_bytes_per_sec),
    }
}

/// Bucket sob a coordenada `x` de um gráfico que vai de `left` com `width` e tem `count` buckets
/// (o primeiro na borda esquerda, o último na direita, como em `charts::point_at`).
pub fn slot_at(left: f32, width: f32, x: f32, count: usize) -> usize {
    if count <= 1 || width <= 0.0 {
        return 0;
    }
    let t = ((x - left) / width).clamp(0.0, 1.0);
    (t * (count - 1) as f32).round() as usize
}

/// Bucket que contém o instante `unix_secs` na série de `count` buckets sobre `range`.
pub fn slot_of(range: Range, unix_secs: i64, count: usize) -> usize {
    let span = range.to_unix - range.from_unix;
    if count == 0 || span <= 0 {
        return 0;
    }
    let slot = (unix_secs - range.from_unix) * count as i64 / span;
    slot.clamp(0, count as i64 - 1) as usize
}

/// Segundos Unix → `"dd/mm HH:MM:SS"` no fuso local. Instante inválido vira vazio.
pub fn clock(unix_secs: i64) -> String {
    jiff::Timestamp::from_second(unix_secs)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%d/%m %H:%M:%S").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_shows_hours_for_a_day_or_less() {
        let range = Range { from_unix: 0, to_unix: DAY_SECS };
        let labels = axis_labels_in(range, &jiff::tz::TimeZone::UTC);
        assert_eq!(labels, ["00:00".to_string(), "12:00".to_string(), "agora".to_string()]);
    }

    #[test]
    fn axis_shows_dates_for_longer_windows() {
        let range = Range { from_unix: 0, to_unix: 3 * DAY_SECS };
        let labels = axis_labels_in(range, &jiff::tz::TimeZone::UTC);
        assert_eq!(labels[0], "01/01 00:00");
        assert_eq!(labels[1], "02/01 12:00");
    }

    fn proc_at(key: u64, cpu: f32, memory: u64) -> TopProcess {
        TopProcess {
            key,
            pid: key as u32,
            name: format!("app{key}.exe"),
            cpu_percent: cpu,
            memory_bytes: memory,
            disk_bytes_per_sec: 0,
        }
    }

    fn peak(max: f32) -> Option<Bucket> {
        Some(Bucket { start_unix: 0, avg: max, max, samples: 1 })
    }

    #[test]
    fn parses_the_hist_argument() {
        assert_eq!(parse_span("1h"), Some(HOUR_SECS));
        assert_eq!(parse_span("24h"), Some(24 * HOUR_SECS));
        assert_eq!(parse_span("7d"), Some(7 * DAY_SECS));
        assert_eq!(parse_span("0h"), None);
        assert_eq!(parse_span("5m"), None);
        assert_eq!(parse_span("h"), None);
        assert_eq!(parse_span(""), None);
    }

    #[test]
    fn scale_never_drops_below_the_floor() {
        let series = [peak(4.0), None];
        assert_eq!(scale_max(&series, 100.0), 100.0);
        assert_eq!(scale_max(&series, 1.0), 4.0);
    }

    #[test]
    fn processes_are_sorted_by_the_chosen_column() {
        let procs = [proc_at(1, 90.0, 10), proc_at(2, 5.0, 900)];
        assert_eq!(rank_top(&procs, Sort::Cpu)[0].key, 1);
        assert_eq!(rank_top(&procs, Sort::Memory)[0].key, 2);
    }

    #[test]
    fn order_by_puts_the_first_column_first_and_the_next_ones_break_ties() {
        let use_of = |name: &str, cpu: f32, memory: u64| ProcUse {
            key: 0,
            pid: 0,
            name: name.to_owned(),
            cpu_percent: cpu,
            memory_bytes: memory,
            disk_bytes_per_sec: 0,
        };
        let mut rows = vec![use_of("a", 5.0, 100), use_of("b", 9.0, 100), use_of("c", 1.0, 900)];
        let mut spec = SortSpec::by(Sort::Memory, true);
        spec.cycle(Sort::Cpu);
        order_by(&mut rows, &spec);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b"]);
        // Padrão (nenhuma coluna): volta ao ranking por CPU decrescente.
        order_by(&mut rows, &SortSpec::default());
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "c"]);
    }

    #[test]
    fn only_the_top_limit_is_listed() {
        let procs: Vec<TopProcess> = (0..TOP_LIMIT as u64 + 5).map(|k| proc_at(k, k as f32, 0)).collect();
        assert_eq!(rank_top(&procs, Sort::Cpu).len(), TOP_LIMIT);
    }

    #[test]
    fn instant_falls_into_the_bucket_that_contains_it() {
        let range = Range { from_unix: 0, to_unix: 10 };
        assert_eq!(slot_of(range, 4, 2), 0);
        assert_eq!(slot_of(range, 5, 2), 1);
        assert_eq!(slot_of(range, 99, 2), 1);
    }

    #[test]
    fn clock_shows_date_and_seconds() {
        assert_eq!(clock(0).len(), "dd/mm HH:MM:SS".len());
    }
}
