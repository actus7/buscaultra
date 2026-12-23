//! Dias UTC: o arquivo de cada dia se chama `AAAA-MM-DD.hist`. Conta de dias desde 1970 (algoritmo de Howard Hinnant).

const SECS_PER_DAY: i64 = 86_400;
/// Dias entre 0000-03-01 e 1970-01-01.
const DAYS_TO_EPOCH: i64 = 719_468;
const DAYS_PER_ERA: i64 = 146_097;

/// Dia (contado desde 1970-01-01 UTC) de um instante Unix em segundos.
pub fn day_of(unix_secs: i64) -> i64 {
    unix_secs.div_euclid(SECS_PER_DAY)
}

/// Nome do arquivo do dia: `AAAA-MM-DD.hist`.
pub fn file_name(day: i64) -> String {
    format!("{}.hist", stem(day))
}

/// Dia de um nome de arquivo `AAAA-MM-DD.hist` ou `AAAA-MM-DD.min`. `None` para qualquer outro nome.
pub fn parse_file_name(name: &str) -> Option<i64> {
    let date = name
        .strip_suffix(".hist")
        .or_else(|| name.strip_suffix(".min"))?;
    let year: i64 = date.get(0..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    let day_of_month: i64 = date.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day_of_month) {
        return None;
    }
    let day = days_from_civil(year, month, day_of_month);
    // Confere a forma canônica: "2026-02-30" e "+123-…" não viram dia.
    (stem(day) == date).then_some(day)
}

fn stem(day: i64) -> String {
    let (year, month, day_of_month) = civil_from_days(day);
    format!("{year:04}-{month:02}-{day_of_month:02}")
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + DAYS_TO_EPOCH;
    let era = z.div_euclid(DAYS_PER_ERA);
    let doe = z - era * DAYS_PER_ERA;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * DAYS_PER_ERA + doe - DAYS_TO_EPOCH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_is_day_zero_and_instants_map_to_utc_days() {
        assert_eq!(day_of(0), 0);
        assert_eq!(day_of(86_399), 0);
        assert_eq!(day_of(86_400), 1);
        assert_eq!(day_of(-1), -1);
        assert_eq!(file_name(0), "1970-01-01.hist");
    }

    #[test]
    fn file_names_round_trip_to_the_same_day() {
        for day in [0, 1, 20_000, 20_430, 11_016, -400] {
            assert_eq!(parse_file_name(&file_name(day)), Some(day));
        }
    }

    #[test]
    fn only_canonical_day_names_parse() {
        assert_eq!(parse_file_name("2026-02-30.hist"), None);
        assert_eq!(parse_file_name("2026-13-01.hist"), None);
        assert_eq!(parse_file_name("2026-12-04.idx"), None);
        assert_eq!(parse_file_name("+026-12-04.hist"), None);
        assert_eq!(parse_file_name("2026-12-04.hist.tmp"), None);
        assert_eq!(parse_file_name("2026-12-04.min.tmp"), None);
    }

    #[test]
    fn summary_names_parse_to_the_same_day() {
        assert!(parse_file_name("2026-12-04.min").is_some());
        assert_eq!(parse_file_name("2026-12-04.min"), parse_file_name("2026-12-04.hist"));
    }
}
