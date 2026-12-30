//! Índice de conteúdo do serviço: mantém o `Store` de trigramas em dia com a
//! MFT (reconciliação ao montar o volume) e o USN Journal (mudanças).
//!
//! Só volumes lidos pela MFT; o `recno` é o índice da entrada no `Volume`.
//! A busca consulta [`ContentIndex`] via [`ContentHint`] e só lê os candidatos;
//! a confirmação continua sendo a leitura com as permissões de quem buscou.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use buscaultra_content::doc::{self, Limits, Scratch, Skip};
use buscaultra_content::plan::GramQuery;
use buscaultra_content::segment::DocRec;
use buscaultra_content::store::Store;
use buscaultra_core::config::ServiceConfig;
use buscaultra_core::index::{self, Method, Volume};
use buscaultra_core::protocol::ContentStatus;
use buscaultra_core::search::{ContentHint, ContentTerm, Coverage, Pruner};
use rayon::prelude::*;
use roaring::RoaringBitmap;

use crate::log;

/// Pastas nunca indexadas (em qualquer nível).
/// Saídas de build e ambientes de dependências: regravados a cada compilação, sem texto útil.
/// `bin` e `out` ficam de fora de propósito (nomes genéricos, podem ser pastas do usuário).
const SKIP_ANY: &[&str] = &[
    "node_modules", ".git", "$recycle.bin", "system volume information", "appdata",
    "target", "build", "dist", "obj", ".next", ".nuxt", "__pycache__", ".venv", "venv",
    ".gradle", ".idea", ".vs", ".cache", "coverage", ".cargo", ".rustup",
];
/// Pastas na raiz do volume nunca indexadas.
const SKIP_TOP: &[&str] = &["windows", "program files", "program files (x86)", "programdata"];
const BATCH: usize = 512;
/// Delta em memória gravado como segmento a partir deste tamanho (~40 MB).
const FLUSH_DOCS: usize = 20_000;
/// Cada gravação dispara uma junção que reescreve um segmento grande: gravar a cada
/// minuto multiplicava a escrita em disco. Perda máxima numa queda: este intervalo de delta.
const FLUSH_EVERY: Duration = Duration::from_secs(15 * 60);
/// Agrupa salvamentos seguidos do mesmo arquivo.
const DEBOUNCE: Duration = Duration::from_secs(2);

/// Caminho, tamanho e mtime de um arquivo a ler (`None` = tirar do índice).
type Job = Option<(PathBuf, u64, u64)>;

const MAX_RETRIES: u8 = 3;

enum Read {
    Grams(Vec<u32>),
    /// Fora do índice (sumiu, minificado, grande demais).
    Skip,
    /// Falha passageira (em uso, sem acesso).
    Retry,
}

static CONTENT: OnceLock<Arc<ContentIndex>> = OnceLock::new();

pub fn get() -> Option<&'static Arc<ContentIndex>> {
    CONTENT.get()
}

/// Abre (ou recria, se corrompido) o índice e inicia o indexador.
pub fn start() -> Option<Arc<ContentIndex>> {
    let dir = ServiceConfig::dir().join("content");
    let store = Store::open(&dir).or_else(|e| {
        log(&format!("conteúdo: índice ilegível ({e}), recriando"));
        std::fs::remove_dir_all(&dir)?;
        Store::open(&dir)
    });
    let store = match store {
        Ok(s) => s,
        Err(e) => {
            log(&format!("conteúdo: índice desativado: {e}"));
            return None;
        }
    };
    let ci = Arc::new(ContentIndex {
        store: Mutex::new(store),
        state: Mutex::new(State::default()),
        wake: Condvar::new(),
        limits: Limits::default(),
    });
    let _ = CONTENT.set(ci.clone());
    let worker = ci.clone();
    std::thread::Builder::new().name("conteudo".into()).spawn(move || worker.run()).ok()?;
    Some(ci)
}

