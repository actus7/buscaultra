//! Ícones do shell por tipo de arquivo, carregados numa thread e guardados como
//! texturas durante a sessão.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};

use buscaultra_core::search::Row;
use eframe::egui;

use buscaultra_view::format::ext_of;
use crate::shell::{self, Rgba};

/// Extensões cujo ícone depende do próprio arquivo (atalhos, executáveis...).
const PER_FILE: [&str; 9] = ["exe", "ico", "lnk", "url", "cur", "ani", "msc", "scr", "cpl"];

/// `folder`, `.ext` ou o caminho completo (para os tipos de [`PER_FILE`]).
pub fn key(row: &Row) -> String {
    if row.is_dir {
        return "folder".into();
    }
    let ext = ext_of(&row.name);
    if PER_FILE.contains(&ext.as_str()) { row.full_path() } else { format!(".{ext}") }
}

pub fn texture(ctx: &egui::Context, name: &str, img: &Rgba) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.pixels);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

pub struct Icons {
    /// `None` = pedido feito, sem ícone (ou ainda chegando).
    map: HashMap<String, Option<egui::TextureHandle>>,
    tx: Sender<Vec<String>>,
    rx: Receiver<HashMap<String, Rgba>>,
}

impl Icons {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, jobs) = channel::<Vec<String>>();
        let (done, rx) = channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("icones".into())
            .spawn(move || {
                while let Ok(keys) = jobs.recv() {
                    let keys: Vec<String> = std::iter::once(keys).chain(jobs.try_iter()).flatten().collect();
                    if done.send(shell::icons(keys)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("thread de ícones");
        Self { map: HashMap::new(), tx, rx }
    }

    pub fn get(&self, row: &Row) -> Option<egui::TextureId> {
        self.get_key(&key(row))
    }

    /// Textura de uma chave (`folder`, `.ext` ou caminho de executável), se já chegou.
    pub fn get_key(&self, key: &str) -> Option<egui::TextureId> {
        self.map.get(key)?.as_ref().map(|t| t.id())
    }

    /// Pede os ícones que faltam para estas linhas.
    pub fn request<'a>(&mut self, rows: impl Iterator<Item = &'a Row>) {
        self.request_keys(rows.map(key));
    }

    /// Pede os ícones das chaves dadas que ainda não estão no cache (uma vez por chave).
    pub fn request_keys(&mut self, keys: impl Iterator<Item = String>) {
        let missing: HashSet<String> = keys.filter(|k| !self.map.contains_key(k)).collect();
        if missing.is_empty() {
            return;
        }
        for k in &missing {
            self.map.insert(k.clone(), None);
        }
        let _ = self.tx.send(missing.into_iter().collect());
    }

    /// Converte em texturas o que a thread já entregou.
    pub fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(batch) = self.rx.try_recv() {
            for (k, img) in batch {
                let tex = texture(ctx, &format!("icone:{k}"), &img);
                self.map.insert(k, Some(tex));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, is_dir: bool) -> Row {
        Row { name: name.into(), path: r"C:\x".into(), size: 0, modified: 0, created: 0, attrs: 0, is_dir }
    }

    #[test]
    fn key_groups_by_extension_except_per_file_types() {
        assert_eq!(key(&row("a", true)), "folder");
        assert_eq!(key(&row("Nota.TXT", false)), ".txt");
        assert_eq!(key(&row("app.exe", false)), r"C:\x\app.exe");
        assert_eq!(key(&row("LEIAME", false)), ".");
    }
}
