//! `find_symbol`, `find_references`, `impact` e `file_outline`.
//!
//! Candidatos pelo índice de conteúdo (`content:"nome"`), depois tree-sitter
//! só nesses arquivos: preciso e sem indexar o projeto.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use buscaultra_code::grep::{self, Options};
use buscaultra_code::lang::Lang;
use buscaultra_code::tags::{self, Parsed};
use buscaultra_core::protocol::Client;
use buscaultra_core::search::SortField;
use serde_json::Value;

use super::{connect, flag_or, number, par_map, required, text_arg, Project, CODE_EXT};

/// Teto de arquivos analisados por consulta.
const MAX_FILES: usize = 5000;

/// Um arquivo lido e, se for de uma linguagem conhecida, analisado.
pub struct Source {
    pub path: String,
    pub parsed: Option<Parsed>,
    /// Texto, quando não há análise (para busca de linhas).
    pub text: Option<String>,
}

pub fn load(paths: &[String]) -> Vec<Source> {
    par_map(paths, |path| {
        let text = grep::read_text(Path::new(path));
        match (Lang::from_path(Path::new(path)), text) {
            (Some(lang), Some(t)) => Source { path: path.clone(), parsed: tags::parse(lang, t), text: None },
            (None, text) => Source { path: path.clone(), parsed: None, text },
            (Some(_), None) => Source { path: path.clone(), parsed: None, text: None },
        }
    })
}

/// Arquivos do projeto que contêm `needle` (e `also`, se houver), filtrados pelo índice de conteúdo.
fn candidates(client: &mut Client, project: &Project, needle: &str, also: Option<&str>, code_only: bool) -> Result<(Vec<String>, bool), String> {
    let mut extra = if code_only { CODE_EXT.to_owned() } else { String::new() };
    if let Some(also) = also {
        extra.push_str(&format!(" content:\"{also}\""));
    }
    let (rows, cut) = project.files(client, &extra, needle, SortField::Path, MAX_FILES)?;
    let mut paths: Vec<String> = rows.iter().map(|r| r.full_path()).collect();
    // Código de produção antes dos testes: com teto, os chamadores reais aparecem primeiro.
    paths.sort_by_key(|p| is_test(p));
    Ok((paths, cut))
}

