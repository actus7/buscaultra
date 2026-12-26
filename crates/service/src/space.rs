//! Pedido `Space`: totais por pasta de um volume, com cache.
//!
//! Montar os totais custa uma passada no volume (centenas de ms em milhões de
//! itens). O cache vale enquanto o índice não muda; com mudanças, é refeito no
//! máximo a cada [`REBUILD_EVERY`] (o mapa ao vivo pede de novo a cada mudança).
//! Sem uso por [`IDLE`], é descartado para devolver a memória.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use buscaultra_core::index::{self, Index};
use buscaultra_core::protocol::{SpaceResponse, MAX_SPACE_BUDGET};
use buscaultra_core::search;
use buscaultra_core::space::Sizes;

/// Cada reconstrução custa ~0,6 a 1 s em 7 milhões de itens: com churn de build, 2 s era ~50% de um núcleo.
const REBUILD_EVERY: Duration = Duration::from_secs(15);
const IDLE: Duration = Duration::from_secs(30);

struct Cached {
    sizes: Arc<Sizes>,
    generation: u64,
    built: Instant,
    used: Instant,
}

static CACHE: Mutex<Option<HashMap<u32, Cached>>> = Mutex::new(None);

/// Caminho relativo a `root`, sem diferenciar maiúsculas (`None` se fora dele).
fn relative<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let head = path.get(..root.len())?;
    if !head.eq_ignore_ascii_case(root) {
        return None;
    }
    let rest = &path[root.len()..];
    (rest.is_empty() || rest.starts_with(['\\', '/'])).then_some(rest)
}

pub fn space(index: &Index, path: &str, budget: usize) -> Result<SpaceResponse, String> {
    let t0 = Instant::now();
    let path = path.trim().trim_end_matches(['\\', '/']);
    let generation = index.generation();
    // O volume de raiz mais longa que contém o caminho (pasta extra dentro de uma unidade).
    let (arc, rel) = index
        .volumes()
        .into_iter()
        .filter_map(|arc| {
            let root = index::read(&arc).root.clone();
            relative(path, &root).map(|rel| (root.len(), arc, rel.to_owned()))
        })
        .max_by_key(|(len, ..)| *len)
        .map(|(_, arc, rel)| (arc, rel))
        .ok_or_else(|| format!("{path} não está em nenhuma unidade indexada"))?;

    // Antes da trava do volume: ver `Index::exclusive`.
    let _turn = index.exclusive();
    let vol = index::read(&arc);
    let sizes = {
        let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        let map = cache.get_or_insert_with(HashMap::new);
        let fresh = map.get(&vol.id).is_some_and(|c| is_fresh(c.built, c.generation, generation));
        if !fresh {
            map.insert(vol.id, Cached { sizes: Arc::new(Sizes::build(&vol)), generation, built: Instant::now(), used: Instant::now() });
        }
        let c = map.get_mut(&vol.id).expect("acabou de ser inserido");
        c.used = Instant::now();
        c.sizes.clone()
    };
    let focus = sizes.find(&vol, &rel).ok_or_else(|| format!("pasta não encontrada: {path}"))?;
    // Mesmas exclusões da busca: o que ela esconde aparece só como tamanho, sem nome.
    let filters = index.filters();
    let dirs = filters.has_path_rules().then(|| vol.dir_cache(&filters));
    let excluded = |i: u32| vol.get(i).is_some_and(|e| search::hidden(i, e, &filters, dirs.as_deref()));
    if focus != vol.root_idx && excluded(focus) {
        return Err(format!("{path} está nas exclusões da busca"));
    }
    let root = sizes.tree(&vol, focus, budget.clamp(1, MAX_SPACE_BUDGET), &excluded);
    let categories = sizes.categories(&vol, focus);
    let full = if focus == vol.root_idx { vol.root.clone() } else { vol.full_path(focus).unwrap_or_else(|| path.to_owned()) };
    let drive = vol.root.get(..2).unwrap_or(&vol.root).to_owned();
    drop(vol);
    let (capacity, free) = disk_space(&drive);
    Ok(SpaceResponse { path: full, root, categories, capacity, free, generation, elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0 })
}

/// Cache vale se o índice não mudou ou se foi montado há menos de [`REBUILD_EVERY`].
fn is_fresh(built: Instant, cached: u64, generation: u64) -> bool {
    cached == generation || built.elapsed() < REBUILD_EVERY
}

/// Descarta os totais sem uso recente (chamado pelo laço do gerenciador).
pub fn evict_idle() {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(map) = cache.as_mut() {
        map.retain(|_, c| c.used.elapsed() < IDLE);
    }
}

/// (capacidade, livre) da unidade, ou zeros.
fn disk_space(drive: &str) -> (u64, u64) {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = format!("{drive}\\").encode_utf16().chain([0]).collect();
    let (mut free_caller, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: caminho terminado em zero e ponteiros de saída válidos.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_caller, &mut total, &mut free) } != 0;
    if ok { (total, free) } else { (0, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_core::index::{Method, Volume, ATTR_DIRECTORY};

    #[test]
    fn cache_survives_index_changes_inside_the_rebuild_window() {
        let now = Instant::now();
        assert!(is_fresh(now, 1, 2), "mudança recente no índice não reconstrói");
        assert!(!is_fresh(now - REBUILD_EVERY - Duration::from_secs(1), 1, 2));
        assert!(is_fresh(now - REBUILD_EVERY - Duration::from_secs(1), 2, 2), "índice igual sempre vale");
    }

    #[test]
    fn answers_for_a_drive_and_a_folder() {
        let index = Index::new();
        let mut v = Volume::new("Q:", Method::Mft, 5);
        v.set(10, 5, "Dados", ATTR_DIRECTORY);
        v.set(11, 10, "a.mp4", 0);
        v.set_meta(11, 1000, 1, 1);
        index.put_volume(Arc::new(std::sync::RwLock::new(v)));

        let drive = space(&index, r"q:\", 100).unwrap();
        assert_eq!((drive.path.as_str(), drive.root.size), ("Q:", 1000));
        let folder = space(&index, r"Q:\dados", 100).unwrap();
        assert_eq!((folder.path.as_str(), folder.root.name.as_str()), (r"Q:\Dados", "Dados"));
        assert!(space(&index, r"Q:\nada", 100).is_err());
        assert!(space(&index, r"Z:\", 100).is_err());
        assert_eq!(relative(r"C:\x", "C:"), Some(r"\x"));
        assert_eq!(relative(r"C:x", "C:"), None);
    }
}
