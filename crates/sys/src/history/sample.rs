//! Registro do histórico: uma amostra (bruta de 5 s ou agregada de 1 min) e seu formato em disco.
//! Registro: `[tamanho u32][payload][checksum u32]`. O checksum (FNV-1a) pega cauda truncada ou corrompida.

use std::collections::HashMap;
use std::io::Read;

use super::frame::{FRAME_SECS, Frame, Metric, TopProcess};

/// Teto de processos lidos de um registro: protege contra registro malformado.
const TOP_DECODE_MAX: usize = 64;
/// Tamanho máximo do nome gravado, em bytes (cabe num `u8`).
const NAME_MAX_BYTES: usize = 255;
/// Teto de um payload: com `TOP_DECODE_MAX` processos e nomes longos, sobra de sobra.
const PAYLOAD_MAX: usize = 64 * 1024;
/// Bytes de moldura de um registro: tamanho (4) e checksum (4).
const FRAME_OVERHEAD: usize = 8;
const FNV_OFFSET: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

/// Média e máximo de uma métrica numa amostra (na bruta, os dois são o próprio valor).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Agg {
    pub avg: f32,
    pub max: f32,
}

impl Agg {
    /// Ausência de dado (GPU sem leitura). Gravado como NaN.
    const MISSING: Self = Self {
        avg: f32::NAN,
        max: f32::NAN,
    };

    pub fn single(value: f32) -> Self {
        Self {
            avg: value,
            max: value,
        }
    }
}

/// Uma linha do histórico. Bruta: `span_secs` = 5 e `samples` = 1. Compactada: 60 s e o número de amostras.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub unix_secs: i64,
    pub span_secs: u32,
    /// Quantas amostras brutas o registro representa (peso nas médias).
    pub samples: u32,
    pub cpu: Agg,
    pub memory: Agg,
    pub disk: Agg,
    pub network: Agg,
    pub gpu: Option<Agg>,
    pub top: Vec<TopProcess>,
}

impl Sample {
    pub fn from_frame(frame: &Frame) -> Self {
        Self {
            unix_secs: frame.unix_secs,
            span_secs: FRAME_SECS as u32,
            samples: 1,
            cpu: Agg::single(frame.cpu_percent),
            memory: Agg::single(frame.memory_percent),
            disk: Agg::single(frame.disk_bytes_per_sec as f32),
            network: Agg::single(frame.net_bytes_per_sec as f32),
            gpu: frame.gpu_percent.map(Agg::single),
            top: frame.top.clone(),
        }
    }

    /// Valor agregado da métrica; `None` = sem dado (ex.: GPU ausente).
    pub fn agg(&self, metric: Metric) -> Option<Agg> {
        match metric {
            Metric::Cpu => Some(self.cpu),
            Metric::Memory => Some(self.memory),
            Metric::Disk => Some(self.disk),
            Metric::Network => Some(self.network),
            Metric::Gpu => self.gpu,
        }
    }

    pub fn end_unix(&self) -> i64 {
        self.unix_secs + i64::from(self.span_secs)
    }
}

/// Média ponderada (pelo número de amostras) e máximo de uma série.
#[derive(Debug, Default)]
pub struct AggAcc {
    weighted: f64,
    weight: f64,
    max: f32,
    count: u32,
}

impl AggAcc {
    pub fn add(&mut self, agg: Agg, samples: u32) {
        let weight = f64::from(samples);
        self.weighted += f64::from(agg.avg) * weight;
        self.weight += weight;
        self.max = self.max.max(agg.max);
        self.count = self.count.saturating_add(samples);
    }

    /// `None` se nada foi somado.
    pub fn finish(&self) -> Option<Agg> {
        (self.weight > 0.0).then_some(Agg {
            avg: (self.weighted / self.weight) as f32,
            max: self.max,
        })
    }

    pub fn count(&self) -> u32 {
        self.count
    }
}

/// Processos de vários registros: CPU e disco em média pelo tempo coberto, memória no máximo.
#[derive(Debug, Default)]
pub struct TopAcc {
    weight: f64,
    procs: HashMap<u64, Entry>,
}

#[derive(Debug)]
struct Entry {
    pid: u32,
    name: String,
    memory_bytes: u64,
    cpu: f64,
    disk: f64,
}

