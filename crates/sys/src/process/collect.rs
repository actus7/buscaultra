//! Roster de processos: uma amostra por chamada, dentro da thread de amostragem.
//! Guarda o tempo de CPU da amostra anterior (delta) e o cache de contas entre amostras.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use windows::Win32::System::Threading::{GetActiveProcessorCount, ALL_PROCESSOR_GROUPS};

use crate::error::SysError;
use crate::process::cpu::cpu_percent;
use crate::process::gpu::ProcessGpu;
use crate::process::io::IoTracker;
use crate::process::list::{read_list, RawProcess};
use crate::process::users::{Identity, UserCache};
use crate::process::visible::visible_window_pids;
use crate::process::{Process, ProcessKey};

/// O kernel não dá nome ao processo de PID 0 (inatividade).
const IDLE_PROCESS_NAME: &str = "System Idle Process";
const NS_PER_MS_100: u64 = 10_000;

/// Guarda o estado entre amostras. Uma instância, dentro da thread de amostragem.
#[derive(Default)]
pub struct ProcessCollector {
    previous: Option<Sample>,
    users: UserCache,
    io: IoTracker,
    gpu: ProcessGpu,
}

/// Tempo de CPU acumulado de cada processo na amostra anterior, e quando ela foi feita.
struct Sample {
    at: Instant,
    cpu_100ns: HashMap<ProcessKey, u64>,
}

impl ProcessCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Uma amostra do roster inteiro. Falha de API é registrada e devolvida como erro.
    /// Na primeira chamada (ou depois de `forget_sample`) o CPU por processo fica em 0.
    pub fn sample(&mut self) -> Result<Arc<[Process]>, SysError> {
        match read_list() {
            Ok(raws) => Ok(self.build(raws)),
            Err(error) => {
                report(error);
                self.forget_sample();
                Err(error)
            }
        }
    }

    /// Descarta a amostra anterior: a próxima leitura não divide o CPU pelo tempo em que o roster
    /// não foi coletado (senão sai a média do período, não o uso atual).
    pub fn forget_sample(&mut self) {
        self.previous = None;
        self.io.forget();
    }

    fn build(&mut self, raws: Vec<RawProcess>) -> Arc<[Process]> {
        let now = Instant::now();
        let elapsed = self.previous.as_ref().map(|prev| now.duration_since(prev.at));
        let cpus = logical_cpus();
        let windows = visible_window_pids();
        let mut cpu_100ns = HashMap::with_capacity(raws.len());
        let mut procs = Vec::with_capacity(raws.len());
        for raw in raws {
            let identity = self.users.identity(raw.key, raw.session_id);
            let cpu = match (self.previous.as_ref(), elapsed) {
                (Some(prev), Some(span)) => prev.cpu_100ns.get(&raw.key).map_or(0.0, |before| {
                    cpu_percent(raw.cpu_100ns.saturating_sub(*before), span, cpus)
                }),
                _ => 0.0,
            };
            let has_window = windows.contains(&raw.key.pid);
            cpu_100ns.insert(raw.key, raw.cpu_100ns);
            procs.push(to_process(raw, identity, has_window, cpu));
        }
        self.io.apply(&mut procs, now);
        self.gpu.apply(&mut procs);
        self.users.retain(|key| cpu_100ns.contains_key(key));
        self.previous = Some(Sample { at: now, cpu_100ns });
        Arc::from(procs)
    }
}

fn to_process(raw: RawProcess, identity: Identity, has_window: bool, cpu_percent: f32) -> Process {
    let name = if raw.key.pid == 0 && raw.name.is_empty() {
        IDLE_PROCESS_NAME.to_owned()
    } else {
        raw.name
    };
    Process {
        key: raw.key,
        parent_pid: raw.parent_pid,
        name: Arc::from(name),
        session_id: raw.session_id,
        user: identity.user,
        system: identity.system,
        has_window,
        cpu_percent,
        cpu_time_ms: raw.cpu_100ns / NS_PER_MS_100,
        private_bytes: raw.private_bytes,
        working_set_bytes: raw.working_set_bytes,
        threads: raw.threads,
        handles: raw.handles,
        disk_total_bytes: raw.io_bytes,
        disk_bytes_per_sec: 0,
        net_bytes_per_sec: None,
        gpu_percent: None,
        gpu_memory_bytes: None,
    }
}

fn logical_cpus() -> u32 {
    // SAFETY: a função não recebe ponteiros nem tem pré-condições.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

fn report(error: SysError) {
    eprintln!("buscaultra: falha ao listar processos: {error:?}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::identity::own_key;

    #[test]
    fn sample_includes_the_test_process_with_a_name_and_zero_first_cpu() {
        let mut collector = ProcessCollector::new();
        let procs = collector.sample().expect("lista os processos");
        let me = own_key();
        let own = procs.iter().find(|p| p.key == me).expect("o próprio teste está no roster");
        assert!(!own.name.is_empty());
        assert_eq!(own.cpu_percent, 0.0);
    }

    #[test]
    fn second_sample_keeps_cpu_within_range() {
        let mut collector = ProcessCollector::new();
        collector.sample().expect("primeira amostra");
        let procs = collector.sample().expect("segunda amostra");
        assert!(procs.iter().all(|p| (0.0..=100.0).contains(&p.cpu_percent)));
    }
}
