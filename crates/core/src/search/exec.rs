use std::cell::OnceCell;
use std::collections::HashMap;
use std::time::Instant;

use rayon::prelude::*;

use super::matcher::{Item, M, Needs, compile};
use super::sort::sort_ids;
use std::sync::Arc;

use super::content::content_readable;
use super::{ContentFilter, Coverage, Outcome, ResultId, SortField, pack, unpack};
use crate::index::{ATTR_HIDDEN, ATTR_SYSTEM, DirCache, Entry, Filters, Index, Volume, read};
use crate::query::{self, Leaf, Node, ParseError, SearchOptions};

// ---------------------------------------------------------------- execução

/// Busca no índice. `content` filtra por conteúdo (recebe `(id, caminho)` e devolve os ids aprovados);
/// o serviço usa uma versão que personifica o usuário do pipe.
pub fn execute(
    index: &Index,
    query: &str,
    opts: &SearchOptions,
    sort: SortField,
    descending: bool,
    content: &ContentFilter<'_>,
) -> Result<Outcome, ParseError> {
    execute_with_filter(index, query, None, opts, sort, descending, content)
}

pub fn execute_with_filter(
    index: &Index,
    query: &str,
    filter: Option<&str>,
    opts: &SearchOptions,
    sort: SortField,
    descending: bool,
    content: &ContentFilter<'_>,
) -> Result<Outcome, ParseError> {
    let t0 = Instant::now();
    let main = query::parse(query, opts)?;
    let filters = filter
        .map(|filter| query::parse(filter, &SearchOptions::default()))
        .transpose()?
        .flatten();
    // Só o que foi digitado é destacado: o escopo ("Em:") marcaria todas as linhas.
    let highlights = query::highlights(&main);
    let node = match (main, filters) {
        (Some(main), Some(filters)) => Some(Node::And(vec![main, filters])),
        (main, filters) => main.or(filters),
    };
    let mut needs = Needs::default();
    let matcher = match &node {
        Some(n) => compile(n, &mut needs, true)?,
        None => M::True,
    };
    let mut generation = index.generation();
    let filters = index.filters();
    let need_dirs = needs.dirs || filters.has_path_rules();

    let vols = index.volumes();
    let guards: Vec<_> = vols.iter().map(|v| read(v)).collect();
    let order = index
        .name_order(generation)
        .filter(|_| generation == index.generation());
    let order = order.as_deref().map_or(&[][..], Vec::as_slice);
    let caches: Vec<Option<Arc<DirCache>>> = guards
        .iter()
        .map(|g| need_dirs.then(|| g.dir_cache(&filters)))
        .collect();

    let hint = if needs.content.is_empty() {
        None
    } else {
        index.content_hint()
    };
    let pruner = hint.as_deref().and_then(|h| h.pruner(&needs.content));
    // Só content: sem outro filtro: arquivos fora do índice não são lidos (seriam milhões).
    let content_only = node.as_ref().is_some_and(only_content);

    let mut ids: Vec<ResultId> = Vec::new();
    for (g, cache) in guards.iter().zip(&caches) {
        let vol: &Volume = g;
        let dirs = cache.as_deref();
        let found: Vec<u32> = (0..vol.entries.len() as u32)
            .into_par_iter()
            .with_min_len(4096)
            .filter(|&i| {
                let e = &vol.entries[i as usize];
                if !e.used() || i == vol.root_idx || hidden(i, e, &filters, dirs) {
                    return false;
                }
                let it = Item {
                    vol,
                    idx: i,
                    e,
                    dirs,
                    full_lower: OnceCell::new(),
                    full: OnceCell::new(),
                };
                matcher.eval(&it)
                    && pruner.as_ref().is_none_or(|p| match p(vol, i) {
                        Coverage::Candidate => true,
                        Coverage::Rejected => false,
                        Coverage::Uncovered => !content_only,
                    })
            })
            .collect();
        if let (Some(h), false) = (&hint, needs.content.is_empty()) {
            h.prioritize(vol, &found);
        }
        ids.extend(found.into_iter().map(|i| pack(vol.id, i)));
    }

    if !needs.content.is_empty() {
        let items: Vec<(ResultId, String)> = ids
            .iter()
            .filter_map(|&id| {
                let (v, i) = unpack(id);
                let g = guards.iter().find(|g| g.id == v)?;
                let e = g.get(i)?;
                if e.is_dir() || !content_readable(g.name(e), e) {
                    return None;
                }
                Some((id, g.full_path(i)?))
            })
            .collect();
        drop(caches);
        drop(guards);
        let matched = content(&needs.content, items);
        // A leitura pode durar segundos. Revalida os candidatos contra o índice atual.
        generation = index.generation();
        let filters = index.filters();
        let vols = index.volumes();
        let guards: Vec<_> = vols.iter().map(|v| read(v)).collect();
        let volumes: HashMap<_, _> = guards
            .iter()
            .map(|vol| {
                let dirs =
                    (needs.dirs || filters.has_path_rules()).then(|| vol.dir_cache(&filters));
                (vol.id, (&**vol, dirs))
            })
            .collect();
        ids = matched
            .into_par_iter()
            .filter_map(|(id, path)| {
                let (volume, idx) = unpack(id);
                let (vol, dirs) = volumes.get(&volume)?;
                let e = vol.get(idx)?;
                let dirs = dirs.as_deref();
                if e.is_dir()
                    || hidden(idx, e, &filters, dirs)
                    || vol.full_path(idx).as_deref() != Some(&path)
                {
                    return None;
                }
                let item = Item {
                    vol,
                    idx,
                    e,
                    dirs,
                    full_lower: OnceCell::new(),
                    full: OnceCell::from(path),
                };
                matcher.eval(&item).then_some(id)
            })
            .collect();
        let order = index
            .name_order(generation)
            .filter(|_| generation == index.generation());
        finish(
            &guards,
            &mut ids,
            needs.dupe,
            sort,
            descending,
            &filters,
            order.as_deref().map_or(&[], Vec::as_slice),
        );
    } else {
        finish(
            &guards, &mut ids, needs.dupe, sort, descending, &filters, order,
        );
    }

    Ok(Outcome {
        ids,
        highlights,
        generation,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

/// O item fica de fora pelas exclusões (ocultos, sistema, pastas excluídas)?
#[inline]
pub fn hidden(i: u32, e: &Entry, f: &Filters, dirs: Option<&DirCache>) -> bool {
    (f.exclude_hidden && e.attrs & ATTR_HIDDEN != 0)
        || (f.exclude_system && e.attrs & ATTR_SYSTEM != 0)
        || dirs.is_some_and(|d| d.excluded(if e.is_dir() { i } else { e.parent }))
}

fn finish<G: std::ops::Deref<Target = Volume> + Sync>(
    guards: &[G],
    ids: &mut Vec<ResultId>,
    dupe: bool,
    sort: SortField,
    desc: bool,
    filters: &Filters,
    order: &[ResultId],
) {
    let vol_of = |v: u32| guards.iter().find(|g| g.id == v).map(|g| &**g);
    if dupe {
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for &id in ids.iter() {
            let (v, i) = unpack(id);
            if let Some(vol) = vol_of(v) {
                if let Some(e) = vol.get(i) {
                    *counts.entry(vol.lower(e)).or_default() += 1;
                }
            }
        }
        ids.retain(|&id| {
            let (v, i) = unpack(id);
            vol_of(v).and_then(|vol| {
                vol.get(i)
                    .map(|e| counts.get(vol.lower(e)).copied().unwrap_or(0) > 1)
            }) == Some(true)
        });
    }
    sort_ids(guards, ids, sort, desc, filters, order);
}

fn only_content(n: &Node) -> bool {
    match n {
        Node::Leaf(Leaf::Content { .. }) => true,
        Node::And(v) => v.iter().all(only_content),
        _ => false,
    }
}
