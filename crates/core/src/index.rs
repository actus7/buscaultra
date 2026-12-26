//! Índice em memória.
//!
//! Cada "volume" (unidade NTFS, unidade varrida ou pasta extra) guarda uma tabela
//! plana de [`Entry`]. Em volumes NTFS o índice da tabela é o próprio número do
//! registro na MFT, então atualizações do USN Journal são O(1) sem tabela hash.
//!
//! Os nomes ficam num único `String` (arena) para economizar memória: cada
//! entrada aponta para o nome original e para a versão em minúsculas (que só é
//! gravada separadamente quando difere do original).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use rayon::prelude::*;
use regex::Regex;

/// Marca de "sem pai" (usada pela raiz do volume).
pub const NO_PARENT: u32 = u32::MAX;

pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_REPARSE: u32 = 0x400;
pub const ATTR_SPARSE: u32 = 0x200;
pub const ATTR_COMPRESSED: u32 = 0x800;

const F_USED: u8 = 1;

/// Converte FILETIME (100 ns desde 1601) em milissegundos Unix.
pub fn filetime_to_unix_ms(ft: u64) -> i64 {
    if ft == 0 {
        return 0;
    }
    (ft / 10_000) as i64 - 11_644_473_600_000
}

/// Converte segundos Unix em FILETIME.
pub fn unix_secs_to_filetime(secs: i64) -> u64 {
    (secs.saturating_add(11_644_473_600).max(0) as u64).saturating_mul(10_000_000)
}

/// Uma entrada (arquivo ou pasta). 48 bytes.
#[derive(Clone, Copy, Default, Debug)]
pub struct Entry {
    pub parent: u32,
    name_off: u32,
    lower_off: u32,
    name_len: u16,
    lower_len: u16,
    flags: u8,
    pub attrs: u32,
    pub size: u64,
    /// FILETIME
    pub mtime: u64,
    /// FILETIME
    pub ctime: u64,
}

impl Entry {
    #[inline]
    pub fn used(&self) -> bool {
        self.flags & F_USED != 0
    }
    #[inline]
    pub fn is_dir(&self) -> bool {
        self.attrs & ATTR_DIRECTORY != 0
    }
}

/// Como o volume foi indexado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// Leitura direta da MFT + USN Journal (NTFS, exige privilégio de administrador).
    Mft,
    /// Varredura de diretórios + ReadDirectoryChangesW (qualquer sistema de arquivos).
    Walk,
}

/// Caminhos de pastas (em minúsculas) pré-calculados para buscas por caminho,
/// `parent:`, `depth:` e exclusões. Recalculado preguiçosamente.
pub struct DirCache {
    vol_ver: u64,
    filters_ver: u64,
    slot: Vec<u32>,
    dirs: Vec<DirInfo>,
}

struct DirInfo {
    lower: Box<str>,
    excluded: bool,
    depth: u16,
    /// Posição da pasta na ordem alfabética de caminhos (para ordenar por pasta).
    rank: u32,
}

impl DirCache {
    #[inline]
    fn info(&self, idx: u32) -> Option<&DirInfo> {
        let s = *self.slot.get(idx as usize)?;
        self.dirs.get(s as usize)
    }
    /// Caminho completo em minúsculas da pasta `idx` (sem barra final).
    #[inline]
    pub fn lower_path(&self, idx: u32) -> Option<&str> {
        self.info(idx).map(|d| &*d.lower)
    }
    #[inline]
    pub fn excluded(&self, idx: u32) -> bool {
        self.info(idx).is_some_and(|d| d.excluded)
    }
    #[inline]
    pub fn path_rank(&self, idx: u32) -> u32 {
        self.info(idx).map_or(u32::MAX, |d| d.rank)
    }
    #[inline]
    pub fn depth(&self, idx: u32) -> u16 {
        self.info(idx).map_or(0, |d| d.depth)
    }
}

