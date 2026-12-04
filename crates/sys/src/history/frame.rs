//! Tipos compartilhados do histórico: a amostra gravada, o processo que pesou e o intervalo consultado.

/// Segundos entre duas amostras gravadas.
pub const FRAME_SECS: i64 = 5;

/// Processo que pesou numa amostra. `key` identifica o processo (pid + hora de criação) para saber
/// se ele ainda vive ao abrir a aba.
#[derive(Debug, Clone, PartialEq)]
pub struct TopProcess {
    pub key: u64,
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub disk_bytes_per_sec: u64,
}

/// Uma amostra de 5 s: CPU, memória, disco, rede e GPU agregados, e os processos que mais pesaram
/// (top N por CPU, memória e disco numa lista só; a aba ordena).
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Início da amostra em segundos Unix (UTC).
    pub unix_secs: i64,
    pub cpu_percent: f32,
    pub memory_percent: f32,
    pub disk_bytes_per_sec: u64,
    pub net_bytes_per_sec: u64,
    /// `None` quando não há GPU ou a leitura falhou.
    pub gpu_percent: Option<f32>,
    pub top: Vec<TopProcess>,
}

/// Série mostrada nos gráficos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

impl Metric {
    /// Valor da métrica na amostra; `None` = sem dado (ex.: GPU ausente).
    pub fn value(self, frame: &Frame) -> Option<f32> {
        match self {
            Self::Cpu => Some(frame.cpu_percent),
            Self::Memory => Some(frame.memory_percent),
            Self::Disk => Some(frame.disk_bytes_per_sec as f32),
            Self::Network => Some(frame.net_bytes_per_sec as f32),
            Self::Gpu => frame.gpu_percent,
        }
    }
}

/// Intervalo consultado em segundos Unix (UTC), `[from_unix, to_unix)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub from_unix: i64,
    pub to_unix: i64,
}

/// Um bucket da série reduzida: média e máximo das amostras no intervalo.
/// A série guarda `Option<Bucket>`: `None` = lacuna (nenhuma amostra gravada).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bucket {
    pub start_unix: i64,
    pub avg: f32,
    pub max: f32,
    pub samples: u32,
}