#[derive(Default)]
struct State {
    vols: HashMap<char, Arc<RwLock<Volume>>>,
    /// Arquivos indexados e em dia (por letra).
    covered: HashMap<char, RoaringBitmap>,
    queue: VecDeque<(char, u32)>,
    /// Pendentes que uma busca precisou ler do disco: vão na frente de `queue`
    /// (podem repetir itens dela; vale quem ainda está em `queued`).
    urgent: VecDeque<(char, u32)>,
    queued: HashSet<(char, u32)>,
    /// Volumes ainda em reconciliação.
    reconciling: HashSet<char>,
    /// Itens sendo lidos agora (fora de `queued`).
    busy: usize,
    /// Mudanças chegadas durante a reconciliação (entram na fila ao final dela).
    touched: HashMap<char, HashSet<u32>>,
    /// Falhas de leitura (arquivo em uso...): tentativas já feitas.
    failures: HashMap<(char, u32), u8>,
    /// Itens a tentar de novo na próxima manutenção.
    retry: Vec<(char, u32)>,
}

impl State {
    fn enqueue(&mut self, item: (char, u32)) {
        if let Some(c) = self.covered.get_mut(&item.0) {
            c.remove(item.1);
        }
        if self.queued.insert(item) {
            self.queue.push_back(item);
        }
    }

    /// Até `n` pendentes, os urgentes primeiro.
    fn take(&mut self, n: usize) -> Vec<(char, u32)> {
        let mut batch = Vec::with_capacity(n);
        while batch.len() < n {
            let Some(item) = self.urgent.pop_front().or_else(|| self.queue.pop_front()) else { break };
            // Já tirado pela outra fila: ignora a cópia.
            if self.queued.remove(&item) {
                batch.push(item);
            }
        }
        batch
    }
}

pub struct ContentIndex {
    store: Mutex<Store>,
    state: Mutex<State>,
    wake: Condvar,
    limits: Limits,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn letter_of(vol: &Volume) -> Option<char> {
    let b = vol.root.as_bytes();
    (vol.method == Method::Mft && b.len() == 2 && b[1] == b':').then(|| (b[0] as char).to_ascii_uppercase())
}

/// A pasta `dir` (ou alguma acima) está excluída? Memoriza por pasta.
fn excluded(vol: &Volume, memo: &mut HashMap<u32, bool>, dir: u32) -> bool {
    let mut chain = Vec::new();
    let mut cur = dir;
    let mut ex = false;
    while cur != vol.root_idx && chain.len() < 1024 {
        if let Some(&known) = memo.get(&cur) {
            ex = known;
            break;
        }
        let Some(e) = vol.get(cur) else { break };
        chain.push((cur, e.parent));
        cur = e.parent;
    }
    for &(d, parent) in chain.iter().rev() {
        if !ex {
            let name = vol.get(d).map_or("", |e| vol.name(e));
            let skip = |list: &[&str]| list.iter().any(|s| s.eq_ignore_ascii_case(name));
            ex = skip(SKIP_ANY) || (parent == vol.root_idx && skip(SKIP_TOP));
        }
        memo.insert(d, ex);
    }
    ex
}

/// Quais das pastas `dirs` estão excluídas agora.
pub fn excluded_dirs(vol: &Volume, dirs: &HashSet<u32>) -> HashSet<u32> {
    let mut memo = HashMap::new();
    dirs.iter().copied().filter(|&d| excluded(vol, &mut memo, d)).collect()
}

/// Pastas movidas cuja exclusão mudou: só elas trazem arquivos para dentro ou para fora
/// do índice. Renomear dentro de uma pasta excluída (ex.: `target/`) não muda nada.
fn flipped_dirs(vol: &Volume, dirs: &HashSet<u32>, was_excluded: &HashSet<u32>) -> HashSet<u32> {
    let now = excluded_dirs(vol, dirs);
    dirs.iter().copied().filter(|d| now.contains(d) != was_excluded.contains(d)).collect()
}

/// `dir` está dentro de (ou é) alguma pasta marcada `true` no `memo`?
fn under(vol: &Volume, memo: &mut HashMap<u32, bool>, dir: u32) -> bool {
    let mut chain = Vec::new();
    let mut cur = dir;
    let mut hit = false;
    while cur != vol.root_idx && chain.len() < 1024 {
        if let Some(&known) = memo.get(&cur) {
            hit = known;
            break;
        }
        let Some(e) = vol.get(cur) else { break };
        chain.push(cur);
        cur = e.parent;
    }
    for d in chain {
        memo.insert(d, hit);
    }
    hit
}

/// Arquivo indexável: (tamanho, mtime) se elegível.
fn wanted(vol: &Volume, i: u32, limits: &Limits, memo: &mut HashMap<u32, bool>) -> Option<(u64, u64)> {
    let e = vol.get(i)?;
    (!e.is_dir() && doc::eligible(vol.name(e), e.attrs, e.size, limits) && !excluded(vol, memo, e.parent))
        .then_some((e.size, e.mtime))
}

impl ContentIndex {
    /// Volume (re)montado: confere o índice contra a MFT em segundo plano.
    pub fn attach(self: &Arc<Self>, arc: &Arc<RwLock<Volume>>) {
        let Some(letter) = letter_of(&index::read(arc)) else { return };
        {
            let mut st = lock(&self.state);
            st.vols.insert(letter, arc.clone());
            st.covered.remove(&letter);
            st.reconciling.insert(letter);
            st.touched.insert(letter, HashSet::new());
        }
        let (me, arc) = (self.clone(), arc.clone());
        let _ = std::thread::Builder::new().name("conteudo-reconc".into()).spawn(move || {
            background();
            me.reconcile(letter, &arc)
        });
    }

