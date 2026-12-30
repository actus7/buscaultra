//! Ferramentas de código do `bu mcp`: o serviço acha os candidatos (nome,
//! pasta e trigramas de conteúdo, sempre em dia pelo USN Journal) e este
//! processo, que roda como o próprio usuário, lê e analisa só esses arquivos.

pub mod access;
pub mod actions;
pub mod disk;
pub mod duplicates;
pub mod project;
pub mod symbols;
pub mod system;
pub mod text;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use buscaultra_code::ignore::{self, Rules};
use buscaultra_core::protocol::{Client, Request, Response, SearchParams, MAX_ROWS};
use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::{Row, SortField};
use serde_json::{json, Value};

/// Extensões com análise sintática (as do `buscaultra_code::lang`).
pub const CODE_EXT: &str = "ext:rs;ts;mts;cts;tsx;js;mjs;cjs;jsx;py;pyi;cs;go;java";
/// Teto de pastas ignoradas que viram exclusão na própria consulta.
const MAX_EXCLUSIONS: usize = 200;

pub fn connect() -> Result<Client, String> {
    Client::connect(Duration::from_secs(3))
        .map_err(|e| format!("Serviço BuscaUltra indisponível ({e}). Abra o BuscaUltra ou reinstale o serviço."))
}

/// Pedido ao serviço numa conexão nova, com as falhas já em texto.
pub fn service(request: &Request) -> Result<Response, String> {
    match connect()?.call(request) {
        Ok(Response::Error { message }) => Err(message),
        Ok(Response::Failed { error }) => Err(error.detail),
        Ok(response) => Ok(response),
        // O serviço fecha a conexão quando não conhece o pedido.
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Err("O serviço do BuscaUltra não conhece este pedido; atualize-o.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Err("O serviço demorou demais; a operação pode ainda estar em andamento.".into()),
        Err(e) => Err(format!("Falha de comunicação com o serviço: {e}")),
    }
}

/// Lista de textos não vazios (`paths`, `folders`...). Ausente = `None`.
pub fn list_arg(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    let bad = || format!("{key} precisa ser uma lista de textos não vazios");
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|item| item.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(bad))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
    }
}

/// Um dos valores de `options`; ausente = `None`.
pub fn choice<'a>(args: &'a Value, key: &str, options: &[&str]) -> Result<Option<&'a str>, String> {
    match text_arg(args, key)? {
        "" => Ok(None),
        value if options.contains(&value) => Ok(Some(value)),
        value => Err(format!("{key} inválido: \"{value}\" (use {})", options.join(", "))),
    }
}

/// Definição de ferramenta sem repetir o esqueleto do JSON. `annotations` vem de [`read_only`] ou [`acts`].
pub fn tool(name: &str, title: &str, description: &str, required: &[&str], properties: Value, annotations: Value) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": { "type": "object", "required": required, "properties": properties },
        "annotations": annotations,
    })
}

/// Annotations de uma ação.
pub fn acts(destructive: bool) -> Value {
    json!({ "readOnlyHint": false, "destructiveHint": destructive, "openWorldHint": false })
}

pub fn flag(args: &Value, key: &str) -> Result<bool, String> {
    flag_or(args, key, false)
}

pub fn flag_or(args: &Value, key: &str, default: bool) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| format!("{key} precisa ser um booleano")),
    }
}

pub fn text_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(v) => v.as_str().map(str::trim).ok_or_else(|| format!("{key} precisa ser um texto")),
    }
}

pub fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    Some(text_arg(args, key)?).filter(|s| !s.is_empty()).ok_or_else(|| format!("informe {key}"))
}

pub fn number(args: &Value, key: &str, default: usize, range: std::ops::RangeInclusive<usize>) -> Result<usize, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_u64().map(|n| n as usize).filter(|n| range.contains(n)).ok_or_else(|| {
            format!("{key} precisa ser um inteiro entre {} e {}", range.start(), range.end())
        }),
    }
}

/// Assinatura do despacho de um módulo: `None` quando a ferramenta não é dele.
type Chamada = fn(&str, &Value, &str) -> Option<Result<String, String>>;

struct Modulo {
    nomes: &'static [&'static str],
    definicoes: fn() -> Vec<Value>,
    chamar: Chamada,
}