impl TopAcc {
    pub fn add(&mut self, sample: &Sample) {
        let weight = f64::from(sample.samples);
        self.weight += weight;
        for process in &sample.top {
            let entry = self.procs.entry(process.key).or_insert_with(|| Entry {
                pid: process.pid,
                name: process.name.clone(),
                memory_bytes: 0,
                cpu: 0.0,
                disk: 0.0,
            });
            entry.memory_bytes = entry.memory_bytes.max(process.memory_bytes);
            entry.cpu += f64::from(process.cpu_percent) * weight;
            entry.disk += process.disk_bytes_per_sec as f64 * weight;
        }
    }

    /// Os `limit` processos de maior CPU média (a interface reordena como quiser).
    pub fn finish(self, limit: usize) -> Vec<TopProcess> {
        let total = self.weight.max(1.0);
        let mut top: Vec<TopProcess> = self
            .procs
            .into_iter()
            .map(|(key, entry)| TopProcess {
                key,
                pid: entry.pid,
                name: entry.name,
                cpu_percent: (entry.cpu / total) as f32,
                memory_bytes: entry.memory_bytes,
                disk_bytes_per_sec: (entry.disk / total) as u64,
            })
            .collect();
        top.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
        top.truncate(limit);
        top
    }
}

/// Acrescenta o registro de `sample` a `out`.
pub fn write_record(out: &mut Vec<u8>, sample: &Sample) {
    let mut payload = Vec::new();
    payload.extend_from_slice(&sample.unix_secs.to_le_bytes());
    payload.extend_from_slice(&sample.span_secs.to_le_bytes());
    payload.extend_from_slice(&sample.samples.to_le_bytes());
    for agg in [sample.cpu, sample.memory, sample.disk, sample.network] {
        put_agg(&mut payload, agg);
    }
    put_agg(&mut payload, sample.gpu.unwrap_or(Agg::MISSING));
    let count = sample.top.len().min(TOP_DECODE_MAX);
    payload.extend_from_slice(&(count as u16).to_le_bytes());
    for process in &sample.top[..count] {
        put_process(&mut payload, process);
    }
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&checksum(&payload).to_le_bytes());
}

/// Lê o próximo registro e devolve também o tamanho dele em bytes (para o índice).
/// `None` no fim, em cauda truncada ou com checksum errado: quem lê para ali.
pub fn read_record(input: &mut impl Read) -> Option<(Sample, usize)> {
    let len = usize::try_from(u32::from_le_bytes(read_array(input)?)).ok()?;
    if len > PAYLOAD_MAX {
        return None;
    }
    let mut payload = vec![0; len];
    input.read_exact(&mut payload).ok()?;
    let stored = u32::from_le_bytes(read_array(input)?);
    if stored != checksum(&payload) {
        return None;
    }
    Some((decode(&payload)?, len + FRAME_OVERHEAD))
}

