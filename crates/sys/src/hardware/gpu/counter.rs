//! Contas puras sobre leituras de GPU, NPU e bateria. Sem chamadas ao Windows.

use std::time::{Duration, Instant};

/// Unidades de `RunningTime` do D3DKMT: 100 ns.
const TICKS_PER_SECOND: f64 = 1e7;
/// Décimos de grau Celsius válidos do D3DKMT (0,1 °C a 200 °C).
const MIN_DECI_CELSIUS: u32 = 1;
const MAX_DECI_CELSIUS: u32 = 2_000;
/// Hz válidos: 1 MHz a 100 GHz; zero significa "não suportado".
const MIN_HZ: u64 = 1_000_000;
const MAX_HZ: u64 = 100_000_000_000;
/// `BatteryLifePercent` e `BatteryLifeTime` usam 255 e `u32::MAX` para "desconhecido".
const UNKNOWN_PERCENT: u8 = 255;
const UNKNOWN_LIFE_SECONDS: u32 = u32::MAX;

/// Último tempo de execução de um nó, com o instante da leitura.
#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct NodeCounter(Option<(i64, Instant)>);

impl NodeCounter {
    /// Percentual de ocupação desde a leitura anterior, 0..=100. `None` na primeira leitura,
    /// sem contador ou com contador que voltou para trás (PID reutilizado, driver reiniciado).
    pub fn sample(&mut self, running: Option<i64>, now: Instant) -> Option<f32> {
        let Some(running) = running.filter(|v| *v >= 0) else {
            self.0 = None;
            return None;
        };
        let (before, at) = self.0.replace((running, now))?;
        let elapsed = now.checked_duration_since(at)?.as_secs_f64();
        let delta = running.checked_sub(before).filter(|v| *v >= 0)?;
        let ticks = elapsed * TICKS_PER_SECOND;
        (ticks > 0.0).then(|| (delta as f64 / ticks * 100.0).min(100.0) as f32)
    }
}

/// Só D0 conhecido é acordado. Desligado (D1 a D3) ou desconhecido não é consultado: uma
/// leitura em D3 acordaria a dGPU.
pub(crate) fn is_asleep(working: Option<bool>) -> bool {
    working != Some(true)
}

/// Um adaptador ligado que o Windows pode desligar só é consultado se teve trabalho
/// neste intervalo ou se a última consulta foi há muito tempo. Consultar um adaptador
/// ocioso o mantém ligado.
pub(crate) fn should_read(
    powers_down: bool,
    worked: bool,
    since_last_read: Option<Duration>,
    idle_read_every: Duration,
) -> bool {
    !powers_down || worked || since_last_read.is_none_or(|age| age >= idle_read_every)
}

/// Hz para MHz; valores fora da faixa viram `None`.
pub(crate) fn mhz(hz: u64) -> Option<u32> {
    (MIN_HZ..=MAX_HZ)
        .contains(&hz)
        .then_some((hz / 1_000_000) as u32)
}

/// Décimos de grau para °C.
pub(crate) fn celsius(deci: u32) -> Option<f32> {
    (MIN_DECI_CELSIUS..=MAX_DECI_CELSIUS)
        .contains(&deci)
        .then_some(deci as f32 / 10.0)
}

/// Décimos de watt para W; zero é "sem leitura".
pub(crate) fn watts(deci: u32) -> Option<f32> {
    (deci > 0).then_some(deci as f32 / 10.0)
}

/// Desgaste em %: quanto a capacidade cheia perdeu em relação à projetada.
pub(crate) fn wear_percent(designed_mwh: u32, full_mwh: u32) -> Option<f32> {
    if designed_mwh == 0 || full_mwh == 0 || full_mwh > designed_mwh {
        return None;
    }
    Some((1.0 - full_mwh as f32 / designed_mwh as f32) * 100.0)
}

/// Carga do sistema (0..=100), ou `None` se desconhecida.
pub(crate) fn charge_percent(raw: u8) -> Option<u8> {
    (raw != UNKNOWN_PERCENT && raw <= 100).then_some(raw)
}

