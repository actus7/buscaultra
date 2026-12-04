use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;

use super::matcher::ext_of;
use super::{ResultId, SortField, unpack};
use crate::index::{DirCache, Entry, Filters, Volume};

/// Ordena por nome sem a ordem pré-calculada (usada para calculá-la).
pub fn sort_by_name<G: std::ops::Deref<Target = Volume> + Sync>(
    guards: &[G],
    ids: &mut Vec<ResultId>,
) {
    sort_ids(
        guards,
        ids,
        SortField::Name,
        false,
        &Filters::default(),
        &[],
    );
}

pub(super) fn sort_ids<G: std::ops::Deref<Target = Volume> + Sync>(
    guards: &[G],
    ids: &mut Vec<ResultId>,
    sort: SortField,
    desc: bool,
    filters: &Filters,
    order: &[ResultId],
) {
    let vols: HashMap<u32, &Volume> = guards.iter().map(|g| (g.id, &**g)).collect();
    let get = |id: ResultId| -> Option<(&Volume, &Entry)> {
        let (v, i) = unpack(id);
        let vol = *vols.get(&v)?;
        Some((vol, vol.get(i)?))
    };
    let caches: HashMap<u32, Arc<DirCache>> = if sort == SortField::Path {
        vols.iter()
            .map(|(&id, v)| (id, v.dir_cache(filters)))
            .collect()
    } else {
        HashMap::new()
    };
    // Volumes em ordem de raiz (C: antes de D:) para ordenar por pasta.
    let mut roots: Vec<(&str, u32)> = vols.values().map(|v| (v.root.as_str(), v.id)).collect();
    roots.sort();
    let vol_pos: HashMap<u32, u64> = roots
        .iter()
        .enumerate()
        .map(|(i, r)| (r.1, i as u64))
        .collect();
    let ext_full = |id: ResultId| -> &str {
        get(id)
            .map(|(v, e)| if e.is_dir() { "" } else { ext_of(v.lower(e)) })
            .unwrap_or("")
    };
    let name_cmp = |a: ResultId, b: ResultId| -> Ordering {
        match (get(a), get(b)) {
            (Some((va, ea)), Some((vb, eb))) => {
                natural_cmp(va.lower(ea), vb.lower(eb)).then_with(|| va.name(ea).cmp(vb.name(eb)))
            }
            _ => Ordering::Equal,
        }
    };
    // Chave de nome: posição na ordem global pré-calculada (2p+1); itens novos
    // ou renomeados entram entre vizinhos via busca binária (2p). Sem ordem
    // pronta, usa os 8 primeiros bytes da forma natural do nome.
    let name_key = |id: ResultId, v: &Volume, e: &Entry| -> u64 {
        if order.is_empty() {
            return prefix_key(v.lower(e));
        }
        let r = v.name_rank(unpack(id).1);
        if r != crate::index::NO_RANK {
            return r as u64 * 2 + 1;
        }
        let lower = v.lower(e);
        let pos = order.partition_point(|&o| match get(o) {
            Some((ov, oe)) => natural_cmp(ov.lower(oe), lower) == Ordering::Less,
            None => true,
        });
        pos as u64 * 2
    };
    let mut keyed: Vec<(u64, u64, ResultId)> = ids
        .par_iter()
        .map(|&id| {
            let Some((v, e)) = get(id) else {
                return (u64::MAX, u64::MAX, id);
            };
            let primary = match sort {
                SortField::Name => 0,
                SortField::Size => e.size,
                SortField::Modified => e.mtime,
                SortField::Created => e.ctime,
                SortField::Extension => {
                    prefix_key(if e.is_dir() { "" } else { ext_of(v.lower(e)) })
                }
                SortField::Path => {
                    let r = caches
                        .get(&v.id)
                        .map_or(u32::MAX, |c| c.path_rank(e.parent));
                    (vol_pos.get(&v.id).copied().unwrap_or(0) << 32) | r as u64
                }
            };
            (primary, name_key(id, v, e), id)
        })
        .collect();
    keyed.par_sort_unstable_by(|a, b| {
        let o = a.0.cmp(&b.0).then_with(|| match sort {
            SortField::Extension => natural_cmp(ext_full(a.2), ext_full(b.2)),
            _ => Ordering::Equal,
        });
        let o = o
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| name_cmp(a.2, b.2))
            .then_with(|| a.2.cmp(&b.2));
        if desc { o.reverse() } else { o }
    });
    *ids = keyed.into_iter().map(|k| k.2).collect();
}

/// Primeiros 8 bytes da "forma natural" do nome: cada sequência de dígitos vira
/// `'0'`, tamanho e dígitos sem zeros à esquerda — mesma ordem de [`natural_cmp`].
pub fn prefix_key(lower: &str) -> u64 {
    let b = lower.as_bytes();
    let mut out = [0u8; 8];
    let mut n = 0;
    let mut i = 0;
    while i < b.len() && n < 8 {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let digits = lower[start..i].trim_start_matches('0').as_bytes();
            for &x in [b'0', digits.len().min(255) as u8].iter().chain(digits) {
                if n == 8 {
                    break;
                }
                out[n] = x;
                n += 1;
            }
        } else {
            out[n] = b[i];
            n += 1;
            i += 1;
        }
    }
    u64::from_be_bytes(out)
}

/// Comparação "natural": `arquivo2` vem antes de `arquivo10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let si = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = a[si..i].trim_start_matches('0');
            let nb = b[sj..j].trim_start_matches('0');
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            if ab[i] != bb[j] {
                return ab[i].cmp(&bb[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j))
}
