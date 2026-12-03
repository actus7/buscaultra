//! Segmento imutável do índice, lido via mmap.
//!
//! ```text
//! cabeçalho (32 B): "BUCX" versão base docs grams postings_off(u64) crc32
//! docs:  [vol u32, recno u32, size u64, mtime u64] × docs          (24 B)
//! rev:   [vol u32, recno u32, local u32] × docs, ordenado            (12 B)
//! dict:  [gram u32, card u32, off u64, len u32] × grams, ordenado    (20 B)
//! postings: Roaring serializado (formato portátil), ids locais
//! ```
//! O crc32 cobre docs + rev + dict (os postings são verificados pelo próprio
//! formato Roaring ao desserializar). Ids globais = `base + local`.

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use memmap2::Mmap;
use roaring::RoaringBitmap;

const MAGIC: &[u8; 4] = b"BUCX";
const VERSION: u32 = 1;
const HEADER: usize = 32;
const DOC: usize = 24;
const REV: usize = 12;
const DICT: usize = 20;

/// Um arquivo indexado. A identidade é `(vol, recno)`: número de série do
/// volume + registro da MFT (estável em renomeações).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocRec {
    pub vol: u32,
    pub recno: u32,
    pub size: u64,
    pub mtime: u64,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

#[inline]
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
#[inline]
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// Grava um segmento em streaming: documentos primeiro, depois os postings em
/// ordem crescente de trigrama. O arquivo só aparece com o nome final em `finish`.
pub struct SegmentWriter {
    out: BufWriter<File>,
    /// Postings são gravados aqui enquanto o dicionário (20 B/trigrama) cresce em
    /// memória; em `finish` são anexados depois do dicionário.
    spill: BufWriter<File>,
    tmp: PathBuf,
    path: PathBuf,
    base: u32,
    docs: u32,
    dict: Vec<u8>,
    postings: u64,
    last_gram: Option<u32>,
    crc: crc32fast::Hasher,
    scratch: Vec<u8>,
}

impl SegmentWriter {
    pub fn create(path: &Path, base: u32, docs: &[DocRec]) -> io::Result<Self> {
        let tmp = path.with_extension("tmp");
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&tmp)?);
        out.write_all(&[0u8; HEADER])?;
        let mut crc = crc32fast::Hasher::new();
        let mut buf = Vec::with_capacity(docs.len() * (DOC + REV));
        for d in docs {
            buf.extend_from_slice(&d.vol.to_le_bytes());
            buf.extend_from_slice(&d.recno.to_le_bytes());
            buf.extend_from_slice(&d.size.to_le_bytes());
            buf.extend_from_slice(&d.mtime.to_le_bytes());
        }
        let mut rev: Vec<(u32, u32, u32)> = docs.iter().enumerate().map(|(i, d)| (d.vol, d.recno, i as u32)).collect();
        rev.sort_unstable();
        for (vol, recno, local) in rev {
            buf.extend_from_slice(&vol.to_le_bytes());
            buf.extend_from_slice(&recno.to_le_bytes());
            buf.extend_from_slice(&local.to_le_bytes());
        }
        crc.update(&buf);
        out.write_all(&buf)?;
        let docs = u32::try_from(docs.len()).map_err(|_| bad("documentos demais num segmento"))?;
        let spill = BufWriter::with_capacity(1 << 20, File::create(spill_path(&tmp))?);
        Ok(Self { out, spill, tmp, path: path.to_owned(), base, docs, dict: Vec::new(), postings: 0, last_gram: None, crc, scratch: Vec::new() })
    }

    /// Acrescenta o posting de `gram` (ids locais). Trigramas em ordem crescente.
    pub fn add(&mut self, gram: u32, posting: &RoaringBitmap) -> io::Result<()> {
        if posting.is_empty() {
            return Ok(());
        }
        if self.last_gram.is_some_and(|g| g >= gram) {
            return Err(bad("trigramas fora de ordem"));
        }
        self.last_gram = Some(gram);
        self.scratch.clear();
        posting.serialize_into(&mut self.scratch)?;
        self.dict.extend_from_slice(&gram.to_le_bytes());
        self.dict.extend_from_slice(&(posting.len() as u32).to_le_bytes());
        self.dict.extend_from_slice(&self.postings.to_le_bytes());
        self.dict.extend_from_slice(&(self.scratch.len() as u32).to_le_bytes());
        self.postings += self.scratch.len() as u64;
        self.spill.write_all(&self.scratch)
    }

    pub fn finish(mut self) -> io::Result<Segment> {
        self.crc.update(&self.dict);
        self.out.write_all(&self.dict)?;
        let postings_off = (HEADER + self.docs as usize * (DOC + REV) + self.dict.len()) as u64;
        let spill = spill_path(&self.tmp);
        drop(self.spill.into_inner().map_err(|e| e.into_error())?);
        io::copy(&mut File::open(&spill)?, &mut self.out)?;
        let grams = (self.dict.len() / DICT) as u32;
        let mut header = Vec::with_capacity(HEADER);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&VERSION.to_le_bytes());
        header.extend_from_slice(&self.base.to_le_bytes());
        header.extend_from_slice(&self.docs.to_le_bytes());
        header.extend_from_slice(&grams.to_le_bytes());
        header.extend_from_slice(&postings_off.to_le_bytes());
        header.extend_from_slice(&self.crc.finalize().to_le_bytes());
        let mut file = self.out.into_inner().map_err(|e| e.into_error())?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header)?;
        file.sync_all()?;
        drop(file);
        let _ = std::fs::remove_file(&spill);
        std::fs::rename(&self.tmp, &self.path)?;
        Segment::open(&self.path)
    }
}

