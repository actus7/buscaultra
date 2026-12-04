//! Ações privilegiadas: a interface tenta no próprio processo e só refaz pelo
//! serviço se o Windows negar o acesso.

use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use buscaultra_core::protocol::{Request, Response};

use super::{Service, NOT_VERIFIED, OUTDATED, UNAVAILABLE};

impl Service {
    /// Ação privilegiada no serviço. Só com a conexão conferida (PID do SCM) e o
    /// mesmo protocolo. Falha de conexão ou de verificação vira `Unavailable`.
    // ponytail: sem uso até os times de ações ligarem os botões
    #[allow(dead_code)]
    pub fn call_action(&mut self, req: Request) -> Result<(), ActionError> {
        match self.call_with(req, true) {
            Ok(Response::Ok) => Ok(()),
            Ok(Response::Failed { error }) => Err(error),
            Ok(_) => Err(ActionError::new(
                ActionErrorKind::Failed,
                "resposta inesperada do serviço",
            )),
            Err(message) => Err(action_error(message)),
        }
    }
}

/// Mensagens de indisponibilidade viram `Unavailable` (a interface devolve o erro local);
/// as demais são falhas reais de comunicação.
fn action_error(message: String) -> ActionError {
    let unavailable = [UNAVAILABLE, OUTDATED, NOT_VERIFIED].contains(&message.as_str());
    let kind = if unavailable {
        ActionErrorKind::Unavailable
    } else {
        ActionErrorKind::Failed
    };
    ActionError::new(kind, message)
}

/// Regra das ações privilegiadas: tenta no processo da interface; se o Windows
/// negar o acesso (`AccessDenied`) e o serviço estiver disponível, refaz pelo
/// serviço. Sem serviço utilizável, devolve o erro original. Bloqueante: chamar
/// fora da thread da interface.
// ponytail: sem uso até os times de ações ligarem os botões
#[allow(dead_code)]
pub fn run_action(
    local: impl FnOnce() -> Result<(), ActionError>,
    req: Request,
) -> Result<(), ActionError> {
    let denied = match local() {
        Err(e) if e.kind == ActionErrorKind::AccessDenied => e,
        other => return other,
    };
    match Service::default().call_action(req) {
        Err(e) if e.kind == ActionErrorKind::Unavailable => Err(denied),
        other => other,
    }
}
