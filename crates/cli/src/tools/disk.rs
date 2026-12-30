//! `disk_usage` (tamanho por pasta) e `find_junk` (o que dá para liberar), pelos totais que o
//! serviço já mantém. Só leitura: nenhuma ferramenta daqui apaga nada.

use std::fmt::Write as _;
use std::path::Path;
use std::time::UNIX_EPOCH;

use buscaultra_core::index::{ATTR_COMPRESSED, ATTR_SPARSE};
use buscaultra_core::protocol::{Client, Request, Response, SpaceResponse, MAX_SPACE_BUDGET};
use buscaultra_core::search::SortField;
use buscaultra_core::space::SpaceNode;
use serde_json::Value;

use super::project::human;
use super::{connect, filter_of, local_time, number, required, text_arg, Query};

const MB: u64 = 1 << 20;
/// Itens de uma pasta olhados para saber quando ela foi mexida.
const TOUCH_SAMPLE: usize = 300;
const BIG_FILES: usize = 15;

fn space(client: &mut Client, path: &str) -> Result<SpaceResponse, String> {
    let request = Request::Space { path: path.to_owned(), budget: MAX_SPACE_BUDGET };
    match client.call(&request).map_err(|e| e.to_string())? {
        Response::Space(s) => Ok(s),
        Response::Error { message } => Err(message),
        _ => Err("Resposta inesperada do serviço".into()),
    }
}

pub fn disk_usage(args: &Value) -> Result<String, String> {
    let path = required(args, "path")?;
    let depth = number(args, "depth", 2, 1..=4)?;
    let top = number(args, "max_results", 15, 1..=200)?;
    let s = space(&mut connect()?, path)?;
    let mut text = format!("{}  {} · {} arquivos\n", s.path, human(s.root.size), s.root.files);
    if s.capacity > 0 {
        let _ = writeln!(text, "Unidade: {} livres de {}", human(s.free), human(s.capacity));
    }
    write_level(&mut text, &s.root, depth, top, 1);
    let kinds: Vec<String> = s.categories.iter().map(|c| format!("{} {}", c.category.label(), human(c.size))).collect();
    let _ = writeln!(text, "\nPor tipo: {}", kinds.join(" · "));
    Ok(text)
}

/// Os `top` maiores itens de cada pasta, recuados; o resto vira uma linha de soma.
fn write_level(text: &mut String, node: &SpaceNode, depth: usize, top: usize, level: usize) {
    let indent = "  ".repeat(level);
    for c in node.children.iter().take(top) {
        let mark = if c.dir { "\\" } else { "" };
        let _ = writeln!(text, "{indent}{:>9}  {}{mark}", human(c.size), c.name);
        if depth > 1 {
            write_level(text, c, depth - 1, top, level + 1);
        }
    }
    let shown: u64 = node.children.iter().take(top).map(|c| c.size).sum();
    let left = node.size.saturating_sub(shown);
    if node.dir && left > 0 && !node.children.is_empty() {
        let _ = writeln!(text, "{indent}{:>9}  (demais itens)", human(left));
    }
}

/// Quanto cuidado o item pede.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    /// Um comando ou o próprio programa refaz.
    Rebuildable,
    /// Costuma ser descartável, mas pode ter algo em uso ou que só o usuário conhece.
    Review,
}

/// O que a pasta `path` é, se for descartável. Pastas de projeto só contam com o manifesto ao
/// lado (`exists`): uma pasta qualquer chamada "target" não é saída de compilação.
fn classify(path: &str, exists: &dyn Fn(&str) -> bool) -> Option<(&'static str, Level)> {
    use Level::{Rebuildable, Review};
    let lower = path.to_lowercase();
    let (parent, name) = lower.rsplit_once('\\')?;
    let beside = |file: &str| exists(&format!("{parent}\\{file}"));
    let ends = |tail: &str| lower.ends_with(tail);
    let browser = || lower.contains("\\user data\\") || lower.contains("\\ebwebview\\");
    let found = match name {
        "target" if beside("cargo.toml") => ("compilação Rust, cargo build refaz", Rebuildable),
        "node_modules" if beside("package.json") => ("dependências Node, a instalação refaz", Rebuildable),
        ".next" | ".nuxt" | ".turbo" if beside("package.json") => ("build web, o build refaz", Rebuildable),
        "__pycache__" => ("cache do Python", Rebuildable),
        ".pnpm-store" => ("cache de pacotes do pnpm", Rebuildable),
        "npm-cache" => ("cache de pacotes do npm", Rebuildable),
        "venv" | ".venv" if exists(&format!("{lower}\\pyvenv.cfg")) => ("ambiente Python; confira se há como recriar", Review),
        "cache" | "code cache" | "gpucache" | "cachestorage" | "shadercache" if browser() => {
            ("cache de navegador; feche o programa antes", Review)
        }
        "$recycle.bin" => ("Lixeira", Review),
        "windows.old" => ("Windows anterior; remova pela Limpeza de Disco", Review),
        _ if ends("\\pip\\cache") || ends("\\uv\\cache") => ("cache de pacotes do Python", Rebuildable),
        _ if ends("\\.gradle\\caches") => ("cache do Gradle", Rebuildable),
        _ if ends("\\appdata\\local\\temp") || ends("\\windows\\temp") => ("temporários; pode haver arquivo em uso", Review),
        _ if ends("\\softwaredistribution\\download") => ("downloads do Windows Update", Review),
        _ => return None,
    };
    Some(found)
}

