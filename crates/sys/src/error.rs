//! Erro único das ações e da coleta de processos. A mensagem em pt-BR fica na borda da UI.

use std::io;

/// Motivo de recusa de segurança, antes de qualquer chamada ao Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Processo crítico do sistema (`IsProcessCritical`): encerrar derruba o Windows.
    Critical,
    /// Processo protegido: lsass, csrss, System, Idle e afins.
    Protected,
    /// O próprio BuscaUltra.
    OwnApp,
    /// O serviço privilegiado do BuscaUltra.
    OwnService,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SysError {
    /// O processo já terminou, ou o PID foi reutilizado (horário de criação diferente).
    NotFound,
    /// Precisa de administrador, ou o Windows negou o acesso.
    AccessDenied,
    /// Recusado por segurança; nenhuma chamada foi feita.
    Refused(Refusal),
    /// Falha de uma API do Windows: nome da chamada e código Win32 (ou HRESULT).
    Os { call: &'static str, code: u32 },
    /// Não existe nesta versão do Windows ou nesta configuração.
    Unsupported,
    /// Falha já registrada no log, sem variante própria.
    Failed,
}

impl SysError {
    /// Traduz um código Win32 de uma API para a variante certa.
    pub fn from_win32(call: &'static str, code: u32) -> Self {
        const ERROR_ACCESS_DENIED: u32 = 5;
        match code {
            ERROR_ACCESS_DENIED => Self::AccessDenied,
            _ => Self::Os { call, code },
        }
    }

    /// Erro de disco: permissão negada vira `AccessDenied`; o resto é registrado no log com `context`.
    pub fn from_io(error: io::Error, context: &str) -> Self {
        if error.kind() == io::ErrorKind::PermissionDenied {
            return Self::AccessDenied;
        }
        eprintln!("falha ao {context}: {error}");
        Self::Failed
    }
}
