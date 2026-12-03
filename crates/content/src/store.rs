//! Armazenamento do índice: segmentos imutáveis + delta em memória + tombstones.
//!
//! Modelo de segmentos (como o Lucene): documentos novos ou alterados entram
//! no delta; `flush` grava o delta como um segmento novo; uma versão antiga do
//! mesmo arquivo vira tombstone. `merge` junta segmentos e descarta os mortos.
//! O manifesto é trocado de forma atômica; arquivos fora dele são lixo de uma
//! gravação interrompida e são apagados ao abrir.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use roaring::RoaringBitmap;
use serde::{Deserialize, Serialize};

use crate::plan::{self, GramQuery, Postings};
use crate::segment::{DocRec, Segment, SegmentWriter};

const MANIFEST: &str = "manifest.json";
const DEAD: &str = "dead.bucx";
/// Acima disso, os menores segmentos vizinhos são juntados.
pub const MAX_SEGMENTS: usize = 8;

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    next_doc: u32,
    next_seg: u32,
    segments: Vec<String>,
    #[serde(default)]
    dead_generation: Option<u64>,
}

#[derive(Default)]
struct Delta {
    base: u32,
    docs: Vec<DocRec>,
    rev: HashMap<(u32, u32), u32>,
    postings: HashMap<u32, RoaringBitmap>,
}

impl Postings for Delta {
    fn card(&self, gram: u32) -> u32 {
        self.postings.get(&gram).map_or(0, |b| b.len() as u32)
    }
    fn posting(&self, gram: u32) -> io::Result<RoaringBitmap> {
        Ok(self.postings.get(&gram).cloned().unwrap_or_default())
    }
}

impl Postings for Segment {
    fn card(&self, gram: u32) -> u32 {
        Segment::card(self, gram)
    }
    fn posting(&self, gram: u32) -> io::Result<RoaringBitmap> {
        Segment::posting(self, gram)
    }
}

pub struct Store {
    dir: PathBuf,
    manifest: Manifest,
    segs: Vec<Arc<Segment>>,
    /// Ids globais de versões substituídas ou removidas.
    dead: RoaringBitmap,
    delta: Delta,
    dirty: bool,
    lock: Arc<std::fs::File>,
}

/// Junção preparada sob trava de leitura e executada sem trava (ver [`Store::plan_merge`]).
pub struct MergeJob {
    inputs: Vec<Arc<Segment>>,
    dead: RoaringBitmap,
    path: PathBuf,
    name: String,
    lock: Arc<std::fs::File>,
}

