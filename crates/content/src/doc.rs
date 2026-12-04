//! Leitura de um arquivo para indexação e confirmação de candidatos.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::grams::GramSet;
use crate::text;

const ATTR_ENCRYPTED: u32 = 0x4000;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x40000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x400000;
/// Abrir estes dispara download (OneDrive "arquivos sob demanda") ou falha.
pub const ATTR_DONT_OPEN: u32 = ATTR_ENCRYPTED | ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS;

/// Extensões que nunca são texto puro (verificadas sem abrir o arquivo).
const BINARY_EXT: &[&str] = &[
    "exe", "dll", "sys", "drv", "ocx", "cpl", "msi", "msp", "cab", "lib", "obj", "o", "a", "so", "dylib", "pdb", "ilk",
    "exp", "pch", "ipch", "idb", "class", "jar", "pyc", "pyd", "wasm", "node", "rlib", "rmeta", "db", "db-wal",
    "db-shm", "sqlite", "sqlite3", "wal", "mdb", "accdb", "ldf", "mdf", "edb", "dat", "bin", "pak", "zip", "7z",
    "rar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "tar", "iso", "img", "vhd", "vhdx", "vmdk", "qcow2", "wim", "esd",
    "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "ico", "cur", "psd", "raw", "cr2", "nef",
    "mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus", "mp4", "mkv", "avi", "mov", "wmv", "webm", "m4v",
    "ttf", "otf", "woff", "woff2", "eot", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp",
    "pst", "ost", "evtx", "etl", "dmp", "mdmp", "hiberfil", "swp", "lnk", "regtrans-ms", "blf",
];

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Arquivos maiores não são indexados (a busca os lê na hora, se pedidos).
    pub max_size: u64,
    /// Média de bytes por linha acima disso = minificado/gerado.
    pub max_avg_line: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_size: 1 << 20, max_avg_line: 500 }
    }
}

/// Pode ser indexado, decidido só pelos metadados (sem abrir).
pub fn eligible(name: &str, attrs: u32, size: u64, limits: &Limits) -> bool {
    size > 0 && size <= limits.max_size && attrs & ATTR_DONT_OPEN == 0 && !binary_name(name)
}

/// Extensão conhecida como binária.
pub fn binary_name(name: &str) -> bool {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    !ext.is_empty() && ext.len() <= 12 && BINARY_EXT.iter().any(|b| b.eq_ignore_ascii_case(ext))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    TooBig,
    Binary,
    Minified,
}

/// Abre sem impedir o usuário de escrever, renomear ou apagar o arquivo.
pub fn open_shared(path: &Path) -> io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
        const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
        o.share_mode(FILE_SHARE_ALL).custom_flags(FILE_FLAG_SEQUENTIAL_SCAN);
    }
    o.open(path)
}

/// Buffers reaproveitados entre arquivos por uma thread indexadora.
#[derive(Default)]
pub struct Scratch {
    raw: Vec<u8>,
    folded: Vec<u8>,
    set: GramSet,
}

/// Lê o arquivo e devolve seus trigramas (ordenados), ou por que foi pulado.
pub fn grams_of_file(path: &Path, limits: &Limits, s: &mut Scratch) -> io::Result<Result<Vec<u32>, Skip>> {
    s.raw.clear();
    open_shared(path)?.take(limits.max_size.saturating_add(1)).read_to_end(&mut s.raw)?;
    if s.raw.len() as u64 > limits.max_size {
        return Ok(Err(Skip::TooBig));
    }
    Ok(grams_of_bytes(&s.raw, limits, &mut s.folded, &mut s.set))
}

fn grams_of_bytes(raw: &[u8], limits: &Limits, folded: &mut Vec<u8>, set: &mut GramSet) -> Result<Vec<u32>, Skip> {
    let Some(text) = text::decode(raw) else { return Err(Skip::Binary) };
    let lines = memchr::memchr_iter(b'\n', text.as_bytes()).count() + 1;
    if text.len() > 4096 && text.len() / lines > limits.max_avg_line {
        return Err(Skip::Minified);
    }
    folded.clear();
    text::fold_into(&text, folded);
    set.add(folded);
    Ok(set.take_sorted())
}

