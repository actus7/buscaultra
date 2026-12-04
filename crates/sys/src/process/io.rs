//! Disco e rede por processo (TIME IO-PROCESSO). Taxas entre duas amostras. Rede por processo ainda não é coletada (`None`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{Process, ProcessKey};

/// Intervalo maior que isto (pausa, suspensão) recomeça a base em vez de dividir pelo tempo parado.
const MAX_GAP: Duration = Duration::from_secs(35);

/// Guarda o acumulado de disco de cada processo na amostra anterior.
#[derive(Default)]
pub struct IoTracker {
    previous: Option<Baseline>,
}

struct Baseline {
    at: Instant,
    disk_total: HashMap<ProcessKey, u64>,
}

impl IoTracker {
    /// Preenche `disk_bytes_per_sec` de cada processo a partir do acumulado da amostra anterior.
    /// Processo novo, contador que voltou atrás ou intervalo inválido: taxa zero.
    pub fn apply(&mut self, procs: &mut [Process], now: Instant) {
        let gap = self.previous.as_ref().map(|base| now.saturating_duration_since(base.at));
        let mut disk_total = HashMap::with_capacity(procs.len());
        for proc in procs.iter_mut() {
            let before = self.previous.as_ref().and_then(|base| base.disk_total.get(&proc.key).copied());
            proc.disk_bytes_per_sec = match (before, gap) {
                (Some(before), Some(span)) => disk_rate(before, proc.disk_total_bytes, span),
                _ => 0,
            };
            disk_total.insert(proc.key, proc.disk_total_bytes);
        }
        self.previous = Some(Baseline { at: now, disk_total });
    }

    /// Descarta a base: a próxima amostra não calcula taxa (usado quando o roster falhou).
    pub fn forget(&mut self) {
        self.previous = None;
    }
}

/// Bytes por segundo entre dois acumulados. Zero se o contador diminuiu (PID reutilizado)
/// ou se o intervalo é nulo ou longo demais para ser confiável.
fn disk_rate(before: u64, now: u64, span: Duration) -> u64 {
    if now < before || span.is_zero() || span > MAX_GAP {
        return 0;
    }
    ((now - before) as f64 / span.as_secs_f64()) as u64
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn proc(pid: u32, disk_total: u64) -> Process {
        Process {
            key: ProcessKey { pid, birth: 1 },
            parent_pid: 0,
            name: Arc::from("a.exe"),
            session_id: 1,
            user: None,
            system: false,
            has_window: false,
            cpu_percent: 0.0,
            cpu_time_ms: 0,
            private_bytes: 0,
            working_set_bytes: 0,
            threads: 1,
            handles: 1,
            disk_total_bytes: disk_total,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        }
    }

    #[test]
    fn rate_is_the_growth_per_second() {
        assert_eq!(disk_rate(1_000, 3_000, Duration::from_secs(2)), 1_000);
    }

    #[test]
    fn counter_that_went_back_gives_zero() {
        assert_eq!(disk_rate(5_000, 1_000, Duration::from_secs(1)), 0);
    }

    #[test]
    fn empty_or_too_long_interval_gives_zero() {
        assert_eq!(disk_rate(0, 9_999, Duration::ZERO), 0);
        assert_eq!(disk_rate(0, 9_999, Duration::from_secs(60)), 0);
    }

    #[test]
    fn first_sample_is_zero_and_the_second_measures_the_growth() {
        let t0 = Instant::now();
        let mut tracker = IoTracker::default();
        let mut first = [proc(7, 1_000)];
        tracker.apply(&mut first, t0);
        assert_eq!(first[0].disk_bytes_per_sec, 0);

        let mut second = [proc(7, 3_000)];
        tracker.apply(&mut second, t0 + Duration::from_secs(2));
        assert_eq!(second[0].disk_bytes_per_sec, 1_000);
    }

    #[test]
    fn new_process_has_zero_rate_on_its_first_sample() {
        let t0 = Instant::now();
        let mut tracker = IoTracker::default();
        tracker.apply(&mut [proc(7, 1_000)], t0);
        let mut procs = [proc(8, 50_000)];
        tracker.apply(&mut procs, t0 + Duration::from_secs(1));
        assert_eq!(procs[0].disk_bytes_per_sec, 0);
    }

    #[test]
    fn forget_drops_the_baseline() {
        let t0 = Instant::now();
        let mut tracker = IoTracker::default();
        tracker.apply(&mut [proc(7, 1_000)], t0);
        tracker.forget();
        let mut procs = [proc(7, 9_000)];
        tracker.apply(&mut procs, t0 + Duration::from_secs(1));
        assert_eq!(procs[0].disk_bytes_per_sec, 0);
    }
}
