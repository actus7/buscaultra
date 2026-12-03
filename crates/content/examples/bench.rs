//! Mede o índice numa pasta real:
//! `cargo run --release -p buscaultra-content --example bench -- <pasta> [termos...]`

use std::path::{Path, PathBuf};
use std::time::Instant;

use buscaultra_content::doc::{self, Limits, Scratch};
use buscaultra_content::plan::GramQuery;
use buscaultra_content::segment::DocRec;
use buscaultra_content::store::Store;
use rayon::prelude::*;

const SKIP_DIRS: &[&str] = &["node_modules", ".git", "target", "$recycle.bin"];

fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64)>, limits: &Limits) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if md.is_dir() {
            if !SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                walk(&e.path(), out, limits);
            }
        } else {
            #[cfg(windows)]
            let attrs = std::os::windows::fs::MetadataExt::file_attributes(&md);
            #[cfg(not(windows))]
            let attrs = 0;
            if doc::eligible(&name, attrs, md.len(), limits) {
                out.push((e.path(), md.len()));
            }
        }
    }
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("uso: bench <pasta> [termos...]"));
    let mut terms: Vec<String> = args.collect();
    if terms.is_empty() {
        terms = ["idealdev", "unwrap_or_else", "função", "serde_json", "TODO", "localhost:3000", "SELECT * FROM", "senha"]
            .map(String::from)
            .to_vec();
    }
    let limits = Limits::default();
    let t = Instant::now();
    let mut files = Vec::new();
    walk(&root, &mut files, &limits);
    files.sort();
    println!("{} arquivos elegíveis listados em {:.1}s", files.len(), t.elapsed().as_secs_f64());

    let dir = tempfile::tempdir()?;
    let mut st = Store::open(dir.path())?;
    let t = Instant::now();
    let (mut text_bytes, mut skipped) = (0u64, 0usize);
    for (chunk_no, chunk) in files.chunks(50_000).enumerate() {
        let grams: Vec<_> = chunk
            .par_iter()
            .map_init(Scratch::default, |s, (p, _)| doc::grams_of_file(p, &limits, s).ok().and_then(Result::ok))
            .collect();
        for (i, ((_, size), g)) in chunk.iter().zip(grams).enumerate() {
            match g {
                Some(g) => {
                    text_bytes += size;
                    st.put(DocRec { vol: 0, recno: (chunk_no * 50_000 + i) as u32, size: *size, mtime: 0 }, &g);
                }
                None => skipped += 1,
            }
        }
        st.flush()?;
    }
    let build = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let mut merges = 0;
    while let Some(job) = st.plan_merge() {
        st.apply_merge(job.run()?)?;
        merges += 1;
    }
    let disk = st.bytes_on_disk();
    println!(
        "indexados {} ({} pulados), {:.0} MB de texto em {build:.1}s ({:.0} MB/s); junção ({merges}x) {:.1}s",
        st.live_count(),
        skipped,
        text_bytes as f64 / 1e6,
        text_bytes as f64 / 1e6 / build,
        t.elapsed().as_secs_f64()
    );
    println!("índice em disco: {:.1} MB = {:.1}% do texto", disk as f64 / 1e6, disk as f64 / text_bytes.max(1) as f64 * 100.0);

    println!("{:<18}{:>10}{:>8}{:>12}{:>12}", "termo", "candidatos", "reais", "índice ms", "confirm ms");
    for term in &terms {
        let t = Instant::now();
        let cands = st.candidates(&GramQuery::literal(term))?;
        let index_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let real = cands
            .par_iter()
            .filter(|d| {
                let p = &files[d.recno as usize].0;
                std::fs::read(p).ok().and_then(|b| buscaultra_content::text::decode(&b).map(|s| doc::contains_all(&s, &[term], false))).unwrap_or(false)
            })
            .count();
        println!("{term:<18}{:>10}{real:>8}{index_ms:>12.2}{:>12.1}", cands.len(), t.elapsed().as_secs_f64() * 1e3);
    }
    Ok(())
}
