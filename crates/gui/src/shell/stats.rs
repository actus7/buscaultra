//! Leituras da amostragem para a bandeja e os monitores. Puro: sem Win32, testável.

use std::collections::VecDeque;

use buscaultra_sys::snapshot::Snapshot;
use buscaultra_view::format;

/// Pontos guardados por série (a 1 s, um minuto de traço).
pub const SERIES_LEN: usize = 60;

/// Valores de um instante, já resumidos para os monitores.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub cpu: f32,
    pub memory: f32,
    /// Maior uso entre as GPUs. `None` quando a amostra não trouxe hardware.
    pub gpu: Option<f32>,
    /// Envio mais recebimento de todas as interfaces, em bytes por segundo.
    pub net: Option<u64>,
}

impl Reading {
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        let hardware = snapshot.hardware.as_deref();
        Self {
            cpu: snapshot.cpu.total_percent,
            memory: snapshot.memory.load_percent as f32,
            gpu: hardware.and_then(|h| h.gpus.iter().map(|g| g.busy_percent).reduce(f32::max)),
            net: hardware.map(|h| {
                h.nets
                    .iter()
                    .map(|n| n.sent_bytes_per_sec + n.received_bytes_per_sec)
                    .sum()
            }),
        }
    }
}

/// Últimos `SERIES_LEN` valores. Lacuna = `NaN` (o traço quebra ali).
#[derive(Debug, Clone)]
pub struct Series(VecDeque<f32>);

impl Default for Series {
    fn default() -> Self {
        Self(VecDeque::with_capacity(SERIES_LEN))
    }
}

impl Series {
    pub fn push(&mut self, value: f32) {
        if self.0.len() == SERIES_LEN {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    pub fn values(&self) -> impl Iterator<Item = f32> + '_ {
        self.0.iter().copied()
    }
}

/// Séries que os monitores desenham, mais a última leitura.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub reading: Option<Reading>,
    pub cpu: Series,
    pub memory: Series,
    pub gpu: Series,
    pub net: Series,
}

impl Model {
    pub fn push(&mut self, reading: Reading) {
        self.cpu.push(reading.cpu);
        self.memory.push(reading.memory);
        self.gpu.push(reading.gpu.unwrap_or(f32::NAN));
        self.net
            .push(reading.net.map_or(f32::NAN, |bytes| bytes as f32));
        self.reading = Some(reading);
    }
}

/// `None` vira travessão: a amostra não trouxe o dado.
pub fn percent_text(value: Option<f32>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:.0}%"))
}

pub fn rate_text(bytes_per_sec: Option<u64>) -> String {
    bytes_per_sec.map_or_else(|| "—".into(), |bytes| format!("{}/s", format::size(bytes)))
}

/// Uma linha para a barra de tarefas: `CPU 12%  Mem 54%  GPU 3%  Rede 1,5 MB/s`.
pub fn compact_line(reading: &Reading) -> String {
    format!(
        "CPU {}   Mem {}   GPU {}   Rede {}",
        percent_text(Some(reading.cpu)),
        percent_text(Some(reading.memory)),
        percent_text(reading.gpu),
        rate_text(reading.net)
    )
}

/// Dica do ícone da bandeja.
pub fn tooltip(reading: &Reading) -> String {
    format!(
        "BuscaUltra · CPU {} · Memória {}",
        percent_text(Some(reading.cpu)),
        percent_text(Some(reading.memory))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(cpu: f32) -> Reading {
        Reading {
            cpu,
            memory: 40.0,
            gpu: None,
            net: None,
        }
    }

    #[test]
    fn series_keeps_only_the_last_window() {
        let mut series = Series::default();
        for i in 0..(SERIES_LEN + 5) {
            series.push(i as f32);
        }
        let values: Vec<f32> = series.values().collect();
        assert_eq!(values.len(), SERIES_LEN);
        assert_eq!(values.first(), Some(&5.0));
        assert_eq!(values.last(), Some(&((SERIES_LEN + 4) as f32)));
    }

    #[test]
    fn missing_gpu_and_net_leave_gaps_instead_of_zeros() {
        let mut model = Model::default();
        model.push(reading(10.0));
        assert!(model.gpu.values().next().is_some_and(f32::is_nan));
        assert!(model.net.values().next().is_some_and(f32::is_nan));
        assert_eq!(model.cpu.values().next(), Some(10.0));
    }

    #[test]
    fn texts_use_pt_br_formats_and_dashes_for_missing_values() {
        assert_eq!(percent_text(Some(12.4)), "12%");
        assert_eq!(percent_text(None), "—");
        assert_eq!(rate_text(Some(1536)), "1,5 KB/s");
        assert_eq!(rate_text(None), "—");
        assert_eq!(tooltip(&reading(7.0)), "BuscaUltra · CPU 7% · Memória 40%");
        assert!(compact_line(&reading(7.0)).starts_with("CPU 7%"));
    }
}