/// Cada ferramenta do `bu mcp` mora no módulo do seu assunto. Ao criar um módulo novo, registre-o aqui.
const MODULOS: &[Modulo] = &[
    Modulo { nomes: project::NOMES, definicoes: project::definitions, chamar: project::call },
    Modulo { nomes: symbols::NOMES, definicoes: symbols::definitions, chamar: symbols::call },
    Modulo { nomes: text::NOMES, definicoes: text::definitions, chamar: text::call },
    Modulo { nomes: disk::NOMES, definicoes: disk::definitions, chamar: disk::call },
    Modulo { nomes: duplicates::NOMES, definicoes: duplicates::definitions, chamar: duplicates::call },
    Modulo { nomes: system::NOMES, definicoes: system::definitions, chamar: system::call },
    Modulo { nomes: actions::NOMES, definicoes: actions::definitions, chamar: actions::call },
];

/// Definições MCP de todos os módulos, na ordem deles.
pub fn definitions() -> Vec<Value> {
    MODULOS.iter().flat_map(|m| (m.definicoes)()).collect()
}

/// Executa `name` no módulo que a declara (pela lista `nomes`); `None` se nenhum a conhece.
pub fn call(name: &str, args: &Value, agente: &str) -> Option<Result<String, String>> {
    MODULOS.iter().find(|m| m.nomes.contains(&name)).and_then(|m| (m.chamar)(name, args, agente))
}

/// Nomes de todas as ferramentas, na ordem dos módulos (para o teste da lista).
#[cfg(test)]
pub fn nomes() -> Vec<&'static str> {
    MODULOS.iter().flat_map(|m| m.nomes.iter().copied()).collect()
}

/// Propriedade `project` (pasta absoluta) das ferramentas de código.
pub fn project_prop() -> Value {
    json!({ "type": "string", "description": "Pasta do projeto (caminho absoluto); uma subpasta restringe a busca a ela." })
}

/// Propriedade `respect_gitignore`.
pub fn gitignore_prop() -> Value {
    json!({ "type": "boolean", "default": true, "description": "Pular o que o .gitignore ignora." })
}

/// Annotations de ferramenta só de leitura.
pub fn read_only() -> Value {
    json!({ "readOnlyHint": true, "openWorldHint": false })
}

/// `folder` e `content` viram o filtro da busca (mesma sintaxe que a interface usa).
pub fn filter_of(folder: &str, content: &str) -> Result<Option<String>, String> {
    let mut parts = Vec::new();
    if !content.is_empty() {
        parts.push(format!("content:\"{}\"", content.replace('"', "\"\"")));
    }
    if !folder.is_empty() {
        if folder.contains('"') {
            return Err("folder não pode conter aspas".into());
        }
        // Barra final: casa com o que está DENTRO da pasta, não com "projetos-antigos".
        parts.push(format!("\"{}\\\"", folder.trim_end_matches(['\\', '/'])));
    }
    Ok((!parts.is_empty()).then(|| parts.join(" ")))
}

/// "2026-12-03 15:08" no fuso local.
pub fn local_time(ms: i64, seconds: bool) -> String {
    let fmt = if seconds { "%Y-%m-%d %H:%M:%S" } else { "%Y-%m-%d %H:%M" };
    jiff::Timestamp::from_millisecond(ms)
        .ok()
        .filter(|_| ms != 0)
        .map(|d| d.to_zoned(jiff::tz::TimeZone::system()).strftime(fmt).to_string())
        .unwrap_or_default()
}

/// Uma busca no serviço, página por página na mesma conexão (o serviço guarda o
/// resultado e só fatia). `keep` decide cada linha; devolver `false` em `more` para.
pub struct Query<'a> {
    pub query: String,
    pub filter: Option<String>,
    pub sort: SortField,
    pub descending: bool,
    pub cap: usize,
    pub more: &'a dyn Fn(&Row) -> bool,
}

