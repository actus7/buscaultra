//! Ações sobre processos. Cada uma roda numa thread própria (as ações podem demorar)
//! e devolve um texto pronto para o aviso. A validação de PID e horário fica em `sys`.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{SystemTime, UNIX_EPOCH};

use buscaultra_sys::actions;
use buscaultra_sys::error::SysError;
use buscaultra_sys::process::{PriorityClass, ProcessKey};
use buscaultra_view::action_text::action_error;
use eframe::egui;

/// Ação pedida pela interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Terminate,
    TerminateTree,
    Priority(PriorityClass),
    Efficiency(bool),
    Suspend,
    Resume,
    Dump,
}

impl Verb {
    /// Pede confirmação antes de: encerrar (sem Shift, ou sempre se for processo de sistema) e
    /// dar prioridade de tempo real (pode travar o Windows).
    pub fn needs_confirm(self, shift: bool, system: bool) -> bool {
        match self {
            Self::Terminate | Self::TerminateTree => !shift || system,
            Self::Priority(class) => class == PriorityClass::Realtime,
            _ => false,
        }
    }
}

/// Resultado de uma ação, já em texto. `keys` são os processos afetados (para refazer os fatos).
pub struct Reply {
    pub text: String,
    pub error: bool,
    pub keys: Vec<ProcessKey>,
}

/// Reinicia o Explorer numa thread e manda o resumo pelo canal (sem processos afetados).
pub fn spawn_restart_explorer(ctx: &egui::Context, tx: &Sender<Reply>) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let reply = match actions::restart_explorer() {
            Ok(()) => Reply { text: "Explorer reiniciado".into(), error: false, keys: Vec::new() },
            Err(e) => Reply { text: action_error(e), error: true, keys: Vec::new() },
        };
        let _ = tx.send(reply);
        ctx.request_repaint();
    });
}

/// Executa `verb` em cada chave (sequencial, numa thread) e manda o resumo pelo canal.
pub fn spawn(ctx: &egui::Context, tx: &Sender<Reply>, verb: Verb, keys: Vec<ProcessKey>) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let reply = summarize(verb, keys);
        let _ = tx.send(reply);
        ctx.request_repaint();
    });
}

fn summarize(verb: Verb, keys: Vec<ProcessKey>) -> Reply {
    let mut done = 0usize;
    let mut first_error = None;
    let mut extra = 0usize;
    for key in &keys {
        match run(verb, *key) {
            Ok(n) => {
                done += 1;
                extra += n;
            }
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    let total = keys.len();
    let (text, error) = match first_error {
        None => (done_text(verb, done, extra), false),
        Some(e) if done == 0 => (action_error(e), true),
        Some(e) => (format!("{} ({} de {} não aplicados)", action_error(e), total - done, total), true),
    };
    Reply { text, error, keys }
}

/// Uma ação. Devolve quantos processos *filhos* também saíram (só `TerminateTree`).
fn run(verb: Verb, key: ProcessKey) -> Result<usize, SysError> {
    match verb {
        Verb::Terminate => actions::terminate(key).map(|()| 0),
        Verb::TerminateTree => actions::terminate_tree(key).map(|r| r.ended.len().saturating_sub(1)),
        Verb::Priority(class) => actions::set_priority(key, class).map(|()| 0),
        Verb::Efficiency(on) => actions::set_efficiency(key, on).map(|()| 0),
        Verb::Suspend => actions::suspend(key).map(|()| 0),
        Verb::Resume => actions::resume(key).map(|()| 0),
        Verb::Dump => actions::dump(key, &dump_path(key)).map(|()| 0),
    }
}

fn done_text(verb: Verb, done: usize, extra: usize) -> String {
    match verb {
        Verb::Terminate if done == 1 => "Processo encerrado.".to_owned(),
        Verb::Terminate => format!("{done} processos encerrados."),
        Verb::TerminateTree => format!("Árvore encerrada: {} processos.", done + extra),
        Verb::Priority(_) => "Prioridade alterada.".to_owned(),
        Verb::Efficiency(true) => "Modo de eficiência ativado.".to_owned(),
        Verb::Efficiency(false) => "Modo de eficiência desativado.".to_owned(),
        Verb::Suspend => "Processo suspenso.".to_owned(),
        Verb::Resume => "Processo retomado.".to_owned(),
        Verb::Dump => "Arquivo de despejo criado.".to_owned(),
    }
}

/// `%LOCALAPPDATA%\BuscaUltra\dumps\<pid>-<segundos>.dmp` (fora disso, a pasta temporária).
/// O instante no nome evita sobrescrever o dump anterior do mesmo PID.
pub fn dump_path(key: ProcessKey) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    base.join("BuscaUltra").join("dumps").join(format!("{}-{stamp}.dmp", key.pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminate_asks_unless_shift_but_system_processes_always_ask() {
        assert!(Verb::Terminate.needs_confirm(false, false));
        assert!(Verb::TerminateTree.needs_confirm(false, false));
        assert!(!Verb::Terminate.needs_confirm(true, false));
        assert!(Verb::Terminate.needs_confirm(true, true));
        assert!(!Verb::Suspend.needs_confirm(false, true));
        assert!(!Verb::Dump.needs_confirm(false, false));
    }

    #[test]
    fn realtime_priority_always_asks_and_other_priorities_do_not() {
        assert!(Verb::Priority(PriorityClass::Realtime).needs_confirm(false, false));
        assert!(Verb::Priority(PriorityClass::Realtime).needs_confirm(true, false));
        assert!(!Verb::Priority(PriorityClass::High).needs_confirm(false, false));
    }

    #[test]
    fn terminate_summary_is_singular_for_one_and_plural_otherwise() {
        assert_eq!(done_text(Verb::Terminate, 1, 0), "Processo encerrado.");
        assert_eq!(done_text(Verb::Terminate, 5, 0), "5 processos encerrados.");
    }

    #[test]
    fn dump_goes_to_a_per_pid_file_under_buscaultra() {
        let path = dump_path(ProcessKey { pid: 42, birth: 1 });
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        assert!(name.starts_with("42-") && name.ends_with(".dmp"), "{name}");
        assert!(path.to_string_lossy().contains("BuscaUltra"));
    }
}
