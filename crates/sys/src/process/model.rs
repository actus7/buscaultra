//! Tipos públicos de processo. CONGELADOS pelo arquiteto: mudar só com acordo entre times.

use std::sync::Arc;

/// Identidade de uma instância de processo. `birth` é o horário de criação (FILETIME, 100 ns).
/// PID sozinho não basta: o Windows reutiliza PIDs. Toda ação compara as duas partes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessKey {
    pub pid: u32,
    pub birth: u64,
}

/// Grupo de exibição, derivado dos fatos (ver `Process::category`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    /// Tem janela de nível superior visível.
    App,
    /// Sem janela e não é do sistema.
    Background,
    /// Conta de serviço do sistema (SYSTEM, LOCAL/NETWORK SERVICE) ou sessão 0.
    Windows,
}

/// Linha do roster. Tudo aqui vem do sampler (barato, a cada amostra).
/// Caminho, linha de comando, versão e prioridade ficam em `ProcessFacts` (sob demanda).
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub key: ProcessKey,
    pub parent_pid: u32,
    /// Nome do executável, ex.: `explorer.exe`.
    pub name: Arc<str>,
    pub session_id: u32,
    /// `DOMÍNIO\usuário`; `None` enquanto a conta não foi resolvida (cache por SID).
    pub user: Option<Arc<str>>,
    /// Conta de sistema ou sessão 0 (ver `Category::Windows`).
    pub system: bool,
    /// Tem janela de nível superior visível (EnumWindows → PID).
    pub has_window: bool,
    /// Percentual da capacidade total da máquina, 0.0..=100.0.
    pub cpu_percent: f32,
    /// Tempo de CPU acumulado, ms.
    pub cpu_time_ms: u64,
    /// Memória privada (o que o Gerenciador de Tarefas chama de "Memória").
    pub private_bytes: u64,
    pub working_set_bytes: u64,
    pub threads: u32,
    pub handles: u32,
    /// Leitura + escrita acumuladas em disco (contadores do SO), bytes.
    pub disk_total_bytes: u64,
    /// Taxa de disco (leitura + escrita) entre duas amostras, bytes/s. Calculada por `process/io.rs`.
    pub disk_bytes_per_sec: u64,
    /// Taxa de rede do processo, bytes/s. `None` = sem dado (exige admin/serviço, ver `process/io.rs`).
    pub net_bytes_per_sec: Option<u64>,
    /// Uso da GPU pelo processo, 0.0..=100.0. `None` = sem dado (`process/gpu.rs`).
    pub gpu_percent: Option<f32>,
    /// Memória de GPU usada pelo processo, bytes. `None` = sem dado.
    pub gpu_memory_bytes: Option<u64>,
}

impl Process {
    /// Categoria de exibição: App > Windows > Segundo plano.
    pub fn category(&self) -> Category {
        if self.has_window {
            Category::App
        } else if self.system {
            Category::Windows
        } else {
            Category::Background
        }
    }
}

/// Fatos caros, lidos sob demanda e guardados em cache por `ProcessKey`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessFacts {
    /// Caminho completo do executável.
    pub image_path: Option<String>,
    pub command_line: Option<String>,
    /// Descrição do arquivo (version resource) ou nome do produto.
    pub description: Option<String>,
    pub company: Option<String>,
    pub version: Option<String>,
    /// `x64` | `x86` | `arm64` | `arm`.
    pub architecture: Option<&'static str>,
    /// Processo elevado (token com administrador).
    pub elevated: Option<bool>,
    pub priority: Option<PriorityClass>,
    /// EcoQoS ligado (modo eficiência).
    pub efficiency_mode: bool,
}

/// Classe de prioridade do processo (`SetPriorityClass`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityClass {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
}

/// Prioridade de I/O (`ProcessIoPriority`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IoPriority {
    VeryLow,
    Low,
    Normal,
}

/// Prioridade de memória, 0 (mais baixa) a 7 (mais alta).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPriority(pub u8);
