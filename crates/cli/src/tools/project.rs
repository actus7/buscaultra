//! `project_overview` (mapa do projeto só pelo índice) e `recent_changes`.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use buscaultra_core::search::SortField;
use serde_json::Value;

use super::{connect, flag_or, local_time, number, required, Project};

const MAX_FILES: usize = 300_000;
const MANIFESTS: &[&str] = &[
    "cargo.toml", "package.json", "pnpm-workspace.yaml", "tsconfig.json", "go.mod", "pyproject.toml", "setup.py",
    "requirements.txt", "pom.xml", "build.gradle", "build.gradle.kts", "global.json", "directory.build.props",
    "dockerfile", "docker-compose.yml", "compose.yaml", "makefile", "cmakelists.txt", "deno.json",
];
const MANIFEST_EXT: &[&str] = &["sln", "csproj", "fsproj", "vbproj"];

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map_or_else(|| "(sem extensão)".into(), |(_, e)| e.to_ascii_lowercase())
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", UNITS[u]) }
}

pub fn project_overview(args: &Value) -> Result<String, String> {
    let mut client = connect()?;
    let project = Project::open(&mut client, required(args, "project")?, flag_or(args, "respect_gitignore", true)?)?;
    let (rows, cut) = project.files(&mut client, "", "", SortField::Path, MAX_FILES)?;

    let bytes: u64 = rows.iter().map(|r| r.size).sum();
    let mut text = format!("Projeto {}\n", project.root);
    if project.scope != project.root {
        let _ = writeln!(text, "Escopo {}", project.rel(&project.scope));
    }
    let _ = writeln!(text, "{} arquivos · {}{}", rows.len(), human(bytes), if cut { " (cortado no teto; restrinja o escopo)" } else { "" });

    let mut by_ext: HashMap<String, (usize, u64)> = HashMap::new();
    for r in &rows {
        let e = by_ext.entry(ext_of(&r.name)).or_default();
        e.0 += 1;
        e.1 += r.size;
    }
    let mut exts: Vec<_> = by_ext.into_iter().collect();
    exts.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
    let list: Vec<String> = exts.iter().take(12).map(|(e, (n, b))| format!("{e} {n} ({})", human(*b))).collect();
    let _ = writeln!(text, "\nTipos: {}", list.join(" · "));

    let is_manifest = |name: &str| {
        let n = name.to_ascii_lowercase();
        MANIFESTS.contains(&n.as_str()) || MANIFEST_EXT.contains(&ext_of(&n).as_str())
    };
    let manifest_paths: Vec<String> =
        rows.iter().filter(|r| is_manifest(&r.name)).map(|r| project.rel(&r.full_path()).to_owned()).take(30).collect();
    if !manifest_paths.is_empty() {
        let _ = writeln!(text, "\nManifestos:\n  {}", manifest_paths.join("\n  "));
    }

    // Árvore até 2 níveis, contando os arquivos de cada pasta (recursivo).
    let mut tree: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    let mut loose = 0;
    for r in &rows {
        let rel = project.rel(&r.full_path()).to_owned();
        let parts: Vec<&str> = rel.split('\\').collect();
        if parts.len() < 2 {
            loose += 1;
            continue;
        }
        let top = tree.entry(parts[0].to_owned()).or_default();
        top.0 += 1;
        if parts.len() > 2 {
            *top.1.entry(parts[1].to_owned()).or_default() += 1;
        }
    }
    let _ = writeln!(text, "\nEstrutura (arquivos por pasta):\n  . {loose} na raiz");
    for (dir, (n, subs)) in &tree {
        let _ = writeln!(text, "  {dir}\\ {n}");
        let mut subs: Vec<_> = subs.iter().collect();
        subs.sort_by(|a, b| b.1.cmp(a.1));
        for (sub, m) in subs.iter().take(10) {
            let _ = writeln!(text, "    {sub}\\ {m}");
        }
        if subs.len() > 10 {
            let _ = writeln!(text, "    … mais {} pastas", subs.len() - 10);
        }
    }

    let mut big: Vec<_> = rows.iter().collect();
    big.sort_by_key(|r| std::cmp::Reverse(r.size));
    let _ = writeln!(text, "\nMaiores:");
    for r in big.iter().take(5) {
        let _ = writeln!(text, "  {} {}", project.rel(&r.full_path()), human(r.size));
    }
    big.sort_by_key(|r| std::cmp::Reverse(r.modified));
    let _ = writeln!(text, "\nAlterados por último:");
    for r in big.iter().take(10) {
        let _ = writeln!(text, "  {} {}", project.rel(&r.full_path()), local_time(r.modified, false));
    }
    Ok(text)
}

