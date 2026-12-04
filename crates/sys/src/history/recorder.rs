//! Gravador do histórico, ligado à thread de amostragem: converte cada snapshot em amostra e grava no dia UTC.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use super::Retention;
use super::calendar::day_of;
use super::compact;
use super::file::DayWriter;
use super::frame::{Frame, TopProcess};
use super::sample::Sample;
use crate::process::{Process, ProcessKey};
use crate::sampler::Recorder;
use crate::snapshot::{Roster, Snapshot};

/// Processos por critério (CPU, memória e disco) em cada amostra; sem repetir.
const TOP_PER_METRIC: usize = 10;

/// Grava cada amostra no arquivo do dia UTC. O arquivo do dia abre na primeira gravação e, a cada
/// virada de dia, dispara a manutenção (compactação e retenção) numa thread de fundo.
pub struct HistoryRecorder {
    dir: PathBuf,
    retention: Retention,
    writer: Option<(i64, DayWriter)>,
}

impl HistoryRecorder {
    pub fn new(dir: PathBuf, retention: Retention) -> Self {
        Self {
            dir,
            retention,
            writer: None,
        }
    }

    /// Gravador do dia `day`, aberto na hora da virada. `None` se o arquivo não abre (vai para o log).
    fn writer_for(&mut self, day: i64) -> Option<&mut DayWriter> {
        if self.writer.as_ref().is_none_or(|(open, _)| *open != day) {
            self.writer = None;
            match DayWriter::open(&self.dir, day) {
                Ok(writer) => {
                    self.writer = Some((day, writer));
                    spawn_maintenance(self.dir.clone(), self.retention, day);
                }
                Err(error) => {
                    eprintln!("buscaultra: histórico indisponível: {error}");
                    return None;
                }
            }
        }
        self.writer.as_mut().map(|(_, writer)| writer)
    }
}

impl HistoryRecorder {
    /// Grava o snapshot com o instante `unix_secs`. Relógio recuado para um dia já aberto não reabre o arquivo.
    pub fn record_at(&mut self, snapshot: &Snapshot, unix_secs: i64) {
        let day = day_of(unix_secs);
        if self.writer.as_ref().is_some_and(|(open, _)| day < *open) {
            return;
        }
        let sample = Sample::from_frame(&frame_of(snapshot, unix_secs));
        let Some(writer) = self.writer_for(day) else {
            return;
        };
        let result = writer.append(&sample);
        if let Err(error) = result {
            eprintln!("buscaultra: falha ao gravar o histórico: {error}");
            self.writer = None;
        }
    }
}

impl Recorder for HistoryRecorder {
    fn record(&mut self, snapshot: &Snapshot) {
        self.record_at(snapshot, now_unix());
    }
}

/// Pasta do histórico: `%LOCALAPPDATA%\BuscaUltra\history`.
pub fn default_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("BuscaUltra").join("history"))
}

/// Abre o gravador em `%LOCALAPPDATA%\BuscaUltra\history` com a retenção dada. Não toca o disco:
/// o arquivo do dia abre na primeira gravação, fora da interface. `None` se a pasta não puder ser definida.
pub fn open_default(retention: Retention) -> Option<Box<dyn Recorder>> {
    let Some(dir) = default_dir() else {
        eprintln!("buscaultra: LOCALAPPDATA não definido: histórico desligado");
        return None;
    };
    Some(Box::new(HistoryRecorder::new(dir, retention)))
}

/// Identidade do processo no histórico (pid e hora de criação). Compare com a chave de um processo vivo.
pub fn process_key(key: ProcessKey) -> u64 {
    (u64::from(key.pid) << 32) ^ key.birth
}

