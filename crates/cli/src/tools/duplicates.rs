//! `find_duplicates`: arquivos com o mesmo conteúdo. O índice aponta os de mesmo tamanho; só esses
//! são lidos (começo primeiro, inteiro depois) e comparados por SHA-256. Só leitura.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::hash::Hash;
use std::io::Read;
use std::time::{Duration, Instant};

use buscaultra_core::search::{Row, SortField};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::project::human;
use super::{connect, filter_of, local_time, number, par_map, read_only, text_arg, tool, Query};

/// Candidatos trazidos do índice (dos maiores para os menores).
const MAX_CANDIDATES: usize = 100_000;
const HEAD_BYTES: u64 = 64 << 10;
/// Os agentes desistem de uma chamada depois de cerca de um minuto.
const BUDGET: Duration = Duration::from_secs(40);

type Digest32 = [u8; 32];

/// SHA-256 dos primeiros `limit` bytes. `None`: ilegível, ou o prazo acabou.
fn digest(path: &str, limit: u64, deadline: Instant) -> Option<Digest32> {
    let mut file = File::open(path).ok()?.take(limit);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if Instant::now() >= deadline {
            return None;
        }
        match file.read(&mut buf).ok()? {
            0 => return Some(hasher.finalize().into()),
            n => hasher.update(&buf[..n]),
        }
    }
}

/// Reparte cada grupo pela chave de `key`; fica só quem ainda tem par.
fn split<K: Hash + Eq + Send>(groups: Vec<Vec<&Row>>, key: impl Fn(&Row) -> Option<K> + Sync) -> Vec<Vec<&Row>> {
    let items: Vec<(usize, &Row)> = groups.iter().enumerate().flat_map(|(i, g)| g.iter().map(move |r| (i, *r))).collect();
    let keys = par_map(&items, |(_, row)| key(row));
    let mut by_key: HashMap<(usize, K), Vec<&Row>> = HashMap::new();
    for ((group, row), key) in items.into_iter().zip(keys) {
        if let Some(key) = key {
            by_key.entry((group, key)).or_default().push(row);
        }
    }
    by_key.into_values().filter(|g| g.len() > 1).collect()
}

/// Grupos de conteúdo idêntico, do que mais desperdiça ao que menos.
fn duplicates(rows: &[Row], deadline: Instant) -> Vec<Vec<&Row>> {
    let mut by_size: HashMap<u64, Vec<&Row>> = HashMap::new();
    for row in rows {
        by_size.entry(row.size).or_default().push(row);
    }
    let same_size = by_size.into_values().filter(|g| g.len() > 1).collect();
    let same_head = split(same_size, |r| digest(&r.full_path(), HEAD_BYTES, deadline));
    let (small, large): (Vec<_>, Vec<_>) = same_head.into_iter().partition(|g| g[0].size <= HEAD_BYTES);
    let mut found = split(large, |r| digest(&r.full_path(), u64::MAX, deadline));
    found.extend(small);
    for group in &mut found {
        group.sort_by_key(|r| (r.created, r.full_path()));
    }
    found.sort_by_key(|g| std::cmp::Reverse(wasted(g)));
    found
}

fn wasted(group: &[&Row]) -> u64 {
    group[0].size * (group.len() as u64 - 1)
}

fn find_duplicates(args: &Value) -> Result<String, String> {
    let min_kb = number(args, "min_kb", 1024, 1..=1_000_000_000)?;
    let max = number(args, "max_results", 30, 1..=500)?;
    let filter = filter_of(text_arg(args, "path")?, "")?;
    let started = Instant::now();
    let query = format!("arquivo: size:>={min_kb}kb {}", text_arg(args, "query")?);
    let query = Query { sort: SortField::Size, descending: true, cap: MAX_CANDIDATES, ..Query::new(query, filter) };
    let (rows, total) = query.run(&mut connect()?)?;
    let deadline = started + BUDGET;
    let groups = duplicates(&rows, deadline);
    let mut text = format!("{} grupo(s) de arquivos idênticos · {} repetidos\n", groups.len(), human(groups.iter().map(|g| wasted(g)).sum()));
    for group in groups.iter().take(max) {
        let _ = writeln!(text, "\n{} × {}:", group.len(), human(group[0].size));
        for row in group {
            let _ = writeln!(text, "  {}  {}", local_time(row.created, false), row.full_path());
        }
    }
    if groups.len() > max {
        let _ = writeln!(text, "\n… mais {} grupo(s); aumente max_results", groups.len() - max);
    }
    if Instant::now() >= deadline {
        text.push_str("\nO tempo acabou antes de ler tudo: a lista é parcial. Restrinja com path, query ou um min_kb maior.\n");
    }
    if total > rows.len() {
        let _ = writeln!(text, "\nSó os {} maiores de {total} arquivos foram comparados.", rows.len());
    }
    text.push_str("\nCada grupo começa pelo mais antigo. Nada foi apagado; confirme com o usuário qual cópia fica.\n");
    Ok(text)
}

pub const NOMES: &[&str] = &["find_duplicates"];

pub fn definitions() -> Vec<Value> {
    vec![tool(
        "find_duplicates",
        "Arquivos repetidos",
        "Arquivos com conteúdo idêntico (SHA-256), agrupados do que mais desperdiça espaço ao que menos. Lê só os que têm o mesmo tamanho no índice. \
Só aponta; não apaga nada. Para nomes repetidos, use `dupe:` em search_files.",
        &[],
        json!({
            "path": { "type": "string", "description": "Unidade ou pasta (caminho absoluto). Sem isso, todo o computador." },
            "query": { "type": "string", "description": "Restringe com a sintaxe de busca, ex.: ext:jpg;png;mp4." },
            "min_kb": { "type": "integer", "minimum": 1, "default": 1024, "description": "Ignorar arquivos menores que isto, em KB." },
            "max_results": { "type": "integer", "minimum": 1, "maximum": 500, "default": 30, "description": "Grupos listados." }
        }),
        read_only(),
    )]
}

pub fn call(name: &str, args: &Value, _agente: &str) -> Option<Result<String, String>> {
    (name == "find_duplicates").then(|| find_duplicates(args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_identical_contents_are_grouped() {
        let dir = std::env::temp_dir().join(format!("buscaultra-duplicados-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Mesmo começo de 64 KB; só o fim difere em `c`.
        let big = |last: u8| [vec![7u8; HEAD_BYTES as usize + 10], vec![last]].concat();
        let files = [("a", big(1)), ("b", big(1)), ("c", big(2)), ("d", b"oi".to_vec()), ("e", b"oi".to_vec()), ("f", b"ei".to_vec())];
        let rows: Vec<Row> = files
            .iter()
            .enumerate()
            .map(|(i, (name, data))| {
                std::fs::write(dir.join(name), data).unwrap();
                Row { name: (*name).into(), path: dir.to_str().unwrap().into(), size: data.len() as u64, modified: 0, created: 10 - i as i64, attrs: 0, is_dir: false }
            })
            .collect();
        let names = |deadline| duplicates(&rows, deadline).iter().map(|g| g.iter().map(|r| r.name.as_str()).collect::<String>()).collect::<Vec<_>>();
        assert_eq!(names(Instant::now() + BUDGET), ["ba", "ed"], "maior desperdício primeiro, mais antigo primeiro no grupo");
        assert!(names(Instant::now()).is_empty(), "sem tempo, nada é dado como igual sem ler");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