/// Regras de exclusão aplicadas na hora da busca (sem reindexar).
#[derive(Default)]
pub struct Filters {
    pub ver: u64,
    pub exclude_hidden: bool,
    pub exclude_system: bool,
    exact: Vec<String>,
    globs: Vec<Regex>,
}

impl Filters {
    pub fn new(ver: u64, exclude_paths: &[String], exclude_hidden: bool, exclude_system: bool) -> Self {
        let mut exact = Vec::new();
        let mut globs = Vec::new();
        for p in exclude_paths {
            let p = p.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase();
            if p.is_empty() {
                continue;
            }
            if p.contains('*') || p.contains('?') {
                if let Ok(re) = Regex::new(&crate::query::wildcard_to_regex(&p, false)) {
                    globs.push(re);
                }
            } else {
                exact.push(p);
            }
        }
        Self { ver, exclude_hidden, exclude_system, exact, globs }
    }
    pub fn has_path_rules(&self) -> bool {
        !self.exact.is_empty() || !self.globs.is_empty()
    }
    fn path_excluded(&self, lower: &str) -> bool {
        self.exact.iter().any(|e| e == lower) || self.globs.iter().any(|g| g.is_match(lower))
    }
}

static NEXT_VOLUME_ID: AtomicU32 = AtomicU32::new(1);

/// Componentes que podem ser usados diretamente nas APIs Win32 sem normalizar para outro arquivo.
pub(crate) fn is_searchable_name(name: &str) -> bool {
    if name.is_empty() || name.ends_with(['.', ' ']) || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(|c| c < ' ')
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].iter().any(|device| stem.eq_ignore_ascii_case(device)) {
        return false;
    }
    let mut chars = stem.char_indices();
    if let Some((end, '1'..='9' | '¹' | '²' | '³')) = chars.next_back() {
        let prefix = &stem[..end];
        if prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT") { return false; }
    }
    true
}

pub struct Volume {
    /// Identificador estável (não muda enquanto o volume existir).
    pub id: u32,
    /// Caminho da raiz sem barra final: `C:` ou `D:\Pasta` ou `\\servidor\share`.
    pub root: String,
    pub method: Method,
    pub entries: Vec<Entry>,
    pub root_idx: u32,
    names: String,
    garbage: usize,
    live: usize,
    /// Incrementado quando qualquer pasta muda (nome/pai/criação/remoção).
    dir_ver: u64,
    dir_cache: Mutex<Option<Arc<DirCache>>>,
    /// Posição de cada entrada na ordem global por nome (`NO_RANK` = mudou desde o cálculo).
    name_rank: Vec<u32>,
    /// Entradas criadas/renomeadas desde o último cálculo da ordem (podem repetir).
    unranked: Vec<u32>,
    /// Bytes ocupados no disco dos arquivos esparsos ou compactados, os únicos em que isso
    /// difere de `size` além do arredondamento. São poucos: à parte, a `Entry` não cresce.
    on_disk: HashMap<u32, u64>,
}

pub const NO_RANK: u32 = u32::MAX;

impl Volume {
    pub fn new(root: &str, method: Method, root_idx: u32) -> Self {
        let mut v = Self {
            id: NEXT_VOLUME_ID.fetch_add(1, Ordering::Relaxed),
            root: root.trim_end_matches('\\').to_string(),
            method,
            entries: Vec::new(),
            root_idx,
            names: String::new(),
            garbage: 0,
            live: 0,
            dir_ver: 0,
            dir_cache: Mutex::new(None),
            name_rank: Vec::new(),
            unranked: Vec::new(),
            on_disk: HashMap::new(),
        };
        v.set(root_idx, NO_PARENT, "", ATTR_DIRECTORY);
        v
    }