pub struct Merged {
    inputs: Vec<PathBuf>,
    name: String,
    segment: Segment,
    /// Id global antigo → novo (`u32::MAX` = descartado), por posição a partir de `old_base`.
    remap: Vec<u32>,
    old_base: u32,
    _lock: Arc<std::fs::File>,
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Store> {
        std::fs::create_dir_all(dir)?;
        let lock = std::fs::OpenOptions::new().read(true).write(true).create(true)
            .truncate(false).open(dir.join("store.lock"))?;
        lock.try_lock()?;
        let manifest: Manifest = match std::fs::read(dir.join(MANIFEST)) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Manifest::default(),
            Err(e) => return Err(e),
        };
        let mut last_end = 0;
        let mut segs = Vec::with_capacity(manifest.segments.len());
        for name in &manifest.segments {
            if file_number(name, "seg-", ".bucx").is_none_or(|number| number >= u64::from(manifest.next_seg)) {
                return Err(invalid_manifest());
            }
            let segment = Segment::open(&dir.join(name))?;
            let end = segment.base().checked_add(segment.len()).ok_or_else(invalid_manifest)?;
            if segment.base() < last_end || end > manifest.next_doc {
                return Err(invalid_manifest());
            }
            last_end = end;
            segs.push(Arc::new(segment));
        }
        let dead_file = dead_name(manifest.dead_generation);
        let mut dead = match std::fs::read(dir.join(&dead_file)) {
            Ok(b) => RoaringBitmap::deserialize_from(&b[..])?,
            Err(e) if e.kind() == io::ErrorKind::NotFound && manifest.dead_generation.is_none() => RoaringBitmap::new(),
            Err(e) => return Err(e),
        };
        // Manifestos legados podem ter tombstones de uma gravação interrompida.
        let valid = segs.iter().fold(RoaringBitmap::new(), |mut ids, s| {
            ids.insert_range(s.base()..s.base() + s.len());
            ids
        });
        dead &= valid;
        // Sobras de gravações interrompidas. Preserva arquivos fora do formato do índice.
        for entry in std::fs::read_dir(dir)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if ((numbered_file(&name, "seg-", ".bucx") && !manifest.segments.contains(&name))
                || [".tmp", ".postings"].iter().any(|suffix| numbered_file(&name, "seg-", suffix))
                || (name != dead_file && numbered_file(&name, "dead-", ".bucx")))
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let delta = Delta { base: manifest.next_doc, ..Delta::default() };
        Ok(Store { dir: dir.to_owned(), manifest, segs, dead, delta, dirty: false, lock: Arc::new(lock) })
    }

    /// Id global vivo do arquivo `(vol, recno)`.
    fn live(&self, vol: u32, recno: u32) -> Option<u32> {
        if let Some(&local) = self.delta.rev.get(&(vol, recno)) {
            let id = self.delta.base + local;
            if !self.dead.contains(id) {
                return Some(id);
            }
        }
        self.segs.iter().rev().find_map(|s| {
            let id = s.base() + s.find(vol, recno)?;
            (!self.dead.contains(id)).then_some(id)
        })
    }

    /// Versão indexada do arquivo, se houver.
    pub fn get(&self, vol: u32, recno: u32) -> Option<DocRec> {
        let id = self.live(vol, recno)?;
        Some(self.doc(id))
    }

    fn doc(&self, id: u32) -> DocRec {
        if id >= self.delta.base {
            return self.delta.docs[(id - self.delta.base) as usize];
        }
        let s = self.segs.iter().rfind(|s| s.base() <= id).expect("id fora de qualquer segmento");
        s.doc(id - s.base())
    }

    /// Indexa (ou reindexa) um arquivo com seus trigramas.
    pub fn put(&mut self, doc: DocRec, grams: &[u32]) {
        if let Some(old) = self.live(doc.vol, doc.recno) {
            self.dead.insert(old);
        }
        let id = self.manifest.next_doc;
        self.manifest.next_doc = id.checked_add(1).expect("ids de documento esgotados; reconstrua o índice");
        let local = id - self.delta.base;
        self.delta.docs.push(doc);
        self.delta.rev.insert((doc.vol, doc.recno), local);
        for &g in grams {
            self.delta.postings.entry(g).or_default().insert(local);
        }
        self.dirty = true;
    }

    pub fn remove(&mut self, vol: u32, recno: u32) {
        if let Some(old) = self.live(vol, recno) {
            self.dead.insert(old);
            self.dirty = true;
        }
    }

    /// Documentos vivos (todos os segmentos + delta).
    pub fn docs(&self) -> impl Iterator<Item = DocRec> + '_ {
        let segs = self.segs.iter().flat_map(|s| (0..s.len()).map(move |l| (s.base() + l, s.doc(l))));
        let delta = self.delta.docs.iter().enumerate().map(|(l, d)| (self.delta.base + l as u32, *d));
        segs.chain(delta).filter(|(id, _)| !self.dead.contains(*id)).map(|(_, d)| d)
    }

    pub fn live_count(&self) -> u64 {
        self.total() - self.dead.len()
    }

    fn total(&self) -> u64 {
        self.segs.iter().map(|s| s.len() as u64).sum::<u64>() + self.delta.docs.len() as u64
    }

    pub fn bytes_on_disk(&self) -> u64 {
        self.segs.iter().map(|s| s.bytes()).sum()
    }

    pub fn pending_in_memory(&self) -> usize {
        self.delta.docs.len()
    }

    /// Documentos vivos que podem conter o texto da consulta (superconjunto).
    pub fn candidates(&self, q: &GramQuery) -> io::Result<Vec<DocRec>> {
        let mut out = Vec::new();
        let mut collect = |base: u32, local: Option<RoaringBitmap>, len: u32, get: &dyn Fn(u32) -> DocRec| {
            let ids: Box<dyn Iterator<Item = u32>> = match local {
                Some(b) => Box::new(b.into_iter()),
                None => Box::new(0..len),
            };
            out.extend(ids.filter(|l| !self.dead.contains(base + l)).map(get));
        };
        for s in &self.segs {
            collect(s.base(), plan::eval(q, s.as_ref())?, s.len(), &|l| s.doc(l));
        }
        let d = &self.delta;
        collect(d.base, plan::eval(q, d)?, d.docs.len() as u32, &|l| d.docs[l as usize]);
        Ok(out)
    }

    /// Grava o delta como segmento e persiste tombstones e manifesto.
    pub fn flush(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let mut names = self.manifest.segments.clone();
        let mut next_seg = self.manifest.next_seg;
        let mut new_seg = None;
        if !self.delta.docs.is_empty() {
            let name = format!("seg-{next_seg:06}.bucx");
            next_seg = next_seg.checked_add(1).ok_or_else(invalid_manifest)?;
            let mut w = SegmentWriter::create(&self.dir.join(&name), self.delta.base, &self.delta.docs)?;
            let mut grams: Vec<_> = self.delta.postings.iter().collect();
            grams.sort_unstable_by_key(|(g, _)| **g);
            for (g, p) in grams {
                w.add(*g, p)?;
            }
            new_seg = Some(Arc::new(w.finish()?));
            names.push(name);
        }
        self.manifest = self.commit(next_seg, names, &self.dead)?;
        self.segs.extend(new_seg);
        self.delta = Delta { base: self.manifest.next_doc, ..Delta::default() };
        self.dirty = false;
        Ok(())
    }

    fn commit(&self, next_seg: u32, segments: Vec<String>, dead: &RoaringBitmap) -> io::Result<Manifest> {
        let old = self.manifest.dead_generation;
        let generation = old.unwrap_or(0).checked_add(1).ok_or_else(invalid_manifest)?;
        let manifest = Manifest { next_doc: self.manifest.next_doc, next_seg, segments, dead_generation: Some(generation) };
        let mut b = Vec::new();
        dead.serialize_into(&mut b)?;
        write_atomic(&self.dir.join(dead_name(Some(generation))), &b)?;
        write_atomic(&self.dir.join(MANIFEST), &serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?)?;
        let _ = std::fs::remove_file(self.dir.join(dead_name(old)));
        Ok(manifest)
    }

    /// Escolhe segmentos vizinhos para juntar: o trecho de menor tamanho total
    /// quando há segmentos demais, ou tudo quando mais de 20% está morto.
    pub fn plan_merge(&mut self) -> Option<MergeJob> {
        let n = self.segs.len();
        let dead_ratio = self.dead.len() as f64 / self.total().max(1) as f64;
        let range = if n >= 1 && dead_ratio > 0.2 {
            0..n
        } else if n > MAX_SEGMENTS {
            let k = n - MAX_SEGMENTS + 1;
            let start = (0..=n - k).min_by_key(|&i| self.segs[i..i + k].iter().map(|s| s.bytes()).sum::<u64>())?;
            start..start + k
        } else {
            return None;
        };
        let name = format!("seg-{:06}.bucx", self.manifest.next_seg);
        self.manifest.next_seg = self.manifest.next_seg.checked_add(1)?;
        Some(MergeJob {
            inputs: self.segs[range].to_vec(), dead: self.dead.clone(), path: self.dir.join(&name),
            name, lock: self.lock.clone(),
        })
    }

    /// Troca os segmentos juntados pelo resultado. Documentos que morreram
    /// durante a junção são marcados de novo com o id novo.
    pub fn apply_merge(&mut self, m: Merged) -> io::Result<()> {
        let count = m.inputs.len();
        let Some(first) = self.segs.windows(count).position(|segs| {
            segs.iter().zip(&m.inputs).all(|(s, path)| s.path == *path)
        }) else {
            let path = m.segment.path.clone();
            drop(m);
            let _ = std::fs::remove_file(path);
            return Ok(());
        };
        self.flush()?;
        let mut dead = self.dead.clone();
        let end = m.old_base + m.remap.len() as u32;
        let newly_dead: Vec<u32> = self.dead.range(m.old_base..end).collect();
        dead.remove_range(m.old_base..end);
        for old in newly_dead {
            let new = m.remap[(old - m.old_base) as usize];
            if new != u32::MAX {
                dead.insert(new);
            }
        }
        let mut names = self.manifest.segments.clone();
        names.splice(first..first + count, [m.name.clone()]);
        self.manifest = self.commit(self.manifest.next_seg, names, &dead)?;
        self.dead = dead;
        let old: Vec<_> = self.segs.splice(first..first + count, [Arc::new(m.segment)]).collect();
        drop(old);
        // Arquivos ainda mapeados por consultas em andamento não podem ser apagados
        // no Windows; o que sobrar é removido no próximo `open`.
        for p in m.inputs {
            let _ = std::fs::remove_file(p);
        }
        Ok(())
    }
}