    /// Unidade saindo: larga o volume e o que faltava ler dele, sem apagar o que já está no índice
    /// (a volta da unidade reconcilia).
    pub fn detach(&self, letter: char) {
        let letter = letter.to_ascii_uppercase();
        let mut st = lock(&self.state);
        st.vols.remove(&letter);
        st.covered.remove(&letter);
        st.touched.remove(&letter);
        st.reconciling.remove(&letter);
        st.queued.retain(|(l, _)| *l != letter);
        st.retry.retain(|(l, _)| *l != letter);
    }

    /// Arquivos alterados segundo o USN Journal.
    pub fn changed(&self, letter: char, recnos: impl Iterator<Item = u32>) {
        let mut st = lock(&self.state);
        if !st.vols.contains_key(&letter) {
            return;
        }
        if let Some(t) = st.touched.get_mut(&letter) {
            t.extend(recnos);
            return;
        }
        for r in recnos {
            st.enqueue((letter, r));
        }
        self.wake.notify_one();
    }

    /// Pastas renomeadas/movidas: o USN não lista os arquivos de dentro, que
    /// podem ter entrado ou saído de uma pasta excluída (ex.: restaurados da Lixeira).
    /// `was_excluded`: pastas movidas que estavam excluídas *antes* da mudança (ver `excluded_dirs`).
    pub fn dirs_moved(&self, letter: char, vol: &Volume, dirs: &HashSet<u32>, was_excluded: &HashSet<u32>) {
        let flipped = flipped_dirs(vol, dirs, was_excluded);
        if flipped.is_empty() {
            return;
        }
        // ponytail: varre o volume inteiro (~1 s em milhões de itens, sob a trava de escrita); só
        // quando a pasta entra ou sai da exclusão. Teto: índice de filhos por pasta, se doer.
        let mut memo: HashMap<u32, bool> = flipped.iter().map(|&d| (d, true)).collect();
        let inside: Vec<u32> = (0..vol.entries.len() as u32)
            .filter(|&i| vol.get(i).is_some_and(|e| !e.is_dir() && under(vol, &mut memo, e.parent)))
            .collect();
        self.changed(letter, inside.into_iter());
    }

