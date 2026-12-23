//! Confirmação modal antes de encerrar processos (mesmo estilo dos diálogos da Busca).

use std::sync::{Arc, Mutex};

use buscaultra_view::format;
use eframe::egui::{self, RichText};

use super::commands::{self, Verb};
use super::state::Confirm;
use crate::theme::{self, space};
use crate::widgets::{confirm_modal, primary_button, secondary_button, sheet, Ask, Sheet};


/// `Some(true)` confirma, `Some(false)` cancela, `None` segue aberto.
/// Enter confirma e Esc cancela, como nos outros diálogos (ver `widgets::confirm_modal`).
pub(crate) fn confirm(ctx: &egui::Context, c: &Confirm) -> Option<bool> {
    let (title, body, ok) = wording(c);
    confirm_modal(ctx, &Ask { id: "processos-confirmar", title, text: &body, ok })
}

/// Título, texto e rótulo do botão de confirmação.
fn wording(c: &Confirm) -> (&'static str, String, &'static str) {
    let n = c.keys.len();
    let what = if n == 1 { "1 processo".to_owned() } else { format!("{} processos", format::count(n)) };
    match c.verb {
        Verb::TerminateTree => (
            "Encerrar árvore de processos",
            format!("Encerrar {what} e todos os processos filhos? Trabalho não salvo pode ser perdido."),
            "Encerrar árvore",
        ),
        Verb::Priority(_) => (
            "Prioridade de tempo real",
            format!("Dar tempo real a {what} pode travar o Windows e impedir o uso do computador. Aplicar mesmo assim?"),
            "Aplicar",
        ),
        _ => ("Encerrar processo", format!("Encerrar {what}? Trabalho não salvo pode ser perdido."), "Encerrar"),
    }
}

// ------------------------------------------------------- Executar nova tarefa

const RUN_NAME: &str = "buscaultra.processos.executar";
const RUN_W: f32 = 460.0;

/// Estado do diálogo "Executar nova tarefa", guardado na memória do egui.
#[derive(Clone, Default)]
struct RunState {
    open: bool,
    /// Primeiro quadro aberto: o campo de texto ganha o foco uma vez.
    fresh: bool,
    text: String,
    elevated: bool,
    history: Vec<String>,
    error: Option<String>,
    /// Enter foi pressionado no campo do comando neste quadro.
    enter_sent: bool,
}

type RunShared = Arc<Mutex<RunState>>;

fn with_run_state<R>(ctx: &egui::Context, f: impl FnOnce(&mut RunState) -> R) -> R {
    let shared = ctx.data_mut(|d| d.get_temp_mut_or_default::<RunShared>(egui::Id::unique(RUN_NAME)).clone());
    let mut guard = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut guard)
}

/// Abre o diálogo (o histórico é relido do disco). Ligado ao item "Executar nova tarefa…".
pub(crate) fn open_new_task(ctx: &egui::Context) {
    with_run_state(ctx, |st| {
        *st = RunState { open: true, fresh: true, history: commands::load_history(), ..Default::default() };
    });
}

/// Desenha o diálogo quando aberto. Devolve `Some` quando a tarefa foi iniciada
/// (`Ok` com o aviso; `Err` se só o histórico não pôde ser gravado).
pub(crate) fn new_task(ctx: &egui::Context) -> Option<Result<String, String>> {
    let mut st = with_run_state(ctx, |s| s.clone());
    if !st.open {
        return None;
    }
    let history = st.history.clone();
    let ready = run_ready(&st.text);
    let mut submit = false;
    let mut close = false;
    let s = Sheet::new(RUN_NAME, "Executar nova tarefa", RUN_W);
    let mut footer = |ui: &mut egui::Ui| {
        if primary_button(ui, "Executar", false, ready.is_ok(), ready.err().unwrap_or("")) {
            submit = true;
        }
        close |= secondary_button(ui, "Cancelar");
    };
    let closed = sheet(ctx, &s, |ui| new_task_body(ui, &mut st, &history), Some(&mut footer));
    // Enter no campo envia, como antes.
    let enter_sent = std::mem::take(&mut st.enter_sent);
    submit |= enter_sent && ready.is_ok();
    let started = if submit { run_and_remember(&mut st) } else { None };
    if close || closed {
        st.open = false;
    }
    with_run_state(ctx, |s| *s = st);
    started
}

/// Campo do comando, histórico, opção de administrador e erro, no corpo do diálogo.
fn new_task_body(ui: &mut egui::Ui, st: &mut RunState, history: &[String]) {
    let p = theme::palette(ui.ctx());
    ui.label(RichText::new("Digite o nome de um programa, pasta, documento ou endereço, como no Executar do Windows.").color(p.text2));
    ui.add_space(space::S2);
    ui.horizontal(|ui| {
        let edit = egui::TextEdit::singleline(&mut st.text)
            .hint_text("notepad, C:\\pasta ou https://…")
            .desired_width(RUN_W - 150.0);
        let resp = ui.add(edit);
        if std::mem::take(&mut st.fresh) {
            resp.request_focus();
        }
        st.enter_sent |= resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        egui::ComboBox::from_id_salt("executar-historico").selected_text("Histórico").width(90.0).show_ui(ui, |ui| {
            for item in history {
                if ui.selectable_label(false, item).clicked() {
                    st.text = item.clone();
                }
            }
        });
    });
    ui.add_space(space::S2);
    ui.checkbox(&mut st.elevated, "Criar esta tarefa com privilégios de administrador");
    ui.label(
        RichText::new("Com a opção marcada, o Windows pede confirmação (UAC). Sem ela, a tarefa usa o nível deste BuscaUltra.")
            .small()
            .color(p.text3),
    );
    if let Some(error) = &st.error {
        ui.add_space(space::S2);
        ui.label(RichText::new(error).color(p.danger));
    }
}

/// Executar só com um comando digitado.
fn run_ready(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        Err("Digite o nome de um programa, pasta ou endereço")
    } else {
        Ok(())
    }
}

/// Inicia o comando digitado. Em caso de erro, mantém o diálogo aberto com a mensagem.
fn run_and_remember(st: &mut RunState) -> Option<Result<String, String>> {
    let command = st.text.trim().to_string();
    match commands::launch_new_task(&command, st.elevated) {
        Ok(()) => {
            st.history = commands::push_history(&st.history, &command);
            st.open = false;
            st.error = None;
            st.text.clear();
            let saved = commands::save_history(&st.history);
            Some(saved.map(|()| format!("Tarefa iniciada: {command}")))
        }
        Err(e) => {
            st.error = Some(e);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::process::ProcessKey;

    fn confirm(verb: Verb, n: u32) -> Confirm {
        Confirm { verb, keys: (1..=n).map(|pid| ProcessKey { pid, birth: 1 }).collect() }
    }

    #[test]
    fn single_process_is_named_in_singular() {
        let (_, body, ok) = wording(&confirm(Verb::Terminate, 1));
        assert!(body.starts_with("Encerrar 1 processo?"));
        assert_eq!(ok, "Encerrar");
    }

    #[test]
    fn tree_wording_mentions_children() {
        let (title, body, ok) = wording(&confirm(Verb::TerminateTree, 3));
        assert_eq!(title, "Encerrar árvore de processos");
        assert!(body.contains("3 processos") && body.contains("filhos"));
        assert_eq!(ok, "Encerrar árvore");
    }
}
