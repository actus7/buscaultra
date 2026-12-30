//! Ponto único das ações do MCP. Toda ferramenta que altera algo chama [`guarded`]: ele
//! pede a permissão ao serviço (política do agente, e o ok do dono quando precisa),
//! executa e registra o resultado. Sem serviço, ou com um serviço antigo que não entende
//! os pedidos de permissão, a ação é negada (falha fechada). Consultas não passam aqui.

use buscaultra_core::agent_access::{AccessRequest, Class, LogEntry, Outcome, Verdict};
use buscaultra_core::protocol::{Client, Request, Response};
use serde_json::Value;
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicU64, Ordering};

/// Quanto a chamada espera a decisão do dono. Passou disso, o agente repete a chamada.
const DECISION_WAIT_MS: u64 = 20_000;
/// Limites do serviço (`service/src/agent_access.rs`): texto maior que isso é recusado lá.
const MAX_TEXT_CHARS: usize = 500;
const MAX_ARGS_BYTES: usize = 16 << 10;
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
    decide_and_run(super::connect(), agente, ferramenta, classe, resumo, args, run)
}

/// Parte de [`guarded`] que decide, separada da conexão para o teste sem serviço.
fn decide_and_run(
    connected: Result<Client, String>,
    agente: &str,
    ferramenta: &str,
    classe: Class,
    resumo: &str,
    args: &Value,
    run: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let args = args.to_string();
    if args.len() > MAX_ARGS_BYTES {
        return Err("Pedido grande demais: divida em chamadas com menos itens.".into());
    }
    let mut client = connected.map_err(|e| format!("Ação negada: {e}"))?;
    let request = AccessRequest {
        agent: agente.into(),
        tool: ferramenta.into(),
        class: classe,
        summary: clip(resumo),
        args,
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
        Verdict::Pending { id } => {
            call_owner(id);
            access_call(client, &Request::AccessWait { id, wait_ms: DECISION_WAIT_MS })
        }
        verdict => Ok(verdict),
    }
}

/// Abre a janela de pedidos no BuscaUltra (iniciando o programa se preciso), uma vez por pedido:
/// repetir a chamada não traz a janela de volta para quem deixou para decidir depois.
fn call_owner(id: u64) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    static LAST: AtomicU64 = AtomicU64::new(0);
    if LAST.swap(id, Ordering::Relaxed) == id {
        return;
    }
    let opened = std::env::current_exe().and_then(|exe| {
        // stdin/stdout são o canal do MCP: o programa aberto não pode herdá-los.
        let null = std::process::Stdio::null;
        std::process::Command::new(exe.with_file_name("BuscaUltra.exe")).arg("--approvals").stdin(null()).stdout(null()).stderr(null())
            .creation_flags(CREATE_NO_WINDOW).spawn()
    });
    if let Err(e) = opened {
        eprintln!("não foi possível abrir a janela de pedidos: {e}");
    }
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_TEXT_CHARS {
        return text.into();
    }
    text.chars().take(MAX_TEXT_CHARS - 1).chain(['…']).collect()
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
        Err(e) => (Outcome::Failed, clip(e)),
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
    fn long_texts_are_cut_to_what_the_service_accepts() {
        assert_eq!(clip("curto"), "curto");
        let cut = clip(&"é".repeat(MAX_TEXT_CHARS + 1));
        assert!(cut.chars().count() == MAX_TEXT_CHARS && cut.ends_with('…'));
    }

    #[test]
    fn without_the_service_nothing_runs() {
        let ran = std::cell::Cell::new(false);
        let result = decide_and_run(Err("serviço parado".into()), "agente", "ferramenta", Class::DestructiveAction, "resumo", &Value::Null, || {
            ran.set(true);
            Ok("feito".into())
        });
        assert!(result.unwrap_err().starts_with("Ação negada"));
        assert!(!ran.get());
    }

    #[test]
    fn pending_message_tells_the_agent_what_to_do() {
        assert!(AGUARDANDO.contains("aprovação do dono"));
        assert!(AGUARDANDO.contains("repita"));
    }
}
