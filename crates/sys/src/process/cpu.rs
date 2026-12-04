//! CPU por processo a partir do delta de tempos (usuário + kernel), não de ciclos.
//! Motivo: o tempo é o que o próprio processo consumiu e já vem no roster (sem handle por processo).
//! Ciclos (QueryProcessCycleTime) mudam com a frequência do núcleo e exigem handle: ficam de fora.

use std::time::Duration;

const PERCENT_MAX: f64 = 100.0;
const NS_PER_HUNDRED_NS: u128 = 100;

/// Percentual da capacidade total da máquina (todos os núcleos) entre duas amostras, 0.0..=100.0.
/// `delta_100ns` é o tempo de CPU gasto no intervalo `elapsed`. Intervalo zero → 0.
pub fn cpu_percent(delta_100ns: u64, elapsed: Duration, logical_cpus: u32) -> f32 {
    let capacity = elapsed.as_nanos() / NS_PER_HUNDRED_NS * u128::from(logical_cpus);
    if capacity == 0 {
        return 0.0;
    }
    let percent = delta_100ns as f64 * PERCENT_MAX / capacity as f64;
    percent.clamp(0.0, PERCENT_MAX) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_full_core_for_one_second_is_one_hundredth_of_a_quad_core_machine() {
        // 1 s de um núcleo inteiro = 10_000_000 unidades de 100 ns.
        let one_core = 10_000_000;
        assert_eq!(cpu_percent(one_core, Duration::from_secs(1), 4), 25.0);
        assert_eq!(cpu_percent(one_core, Duration::from_secs(1), 1), 100.0);
    }

    #[test]
    fn zero_elapsed_or_zero_cpus_gives_zero_not_a_division_error() {
        assert_eq!(cpu_percent(5, Duration::ZERO, 4), 0.0);
        assert_eq!(cpu_percent(5, Duration::from_secs(1), 0), 0.0);
    }

    #[test]
    fn percent_is_clamped_when_the_delta_exceeds_the_capacity() {
        assert_eq!(cpu_percent(u64::MAX, Duration::from_secs(1), 1), 100.0);
    }
}
