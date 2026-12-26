//! Autorização das operações privilegiadas. O serviço roda como SYSTEM: quem
//! pede é identificado personificando o cliente do pipe. Autorizado = Administrador
//! elevado, ou a conta gravada em `owner.sid` na instalação.

use std::ptr::null_mut;

use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::PSID;
use windows_sys::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, GetTokenInformation, RevertToSelf, TokenUser,
    WinBuiltinAdministratorsSid, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
};

use crate::owner;

/// Quem enviou o pedido atual: o handle do pipe da conexão.
pub struct Caller {
    pipe: isize,
}

impl Caller {
    pub fn new(pipe: isize) -> Self {
        Self { pipe }
    }

    /// Administrador elevado? (personificando o cliente).
    pub fn is_admin(&self) -> bool {
        ClientIdentity::impersonate(self.pipe).is_some_and(|_identity| current_identity_is_admin())
    }

    /// O cliente é o BuscaUltra.exe da pasta de instalação (ver `agent_access`).
    pub fn is_interface(&self) -> bool {
        crate::agent_access::is_interface(self.pipe)
    }

    /// SID do usuário que fez o pedido (personificando o cliente).
    pub fn sid(&self) -> Option<String> {
        ClientIdentity::impersonate(self.pipe)?.sid()
    }

    /// Confere a autorização personificando o cliente. Sem autorização, devolve o motivo.
    pub fn authorize(&self) -> Result<(), ActionError> {
        let owner = owner::read();
        let identity =
            ClientIdentity::impersonate(self.pipe).ok_or_else(|| denied(NOT_IDENTIFIED))?;
        let is_admin = current_identity_is_admin();
        let sid = identity.sid();
        if decide(is_admin, sid.as_deref(), owner.as_deref()) {
            Ok(())
        } else {
            Err(denied(NOT_AUTHORIZED))
        }
    }
}

const NOT_IDENTIFIED: &str = "Não foi possível identificar quem fez o pedido.";
const NOT_AUTHORIZED: &str =
    "Esta ação exige administrador elevado ou a conta autorizada na instalação.";

fn denied(detail: &str) -> ActionError {
    ActionError::new(ActionErrorKind::Unavailable, detail)
}

/// Regra pura: Administrador elevado, ou o SID do chamador igual ao do dono.
pub fn decide(is_admin: bool, caller_sid: Option<&str>, owner_sid: Option<&str>) -> bool {
    is_admin || matches!((caller_sid, owner_sid), (Some(c), Some(o)) if c.eq_ignore_ascii_case(o))
}

/// Personificação do cliente do pipe. Ao sair, volta à identidade do serviço;
/// se não conseguir voltar, aborta (continuar sob outra identidade seria pior).
pub(crate) struct ClientIdentity;

impl ClientIdentity {
    pub(crate) fn impersonate(pipe: isize) -> Option<Self> {
        // SAFETY: o handle pertence ao cliente que enviou a requisição atual.
        (unsafe { ImpersonateNamedPipeClient(pipe as HANDLE) } != 0).then_some(Self)
    }

    /// SID do usuário do token personificado, em texto ("S-1-5-...").
    fn sid(&self) -> Option<String> {
        token_sid(thread_token()?.0)
    }
}

impl Drop for ClientIdentity {
    fn drop(&mut self) {
        // SAFETY: chamada sem parâmetros; reverte a personificação desta thread.
        if unsafe { RevertToSelf() } == 0 {
            std::process::abort();
        }
    }
}

/// Handle de token que fecha ao sair do escopo.
struct Token(HANDLE);

impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: handle aberto por OpenThreadToken/OpenProcessToken e ainda não fechado.
        unsafe { CloseHandle(self.0) };
    }
}

/// Token da thread (o personificado, se houver). OpenAsSelf = TRUE: lê o token do cliente.
fn thread_token() -> Option<Token> {
    let mut token = null_mut();
    // SAFETY: pseudo-handle da thread atual; ponteiro de saída válido.
    let ok = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) } != 0;
    (ok && !token.is_null()).then_some(Token(token))
}

/// SID do usuário de um token, como texto. Lê o tamanho e depois o TOKEN_USER.
fn token_sid(token: HANDLE) -> Option<String> {
    let mut len = 0;
    // SAFETY: primeira consulta só para descobrir o tamanho.
    unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len) };
    // u64 garante alinhamento para o TOKEN_USER.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: buffer com `len` bytes alinhado; o Windows escreve um TOKEN_USER nele.
    if unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0
    {
        return None;
    }
    // SAFETY: TOKEN_USER válido preenchido pela consulta acima; o SID vive dentro do buffer.
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    sid_to_string(user.User.Sid)
}

/// Token do próprio processo (usado pela instalação para obter o SID do chamador).
fn process_token() -> Option<Token> {
    let mut token = null_mut();
    // SAFETY: pseudo-handle do processo atual; ponteiro de saída válido.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } != 0;
    (ok && !token.is_null()).then_some(Token(token))
}

/// SID do usuário que executa este processo (a conta da instalação).
pub fn current_sid() -> Option<String> {
    token_sid(process_token()?.0)
}

fn sid_to_string(sid: PSID) -> Option<String> {
    let mut text = null_mut();
    // SAFETY: SID válido; a string é liberada abaixo.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    // SAFETY: string terminada em zero alocada pelo Windows.
    let out = unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        out
    };
    Some(out)
}

/// Administrador elevado: membro de Administradores no token personificado.
/// Em UAC sem elevação o grupo vem "só negação", então não conta.
pub(crate) fn current_identity_is_admin() -> bool {
    let mut sid = [0u32; 17]; // SECURITY_MAX_SID_SIZE, alinhado para um SID.
    let mut len = size_of_val(&sid) as u32;
    let mut member = 0;
    let sid = sid.as_mut_ptr().cast();
    // SAFETY: buffer alinhado com tamanho informado; token da thread personificada.
    unsafe {
        CreateWellKnownSid(WinBuiltinAdministratorsSid, null_mut(), sid, &mut len) != 0
            && CheckTokenMembership(null_mut(), sid, &mut member) != 0
            && member != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "S-1-5-21-1-2-3-1001";

    #[test]
    fn admin_is_authorized_without_owner() {
        assert!(decide(true, None, None));
    }

    #[test]
    fn owner_is_authorized_when_not_elevated() {
        assert!(decide(false, Some(OWNER), Some(OWNER)));
        assert!(
            decide(false, Some("s-1-5-21-1-2-3-1001"), Some(OWNER)),
            "SID sem diferença de caixa"
        );
    }

    #[test]
    fn other_standard_user_is_refused() {
        assert!(!decide(false, Some("S-1-5-21-1-2-3-1002"), Some(OWNER)));
    }

    #[test]
    fn nobody_is_authorized_without_owner_record_or_identity() {
        assert!(
            !decide(false, Some(OWNER), None),
            "sem owner.sid, só admin elevado"
        );
        assert!(
            !decide(false, None, Some(OWNER)),
            "sem identidade do cliente"
        );
    }
}
