//! Indexação por varredura de diretórios (FAT/exFAT, rede, pastas extras ou
//! quando não há privilégio para ler a MFT) com atualização via
//! ReadDirectoryChangesW (crate `notify`, usada pelo serviço).

use std::collections::HashMap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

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

fn list(rd: fs::ReadDir) -> Vec<Child> {
    rd.filter_map(|e| {
        let e = e.ok()?;
        let name = e.file_name().into_string().ok()?;
        if !crate::index::is_searchable_name(&name) { return None; }
        let md = e.metadata().ok()?; // no Windows vem do FindNextFile, sem syscall extra
        let (attrs, size, mtime, ctime) = meta_of(&md);
        Some(Child { name, attrs, size, mtime, ctime })
    })
    .collect()
}

fn key(p: &str) -> String {
    p.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

impl Walker {
    /// Varre `root` inteiro (em paralelo, nível a nível).
    pub fn scan_until(root: &str, stop: &AtomicBool) -> std::io::Result<Option<(Walker, Volume)>> {
        let root = root.trim_end_matches('\\').to_string();
        let mut vol = Volume::new(&root, Method::Walk, 0);
        let mut w = Walker { map: HashMap::new(), next: 1 };
        w.map.insert(key(&root), 0);
        let path = PathBuf::from(format!("{root}\\"));
        let children = fs::read_dir(&path)?;
        w.walk_from(&mut vol, 0, path, list(children), stop);
        Ok((!stop.load(Ordering::Relaxed)).then_some((w, vol)))
    }

    fn walk_from(&mut self, vol: &mut Volume, idx: u32, path: PathBuf, children: Vec<Child>, stop: &AtomicBool) {
        let mut listed = vec![(idx, path, children)];
        while !listed.is_empty() && !stop.load(Ordering::Relaxed) {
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
            listed = next_level.into_par_iter().filter_map(|(id, path)| {
                if stop.load(Ordering::Relaxed) { return None; }
                let children = list(fs::read_dir(&path).ok()?);
                Some((id, path, children))
            }).collect();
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
    pub fn sync_path(&mut self, vol: &mut Volume, path: &Path) -> bool {
        let k = key(&path.to_string_lossy());
        // Eventos recursivos podem incluir a raiz ou caminhos fora da árvore varrida.
        if self.map.get(&k) == Some(&0) {
            return false;
        }
        match fs::symlink_metadata(path) {
            Ok(md) => {
                let Some(parent_path) = path.parent() else { return false };
                let Some(&parent) = self.map.get(&key(&parent_path.to_string_lossy())) else { return false };
                if vol.get(parent).is_none_or(|e| e.attrs & (ATTR_DIRECTORY | ATTR_REPARSE) != ATTR_DIRECTORY) {
                    return false;
                }
                let (attrs, size, mtime, ctime) = meta_of(&md);
                let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|n| crate::index::is_searchable_name(n)) else { return false };
                let old = self.map.get(&k).and_then(|&id| vol.get(id).map(|e| (id, *e)));
                let traversable = attrs & (ATTR_DIRECTORY | ATTR_REPARSE) == ATTR_DIRECTORY;
                let was_traversable = old.is_some_and(|(_, e)| e.attrs & (ATTR_DIRECTORY | ATTR_REPARSE) == ATTR_DIRECTORY);
                if let Some((id, e)) = old {
                    if e.parent == parent && e.attrs == attrs && e.size == size && e.mtime == mtime && e.ctime == ctime && vol.name(&e) == name {
                        return false;
                    }
                    if was_traversable && !traversable {
                        let prefix = format!("{k}\\");
                        self.map.retain(|p, _| p != &k && !p.starts_with(&prefix));
                        vol.remove_subtree(id);
                    }
                }
                let id = self.insert(vol, parent, path, &Child { name: name.to_owned(), attrs, size, mtime, ctime });
                if traversable && !was_traversable {
                    if let Ok(children) = fs::read_dir(path) {
                        self.walk_from(vol, id, path.to_path_buf(), list(children), &AtomicBool::new(false));
                    }
                }
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let Some(id) = self.map.get(&k).copied().filter(|&id| id != 0) else { return false };
                let prefix = format!("{k}\\");
                self.map.retain(|p, _| p != &k && !p.starts_with(&prefix));
                vol.remove_subtree(id);
                true
            }
            Err(_) => false,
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
        let (mut w, mut vol) = Walker::scan_until(&root.to_string_lossy(), &AtomicBool::new(false)).unwrap().unwrap();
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