    fn reconcile(&self, letter: char, arc: &Arc<RwLock<Volume>>) {
        let t0 = Instant::now();
        let files: Vec<(u32, u64, u64)> = {
            let vol = index::read(arc);
            let mut memo = HashMap::new();
            (0..vol.entries.len() as u32)
                .filter_map(|i| wanted(&vol, i, &self.limits, &mut memo).map(|(s, m)| (i, s, m)))
                .collect()
        };
        let key = letter as u32;
        // Cópia rápida do que está indexado, para não segurar o store durante a comparação.
        let indexed: HashMap<u32, (u64, u64)> =
            lock(&self.store).docs().filter(|d| d.vol == key).map(|d| (d.recno, (d.size, d.mtime))).collect();
        let (mut covered, mut todo, mut want) = (RoaringBitmap::new(), Vec::new(), RoaringBitmap::new());
        for &(r, size, mtime) in &files {
            want.insert(r);
            if indexed.get(&r) == Some(&(size, mtime)) {
                covered.insert(r);
            } else {
                todo.push(r);
            }
        }
        let stale: Vec<u32> = indexed.keys().copied().filter(|r| !want.contains(*r)).collect();
        let mut st = lock(&self.state);
        if !st.vols.get(&letter).is_some_and(|a| Arc::ptr_eq(a, arc)) {
            return; // remontado nesse meio tempo; a nova reconciliação vale
        }
        let touched = st.touched.remove(&letter).unwrap_or_default();
        {
            // Ordem de travas: state -> store (ninguém pega store -> state).
            let mut store = lock(&self.store);
            for r in stale.iter().filter(|r| !touched.contains(r)) {
                store.remove(key, *r);
            }
        }
        for r in &touched {
            covered.remove(*r);
        }
        st.covered.insert(letter, covered);
        st.reconciling.remove(&letter);
        let pending = todo.len() + touched.len();
        for r in todo.into_iter().chain(touched) {
            st.enqueue((letter, r));
        }
        self.wake.notify_one();
        log(&format!("{letter}: conteúdo conferido em {} ms ({} arquivos, {pending} a indexar)", t0.elapsed().as_millis(), files.len()));
    }

    fn run(self: Arc<Self>) {
        // Trabalho de fundo: um oitavo dos lógicos (mínimo 2), não metade.
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 8).max(2);
        let pool = match rayon::ThreadPoolBuilder::new().num_threads(threads).start_handler(|_| background()).build() {
            Ok(p) => p,
            Err(e) => return log(&format!("conteúdo: sem threads ({e})")),
        };
        background();
        let mut last_flush = Instant::now();
        loop {
            let batch = self.next_batch();
            if batch.is_empty() || lock(&self.store).pending_in_memory() >= FLUSH_DOCS || last_flush.elapsed() > FLUSH_EVERY {
                self.maintain();
                last_flush = Instant::now();
            }
            if !batch.is_empty() {
                pool.install(|| self.index_batch(&batch));
            }
        }
    }

    /// Espera trabalho; devolve vazio após um tempo ocioso (hora de gravar).
    fn next_batch(&self) -> Vec<(char, u32)> {
        let mut st = lock(&self.state);
        if st.queued.is_empty() {
            st = self.wake.wait_timeout(st, FLUSH_EVERY).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
            if st.queued.is_empty() {
                return Vec::new();
            }
        }
        if st.urgent.is_empty() && st.queue.len() < BATCH {
            // Poucas mudanças: provavelmente o usuário salvando; espera assentar.
            drop(st);
            std::thread::sleep(DEBOUNCE);
            st = lock(&self.state);
        }
        let batch = st.take(BATCH);
        st.busy = batch.len();
        batch
    }