fn read_array<const N: usize>(input: &mut impl Read) -> Option<[u8; N]> {
    let mut buf = [0; N];
    input.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn put_agg(out: &mut Vec<u8>, agg: Agg) {
    out.extend_from_slice(&agg.avg.to_le_bytes());
    out.extend_from_slice(&agg.max.to_le_bytes());
}

fn put_process(out: &mut Vec<u8>, process: &TopProcess) {
    let name = clip(&process.name);
    out.extend_from_slice(&process.key.to_le_bytes());
    out.extend_from_slice(&process.pid.to_le_bytes());
    out.extend_from_slice(&process.cpu_percent.to_le_bytes());
    out.extend_from_slice(&process.memory_bytes.to_le_bytes());
    out.extend_from_slice(&process.disk_bytes_per_sec.to_le_bytes());
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
}

/// Corta o nome no limite de bytes, sem quebrar um caractere.
fn clip(name: &str) -> &str {
    let mut end = name.len().min(NAME_MAX_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

fn decode(payload: &[u8]) -> Option<Sample> {
    let mut cursor = Cursor(payload);
    let unix_secs = i64::from_le_bytes(cursor.array()?);
    let span_secs = u32::from_le_bytes(cursor.array()?);
    let samples = u32::from_le_bytes(cursor.array()?);
    let cpu = cursor.agg()?;
    let memory = cursor.agg()?;
    let disk = cursor.agg()?;
    let network = cursor.agg()?;
    let gpu = cursor.agg()?;
    let count = usize::from(u16::from_le_bytes(cursor.array()?));
    if count > TOP_DECODE_MAX {
        return None;
    }
    let top = (0..count)
        .map(|_| cursor.process())
        .collect::<Option<Vec<_>>>()?;
    cursor.0.is_empty().then_some(Sample {
        unix_secs,
        span_secs,
        samples,
        cpu,
        memory,
        disk,
        network,
        gpu: (!gpu.avg.is_nan()).then_some(gpu),
        top,
    })
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }

    fn agg(&mut self) -> Option<Agg> {
        Some(Agg {
            avg: f32::from_le_bytes(self.array()?),
            max: f32::from_le_bytes(self.array()?),
        })
    }

    fn process(&mut self) -> Option<TopProcess> {
        let key = u64::from_le_bytes(self.array()?);
        let pid = u32::from_le_bytes(self.array()?);
        let cpu_percent = f32::from_le_bytes(self.array()?);
        let memory_bytes = u64::from_le_bytes(self.array()?);
        let disk_bytes_per_sec = u64::from_le_bytes(self.array()?);
        let len = usize::from(self.array::<1>()?[0]);
        let name = String::from_utf8(self.bytes(len)?.to_vec()).ok()?;
        Some(TopProcess {
            key,
            pid,
            name,
            cpu_percent,
            memory_bytes,
            disk_bytes_per_sec,
        })
    }
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(FNV_OFFSET, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(FNV_PRIME)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::testing::{frame, process};

    fn sample_with_top() -> Sample {
        let mut source = frame(1_000, 12.5);
        source.gpu_percent = Some(30.0);
        source.top = vec![process(7, "explorer.exe", 3.5)];
        Sample::from_frame(&source)
    }

    fn encode(sample: &Sample) -> Vec<u8> {
        let mut bytes = Vec::new();
        write_record(&mut bytes, sample);
        bytes
    }

    #[test]
    fn record_round_trips_with_top_processes_and_gpu() {
        let sample = sample_with_top();
        let bytes = encode(&sample);
        let (back, size) = read_record(&mut bytes.as_slice()).expect("registro íntegro");
        assert_eq!(back, sample);
        assert_eq!(size, bytes.len());
    }

    #[test]
    fn missing_gpu_comes_back_as_none() {
        let mut sample = sample_with_top();
        sample.gpu = None;
        let (back, _) = read_record(&mut encode(&sample).as_slice()).expect("registro íntegro");
        assert_eq!(back.gpu, None);
    }

    #[test]
    fn long_names_are_clipped_on_a_char_boundary() {
        let mut sample = sample_with_top();
        sample.top[0].name = "á".repeat(200);
        let (back, _) = read_record(&mut encode(&sample).as_slice()).expect("registro íntegro");
        // 255 bytes cairiam no meio de um "á" (2 bytes): corta em 254.
        assert_eq!(back.top[0].name.len(), 254);
        assert!(back.top[0].name.chars().all(|c| c == 'á'));
    }

    #[test]
    fn corrupted_or_truncated_records_are_rejected() {
        let bytes = encode(&sample_with_top());
        let mut flipped = bytes.clone();
        flipped[12] ^= 0xFF;
        assert!(read_record(&mut flipped.as_slice()).is_none());
        assert!(read_record(&mut &bytes[..bytes.len() - 1]).is_none());
    }

    #[test]
    fn agg_acc_weights_the_average_and_keeps_the_maximum() {
        let mut acc = AggAcc::default();
        acc.add(Agg::single(10.0), 1);
        acc.add(Agg::single(20.0), 3);
        let agg = acc.finish().expect("há valores");
        assert!((agg.avg - 17.5).abs() < 1e-6);
        assert_eq!(agg.max, 20.0);
        assert_eq!(acc.count(), 4);
    }

    #[test]
    fn top_merge_averages_cpu_over_the_covered_time() {
        let mut first = sample_with_top();
        first.top[0].cpu_percent = 10.0;
        let mut second = first.clone();
        second.samples = 3;
        second.top[0].cpu_percent = 2.0;
        let mut acc = TopAcc::default();
        acc.add(&first);
        acc.add(&second);
        let top = acc.finish(10);
        // (10 × 1 + 2 × 3) / 4 = 4
        assert!((top[0].cpu_percent - 4.0).abs() < 1e-6);
    }
}
