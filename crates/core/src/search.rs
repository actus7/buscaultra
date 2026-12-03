//! Execução de buscas: compila a árvore da consulta, filtra todas as entradas em
//! paralelo (rayon), aplica conteúdo/duplicados e ordena.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use memchr::memmem::Finder;
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::index::{filetime_to_unix_ms, read, DirCache, Entry, Filters, Index, Volume, ATTR_HIDDEN, ATTR_SYSTEM};
use crate::query::{self, Leaf, Node, ParseError, Range, SearchOptions};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    #[default]
    Name,
    Path,
    Size,
    Extension,
    Modified,
    Created,
}

/// Resultado: `(id do volume << 32) | índice da entrada`.
pub type ResultId = u64;

#[inline]
fn pack(vol: u32, idx: u32) -> ResultId {
    ((vol as u64) << 32) | idx as u64
}
#[inline]
pub fn unpack(id: ResultId) -> (u32, u32) {
    ((id >> 32) as u32, id as u32)
}

/// Linha enviada para a interface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Row {
    pub name: String,
    /// Pasta que contém o item (`C:\` para itens na raiz).
    pub path: String,
    pub size: u64,
    /// ms Unix (0 = desconhecido)
    pub modified: i64,
    pub created: i64,
    pub attrs: u32,
    pub is_dir: bool,
}

impl Row {
    pub fn full_path(&self) -> String {
        join_path(&self.path, &self.name)
    }
}

pub fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

/// Termo de busca por conteúdo.
#[derive(Debug, Clone)]
pub struct ContentTerm {
    pub text: String,
    pub case: bool,
}

/// O que o índice de conteúdo sabe sobre um arquivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// Indexado e pode conter os termos: precisa ser lido.
    Candidate,
    /// Indexado e com certeza não contém os termos.
    Rejected,
    /// Fora do índice (não elegível ou pendente).
    Uncovered,
}

pub type Pruner<'a> = Box<dyn Fn(&Volume, u32) -> Coverage + Sync + 'a>;

/// Índice de conteúdo consultado pela busca antes de ler arquivos.
pub trait ContentHint: Send + Sync {
    /// `None` quando o índice não restringe estes termos (curtos demais, desligado...).
    fn pruner(&self, terms: &[ContentTerm]) -> Option<Pruner<'_>>;
    /// Arquivos de `vol` que a busca vai conferir no disco: o índice pode adiantá-los.
    fn prioritize(&self, _vol: &Volume, _items: &[u32]) {}
}

type ContentFilter<'a> = dyn Fn(&[ContentTerm], Vec<(ResultId, String)>) -> Vec<(ResultId, String)> + Sync + 'a;

/// Saída de uma busca (antes da paginação).
pub struct Outcome {
    pub generation: u64,
    pub ids: Vec<ResultId>,
    pub highlights: Vec<String>,
    pub elapsed_ms: f64,
}

// ---------------------------------------------------------------- matcher