    fn index_batch(&self, batch: &[(char, u32)]) {
        // Caminhos e metadados sob trava de leitura curta, por volume.
        let mut jobs: Vec<((char, u32), Job)> = Vec::with_capacity(batch.len());
        {
            let vols = lock(&self.state).vols.clone();
            let mut memos: HashMap<char, HashMap<u32, bool>> = HashMap::new();
            for &(l, r) in batch {
                let job = vols.get(&l).and_then(|arc| {
                    let vol = index::read(arc);
                    let (size, mtime) = wanted(&vol, r, &self.limits, memos.entry(l).or_default())?;
                    Some((PathBuf::from(vol.full_path(r)?), size, mtime))
                });
                jobs.push(((l, r), job));
            }
        }
        let limits = self.limits;
        let grams: Vec<Read> = jobs
            .par_iter()
            .map_init(Scratch::default, |s, (_, job)| {
                let Some((path, ..)) = job else { return Read::Skip };
                match doc::grams_of_file(path, &limits, s) {
                    Ok(Ok(g)) => Read::Grams(g),
                    // Binário: indexado sem trigramas (nunca é candidato, e a leitura o recusaria).
                    Ok(Err(Skip::Binary)) => Read::Grams(Vec::new()),
                    Ok(Err(_)) => Read::Skip,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Skip,
                    Err(_) => Read::Retry,
                }
            })
            .collect();
        let retries: Vec<bool> = grams.iter().map(|g| matches!(g, Read::Retry)).collect();
        let mut done = Vec::with_capacity(batch.len());
        {
            let mut store = lock(&self.store);
            for ((item, job), g) in jobs.iter().zip(grams) {
                let key = item.0 as u32;
                match (job, g) {
                    (Some((_, size, mtime)), Read::Grams(g)) => {
                        store.put(DocRec { vol: key, recno: item.1, size: *size, mtime: *mtime }, &g);
                        done.push((*item, true));
                    }
                    // Em uso ou sem acesso agora: mantém a versão antiga e tenta depois.
                    (_, Read::Retry) => done.push((*item, false)),
                    // Sumiu, deixou de ser elegível, minificado ou ilegível: fora do índice.
                    _ => {
                        store.remove(key, item.1);
                        done.push((*item, false));
                    }
                }
            }
        }
        let mut st = lock(&self.state);
        st.busy = 0;
        for (item, failed) in jobs.iter().map(|j| j.0).zip(retries) {
            if failed {
                let n = st.failures.entry(item).or_insert(0);
                *n += 1;
                if *n <= MAX_RETRIES {
                    st.retry.push(item);
                }
            } else {
                st.failures.remove(&item);
            }
        }
        for (item, ok) in done {
            // Mudou de novo enquanto lia: continua pendente.
            if ok && !st.queued.contains(&item) {
                st.covered.entry(item.0).or_default().insert(item.1);
            }
        }
    }

    /// Grava o delta e junta segmentos (a junção roda sem segurar a trava).
    fn maintain(&self) {
        {
            let mut st = lock(&self.state);
            for item in std::mem::take(&mut st.retry) {
                st.enqueue(item);
            }
        }
        if let Err(e) = lock(&self.store).flush() {
            log(&format!("conteúdo: falha ao gravar: {e}"));
            return;
        }
        loop {
            let Some(job) = lock(&self.store).plan_merge() else { break };
            let merged = match job.run() {
                Ok(m) => m,
                Err(e) => return log(&format!("conteúdo: falha na junção: {e}")),
            };
            if let Err(e) = lock(&self.store).apply_merge(merged) {
                return log(&format!("conteúdo: falha ao aplicar junção: {e}"));
            }
        }
    }

    /// Grava o que está em memória (ao parar o serviço).
    pub fn shutdown(&self) {
        if let Err(e) = lock(&self.store).flush() {
            log(&format!("conteúdo: falha ao gravar ao parar: {e}"));
        }
    }

    pub fn status(&self) -> ContentStatus {
        let (indexed, bytes) = {
            let s = lock(&self.store);
            (s.live_count(), s.bytes_on_disk())
        };
        let st = lock(&self.state);
        ContentStatus {
            indexed,
            pending: (st.queued.len() + st.busy) as u64,
            bytes_on_disk: bytes,
            ready: st.reconciling.is_empty() && st.queued.is_empty() && st.busy == 0 && !st.covered.is_empty(),
        }
    }
}

impl ContentHint for ContentIndex {
    fn prioritize(&self, vol: &Volume, items: &[u32]) {
        let Some(l) = letter_of(vol) else { return };
        let mut st = lock(&self.state);
        let st = &mut *st;
        // A busca mais recente manda (sem acumular cópias de buscas repetidas).
        st.urgent.retain(|item| item.0 != l);
        st.urgent.extend(items.iter().map(|&i| (l, i)).filter(|item| st.queued.contains(item)));
        if !st.urgent.is_empty() {
            self.wake.notify_one();
        }
    }

