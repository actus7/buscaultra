//! Conversão das leituras de tacômetro (Nuvoton NCT67xx) em RPM. Função pura, sem hardware.

/// Constante do contador de tacômetro dos NCT67xx: RPM = 1 350 000 / contagem.
const TACH_CLOCK_DIVISOR: u32 = 1_350_000;
/// Contagem máxima: ventoinha parada ou leitura inválida.
const TACH_STOPPED: u16 = 0xFFFF;

/// Converte o contador de 16 bits (byte alto, byte baixo) em RPM. `None` se parada ou inválido.
pub fn nuvoton_rpm(high: u8, low: u8) -> Option<u32> {
    let count = u16::from_be_bytes([high, low]);
    if count == 0 || count == TACH_STOPPED {
        return None;
    }
    Some(TACH_CLOCK_DIVISOR / u32::from(count))
}

/// RPM de cada ventoinha válida, na ordem das leituras (ventoinhas paradas são omitidas).
pub fn fan_rpms(readings: &[(u8, u8)]) -> Vec<u32> {
    readings
        .iter()
        .filter_map(|&(high, low)| nuvoton_rpm(high, low))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_counter_to_rpm() {
        // 0x0960 = 2400 -> 1 350 000 / 2400 = 562 rpm
        assert_eq!(nuvoton_rpm(0x09, 0x60), Some(562));
    }

    #[test]
    fn stopped_or_zero_counter_has_no_rpm() {
        assert_eq!(nuvoton_rpm(0x00, 0x00), None);
        assert_eq!(nuvoton_rpm(0xFF, 0xFF), None);
    }

    #[test]
    fn fan_list_skips_stopped_fans_and_keeps_order() {
        let readings = [(0x09, 0x60), (0xFF, 0xFF), (0x0B, 0xB8)];
        assert_eq!(fan_rpms(&readings), vec![562, 450]);
    }
}
