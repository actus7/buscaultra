//! Indexação por varredura de diretórios (FAT/exFAT, rede, pastas extras ou
//! quando não há privilégio para ler a MFT) com atualização via
//! ReadDirectoryChangesW (crate `notify`, usada pelo serviço).

use std::collections::HashMap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::index::{Method, Volume, ATTR_DIRECTORY, ATTR_REPARSE};

/// Mapa caminho→índice usado para aplicar eventos do sistema de arquivos num volume varrido.
pub struct Walker {
    map: HashMap<String, u32>,
    next: u32,
}

struct Child {
    name: String,
    attrs: u32,
    size: u64,
    mtime: u64,
    ctime: u64,
}

fn meta_of(md: &fs::Metadata) -> (u32, u64, u64, u64) {
    let dir = md.is_dir();
    let attrs = md.file_attributes() | if dir { ATTR_DIRECTORY } else { 0 };
    (attrs, if dir { 0 } else { md.file_size() }, md.last_write_time(), md.creation_time())
}

fn list(dir: &Path) -> Vec<Child> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.filter_map(|e| {
        let e = e.ok()?;
        let md = e.metadata().ok()?; // no Windows vem do FindNextFile, sem syscall extra
        let (attrs, size, mtime, ctime) = meta_of(&md);
        Some(Child { name: e.file_name().to_string_lossy().into_owned(), attrs, size, mtime, ctime })
    })
    .collect()
}

fn key(p: &str) -> String {
    p.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

impl Walker {
    /// Varre `root` inteiro (em paralelo, nível a nível).
    pub fn scan(root: &str) -> (Walker, Volume) {
        let root = root.trim_end_matches('\\').to_string();
        let mut vol = Volume::new(&root, Method::Walk, 0);
        let mut w = Walker { map: HashMap::new(), next: 1 };
        w.map.insert(key(&root), 0);
        w.walk_from(&mut vol, 0, PathBuf::from(format!("{root}\\")));
        (w, vol)
    }

    fn walk_from(&mut self, vol: &mut Volume, idx: u32, path: PathBuf) {
        let mut level: Vec<(u32, PathBuf)> = vec![(idx, path)];
        while !level.is_empty() {
            let listed: Vec<(u32, PathBuf, Vec<Child>)> = level
                .into_par_iter()
                .map(|(i, p)| {
                    let c = list(&p);
                    (i, p, c)
                })
                .collect();
            let mut next_level = Vec::new();
            for (parent, ppath, children) in listed {
                for c in children {
                    let cpath = ppath.join(&c.name);
                    let id = self.insert(vol, parent, &cpath, &c);
                    if c.attrs & ATTR_DIRECTORY != 0 && c.attrs & ATTR_REPARSE == 0 {
                        next_level.push((id, cpath));
                    }
                }
            }
            level = next_level;
        }
    }

    fn insert(&mut self, vol: &mut Volume, parent: u32, path: &Path, c: &Child) -> u32 {
        let k = key(&path.to_string_lossy());
        let id = *self.map.entry(k).or_insert_with(|| {
            let id = self.next;
            self.next += 1;
            id
        });
        vol.set(id, parent, &c.name, c.attrs);
        vol.set_meta(id, c.size, c.mtime, c.ctime);
        id
    }

    /// Reflete no índice o estado atual de `path` (criado, alterado, removido ou renomeado).
    pub fn sync_path(&mut self, vol: &mut Volume, path: &Path) {
        let k = key(&path.to_string_lossy());
        match fs::symlink_metadata(path) {
            Ok(md) => {
                let Some(parent_path) = path.parent() else { return };
                let Some(&parent) = self.map.get(&key(&parent_path.to_string_lossy())) else { return };
                let (attrs, size, mtime, ctime) = meta_of(&md);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let is_new = !self.map.contains_key(&k);
                let id = self.insert(vol, parent, path, &Child { name, attrs, size, mtime, ctime });
                if is_new && md.is_dir() && attrs & ATTR_REPARSE == 0 {
                    self.walk_from(vol, id, path.to_path_buf());
                }
            }
            Err(_) => {
                if let Some(id) = self.map.get(&k).copied() {
                    if id == 0 {
                        return;
                    }
                    let prefix = format!("{k}\\");
                    self.map.retain(|p, _| p != &k && !p.starts_with(&prefix));
                    vol.remove_subtree(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_sync_temp_dir() {
        let root = std::env::temp_dir().join(format!("bu-walk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/x.txt"), b"12345").unwrap();
        let (mut w, mut vol) = Walker::scan(&root.to_string_lossy());
        assert_eq!(vol.len(), 3);
        fs::write(root.join("a/novo.md"), b"").unwrap();
        w.sync_path(&mut vol, &root.join("a/novo.md"));
        assert_eq!(vol.len(), 4);
        fs::remove_dir_all(root.join("a/b")).unwrap();
        w.sync_path(&mut vol, &root.join("a/b"));
        assert_eq!(vol.len(), 2);
        let _ = fs::remove_dir_all(&root);
    }
}