fn spill_path(tmp: &Path) -> PathBuf {
    tmp.with_extension("postings")
}

/// Segmento aberto (somente leitura).
pub struct Segment {
    map: Mmap,
    pub path: PathBuf,
    base: u32,
    docs: u32,
    grams: u32,
    postings_off: usize,
}

impl Segment {
    pub fn open(path: &Path) -> io::Result<Segment> {
        let file = File::open(path)?;
        // SAFETY: o arquivo é imutável depois de criado (só o índice o escreve, via
        // rename atômico) e fica numa pasta acessível apenas ao serviço.
        let map = unsafe { Mmap::map(&file)? };
        if map.len() < HEADER || &map[..4] != MAGIC || u32_at(&map, 4) != VERSION {
            return Err(bad("segmento inválido"));
        }
        let (base, docs, grams) = (u32_at(&map, 8), u32_at(&map, 12), u32_at(&map, 16));
        let postings_off = usize::try_from(u64_at(&map, 20)).map_err(|_| bad("posição de postings inválida"))?;
        let meta_end = (docs as usize).checked_mul(DOC + REV)
            .and_then(|docs| (grams as usize).checked_mul(DICT).and_then(|dict| docs.checked_add(dict)))
            .and_then(|meta| meta.checked_add(HEADER))
            .ok_or_else(|| bad("segmento grande demais"))?;
        if postings_off != meta_end || postings_off > map.len() {
            return Err(bad("segmento truncado"));
        }
        if crc32fast::hash(&map[HEADER..meta_end]) != u32_at(&map, 28) {
            return Err(bad("segmento corrompido"));
        }
        Ok(Segment { map, path: path.to_owned(), base, docs, grams, postings_off })
    }

    pub fn base(&self) -> u32 {
        self.base
    }
    pub fn len(&self) -> u32 {
        self.docs
    }
    pub fn is_empty(&self) -> bool {
        self.docs == 0
    }
    pub fn bytes(&self) -> u64 {
        self.map.len() as u64
    }

    pub fn doc(&self, local: u32) -> DocRec {
        let at = HEADER + local as usize * DOC;
        DocRec { vol: u32_at(&self.map, at), recno: u32_at(&self.map, at + 4), size: u64_at(&self.map, at + 8), mtime: u64_at(&self.map, at + 16) }
    }

