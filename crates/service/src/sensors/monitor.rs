//! Cache, concessão (lease) e reabertura dos leitores de sensores.
//! Período mínimo entre leituras reais 500 ms; valor antigo servido por até 3 s se a leitura
//! vier vazia; leitores soltos após 65 s sem pedido.

use std::time::{Duration, Instant};

use buscaultra_core::privileged::{DriverState, SensorSnapshot};

use super::board::{Chip, Probe};
use super::cpu::{CpuReader, CpuSample};

/// Intervalo mínimo entre duas leituras reais.
pub const MIN_PERIOD: Duration = Duration::from_millis(500);
/// Idade máxima de um valor servido quando a leitura nova vem vazia.
pub const MAX_AGE: Duration = Duration::from_secs(3);
/// Tempo sem pedido após o qual os leitores são soltos.
pub const LEASE: Duration = Duration::from_secs(65);
/// Espera antes de tentar abrir de novo um leitor que não abriu.
const REOPEN_AFTER: Duration = Duration::from_secs(30);

/// Leitor opcional com nova tentativa de abertura após espera.
struct Slot<T> {
    value: Option<T>,
    retry_at: Option<Instant>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            value: None,
            retry_at: None,
        }
    }
}

impl<T> Slot<T> {
    /// Devolve o leitor aberto, tentando abrir se estiver fechado e fora da espera.
    fn ensure(&mut self, now: Instant, open: impl FnOnce() -> Option<T>) -> Option<&mut T> {
        if self.value.is_none() && self.retry_at.is_none_or(|at| now >= at) {
            self.value = open();
            self.retry_at = self.value.is_none().then(|| now + REOPEN_AFTER);
        }
        self.value.as_mut()
    }

    /// Fecha o leitor depois de uma falha, com espera antes de reabrir.
    fn fail(&mut self, now: Instant) {
        self.value = None;
        self.retry_at = Some(now + REOPEN_AFTER);
    }

    fn release(&mut self) {
        *self = Self::default();
    }
}

#[derive(Default)]
pub struct Monitor {
    cached: Option<(Instant, SensorSnapshot)>,
    last_request: Option<Instant>,
    cpu: Slot<CpuReader>,
    board: Slot<Chip>,
    /// Já sondado sem chip suportado: não sonda de novo enquanto o serviço viver.
    board_absent: bool,
}

impl Monitor {
    pub fn snapshot(&mut self, now: Instant, driver: DriverState) -> SensorSnapshot {
        self.release_if_idle(now);
        self.last_request = Some(now);
        if driver != DriverState::Installed {
            self.cpu.release();
            self.board.release();
            return SensorSnapshot {
                driver: Some(driver),
                ..SensorSnapshot::default()
            };
        }
        if let Some((at, value)) = &self.cached {
            if now.saturating_duration_since(*at) < MIN_PERIOD {
                return value.clone();
            }
        }
        let fresh = self.collect(now);
        let settled = settle(fresh, self.cached.as_ref(), now);
        self.cached = Some((now, settled.clone()));
        settled
    }

    /// Solta os leitores e o cache quando ninguém pede há mais que o lease.
    fn release_if_idle(&mut self, now: Instant) {
        let idle = self
            .last_request
            .is_some_and(|at| now.saturating_duration_since(at) > LEASE);
        if idle {
            self.cpu.release();
            self.board.release();
            self.cached = None;
        }
    }

    fn collect(&mut self, now: Instant) -> SensorSnapshot {
        let cpu = self
            .cpu
            .ensure(now, CpuReader::open)
            .map(|reader| reader.sample(now))
            .unwrap_or_default();
        let mut board_failed = false;
        let mut absent = self.board_absent;
        let open_board = || match Chip::open() {
            Probe::Found(chip) => Some(chip),
            Probe::Busy => None,
            Probe::Absent => {
                absent = true;
                None
            }
        };
        let chip = if self.board_absent { None } else { self.board.ensure(now, open_board) };
        let fan_rpm = match chip {
            Some(chip) => chip.running_fans().unwrap_or_else(|| {
                board_failed = true;
                Vec::new()
            }),
            None => Vec::new(),
        };
        self.board_absent = absent;
        if board_failed {
            self.board.fail(now);
        }
        from_parts(cpu, fan_rpm)
    }
}

