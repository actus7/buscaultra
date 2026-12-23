//! Entradas de arquivo para "Quem está usando": arquivo arrastado para a janela e item
//! "Quem está usando um arquivo…" do menu ⋯. Pastas arrastadas continuam definindo o escopo da busca.

use std::path::PathBuf;

use eframe::egui;

use super::App;

/// Primeiro arquivo (não pasta) arrastado para a janela.
fn first_dropped_file(ctx: &egui::Context) -> Option<PathBuf> {
    ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .find(|p| p.is_file())
    })
}

impl App {
    /// Arquivo arrastado para a janela abre o diálogo "Quem está usando" para ele.
    pub(super) fn handle_dropped_file(&mut self, ctx: &egui::Context) {
        if let Some(file) = first_dropped_file(ctx) {
            self.filelock.open(ctx, file);
        }
    }

    /// Seletor de arquivo do Windows; o escolhido abre "Quem está usando".
    pub(super) fn pick_file_for_who(&mut self, ctx: &egui::Context) {
        let picked = rfd::FileDialog::new()
            .set_title("Quem está usando um arquivo")
            .pick_file();
        if let Some(file) = picked {
            self.filelock.open(ctx, file);
        }
    }
}