    /// Id local do documento `(vol, recno)`, se estiver neste segmento.
    pub fn find(&self, vol: u32, recno: u32) -> Option<u32> {
        let start = HEADER + self.docs as usize * DOC;
        let key = (vol, recno);
        let (mut lo, mut hi) = (0usize, self.docs as usize);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let at = start + mid * REV;
            if (u32_at(&self.map, at), u32_at(&self.map, at + 4)) <= key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let at = start + lo.checked_sub(1)? * REV;
        let local = u32_at(&self.map, at + 8);
        ((u32_at(&self.map, at), u32_at(&self.map, at + 4)) == key && local < self.docs).then_some(local)
    }

    fn dict_at(&self, i: usize) -> (u32, u32, u64, usize) {
        let at = HEADER + self.docs as usize * (DOC + REV) + i * DICT;
        (u32_at(&self.map, at), u32_at(&self.map, at + 4), u64_at(&self.map, at + 8), u32_at(&self.map, at + 16) as usize)
    }

    fn lookup(&self, gram: u32) -> Option<usize> {
        let (mut lo, mut hi) = (0usize, self.grams as usize);
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.dict_at(mid).0.cmp(&gram) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    /// Quantos documentos têm o trigrama (0 se nenhum).
    pub fn card(&self, gram: u32) -> u32 {
        self.lookup(gram).map_or(0, |i| self.dict_at(i).1)
    }

    pub fn posting(&self, gram: u32) -> io::Result<RoaringBitmap> {
        match self.lookup(gram) {
            Some(i) => self.posting_at(i),
            None => Ok(RoaringBitmap::new()),
        }
    }

    fn posting_at(&self, i: usize) -> io::Result<RoaringBitmap> {
        let (_, card, off, len) = self.dict_at(i);
        let bytes = usize::try_from(off).ok()
            .and_then(|off| self.postings_off.checked_add(off))
            .and_then(|start| start.checked_add(len).and_then(|end| self.map.get(start..end)))
            .ok_or_else(|| bad("posting fora do arquivo"))?;
        let posting = RoaringBitmap::deserialize_from(bytes)?;
        if posting.len() != u64::from(card) || posting.max().is_some_and(|id| id >= self.docs) {
            return Err(bad("documentos inválidos no posting"));
        }
        Ok(posting)
    }

    /// Todos os `(trigrama, posting)` em ordem (usado no merge).
    pub fn postings(&self) -> impl Iterator<Item = io::Result<(u32, RoaringBitmap)>> + '_ {
        (0..self.grams as usize).map(|i| self.posting_at(i).map(|p| (self.dict_at(i).0, p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let docs = [DocRec { vol: 7, recno: 50, size: 10, mtime: 1 }, DocRec { vol: 7, recno: 3, size: 20, mtime: 2 }];
        let mut w = SegmentWriter::create(&dir.path().join("s.bucx"), 100, &docs).unwrap();
        w.add(5, &RoaringBitmap::from_iter([0u32, 1])).unwrap();
        w.add(9, &RoaringBitmap::from_iter([1u32])).unwrap();
        assert!(w.add(9, &RoaringBitmap::from_iter([0u32])).is_err());
        let s = w.finish().unwrap();
        assert_eq!((s.base(), s.len()), (100, 2));
        assert_eq!(s.doc(1), docs[1]);
        assert_eq!(s.find(7, 3), Some(1));
        assert_eq!(s.find(7, 4), None);
        assert_eq!(s.card(5), 2);
        assert_eq!(s.posting(9).unwrap(), RoaringBitmap::from_iter([1u32]));
        assert!(s.posting(6).unwrap().is_empty());
        assert_eq!(s.postings().count(), 2);
        // Corrupção no dicionário é detectada.
        drop(s);
        let p = dir.path().join("s.bucx");
        let mut bytes = std::fs::read(&p).unwrap();
        bytes[HEADER + 1] ^= 0xFF;
        std::fs::write(&p, bytes).unwrap();
        assert!(Segment::open(&p).is_err());
    }
}
