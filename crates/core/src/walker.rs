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

/// Uma pasta lida, com os filhos dela.
type Level = (PathBuf, Vec<Child>);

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

/// Lê `path` e suas subpastas nível a nível, em paralelo. Pais vêm antes dos filhos na saída.
fn walk_levels(path: PathBuf, children: Vec<Child>, stop: &AtomicBool) -> Vec<Level> {
    let mut out = Vec::new();
    let mut level: Vec<Level> = vec![(path, children)];
    while !level.is_empty() && !stop.load(Ordering::Relaxed) {
        let subdirs: Vec<PathBuf> = level
            .iter()
            .flat_map(|(dir, kids)| {
                kids.iter()
                    .filter(|c| c.attrs & ATTR_DIRECTORY != 0 && c.attrs & ATTR_REPARSE == 0)
                    .map(move |c| dir.join(&c.name))
            })
            .collect();
        out.append(&mut level);
        level = subdirs
            .into_par_iter()
            .filter_map(|dir| {
                if stop.load(Ordering::Relaxed) { return None; }
                let kids = list(fs::read_dir(&dir).ok()?);
                Some((dir, kids))
            })
            .collect();
    }
    out
}

/// Subárvore de `path` (vazia se a pasta não pode ser lida).
fn read_subtree(path: &Path, stop: &AtomicBool) -> Vec<Level> {
    match fs::read_dir(path) {
        Ok(rd) => walk_levels(path.to_path_buf(), list(rd), stop),
        Err(_) => Vec::new(),
    }
}

/// O que o disco disse sobre um caminho. Lido sem a trava do volume: [`Walker::apply`] só grava.
pub struct Probe {
    path: PathBuf,
    key: String,
    disk: Disk,
}

enum Disk {
    /// Não existe mais: sai do índice.
    Missing,
    /// Não pôde ser lido agora: o índice fica como está.
    Unreadable,
    /// Existe. A subárvore vem junto só quando a pasta é nova para o índice.
    Present(Child, Vec<Level>),
}

impl Probe {
    /// Lê `path` no disco. `known_dir`: o índice já tem o caminho como pasta navegável (ver
    /// [`Walker::plan`]), então a subárvore não é lida de novo.
    pub fn read(path: &Path, known_dir: bool, stop: &AtomicBool) -> Probe {
        let disk = match fs::symlink_metadata(path) {
            Ok(md) => match path.file_name().and_then(|n| n.to_str()) {
                Some(name) => {
                    let (attrs, size, mtime, ctime) = meta_of(&md);
                    let traversable = attrs & (ATTR_DIRECTORY | ATTR_REPARSE) == ATTR_DIRECTORY;
                    let tree = if traversable && !known_dir { read_subtree(path, stop) } else { Vec::new() };
                    Disk::Present(Child { name: name.to_owned(), attrs, size, mtime, ctime }, tree)
                }
                None => Disk::Unreadable,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Missing,
            Err(_) => Disk::Unreadable,
        };
        Probe { path: path.to_path_buf(), key: key(&path.to_string_lossy()), disk }
    }
}

impl Walker {
    /// Varre `root` inteiro (em paralelo, nível a nível).
    pub fn scan_until(root: &str, stop: &AtomicBool) -> std::io::Result<Option<(Walker, Volume)>> {
        let root = root.trim_end_matches('\\').to_string();
        let path = PathBuf::from(format!("{root}\\"));
        let tree = walk_levels(path.clone(), list(fs::read_dir(&path)?), stop);
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut vol = Volume::new(&root, Method::Walk, 0);
        let mut w = Walker { map: HashMap::from([(key(&root), 0)]), next: 1 };
        w.insert_tree(&mut vol, tree);
        Ok(Some((w, vol)))
    }

