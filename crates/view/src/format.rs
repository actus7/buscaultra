//! Formatação pt-BR (números, tamanhos, datas) e trechos destacados.

use std::sync::OnceLock;

/// `1234567` → `"1.234.567"`.
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// `1536` → `"1,5 KB"`: uma casa decimal abaixo de 10, sem zeros à direita.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    let tenths = (v * 10.0).round() as u64;
    let text = if v < 10.0 && !tenths.is_multiple_of(10) {
        format!("{},{}", tenths / 10, tenths % 10)
    } else {
        count(v.round() as usize)
    };
    format!("{text} {}", UNITS[unit])
}

fn tz() -> &'static jiff::tz::TimeZone {
    static TZ: OnceLock<jiff::tz::TimeZone> = OnceLock::new();
    TZ.get_or_init(jiff::tz::TimeZone::system)
}

/// ms Unix no fuso local; 0 ou inválido → `None`.
fn local(ms: i64) -> Option<jiff::Zoned> {
    if ms <= 0 {
        return None;
    }
    jiff::Timestamp::from_millisecond(ms).ok().map(|t| t.to_zoned(tz().clone()))
}

/// ms Unix → `"03/12/2026 10:44"` no fuso local (0 = desconhecido → vazio).
pub fn date(ms: i64) -> String {
    local(ms).map(|z| z.strftime("%d/%m/%Y %H:%M").to_string()).unwrap_or_default()
}

/// Dia de hoje no fuso local. Calcule uma vez por quadro e passe a `date_short`.
pub fn today() -> jiff::civil::Date {
    jiff::Zoned::now().with_time_zone(tz().clone()).date()
}

/// Lista: `"Hoje 10:12"`, `"Ontem 09:40"` ou `"12/11/2026"` (a data completa fica no painel).
pub fn date_short(ms: i64, today: jiff::civil::Date) -> String {
    let Some(z) = local(ms) else {
        return String::new();
    };
    let day = z.date();
    if day == today {
        z.strftime("Hoje %H:%M").to_string()
    } else if today.yesterday().is_ok_and(|y| y == day) {
        z.strftime("Ontem %H:%M").to_string()
    } else {
        z.strftime("%d/%m/%Y").to_string()
    }
}

/// Extensão em minúsculas (`"Foto.JPG"` → `"jpg"`; sem ponto ou `.oculto` → `""`).
pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// Trechos `[início, fim)` (bytes) de `text` que casam com os termos (já em minúsculas),
/// ordenados e sem sobreposição.
pub fn marks(text: &str, terms: &[String]) -> Vec<(usize, usize)> {
    let lower = text.to_lowercase();
    // Se a caixa baixa muda o tamanho (ex.: "İ"), os índices não batem: sem destaque.
    if terms.is_empty() || lower.len() != text.len() {
        return Vec::new();
    }
    let mut found: Vec<(usize, usize)> = terms
        .iter()
        .filter(|t| !t.is_empty())
        .flat_map(|t| lower.match_indices(t.as_str()).map(|(i, m)| (i, i + m.len())))
        .filter(|&(s, e)| text.is_char_boundary(s) && text.is_char_boundary(e))
        .collect();
    found.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(found.len());
    for (s, e) in found {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_dates_are_relative_to_today() {
        let today = jiff::civil::date(2026, 12, 3);
        let at = |d: jiff::civil::Date, h: i8, m: i8| d.at(h, m, 0, 0).to_zoned(tz().clone()).unwrap().timestamp().as_millisecond();
        assert_eq!(date_short(at(today, 10, 12), today), "Hoje 10:12");
        assert_eq!(date_short(at(jiff::civil::date(2026, 12, 2), 9, 40), today), "Ontem 09:40");
        assert_eq!(date_short(at(jiff::civil::date(2026, 11, 12), 8, 0), today), "12/11/2026");
        assert_eq!(date_short(0, today), "");
    }

    #[test]
    fn count_groups_thousands_with_dots() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1000), "1.000");
        assert_eq!(count(6_750_000), "6.750.000");
    }

    #[test]
    fn size_uses_comma_and_drops_trailing_zero() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1024), "1 KB");
        assert_eq!(size(1536), "1,5 KB");
        assert_eq!(size(50 * 1024 * 1024), "50 MB");
        assert_eq!(size(1023 * 1024), "1.023 KB");
    }

    #[test]
    fn ext_of_ignores_dotfiles() {
        assert_eq!(ext_of("Foto.JPG"), "jpg");
        assert_eq!(ext_of(".gitignore"), "");
        assert_eq!(ext_of("LEIAME"), "");
    }

    #[test]
    fn marks_are_case_insensitive_sorted_and_merged() {
        let terms = vec!["ab".to_string(), "bc".to_string()];
        assert_eq!(marks("xABCx abx", &terms), vec![(1, 4), (6, 8)]);
        assert!(marks("nada", &terms).is_empty());
    }

    #[test]
    fn date_is_empty_for_unknown() {
        assert_eq!(date(0), "");
        assert_eq!(date(1_700_000_000_000).len(), 16);
    }
}
