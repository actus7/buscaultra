//! Consultas do histórico: uma leitura do intervalo com a série de cada métrica em buckets e os processos
//! que mais pesaram. Pensado para thread de fundo: lê só os dias do intervalo, e a bruta pelo índice.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use super::calendar::day_of;
use super::file::{self, MINUTE, RAW};
use super::frame::{Bucket, FRAME_SECS, Metric, Range, TopProcess};
use super::sample::{self, AggAcc, Sample, TopAcc};

/// Métricas da leitura, na ordem de `Report::series`.
pub const METRICS: [Metric; 5] = [Metric::Cpu, Metric::Memory, Metric::Disk, Metric::Network, Metric::Gpu];

/// Resultado de uma leitura do intervalo.
pub struct Report {
    /// Uma série por métrica de `METRICS`. `None` na faixa = lacuna (nenhuma amostra gravada ali).
    pub series: Vec<Vec<Option<Bucket>>>,
    /// Processos do intervalo, por CPU média (até o limite pedido).
    pub top: Vec<TopProcess>,
}

/// Lê o intervalo numa só passada: uma série de `buckets` faixas por métrica e os processos.
/// Uma passada só importa: cada releitura custa um dia de arquivo, não uma por métrica.
pub fn report(dir: &Path, range: Range, buckets: usize, top_limit: usize) -> io::Result<Report> {
    let mut accs: Vec<Vec<AggAcc>> = METRICS
        .iter()
        .map(|_| (0..buckets).map(|_| AggAcc::default()).collect())
        .collect();
    let mut top = TopAcc::default();
    for_each_sample(dir, range, |sample| {
        top.add(sample);
        let Some(index) = bucket_index(range, buckets, sample.unix_secs) else {
            return;
        };
        for (metric, row) in METRICS.iter().zip(accs.iter_mut()) {
            if let Some(agg) = sample.agg(*metric) {
                row[index].add(agg, sample.samples);
            }
        }
    })?;
    let series = accs
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(index, acc)| {
                    let agg = acc.finish()?;
                    Some(Bucket {
                        start_unix: bucket_start(range, buckets, index),
                        avg: agg.avg,
                        max: agg.max,
                        samples: acc.count(),
                    })
                })
                .collect()
        })
        .collect();
    Ok(Report {
        series,
        top: top.finish(top_limit),
    })
}

/// Visita os registros que cobrem algum instante do intervalo `[from, to)`, dia a dia.
fn for_each_sample(dir: &Path, range: Range, mut visit: impl FnMut(&Sample)) -> io::Result<()> {
    if range.to_unix <= range.from_unix {
        return Ok(());
    }
    for day in day_of(range.from_unix)..=day_of(range.to_unix - 1) {
        let path = file::day_path(dir, day);
        // Dia fechado: o resumo por minuto basta e é bem menor que o bruto.
        let summary = file::summary_path(&path);
        if file::resolution(&summary)? == Some(MINUTE) {
            visit_minutes(&summary, range, &mut visit)?;
            continue;
        }
        let Some(resolution) = file::resolution(&path)? else {
            continue;
        };
        if resolution == RAW {
            visit_raw(dir, day, range, &mut visit)?;
        } else if resolution == MINUTE {
            visit_minutes(&path, range, &mut visit)?;
        }
    }
    Ok(())
}

