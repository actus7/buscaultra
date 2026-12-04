//! Portão de toda ação: recusa por PID e por imagem antes de qualquer chamada ao Windows,
//! abre o processo com `open_verified` (PID + horário de criação) e recusa processo crítico.

use crate::error::{Refusal, SysError};
use crate::process::identity::{open_verified, ProcessHandle};
use crate::process::ProcessKey;

use super::win::{has_exited, image_name, is_critical};

/// Imagens que sustentam o Windows (ou cuja parada trava a tela). Nenhuma ação age sobre elas.
const PROTECTED_IMAGES: &[&str] = &[
    "lsass.exe",
    "csrss.exe",
    "smss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "dwm.exe",
];
/// O serviço privilegiado do próprio BuscaUltra (também nomeado no instalador).
pub const SERVICE_IMAGE: &str = "buscaultra-service.exe";

/// Recusa pelo PID, sem chamar o Windows. `own_pid` é o processo atual.
pub(super) fn pid_refusal(pid: u32, own_pid: u32) -> Option<Refusal> {
    const IDLE_PID: u32 = 0;
    const SYSTEM_PID: u32 = 4;
    if pid == own_pid {
        Some(Refusal::OwnApp)
    } else if pid == IDLE_PID || pid == SYSTEM_PID {
        Some(Refusal::Protected)
    } else {
        None
    }
}

/// Recusa pelo nome da imagem (já conhecido a partir do handle verificado).
pub(super) fn image_refusal(image: &str) -> Option<Refusal> {
    if image.eq_ignore_ascii_case(SERVICE_IMAGE) {
        Some(Refusal::OwnService)
    } else if PROTECTED_IMAGES
        .iter()
        .any(|protected| image.eq_ignore_ascii_case(protected))
    {
        Some(Refusal::Protected)
    } else {
        None
    }
}

/// Abre `key` com `access` só depois de todas as recusas. Primeiro abre apenas com consulta
/// limitada: esse handle pina o objeto do processo, então o PID não muda de dono entre as duas
/// aberturas. Depois de recusar, reabre com o acesso pedido (`open_verified` confere o horário nas duas).
pub(super) fn open_checked(key: ProcessKey, access: u32) -> Result<ProcessHandle, SysError> {
    if let Some(refusal) = pid_refusal(key.pid, std::process::id()) {
        return Err(SysError::Refused(refusal));
    }
    let probe = open_verified(key, 0)?;
    if has_exited(&probe)? {
        return Err(SysError::NotFound);
    }
    if let Some(refusal) = image_refusal(&image_name(&probe)?) {
        return Err(SysError::Refused(refusal));
    }
    if is_critical(&probe)? {
        return Err(SysError::Refused(Refusal::Critical));
    }
    if access == 0 {
        return Ok(probe);
    }
    open_verified(key, access)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_own_pid_idle_and_system_without_windows_calls() {
        assert_eq!(pid_refusal(42, 42), Some(Refusal::OwnApp));
        assert_eq!(pid_refusal(0, 42), Some(Refusal::Protected));
        assert_eq!(pid_refusal(4, 42), Some(Refusal::Protected));
        assert_eq!(pid_refusal(1234, 42), None);
    }

    #[test]
    fn open_checked_refuses_own_process_before_any_call() {
        let own = ProcessKey {
            pid: std::process::id(),
            birth: 1,
        };
        assert!(matches!(
            open_checked(own, 0),
            Err(SysError::Refused(Refusal::OwnApp))
        ));
    }

    #[test]
    fn open_checked_refuses_system_pid_before_any_call() {
        let system = ProcessKey { pid: 4, birth: 1 };
        assert!(matches!(
            open_checked(system, 0),
            Err(SysError::Refused(Refusal::Protected))
        ));
    }

    #[test]
    fn refuses_protected_images_case_insensitively() {
        assert_eq!(image_refusal("LSASS.EXE"), Some(Refusal::Protected));
        assert_eq!(image_refusal("csrss.exe"), Some(Refusal::Protected));
        assert_eq!(image_refusal("Buscaultra-Service.exe"), Some(Refusal::OwnService));
        assert_eq!(image_refusal("notepad.exe"), None);
    }
}