#[derive(Debug, PartialEq, Eq)]
struct Hit {
    path: String,
    size: u64,
    what: &'static str,
    level: Level,
}

/// Percorre a árvore; o que está dentro de um item já apontado não conta de novo.
fn collect(node: &SpaceNode, path: &str, min: u64, exists: &dyn Fn(&str) -> bool, hits: &mut Vec<Hit>) {
    for c in node.children.iter().filter(|c| c.dir && c.size >= min) {
        let path = format!("{path}\\{}", c.name);
        match classify(&path, exists) {
            Some((what, level)) => hits.push(Hit { path, size: c.size, what, level }),
            None => collect(c, &path, min, exists, hits),
        }
    }
}

/// Alteração mais recente em até dois níveis da pasta (amostra), em ms Unix.
fn touched(dir: &Path) -> i64 {
    let list = |p: &Path| std::fs::read_dir(p).into_iter().flatten().flatten().take(TOUCH_SAMPLE);
    let when = |e: &std::fs::DirEntry| {
        let modified = e.metadata().ok()?.modified().ok()?;
        i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
    };
    list(dir)
        .flat_map(|e| {
            let inner = e.file_type().is_ok_and(|t| t.is_dir()).then(|| list(&e.path()).filter_map(|e| when(&e)).max()).flatten();
            [when(&e), inner]
        })
        .flatten()
        .max()
        .unwrap_or(0)
}

/// Unidades e pastas indexadas, quando o agente não diz onde procurar.
fn roots(client: &mut Client) -> Result<Vec<String>, String> {
    match client.call(&Request::Status).map_err(|e| e.to_string())? {
        Response::Status(s) => Ok(s.volumes.into_iter().map(|v| v.root).collect()),
        Response::Error { message } => Err(message),
        _ => Err("Resposta inesperada do serviço".into()),
    }
}

pub fn find_junk(args: &Value) -> Result<String, String> {
    let min = number(args, "min_mb", 100, 1..=1_000_000)? as u64 * MB;
    let max = number(args, "max_results", 40, 1..=500)?;
    let mut client = connect()?;
    let folder = text_arg(args, "path")?;
    let paths = if folder.is_empty() { roots(&mut client)? } else { vec![folder.to_owned()] };
    let mut hits = Vec::new();
    let mut text = String::new();
    for path in &paths {
        match space(&mut client, path) {
            Ok(s) => collect(&s.root, &s.path, min, &|p| Path::new(p).is_file(), &mut hits),
            // Uma unidade fora do ar não esconde o resultado das outras.
            Err(e) => {
                let _ = writeln!(text, "{path}: {e}");
            }
        }
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.size));
    for (level, title) in [(Level::Rebuildable, "Recriável (apagar custa só tempo para refazer)"), (Level::Review, "Revisar antes")] {
        write_hits(&mut text, title, hits.iter().filter(|h| h.level == level).collect(), max);
    }
    let query = Query { sort: SortField::Size, descending: true, cap: BIG_FILES, ..Query::new("arquivo: size:>1gb", filter_of(folder, "")?) };
    let (big, _) = query.run(&mut client)?;
    if !big.is_empty() {
        text.push_str("\nMaiores arquivos (só o usuário sabe se servem):\n");
        for r in &big {
            let sparse = if r.attrs & (ATTR_SPARSE | ATTR_COMPRESSED) != 0 { "  (esparso ou compactado: ocupa menos)" } else { "" };
            let _ = writeln!(text, "  {:>9}  {}  {}{sparse}", human(r.size), local_time(r.modified, false), r.full_path());
        }
    }
    text.push_str("\nNada foi apagado. Confirme cada item com o usuário antes de remover.\n");
    Ok(text)
}

fn write_hits(text: &mut String, title: &str, hits: Vec<&Hit>, max: usize) {
    let total: u64 = hits.iter().map(|h| h.size).sum();
    let _ = writeln!(text, "\n{title}: {} em {} pasta(s)", human(total), hits.len());
    for h in hits.iter().take(max) {
        let date = local_time(touched(Path::new(&h.path)), false);
        let date = if date.is_empty() { String::new() } else { format!(" · mexida em {date}") };
        let _ = writeln!(text, "  {:>9}  {}  {}{date}", human(h.size), h.path, h.what);
    }
    if hits.len() > max {
        let _ = writeln!(text, "  … mais {}; aumente max_results", hits.len() - max);
    }
}

use serde_json::json;

