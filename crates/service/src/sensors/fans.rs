//! Conversão do contador de tacômetro dos Nuvoton NCT67xx em RPM. Função pura, sem hardware.

/// Constante do tacômetro: RPM = 1 350 000 / contagem.
const TACH_CLOCK: f64 = 1_350_000.0;
/// Contagem de 13 bits: byte alto são os bits 12:5, byte baixo os bits 4:0.
const COUNT_MASK: u16 = 0x1fff;
/// Contagem máxima do contador de 13 bits: ventoinha parada.
const STOPPED: u16 = 0x1fff;
/// Faixa aceita para uma ventoinha real, em RPM.
const MAX_RPM: f64 = 20_000.0;

/// RPM de uma ventoinha. `None` se parada, sem leitura ou fora da faixa.
pub fn fan_rpm(high: u8, low: u8) -> Option<u32> {
    let count = ((u16::from(high) << 5) | u16::from(low & 31)) & COUNT_MASK;
    if count == 0 || count == STOPPED {
        return None;
    }
    let rpm = TACH_CLOCK / f64::from(count);
    (rpm.is_finite() && rpm <= MAX_RPM).then_some(rpm as u32)
}

/// RPM das ventoinhas que giram, na ordem das leituras (paradas são omitidas).
pub fn running_fans(readings: &[(u8, u8)]) -> Vec<u32> {
    readings
        .iter()
        .filter_map(|&(high, low)| fan_rpm(high, low))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_of_1125_is_1200_rpm() {
        // (1125 >> 5) = 35, (1125 & 31) = 5
        assert_eq!(fan_rpm(35, 5), Some(1200));
    }

    #[test]
    fn stopped_or_zero_counter_has_no_rpm() {
        assert_eq!(fan_rpm(0, 0), None);
        assert_eq!(fan_rpm(0xff, 0x1f), None);
    }

    #[test]
    fn implausible_speed_is_dropped() {
        // contagem 1 -> 1 350 000 rpm, acima do limite
        assert_eq!(fan_rpm(0, 1), None);
    }

    #[test]
    fn running_list_skips_stopped_fans_and_keeps_order() {
        let readings = [(35, 5), (0xff, 0x1f), (0x2d, 0x0a)];
        assert_eq!(running_fans(&readings), vec![1200, 1350000 / 1450]);
    }
}
