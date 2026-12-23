//! Ações privilegiadas pelo serviço (gerenciador de tarefas), com a conexão conferida pelo SCM.

use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use buscaultra_core::protocol::{Request, Response};

use super::{Service, NOT_VERIFIED, OUTDATED, UNAVAILABLE};

impl Service {
    /// Ação privilegiada no serviço. Só com a conexão conferida (PID do SCM) e o
    /// mesmo protocolo. Falha de conexão ou de verificação vira `Unavailable`.
    pub fn call_action(&mut self, req: Request) -> Result<(), ActionError> {
        match self.call_action_reply(req)? {
            Response::Ok => Ok(()),
            _ => Err(ActionError::new(
                ActionErrorKind::Failed,
                "resposta inesperada do serviço",
            )),
        }
    }

    /// Como `call_action`, mas devolve a resposta (ex.: resultados da exclusão forçada).
    pub fn call_action_reply(&mut self, req: Request) -> Result<Response, ActionError> {
        match self.call_with(req, true) {
            Ok(Response::Failed { error }) => Err(error),
            Ok(reply) => Ok(reply),
            Err(message) => Err(as_action_error(message)),
        }
    }
}

/// Mensagens de indisponibilidade viram `Unavailable` (a interface devolve o erro local);
/// as demais são falhas reais de comunicação.
fn as_action_error(message: String) -> ActionError {
    let unavailable = [UNAVAILABLE, OUTDATED, NOT_VERIFIED].contains(&message.as_str());
    let kind = if unavailable {
        ActionErrorKind::Unavailable
    } else {
        ActionErrorKind::Failed
    };
    ActionError::new(kind, message)
}
