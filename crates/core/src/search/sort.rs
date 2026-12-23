use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;

use super::matcher::ext_of;
use super::{MAX_SORT_KEYS, ResultId, SortField, unpack};
use crate::index::{DirCache, Entry, Filters, NO_RANK, Volume};

/// Ordem padrão, usada quando não há nenhuma chave: nome crescente.
const DEFAULT_KEYS: [(SortField, bool); 1] = [(SortField::Name, false)];

/// Item a ordenar: (valor da primeira chave, posição por nome, id).
type Keyed = (u64, u64, ResultId);

/// Ordena por nome sem a ordem pré-calculada (usada para calculá-la).
pub fn sort_by_name<G: std::ops::Deref<Target = Volume> + Sync>(
    guards: &[G],
    ids: &mut Vec<ResultId>,
) {
    sort_ids(guards, ids, &DEFAULT_KEYS, &Filters::default(), &[]);
}

/// Ordena por `keys` (campo, decrescente), em ordem de prioridade. A primeira chave usa
/// o valor pré-calculado; as seguintes só são comparadas nos empates.
pub(super) fn sort_ids<G: std::ops::Deref<Target = Volume> + Sync>(
    guards: &[G],
    ids: &mut Vec<ResultId>,
    keys: &[(SortField, bool)],
    filters: &Filters,
    order: &[ResultId],
) {
    let keys = if keys.is_empty() {
        &DEFAULT_KEYS[..]
    } else {
        &keys[..keys.len().min(MAX_SORT_KEYS)]
    };
    let ctx = SortCtx::new(guards, keys, filters, order);
    let mut keyed: Vec<Keyed> = ids.par_iter().map(|&id| ctx.keyed(id, keys[0].0)).collect();
    // Os empates finais seguem o sentido da primeira chave, como sempre foi.
    let tail_desc = keys[0].1;
    keyed.par_sort_unstable_by(|a, b| {
        ctx.compare_keys(keys, a, b).then_with(|| {
            let tail =
                a.1.cmp(&b.1)
                    .then_with(|| ctx.value_cmp(SortField::Name, a.2, b.2))
                    .then_with(|| a.2.cmp(&b.2));
            if tail_desc { tail.reverse() } else { tail }
        })
    });
    *ids = keyed.into_iter().map(|k| k.2).collect();
}

/// Consulta por id usada na ordenação: volumes, caches de pasta e ordem por nome.
struct SortCtx<'a> {
    vols: HashMap<u32, &'a Volume>,
    caches: HashMap<u32, Arc<DirCache>>,
    /// Posição de cada volume na ordem de raiz (C: antes de D:).
    vol_pos: HashMap<u32, u64>,
    order: &'a [ResultId],
}

impl<'a> SortCtx<'a> {
    fn new<G: std::ops::Deref<Target = Volume> + Sync>(
        guards: &'a [G],
        keys: &[(SortField, bool)],
        filters: &Filters,
        order: &'a [ResultId],
    ) -> Self {
        let vols: HashMap<u32, &Volume> = guards.iter().map(|g| (g.id, &**g)).collect();
        let by_path = keys.iter().any(|&(f, _)| f == SortField::Path);
        let caches = if by_path {
            vols.iter()
                .map(|(&id, v)| (id, v.dir_cache(filters)))
                .collect()
        } else {
            HashMap::new()
        };
        // Volumes em ordem de raiz (C: antes de D:) para ordenar por pasta.
        let mut roots: Vec<(&str, u32)> = vols.values().map(|v| (v.root.as_str(), v.id)).collect();
        roots.sort();
        let vol_pos = roots
            .iter()
            .enumerate()
            .map(|(i, r)| (r.1, i as u64))
            .collect();
        Self {
            vols,
            caches,
            vol_pos,
            order,
        }
    }

    fn get(&self, id: ResultId) -> Option<(&'a Volume, &'a Entry)> {
        let (v, i) = unpack(id);
        let vol = *self.vols.get(&v)?;
        Some((vol, vol.get(i)?))
    }

