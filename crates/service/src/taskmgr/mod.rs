
//! Substituição opcional do Gerenciador de Tarefas: o IFEO de `taskmgr.exe`
//! passa a apontar para o lançador do BuscaUltra. Toda escrita é journaled
//! (ver `state.rs`) e nunca sobrescreve um valor de outro programa.

pub mod ifeo;
pub mod journal;
pub mod state;

use std::path::PathBuf;

use buscaultra_core::config::ServiceConfig;
use buscaultra_core::privileged::{ActionError, ActionErrorKind, TaskManagerState, TaskManagerStatus};

use ifeo::Ifeo;
use journal::Machine;

/// Lançador instalado ao lado do serviço.
pub const LAUNCHER: &str = "buscaultra-taskmgr-launcher.exe";

/// Estado atual. Leitura falha conta como `Foreign`: sem certeza, não se mexe.
pub fn status() -> TaskManagerStatus {
    status_with(&mut machine(), &replacement())
}

/// Substitui o Gerenciador de Tarefas (idempotente).
pub fn enable() -> Result<(), ActionError> {
    if !replacement_path().is_file() {
        return Err(missing_launcher());
    }
    enable_with(&mut machine(), &replacement())
}

/// Devolve o Gerenciador de Tarefas original (idempotente).
pub fn disable() -> Result<(), ActionError> {
    disable_with(&mut machine(), &replacement())
}

/// Conclui uma troca interrompida por queda do serviço ou do PC.
pub fn recover() -> Result<(), ActionError> {
    journal::recover(&mut machine()).map_err(to_action)
}

fn machine() -> Machine {
    Machine { ifeo: Ifeo::taskmgr(), dir: ServiceConfig::dir() }
}

/// Valor do `Debugger`: caminho do lançador entre aspas, ao lado do serviço.
fn replacement() -> String {
    format!("\"{}\"", replacement_path().display())
}

/// Ao lado do executável do serviço. Sem como descobrir o caminho, vazio:
/// o lançador nunca existe nesse caso e a ação é recusada.
fn replacement_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(LAUNCHER)))
        .unwrap_or_default()
}

fn missing_launcher() -> ActionError {
    ActionError::new(
        ActionErrorKind::NotFound,
        "O lançador do Gerenciador de Tarefas não está instalado ao lado do serviço.",
    )
}

fn status_with(store: &mut Machine, replacement: &str) -> TaskManagerStatus {
    let state = match store.ifeo.observe() {
        Ok(observed) if observed.is_clean() => TaskManagerState::Default,
        Ok(observed) if observed.is_ours(replacement) => TaskManagerState::Replaced,
        _ => TaskManagerState::Foreign,
    };
    TaskManagerStatus { state }
}

fn enable_with(store: &mut Machine, replacement: &str) -> Result<(), ActionError> {
    if status_with(store, replacement).state == TaskManagerState::Replaced {
        return Ok(());
    }
    state::enable(store, replacement).map(|_| ()).map_err(to_action)
}

fn disable_with(store: &mut Machine, replacement: &str) -> Result<(), ActionError> {
    journal::disable(store, replacement).map_err(to_action)
}

fn to_action(error: state::Error) -> ActionError {
    use state::Error::*;
    match error {
        Foreign => ActionError::new(
            ActionErrorKind::Refused,
            "Outro programa já substitui o Gerenciador de Tarefas. Nada foi alterado.",
        ),
        Changed => ActionError::new(
            ActionErrorKind::Changed,
            "O Gerenciador de Tarefas mudou durante a operação. Tente de novo.",
        ),
        Modified => ActionError::new(
            ActionErrorKind::Refused,
            "Outro programa alterou a configuração do Gerenciador de Tarefas. Ela não foi revertida.",
        ),
        Verify => ActionError::new(
            ActionErrorKind::Failed,
            "O Windows não confirmou a alteração do Gerenciador de Tarefas.",
        ),
        Io { denied: true, .. } => ActionError::new(
            ActionErrorKind::AccessDenied,
            "Acesso negado ao registro do Windows.",
        ),
        Io { message, .. } => ActionError::new(ActionErrorKind::Failed, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

    const OURS: &str = "\"C:\\Program Files\\BuscaUltra\\launcher.exe\"";

    /// Registro e diário temporários: nada toca o IFEO real.
    fn scratch(tag: &str) -> (Machine, PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let key = format!(r"Software\BuscaUltraTest\mod-{tag}-{}-{nanos}", std::process::id());
        let dir = std::env::temp_dir().join(format!("buscaultra-taskmgr-mod-{tag}-{nanos}"));
        (Machine { ifeo: Ifeo::new(HKEY_CURRENT_USER, &key), dir: dir.clone() }, dir)
    }

    fn cleanup(store: &Machine, dir: &std::path::Path) {
        let _ = store.ifeo.write_debugger(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn enable_then_disable_round_trip_and_are_idempotent() {
        let (mut store, dir) = scratch("roundtrip");
        assert_eq!(status_with(&mut store, OURS).state, TaskManagerState::Default);
        enable_with(&mut store, OURS).unwrap();
        enable_with(&mut store, OURS).unwrap();
        assert_eq!(status_with(&mut store, OURS).state, TaskManagerState::Replaced);
        disable_with(&mut store, OURS).unwrap();
        disable_with(&mut store, OURS).unwrap();
        assert_eq!(status_with(&mut store, OURS).state, TaskManagerState::Default);
        cleanup(&store, &dir);
    }

    #[test]
    fn foreign_debugger_is_reported_and_never_overwritten() {
        let (mut store, dir) = scratch("foreign");
        store.ifeo.write_debugger(Some("\"procexp64.exe\"")).unwrap();
        assert_eq!(status_with(&mut store, OURS).state, TaskManagerState::Foreign);
        assert_eq!(enable_with(&mut store, OURS).unwrap_err().kind, ActionErrorKind::Refused);
        disable_with(&mut store, OURS).unwrap();
        assert_eq!(
            store.ifeo.observe().unwrap().debugger,
            state::Debugger::Text("\"procexp64.exe\"".into())
        );
        cleanup(&store, &dir);
    }

    #[test]
    fn journal_recovers_an_interrupted_enable() {
        let (mut store, dir) = scratch("recover");
        // Queda logo após a escrita do valor, antes de marcar como ativo.
        journal::save(&dir, &state::Journal::new(OURS)).unwrap();
        store.ifeo.write_debugger(Some(OURS)).unwrap();
        journal::recover(&mut store).unwrap();
        assert_eq!(status_with(&mut store, OURS).state, TaskManagerState::Default);
        cleanup(&store, &dir);
    }
}