/// `since`: ISO 8601 ou relativo (`45s`, `30m`, `2h`, `1d`). Devolve ms Unix.
fn since_ms(since: &str, now_ms: i64) -> Result<i64, String> {
    let s = since.trim();
    let bad = || format!("since inválido: \"{s}\" (use 30m, 2h, 1d ou 2026-12-03T15:00)");
    let unit = s.chars().last().filter(char::is_ascii_alphabetic);
    if let (Some(unit), Ok(n)) = (unit, s[..s.len().saturating_sub(1)].trim().parse::<i64>()) {
        let secs = match unit.to_ascii_lowercase() {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => return Err(bad()),
        };
        return Ok(now_ms - n.max(0) * secs * 1000);
    }
    if let Ok(ts) = s.parse::<jiff::Timestamp>() {
        return Ok(ts.as_millisecond());
    }
    let dt: jiff::civil::DateTime = s.parse().map_err(|_| bad())?;
    dt.to_zoned(jiff::tz::TimeZone::system()).map(|z| z.timestamp().as_millisecond()).map_err(|_| bad())
}

pub fn recent_changes(args: &Value) -> Result<String, String> {
    let since = match args.get("since").and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => s,
        _ => "1h",
    };
    let from = since_ms(since, jiff::Timestamp::now().as_millisecond())?;
    let max = number(args, "max_results", 200, 1..=2000)?;
    let mut client = connect()?;
    let project = Project::open(&mut client, required(args, "project")?, flag_or(args, "respect_gitignore", true)?)?;

    let changed = project.recent(&mut client, from, max + 1)?;
    let mut text = format!("{} arquivo(s) alterado(s) desde {}\n", changed.len().min(max), local_time(from, true));
    for r in changed.iter().take(max) {
        let _ = writeln!(text, "{}  {}  {}", local_time(r.modified, true), r.size, project.rel(&r.full_path()));
    }
    if changed.len() > max {
        text.push_str("… há mais; aumente max_results ou use um since mais recente\n");
    }
    Ok(text)
}

use serde_json::json;

/// Ferramentas deste módulo (o teste em `tools/mod.rs` confere contra as definições).
pub const NOMES: &[&str] = &["project_overview", "recent_changes"];

pub fn definitions() -> Vec<serde_json::Value> {
    let project = super::project_prop();
    let gitignore = super::gitignore_prop();
    let read_only = super::read_only();
    let serde_json::Value::Array(defs) = json!([
        {
            "name": "project_overview",
            "title": "Mapa do projeto",
            "description": "Mapa de um projeto em milissegundos, só pelo índice: tipos de arquivo, manifestos (Cargo.toml, package.json, *.csproj...), \
estrutura de pastas em 2 níveis com contagens, maiores e alterados por último. Comece por aqui num projeto desconhecido.",
            "inputSchema": { "type": "object", "required": ["project"], "properties": {
                "project": project,
                "respect_gitignore": gitignore
            } },
            "annotations": read_only
        },
        {
            "name": "recent_changes",
            "title": "O que mudou",
            "description": "Arquivos do projeto alterados desde um momento, do mais recente ao mais antigo (pelo USN Journal, em tempo real). \
Use depois de editar ou de um build para conferir tudo o que foi tocado.",
            "inputSchema": { "type": "object", "required": ["project"], "properties": {
                "project": project,
                "since": { "type": "string", "default": "1h", "description": "Relativo (30m, 2h, 1d) ou data/hora ISO (2026-12-03T15:00)." },
                "max_results": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 200 },
                "respect_gitignore": gitignore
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
        "project_overview" => project_overview(args),
        "recent_changes" => recent_changes(args),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_accepts_relative_and_absolute() {
        let now = 10_000_000_000;
        assert_eq!(since_ms("30m", now), Ok(now - 30 * 60 * 1000));
        assert_eq!(since_ms("2h", now), Ok(now - 2 * 3_600_000));
        assert_eq!(since_ms("1d", now), Ok(now - 86_400_000));
        assert_eq!(since_ms("2026-12-03T15:00:00Z", now), Ok(1_796_310_000_000));
        assert!(since_ms("2026-12-03T15:00", now).is_ok());
        assert!(since_ms("ontem", now).is_err());
        assert!(since_ms("5x", now).is_err());
    }

    #[test]
    fn sizes_and_extensions() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(ext_of("Main.RS"), "rs");
        assert_eq!(ext_of(".gitignore"), "(sem extensão)");
        assert_eq!(ext_of("Makefile"), "(sem extensão)");
    }
}