fn is_test(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    [r"\test\", r"\tests\", r"\__tests__\", r"\spec\", ".test.", ".spec.", "_test.", r"\test_"].iter().any(|t| p.contains(t))
}

fn project_arg(client: &mut Client, args: &Value) -> Result<std::sync::Arc<Project>, String> {
    Project::open(client, required(args, "project")?, flag_or(args, "respect_gitignore", true)?)
}

/// Nome com `*` vira regex (sem diferenciar maiúsculas); sem `*`, comparação exata.
type NameTest = Box<dyn Fn(&str) -> bool>;

fn name_matcher(name: &str) -> Result<NameTest, String> {
    if !name.contains('*') {
        let exact = name.to_owned();
        return Ok(Box::new(move |n| n == exact));
    }
    let src = format!("^{}$", name.split('*').map(regex::escape).collect::<Vec<_>>().join(".*"));
    let re = regex::RegexBuilder::new(&src).case_insensitive(true).build().map_err(|e| e.to_string())?;
    Ok(Box::new(move |n| re.is_match(n)))
}

/// Maior trecho sem `*` (o que o índice consegue filtrar).
fn longest_literal(name: &str) -> &str {
    name.split('*').max_by_key(|s| s.len()).unwrap_or("")
}

pub fn find_symbol(args: &Value) -> Result<String, String> {
    let name = required(args, "name")?;
    let kind = text_arg(args, "kind")?.to_ascii_lowercase();
    let max = number(args, "max_results", 50, 1..=500)?;
    let needle = longest_literal(name);
    if needle.chars().count() < 2 {
        return Err("name precisa ter ao menos 2 caracteres fora do *".into());
    }
    let wanted = name_matcher(name)?;
    let mut client = connect()?;
    let project = project_arg(&mut client, args)?;
    let (paths, cut) = candidates(&mut client, &project, needle, None, true)?;
    let sources = load(&paths);
    let mut out = Vec::new();
    for src in &sources {
        let Some(p) = &src.parsed else { continue };
        for s in p.symbols.iter().filter(|s| wanted(&s.name) && (kind.is_empty() || s.kind.starts_with(&kind))) {
            out.push(format!("{}:{}  {}  {}", project.rel(&src.path), s.line, s.kind, s.signature));
        }
    }
    let mut text = match out.len() {
        0 => format!("Nenhuma definição de \"{name}\" em {} arquivos de código que citam o nome.\n", paths.len()),
        n => format!("{n} definição(ões) de \"{name}\"\n"),
    };
    for line in out.iter().take(max) {
        text.push_str(line);
        text.push('\n');
    }
    if out.len() > max {
        let _ = writeln!(text, "… mais {}; aumente max_results ou use kind", out.len() - max);
    }
    if cut {
        text.push_str("Aviso: candidatos demais; restrinja project a uma subpasta.\n");
    }
    Ok(text)
}

/// Referências de `name` num conjunto de fontes: (arquivo, linha, tipo, quem contém, texto).
pub struct Within {
    pub name: String,
    pub kind: String,
    /// Classe/interface dona, quando é um método.
    pub owner: Option<String>,
}

pub struct Ref {
    pub path: String,
    pub line: usize,
    pub kind: String,
    /// Definição que contém a referência.
    pub within: Option<Within>,
    pub text: String,
}

fn references_in(sources: &[Source], name: &str) -> (Vec<Ref>, Vec<(String, usize)>) {
    let word = grep::matcher(name, Options { case: true, whole_word: true, regex: false }).ok();
    let mut refs = Vec::new();
    let mut defs = Vec::new();
    for src in sources {
        if let Some(p) = &src.parsed {
            defs.extend(p.symbols.iter().filter(|s| s.name == name).map(|s| (src.path.clone(), s.line)));
            refs.extend(p.references(name).into_iter().map(|r| Ref {
                path: src.path.clone(),
                line: r.line,
                within: r.enclosing.map(|i| Within {
                    name: p.symbols[i].name.clone(),
                    kind: p.symbols[i].kind.clone(),
                    owner: p.owner(i).map(|o| o.name.clone()),
                }),
                kind: r.kind,
                text: r.text,
            }));
        } else if let (Some(t), Some(re)) = (&src.text, &word) {
            refs.extend(grep::search(t, re, 0, 50).into_iter().map(|h| Ref {
                path: src.path.clone(),
                line: h.line,
                kind: "texto".into(),
                within: None,
                text: h.lines.into_iter().next().map(|l| l.1).unwrap_or_default(),
            }));
        }
    }
    (refs, defs)
}

fn check_identifier(name: &str) -> Result<(), String> {
    if name.chars().count() < 2 || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') {
        return Err("name precisa ser um identificador (letras, dígitos, _), com 2+ caracteres".into());
    }
    Ok(())
}

pub fn find_references(args: &Value) -> Result<String, String> {
    let name = required(args, "name")?;
    check_identifier(name)?;
    let max = number(args, "max_results", 200, 1..=2000)?;
    let code_only = flag_or(args, "code_only", false)?;
    let mut client = connect()?;
    let project = project_arg(&mut client, args)?;
    let (paths, cut) = candidates(&mut client, &project, name, None, code_only)?;
    let (refs, defs) = references_in(&load(&paths), name);

    let files: BTreeMap<&str, Vec<&Ref>> = refs.iter().fold(BTreeMap::new(), |mut m, r| {
        m.entry(r.path.as_str()).or_default().push(r);
        m
    });
    let mut text = format!("{} referência(s) de \"{name}\" em {} arquivo(s)", refs.len(), files.len());
    if !defs.is_empty() {
        let at: Vec<String> = defs.iter().take(5).map(|(p, l)| format!("{}:{l}", project.rel(p))).collect();
        let more = if defs.len() > 5 { format!(" e mais {}", defs.len() - 5) } else { String::new() };
        let _ = write!(text, "; definido em {}{more}", at.join(", "));
    }
    text.push('\n');
    let mut shown = 0;
    for (path, list) in &files {
        if shown >= max {
            break;
        }
        let _ = writeln!(text, "{}", project.rel(path));
        for r in list.iter().take(max - shown) {
            let within = r.within.as_ref().map(|w| format!(" em {} {}", w.kind, w.name)).unwrap_or_default();
            let _ = writeln!(text, "  {} {}{within}: {}", r.line, r.kind, r.text);
            shown += 1;
        }
    }
    if refs.len() > shown {
        let _ = writeln!(text, "… mais {}; aumente max_results ou restrinja project", refs.len() - shown);
    }
    if cut {
        text.push_str("Aviso: candidatos demais; restrinja project a uma subpasta.\n");
    }
    Ok(text)
}