enum M {
    And(Vec<M>),
    Or(Vec<M>),
    Not(Box<M>),
    True,
    Sub { finder: Box<Finder<'static>>, case: bool, path: bool },
    Re { re: Regex, path: bool },
    Folder(bool),
    Ext(HashSet<String>),
    Size(Range),
    Modified(Range),
    Created(Range),
    Attrib(u32),
    Parent(String),
    Depth(Range),
    Len(Range),
    Start { text: String, case: bool },
    End { text: String, case: bool },
}

#[derive(Default)]
struct Needs {
    dirs: bool,
    content: Vec<ContentTerm>,
    dupe: bool,
}

fn compile(n: &Node, needs: &mut Needs, global_filters: bool) -> Result<M, ParseError> {
    Ok(match n {
        Node::And(v) => {
            let mut parts: Vec<M> = v.iter().map(|c| compile(c, needs, global_filters)).collect::<Result<_, _>>()?;
            // Avalia primeiro os testes baratos (E é comutativo).
            parts.sort_by_key(M::cost);
            M::And(parts)
        }
        Node::Or(v) => M::Or(v.iter().map(|c| compile(c, needs, false)).collect::<Result<_, _>>()?),
        Node::Not(c) => M::Not(Box::new(compile(c, needs, false)?)),
        Node::Leaf(l) => match l {
            Leaf::Text(t) => {
                if t.path {
                    needs.dirs = true;
                }
                let is_wild = !t.regex && (t.text.contains('*') || t.text.contains('?'));
                if is_wild && !t.whole_word && !t.path {
                    if let Some(m) = simple_wildcard(&t.text, t.case) {
                        return Ok(m);
                    }
                }
                if t.regex || is_wild || t.whole_word {
                    let pat = if t.regex {
                        if t.case { t.text.clone() } else { format!("(?i){}", t.text) }
                    } else if is_wild {
                        query::wildcard_to_regex(&t.text, t.case)
                    } else {
                        format!("{}\\b{}\\b", if t.case { "" } else { "(?i)" }, regex::escape(&t.text))
                    };
                    let re = Regex::new(&pat).map_err(|e| ParseError(format!("Expressão regular inválida: {e}")))?;
                    M::Re { re, path: t.path }
                } else {
                    let needle = if t.case { t.text.clone() } else { t.text.to_lowercase() };
                    M::Sub { finder: Box::new(Finder::new(needle.as_bytes()).into_owned()), case: t.case, path: t.path }
                }
            }
            Leaf::Folder(f) => M::Folder(*f),
            Leaf::Ext(v) => M::Ext(v.iter().cloned().collect()),
            Leaf::Size(r) => M::Size(*r),
            Leaf::Modified(r) => M::Modified(*r),
            Leaf::Created(r) => M::Created(*r),
            Leaf::Attrib(a) => M::Attrib(*a),
            Leaf::Parent(p) => {
                needs.dirs = true;
                M::Parent(p.clone())
            }
            Leaf::Depth(r) => {
                needs.dirs = true;
                M::Depth(*r)
            }
            Leaf::Len(r) => M::Len(*r),
            Leaf::StartWith { text, case } => {
                M::Start { text: if *case { text.clone() } else { text.to_lowercase() }, case: *case }
            }
            Leaf::EndWith { text, case } => {
                M::End { text: if *case { text.clone() } else { text.to_lowercase() }, case: *case }
            }
            Leaf::Content { text, case } => {
                if !global_filters {
                    return Err(ParseError("Use content: como filtro combinado com E, fora de OU ou NÃO".into()));
                }
                needs.content.push(ContentTerm { text: text.clone(), case: *case });
                M::True
            }
            Leaf::Dupe => {
                if !global_filters {
                    return Err(ParseError("Use dupe: como filtro combinado com E, fora de OU ou NÃO".into()));
                }
                needs.dupe = true;
                M::True
            }
        },
    })
}

/// `*abc` / `abc*` / `*abc*` / `*` sem regex (o caso mais comum, ex.: `*.pdf`).
fn simple_wildcard(text: &str, case: bool) -> Option<M> {
    if text.contains('?') {
        return None;
    }
    let (starts, ends) = (text.starts_with('*'), text.ends_with('*'));
    let lit = text.trim_matches('*');
    if lit.contains('*') {
        return None;
    }
    let lit = if case { lit.to_string() } else { lit.to_lowercase() };
    Some(match (starts, ends) {
        _ if lit.is_empty() => M::True,
        (true, true) => M::Sub { finder: Box::new(Finder::new(lit.as_bytes()).into_owned()), case, path: false },
        (true, false) => M::End { text: lit, case },
        (false, true) => M::Start { text: lit, case },
        (false, false) => return None,
    })
}

struct Item<'a> {
    vol: &'a Volume,
    idx: u32,
    e: &'a Entry,
    dirs: Option<&'a DirCache>,
    full_lower: OnceCell<String>,
    full: OnceCell<String>,
}

