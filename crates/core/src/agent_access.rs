//! Permissões das ferramentas MCP por agente de IA. Puro: só tipos e regras.
//!
//! Cada agente tem um nível escolhido pelo dono:
//! - `leitura`: só consultas; ações são negadas;
//! - `confirmar`: ações esperam o ok do dono na janela do BuscaUltra (padrão, inclusive
//!   para agente desconhecido);
//! - `total`: ações executam direto.
//!
//! Quem decide é o serviço (`service/src/agent_access.rs`), que guarda a política e os
//! pedidos pendentes. Em qualquer nível, o registro guarda o que foi executado ou negado.
//!
//! Limites honestos: isto protege contra um agente induzido a erro. Não protege contra um
//! programa malicioso que já roda como o usuário (ele pode falar com o pipe ou fazer a
//! ação sem passar pelo `bu.exe`). E o nome do agente é o que ele declara em
//! `clientInfo.name`: um agente pode se apresentar como outro.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agents;

/// Nome do agente quando ele não informa `clientInfo.name` (ou só manda caracteres sem letra/dígito).
pub const UNKNOWN_AGENT: &str = "desconhecido";
/// Tamanho máximo do nome normalizado do agente.
pub const MAX_AGENT_CHARS: usize = 64;

/// Nível de permissão de um agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Level {
    /// Só consultas.
    #[serde(rename = "leitura")]
    Read,
    /// Ações esperam o ok do dono.
    #[serde(rename = "confirmar")]
    #[default]
    Confirm,
    /// Ações executam direto.
    #[serde(rename = "total")]
    Full,
}

/// Classe de uma ferramenta. Vem das annotations MCP (ver [`Class::from_hints`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Class {
    /// Só lê; nunca pede permissão.
    #[serde(rename = "consulta")]
    Query,
    /// Altera algo que dá para desfazer.
    #[serde(rename = "reversivel")]
    ReversibleAction,
    /// Apaga ou tira algo do lugar. Sempre pede confirmação fora do nível `total`.
    #[serde(rename = "destrutiva")]
    DestructiveAction,
}

impl Class {
    /// `readOnlyHint` manda na consulta; sem ele, `destructiveHint` separa as ações.
    pub fn from_hints(read_only: bool, destructive: bool) -> Self {
        match (read_only, destructive) {
            (true, _) => Class::Query,
            (false, true) => Class::DestructiveAction,
            (false, false) => Class::ReversibleAction,
        }
    }
}

/// O que o serviço faz com um pedido, dado o nível e a classe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Confirm,
    Deny,
}

pub fn decide(level: Level, class: Class) -> Decision {
    match (class, level) {
        (Class::Query, _) | (_, Level::Full) => Decision::Allow,
        (_, Level::Confirm) => Decision::Confirm,
        (_, Level::Read) => Decision::Deny,
    }
}

/// Nome que o agente declara no MCP quando ele não é o id nem o nome usados em `agents`.
/// Um nome novo fora daqui não perde nada: vira um slug próprio, com o nível padrão.
const ALIASES: &[(&str, &str)] = &[
    ("claudeai", "claude-desktop"),
    ("codexmcpclient", "codex"),
    ("cursorvscode", "cursor"),
    ("visualstudiocode", "vscode"),
    ("visualstudiocodeinsiders", "vscode"),
    ("geminiclimcpclient", "gemini"),
    ("windsurfclient", "windsurf"),
];

/// Nome do agente a partir de `clientInfo.name`. Ignora maiúsculas, espaços e pontuação:
/// "Claude Code" e "claude-code" viram o id `claude-code` de `agents`. Outro nome vira um
/// slug (ex.: "Meu Agente" -> "meu-agente"), limitado a [`MAX_AGENT_CHARS`].
pub fn normalize_agent(client_name: &str) -> String {
    let compact = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let key = compact(client_name);
    if key.is_empty() {
        return UNKNOWN_AGENT.into();
    }
    if let Some(id) = agents::ids().find(|id| compact(id) == key) {
        return id.into();
    }
    if let Some((_, id)) = ALIASES.iter().find(|(alias, _)| *alias == key) {
        return (*id).into();
    }
    let slug = client_name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-");
    slug.chars().take(MAX_AGENT_CHARS).collect()
}

/// Política: nível por agente. Quem não está no mapa usa o padrão (`confirmar`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Chave: nome normalizado do agente ([`normalize_agent`]).
    #[serde(default)]
    pub agents: BTreeMap<String, Level>,
}

impl Policy {
    pub fn level(&self, agent: &str) -> Level {
        self.agents.get(agent).copied().unwrap_or_default()
    }
}

/// Pedido de uma ação, aberto pelo `bu mcp` antes de executar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessRequest {
    pub agent: String,
    pub tool: String,
    pub class: Class,
    /// Texto legível para o dono, ex.: "Mover 3 arquivos para a Lixeira".
    pub summary: String,
    /// Argumentos em JSON. A aprovação vale só para este texto exato (mesma ordem de chaves).
    pub args: String,
}

