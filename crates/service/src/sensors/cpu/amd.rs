//! AMD Zen por SMN: temperatura de controle (Tctl). Decodificação pura, sem hardware.

/// Registrador SMN da temperatura de controle (Tctl) no nó 0.
pub const TCTL: u32 = 0x59800;

/// Tctl em °C. Bit 19 (ou 0x30000 completo) indica faixa com deslocamento de 49 °C.
pub fn tctl_celsius(raw: u32) -> Option<f32> {
    if raw == 0 || raw == u32::MAX {
        return None;
    }
    let offset = if raw & (1 << 19) != 0 || raw & 0x30000 == 0x30000 {
        49.0
    } else {
        0.0
    };
    let celsius = f64::from(raw >> 21) * 0.125 - offset;
    (-20.0..=150.0).contains(&celsius).then_some(celsius as f32)
}

/// Deslocamento de Tctl de alguns Ryzen 1000/2000 e Threadripper 1900/2900, pelo nome do modelo.
/// Modelos fora da lista não recebem deslocamento.
pub fn tctl_offset(family: u32, brand: &str) -> f32 {
    if family != 0x17 {
        return 0.0;
    }
    if ["1600X", "1700X", "1800X"].iter().any(|s| brand.contains(s)) {
        20.0
    } else if brand.contains("2700X") {
        10.0
    } else if brand.contains("Threadripper 19") || brand.contains("Threadripper 29") {
        27.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tctl_uses_upper_bits_in_eighth_degree_steps() {
        // 480 << 21 -> 60 °C
        assert_eq!(tctl_celsius(480 << 21), Some(60.0));
    }

    #[test]
    fn range_flag_subtracts_49_degrees() {
        // 992 << 21 -> 124 °C; com bit 19 -> 75 °C
        assert_eq!(tctl_celsius((992 << 21) | (1 << 19)), Some(75.0));
    }

    #[test]
    fn empty_or_all_ones_register_is_not_a_reading() {
        assert_eq!(tctl_celsius(0), None);
        assert_eq!(tctl_celsius(u32::MAX), None);
    }

    #[test]
    fn offset_applies_only_to_listed_zen_one_and_two_models() {
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 7 1800X Eight-Core"), 20.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 7 2700X"), 10.0);
        assert_eq!(tctl_offset(0x19, "AMD Ryzen 7 1800X"), 0.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 5 3600"), 0.0);
    }
}
