//! Ações do usuário sobre a seleção, arrastar para fora e exportação.

use std::time::{Duration, Instant};

use eframe::egui;

use super::dialogs::{stem_chars, Dialog};
use super::App;
use crate::actions::{self, Action, Outcome};
use crate::service::{self, Service};

/// Limites herdados da versão web.
const MAX_OPEN: usize = 20;
const CONFIRM_OPEN: usize = 10;
const MAX_FILES: usize = 10_000;
const MAX_TEXT: usize = 100_000;
const MAX_DRAG: usize = 2000;
/// Espera antes de atualizar a lista depois de mudar arquivos (o USN leva um instante).
const REFRESH_DELAY: Duration = Duration::from_millis(700);
const RUNNABLE: [&str; 6] = ["exe", "bat", "cmd", "msi", "ps1", "com"];

impl App {
    /// Ponto único de entrada das ações (menu, teclado, painel).
    pub(super) fn act(&mut self, action: Action) {
        let n = self.results.selected.len();
        if n == 0 {
            return;
        }
        let indices = self.results.selected_indices();
        let single = matches!(action, Action::OpenWith | Action::Terminal | Action::Admin | Action::Properties | Action::Rename(_));
        if single && n != 1 {
            return;
        }
        match &action {
            Action::Open { .. } if n > MAX_OPEN => {
                self.toast_error(format!("Selecione no máximo {MAX_OPEN} itens para abrir ({n} selecionados)."));
            }
            Action::Open { .. } if n > CONFIRM_OPEN => {
                self.dialog = Some(Dialog::Confirm {
                    title: "Abrir vários itens".into(),
                    text: format!("Abrir {n} itens?"),
                    ok: "Abrir".into(),
                    danger: false,
                    action,
                    indices,
                });
            }
            Action::CopyFiles { .. } if n > MAX_FILES => {
                self.toast_error("Selecione no máximo 10.000 itens para copiar ou recortar.");
            }
            Action::Delete { .. } if n > MAX_FILES => self.toast_error("Selecione até 10.000 itens para excluir por vez."),
            Action::Delete { permanent } => {
                let what = match (n, self.results.row(indices[0])) {
                    (1, Some(r)) => format!("\"{}\"", r.name),
                    _ => format!("{n} itens"),
                };
                let (title, text, ok) = if *permanent {
                    ("Excluir permanentemente", format!("Excluir {what} para sempre? Isso não pode ser desfeito."), "Excluir")
                } else {
                    ("Mover para a Lixeira", format!("Mover {what} para a Lixeira?"), "Mover para a Lixeira")
                };
                self.dialog =
                    Some(Dialog::Confirm { title: title.into(), text, ok: ok.into(), danger: true, action, indices });
            }
            Action::Rename(_) => {
                let Some(r) = self.results.row(indices[0]) else { return };
                let stem = stem_chars(&r.name, r.is_dir);
                self.dialog = Some(Dialog::Rename { index: indices[0], original: r.name.clone(), name: r.name.clone(), stem, fresh: true });
            }
            Action::CopyText(_) => self.run_action(action, indices.into_iter().take(MAX_TEXT).collect()),
            _ => self.run_action(action, indices),
        }
    }

    pub(super) fn run_action(&mut self, action: Action, indices: Vec<usize>) {
        let source = self.results.source(indices);
        actions::spawn(&self.ctx, &self.outcomes_tx, source, action, self.hwnd);
    }

    pub(super) fn on_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Info(text) => self.toast(text),
            Outcome::Error(text) => self.toast_error(text),
            Outcome::Clipboard(text, info) => {
                self.ctx.copy_text(text);
                self.toast(info);
            }
            Outcome::Refresh(info) => {
                self.toast(info);
                self.refresh_at = Some(Instant::now() + REFRESH_DELAY);
            }
            Outcome::Locked { paths, message } => {
                self.refresh_at = Some(Instant::now() + REFRESH_DELAY);
                self.offer_force(paths, message);
            }
        }
    }

    /// Item único selecionado (para o menu de contexto).
    pub(super) fn single_row(&self) -> Option<&buscaultra_core::search::Row> {
        let mut it = self.results.selected.iter();
        match (it.next(), it.next()) {
            (Some(&i), None) => self.results.row(i),
            _ => None,
        }
    }

    pub(super) fn is_runnable(name: &str) -> bool {
        RUNNABLE.contains(&buscaultra_view::format::ext_of(name).as_str())
    }

    /// "Buscar nesta pasta": vira o escopo "Em:" e mantém o texto e o modo.
    pub(super) fn search_in(&mut self, folder: &str) {
        self.set_scope(Some(folder));
    }

    /// Arrasta a seleção para fora (Explorer, e-mail...). Bloqueia até soltar.
    pub(super) fn drag_out(&mut self, frame: &eframe::Frame) {
        let indices: Vec<usize> = self.results.selected.iter().copied().take(MAX_DRAG).collect();
        let rows = match self.results.source(indices).gather(&mut Service::default()) {
            Ok(rows) => rows,
            Err(e) => return self.toast_error(e),
        };
        let paths = rows.iter().map(|r| r.full_path().into()).collect();
        let image = drag::Image::Raw(include_bytes!("../../icons/32x32.png").to_vec());
        if let Err(e) = drag::start_drag(frame, drag::DragItem::Files(paths), image, |_, _| {}, drag::Options::default()) {
            self.toast_error(e.to_string());
        }
    }

    /// Exporta todos os resultados (CSV, EFU ou TXT) numa thread.
    pub(super) fn export(&mut self) {
        if self.results.total == 0 {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("resultados.csv")
            .add_filter("CSV", &["csv"])
            .add_filter("Lista de arquivos (EFU)", &["efu"])
            .add_filter("Texto (um caminho por linha)", &["txt"])
            .save_file()
        else {
            return;
        };
        let params = self.params();
        let (ctx, tx) = (self.ctx.clone(), self.outcomes_tx.clone());
        self.toast("Exportando…");
        std::thread::spawn(move || {
            let outcome = match service::export(&path, &params) {
                Ok(()) => Outcome::Info(format!("Exportado: {}", path.display())),
                Err(e) => Outcome::Error(e),
            };
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    pub(super) fn apply_refresh(&mut self, ctx: &egui::Context) {
        let Some(at) = self.refresh_at else { return };
        let now = Instant::now();
        if now >= at {
            self.refresh_at = None;
            self.search(true);
        } else {
            ctx.request_repaint_after(at - now);
        }
    }
}