/// O texto contém todos os termos? Sem `case`, ignora maiúsculas e acentos.
pub fn contains_all(text: &str, terms: &[&str], case: bool) -> bool {
    if case {
        return terms.iter().all(|t| memchr::memmem::find(text.as_bytes(), t.as_bytes()).is_some());
    }
    let hay = text::fold(text);
    terms.iter().all(|t| memchr::memmem::find(&hay, &text::fold(t)).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eligibility_by_metadata() {
        let l = Limits::default();
        assert!(eligible("main.rs", 0x20, 100, &l));
        assert!(eligible("LEIAME", 0x20, 100, &l));
        assert!(!eligible("pagefile.sys", 0x20, 100, &l));
        assert!(!eligible("Foto.JPG", 0x20, 100, &l));
        assert!(!eligible("big.log", 0x20, 2 << 20, &l));
        assert!(!eligible("vazio.txt", 0x20, 0, &l));
        assert!(!eligible("nuvem.txt", 0x20 | ATTR_RECALL_ON_DATA_ACCESS, 10, &l));
    }

    #[test]
    fn skips_binary_and_minified() {
        let (l, mut f, mut s) = (Limits::default(), Vec::new(), GramSet::default());
        assert_eq!(grams_of_bytes(b"MZ\0\0", &l, &mut f, &mut s), Err(Skip::Binary));
        let min = "x".repeat(10_000);
        assert_eq!(grams_of_bytes(min.as_bytes(), &l, &mut f, &mut s), Err(Skip::Minified));
        assert!(!grams_of_bytes(b"linha 1\nlinha 2\n", &l, &mut f, &mut s).unwrap().is_empty());
    }

    #[test]
    fn confirmation_respects_case_and_accents() {
        assert!(contains_all("A Função main", &["funcao", "MAIN"], false));
        assert!(!contains_all("A Função main", &["funcao"], true));
        assert!(contains_all("A Função main", &["Função"], true));
        assert!(!contains_all("abc", &["abd"], false));
    }

    /// Lê os elegíveis de uma árvore real e mede o custo por arquivo e o desperdício em binários.
    /// Rodar: BUSCAULTRA_BENCH_DIR=<pasta> cargo test -p buscaultra-content grams_cost -- --ignored --nocapture
    #[test]
    #[ignore = "lê arquivos reais; rodar manualmente"]
    fn grams_cost_on_real_tree() {
        use std::os::windows::fs::MetadataExt;
        const MAX_FILES: usize = 5000;
        let root = std::env::var("BUSCAULTRA_BENCH_DIR").expect("defina BUSCAULTRA_BENCH_DIR");
        let mut found = Vec::new();
        let mut pending = vec![std::path::PathBuf::from(root)];
        let l = Limits::default();
        while let Some(dir) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    pending.push(entry.path());
                } else if found.len() < MAX_FILES && eligible(&entry.file_name().to_string_lossy(), meta.file_attributes(), meta.len(), &l) {
                    found.push((entry.path(), meta.len()));
                }
            }
        }
        let (mut s, mut ok, mut binary, mut other, mut bytes_binary) = (Scratch::default(), 0u32, 0u32, 0u32, 0u64);
        let start = std::time::Instant::now();
        for (path, size) in &found {
            match grams_of_file(path, &l, &mut s) {
                Ok(Ok(_)) => ok += 1,
                Ok(Err(Skip::Binary)) => {
                    binary += 1;
                    bytes_binary += size;
                }
                _ => other += 1,
            }
        }
        let elapsed = start.elapsed();
        println!(
            "{} arquivos em {elapsed:?} ({:?} por arquivo): {ok} texto, {binary} binarios ({} KB lidos sem uso), {other} outros",
            found.len(),
            elapsed / found.len().max(1) as u32,
            bytes_binary / 1024,
        );
    }
}
