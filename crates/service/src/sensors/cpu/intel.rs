//! Intel por MSR: temperatura DTS (por núcleo e pacote), potência RAPL e clock.
//! Só leitura de registradores arquiteturais; decodificação pura, sem hardware.

/// IA32_THERM_STATUS: temperatura digital do núcleo (bit 31 válido, bits 22:16 leitura).
pub const THERM_STATUS: u32 = 0x19C;
/// MSR_TEMPERATURE_TARGET: TjMax nos bits 23:16.
pub const TJ_TARGET: u32 = 0x1A2;
/// IA32_PACKAGE_THERM_STATUS: temperatura do pacote.
pub const PACKAGE_THERM_STATUS: u32 = 0x1B1;
/// IA32_PERF_STATUS: razão atual nos bits 15:8.
pub const PERF_STATUS: u32 = 0x198;
/// MSR_RAPL_POWER_UNIT: unidade de energia nos bits 12:8.
pub const RAPL_POWER_UNIT: u32 = 0x606;
/// MSR_PKG_ENERGY_STATUS: contador de energia do pacote (32 bits úteis).
pub const PKG_ENERGY_STATUS: u32 = 0x611;
/// Clock de referência do Intel Core (BCLK), em MHz.
const BUS_MHZ: u32 = 100;

/// Faixa aceita para TjMax, em °C.
const TJ_RANGE: std::ops::RangeInclusive<u32> = 50..=125;

/// TjMax (°C) a partir de MSR_TEMPERATURE_TARGET. `None` se fora da faixa.
pub fn tj_max(target_msr: u64) -> Option<u32> {
    let value = ((target_msr >> 16) & 0xff) as u32;
    TJ_RANGE.contains(&value).then_some(value)
}

/// Temperatura de um núcleo ou pacote: TjMax menos a leitura digital, se o bit de validade estiver ligado.
pub fn temperature(status: u64, tj_max: u32) -> Option<f32> {
    if status & (1 << 31) == 0 {
        return None;
    }
    let celsius = f64::from(tj_max) - f64::from(((status >> 16) & 0x7f) as u32);
    (-20.0..=125.0).contains(&celsius).then_some(celsius as f32)
}

/// Unidade de energia (J por contagem) a partir de MSR_RAPL_POWER_UNIT.
/// Modelos Atom de baixo consumo usam unidade fixa de microjoules.
pub fn energy_unit(unit_msr: u64, atom_low_power: bool) -> f64 {
    let exponent = ((unit_msr >> 8) & 0x1f) as u32;
    let scale = (1u64 << exponent) as f64;
    if atom_low_power {
        1e-6 * scale
    } else {
        1.0 / scale
    }
}

/// Clock aproximado em MHz: razão de PERF_STATUS vezes o BCLK. `None` se a razão for absurda.
pub fn clock_mhz(perf_status: u64) -> Option<u32> {
    let ratio = ((perf_status >> 8) & 0xff) as u32;
    (1..=100).contains(&ratio).then_some(ratio * BUS_MHZ)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tj_max_is_read_from_bits_23_to_16_and_checked() {
        assert_eq!(tj_max(100 << 16), Some(100));
        assert_eq!(tj_max(0), None);
        assert_eq!(tj_max(200 << 16), None);
    }

    #[test]
    fn temperature_is_tj_max_minus_digital_readout_when_valid() {
        let status = (1u64 << 31) | (30 << 16);
        assert_eq!(temperature(status, 100), Some(70.0));
        assert_eq!(temperature(30 << 16, 100), None);
    }

    #[test]
    fn power_unit_scales_energy_and_atom_uses_microjoules() {
        assert_eq!(energy_unit(16 << 8, false), 1.0 / 65536.0);
        assert_eq!(energy_unit(16 << 8, true), 0.065536);
    }

    #[test]
    fn clock_is_ratio_times_bus_clock_within_limits() {
        assert_eq!(clock_mhz(43 << 8), Some(4300));
        assert_eq!(clock_mhz(0), None);
        assert_eq!(clock_mhz(127 << 8), None);
    }
}
