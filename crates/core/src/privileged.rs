//! Tipos de fio das operações privilegiadas (serviço SYSTEM).
//!
//! Ficam no core, sem dependência de `buscaultra-sys`: o serviço converte
//! estes tipos para os do `sys` (ver `crates/service/src/ops.rs`). Mudar um
//! campo daqui exige subir `PROTOCOL_VERSION`.

use serde::{Deserialize, Serialize};

/// Processo alvo: PID mais horário de criação. O serviço revalida os dois
/// antes de agir, para nunca atingir um PID reutilizado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRef {
    pub pid: u32,
    pub birth: u64,
}

/// Classe de prioridade de processo (mesma escala do Gerenciador de Tarefas).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityLevel {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
}

/// Ação sobre um serviço do Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceOp {
    Start,
    Stop,
    Restart,
}

/// Tipo de inicialização de um serviço.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStartKind {
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
}

/// Motivo estruturado de uma falha de ação. A `detail` é a mensagem em pt-BR
/// para a interface; o `kind` decide o comportamento (ex.: `AccessDenied` faz
/// a interface refazer a ação pelo serviço).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionError {
    pub kind: ActionErrorKind,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionErrorKind {
    /// O Windows negou o acesso: a interface pode pedir ao serviço.
    AccessDenied,
    /// O processo/serviço não existe mais.
    NotFound,
    /// PID reutilizado (horário de criação diferente) ou estado mudou.
    Changed,
    /// Recusado por segurança (crítico, protegido, o próprio app ou serviço).
    Refused,
    /// Serviço inacessível, desatualizado ou sem autorização para o chamador.
    Unavailable,
    /// Passou do limite de tempo.
    Timeout,
    /// Pedido inválido (campos fora da faixa, tamanho, nome proibido).
    Invalid,
    /// Não existe nesta versão do Windows ou nesta configuração.
    Unsupported,
    /// Outra falha de API do Windows.
    Failed,
}

impl ActionError {
    pub fn new(kind: ActionErrorKind, detail: impl Into<String>) -> Self {
        Self { kind, detail: detail.into() }
    }
}

/// Uma conexão de rede de um processo com taxa de tráfego (bytes/s).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProcessNetwork {
    pub pid: u32,
    pub sent_per_sec: u64,
    pub received_per_sec: u64,
}

/// Rede por processo coletada pelo serviço (ETW). `age_ms` = idade da amostra.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub processes: Vec<ProcessNetwork>,
    pub age_ms: u64,
}

/// Detalhes de um disco físico (SMART/NVMe). Campos ausentes = não suportado.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DiskDetails {
    pub index: u32,
    pub model: String,
    pub temperature_c: Option<f32>,
    pub health: Option<String>,
}

/// Estado do driver de sensores (PawnIO).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverState {
    /// Não instalado: sensores que dependem dele ficam sem valor.
    Missing,
    /// Instalado e carregado com os módulos assinados.
    Installed,
    /// Instalado, mas o Windows bloqueou o carregamento.
    Blocked,
}

/// Leituras de sensores de CPU/placa feitas pelo serviço. `None` = sem driver ou sem suporte.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SensorSnapshot {
    pub driver: Option<DriverState>,
    /// Temperatura do pacote (Intel) ou Tctl (AMD).
    pub cpu_temperature_c: Option<f32>,
    /// Temperatura de cada núcleo lógico lido (Intel). Vazio = sem leitura por núcleo.
    #[serde(default)]
    pub core_temperatures_c: Vec<f32>,
    pub cpu_power_w: Option<f32>,
    pub cpu_clock_mhz: Option<u32>,
    /// RPM das ventoinhas que estão girando (paradas ficam de fora).
    pub fan_rpm: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverStatus {
    pub state: DriverState,
    pub version: Option<String>,
}

/// Situação da troca do Gerenciador de Tarefas (IFEO em `taskmgr.exe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskManagerState {
    /// O Gerenciador original é o que abre.
    Default,
    /// O BuscaUltra substitui o Gerenciador.
    Replaced,
    /// Outro programa já usa o IFEO do `taskmgr.exe`: não é mexido.
    Foreign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskManagerStatus {
    pub state: TaskManagerState,
}

/// Início como administrador sem UAC (tarefa do Agendador por conta).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminStartupStatus {
    pub enabled: bool,
}

/// Um processo que mantém um arquivo aberto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandleHolder {
    pub pid: u32,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandleReport {
    pub holders: Vec<HandleHolder>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_error_wire_format_is_snake_case() {
        let json = serde_json::to_string(&ActionError::new(ActionErrorKind::AccessDenied, "negado")).unwrap();
        assert_eq!(json, r#"{"kind":"access_denied","detail":"negado"}"#);
    }
}