    /// Grava as pastas de [`walk_levels`]. Cada pasta já está no mapa quando chega a vez dos filhos.
    fn insert_tree(&mut self, vol: &mut Volume, tree: Vec<Level>) {
        for (dir, kids) in tree {
            let Some(&parent) = self.map.get(&key(&dir.to_string_lossy())) else { continue };
            for c in &kids {
                self.insert(vol, parent, &dir.join(&c.name), c);
            }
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

    /// Passo sem disco e sem gravação. `None` se `path` não entra na varredura (a raiz). Senão,
    /// diz se o índice já trata o caminho como pasta navegável. O volume só é alterado por quem
    /// varre, então essa informação vale até o [`Walker::apply`] correspondente.
    pub fn plan(&self, vol: &Volume, path: &Path) -> Option<bool> {
        let id = self.map.get(&key(&path.to_string_lossy())).copied();
        if id == Some(0) {
            return None;
        }
        Some(id.and_then(|id| vol.get(id)).is_some_and(|e| e.attrs & (ATTR_DIRECTORY | ATTR_REPARSE) == ATTR_DIRECTORY))
    }

    /// Reflete no índice o que o disco disse ([`Probe::read`]). Retorna `true` se algo mudou.
    pub fn apply(&mut self, vol: &mut Volume, probe: Probe) -> bool {
        let Probe { path, key: k, disk } = probe;
        match disk {
            Disk::Unreadable => false,
            Disk::Missing => self.remove_path(vol, &k),
            Disk::Present(child, tree) => self.apply_present(vol, &path, &k, child, tree),
        }
    }

    /// Tira `k` e tudo que está abaixo dele. `false` se o caminho não estava no índice.
    fn remove_path(&mut self, vol: &mut Volume, k: &str) -> bool {
        let Some(id) = self.map.get(k).copied().filter(|&id| id != 0) else { return false };
        self.forget(k);
        vol.remove_subtree(id);
        true
    }

    /// Esquece `k` e os caminhos abaixo dele no mapa.
    fn forget(&mut self, k: &str) {
        let prefix = format!("{k}\\");
        self.map.retain(|p, _| p != k && !p.starts_with(&prefix));
    }

    fn apply_present(&mut self, vol: &mut Volume, path: &Path, k: &str, c: Child, tree: Vec<Level>) -> bool {
        let Some(parent_path) = path.parent() else { return false };
        let Some(&parent) = self.map.get(&key(&parent_path.to_string_lossy())) else { return false };
        if vol.get(parent).is_none_or(|e| e.attrs & (ATTR_DIRECTORY | ATTR_REPARSE) != ATTR_DIRECTORY) {
            return false;
        }
        if !crate::index::is_searchable_name(&c.name) {
            return false;
        }
        let traversable = c.attrs & (ATTR_DIRECTORY | ATTR_REPARSE) == ATTR_DIRECTORY;
        let old = self.map.get(k).and_then(|&id| vol.get(id).map(|e| (id, *e)));
        let was_traversable = old.is_some_and(|(_, e)| e.attrs & (ATTR_DIRECTORY | ATTR_REPARSE) == ATTR_DIRECTORY);
        if let Some((id, e)) = old {
            if e.parent == parent && e.attrs == c.attrs && e.size == c.size && e.mtime == c.mtime && e.ctime == c.ctime && vol.name(&e) == c.name {
                return false;
            }
            if was_traversable && !traversable {
                self.forget(k);
                vol.remove_subtree(id);
            }
        }
        self.insert(vol, parent, path, &c);
        if traversable && !was_traversable {
            self.insert_tree(vol, tree);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Lê e grava de uma vez, como o worker faz em duas etapas.
    fn sync(w: &mut Walker, vol: &mut Volume, path: &Path) -> bool {
        let stop = AtomicBool::new(false);
        match w.plan(vol, path) {
            Some(known) => w.apply(vol, Probe::read(path, known, &stop)),
            None => false,
        }
    }

    #[test]
    fn scan_and_sync_temp_dir() {
        let root = std::env::temp_dir().join(format!("bu-walk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/x.txt"), b"12345").unwrap();
        let (mut w, mut vol) = Walker::scan_until(&root.to_string_lossy(), &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(vol.len(), 3);
        fs::write(root.join("a/novo.md"), b"").unwrap();
        sync(&mut w, &mut vol, &root.join("a/novo.md"));
        assert_eq!(vol.len(), 4);
        fs::remove_dir_all(root.join("a/b")).unwrap();
        sync(&mut w, &mut vol, &root.join("a/b"));
        assert_eq!(vol.len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn new_folder_brings_its_subtree_in_one_step() {
        let root = std::env::temp_dir().join(format!("bu-walk-nova-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let (mut w, mut vol) = Walker::scan_until(&root.to_string_lossy(), &AtomicBool::new(false)).unwrap().unwrap();
        fs::create_dir_all(root.join("nova/fundo")).unwrap();
        fs::write(root.join("nova/fundo/x.txt"), b"abc").unwrap();
        assert!(sync(&mut w, &mut vol, &root.join("nova")));
        assert_eq!(vol.len(), 3, "pasta, subpasta e arquivo");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "mede o disco real; rodar manualmente"]
    fn lock_time_when_a_folder_with_many_files_appears() {
        let root = std::env::temp_dir().join(format!("bu-walk-trava-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let (mut w, mut vol) = Walker::scan_until(&root.to_string_lossy(), &AtomicBool::new(false)).unwrap().unwrap();
        let dir = root.join("muitos");
        fs::create_dir_all(&dir).unwrap();
        for i in 0..5000 {
            fs::write(dir.join(format!("{i}.txt")), b"abc").unwrap();
        }
        let stop = AtomicBool::new(false);
        // Antes: leitura e gravação dentro da trava.
        let t = Instant::now();
        let known = w.plan(&vol, &dir).unwrap();
        let _ = w.apply(&mut vol, Probe::read(&dir, known, &stop));
        let before = t.elapsed();
        fs::remove_dir_all(&dir).unwrap();
        let _ = w.apply(&mut vol, Probe::read(&dir, true, &stop));
        fs::create_dir_all(&dir).unwrap();
        for i in 0..5000 {
            fs::write(dir.join(format!("{i}.txt")), b"abc").unwrap();
        }
        // Depois: a leitura é feita antes, fora da trava; a trava só cobre a gravação.
        let known = w.plan(&vol, &dir).unwrap();
        let probe = Probe::read(&dir, known, &stop);
        let t = Instant::now();
        let _ = w.apply(&mut vol, probe);
        let after = t.elapsed();
        eprintln!("5000 arquivos numa pasta nova: trava antes {before:?}, trava depois {after:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_root_is_never_probed() {
        let root = std::env::temp_dir().join(format!("bu-walk-raiz-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let (w, vol) = Walker::scan_until(&root.to_string_lossy(), &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(w.plan(&vol, &root), None);
        let _ = fs::remove_dir_all(&root);
    }
}
