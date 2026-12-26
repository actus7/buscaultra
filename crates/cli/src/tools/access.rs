//! Ponto único das ações do MCP. Toda ferramenta que altera algo chama [`guarded`]: ele
//! pede a permissão ao serviço (política do agente, e o ok do dono quando precisa),
//! executa e registra o resultado. Sem serviço, ou com um serviço antigo que não entende
//! os pedidos de permissão, a ação é negada (falha fechada). Consultas não passam aqui.

// shortcut: nenhuma ferramenta de ação chama `guarded` ainda; tirar o allow na primeira ação.
#![allow(dead_code)]

use buscaultra_core::agent_access::{AccessRequest, Class, LogEntry, Outcome, Verdict};
use buscaultra_core::protocol::{Client, Request, Response};
use serde_json::Value;

/// Quanto a chamada espera a decisão do dono. Passou disso, o agente repete a chamada.
const DECISION_WAIT_MS: u64 = 20_000;
const SEM_PERMISSOES: &str = "Ação negada: o serviço do BuscaUltra não respondeu a pedidos de permissão (serviço parado ou versão antiga; atualize o serviço)";
const AGUARDANDO: &str = "Nada foi feito: esta ação precisa da aprovação do dono no BuscaUltra. \
Peça para ele aprovar na janela de pedidos e repita a mesma chamada; enquanto o pedido estiver pendente, a repetição espera a mesma decisão.";

/// Executa `run` se o agente pode fazer a ação `ferramenta`; registra o resultado.
/// `resumo` é o texto que o dono lê ao aprovar. `args` entra no pedido: a aprovação vale só para eles.
pub fn guarded(
    agente: &str,
    ferramenta: &str,
    classe: Class,
    resumo: &str,
    args: &Value,
    run: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let mut client = super::connect().map_err(|e| format!("Ação negada: {e}"))?;
    let request = AccessRequest {
        agent: agente.into(),
        tool: ferramenta.into(),
        class: classe,
        summary: resumo.into(),
        args: args.to_string(),
    };
    match ask(&mut client, &request)? {
        Verdict::Allowed => {
            let result = run();
            let note = record(&mut client, &request, &result);
            with_note(result, note)
        }
        Verdict::Denied { reason } => Err(format!("Ação negada: {reason}")),
        Verdict::Pending { .. } => Err(AGUARDANDO.into()),
    }
}

/// Abre o pedido; se ficou pendente, espera a decisão por `DECISION_WAIT_MS`.
fn ask(client: &mut Client, request: &AccessRequest) -> Result<Verdict, String> {
    match access_call(client, &Request::AccessOpen { request: request.clone() })? {
        Verdict::Pending { id } => access_call(client, &Request::AccessWait { id, wait_ms: DECISION_WAIT_MS }),
        verdict => Ok(verdict),
    }
}

fn access_call(client: &mut Client, req: &Request) -> Result<Verdict, String> {
    match client.call(req) {
        Ok(Response::Access { verdict }) => Ok(verdict),
        Ok(Response::Error { message }) => Err(format!("Ação negada: {message}")),
        Ok(_) => Err(SEM_PERMISSOES.into()),
        Err(e) => Err(format!("{SEM_PERMISSOES} ({e})")),
    }
}

/// Grava o desfecho. Falha ao gravar não some: volta como aviso junto ao resultado.
fn record(client: &mut Client, request: &AccessRequest, result: &Result<String, String>) -> Option<String> {
    let (outcome, detail) = match result {
        Ok(_) => (Outcome::Executed, String::new()),
        Err(e) => (Outcome::Failed, e.clone()),
    };
    let entry = LogEntry {
        at_ms: 0,
        agent: request.agent.clone(),
        tool: request.tool.clone(),
        class: request.class,
        outcome,
        summary: request.summary.clone(),
        detail,
    };
    match client.call(&Request::AccessRecord { entry }) {
        Ok(Response::Ok) => None,
        Ok(Response::Error { message }) => Some(message),
        Ok(_) => Some("resposta inesperada do serviço".into()),
        Err(e) => Some(e.to_string()),
    }
}

fn with_note(result: Result<String, String>, note: Option<String>) -> Result<String, String> {
    let Some(note) = note else { return result };
    let warning = format!("Aviso: a ação foi tentada, mas não entrou no registro do BuscaUltra ({note}).");
    match result {
        Ok(text) => Ok(format!("{text}\n\n{warning}")),
        Err(e) => Err(format!("{e}\n\n{warning}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_warning_is_kept_with_the_result() {
        assert_eq!(with_note(Ok("feito".into()), None), Ok("feito".into()));
        let text = with_note(Ok("feito".into()), Some("sem disco".into())).unwrap();
        assert!(text.starts_with("feito") && text.contains("sem disco"));
        let err = with_note(Err("falhou".into()), Some("sem disco".into())).unwrap_err();
        assert!(err.starts_with("falhou") && err.contains("sem disco"));
    }

    #[test]
    fn pending_message_tells_the_agent_what_to_do() {
        assert!(AGUARDANDO.contains("aprovação do dono"));
        assert!(AGUARDANDO.contains("repita"));
    }
}
