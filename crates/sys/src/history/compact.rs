//! Manutenção do histórico, fora da thread de amostragem: compacta dias antigos para 1 min e aplica a retenção.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use super::Retention;
use super::calendar::parse_file_name;
use super::file;
use super::sample::{AggAcc, Sample, TopAcc};

/// Dias brutos mantidos antes de compactar para 1 minuto.
pub const RAW_DAYS: i64 = 7;
/// Processos guardados por minuto compactado.
const TOP_MINUTE: usize = 16;
const MINUTE_SECS: i64 = 60;

/// Compacta os dias antigos e aplica a retenção. `today` é o dia UTC atual (nunca é apagado pela cota).
pub fn maintain(dir: &Path, retention: Retention, today: i64) -> io::Result<()> {
    remove_stale_temps(dir)?;
    for day in day_list(dir)? {
        if let Err(error) = compact_if_old(dir, day, today) {
            eprintln!("buscaultra: dia {day} do histórico não compactado: {error}");
        }
    }
    apply_retention(dir, retention, today)
}

fn compact_if_old(dir: &Path, day: i64, today: i64) -> io::Result<()> {
    if day < today - RAW_DAYS && file::resolution(&file::day_path(dir, day))? == Some(file::RAW) {
        compact(dir, day)?;
    }
    Ok(())
}

/// Agrupa os registros brutos por minuto e grava o dia em resolução de 1 min (troca atômica por renomeação).
fn compact(dir: &Path, day: i64) -> io::Result<()> {
    let path = file::day_path(dir, day);
    let raw = file::read_raw_samples(&path)?;
    let minutes: Vec<Sample> = raw
        .chunk_by(|a, b| minute_of(a) == minute_of(b))
        .map(combine_minute)
        .collect();
    let temp = path.with_extension("hist.tmp");
    file::write_minutes(&temp, &minutes)?;
    fs::rename(&temp, &path)?;
    remove_if_exists(&file::index_path(&path))
}

fn minute_of(sample: &Sample) -> i64 {
    sample.unix_secs.div_euclid(MINUTE_SECS)
}

/// Um minuto a partir dos registros que o cobrem: médias ponderadas pelas amostras, máximos e top de processos.
fn combine_minute(group: &[Sample]) -> Sample {
    let mut cpu = AggAcc::default();
    let mut memory = AggAcc::default();
    let mut disk = AggAcc::default();
    let mut network = AggAcc::default();
    let mut gpu = AggAcc::default();
    let mut top = TopAcc::default();
    for sample in group {
        cpu.add(sample.cpu, sample.samples);
        memory.add(sample.memory, sample.samples);
        disk.add(sample.disk, sample.samples);
        network.add(sample.network, sample.samples);
        if let Some(value) = sample.gpu {
            gpu.add(value, sample.samples);
        }
        top.add(sample);
    }
    Sample {
        unix_secs: minute_of(&group[0]) * MINUTE_SECS,
        span_secs: MINUTE_SECS as u32,
        samples: cpu.count(),
        cpu: cpu.finish().unwrap_or_default(),
        memory: memory.finish().unwrap_or_default(),
        disk: disk.finish().unwrap_or_default(),
        network: network.finish().unwrap_or_default(),
        gpu: gpu.finish(),
        top: top.finish(TOP_MINUTE),
    }
}

/// Retenção: apaga dias além de `retention.days` e, se a pasta passar de `max_bytes`, os mais antigos.
fn apply_retention(dir: &Path, retention: Retention, today: i64) -> io::Result<()> {
    let first_kept = today - i64::from(retention.days.max(1)) + 1;
    let mut days = day_sizes(dir)?;
    let mut total: u64 = days.iter().map(|(_, bytes)| bytes).sum();
    for (day, bytes) in days.drain(..) {
        let expired = day < first_kept;
        let over_budget = total > retention.max_bytes && day < today;
        if !(expired || over_budget) {
            continue;
        }
        remove_day(dir, day)?;
        total = total.saturating_sub(bytes);
    }
    Ok(())
}

