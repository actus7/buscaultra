//! Confirmação modal antes de encerrar processos (mesmo estilo dos diálogos da Busca).

use buscaultra_view::format;
use eframe::egui::{self, Button, RichText};

use super::commands::Verb;
use super::state::Confirm;
use crate::theme;

const DIALOG_W: f32 = 400.0;
const BUTTON_SIZE: egui::Vec2 = egui::vec2(96.0, 30.0);

/// `Some(true)` confirma, `Some(false)` cancela, `None` segue aberto.
/// Enter confirma e Esc cancela, como nos outros diálogos.
pub(super) fn confirm(ctx: &egui::Context, c: &Confirm) -> Option<bool> {
    let p = theme::palette(ctx);
    let (title, body, ok) = wording(c);
    let mut answer = None;
    egui::Modal::new(egui::Id::unique("processos-confirmar")).show(ctx, |ui| {
        ui.set_width(DIALOG_W);
        let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        ui.label(RichText::new(title).font(theme::semibold(16.0)).color(p.text));
        ui.add_space(6.0);
        ui.label(RichText::new(body.as_str()).color(p.text2));
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            let cancel = ui.add(Button::new("Cancelar").min_size(BUTTON_SIZE)).clicked();
            let go = ui.add(Button::new(RichText::new(ok).color(p.on_accent)).fill(p.danger).min_size(BUTTON_SIZE)).clicked();
            answer = if go || enter {
                Some(true)
            } else if cancel || esc {
                Some(false)
            } else {
                None
            };
        });
    });
    answer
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
