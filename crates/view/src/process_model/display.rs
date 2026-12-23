//! Como um processo aparece: nome amigável e intensidade de "calor" das células de uso.

/// Descrição do arquivo (FileDescription) quando existe; senão o nome do executável sem `.exe`.
pub fn friendly_name(description: Option<&str>, image: &str) -> String {
    match description.map(str::trim).filter(|d| !d.is_empty()) {
        Some(text) => text.to_owned(),
        None => image.strip_suffix(".exe").or_else(|| image.strip_suffix(".EXE")).unwrap_or(image).to_owned(),
    }
}

/// Intensidade de 0 a 1 de `value` em relação a `scale` (o maior valor visível). Valores
/// inválidos (escala zero, NaN, negativos) dão 0; acima da escala dá 1.
pub fn heat(value: f32, scale: f32) -> f32 {
    if scale.is_nan() || scale <= 0.0 || !value.is_finite() {
        return 0.0;
    }
    (value / scale).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_name_prefers_the_file_description() {
        assert_eq!(friendly_name(Some("  Google Chrome "), "chrome.exe"), "Google Chrome");
    }

    #[test]
    fn friendly_name_falls_back_to_the_image_without_extension() {
        assert_eq!(friendly_name(None, "svchost.exe"), "svchost");
        assert_eq!(friendly_name(Some("   "), "Notepad.EXE"), "Notepad");
        assert_eq!(friendly_name(None, "sem-extensao"), "sem-extensao");
    }

    #[test]
    fn heat_is_proportional_and_clamped_to_the_unit_range() {
        assert_eq!(heat(50.0, 100.0), 0.5);
        assert_eq!(heat(300.0, 100.0), 1.0);
        assert_eq!(heat(-5.0, 100.0), 0.0);
        assert_eq!(heat(f32::NAN, 100.0), 0.0);
    }

    #[test]
    fn heat_is_zero_without_a_usable_scale() {
        assert_eq!(heat(10.0, 0.0), 0.0);
        assert_eq!(heat(10.0, -1.0), 0.0);
        assert_eq!(heat(10.0, f32::NAN), 0.0);
    }
}