/// Dias com arquivo `.hist`, do mais antigo para o mais novo.
fn day_list(dir: &Path) -> io::Result<Vec<i64>> {
    Ok(day_sizes(dir)?.into_iter().map(|(day, _)| day).collect())
}

/// Dias e seus bytes (`.hist` + `.idx`), do mais antigo para o mais novo. Pasta ausente = nenhum dia.
fn day_sizes(dir: &Path) -> io::Result<Vec<(i64, u64)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut sizes: BTreeMap<i64, u64> = BTreeMap::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(day) = name.to_str().and_then(parse_file_name) else {
            continue;
        };
        *sizes.entry(day).or_default() += entry.metadata()?.len();
        let index = file::index_path(&entry.path());
        if let Ok(meta) = fs::metadata(index) {
            *sizes.entry(day).or_default() += meta.len();
        }
    }
    Ok(sizes.into_iter().collect())
}

fn remove_day(dir: &Path, day: i64) -> io::Result<()> {
    let path = file::day_path(dir, day);
    remove_if_exists(&path)?;
    remove_if_exists(&file::index_path(&path))
}

/// Restos de uma compactação interrompida (`.hist.tmp`).
fn remove_stale_temps(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().ends_with(".hist.tmp") {
            remove_if_exists(&entry.path())?;
        }
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::file::{DayWriter, MINUTE};
    use crate::history::testing::{TempDir, sample_at};

    /// Grava uma amostra a cada 5 s, durante um minuto, no dia dado.
    fn fill_day(dir: &Path, day: i64, start: i64) {
        let mut writer = DayWriter::open(dir, day).expect("abre o dia");
        for step in 0..12 {
            writer
                .append(&sample_at(start + step * 5, step as f32))
                .expect("grava");
        }
    }

    #[test]
    fn old_days_are_compacted_to_one_minute_records() {
        let dir = TempDir::new();
        let old = 100;
        fill_day(dir.path(), old, old * 86_400);
        maintain(
            dir.path(),
            Retention {
                days: 30,
                max_bytes: u64::MAX,
            },
            old + RAW_DAYS + 1,
        )
        .expect("manutenção");
        let path = file::day_path(dir.path(), old);
        assert_eq!(file::resolution(&path).expect("lê"), Some(MINUTE));
        assert!(!file::index_path(&path).exists());
        let minutes = file::read_raw_samples(&path).expect("lê");
        assert!(minutes.is_empty(), "minutos compactados não são brutos");
    }

    #[test]
    fn compacted_minute_keeps_the_average_and_the_sample_count() {
        let dir = TempDir::new();
        let start = 100 * 86_400;
        fill_day(dir.path(), 100, start);
        let raw = file::read_raw_samples(&file::day_path(dir.path(), 100)).expect("lê");
        let minute = combine_minute(&raw);
        assert_eq!(minute.samples, 12);
        assert_eq!(minute.span_secs, 60);
        assert_eq!(minute.unix_secs, start);
        assert!((minute.cpu.avg - 5.5).abs() < 1e-6);
        assert_eq!(minute.cpu.max, 11.0);
    }

    #[test]
    fn retention_drops_expired_days_and_keeps_today() {
        let dir = TempDir::new();
        fill_day(dir.path(), 10, 10 * 86_400);
        fill_day(dir.path(), 20, 20 * 86_400);
        fill_day(dir.path(), 21, 21 * 86_400);
        apply_retention(
            dir.path(),
            Retention {
                days: 2,
                max_bytes: u64::MAX,
            },
            21,
        )
        .expect("retém");
        assert_eq!(day_list(dir.path()).expect("lista"), vec![20, 21]);
    }

    #[test]
    fn byte_budget_removes_the_oldest_days_but_never_today() {
        let dir = TempDir::new();
        fill_day(dir.path(), 10, 10 * 86_400);
        fill_day(dir.path(), 11, 11 * 86_400);
        apply_retention(
            dir.path(),
            Retention {
                days: 30,
                max_bytes: 1,
            },
            11,
        )
        .expect("retém");
        assert_eq!(day_list(dir.path()).expect("lista"), vec![11]);
    }
}
