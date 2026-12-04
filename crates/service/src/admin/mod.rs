//! Início como administrador sem UAC: uma tarefa do Agendador por conta do
//! usuário que pediu, só por ação explícita. A tarefa roda uma cópia do
//! BuscaUltra numa pasta `Privileged` com ACL restrita, para que o usuário
//! comum nunca consiga trocar o executável que roda elevado.

pub mod schtasks;

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use buscaultra_core::privileged::{ActionError, ActionErrorKind, AdminStartupStatus};
use schtasks::{task_xml, Scheduler, Schtasks};

const GUI_EXE: &str = "BuscaUltra.exe";
const PRIVILEGED_DIR: &str = "Privileged";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Pasta do serviço (= pasta de instalação) e os caminhos derivados.
struct Layout {
    source: PathBuf,
    privileged: PathBuf,
    target: PathBuf,
}

fn layout() -> Result<Layout, ActionError> {
    let exe = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    let install = exe.parent().ok_or_else(|| failed("pasta de instalação desconhecida".into()))?;
    let privileged = install.join(PRIVILEGED_DIR);
    Ok(Layout {
        source: install.join(GUI_EXE),
        target: privileged.join(GUI_EXE),
        privileged,
    })
}

/// A tarefa existe? Falha de leitura conta como "não ativo"; o pedido de
/// ativar continua conferindo por conta própria.
pub fn status() -> AdminStartupStatus {
    AdminStartupStatus { enabled: Schtasks { scratch_dir: scratch_dir() }.exists().unwrap_or(false) }
}

/// Ativa para `user_sid` (o usuário que pediu). O serviço roda como SYSTEM,
/// então o SID vem do cliente autorizado, não do token do processo.
pub fn enable(user_sid: &str) -> Result<(), ActionError> {
    validate_sid(user_sid)?;
    let layout = layout()?;
    if !layout.source.is_file() {
        return Err(ActionError::new(
            ActionErrorKind::NotFound,
            "O BuscaUltra não está instalado ao lado do serviço.",
        ));
    }
    restrict_dir(&layout.privileged)?;
    let scheduler = Schtasks { scratch_dir: scratch_dir() };
    enable_with(&scheduler, &layout.source, &layout.target, user_sid)
}

/// Remove a tarefa e a cópia elevada (idempotente).
pub fn disable() -> Result<(), ActionError> {
    let layout = layout()?;
    let scheduler = Schtasks { scratch_dir: scratch_dir() };
    disable_with(&scheduler, &layout.privileged, &layout.target)
}

fn enable_with(scheduler: &impl Scheduler, source: &Path, target: &Path, sid: &str) -> Result<(), ActionError> {
    // Apaga a cópia anterior: a nova herda a ACL da pasta restrita, não a de um arquivo antigo.
    let _ = fs::remove_file(target);
    fs::copy(source, target).map_err(|e| failed(format!("não foi possível copiar o BuscaUltra: {e}")))?;
    scheduler
        .create(&task_xml(sid, &target.display().to_string()))
        .map_err(|e| failed(format!("não foi possível criar a tarefa: {e}")))
}

fn disable_with(scheduler: &impl Scheduler, privileged: &Path, target: &Path) -> Result<(), ActionError> {
    if scheduler.exists().map_err(failed)? {
        scheduler.delete().map_err(|e| failed(format!("não foi possível remover a tarefa: {e}")))?;
    }
    match fs::remove_file(target) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(failed(e.to_string())),
    }
    let empty = fs::read_dir(privileged).is_ok_and(|mut entries| entries.next().is_none());
    if empty {
        let _ = fs::remove_dir(privileged);
    }
    Ok(())
}

/// Só SIDs (`S-1-...`): o valor entra no XML da tarefa.
fn validate_sid(sid: &str) -> Result<(), ActionError> {
    let valid = sid.starts_with("S-1-") && sid.bytes().all(|b| b.is_ascii_digit() || b == b'-' || b == b'S');
    if valid {
        Ok(())
    } else {
        Err(ActionError::new(ActionErrorKind::Invalid, "Identificação de usuário inválida."))
    }
}

/// Dono só do Administradores e do SYSTEM; usuários podem ler e executar.
fn restrict_dir(dir: &Path) -> Result<(), ActionError> {
    fs::create_dir_all(dir).map_err(|e| failed(e.to_string()))?;
    let meta = fs::symlink_metadata(dir).map_err(|e| failed(e.to_string()))?;
    if meta.file_type().is_symlink() {
        return Err(failed("a pasta elevada é um link ou junção; recusada".into()));
    }
    let status = Command::new("icacls.exe")
        .arg(dir)
        .args([
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
            "*S-1-5-32-545:(OI)(CI)RX",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| failed(format!("não foi possível executar o icacls: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(failed(format!("icacls falhou com {status}")))
    }
}

fn scratch_dir() -> PathBuf {
    buscaultra_core::config::ServiceConfig::dir()
}

fn failed(detail: String) -> ActionError {
    ActionError::new(ActionErrorKind::Failed, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Agendador de mentira: guarda o XML criado.
    #[derive(Default)]
    struct Mock {
        xml: RefCell<Option<String>>,
    }

    impl Scheduler for Mock {
        fn exists(&self) -> Result<bool, String> {
            Ok(self.xml.borrow().is_some())
        }
        fn create(&self, xml: &str) -> Result<(), String> {
            *self.xml.borrow_mut() = Some(xml.to_owned());
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.xml.borrow_mut() = None;
            Ok(())
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("buscaultra-admin-{tag}-{nanos}"))
    }

    #[test]
    fn enable_copies_binary_and_creates_task_for_that_user_only() {
        let root = scratch("enable");
        let source = root.join("BuscaUltra.exe");
        let privileged = root.join("Privileged");
        let target = privileged.join("BuscaUltra.exe");
        fs::create_dir_all(&privileged).unwrap();
        fs::write(&source, b"exe").unwrap();
        let mock = Mock::default();
        enable_with(&mock, &source, &target, "S-1-5-21-1-2-3-1001").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"exe");
        let xml = mock.xml.borrow().clone().unwrap();
        assert!(xml.contains("<UserId>S-1-5-21-1-2-3-1001</UserId>"));
        assert!(xml.contains(&target.display().to_string()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disable_is_idempotent_and_removes_only_our_copy() {
        let root = scratch("disable");
        let privileged = root.join("Privileged");
        let target = privileged.join("BuscaUltra.exe");
        fs::create_dir_all(&privileged).unwrap();
        fs::write(&target, b"exe").unwrap();
        let mock = Mock::default();
        *mock.xml.borrow_mut() = Some("x".into());
        disable_with(&mock, &privileged, &target).unwrap();
        disable_with(&mock, &privileged, &target).unwrap();
        assert!(!mock.exists().unwrap());
        assert!(!target.exists());
        assert!(!privileged.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_sids_that_could_break_the_task_xml() {
        assert!(validate_sid("S-1-5-21-1-2-3-500").is_ok());
        assert!(validate_sid("S-1-5-<x>").is_err());
        assert!(validate_sid("").is_err());
    }
}
