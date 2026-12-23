//! Tarefas do Agendador com gatilho de logon ou boot, fora de `\Microsoft\Windows`.
//! O estado habilitado é o da própria tarefa (`IRegisteredTask::SetEnabled`).

use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskDefinition, ITaskFolder, ITaskService, TaskScheduler,
    TASK_ACTION_EXEC, TASK_ACTION_TYPE, TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2,
};
use windows::Win32::System::Variant::VARIANT;

use super::{StartupEntry, StartupSource};
use crate::error::SysError;

/// Pasta raiz do Agendador e a subárvore que o BuscaUltra não lista (tarefas do próprio Windows).
const ROOT: &str = "\\";
const EXCLUDED_PREFIX: &str = "\\microsoft\\windows";
/// `TASK_ENUM_HIDDEN`: inclui tarefas ocultas.
const ENUM_HIDDEN: i32 = 1;
/// `HRESULT` de erro Win32 (`FACILITY_WIN32`): o código fica nos 16 bits baixos.
const FACILITY_WIN32_MASK: u32 = 0xFFFF_0000;
const FACILITY_WIN32: u32 = 0x8007_0000;
const WIN32_CODE_MASK: u32 = 0xFFFF;
const VARIANT_TRUE: i16 = -1;

/// Todas as tarefas de logon/boot listáveis, a partir da raiz.
pub(super) fn entries() -> Vec<StartupEntry> {
    let Ok(service) = connect() else {
        return Vec::new();
    };
    let Ok(root) = (unsafe { service.GetFolder(&BSTR::from(ROOT)) }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk(&root, &mut out);
    out
}

/// Liga ou desliga a tarefa com este caminho completo.
pub(super) fn set_enabled(path: &str, enabled: bool) -> Result<(), SysError> {
    let service = connect()?;
    let root = unsafe { service.GetFolder(&BSTR::from(ROOT)) }
        .map_err(|e| com_error("ITaskService::GetFolder", &e))?;
    let task = unsafe { root.GetTask(&BSTR::from(path)) }
        .map_err(|e| com_error("ITaskFolder::GetTask", &e))?;
    let flag = VARIANT_BOOL(if enabled { VARIANT_TRUE } else { 0 });
    unsafe { task.SetEnabled(flag) }.map_err(|e| com_error("IRegisteredTask::SetEnabled", &e))
}

fn connect() -> Result<ITaskService, SysError> {
    let service: ITaskService =
        unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| com_error("CoCreateInstance", &e))?;
    let empty = VARIANT::default();
    unsafe { service.Connect(&empty, &empty, &empty, &empty) }
        .map_err(|e| com_error("ITaskService::Connect", &e))?;
    Ok(service)
}

/// Desce pelas pastas (coleções são 1-based) e junta as tarefas de logon/boot.
fn walk(folder: &ITaskFolder, out: &mut Vec<StartupEntry>) {
    if let Ok(tasks) = unsafe { folder.GetTasks(ENUM_HIDDEN) } {
        let count = unsafe { tasks.Count() }.unwrap_or(0);
        for index in 1..=count {
            if let Some(entry) = unsafe { tasks.get_Item(&VARIANT::from(index)) }
                .ok()
                .and_then(|task| entry_of(&task))
            {
                out.push(entry);
            }
        }
    }
    let Ok(subs) = (unsafe { folder.GetFolders(0) }) else {
        return;
    };
    let count = unsafe { subs.Count() }.unwrap_or(0);
    for index in 1..=count {
        let Ok(sub) = (unsafe { subs.get_Item(&VARIANT::from(index)) }) else {
            continue;
        };
        if !is_excluded(&text(unsafe { sub.Path() })) {
            walk(&sub, out);
        }
    }
}

/// Subárvore `\Microsoft\Windows` (e ela mesma) fica de fora.
fn is_excluded(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower == EXCLUDED_PREFIX || lower.starts_with(&format!("{EXCLUDED_PREFIX}\\"))
}

fn entry_of(task: &IRegisteredTask) -> Option<StartupEntry> {
    let definition = unsafe { task.Definition() }.ok()?;
    if !has_startup_trigger(&definition) {
        return None;
    }
    let name = text(unsafe { task.Path() });
    let command = exec_command(&definition).unwrap_or_default();
    let enabled = unsafe { task.Enabled() }.map_or(true, |flag| flag.0 != 0);
    Some(StartupEntry {
        name,
        command,
        source: StartupSource::ScheduledTask,
        enabled,
    })
}

fn has_startup_trigger(definition: &ITaskDefinition) -> bool {
    let Ok(triggers) = (unsafe { definition.Triggers() }) else {
        return false;
    };
    let mut count = 0;
    if unsafe { triggers.Count(&mut count) }.is_err() {
        return false;
    }
    (1..=count).any(|index| {
        let Ok(trigger) = (unsafe { triggers.get_Item(index) }) else {
            return false;
        };
        let mut kind = TASK_TRIGGER_TYPE2::default();
        unsafe { trigger.Type(&mut kind) }.is_ok()
            && (kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT)
    })
}

/// Primeira ação de execução: programa e argumentos.
fn exec_command(definition: &ITaskDefinition) -> Option<String> {
    let actions = unsafe { definition.Actions() }.ok()?;
    let mut count = 0;
    unsafe { actions.Count(&mut count) }.ok()?;
    for index in 1..=count {
        let Ok(action) = (unsafe { actions.get_Item(index) }) else {
            continue;
        };
        let mut kind = TASK_ACTION_TYPE::default();
        if unsafe { action.Type(&mut kind) }.is_err() || kind != TASK_ACTION_EXEC {
            continue;
        }
        let exec: IExecAction = action.cast().ok()?;
        let mut program = BSTR::new();
        let mut args = BSTR::new();
        unsafe { exec.Path(&mut program) }.ok()?;
        unsafe { exec.Arguments(&mut args) }.ok()?;
        let (program, args) = (program.to_string(), args.to_string());
        return Some(if args.is_empty() {
            program
        } else {
            format!("{program} {args}")
        });
    }
    None
}

fn text(value: windows::core::Result<BSTR>) -> String {
    value.map(|s| s.to_string()).unwrap_or_default()
}

/// HRESULT de erro Win32 vira o código Win32 (acesso negado vira `AccessDenied`).
fn com_error(call: &'static str, error: &windows::core::Error) -> SysError {
    let code = error.code().0 as u32;
    let win32 = if code & FACILITY_WIN32_MASK == FACILITY_WIN32 {
        code & WIN32_CODE_MASK
    } else {
        code
    };
    SysError::from_win32(call, win32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_subtree_is_excluded_but_siblings_are_not() {
        assert!(is_excluded(r"\Microsoft\Windows"));
        assert!(is_excluded(r"\Microsoft\Windows\UpdateOrchestrator"));
        assert!(!is_excluded(r"\Microsoft\Office"));
        assert!(!is_excluded(r"\MeuApp"));
    }

    #[test]
    fn missing_task_is_an_error_and_nothing_is_changed() {
        // Tarefa inexistente: GetTask falha (ERROR_FILE_NOT_FOUND) antes de qualquer escrita.
        let _com = crate::startup::ComGuard::enter();
        assert_eq!(
            set_enabled(r"\BuscaUltraTesteInexistente", false),
            Err(SysError::Os { call: "ITaskFolder::GetTask", code: 2 })
        );
    }

    #[test]
    fn listing_runs_without_panicking() {
        let _ = entries();
    }
}