    fn keyed(&self, id: ResultId, field: SortField) -> Keyed {
        let Some((v, e)) = self.get(id) else {
            return (u64::MAX, u64::MAX, id);
        };
        let name = self.name_key(id, v, e);
        let value = match field {
            SortField::Name => name,
            SortField::Size => e.size,
            SortField::Modified => e.mtime,
            SortField::Created => e.ctime,
            SortField::Extension => prefix_key(ext_full(v, e)),
            SortField::Path => self.path_key(v, e),
        };
        (value, name, id)
    }

    /// Compara pelas chaves em ordem de prioridade, cada uma no seu sentido.
    fn compare_keys(&self, keys: &[(SortField, bool)], a: &Keyed, b: &Keyed) -> Ordering {
        keys.iter()
            .enumerate()
            .map(|(i, &(field, desc))| {
                let o = if i == 0 {
                    self.primary_cmp(field, a, b)
                } else {
                    self.value_cmp(field, a.2, b.2)
                };
                if desc { o.reverse() } else { o }
            })
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    /// Primeira chave: o valor pré-calculado decide. Nome e extensão são só prefixos
    /// nesse valor, então empatam pela comparação completa.
    fn primary_cmp(&self, field: SortField, a: &Keyed, b: &Keyed) -> Ordering {
        a.0.cmp(&b.0).then_with(|| match field {
            SortField::Name | SortField::Extension => self.value_cmp(field, a.2, b.2),
            _ => Ordering::Equal,
        })
    }

    /// Comparação completa de dois itens por `field`, sem a ordem pré-calculada.
    fn value_cmp(&self, field: SortField, a: ResultId, b: ResultId) -> Ordering {
        let (Some((va, ea)), Some((vb, eb))) = (self.get(a), self.get(b)) else {
            return Ordering::Equal;
        };
        match field {
            SortField::Name => {
                natural_cmp(va.lower(ea), vb.lower(eb)).then_with(|| va.name(ea).cmp(vb.name(eb)))
            }
            SortField::Extension => natural_cmp(ext_full(va, ea), ext_full(vb, eb)),
            SortField::Size => ea.size.cmp(&eb.size),
            SortField::Modified => ea.mtime.cmp(&eb.mtime),
            SortField::Created => ea.ctime.cmp(&eb.ctime),
            SortField::Path => self.path_key(va, ea).cmp(&self.path_key(vb, eb)),
        }
    }

    fn path_key(&self, v: &Volume, e: &Entry) -> u64 {
        let rank = self
            .caches
            .get(&v.id)
            .map_or(u32::MAX, |c| c.path_rank(e.parent));
        let pos = self.vol_pos.get(&v.id).copied().unwrap_or(0);
        (pos << 32) | rank as u64
    }

    /// Chave de nome: posição na ordem global pré-calculada (2p+1); itens novos
    /// ou renomeados entram entre vizinhos via busca binária (2p). Sem ordem
    /// pronta, usa os 8 primeiros bytes da forma natural do nome.
    fn name_key(&self, id: ResultId, v: &Volume, e: &Entry) -> u64 {
        if self.order.is_empty() {
            return prefix_key(v.lower(e));
        }
        let r = v.name_rank(unpack(id).1);
        if r != NO_RANK {
            return r as u64 * 2 + 1;
        }
        let lower = v.lower(e);
        let pos = self.order.partition_point(|&o| match self.get(o) {
            Some((ov, oe)) => natural_cmp(ov.lower(oe), lower) == Ordering::Less,
            None => true,
        });
        pos as u64 * 2
    }
}

/// Extensão em minúsculas; pastas não têm extensão.
fn ext_full<'v>(v: &'v Volume, e: &Entry) -> &'v str {
    if e.is_dir() { "" } else { ext_of(v.lower(e)) }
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