fn spawn_maintenance(dir: PathBuf, retention: Retention, today: i64) {
    let spawned = thread::Builder::new()
        .name("historico-manutencao".into())
        .spawn(move || {
            if let Err(error) = compact::maintain(&dir, retention, today) {
                eprintln!("buscaultra: manutenção do histórico falhou: {error}");
            }
        });
    if let Err(error) = spawned {
        eprintln!("buscaultra: thread de manutenção do histórico não iniciou: {error}");
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Quadro do histórico a partir do snapshot: CPU, memória, disco e rede somados, GPU no pior caso e top.
fn frame_of(snapshot: &Snapshot, unix_secs: i64) -> Frame {
    let hardware = snapshot.hardware.as_deref();
    Frame {
        unix_secs,
        cpu_percent: snapshot.cpu.total_percent,
        memory_percent: snapshot.memory.load_percent as f32,
        disk_bytes_per_sec: hardware.map_or(0, |hw| {
            hw.disks
                .iter()
                .map(|disk| {
                    disk.read_bytes_per_sec
                        .saturating_add(disk.write_bytes_per_sec)
                })
                .fold(0, u64::saturating_add)
        }),
        net_bytes_per_sec: hardware.map_or(0, |hw| {
            hw.nets
                .iter()
                .map(|net| {
                    net.sent_bytes_per_sec
                        .saturating_add(net.received_bytes_per_sec)
                })
                .fold(0, u64::saturating_add)
        }),
        gpu_percent: hardware
            .and_then(|hw| hw.gpus.iter().map(|gpu| gpu.busy_percent).reduce(f32::max)),
        top: top_processes(&snapshot.roster),
    }
}

/// Processos que pesaram: os `TOP_PER_METRIC` de maior CPU, de memória privada e de disco, sem repetir.
fn top_processes(roster: &Roster) -> Vec<TopProcess> {
    let Roster::Ready(processes) = roster else {
        return Vec::new();
    };
    let rankings = [
        top_by(processes, |a, b| b.cpu_percent.total_cmp(&a.cpu_percent)),
        top_by(processes, |a, b| b.private_bytes.cmp(&a.private_bytes)),
        top_by(processes, |a, b| {
            b.disk_bytes_per_sec.cmp(&a.disk_bytes_per_sec)
        }),
    ];
    let mut seen = HashSet::new();
    rankings
        .into_iter()
        .flatten()
        .filter(|process| seen.insert(process.key))
        .map(to_top)
        .collect()
}

fn top_by(
    processes: &[Process],
    mut order: impl FnMut(&Process, &Process) -> Ordering,
) -> Vec<&Process> {
    let mut refs: Vec<&Process> = processes.iter().collect();
    refs.sort_unstable_by(|a, b| order(a, b));
    refs.truncate(TOP_PER_METRIC);
    refs
}

fn to_top(process: &Process) -> TopProcess {
    TopProcess {
        key: process_key(process.key),
        pid: process.key.pid,
        name: process.name.to_string(),
        cpu_percent: process.cpu_percent,
        memory_bytes: process.private_bytes,
        disk_bytes_per_sec: process.disk_bytes_per_sec,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::hardware::Hardware;
    use crate::history::testing::TempDir;
    use crate::history::{Range, report};
    use crate::process::ProcessKey;
    use crate::snapshot::{CpuUsage, MemoryUsage};

    fn process(pid: u32, cpu: f32, private: u64) -> Process {
        Process {
            key: ProcessKey { pid, birth: 1 },
            parent_pid: 0,
            name: format!("app{pid}.exe").into(),
            session_id: 1,
            user: None,
            system: false,
            has_window: false,
            cpu_percent: cpu,
            cpu_time_ms: 0,
            private_bytes: private,
            working_set_bytes: 0,
            threads: 1,
            handles: 1,
            disk_total_bytes: 0,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        }
    }

    fn snapshot(cpu: f32, processes: Vec<Process>) -> Snapshot {
        Snapshot {
            cpu: CpuUsage {
                total_percent: cpu,
                per_core_percent: Vec::new(),
            },
            memory: MemoryUsage {
                total_bytes: 1,
                available_bytes: 1,
                load_percent: 40,
            },
            roster: Roster::Ready(processes.into()),
            hardware: Some(Arc::new(Hardware::default())),
        }
    }

    #[test]
    fn top_lists_pick_by_cpu_memory_and_drop_repeats() {
        // Memória e disco crescem com o pid: os rankings de memória e disco escolhem os mesmos de CPU (6..=15).
        let mut processes: Vec<Process> = (1..=15)
            .map(|pid| {
                let mut found = process(pid, pid as f32, u64::from(pid) * 1000);
                found.disk_bytes_per_sec = u64::from(pid) * 1000;
                found
            })
            .collect();
        processes.push(process(99, 0.0, 1 << 40));
        let top = top_processes(&Roster::Ready(processes.into()));
        // 10 por CPU (6..=15) mais o de maior memória (99): 11 processos distintos.
        assert_eq!(top.len(), 11);
        assert!(top.iter().any(|p| p.pid == 99));
        assert!(top.iter().any(|p| p.pid == 15));
        assert!(!top.iter().any(|p| p.pid == 5));
    }

    #[test]
    fn frame_takes_cpu_and_memory_from_the_snapshot() {
        let frame = frame_of(&snapshot(12.5, vec![process(7, 3.0, 5)]), 100);
        assert_eq!(frame.unix_secs, 100);
        assert_eq!(frame.cpu_percent, 12.5);
        assert_eq!(frame.memory_percent, 40.0);
        assert_eq!(frame.gpu_percent, None);
        assert_eq!(frame.top.len(), 1);
    }

    /// Custo ponta a ponta de `record_at` (roster de 30 processos), sem relógio real. Rodar: cargo test -p buscaultra-sys record_cost -- --ignored --nocapture
    #[test]
    #[ignore = "mede a gravação ponta a ponta; rodar manualmente"]
    fn record_cost_end_to_end_stays_under_budget() {
        let dir = TempDir::new();
        let mut recorder = HistoryRecorder::new(
            dir.path().to_path_buf(),
            Retention {
                days: 30,
                max_bytes: u64::MAX,
            },
        );
        let snap = snapshot(10.0, (0..30).map(|pid| process(pid, 1.5, 1 << 20)).collect());
        let start = std::time::Instant::now();
        for step in 1..=1000_i64 {
            recorder.record_at(&snap, step * 5);
        }
        let per_record = start.elapsed() / 1000;
        println!("record: {per_record:?} por amostra");
        assert!(per_record.as_millis() < 3);
    }

    #[test]
    fn recorded_snapshot_reads_back_from_the_day_file() {
        let dir = TempDir::new();
        let mut recorder = HistoryRecorder::new(
            dir.path().to_path_buf(),
            Retention {
                days: 30,
                max_bytes: u64::MAX,
            },
        );
        let now = now_unix();
        recorder.record(&snapshot(50.0, vec![process(7, 9.0, 1 << 20)]));
        let range = Range {
            from_unix: now - 60,
            to_unix: now + 60,
        };
        let read = report(dir.path(), range, 1, 5).expect("lê o intervalo");
        let bucket = read.series[0][0].expect("há uma amostra");
        assert_eq!(bucket.samples, 1);
        assert!((bucket.avg - 50.0).abs() < 1e-6);
        assert_eq!(read.top[0].pid, 7);
    }
}