fn from_parts(cpu: CpuSample, fan_rpm: Vec<u32>) -> SensorSnapshot {
    SensorSnapshot {
        driver: Some(DriverState::Installed),
        cpu_temperature_c: cpu.temperature_c,
        core_temperatures_c: cpu.core_temperatures_c,
        cpu_power_w: cpu.power_w,
        cpu_clock_mhz: cpu.clock_mhz,
        fan_rpm,
    }
}

/// Leitura sem nenhum valor (driver presente, mas tudo falhou agora).
fn is_empty(snapshot: &SensorSnapshot) -> bool {
    snapshot.cpu_temperature_c.is_none()
        && snapshot.core_temperatures_c.is_empty()
        && snapshot.cpu_power_w.is_none()
        && snapshot.cpu_clock_mhz.is_none()
        && snapshot.fan_rpm.is_empty()
}

/// Se a leitura nova veio vazia e o cache tem até `MAX_AGE`, usa o cache; senão a leitura nova.
fn settle(
    fresh: SensorSnapshot,
    cached: Option<&(Instant, SensorSnapshot)>,
    now: Instant,
) -> SensorSnapshot {
    match cached {
        Some((at, value))
            if is_empty(&fresh) && now.saturating_duration_since(*at) <= MAX_AGE =>
        {
            value.clone()
        }
        _ => fresh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_temperature(celsius: f32) -> SensorSnapshot {
        SensorSnapshot {
            driver: Some(DriverState::Installed),
            cpu_temperature_c: Some(celsius),
            ..SensorSnapshot::default()
        }
    }

    #[test]
    fn empty_reading_serves_the_cache_only_within_three_seconds() {
        let start = Instant::now();
        let cached = (start, with_temperature(60.0));
        let empty = SensorSnapshot {
            driver: Some(DriverState::Installed),
            ..SensorSnapshot::default()
        };
        let within = start + MAX_AGE;
        assert_eq!(settle(empty.clone(), Some(&cached), within), with_temperature(60.0));
        let too_old = start + MAX_AGE + Duration::from_millis(1);
        assert_eq!(settle(empty.clone(), Some(&cached), too_old), empty);
    }

    #[test]
    fn a_fresh_value_always_replaces_the_cache() {
        let start = Instant::now();
        let cached = (start, with_temperature(60.0));
        let fresh = with_temperature(72.0);
        assert_eq!(settle(fresh.clone(), Some(&cached), start), fresh);
    }

    #[test]
    fn slot_waits_before_retrying_a_failed_open() {
        let start = Instant::now();
        let mut slot: Slot<u32> = Slot::default();
        let mut calls = 0;
        assert!(slot.ensure(start, || { calls += 1; None }).is_none());
        let soon = start + Duration::from_secs(10);
        assert!(slot.ensure(soon, || { calls += 1; None }).is_none());
        assert_eq!(calls, 1);
        let later = start + REOPEN_AFTER;
        assert!(slot.ensure(later, || { calls += 1; Some(7) }).is_some());
        assert_eq!(calls, 2);
    }

    #[test]
    fn lease_expiry_drops_cached_values_and_readers() {
        let start = Instant::now();
        let mut monitor = Monitor {
            cached: Some((start, with_temperature(50.0))),
            last_request: Some(start),
            ..Monitor::default()
        };
        monitor.release_if_idle(start + LEASE);
        assert!(monitor.cached.is_some(), "ainda dentro do lease");
        monitor.release_if_idle(start + LEASE + Duration::from_millis(1));
        assert!(monitor.cached.is_none());
    }

    #[test]
    fn missing_driver_reports_only_its_state() {
        let mut monitor = Monitor::default();
        let snapshot = monitor.snapshot(Instant::now(), DriverState::Missing);
        assert_eq!(snapshot.driver, Some(DriverState::Missing));
        assert!(is_empty(&snapshot));
    }
}