impl Query<'_> {
    pub fn new(query: impl Into<String>, filter: Option<String>) -> Self {
        Query { query: query.into(), filter, sort: SortField::Path, descending: false, cap: 20_000, more: &|_| true }
    }

    /// Linhas e total que o serviço encontrou.
    pub fn run(&self, client: &mut Client) -> Result<(Vec<Row>, usize), String> {
        let mut rows = Vec::new();
        let mut total;
        let mut offset = 0;
        let mut snapshot = None;
        loop {
            let count = MAX_ROWS.min(self.cap - offset);
            let params = SearchParams {
                query: self.query.clone(),
                filter_query: self.filter.clone(),
                options: SearchOptions::default(),
                sort: self.sort,
                descending: self.descending,
                then_by: Vec::new(),
                offset,
                count,
                snapshot: snapshot.take(),
                cancel_key: None,
                skip_missing: true,
            };
            let page = match client.call(&Request::Search(params)).map_err(|e| e.to_string())? {
                Response::Search(page) => page,
                Response::Error { message } => return Err(format!("Consulta inválida: {message}")),
                _ => return Err("Resposta inesperada do serviço".into()),
            };
            total = page.total;
            offset += count;
            snapshot = Some(page.snapshot).filter(|s| !s.is_empty());
            for row in page.rows {
                if !(self.more)(&row) {
                    return Ok((rows, total));
                }
                rows.push(row);
            }
            if offset >= total || offset >= self.cap {
                return Ok((rows, total));
            }
        }
    }
}

/// Pasta que o agente informou, a raiz do repositório e as regras do `.gitignore`.
pub struct Project {
    /// Raiz (com `.git`); os caminhos da saída são relativos a ela.
    pub root: String,
    /// Onde buscar (a pasta informada, dentro da raiz).
    pub scope: String,
    pub rules: Rules,
    /// Pastas ignoradas mais altas: excluídas já na consulta ao serviço.
    pub exclusions: String,
}

impl Project {
    /// Como [`Project::load`], reaproveitando por alguns segundos (agentes fazem várias chamadas seguidas).
    pub fn open(client: &mut Client, path: &str, gitignore: bool) -> Result<Arc<Self>, String> {
        type Cached = (String, bool, Instant, Arc<Project>);
        static LAST: Mutex<Option<Cached>> = Mutex::new(None);
        const FRESH: Duration = Duration::from_secs(30);
        let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((p, g, at, project)) = last.as_ref() {
            if p == path && *g == gitignore && at.elapsed() < FRESH {
                return Ok(project.clone());
            }
        }
        let project = Arc::new(Self::load(client, path, gitignore)?);
        *last = Some((path.to_owned(), gitignore, Instant::now(), project.clone()));
        Ok(project)
    }

    /// `path`: pasta (ou arquivo) absoluta. Com `gitignore`, aplica as regras do repositório.
    fn load(client: &mut Client, path: &str, gitignore: bool) -> Result<Self, String> {
        let p = Path::new(path.trim().trim_matches('"'));
        if !p.is_absolute() {
            return Err(format!("project precisa ser um caminho absoluto (recebido: {path})"));
        }
        let scope: PathBuf = if p.is_file() { p.parent().unwrap_or(p).to_path_buf() } else { p.to_path_buf() };
        if !scope.is_dir() {
            return Err(format!("pasta não encontrada: {}", scope.display()));
        }
        let root = ignore::project_root(&scope);
        let (root_s, scope_s) = (root.to_string_lossy().into_owned(), scope.to_string_lossy().into_owned());
        if !gitignore {
            return Ok(Project { root: root_s, scope: scope_s, rules: Rules::none(), exclusions: String::new() });
        }
        let (found, _) = Query::new("\".gitignore\" arquivo:", filter_of(&root_s, "")?).run(client)?;
        let files = found.iter().filter(|r| r.name.eq_ignore_ascii_case(".gitignore")).map(|r| PathBuf::from(r.full_path()));
        let rules = Rules::new(&root, files);
        // Pastas ignoradas cujo pai não é ignorado: viram `!"pasta\"` na consulta.
        let (dirs, _) = Query { cap: 100_000, ..Query::new("pasta:", filter_of(&scope_s, "")?) }.run(client)?;
        let mut tops: Vec<String> = Vec::new();
        for d in &dirs {
            let full = d.full_path();
            if rules.ignored(&full, true) && !tops.iter().any(|t| ignore::relative(&full, t).is_some()) {
                tops.push(full);
            }
        }
        tops.sort_by_key(String::len);
        let exclusions = tops.iter().take(MAX_EXCLUSIONS).filter(|t| !t.contains('"')).map(|t| format!(" !\"{t}\\\"")).collect();
        Ok(Project { root: root_s, scope: scope_s, rules, exclusions })
    }