/// Resposta a um pedido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Verdict {
    /// Pode executar. Uma aprovação vale uma única vez.
    Allowed,
    Denied { reason: String },
    /// Aguardando o dono. Repetir o mesmo pedido (ou esperar este `id`) acompanha o mesmo pedido.
    Pending { id: u64 },
}

/// Pedido pendente, para a interface listar e o dono decidir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingInfo {
    pub id: u64,
    pub agent: String,
    pub tool: String,
    pub class: Class,
    pub summary: String,
    /// Argumentos completos em JSON: o resumo é cortado, e o dono precisa ver tudo o que aprova.
    #[serde(default)]
    pub args: String,
    pub age_secs: u64,
}

/// Desfecho registrado no histórico.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// O dono aprovou.
    Approved,
    /// Negado pela política ou pelo dono, ou fila cheia.
    Denied,
    /// Sem resposta do dono no prazo.
    Expired,
    /// Executou com sucesso.
    Executed,
    /// Executou e falhou (ou não pôde executar).
    Failed,
}

/// Uma linha do registro de ações (JSON por linha).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Momento em ms desde a época Unix. O serviço preenche ao gravar.
    #[serde(default)]
    pub at_ms: i64,
    pub agent: String,
    pub tool: String,
    pub class: Class,
    pub outcome: Outcome,
    pub summary: String,
    #[serde(default)]
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table_follows_the_level() {
        use Class::*;
        use Level::*;
        for class in [Query, ReversibleAction, DestructiveAction] {
            assert_eq!(decide(Full, class), Decision::Allow, "total executa direto");
        }
        assert_eq!(decide(Read, Query), Decision::Allow, "consulta é sempre permitida");
        assert_eq!(decide(Confirm, Query), Decision::Allow, "consulta nunca pede confirmação");
        assert_eq!(decide(Confirm, ReversibleAction), Decision::Confirm);
        assert_eq!(decide(Confirm, DestructiveAction), Decision::Confirm);
        assert_eq!(decide(Read, ReversibleAction), Decision::Deny);
        assert_eq!(decide(Read, DestructiveAction), Decision::Deny);
    }

    #[test]
    fn unknown_agent_defaults_to_confirm() {
        let policy = Policy::default();
        assert_eq!(policy.level("qualquer-coisa"), Level::Confirm);
        assert_eq!(Level::default(), Level::Confirm);
    }

    #[test]
    fn class_comes_from_annotation_hints() {
        assert_eq!(Class::from_hints(true, false), Class::Query);
        assert_eq!(Class::from_hints(false, false), Class::ReversibleAction);
        assert_eq!(Class::from_hints(false, true), Class::DestructiveAction);
    }

    #[test]
    fn known_agent_names_match_the_ids_of_agents() {
        assert_eq!(normalize_agent("claude-code"), "claude-code");
        assert_eq!(normalize_agent("Claude Code"), "claude-code");
        assert_eq!(normalize_agent("  CURSOR "), "cursor");
        assert_eq!(normalize_agent("VS Code"), "vscode");
        assert_eq!(normalize_agent("codex-mcp-client"), "codex");
        assert_eq!(normalize_agent("Visual Studio Code"), "vscode");
        assert!(ALIASES.iter().all(|(_, id)| agents::ids().any(|known| known == *id)));
    }

    #[test]
    fn other_names_become_slugs_and_empty_names_are_unknown() {
        assert_eq!(normalize_agent("Meu Agente v2"), "meu-agente-v2");
        assert_eq!(normalize_agent(""), UNKNOWN_AGENT);
        assert_eq!(normalize_agent("   ---  "), UNKNOWN_AGENT);
        assert_eq!(normalize_agent("日本語").as_str(), UNKNOWN_AGENT);
        assert!(normalize_agent(&"a".repeat(200)).chars().count() <= MAX_AGENT_CHARS);
    }

    #[test]
    fn policy_wire_format_uses_portuguese_levels() {
        let mut policy = Policy::default();
        policy.agents.insert("cursor".into(), Level::Full);
        let json = serde_json::to_string(&policy).unwrap();
        assert_eq!(json, r#"{"agents":{"cursor":"total"}}"#);
        let back: Policy = serde_json::from_str(r#"{"agents":{"codex":"leitura"}}"#).unwrap();
        assert_eq!(back.level("codex"), Level::Read);
        let empty: Policy = serde_json::from_str("{}").unwrap();
        assert!(empty.agents.is_empty());
    }

    #[test]
    fn verdict_and_log_round_trip() {
        let verdict = Verdict::Pending { id: 7 };
        let json = serde_json::to_string(&verdict).unwrap();
        assert_eq!(json, r#"{"verdict":"pending","id":7}"#);
        let entry: LogEntry = serde_json::from_str(r#"{"agent":"cursor","tool":"x","class":"destrutiva","outcome":"expired","summary":"s"}"#).unwrap();
        assert_eq!(entry.at_ms, 0);
        assert_eq!(entry.class, Class::DestructiveAction);
        assert_eq!(entry.outcome, Outcome::Expired);
        assert_eq!(entry.detail, "");
    }
}
