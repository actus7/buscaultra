//! Se o processo atual roda como administrador (token elevado).

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// `true` só quando o token do processo atual está elevado. Falha de consulta conta como "não".
pub fn is_elevated() -> bool {
    let mut token = HANDLE::default();
    // SAFETY: pseudo-handle do processo atual; `token` recebe um handle que fechamos abaixo.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut info = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `info` tem o tamanho exato de TOKEN_ELEVATION; o token é válido.
    let ok = unsafe {
        GetTokenInformation(token, TokenElevation, Some((&mut info as *mut TOKEN_ELEVATION).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut returned)
    }
    .is_ok();
    // SAFETY: o token foi aberto acima e não é usado depois.
    let _ = unsafe { CloseHandle(token) };
    ok && info.TokenIsElevated != 0
}

#[cfg(test)]
mod tests {
    use super::is_elevated;

    #[test]
    fn query_does_not_panic() {
        // Não afirmamos o valor: depende de como o teste roda.
        let _ = is_elevated();
    }
}