    /// Caminho relativo à raiz (para a saída).
    pub fn rel<'a>(&self, full: &'a str) -> &'a str {
        ignore::relative(full, &self.root).filter(|r| !r.is_empty()).unwrap_or(full)
    }

    /// Arquivos do escopo que casam com `extra` (sintaxe do BuscaUltra) e, se
    /// houver, contêm `content`; sem os ignorados. Devolve também se cortou no teto.
    pub fn files(&self, client: &mut Client, extra: &str, content: &str, sort: SortField, cap: usize) -> Result<(Vec<Row>, bool), String> {
        let mut q = Query::new(format!("arquivo: {extra}{}", self.exclusions), filter_of(&self.scope, content)?);
        q.sort = sort;
        q.cap = cap;
        let (rows, total) = q.run(client)?;
        let cut = total > rows.len();
        Ok((rows.into_iter().filter(|r| !self.rules.ignored(&r.full_path(), false)).collect(), cut))
    }
}

impl Project {
    /// Arquivos alterados desde `from_ms`, do mais recente ao mais antigo.
    pub fn recent(&self, client: &mut Client, from_ms: i64, max: usize) -> Result<Vec<Row>, String> {
        let newer = |r: &Row| r.modified >= from_ms;
        let mut q = Query::new(format!("arquivo:{}", self.exclusions), filter_of(&self.scope, "")?);
        q.sort = SortField::Modified;
        q.descending = true;
        q.cap = 100_000;
        q.more = &newer;
        let (rows, _) = q.run(client)?;
        Ok(rows.into_iter().filter(|r| !self.rules.ignored(&r.full_path(), false)).take(max).collect())
    }
}

/// Aplica `f` a cada item em paralelo (threads da máquina), mantendo a ordem.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(items.len().max(1));
    let chunk = items.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let handles: Vec<_> = items.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_module_declares_exactly_its_tools() {
        for m in MODULOS {
            let defs = (m.definicoes)();
            let names: Vec<&str> = defs.iter().filter_map(|d| d["name"].as_str()).collect();
            assert_eq!(names, m.nomes);
        }
    }

    #[test]
    fn every_tool_declares_its_hints() {
        for def in definitions() {
            let ann = &def["annotations"];
            assert!(ann["readOnlyHint"].is_boolean(), "{}: falta readOnlyHint", def["name"]);
            if ann["readOnlyHint"] == false {
                assert!(ann["destructiveHint"].is_boolean(), "{}: ação sem destructiveHint explícito", def["name"]);
            }
        }
    }

    #[test]
    fn folder_and_content_become_the_filter() {
        assert_eq!(filter_of("", "").unwrap(), None);
        assert_eq!(filter_of(r"C:\Users\ana\", "").unwrap().as_deref(), Some(r#""C:\Users\ana\""#));
        assert_eq!(filter_of(r"C:\Users\ana", r#"diz "oi""#).unwrap().as_deref(), Some(r#"content:"diz ""oi""" "C:\Users\ana\""#));
        assert!(filter_of(r#"C:\a"b"#, "").is_err());
    }

    #[test]
    fn parallel_map_keeps_order() {
        let v: Vec<usize> = (0..1000).collect();
        assert_eq!(par_map(&v, |x| x * 2), v.iter().map(|x| x * 2).collect::<Vec<_>>());
        assert!(par_map(&Vec::<usize>::new(), |x| *x).is_empty());
    }

    #[test]
    fn numbers_are_validated() {
        let args = serde_json::json!({ "n": 5, "big": 99, "s": "x" });
        assert_eq!(number(&args, "n", 1, 1..=10), Ok(5));
        assert_eq!(number(&args, "missing", 7, 1..=10), Ok(7));
        assert!(number(&args, "big", 1, 1..=10).is_err());
        assert!(number(&args, "s", 1, 1..=10).is_err());
        assert!(required(&args, "missing").is_err());
    }
}