pub fn impact(args: &Value) -> Result<String, String> {
    let name = required(args, "name")?;
    check_identifier(name)?;
    let depth = number(args, "depth", 2, 1..=4)?;
    let max_nodes = number(args, "max_nodes", 80, 5..=500)?;
    let mut client = connect()?;
    let project = project_arg(&mut client, args)?;

    // (nível, quem é afetado, por qual símbolo, (arquivo, linha))
    let mut rows: Vec<(usize, String, String, (String, usize))> = Vec::new();
    let mut seen: HashSet<String> = HashSet::from([format!("None.{name}")]);
    let mut files: HashSet<String> = HashSet::new();
    // (símbolo, classe dona): método só é procurado em arquivos que citam a classe.
    let mut level: Vec<(String, Option<String>)> = vec![(name.to_owned(), None)];
    let mut cut = false;
    'levels: for d in 1..=depth {
        let mut next = Vec::new();
        for (target, owner) in &level {
            let (paths, c) = candidates(&mut client, &project, target, owner.as_deref(), true)?;
            cut |= c;
            let (refs, _) = references_in(&load(&paths), target);
            for r in refs {
                files.insert(r.path.clone());
                let at = (project.rel(&r.path).to_owned(), r.line);
                let who = match &r.within {
                    Some(w) => match &w.owner {
                        Some(o) => format!("{} {o}.{}", w.kind, w.name),
                        None => format!("{} {}", w.kind, w.name),
                    },
                    None => "(nível do arquivo)".into(),
                };
                rows.push((d, who, format!("{target} ({})", r.kind), at));
                if let Some(w) = r.within {
                    if seen.insert(format!("{:?}.{}", w.owner, w.name)) {
                        next.push((w.name, w.owner));
                    }
                }
                if rows.len() >= max_nodes {
                    cut = true;
                    break 'levels;
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    let mut text = format!("Impacto de \"{name}\" (profundidade {depth}): {} ponto(s) em {} arquivo(s)\n", rows.len(), files.len());
    // Mesmo afetado, mesmo símbolo e mesmo arquivo numa linha só: `arquivo:45,108`.
    let mut i = 0;
    while i < rows.len() {
        let (d, who, via, (file, _)) = &rows[i];
        let same = rows[i..].iter().take_while(|r| (&r.0, &r.1, &r.2, &r.3 .0) == (d, who, via, file)).count();
        let lines: Vec<String> = rows[i..i + same].iter().map(|r| r.3 .1.to_string()).collect();
        let _ = writeln!(text, "{}{who} → usa {via}  {file}:{}", "  ".repeat(*d - 1), lines.join(","));
        i += same;
    }
    if cut {
        text.push_str("Corte: limite atingido; aumente max_nodes ou reduza depth.\n");
    }
    text.push_str("Ligação por nome (sem resolver tipos); métodos só em arquivos que citam a classe dona.\n");
    Ok(text)
}

pub fn file_outline(args: &Value) -> Result<String, String> {
    let path = required(args, "path")?;
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(format!("path precisa ser um caminho absoluto (recebido: {path})"));
    }
    let lang = Lang::from_path(p).ok_or("linguagem sem análise (Rust, TS/TSX, JS, Python, C#, Go, Java); use grep")?;
    let text = grep::read_text(p).ok_or_else(|| format!("não foi possível ler {path} como texto"))?;
    let lines = text.lines().count();
    let parsed = tags::parse(lang, text).ok_or("falha ao analisar o arquivo")?;
    let mut out = format!("{path} · {} · {lines} linhas · {} definições\n", lang.name(), parsed.symbols.len());
    for (i, s) in parsed.symbols.iter().enumerate() {
        let depth = parsed.symbols[..i].iter().filter(|o| o.range.start <= s.range.start && s.range.end <= o.range.end).count();
        let _ = writeln!(out, "{}{}-{} {} {}", "  ".repeat(depth), s.start_line, s.end_line, s.kind, s.signature);
    }
    Ok(out)
}

use serde_json::json;

/// Ferramentas deste módulo (o teste em `tools/mod.rs` confere contra as definições).
pub const NOMES: &[&str] = &["find_symbol", "find_references", "impact", "file_outline"];

pub fn definitions() -> Vec<serde_json::Value> {
    let project = super::project_prop();
    let gitignore = super::gitignore_prop();
    let read_only = super::read_only();
    let serde_json::Value::Array(defs) = json!([
        {
            "name": "find_symbol",
            "title": "Onde está definido",
            "description": "Definições (função, método, classe, interface, módulo...) com arquivo:linha, tipo e assinatura, via tree-sitter. \
Rust, TypeScript/TSX, JavaScript, Python, C#, Go e Java.",
            "inputSchema": { "type": "object", "required": ["name", "project"], "properties": {
                "name": { "type": "string", "description": "Nome exato (diferencia maiúsculas) ou com * (ex.: run_*, *Service)." },
                "project": project,
                "kind": { "type": "string", "description": "Filtra pelo tipo: function, method, class, interface, module, macro, constant..." },
                "max_results": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50 },
                "respect_gitignore": gitignore
            } },
            "annotations": read_only
        },
        {
            "name": "find_references",
            "title": "Quem usa",
            "description": "Todas as ocorrências de um identificador no projeto, agrupadas por arquivo, com a linha, o tipo (call, implementation, use) \
e a função/classe que contém cada uma. Ignora comentários e textos no código; em arquivos sem análise (Markdown, JSON, YAML, TOML...) \
lista as linhas como \"texto\". Use antes de alterar ou renomear algo.",
            "inputSchema": { "type": "object", "required": ["name", "project"], "properties": {
                "name": { "type": "string", "description": "Identificador exato." },
                "project": project,
                "code_only": { "type": "boolean", "default": false, "description": "Só arquivos de código (sem docs e configurações)." },
                "max_results": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 200 },
                "respect_gitignore": gitignore
            } },
            "annotations": read_only
        },
        {
            "name": "impact",
            "title": "Raio de impacto",
            "description": "Quem é afetado ao mudar um símbolo: quem o usa, quem usa esses, e assim por diante (por nome, sem resolver tipos). \
Mostra a árvore de chamadores com arquivo:linha.",
            "inputSchema": { "type": "object", "required": ["name", "project"], "properties": {
                "name": { "type": "string", "description": "Identificador exato." },
                "project": project,
                "depth": { "type": "integer", "minimum": 1, "maximum": 4, "default": 2 },
                "max_nodes": { "type": "integer", "minimum": 5, "maximum": 500, "default": 80 },
                "respect_gitignore": gitignore
            } },
            "annotations": read_only
        },
        {
            "name": "file_outline",
            "title": "Esqueleto do arquivo",
            "description": "Definições de um arquivo de código, aninhadas, com linhas de início e fim e assinatura. Custa uma fração de ler o arquivo; \
use para decidir que trecho ler.",
            "inputSchema": { "type": "object", "required": ["path"], "properties": {
                "path": { "type": "string", "description": "Caminho absoluto do arquivo." }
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
        "find_symbol" => find_symbol(args),
        "find_references" => find_references(args),
        "impact" => impact(args),
        "file_outline" => file_outline(args),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_names() {
        let m = name_matcher("run_*").unwrap();
        assert!(m("run_elevated") && m("RUN_x") && !m("xrun_y"));
        let exact = name_matcher("Slot").unwrap();
        assert!(exact("Slot") && !exact("slot"));
        assert_eq!(longest_literal("*_elevated*"), "_elevated");
        assert!(check_identifier("ClientSlot").is_ok());
        assert!(check_identifier("a b").is_err());
        assert!(is_test(r"c:\p\__tests__\a.ts") && is_test(r"c:\p\src\a.test.ts") && is_test(r"c:\p\tests\test_x.py"));
        assert!(!is_test(r"c:\p\src\attestation.rs"));
    }

    #[test]
    fn outline_nests_methods() {
        let dir = std::env::temp_dir().join(format!("bu-outline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.rs");
        std::fs::write(&file, "struct S;\nimpl S {\n    fn go(&self) {}\n}\nfn main() {}\n").unwrap();
        let out = file_outline(&serde_json::json!({ "path": file.to_string_lossy() })).unwrap();
        assert!(out.contains("1-1 class struct S;"), "{out}");
        assert!(out.contains("3-3 method fn go(&self) {}"), "{out}");
        assert!(out.contains("5-5 function fn main() {}"), "{out}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn references_in_code_and_text_files() {
        let sources = vec![
            Source { path: "a.rs".into(), parsed: tags::parse(Lang::Rust, "fn go() {}\nfn main() { go(); }\n".into()), text: None },
            Source { path: "README.md".into(), parsed: None, text: Some("Call go to start.\ngopher\n".into()) },
        ];
        let (refs, defs) = references_in(&sources, "go");
        assert_eq!(defs, vec![("a.rs".to_owned(), 1)]);
        assert_eq!(refs.len(), 2);
        assert_eq!((refs[0].line, refs[0].kind.as_str()), (2, "call"));
        assert_eq!(refs[0].within.as_ref().map(|w| w.name.as_str()), Some("main"));
        assert_eq!((refs[1].path.as_str(), refs[1].kind.as_str()), ("README.md", "texto"));
    }
}
