//! `BUSCAULTRA_PERF=1`: mede o tempo de CPU de cada quadro e escreve média,
//! p99 e máximo no stderr a cada [`WINDOW`] quadros. Desligado, custa um `if`.

use std::time::Instant;

const WINDOW: usize = 120;

pub struct Perf {
    on: bool,
    samples: Vec<f32>,
}

impl Perf {
    pub fn new() -> Self {
        Self { on: std::env::var_os("BUSCAULTRA_PERF").is_some(), samples: Vec::with_capacity(WINDOW) }
    }

    pub fn start(&self) -> Option<Instant> {
        self.on.then(Instant::now)
    }

    pub fn end(&mut self, started: Option<Instant>) {
        let Some(t) = started else { return };
        self.samples.push(t.elapsed().as_secs_f32() * 1000.0);
        if self.samples.len() < WINDOW {
            return;
        }
        let (avg, p99, max) = summary(&mut self.samples);
        eprintln!("quadro: média {avg:.2} ms · p99 {p99:.2} ms · máx {max:.2} ms");
        self.samples.clear();
    }
}

/// (média, p99, máximo) em ms; ordena `samples`.
fn summary(samples: &mut [f32]) -> (f32, f32, f32) {
    samples.sort_by(f32::total_cmp);
    let n = samples.len();
    let avg = samples.iter().sum::<f32>() / n as f32;
    let p99 = samples[((n as f32 * 0.99).ceil() as usize).clamp(1, n) - 1];
    (avg, p99, samples[n - 1])
}

#[cfg(test)]
mod tests {
    use super::summary;

    #[test]
    fn summary_reports_average_p99_and_max() {
        let mut s: Vec<f32> = (1..=100).map(|i| i as f32).collect();
        assert_eq!(summary(&mut s), (50.5, 99.0, 100.0));
    }
}
