//! Texto em pt-BR das falhas de ações sobre processos, compartilhado por CLI e interface.

use buscaultra_sys::error::{Refusal, SysError};

/// Mensagem para o usuário. Não expõe nome de API nem código interno além do número.
pub fn action_error(error: SysError) -> String {
    match error {
        SysError::NotFound => "O processo já terminou, ou o PID foi reutilizado.".to_owned(),
        SysError::AccessDenied => "Acesso negado. Execute o BuscaUltra como administrador.".to_owned(),
        SysError::Refused(Refusal::Critical) => "Processo crítico do sistema: não pode ser alterado.".to_owned(),
        SysError::Refused(Refusal::Protected) => "Processo protegido do sistema.".to_owned(),
        SysError::Refused(Refusal::OwnApp) => "Não é possível agir sobre o próprio BuscaUltra.".to_owned(),
        SysError::Refused(Refusal::OwnService) => "Não é possível agir sobre o serviço do BuscaUltra.".to_owned(),
        SysError::Os { code, .. } => format!("O Windows recusou a operação (código {code})."),
        SysError::Unsupported => "Não disponível nesta versão do Windows.".to_owned(),
        SysError::Failed => "A ação falhou. Veja o registro.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_have_their_own_message() {
        assert_eq!(action_error(SysError::Refused(Refusal::Critical)), "Processo crítico do sistema: não pode ser alterado.");
        assert!(action_error(SysError::NotFound).contains("já terminou"));
    }

    #[test]
    fn os_errors_show_the_code_without_the_api_name() {
        assert_eq!(action_error(SysError::Os { call: "OpenProcess", code: 6 }), "O Windows recusou a operação (código 6).");
    }
}