/// Dia bruto: o índice acha o primeiro registro do intervalo e a leitura segue até o fim dele.
fn visit_raw(
    dir: &Path,
    day: i64,
    range: Range,
    visit: &mut impl FnMut(&Sample),
) -> io::Result<()> {
    let path = file::day_path(dir, day);
    let index = match fs::read(file::index_path(&path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let Some(mut data) = file::open_read(&path)? else {
        return Ok(());
    };
    let len = data.metadata()?.len();
    let (entries, _) = index.as_chunks::<8>();
    let mut offsets: Vec<u64> = entries.iter().copied().map(u64::from_le_bytes).collect();
    // Só os registros que já estão inteiros no arquivo (a gravação pode estar no meio).
    offsets.truncate(offsets.partition_point(|&offset| offset + 12 <= len));
    let first = first_at_or_after(&mut data, &offsets, range.from_unix - FRAME_SECS)?;
    let Some(&start) = offsets.get(first) else {
        return Ok(());
    };
    data.seek(SeekFrom::Start(start))?;
    let mut input = BufReader::new(data);
    while let Some((sample, _)) = sample::read_record(&mut input) {
        if sample.unix_secs >= range.to_unix {
            break;
        }
        visit_in_range(&sample, range, visit);
    }
    Ok(())
}

/// Dia compactado: sem índice, lê o dia inteiro (no máximo 1.440 minutos).
fn visit_minutes(path: &Path, range: Range, visit: &mut impl FnMut(&Sample)) -> io::Result<()> {
    let Some(mut file) = file::open_read(path)? else {
        return Ok(());
    };
    // Corpo corrompido: o dia fica de fora, sem derrubar a série inteira.
    file::read_resolution(&mut file);
    let bytes = match file::read_minute_records(&mut file) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("buscaultra: dia compactado do histórico ilegível: {error}");
            return Ok(());
        }
    };
    let mut rest = bytes.as_slice();
    while let Some((sample, _)) = sample::read_record(&mut rest) {
        visit_in_range(&sample, range, visit);
    }
    Ok(())
}

fn visit_in_range(sample: &Sample, range: Range, visit: &mut impl FnMut(&Sample)) {
    if sample.unix_secs < range.to_unix && sample.end_unix() > range.from_unix {
        visit(sample);
    }
}

