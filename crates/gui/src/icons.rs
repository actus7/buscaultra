//! Ícones do shell por tipo de arquivo, carregados numa thread e guardados como
//! texturas durante a sessão.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};

use buscaultra_core::search::Row;
use eframe::egui;

use buscaultra_view::format::ext_of;
use crate::shell::{self, Rgba};

/// Extensões cujo ícone depende do próprio arquivo (atalhos, executáveis...).
const PER_FILE: [&str; 9] = ["exe", "ico", "lnk", "url", "cur", "ani", "msc", "scr", "cpl"];
/// Máximo de ícones por caminho guardados; passou disso, sai o mais antigo (e a textura é liberada).
const PATH_LIMIT: usize = 2000;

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

/// Chave de caminho completo (`C:\...`). `folder` e `.ext` não têm barra invertida.
fn is_path_key(key: &str) -> bool {
    key.contains('\\')
}

/// Ordem de entrada das chaves por caminho. Passado o limite, devolve as mais antigas para despejo.
#[derive(Default)]
struct PathOrder {
    queue: VecDeque<String>,
}

impl PathOrder {
    fn push(&mut self, key: String) -> Vec<String> {
        self.queue.push_back(key);
        let excess = self.queue.len().saturating_sub(PATH_LIMIT);
        self.queue.drain(..excess).collect()
    }
}

pub struct Icons {
    /// `None` = pedido feito, sem ícone (ou ainda chegando).
    map: HashMap<String, Option<egui::TextureHandle>>,
    /// Chaves por caminho na ordem de chegada; limitadas por [`PATH_LIMIT`].
    order: PathOrder,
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
        Self { map: HashMap::new(), order: PathOrder::default(), tx, rx }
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
            if is_path_key(k) {
                self.track_path(k);
            }
        }
        let _ = self.tx.send(missing.into_iter().collect());
    }

    /// Registra uma chave por caminho e despeja as mais antigas (o `TextureHandle` libera a textura ao sair).
    fn track_path(&mut self, key: &str) {
        for old in self.order.push(key.to_string()) {
            self.map.remove(&old);
        }
    }

    /// Converte em texturas o que a thread já entregou. Chave despejada enquanto chegava fica de fora.
    pub fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(batch) = self.rx.try_recv() {
            for (k, img) in batch {
                if !self.map.contains_key(&k) {
                    continue;
                }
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

    #[test]
    fn path_order_evicts_the_oldest_keys_past_the_limit() {
        let mut order = PathOrder::default();
        let evicted: Vec<String> = (0..PATH_LIMIT + 3).flat_map(|i| order.push(format!(r"C:\app{i}.exe"))).collect();
        assert_eq!(evicted, [r"C:\app0.exe", r"C:\app1.exe", r"C:\app2.exe"]);
        assert_eq!(order.queue.len(), PATH_LIMIT);
    }

    #[test]
    fn only_full_paths_count_against_the_path_limit() {
        assert!(is_path_key(r"C:\x\app.exe"));
        assert!(!is_path_key("folder"));
        assert!(!is_path_key(".txt"));
    }
}