impl Item<'_> {
    fn name(&self) -> &str {
        self.vol.name(self.e)
    }
    fn lower(&self) -> &str {
        self.vol.lower(self.e)
    }
    fn full_lower(&self) -> &str {
        self.full_lower.get_or_init(|| {
            let dir = self.dirs.and_then(|d| d.lower_path(self.e.parent)).unwrap_or("");
            let mut s = String::with_capacity(dir.len() + 1 + self.lower().len());
            s.push_str(dir);
            s.push('\\');
            s.push_str(self.lower());
            s
        })
    }
    fn full(&self) -> &str {
        self.full.get_or_init(|| self.vol.full_path(self.idx).unwrap_or_default())
    }
}

fn ext_of(lower_name: &str) -> &str {
    match lower_name.rfind('.') {
        Some(p) if p > 0 => &lower_name[p + 1..],
        _ => "",
    }
}

impl M {
    /// Custo relativo de avaliação (para ordenar termos de um E).
    fn cost(&self) -> u8 {
        match self {
            M::True | M::Folder(_) | M::Size(_) | M::Modified(_) | M::Created(_) | M::Attrib(_) => 0,
            M::Ext(_) | M::Start { .. } | M::End { .. } | M::Len(_) => 1,
            M::Sub { path: false, .. } => 2,
            M::Depth(_) | M::Parent(_) => 3,
            M::Re { path: false, .. } => 4,
            M::Sub { path: true, .. } => 5,
            M::Not(m) => m.cost(),
            M::And(v) | M::Or(v) => v.iter().map(M::cost).max().unwrap_or(0) + 1,
            M::Re { path: true, .. } => 7,
        }
    }

    fn eval(&self, it: &Item) -> bool {
        match self {
            M::And(v) => v.iter().all(|m| m.eval(it)),
            M::Or(v) => v.iter().any(|m| m.eval(it)),
            M::Not(m) => !m.eval(it),
            M::True => true,
            M::Sub { finder, case, path } => {
                let hay = match (path, case) {
                    (false, false) => it.lower(),
                    (false, true) => it.name(),
                    (true, false) => it.full_lower(),
                    (true, true) => it.full(),
                };
                finder.find(hay.as_bytes()).is_some()
            }
            M::Re { re, path } => re.is_match(if *path { it.full() } else { it.name() }),
            M::Folder(f) => it.e.is_dir() == *f,
            M::Ext(set) => !it.e.is_dir() && set.contains(ext_of(it.lower())),
            M::Size(r) => !it.e.is_dir() && r.contains(it.e.size),
            M::Modified(r) => r.contains(it.e.mtime),
            M::Created(r) => r.contains(it.e.ctime),
            M::Attrib(a) => it.e.attrs & a == *a,
            M::Parent(p) => it.dirs.and_then(|d| d.lower_path(it.e.parent)) == Some(p.as_str()),
            M::Depth(r) => r.contains(it.dirs.map_or(0, |d| d.depth(it.e.parent)) as u64 + 1),
            M::Len(r) => r.contains(it.name().chars().count() as u64),
            M::Start { text, case } => if *case { it.name() } else { it.lower() }.starts_with(text.as_str()),
            M::End { text, case } => if *case { it.name() } else { it.lower() }.ends_with(text.as_str()),
        }
    }
}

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
    let filters = filter.map(|filter| query::parse(filter, &SearchOptions::default())).transpose()?.flatten();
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
    let order = index.name_order(generation).filter(|_| generation == index.generation());
    let order = order.as_deref().map_or(&[][..], Vec::as_slice);
    let caches: Vec<Option<Arc<DirCache>>> =
        guards.iter().map(|g| need_dirs.then(|| g.dir_cache(&filters))).collect();

    let hint = if needs.content.is_empty() { None } else { index.content_hint() };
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
                let it = Item { vol, idx: i, e, dirs, full_lower: OnceCell::new(), full: OnceCell::new() };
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
        let volumes: HashMap<_, _> = guards.iter().map(|vol| {
            let dirs = (needs.dirs || filters.has_path_rules()).then(|| vol.dir_cache(&filters));
            (vol.id, (&**vol, dirs))
        }).collect();
        ids = matched.into_par_iter().filter_map(|(id, path)| {
            let (volume, idx) = unpack(id);
            let (vol, dirs) = volumes.get(&volume)?;
            let e = vol.get(idx)?;
            let dirs = dirs.as_deref();
            if e.is_dir() || hidden(idx, e, &filters, dirs) || vol.full_path(idx).as_deref() != Some(&path) {
                return None;
            }
            let item = Item { vol, idx, e, dirs, full_lower: OnceCell::new(), full: OnceCell::from(path) };
            matcher.eval(&item).then_some(id)
        }).collect();
        let order = index.name_order(generation).filter(|_| generation == index.generation());
        finish(&guards, &mut ids, needs.dupe, sort, descending, &filters, order.as_deref().map_or(&[], Vec::as_slice));
    } else {
        finish(&guards, &mut ids, needs.dupe, sort, descending, &filters, order);
    }

    Ok(Outcome { ids, highlights, generation, elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0 })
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
            vol_of(v).and_then(|vol| vol.get(i).map(|e| counts.get(vol.lower(e)).copied().unwrap_or(0) > 1)) == Some(true)
        });
    }
    sort_ids(guards, ids, sort, desc, filters, order);
}