/// Ferramentas deste módulo (o teste em `tools/mod.rs` confere contra as definições).
pub const NOMES: &[&str] = &["disk_usage", "find_junk"];

pub fn definitions() -> Vec<serde_json::Value> {
    let read_only = super::read_only();
    let serde_json::Value::Array(defs) = json!([
        {
            "name": "disk_usage",
            "title": "O que ocupa espaço",
            "description": "Tamanho por pasta de uma unidade ou pasta, na hora e sem varrer o disco: os maiores itens de cada nível, espaço livre e total por tipo. \
Conta o que os arquivos ocupam de verdade (esparsos e compactados valem menos que o tamanho declarado).",
            "inputSchema": { "type": "object", "required": ["path"], "properties": {
                "path": { "type": "string", "description": "Unidade (C:) ou pasta (caminho absoluto)." },
                "depth": { "type": "integer", "minimum": 1, "maximum": 4, "default": 2, "description": "Níveis de pasta." },
                "max_results": { "type": "integer", "minimum": 1, "maximum": 200, "default": 15, "description": "Itens por pasta." }
            } },
            "annotations": read_only
        },
        {
            "name": "find_junk",
            "title": "O que dá para liberar",
            "description": "Pastas que costumam só ocupar espaço, com tamanho e última alteração: o que é recriável (target do Rust, node_modules, \
caches de pacotes...), o que pede revisão (temporários, Lixeira, caches de navegador...) e os maiores arquivos. Só aponta; não apaga nada.",
            "inputSchema": { "type": "object", "properties": {
                "path": { "type": "string", "description": "Unidade ou pasta (caminho absoluto). Sem isso, todas as unidades." },
                "min_mb": { "type": "integer", "minimum": 1, "maximum": 1000000, "default": 100, "description": "Ignorar pastas menores que isto, em MB." },
                "max_results": { "type": "integer", "minimum": 1, "maximum": 500, "default": 40, "description": "Pastas por grupo." }
            } },
            "annotations": read_only
        },
    ]) else {
        return Vec::new();
    };
    defs
}

pub fn call(name: &str, args: &serde_json::Value, _agente: &str) -> Option<Result<String, String>> {
    Some(match name {
        "disk_usage" => disk_usage(args),
        "find_junk" => find_junk(args),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_core::space::Category;

    fn node(name: &str, size: u64, children: Vec<SpaceNode>) -> SpaceNode {
        SpaceNode { name: name.into(), size, files: 1, dir: true, cat: Category::Folder, children, rest: None, hidden: None }
    }

    #[test]
    fn project_folders_need_their_manifest_beside_them() {
        let cargo = |p: &str| p == r"e:\app\cargo.toml";
        assert_eq!(classify(r"E:\app\target", &cargo).map(|(_, l)| l), Some(Level::Rebuildable));
        assert_eq!(classify(r"E:\fotos\target", &cargo), None, "pasta comum com o mesmo nome");
        assert_eq!(classify(r"E:\app\node_modules", &cargo), None);
        assert_eq!(classify(r"E:\app\venv", &cargo), None);
    }

    #[test]
    fn system_and_cache_folders_are_recognized_by_their_path() {
        let none = |_: &str| false;
        for path in [r"C:\Users\ana\AppData\Local\Temp", r"C:\$Recycle.Bin", r"C:\X\User Data\Default\Code Cache"] {
            assert_eq!(classify(path, &none).map(|(_, l)| l), Some(Level::Review), "{path}");
        }
        assert_eq!(classify(r"C:\Users\ana\AppData\Local\uv\cache", &none).map(|(_, l)| l), Some(Level::Rebuildable));
        for path in [r"D:\Fotos\Temp", r"D:\Backup\Cache", "C:"] {
            assert_eq!(classify(path, &none), None, "{path}");
        }
    }

    #[test]
    fn nested_hits_are_counted_once_and_small_ones_are_left_out() {
        let tree = node("E:", 900, vec![node("app", 800, vec![node("node_modules", 700, vec![node("x", 600, vec![node("node_modules", 500, vec![])])])]), node("__pycache__", 5, vec![])]);
        let mut hits = Vec::new();
        collect(&tree, "E:", 10, &|p| p.ends_with("package.json"), &mut hits);
        assert_eq!(hits.iter().map(|h| (h.path.as_str(), h.size)).collect::<Vec<_>>(), [(r"E:\app\node_modules", 700)]);
    }

    #[test]
    fn usage_lists_the_largest_and_sums_the_rest() {
        let tree = node("E:", 100, vec![node("a", 60, vec![node("b", 60, vec![])]), node("c", 30, vec![])]);
        let mut text = String::new();
        write_level(&mut text, &tree, 1, 1, 1);
        assert_eq!(text, "       60 B  a\\\n       40 B  (demais itens)\n");
        text.clear();
        write_level(&mut text, &tree, 2, 5, 1);
        assert!(text.contains("    ") && text.contains("b\\") && text.contains("10 B  (demais itens)"), "{text}");
    }
}