    fn pruner(&self, terms: &[ContentTerm]) -> Option<Pruner<'_>> {
        let texts: Vec<&str> = terms.iter().map(|t| t.text.as_str()).collect();
        let q = GramQuery::all_of(&texts);
        if q == GramQuery::All {
            return None;
        }
        // Cobertura antes dos candidatos: um arquivo indexado depois disso fica "não coberto" (lido).
        let covered = lock(&self.state).covered.clone();
        let docs = match lock(&self.store).candidates(&q) {
            Ok(d) => d,
            Err(e) => {
                log(&format!("conteúdo: falha na consulta: {e}"));
                return None;
            }
        };
        let mut cand: HashMap<u32, RoaringBitmap> = HashMap::new();
        for d in docs {
            cand.entry(d.vol).or_default().insert(d.recno);
        }
        Some(Box::new(move |vol: &Volume, i: u32| {
            let Some(l) = letter_of(vol) else { return Coverage::Uncovered };
            if !covered.get(&l).is_some_and(|c| c.contains(i)) {
                return Coverage::Uncovered;
            }
            if cand.get(&(l as u32)).is_some_and(|c| c.contains(i)) {
                Coverage::Candidate
            } else {
                Coverage::Rejected
            }
        }))
    }
}

/// Baixa prioridade de CPU e de disco para a thread atual.
fn background() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    // SAFETY: pseudo-handle da própria thread; sem ponteiros.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_core::index::ATTR_DIRECTORY;

    #[test]
    fn excludes_dependency_and_system_folders() {
        let mut v = Volume::new("C:", Method::Mft, 0);
        v.set(1, 0, "Windows", ATTR_DIRECTORY);
        v.set(2, 1, "a.txt", 0);
        v.set(3, 0, "src", ATTR_DIRECTORY);
        v.set(4, 3, "node_modules", ATTR_DIRECTORY);
        v.set(5, 4, "b.js", 0);
        v.set(6, 3, "windows", ATTR_DIRECTORY);
        v.set(7, 6, "c.rs", 0);
        for i in [2, 5, 7] {
            v.set_meta(i, 10, 1, 0);
        }
        let (l, mut memo) = (Limits::default(), HashMap::new());
        assert!(wanted(&v, 2, &l, &mut memo).is_none());
        assert!(wanted(&v, 5, &l, &mut memo).is_none());
        assert_eq!(wanted(&v, 7, &l, &mut memo), Some((10, 1)));
        assert_eq!(letter_of(&v), Some('C'));
    }

    #[test]
    fn build_output_folders_are_not_indexed() {
        let mut v = Volume::new("C:", Method::Mft, 0);
        v.set(1, 0, "proj", ATTR_DIRECTORY);
        v.set(2, 1, "target", ATTR_DIRECTORY);
        v.set(3, 2, "debug.txt", 0);
        v.set(4, 1, "notas.txt", 0);
        for i in [3, 4] {
            v.set_meta(i, 10, 1, 0);
        }
        let (l, mut memo) = (Limits::default(), HashMap::new());
        assert!(wanted(&v, 3, &l, &mut memo).is_none());
        assert_eq!(wanted(&v, 4, &l, &mut memo), Some((10, 1)));
    }

    #[test]
    fn renames_only_scan_when_exclusion_flips() {
        let mut v = Volume::new("C:", Method::Mft, 0);
        v.set(1, 0, "proj", ATTR_DIRECTORY);
        v.set(2, 1, "target", ATTR_DIRECTORY);
        v.set(3, 2, "incremental", ATTR_DIRECTORY);
        v.set(4, 3, "s-1-working", ATTR_DIRECTORY);
        let moved: HashSet<u32> = HashSet::from([4]);
        // Renomeação dentro de target: continua excluída, nada a varrer.
        let was = excluded_dirs(&v, &moved);
        v.set(4, 3, "s-1", ATTR_DIRECTORY);
        assert!(flipped_dirs(&v, &moved, &was).is_empty());
        // Saiu de target para a pasta do projeto: entra no índice.
        let was = excluded_dirs(&v, &moved);
        v.set(4, 1, "s-1", ATTR_DIRECTORY);
        assert_eq!(flipped_dirs(&v, &moved, &was), HashSet::from([4]));
    }

    #[test]
    fn urgent_items_are_indexed_first_and_only_once() {
        let mut st = State::default();
        for r in 1..=5 {
            st.enqueue(('C', r));
        }
        st.urgent.extend([('C', 4), ('C', 9)]); // 9 não está pendente
        assert_eq!(st.take(2), [('C', 4), ('C', 1)]);
        assert_eq!(st.take(10), [('C', 2), ('C', 3), ('C', 5)]);
        assert!(st.queued.is_empty());
    }
}