fn invalid_manifest() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "manifesto do índice de conteúdo inválido")
}

fn numbered_file(name: &str, prefix: &str, suffix: &str) -> bool {
    file_number(name, prefix, suffix).is_some()
}

fn file_number(name: &str, prefix: &str, suffix: &str) -> Option<u64> {
    let number = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
    number.bytes().all(|byte| byte.is_ascii_digit()).then(|| number.parse().ok()).flatten()
}

fn dead_name(generation: Option<u64>) -> String {
    generation.map_or_else(|| DEAD.to_string(), |n| format!("dead-{n:06}.bucx"))
}

impl MergeJob {
    /// Executa a junção (pode levar minutos; rodar fora da trava do índice).
    pub fn run(self) -> io::Result<Merged> {
        let old_base = self.inputs[0].base();
        let old_end = self.inputs.last().map_or(old_base, |s| s.base() + s.len());
        let mut remap = vec![u32::MAX; (old_end - old_base) as usize];
        let mut docs = Vec::new();
        for s in &self.inputs {
            for l in 0..s.len() {
                let id = s.base() + l;
                if !self.dead.contains(id) {
                    remap[(id - old_base) as usize] = old_base + docs.len() as u32;
                    docs.push(s.doc(l));
                }
            }
        }
        let mut w = SegmentWriter::create(&self.path, old_base, &docs)?;
        // Junção k-way por trigrama, em streaming: só um posting de cada entrada na memória.
        let mut iters: Vec<_> = self.inputs.iter().map(|s| s.postings().peekable()).collect();
        loop {
            let mut gram = None;
            for it in iters.iter_mut() {
                if let Some(r) = it.peek() {
                    let g = match r {
                        Ok((g, _)) => *g,
                        Err(_) => return Err(it.next().unwrap().unwrap_err()),
                    };
                    gram = Some(gram.map_or(g, |m: u32| m.min(g)));
                }
            }
            let Some(gram) = gram else { break };
            let mut ids = Vec::new();
            for (s, it) in self.inputs.iter().zip(iters.iter_mut()) {
                if it.peek().is_some_and(|r| r.as_ref().is_ok_and(|(g, _)| *g == gram)) {
                    let (_, p) = it.next().unwrap()?;
                    let shift = s.base() - old_base;
                    ids.extend(p.iter().map(|l| remap[(shift + l) as usize]).filter(|&n| n != u32::MAX).map(|n| n - old_base));
                }
            }
            // Entradas em ordem de base e remap monotônico: `ids` já está ordenado.
            let p = RoaringBitmap::from_sorted_iter(ids).map_err(io::Error::other)?;
            w.add(gram, &p)?;
        }
        let segment = w.finish()?;
        Ok(Merged {
            inputs: self.inputs.iter().map(|s| s.path.clone()).collect(), name: self.name,
            segment, remap, old_base, _lock: self.lock,
        })
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    io::Write::write_all(&mut f, bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{grams, text};

    fn doc(recno: u32, mtime: u64) -> DocRec {
        DocRec { vol: 1, recno, size: 0, mtime }
    }
    fn g(s: &str) -> Vec<u32> {
        grams::of(&text::fold(s))
    }
    fn hits(st: &Store, term: &str) -> Vec<u32> {
        let mut v: Vec<u32> = st.candidates(&GramQuery::literal(term)).unwrap().iter().map(|d| d.recno).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn updates_flush_reopen_and_merge() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(dir.path()).unwrap();
        st.put(doc(10, 1), &g("alpha beta"));
        st.put(doc(11, 1), &g("gamma delta"));
        assert_eq!(hits(&st, "beta"), [10]);
        st.flush().unwrap();
        // Reindexação substitui a versão antiga; remoção some da busca.
        st.put(doc(10, 2), &g("alpha epsilon"));
        assert_eq!(hits(&st, "beta"), Vec::<u32>::new());
        assert_eq!(hits(&st, "epsilon"), [10]);
        st.remove(1, 11);
        assert_eq!(hits(&st, "gamma"), Vec::<u32>::new());
        st.flush().unwrap();
        for i in 0..12u32 {
            st.put(doc(100 + i, 1), &g(&format!("lote numero {i} comum")));
            st.flush().unwrap();
        }
        assert_eq!(st.get(1, 10).unwrap().mtime, 2);
        drop(st);

        let mut st = Store::open(dir.path()).unwrap();
        assert_eq!(hits(&st, "epsilon"), [10]);
        assert_eq!(st.live_count(), 13);
        let before: Vec<Vec<u32>> = ["comum", "numero 7", "alpha", "beta"].iter().map(|t| hits(&st, t)).collect();
        while let Some(job) = st.plan_merge() {
            let merged = job.run().unwrap();
            st.apply_merge(merged).unwrap();
        }
        assert!(st.segs.len() <= MAX_SEGMENTS);
        let after: Vec<Vec<u32>> = ["comum", "numero 7", "alpha", "beta"].iter().map(|t| hits(&st, t)).collect();
        assert_eq!(before, after);
        assert_eq!(st.live_count(), 13);
        // Depois da junção, atualizar continua funcionando.
        st.put(doc(105, 9), &g("mudou"));
        assert_eq!(hits(&st, "mudou"), [105]);
        assert_eq!(hits(&st, "numero 5"), Vec::<u32>::new());
        st.flush().unwrap();
        drop(st);
        let st = Store::open(dir.path()).unwrap();
        assert_eq!(hits(&st, "mudou"), [105]);
        assert_eq!(st.docs().count(), 13);
    }

    #[test]
    fn death_during_merge_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(dir.path()).unwrap();
        for i in 0..10u32 {
            st.put(doc(i, 1), &g("texto compartilhado"));
            st.flush().unwrap();
        }
        let job = st.plan_merge().unwrap();
        st.put(doc(3, 2), &g("versão nova")); // a versão antiga morre durante a junção
        let merged = job.run().unwrap();
        st.apply_merge(merged).unwrap();
        drop(st);
        let st = Store::open(dir.path()).unwrap();
        assert!(!hits(&st, "compartilhado").contains(&3));
        assert_eq!(hits(&st, "compartilhado").len(), 9);
        assert_eq!(hits(&st, "versão nova"), [3]);
    }

    #[test]
    fn reopening_keeps_latest_version_and_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let unrelated = dir.path().join("readme.txt");
        std::fs::write(&unrelated, "preservar").unwrap();
        let mut st = Store::open(dir.path()).unwrap();
        assert!(Store::open(dir.path()).is_err());
        st.put(doc(1, 1), &g("texto antigo"));
        st.put(doc(1, 2), &g("texto novo"));
        st.flush().unwrap();
        drop(st);
        let mut st = Store::open(dir.path()).unwrap();
        assert_eq!(st.get(1, 1), Some(doc(1, 2)));
        st.remove(1, 1);
        assert!(hits(&st, "texto").is_empty());
        assert_eq!(std::fs::read_to_string(unrelated).unwrap(), "preservar");
    }

    #[test]
    fn commit_failure_keeps_the_previous_segments_and_tombstones() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(dir.path()).unwrap();
        st.put(doc(1, 1), &g("texto antigo"));
        st.flush().unwrap();
        st.put(doc(1, 2), &g("texto novo"));

        let manifest = dir.path().join(MANIFEST);
        let backup = dir.path().join("manifest.test-backup");
        std::fs::rename(&manifest, &backup).unwrap();
        std::fs::create_dir(&manifest).unwrap();
        assert!(st.flush().is_err());
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::rename(backup, manifest).unwrap();
        drop(st);

        let st = Store::open(dir.path()).unwrap();
        assert_eq!(st.get(1, 1), Some(doc(1, 1)));
        assert_eq!(hits(&st, "texto antigo"), [1]);
        assert!(hits(&st, "texto novo").is_empty());
    }
}
