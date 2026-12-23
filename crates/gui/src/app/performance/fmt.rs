//! Textos dos detalhes da aba Desempenho, em pt-BR. Valor ausente vira `—`.

use buscaultra_view::format;

const EMPTY: &str = "—";
const SECS_PER_MIN: u64 = 60;
const SECS_PER_HOUR: u64 = 3600;
const SECS_PER_DAY: u64 = 86_400;
const KIB: u64 = 1024;

/// Número com vírgula decimal: `decimal(1.5, 1)` → `"1,5"`.
pub fn decimal(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}

/// Valor opcional formatado, ou `—`.
pub fn opt<T>(value: Option<T>, fmt: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|| EMPTY.into(), fmt)
}

pub fn percent(value: f32) -> String {
    format!("{value:.0}%")
}

/// Taxa em bytes por segundo: `1536` → `"1,5 KB/s"`.
pub fn rate(bytes_per_sec: u64) -> String {
    format!("{}/s", format::size(bytes_per_sec))
}

/// `3050` MHz → `"3,05 GHz"`; abaixo de 1 GHz fica em MHz.
pub fn mhz(mhz: u32) -> String {
    if mhz >= 1000 {
        format!("{} GHz", decimal(f64::from(mhz) / 1000.0, 2))
    } else {
        format!("{mhz} MHz")
    }
}

/// Tamanho de cache em KB: `512` → `"512 KB"`, `8192` → `"8 MB"`.
pub fn cache_kib(kb: u32) -> String {
    format::size(u64::from(kb) * KIB)
}

/// Potência em watts: `12.34` → `"12,3 W"`.
pub fn watts(value: f32) -> String {
    format!("{} W", decimal(f64::from(value), 1))
}

/// Potência em miliwatts (com sinal negativo ao descarregar): `-8500` → `"-8,5 W"`.
pub fn milliwatts(mw: i64) -> String {
    format!("{} W", decimal(mw as f64 / 1000.0, 1))
}

pub fn yes_no(value: bool) -> String {
    if value { "Sim" } else { "Não" }.into()
}

/// Tempo ligado: `93784` s → `"1 d 2 h 3 min"`.
pub fn uptime(secs: u64) -> String {
    let days = secs / SECS_PER_DAY;
    let hours = secs % SECS_PER_DAY / SECS_PER_HOUR;
    let minutes = secs % SECS_PER_HOUR / SECS_PER_MIN;
    if days > 0 {
        format!("{days} d {hours} h {minutes} min")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

/// Minutos restantes de bateria: `135` → `"2 h 15 min"`.
pub fn minutes_left(minutes: u32) -> String {
    format!("{} h {:02} min", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_drops_leading_zero_units() {
        assert_eq!(uptime(59), "0 min");
        assert_eq!(uptime(3 * 3600 + 5 * 60), "3 h 5 min");
        assert_eq!(uptime(93_784), "1 d 2 h 3 min");
    }

    #[test]
    fn mhz_switches_to_ghz_at_one_thousand() {
        assert_eq!(mhz(800), "800 MHz");
        assert_eq!(mhz(3050), "3,05 GHz");
    }

    #[test]
    fn rate_uses_size_units_per_second() {
        assert_eq!(rate(1536), "1,5 KB/s");
    }

    #[test]
    fn missing_value_shows_dash() {
        assert_eq!(opt::<u32>(None, |v| v.to_string()), "—");
        assert_eq!(opt(Some(7u32), |v| v.to_string()), "7");
    }

    #[test]
    fn battery_minutes_pad_the_minute_field() {
        assert_eq!(minutes_left(135), "2 h 15 min");
        assert_eq!(minutes_left(62), "1 h 02 min");
    }
}
