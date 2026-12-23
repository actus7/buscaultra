//! Resumo do intervalo lido: média, pico com horário e total de bytes. Calculado uma vez por leitura.

use buscaultra_sys::history::Bucket;

/// Média das médias por bucket e o maior valor (com o instante do bucket).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub avg: f32,
    pub peak: f32,
    pub peak_at: i64,
}

/// Estatísticas das faixas com amostra. `None` sem nenhuma amostra no intervalo.
pub fn stats(series: &[Option<Bucket>]) -> Option<Stats> {
    let mut sum = 0.0f32;
    let mut count = 0usize;
    let mut peak: Option<(f32, i64)> = None;
    for bucket in series.iter().flatten().filter(|b| b.samples > 0) {
        sum += bucket.avg;
        count += 1;
        if peak.is_none_or(|(max, _)| bucket.max > max) {
            peak = Some((bucket.max, bucket.start_unix));
        }
    }
    let (peak, peak_at) = peak?;
    Some(Stats {
        avg: sum / count as f32,
        peak,
        peak_at,
    })
}

/// Bytes do intervalo: a taxa média de cada bucket vezes a duração do bucket, somados.
pub fn total_bytes(series: &[Option<Bucket>], secs_per_bucket: f64) -> f64 {
    series
        .iter()
        .flatten()
        .map(|b| f64::from(b.avg) * secs_per_bucket)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(start: i64, avg: f32, max: f32, samples: u32) -> Option<Bucket> {
        Some(Bucket {
            start_unix: start,
            avg,
            max,
            samples,
        })
    }

    #[test]
    fn peak_keeps_the_instant_of_the_highest_bucket() {
        let series = [
            bucket(100, 10.0, 20.0, 5),
            None,
            bucket(200, 30.0, 90.0, 5),
            bucket(300, 5.0, 50.0, 1),
        ];
        let got = stats(&series).expect("há amostras");
        assert_eq!(got.peak, 90.0);
        assert_eq!(got.peak_at, 200);
        assert!((got.avg - 15.0).abs() < 1e-4);
    }

    #[test]
    fn empty_or_sampleless_buckets_have_no_stats() {
        assert_eq!(stats(&[None, bucket(1, 0.0, 0.0, 0)]), None);
    }

    #[test]
    fn total_is_average_rate_times_bucket_seconds() {
        let series = [bucket(0, 100.0, 100.0, 1), None, bucket(10, 50.0, 50.0, 1)];
        assert_eq!(total_bytes(&series, 2.0), 300.0);
    }
}