/// Ordena por nome sem a ordem pré-calculada (usada para calculá-la).
pub fn sort_by_name<G: std::ops::Deref<Target = Volume> + Sync>(guards: &[G], ids: &mut Vec<ResultId>) {
    sort_ids(guards, ids, SortField::Name, false, &Filters::default(), &[]);
}

fn sort_ids<G: std::ops::Deref<Target = Volume> + Sync>(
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
        vols.iter().map(|(&id, v)| (id, v.dir_cache(filters))).collect()
    } else {
        HashMap::new()
    };
    // Volumes em ordem de raiz (C: antes de D:) para ordenar por pasta.
    let mut roots: Vec<(&str, u32)> = vols.values().map(|v| (v.root.as_str(), v.id)).collect();
    roots.sort();
    let vol_pos: HashMap<u32, u64> = roots.iter().enumerate().map(|(i, r)| (r.1, i as u64)).collect();
    let ext_full = |id: ResultId| -> &str {
        get(id).map(|(v, e)| if e.is_dir() { "" } else { ext_of(v.lower(e)) }).unwrap_or("")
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
            let Some((v, e)) = get(id) else { return (u64::MAX, u64::MAX, id) };
            let primary = match sort {
                SortField::Name => 0,
                SortField::Size => e.size,
                SortField::Modified => e.mtime,
                SortField::Created => e.ctime,
                SortField::Extension => prefix_key(if e.is_dir() { "" } else { ext_of(v.lower(e)) }),
                SortField::Path => {
                    let r = caches.get(&v.id).map_or(u32::MAX, |c| c.path_rank(e.parent));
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
        let o = o.then_with(|| a.1.cmp(&b.1)).then_with(|| name_cmp(a.2, b.2)).then_with(|| a.2.cmp(&b.2));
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

/// Monta as linhas de uma página de resultados.
pub fn rows(index: &Index, ids: &[ResultId]) -> Vec<Row> {
    let vols = index.volumes();
    let guards: Vec<_> = vols.iter().map(|v| read(v)).collect();
    ids.iter()
        .filter_map(|&id| {
            let (v, i) = unpack(id);
            guards
                .iter()
                .find(|g| g.id == v)
                .and_then(|g| {
                    let e = g.get(i)?;
                    let mut dir = g.full_path(e.parent)?;
                    if dir.ends_with(':') || dir.is_empty() {
                        dir.push('\\');
                    }
                    Some(Row {
                        name: g.name(e).to_string(),
                        path: dir,
                        size: e.size,
                        modified: filetime_to_unix_ms(e.mtime),
                        created: filetime_to_unix_ms(e.ctime),
                        attrs: e.attrs,
                        is_dir: e.is_dir(),
                    })
                })
        })
        .collect()
}

/// Filtro de conteúdo simples (sem personificação).
pub fn content_filter_plain(terms: &[ContentTerm], items: Vec<(ResultId, String)>) -> Vec<(ResultId, String)> {
    items.into_par_iter().filter(|(_, p)| file_contains(p, terms)).collect()
}

/// Verifica se o arquivo contém todos os termos. Lê até 64 MiB; arquivos
/// binários (NUL no início, sem BOM UTF-16) são descartados. Sem `case`,
/// ignora maiúsculas e acentos.
pub fn file_contains(path: &str, terms: &[ContentTerm]) -> bool {
    const MAX: u64 = 64 << 20;
    use buscaultra_content::{doc, text};
    use std::io::Read;
    let Ok(f) = doc::open_shared(std::path::Path::new(path)) else { return false };
    let mut buf = Vec::new();
    if f.take(MAX).read_to_end(&mut buf).is_err() {
        return false;
    }
    let Some(decoded) = text::decode(&buf) else { return false };
    let exact: Vec<&str> = terms.iter().filter(|t| t.case).map(|t| t.text.as_str()).collect();
    let loose: Vec<&str> = terms.iter().filter(|t| !t.case).map(|t| t.text.as_str()).collect();
    (exact.is_empty() || doc::contains_all(&decoded, &exact, true))
        && (loose.is_empty() || doc::contains_all(&decoded, &loose, false))
}

fn only_content(n: &Node) -> bool {
    match n {
        Node::Leaf(Leaf::Content { .. }) => true,
        Node::And(v) => v.iter().all(only_content),
        _ => false,
    }
}

/// Vale a pena abrir para procurar conteúdo? Decide só pelos metadados.
pub fn content_readable(name: &str, e: &Entry) -> bool {
    e.size > 0 && e.attrs & buscaultra_content::doc::ATTR_DONT_OPEN == 0 && !buscaultra_content::doc::binary_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Method, ATTR_DIRECTORY};
    use std::sync::RwLock;

    fn idx() -> Index {
        let mut v = Volume::new("C:", Method::Walk, 0);
        v.set(1, 0, "Users", ATTR_DIRECTORY);
        v.set(2, 1, "Ana", ATTR_DIRECTORY);
        v.set(3, 2, "Relatório Final.PDF", 0);
        v.set_meta(3, 3 << 20, 0, 0);
        v.set(4, 2, "musica10.mp3", 0);
        v.set(5, 2, "musica2.mp3", 0);
        v.set(6, 1, "musica2.mp3", 0);
        v.set(7, 0, "node_modules", ATTR_DIRECTORY);
        v.set(8, 7, "lixo.js", 0);
        let i = Index::new();
        i.put_volume(Arc::new(RwLock::new(v)));
        i
    }

    fn names(i: &Index, q: &str) -> Vec<String> {
        names_opts(i, q, &SearchOptions::default(), SortField::Name)
    }
    fn names_opts(i: &Index, q: &str, o: &SearchOptions, s: SortField) -> Vec<String> {
        let out = execute(i, q, o, s, false, &content_filter_plain).unwrap();
        rows(i, &out.ids).into_iter().map(|r| r.name).collect()
    }

    #[test]
    fn basic_queries() {
        let i = idx();
        assert_eq!(names(&i, "relat"), vec!["Relatório Final.PDF"]);
        assert_eq!(names(&i, "*.mp3"), vec!["musica2.mp3", "musica2.mp3", "musica10.mp3"]);
        assert_eq!(names(&i, "musica*"), vec!["musica2.mp3", "musica2.mp3", "musica10.mp3"]);
        assert_eq!(names(&i, "*FINAL*"), vec!["Relatório Final.PDF"]);
        assert_eq!(names(&i, "m*3").len(), 3);
        assert_eq!(names(&i, "mp3 !10"), vec!["musica2.mp3", "musica2.mp3"]);
        assert_eq!(names(&i, r"users\ana\ mp3").len(), 2);
        assert_eq!(names(&i, "size:>1mb"), vec!["Relatório Final.PDF"]);
        assert_eq!(names(&i, "folder:"), vec!["Ana", "node_modules", "Users"]);
        assert_eq!(names(&i, "dupe: mp3"), vec!["musica2.mp3", "musica2.mp3"]);
        assert_eq!(names(&i, r"parent:c:\users"), vec!["Ana", "musica2.mp3"]);
        assert_eq!(names(&i, "depth:1"), vec!["node_modules", "Users"]);
        assert_eq!(names(&i, "audio:").len(), 3);
        assert_eq!(names(&i, "ww:final"), vec!["Relatório Final.PDF"]);
        assert!(names(&i, "ww:fin").is_empty());
        let case = SearchOptions { match_case: true, ..Default::default() };
        assert!(names_opts(&i, "relatório", &case, SortField::Name).is_empty());
        let rx = SearchOptions { regex: true, ..Default::default() };
        assert_eq!(names_opts(&i, r"^musica\d\.", &rx, SortField::Name), vec!["musica2.mp3", "musica2.mp3"]);
    }

    #[test]
    fn precomputed_order_matches_direct_sort() {
        let i = idx();
        let before = names(&i, "");
        i.rebuild_name_order();
        assert_eq!(names(&i, ""), before);
        // item novo (sem posição calculada) entra no lugar certo
        let v = i.volumes()[0].clone();
        crate::index::write(&v).set(20, 0, "musica3.mp3", 0);
        assert_eq!(names(&i, "*.mp3"), vec!["musica2.mp3", "musica2.mp3", "musica3.mp3", "musica10.mp3"]);
        let s = names_opts(&i, "", &SearchOptions::default(), SortField::Path);
        assert_eq!(s.first().unwrap(), "musica3.mp3");
    }

    #[test]
    fn exclusions_and_sort() {
        let i = idx();
        i.set_filters(&["*\\node_modules".into()], false, false);
        assert!(names(&i, "lixo").is_empty());
        assert!(names(&i, "node_modules").is_empty());
        let s = names_opts(&i, "file:", &SearchOptions::default(), SortField::Size);
        assert_eq!(s.last().unwrap(), "Relatório Final.PDF");
        let r = rows(&i, &execute(&i, "relat", &SearchOptions::default(), SortField::Name, false, &content_filter_plain).unwrap().ids);
        assert_eq!(r[0].full_path(), r"C:\Users\Ana\Relatório Final.PDF");
    }

    #[test]
    fn rejects_global_filters_inside_or_and_not() {
        let i = idx();
        for q in ["!content:teste", "<dupe: | *.pdf>"] {
            assert!(execute(&i, q, &SearchOptions::default(), SortField::Name, false, &content_filter_plain).is_err());
        }
    }

    #[test]
    fn combines_regex_with_metadata_filters() {
        let i = idx();
        let opts = SearchOptions { regex: true, ..Default::default() };
        let result = execute_with_filter(&i, "^relat", Some("ext:pdf size:>1mb"), &opts,
            SortField::Name, false, &content_filter_plain).unwrap();
        assert_eq!(result.ids.len(), 1);
        let result = execute_with_filter(&i, "^relat", Some("ext:pdf size:<1mb"), &opts,
            SortField::Name, false, &content_filter_plain).unwrap();
        assert!(result.ids.is_empty());
        let result = execute_with_filter(&i, "mp3 | relat", Some("ext:pdf"), &SearchOptions::default(),
            SortField::Name, false, &content_filter_plain).unwrap();
        assert_eq!(rows(&i, &result.ids)[0].name, "Relatório Final.PDF");
        assert_eq!(result.ids.len(), 1);
    }

    #[test]
    fn folder_filter_is_not_highlighted() {
        let i = idx();
        let result = execute_with_filter(&i, "musica", Some(r#""C:\Users\Ana\""#), &SearchOptions::default(),
            SortField::Name, false, &content_filter_plain).unwrap();
        assert_eq!(result.ids.len(), 2);
        assert!(result.highlights.iter().all(|h| !h.contains("ana")), "{:?}", result.highlights);
        assert!(result.highlights.iter().any(|h| h == "musica"), "{:?}", result.highlights);
    }

    #[test]
    fn content_hint_prunes_before_reading() {
        struct Hint;
        impl ContentHint for Hint {
            fn pruner(&self, _: &[ContentTerm]) -> Option<Pruner<'_>> {
                // 4 candidato, 5 descartado, 6 fora do índice.
                Some(Box::new(|_, i| match i {
                    4 => Coverage::Candidate,
                    5 => Coverage::Rejected,
                    _ => Coverage::Uncovered,
                }))
            }
        }
        let i = idx();
        let volume = i.volumes()[0].clone();
        {
            let mut v = crate::index::write(&volume);
            for (n, parent, name) in [(4, 2, "a.txt"), (5, 2, "b.txt"), (6, 1, "c.txt")] {
                v.set(n, parent, name, 0);
                v.set_meta(n, 10, 0, 0);
            }
        }
        i.set_content_hint(Arc::new(Hint));
        let id = read(&volume).id;
        let read_all = |_: &[ContentTerm], c: Vec<(ResultId, String)>| c;
        let mut r = execute(&i, "ext:txt content:teste", &SearchOptions::default(), SortField::Name, false, &read_all).unwrap();
        r.ids.sort();
        assert_eq!(r.ids, vec![pack(id, 4), pack(id, 6)]);
        let r = execute(&i, "content:teste", &SearchOptions::default(), SortField::Name, false, &read_all).unwrap();
        assert_eq!(r.ids, vec![pack(id, 4)]);
    }

    #[test]
    fn content_results_are_revalidated_after_index_changes() {
        let i = idx();
        let volume = i.volumes()[0].clone();
        {
            let mut v = crate::index::write(&volume);
            for (n, name) in [(4, "a.txt"), (5, "b.txt")] {
                v.set(n, 2, name, 0);
                v.set_meta(n, 10, 0, 0);
            }
            v.set(6, 1, "c.txt", 0);
            v.set_meta(6, 10, 0, 0);
        }
        let read_content = |_: &[ContentTerm], candidates: Vec<(ResultId, String)>| {
            let mut v = crate::index::write(&volume);
            v.set(4, 2, "renomeado.log", 0);
            v.remove(6);
            i.bump();
            candidates
        };
        let result = execute(&i, "ext:txt content:teste", &SearchOptions::default(),
            SortField::Name, false, &read_content).unwrap();
        assert_eq!(result.generation, i.generation());
        assert_eq!(result.ids, vec![pack(read(&volume).id, 5)]);
    }

    #[test]
    fn matches_unicode_content_in_utf8_and_utf16() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let text = "RELATÓRIO";
        let term = ContentTerm { text: "relatório".into(), case: false };
        let mut utf16 = vec![0xFE, 0xFF];
        utf16.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        for bytes in [text.as_bytes(), &utf16] {
            std::fs::write(file.path(), bytes).unwrap();
            let path = file.path().to_str().unwrap();
            assert!(file_contains(path, std::slice::from_ref(&term)));
            assert!(!file_contains(path, &[ContentTerm { case: true, ..term.clone() }]));
        }
    }

    #[test]
    fn prefix_key_matches_natural_order() {
        let mut v = vec!["a10", "a2", "b", "a", "a02", "a1b", "z9", "10", "9", "ab", "a 1", "a-"];
        let mut by_key = v.clone();
        v.sort_by(|a, b| natural_cmp(a, b));
        by_key.sort_by(|a, b| prefix_key(a).cmp(&prefix_key(b)).then_with(|| natural_cmp(a, b)));
        assert_eq!(v, by_key);
    }

    #[test]
    fn natural_order() {
        assert_eq!(natural_cmp("a2", "a10"), Ordering::Less);
        assert_eq!(natural_cmp("a010", "a10"), Ordering::Equal);
        assert_eq!(natural_cmp("b", "a10"), Ordering::Greater);
    }
}
