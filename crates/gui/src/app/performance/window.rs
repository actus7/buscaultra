//! Pico e média dos últimos 60 s de uma série, mostrados ao lado do valor atual.

use buscaultra_view::series::Series;

/// Pico e média das amostras válidas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub peak: f32,
    pub avg: f32,
}

/// Pico e média das amostras finitas. Lacunas (`NaN`) não contam. `None` sem amostras.
pub fn window(series: &Series<f32>) -> Option<Window> {
    let (count, sum, peak) = series
        .iter()
        .filter(|v| v.is_finite())
        .fold((0usize, 0.0f32, f32::NEG_INFINITY), |(n, s, m), v| {
            (n + 1, s + v, m.max(v))
        });
    (count > 0).then_some(Window {
        peak,
        avg: sum / count as f32,
    })
}

/// Linha de apoio: "pico 42% · média 18% em 60 s". `None` se a série não existe ou está vazia.
pub fn summary(series: Option<&Series<f32>>, format: fn(f32) -> String) -> Option<String> {
    let w = window(series?)?;
    Some(format!(
        "pico {} · média {} em 60 s",
        format(w.peak),
        format(w.avg)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(values: &[f32]) -> Series<f32> {
        let mut s = Series::new(60);
        values.iter().for_each(|v| s.push(*v));
        s
    }

    #[test]
    fn peak_and_average_skip_gaps() {
        let w = window(&series(&[1.0, f32::NAN, 3.0])).expect("há amostras");
        assert_eq!(
            w,
            Window {
                peak: 3.0,
                avg: 2.0
            }
        );
    }

    #[test]
    fn no_samples_or_only_gaps_has_no_window() {
        assert_eq!(window(&series(&[])), None);
        assert_eq!(window(&series(&[f32::NAN])), None);
    }

    #[test]
    fn summary_formats_peak_and_average() {
        let s = series(&[10.0, 30.0]);
        let text = summary(Some(&s), |v| format!("{v:.0}%"));
        assert_eq!(text.as_deref(), Some("pico 30% · média 20% em 60 s"));
        assert_eq!(summary(None, |v| format!("{v}")), None);
    }
}