/// Segundos restantes para minutos inteiros; `None` se o Windows não estimou.
pub(crate) fn remaining_minutes(seconds: u32) -> Option<u32> {
    (seconds != UNKNOWN_LIFE_SECONDS).then_some(seconds / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_percent_is_the_running_delta_over_the_wall_interval() {
        let start = Instant::now();
        let mut counter = NodeCounter::default();
        // 0,5 s de trabalho em 1 s de relógio = 50%.
        assert_eq!(counter.sample(Some(0), start), None);
        let half_second = 5_000_000;
        let busy = counter.sample(Some(half_second), start + Duration::from_secs(1));
        assert!((busy.unwrap_or(-1.0) - 50.0).abs() < 0.01);
    }

    #[test]
    fn busy_percent_never_exceeds_100() {
        let start = Instant::now();
        let mut counter = NodeCounter::default();
        counter.sample(Some(0), start);
        let busy = counter.sample(Some(20_000_000), start + Duration::from_secs(1));
        assert_eq!(busy, Some(100.0));
    }

    #[test]
    fn a_counter_that_goes_backwards_restarts_without_a_value() {
        let start = Instant::now();
        let mut counter = NodeCounter::default();
        counter.sample(Some(9_000_000), start);
        let next = start + Duration::from_secs(1);
        assert_eq!(counter.sample(Some(1_000), next), None);
        // Depois de reiniciar, a próxima leitura válida volta a dar valor.
        let later = next + Duration::from_secs(1);
        assert!(counter.sample(Some(2_000), later).is_some());
    }

    #[test]
    fn a_missing_counter_clears_the_baseline() {
        let start = Instant::now();
        let mut counter = NodeCounter::default();
        counter.sample(Some(0), start);
        assert_eq!(counter.sample(None, start + Duration::from_secs(1)), None);
        assert_eq!(
            counter.sample(Some(5_000_000), start + Duration::from_secs(2)),
            None
        );
    }

    #[test]
    fn a_device_in_d3_is_asleep_and_one_in_d0_is_not() {
        assert!(is_asleep(Some(false)));
        assert!(!is_asleep(Some(true)));
    }

    #[test]
    fn an_unknown_state_is_never_read() {
        assert!(is_asleep(None));
    }

    #[test]
    fn an_idle_adapter_that_powers_down_is_read_only_now_and_then() {
        let every = Duration::from_secs(20);
        assert!(should_read(
            false,
            false,
            Some(Duration::from_secs(1)),
            every
        ));
        assert!(should_read(true, true, Some(Duration::from_secs(1)), every));
        assert!(!should_read(
            true,
            false,
            Some(Duration::from_secs(5)),
            every
        ));
        assert!(should_read(
            true,
            false,
            Some(Duration::from_secs(20)),
            every
        ));
        assert!(should_read(true, false, None, every));
    }

    #[test]
    fn frequencies_convert_to_whole_mhz_and_reject_zero() {
        assert_eq!(mhz(1_500_000_000), Some(1500));
        assert_eq!(mhz(0), None);
    }

    #[test]
    fn temperatures_and_power_reject_sentinels() {
        assert_eq!(celsius(655), Some(65.5));
        assert_eq!(celsius(0), None);
        assert_eq!(celsius(60_000), None);
        assert_eq!(watts(0), None);
        assert_eq!(watts(125), Some(12.5));
    }

    #[test]
    fn wear_compares_full_charge_with_the_designed_capacity() {
        let wear = wear_percent(50_000, 45_000).unwrap_or(-1.0);
        assert!((wear - 10.0).abs() < 0.001);
        assert_eq!(wear_percent(50_000, 0), None);
        assert_eq!(wear_percent(0, 45_000), None);
        assert_eq!(wear_percent(45_000, 50_000), None);
    }

    #[test]
    fn unknown_battery_values_are_none() {
        assert_eq!(charge_percent(255), None);
        assert_eq!(charge_percent(101), None);
        assert_eq!(charge_percent(80), Some(80));
        assert_eq!(remaining_minutes(u32::MAX), None);
        assert_eq!(remaining_minutes(3_660), Some(61));
    }
}
