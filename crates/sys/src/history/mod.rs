//! Histórico de desempenho: uma amostra a cada 5 s, gravada em arquivo binário por dia UTC.
//!
//! Dias brutos (5 s) por 7 dias; depois compactados para 1 min (miniz_oxide). Retenção por dias e bytes.
//! A gravação roda na thread de amostragem (`recorder`); a leitura por intervalo (`series`, `top_processes`)
//! roda em thread de fundo, por quem chama.

mod calendar;
mod compact;
mod file;
pub mod frame;
mod query;
pub mod recorder;
mod sample;
#[cfg(test)]
mod testing;

pub use frame::{Bucket, FRAME_SECS, Frame, Metric, Range, TopProcess};
pub use query::{METRICS, Report, report};
pub use recorder::{HistoryRecorder, default_dir, open_default, process_key};

/// Limites de retenção vindos das preferências (padrão: 30 dias e 2 GiB).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub days: u32,
    pub max_bytes: u64,
}
