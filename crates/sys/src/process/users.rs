//! Conta de cada processo (DOMÍNIO\usuário) e se é conta de sistema. Resolvido uma vez por `ProcessKey`:
//! um PID reutilizado tem outro horário de criação, então não herda a conta antiga.

use std::collections::HashMap;
use std::sync::Arc;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Security::{
    GetLengthSid, GetTokenInformation, IsWellKnownSid, LookupAccountSidW, SID_NAME_USE, PSID,
    TOKEN_USER, TokenUser, WinLocalServiceSid, WinLocalSystemSid, WinNetworkServiceSid,
};

use crate::process::identity::{open_token, open_verified};
use crate::process::ProcessKey;

/// Tamanho máximo de nome de conta e de domínio (UNLEN e DNLEN, com folga para o NUL).
const MAX_ACCOUNT_CHARS: usize = 256;
const SYSTEM_SIDS: [windows::Win32::Security::WELL_KNOWN_SID_TYPE; 3] =
    [WinLocalSystemSid, WinLocalServiceSid, WinNetworkServiceSid];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Identity {
    /// `None` quando a conta não pôde ser lida (processo protegido ou sem acesso).
    pub user: Option<Arc<str>>,
    pub system: bool,
}

#[derive(Default)]
pub(super) struct UserCache {
    by_key: HashMap<ProcessKey, Identity>,
    /// SID (bytes) → nome da conta. Poucas contas distintas, então não é podado.
    names: HashMap<Vec<u8>, Arc<str>>,
}

impl UserCache {
    /// Conta do processo. Sessão 0 conta como sistema mesmo sem conta legível.
    pub fn identity(&mut self, key: ProcessKey, session_id: u32) -> Identity {
        if let Some(found) = self.by_key.get(&key) {
            return found.clone();
        }
        let mut identity = self.resolve(key).unwrap_or_default();
        identity.system |= session_id == 0;
        self.by_key.insert(key, identity.clone());
        identity
    }

    /// Descarta quem não está mais no roster.
    pub fn retain(&mut self, mut keep: impl FnMut(&ProcessKey) -> bool) {
        self.by_key.retain(|key, _| keep(key));
    }

    /// `None` = sem acesso ao token (protegido ou de outra conta): não é erro, é o caso normal de sistema.
    fn resolve(&mut self, key: ProcessKey) -> Option<Identity> {
        let process = open_verified(key, 0).ok()?;
        let token = open_token(&process).ok()?;
        let buffer = token_user_bytes(token.raw())?;
        // SAFETY: `buffer` é alinhado a u64 (≥ alinhamento de ponteiro) e começa com TOKEN_USER.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let system = SYSTEM_SIDS
            .iter()
            .any(|kind| unsafe { IsWellKnownSid(sid, *kind) }.as_bool());
        Some(Identity { user: self.account_name(sid), system })
    }

    fn account_name(&mut self, sid: PSID) -> Option<Arc<str>> {
        let bytes = sid_bytes(sid);
        if let Some(name) = self.names.get(&bytes) {
            return Some(name.clone());
        }
        let name: Arc<str> = Arc::from(lookup_account(sid)?);
        self.names.insert(bytes, name.clone());
        Some(name)
    }
}

/// Bytes de `TOKEN_USER` (dois passos: tamanho, depois dados), em buffer de u64 para alinhar.
fn token_user_bytes(token: windows::Win32::Foundation::HANDLE) -> Option<Vec<u64>> {
    let mut len = 0u32;
    // SAFETY: a primeira chamada só consulta o tamanho; sem buffer, a falha é esperada.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
    if len == 0 {
        return None;
    }
    let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: o buffer tem `len` bytes (ou mais) e é alinhado a u64.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            len,
            &mut len,
        )
    }
    .ok()?;
    Some(buffer)
}

fn sid_bytes(sid: PSID) -> Vec<u8> {
    // SAFETY: `sid` é um SID válido vindo de TOKEN_USER; GetLengthSid só lê o cabeçalho.
    let len = unsafe { GetLengthSid(sid) } as usize;
    // SAFETY: o SID ocupa `len` bytes a partir do ponteiro.
    unsafe { std::slice::from_raw_parts(sid.0.cast::<u8>(), len) }.to_vec()
}

/// `DOMÍNIO\usuário`, ou só o nome quando não há domínio.
fn lookup_account(sid: PSID) -> Option<String> {
    let mut name = [0u16; MAX_ACCOUNT_CHARS];
    let mut domain = [0u16; MAX_ACCOUNT_CHARS];
    let mut name_len = MAX_ACCOUNT_CHARS as u32;
    let mut domain_len = MAX_ACCOUNT_CHARS as u32;
    let mut kind = SID_NAME_USE::default();
    // SAFETY: os buffers têm `*_len` caracteres; o nome do sistema é nulo (máquina local).
    unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_len,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_len,
            &mut kind,
        )
    }
    .ok()?;
    let name = String::from_utf16_lossy(&name[..name_len as usize]);
    let domain = String::from_utf16_lossy(&domain[..domain_len as usize]);
    Some(if domain.is_empty() { name } else { format!("{domain}\\{name}") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::identity::own_key;

    #[test]
    fn own_process_has_an_account_name_and_is_cached() {
        let key = own_key();
        let mut cache = UserCache::default();
        let first = cache.identity(key, 1);
        assert!(first.user.as_deref().is_some_and(|name| !name.is_empty()));
        assert_eq!(cache.identity(key, 1), first);
    }

    #[test]
    fn session_zero_marks_a_process_as_system_without_an_account() {
        let key = ProcessKey { pid: 0x7FFF_FFF0, birth: 1 };
        let mut cache = UserCache::default();
        let found = cache.identity(key, 0);
        assert!(found.system);
        assert_eq!(found.user, None);
    }

}
