//! Tradução dos erros do `sys` para `ActionError` (com texto em pt-BR para a interface).

use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use buscaultra_sys::error::{Refusal, SysError};
use buscaultra_sys::process::collect::ProcessCollector;
use buscaultra_sys::process::ProcessKey;

/// Erro de ação sobre processo. `NotFound` do `sys` cobre "sumiu" e "PID reutilizado";
/// aqui a diferença é conferida: se o PID existe com outro horário, é `Changed`.
pub fn process_error(target: ProcessKey, error: SysError) -> ActionError {
    match error {
        SysError::NotFound => reused_or_gone(target),
        other => sys_error(other),
    }
}

fn reused_or_gone(target: ProcessKey) -> ActionError {
    let alive = ProcessCollector::new().sample().ok().and_then(|procs| {
        procs
            .iter()
            .find(|p| p.key.pid == target.pid)
            .map(|p| p.key.birth != target.birth)
    });
    match alive {
        Some(true) => ActionError::new(
            ActionErrorKind::Changed,
            "O PID foi reutilizado: o processo mudou desde a lista.",
        ),
        _ => ActionError::new(ActionErrorKind::NotFound, "O processo não existe mais."),
    }
}

/// Erro genérico de uma API do `sys`.
pub fn sys_error(error: SysError) -> ActionError {
    match error {
        SysError::NotFound => {
            ActionError::new(ActionErrorKind::NotFound, "Não encontrado: já não existe.")
        }
        SysError::AccessDenied => {
            ActionError::new(ActionErrorKind::AccessDenied, "O Windows negou o acesso.")
        }
        SysError::Refused(refusal) => refused(refusal),
        SysError::Os { call, code } => ActionError::new(
            ActionErrorKind::Failed,
            format!("Falha do Windows em {call} (código {code})."),
        ),
        SysError::Unsupported => ActionError::new(
            ActionErrorKind::Unsupported,
            "Não disponível nesta versão do Windows.",
        ),
        SysError::Failed => ActionError::new(
            ActionErrorKind::Failed,
            "A operação falhou; veja o log do serviço.",
        ),
    }
}

/// Recusa de segurança: a mensagem diz por que o alvo é protegido.
pub fn refused(refusal: Refusal) -> ActionError {
    let detail = match refusal {
        Refusal::Critical => "Processo crítico do sistema: não pode ser encerrado.",
        Refusal::Protected => "Processo protegido do sistema.",
        Refusal::OwnApp => "Não é possível agir sobre o próprio BuscaUltra.",
        Refusal::OwnService => "Não é possível agir sobre o serviço do BuscaUltra.",
    };
    ActionError::new(ActionErrorKind::Refused, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_keep_their_kind_and_say_why() {
        let error = refused(Refusal::Critical);
        assert_eq!(error.kind, ActionErrorKind::Refused);
        assert!(error.detail.contains("crítico"));
    }

    #[test]
    fn access_denied_maps_to_the_kind_that_triggers_the_service_retry() {
        assert_eq!(
            sys_error(SysError::AccessDenied).kind,
            ActionErrorKind::AccessDenied
        );
    }

    #[test]
    fn win32_failures_keep_the_call_and_code() {
        let error = sys_error(SysError::Os {
            call: "SetPriorityClass",
            code: 87,
        });
        assert_eq!(error.kind, ActionErrorKind::Failed);
        assert!(error.detail.contains("SetPriorityClass") && error.detail.contains("87"));
    }
}