/// Primeiro registro com instante `>= unix` (busca binária sobre os deslocamentos).
fn first_at_or_after(data: &mut File, offsets: &[u64], unix: i64) -> io::Result<usize> {
    let (mut low, mut high) = (0, offsets.len());
    while low < high {
        let mid = low + (high - low) / 2;
        if record_unix(data, offsets[mid])? < unix {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

/// Instante do registro no deslocamento dado (o payload começa depois do tamanho, de 4 bytes).
fn record_unix(data: &mut File, offset: u64) -> io::Result<i64> {
    let mut unix = [0; 8];
    data.seek(SeekFrom::Start(offset + 4))?;
    data.read_exact(&mut unix)?;
    Ok(i64::from_le_bytes(unix))
}

/// Faixa da série que contém o instante; `None` fora do intervalo.
fn bucket_index(range: Range, buckets: usize, unix: i64) -> Option<usize> {
    if unix < range.from_unix || unix >= range.to_unix {
        return None;
    }
    let index = (unix - range.from_unix) * buckets as i64 / (range.to_unix - range.from_unix);
    usize::try_from(index).ok().filter(|index| *index < buckets)
}

fn bucket_start(range: Range, buckets: usize, index: usize) -> i64 {
    range.from_unix + (range.to_unix - range.from_unix) * index as i64 / buckets as i64
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::history::sample::Sample;
    use crate::history::testing::{TempDir, sample_at};

    const START: i64 = 1_700_000_000;

    /// Resumo de um dia inteiro: um minuto de CPU `cpu` a cada 60 s.
    fn write_summary(dir: &Path, day: i64, cpu: f32) {
        let minutes: Vec<Sample> = (0..1440)
            .map(|minute| {
                let mut sample = sample_at(day * 86_400 + minute * 60, cpu);
                sample.span_secs = 60;
                sample
            })
            .collect();
        let path = file::summary_path(&file::day_path(dir, day));
        file::write_minutes(&path, &minutes).expect("grava o resumo");
    }

    #[test]
    fn seven_closed_days_read_their_summaries_quickly() {
        let dir = TempDir::new();
        let first = 20_000;
        for day in first..first + 7 {
            write_summary(dir.path(), day, 30.0);
        }
        let range = Range {
            from_unix: first * 86_400,
            to_unix: (first + 7) * 86_400,
        };
        // A melhor de cinco: numa máquina ocupada, uma leitura só mede os outros programas.
        let timed = || {
            let started = Instant::now();
            let read = report(dir.path(), range, 200, 5).expect("lê o intervalo");
            (started.elapsed(), read)
        };
        let (best, read) = (0..5).map(|_| timed()).min_by_key(|(took, _)| *took).expect("cinco leituras");
        // Sem otimização a leitura é várias vezes mais lenta; ler os dados brutos (12x maiores) ainda estouraria.
        let limit = Duration::from_millis(if cfg!(debug_assertions) { 500 } else { 100 });
        assert!(best < limit, "{best:?}");
        let first_bucket = read.series[0][0].expect("há amostras no começo do intervalo");
        assert!((first_bucket.avg - 30.0).abs() < 1e-6);
    }

    #[test]
    fn closed_day_reads_the_summary_instead_of_the_raw_file() {
        let dir = TempDir::new();
        let day = 20_000;
        let mut writer = file::DayWriter::open(dir.path(), day).expect("abre o dia");
        writer
            .append(&sample_at(day * 86_400 + 5, 99.0))
            .expect("grava o bruto");
        drop(writer);
        write_summary(dir.path(), day, 1.0);
        let range = Range {
            from_unix: day * 86_400,
            to_unix: day * 86_400 + 60,
        };
        let read = report(dir.path(), range, 1, 5).expect("lê o intervalo");
        let bucket = read.series[0][0].expect("há uma amostra");
        assert!((bucket.avg - 1.0).abs() < 1e-6, "o resumo vence o bruto");
    }

    #[test]
    fn report_averages_each_bucket_and_leaves_gaps_empty() {
        let dir = TempDir::new();
        {
            let mut writer = file::DayWriter::open(dir.path(), day_of(START)).expect("abre o dia");
            for (at, cpu) in [(START, 10.0), (START + 5, 30.0)] {
                writer.append(&sample_at(at, cpu)).expect("grava a amostra");
            }
        }
        let range = Range {
            from_unix: START,
            to_unix: START + 20,
        };
        let read = report(dir.path(), range, 2, 5).expect("lê o intervalo");
        let first = read.series[0][0].expect("a primeira faixa tem amostras");
        assert_eq!((first.samples, first.avg, first.max), (2, 20.0, 30.0));
        assert_eq!(read.series[0][1], None);
        assert!(read.series[4].iter().all(Option::is_none), "GPU ausente vira lacuna");
    }

    /// Custo da leitura: 24 h (dia aberto, bruto, 5 s, 30 processos) e 7 dias (6 resumos + dia aberto).
    /// Rodar: cargo test -p buscaultra-sys report_cost_24h_and_7d -- --ignored --nocapture
    #[test]
    #[ignore = "mede a leitura do histórico; rodar manualmente"]
    fn report_cost_24h_and_7d() {
        let dir = TempDir::new();
        let today = super::super::calendar::day_of(START);
        for back in 1..=6 {
            write_summary(dir.path(), today - back, 12.0);
        }
        let mut writer = file::DayWriter::open(dir.path(), today).expect("abre o dia");
        let mut sample = sample_at(today * 86_400, 12.0);
        sample.top = (0..30).map(|key| crate::history::testing::process(key, "processo-de-nome-longo.exe", 1.5)).collect();
        for step in 0..17_280_i64 {
            sample.unix_secs = today * 86_400 + step * 5;
            writer.append(&sample).expect("grava");
        }
        drop(writer);
        let raw_bytes = std::fs::metadata(file::day_path(dir.path(), today)).expect("tamanho").len();
        println!("dia aberto bruto: {} KB", raw_bytes / 1024);
        for (name, first_day) in [("24 h", today), ("7 dias", today - 6)] {
            let range = Range { from_unix: first_day * 86_400, to_unix: (today + 1) * 86_400 };
            let start = Instant::now();
            let read = report(dir.path(), range, 300, 10).expect("lê o intervalo");
            println!("{name}: {:?} para {} processos no topo", start.elapsed(), read.top.len());
        }
    }
}