    /// Número de arquivos e pastas (sem contar a raiz).
    pub fn len(&self) -> usize {
        self.live.saturating_sub(1)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get(&self, idx: u32) -> Option<&Entry> {
        self.entries.get(idx as usize).filter(|e| e.used())
    }
    /// Posição na ordem global por nome, se ainda válida.
    #[inline]
    pub fn name_rank(&self, idx: u32) -> u32 {
        self.name_rank.get(idx as usize).copied().unwrap_or(NO_RANK)
    }
    /// Grava as posições calculadas. `mark` é quantas entradas pendentes já existiam
    /// quando a ordem começou; as renomeadas depois disso ficam sem posição.
    pub fn set_name_ranks(&mut self, mut ranks: Vec<u32>, mark: usize) {
        self.unranked.drain(..mark);
        for &i in &self.unranked {
            if let Some(r) = ranks.get_mut(i as usize) {
                *r = NO_RANK;
            }
        }
        self.unranked.shrink_to_fit();
        self.name_rank = ranks;
    }
    #[inline]
    pub fn name(&self, e: &Entry) -> &str {
        &self.names[e.name_off as usize..e.name_off as usize + e.name_len as usize]
    }
    #[inline]
    pub fn lower(&self, e: &Entry) -> &str {
        &self.names[e.lower_off as usize..e.lower_off as usize + e.lower_len as usize]
    }

    pub fn try_reserve(&mut self, records: usize) -> std::io::Result<()> {
        if self.entries.len() < records {
            self.entries.try_reserve(records - self.entries.len()).map_err(std::io::Error::other)?;
            self.entries.resize(records, Entry::default());
        }
        Ok(())
    }

    /// Cria ou substitui nome/pai/atributos de uma entrada (mantém tamanho e datas se já existia).
    pub fn set(&mut self, idx: u32, parent: u32, name: &str, attrs: u32) {
        let i = idx as usize;
        if i >= self.entries.len() {
            self.entries.resize(i + 1, Entry::default());
        }
        let old = self.entries[i];
        if old.used() {
            if old.parent == parent && self.name(&old) == name {
                self.entries[i].attrs = attrs;
                if old.is_dir() != (attrs & ATTR_DIRECTORY != 0) {
                    self.dir_ver += 1;
                }
                return;
            }
            self.garbage += usize::from(old.name_len) + if old.lower_off != old.name_off { usize::from(old.lower_len) } else { 0 };
        } else {
            self.live += 1;
        }
        if let Some(r) = self.name_rank.get_mut(i) {
            *r = NO_RANK;
        }
        self.unranked.push(idx);
        let name = &name[..floor_char_boundary(name, u16::MAX as usize)];
        let name_off = self.names.len() as u32;
        self.names.push_str(name);
        let lower = name.to_lowercase();
        let (lower_off, lower_len) = if lower == name {
            (name_off, name.len() as u16)
        } else {
            let lower = &lower[..floor_char_boundary(&lower, u16::MAX as usize)];
            let off = self.names.len() as u32;
            self.names.push_str(lower);
            (off, lower.len() as u16)
        };
        let e = &mut self.entries[i];
        *e = Entry {
            parent,
            name_off,
            lower_off,
            name_len: name.len() as u16,
            lower_len,
            flags: F_USED,
            attrs,
            // Mantém metadados já gravados (no scan da MFT eles podem chegar antes do nome).
            size: old.size,
            mtime: old.mtime,
            ctime: old.ctime,
        };
        if attrs & ATTR_DIRECTORY != 0 || old.is_dir() {
            self.dir_ver += 1;
        }
        self.maybe_compact();
    }

    pub fn set_meta(&mut self, idx: u32, size: u64, mtime: u64, ctime: u64) {
        if let Some(e) = self.entries.get_mut(idx as usize).filter(|e| e.used()) {
            e.size = size;
            e.mtime = mtime;
            e.ctime = ctime;
        }
    }

    /// Grava o espaço ocupado de um arquivo esparso ou compactado.
    pub fn set_on_disk(&mut self, idx: u32, bytes: u64) {
        self.on_disk.insert(idx, bytes);
    }

    /// Bytes que o arquivo ocupa: `size`, salvo nos esparsos e compactados.
    #[inline]
    pub fn on_disk(&self, idx: u32, e: &Entry) -> u64 {
        if e.attrs & (ATTR_SPARSE | ATTR_COMPRESSED) == 0 {
            return e.size;
        }
        self.on_disk.get(&idx).copied().unwrap_or(e.size)
    }

    pub fn remove(&mut self, idx: u32) {
        if idx == self.root_idx {
            return;
        }
        self.on_disk.remove(&idx);
        if let Some(e) = self.entries.get_mut(idx as usize).filter(|e| e.used()) {
            let dir = e.is_dir();
            e.flags = 0;
            e.size = 0;
            e.mtime = 0;
            e.ctime = 0;
            e.attrs = 0;
            let (nl, ll, same) = (e.name_len, e.lower_len, e.lower_off == e.name_off);
            self.garbage += usize::from(nl) + if same { 0 } else { usize::from(ll) };
            self.live -= 1;
            if dir {
                self.dir_ver += 1;
            }
        }
    }

    /// Remove uma pasta e tudo que estiver abaixo dela.
    pub fn remove_subtree(&mut self, idx: u32) {
        let mut doomed = vec![false; self.entries.len()];
        if let Some(d) = doomed.get_mut(idx as usize) {
            *d = true;
        }
        // Os pais podem ter índice maior que os filhos, então itera até estabilizar.
        loop {
            let mut changed = false;
            for (i, e) in self.entries.iter().enumerate() {
                if e.used() && !doomed[i] && e.parent != NO_PARENT && doomed.get(e.parent as usize) == Some(&true) {
                    doomed[i] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (i, d) in doomed.into_iter().enumerate() {
            if d {
                self.remove(i as u32);
            }
        }
    }

    /// Remove entradas cujo caminho não chega à raiz (metadados do NTFS como `$Extend\*`).
    pub fn prune_unreachable(&mut self) {
        // 0 = desconhecido, 1 = alcançável, 2 = órfão
        let mut state = vec![0u8; self.entries.len()];
        state[self.root_idx as usize] = 1;
        let mut chain = Vec::new();
        for i in 0..self.entries.len() {
            if !self.entries[i].used() || state[i] != 0 {
                continue;
            }
            chain.clear();
            let mut cur = i;
            let verdict = loop {
                if state[cur] != 0 {
                    break state[cur];
                }
                chain.push(cur);
                let e = &self.entries[cur];
                let p = e.parent as usize;
                if e.parent == NO_PARENT || p >= self.entries.len() || !self.entries[p].used() || chain.len() > 4096 {
                    break 2;
                }
                if chain.contains(&p) {
                    break 2; // ciclo
                }
                cur = p;
            };
            for &c in &chain {
                state[c] = verdict;
            }
        }
        for (i, s) in state.into_iter().enumerate() {
            if s == 2 {
                self.remove(i as u32);
            }
        }
    }

    /// Caminho completo para exibição (raiz sem barra final: `C:`).
    pub fn full_path(&self, idx: u32) -> Option<String> {
        let mut parts: Vec<&str> = Vec::new();
        let mut cur = idx;
        while cur != self.root_idx {
            let e = self.get(cur)?;
            parts.push(self.name(e));
            cur = e.parent;
            if parts.len() > 4096 {
                return None;
            }
        }
        let mut s = String::with_capacity(self.root.len() + parts.iter().map(|p| p.len() + 1).sum::<usize>());
        s.push_str(&self.root);
        for p in parts.iter().rev() {
            s.push('\\');
            s.push_str(p);
        }
        Some(s)
    }

    /// Cache de caminhos de pastas, reconstruído quando pastas ou filtros mudam.
    pub fn dir_cache(&self, filters: &Filters) -> Arc<DirCache> {
        let mut guard = self.dir_cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(c) = guard.as_ref() {
            if c.vol_ver == self.dir_ver && c.filters_ver == filters.ver {
                return c.clone();
            }
        }
        let c = Arc::new(self.build_dir_cache(filters));
        *guard = Some(c.clone());
        c
    }

    fn build_dir_cache(&self, filters: &Filters) -> DirCache {
        let mut slot = vec![u32::MAX; self.entries.len()];
        let mut dirs: Vec<DirInfo> = Vec::new();
        let root_lower = self.root.to_lowercase();
        slot[self.root_idx as usize] = 0;
        dirs.push(DirInfo { excluded: filters.path_excluded(&root_lower), lower: root_lower.into(), depth: 0, rank: 0 });
        let mut chain: Vec<u32> = Vec::new();
        for i in 0..self.entries.len() as u32 {
            let e = &self.entries[i as usize];
            if !e.used() || !e.is_dir() || slot[i as usize] != u32::MAX {
                continue;
            }
            // Sobe até um ancestral já calculado e desce preenchendo.
            chain.clear();
            let mut cur = i;
            let mut ok = true;
            while slot[cur as usize] == u32::MAX {
                chain.push(cur);
                let p = self.entries[cur as usize].parent;
                if p == NO_PARENT || p as usize >= self.entries.len() || !self.entries[p as usize].used() || chain.len() > 4096 {
                    ok = false;
                    break;
                }
                cur = p;
            }
            if !ok {
                continue;
            }
            for &c in chain.iter().rev() {
                let ce = &self.entries[c as usize];
                let parent = &dirs[slot[ce.parent as usize] as usize];
                let mut lower = String::with_capacity(parent.lower.len() + 1 + ce.lower_len as usize);
                lower.push_str(&parent.lower);
                lower.push('\\');
                lower.push_str(self.lower(ce));
                let excluded = parent.excluded || filters.path_excluded(&lower);
                let depth = parent.depth.saturating_add(1);
                slot[c as usize] = dirs.len() as u32;
                dirs.push(DirInfo { lower: lower.into(), excluded, depth, rank: 0 });
            }
        }
        let mut order: Vec<u32> = (0..dirs.len() as u32).collect();
        order.par_sort_unstable_by(|&a, &b| dirs[a as usize].lower.cmp(&dirs[b as usize].lower));
        for (pos, d) in order.into_iter().enumerate() {
            dirs[d as usize].rank = pos as u32;
        }
        DirCache { vol_ver: self.dir_ver, filters_ver: filters.ver, slot, dirs }
    }

    fn maybe_compact(&mut self) {
        if self.garbage < 1 << 20 || self.garbage < self.names.len() / 2 {
            return;
        }
        let mut names = String::with_capacity(self.names.len() - self.garbage + 1024);
        for i in 0..self.entries.len() {
            let e = self.entries[i];
            if !e.used() {
                continue;
            }
            let n = self.name(&e);
            let off = names.len() as u32;
            names.push_str(n);
            let lower_off = if e.lower_off == e.name_off {
                off
            } else {
                let lo = names.len() as u32;
                names.push_str(self.lower(&e));
                lo
            };
            self.entries[i].name_off = off;
            self.entries[i].lower_off = lower_off;
        }
        self.names = names;
        self.garbage = 0;
    }
}

fn floor_char_boundary(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Índice global: todos os volumes + filtros + contador de geração.
pub struct Index {
    volumes: RwLock<Vec<Arc<RwLock<Volume>>>>,
    filters: RwLock<Arc<Filters>>,
    generation: AtomicU64,
    /// Todos os itens em ordem de nome (calculada em segundo plano).
    name_order: RwLock<Option<(u64, Arc<Vec<u64>>)>>,
    /// Ver [`Index::exclusive`].
    turn: Mutex<()>,
    /// Índice de conteúdo (opcional) usado para descartar arquivos sem ler.
    content_hint: RwLock<Option<Arc<dyn crate::search::ContentHint>>>,
}

impl Default for Index {
    fn default() -> Self {
        Self::new()
    }
}

impl Index {
    pub fn new() -> Self {
        Self {
            volumes: RwLock::new(Vec::new()),
            filters: RwLock::new(Arc::new(Filters::default())),
            generation: AtomicU64::new(1),
            name_order: RwLock::new(None),
            turn: Mutex::new(()),
            content_hint: RwLock::new(None),
        }
    }

    pub fn set_content_hint(&self, hint: Arc<dyn crate::search::ContentHint>) {
        *self.content_hint.write().unwrap_or_else(|p| p.into_inner()) = Some(hint);
    }

    pub fn content_hint(&self) -> Option<Arc<dyn crate::search::ContentHint>> {
        self.content_hint.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn volumes(&self) -> Vec<Arc<RwLock<Volume>>> {
        self.volumes.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Insere ou substitui (pelo id) um volume.
    pub fn put_volume(&self, vol: Arc<RwLock<Volume>>) {
        self.replace_volume(vol, None);
    }

    pub fn replace_volume(&self, vol: Arc<RwLock<Volume>>, old: Option<u32>) {
        let id = read(&vol).id;
        let mut vols = self.volumes.write().unwrap_or_else(|p| p.into_inner());
        vols.retain(|v| {
            let current = read(v).id;
            current != id && Some(current) != old
        });
        vols.push(vol);
        self.bump();
    }

    pub fn remove_volume(&self, id: u32) {
        let mut vols = write(&self.volumes);
        vols.retain(|v| read(v).id != id);
        self.bump();
    }

    pub fn filters(&self) -> Arc<Filters> {
        self.filters.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn set_filters(&self, exclude_paths: &[String], exclude_hidden: bool, exclude_system: bool) {
        let mut filters = write(&self.filters);
        let ver = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        *filters = Arc::new(Filters::new(ver, exclude_paths, exclude_hidden, exclude_system));
    }

    /// Geração atual: muda sempre que o índice muda (a interface usa para atualizar resultados).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }
    pub fn bump(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    pub fn name_order(&self, generation: u64) -> Option<Arc<Vec<u64>>> {
        read(&self.name_order).as_ref().filter(|(version, _)| *version == generation).map(|(_, order)| order.clone())
    }

    /// Itens criados/renomeados desde o último cálculo da ordem por nome.
    pub fn unranked(&self) -> usize {
        self.volumes().iter().map(|v| read(v).unranked.len()).sum()
    }

    /// Vez de quem grava num volume ou o lê por muito tempo (ordem por nome, totais do Espaço).
    /// Um gravador à espera do `RwLock` barra também os leitores novos: atrás de uma leitura de
    /// segundos, todas as buscas parariam. Esperando aqui, ele não atrapalha ninguém.
    /// Pegue **antes** de travar qualquer volume. As buscas, curtas, não precisam.
    pub fn exclusive(&self) -> std::sync::MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Recalcula a ordem global por nome (≈1 s para 7 milhões de itens).
    /// Com ela, ordenar resultados vira comparação de inteiros. Não descarta o
    /// resultado se o índice mudou no meio: só os itens renomeados depois da
    /// leitura ficam sem posição (senão o recálculo nunca termina sob churn).
    pub fn rebuild_name_order(&self) {
        let _turn = self.exclusive();
        let generation = self.generation();
        let vols = self.volumes();
        let (order, ranks) = {
            let guards: Vec<_> = vols.iter().map(|v| read(v)).collect();
            let mut ids: Vec<u64> = Vec::new();
            for g in &guards {
                let vol: &Volume = g;
                ids.extend(
                    (0..vol.entries.len() as u32)
                        .filter(|&i| i != vol.root_idx && vol.entries[i as usize].used())
                        .map(|i| ((vol.id as u64) << 32) | i as u64),
                );
            }
            crate::search::sort_by_name(&guards, &mut ids);
            // As posições também saem na leitura: gravar vira só uma troca de ponteiro.
            let ranks: Vec<(Vec<u32>, usize)> = guards
                .par_iter()
                .map(|g| {
                    let mut ranks = vec![NO_RANK; g.entries.len()];
                    for (pos, &rid) in ids.iter().enumerate().filter(|(_, &rid)| (rid >> 32) as u32 == g.id) {
                        ranks[rid as u32 as usize] = pos as u32;
                    }
                    (ranks, g.unranked.len())
                })
                .collect();
            (ids, ranks)
        };
        // Todas as unidades de uma vez: com só parte trocada, a ordem entre elas não faria sentido.
        let mut guards: Vec<_> = vols.iter().map(|v| write(v)).collect();
        for (vol, (ranks, mark)) in guards.iter_mut().zip(ranks) {
            vol.set_name_ranks(ranks, mark);
        }
        *write(&self.name_order) = Some((generation, Arc::new(order)));
    }

    pub fn total(&self) -> usize {
        self.volumes().iter().map(|v| read(v).len()).sum()
    }
}

/// Lê um `RwLock` ignorando envenenamento (um pânico em outra thread não deve derrubar buscas).
pub fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|p| p.into_inner())
}
pub fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Volume {
        let mut v = Volume::new("C:", Method::Walk, 0);
        v.set(1, 0, "Users", ATTR_DIRECTORY);
        v.set(2, 1, "Ana", ATTR_DIRECTORY);
        v.set(3, 2, "Relatório.PDF", 0);
        v
    }

    #[test]
    fn rename_after_name_order_snapshot_stays_unranked() {
        let mut v = sample();
        // Snapshot com 3 pendências; "Ana" é renomeada depois da leitura da ordem.
        let mark = v.unranked.len();
        v.set(2, 1, "Ana Maria", ATTR_DIRECTORY);
        let ranks = vec![0, 1, 2, 3, 4];
        v.set_name_ranks(ranks, mark);
        assert_eq!(v.name_rank(2), NO_RANK);
        assert_eq!(v.name_rank(1), 1);
        assert_eq!(v.unranked.len(), 1);
    }

    #[test]
    fn pending_names_before_snapshot_are_cleared_by_rebuild() {
        let mut v = sample();
        let mark = v.unranked.len();
        v.set_name_ranks(vec![0, 1, 2, 3, 4], mark);
        assert!(v.unranked.is_empty());
        assert_eq!(v.name_rank(3), 3);
    }

    #[test]
    fn full_path_and_lower() {
        let v = sample();
        assert_eq!(v.full_path(3).unwrap(), r"C:\Users\Ana\Relatório.PDF");
        assert_eq!(v.lower(v.get(3).unwrap()), "relatório.pdf");
        assert_eq!(v.len(), 3);
    }

    #[test]
    fn dir_cache_and_exclusions() {
        let v = sample();
        let f = Filters::new(1, &[r"c:\users\ana".into()], false, false);
        let c = v.dir_cache(&f);
        assert_eq!(c.lower_path(2), Some(r"c:\users\ana"));
        assert!(c.excluded(2));
        assert!(!c.excluded(1));
        assert_eq!(c.depth(2), 2);
        let g = Filters::new(2, &[r"*\ana".into()], false, false);
        assert!(v.dir_cache(&g).excluded(2));
    }

    #[test]
    fn rename_remove_and_prune() {
        let mut v = sample();
        v.set(3, 1, "x.txt", 0);
        assert_eq!(v.full_path(3).unwrap(), r"C:\Users\x.txt");
        v.set(9, 50, "orfao", 0);
        v.prune_unreachable();
        assert!(v.get(9).is_none());
        v.remove_subtree(1);
        assert_eq!(v.len(), 0);
    }

    #[test]
    fn a_waiting_writer_does_not_block_searches_during_a_long_read() {
        let index = Index::new();
        let volume = Arc::new(RwLock::new(sample()));
        index.put_volume(volume.clone());
        let turn = index.exclusive();
        let long_read = read(&volume);
        std::thread::scope(|s| {
            let writer = s.spawn(|| {
                let _turn = index.exclusive();
                write(&volume).set(4, 2, "novo.txt", 0);
            });
            std::thread::sleep(std::time::Duration::from_millis(80));
            assert!(volume.try_read().is_ok(), "busca nova entra com um gravador à espera");
            drop(long_read);
            drop(turn);
            writer.join().unwrap();
        });
        assert_eq!(read(&volume).len(), 4);
    }
}
