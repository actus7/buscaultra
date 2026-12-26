//! `bu mcp`: servidor MCP (Model Context Protocol) via stdio para agentes de IA.
//!
//! JSON-RPC 2.0, uma mensagem por linha em stdin/stdout. Cada chamada de
//! ferramenta abre uma conexão nova com o serviço (sobrevive a reinícios dele).

use std::io::{BufRead, Read, Write};

use buscaultra_core::index::Method;
use buscaultra_core::protocol::{Request, Response, SearchParams, StatusResponse, VolumeState, VolumeStatus, MAX_ROWS};
use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::SortField;
use serde_json::{json, Value};

use crate::tools::{self, connect, filter_of, flag, flag_or, text_arg, Project};

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_RESULTS: usize = 100;
const MAX_RESULTS: usize = 1000;
const MAX_MESSAGE_BYTES: u64 = 1 << 20;

const INSTRUCTIONS: &str = "BuscaUltra indexa todos os arquivos dos discos NTFS (MFT + USN Journal, sempre em dia) e o conteúdo dos arquivos de texto. Para código, as ferramentas analisam com tree-sitter (Rust, TypeScript/TSX, JavaScript, Python, C#, Go, Java) só os arquivos que o índice aponta: respostas precisas em qualquer projeto, sem indexar nada. Fluxo para mudar um sistema: project_overview (mapa) -> find_symbol (onde está definido) -> find_references (quem usa) ou impact (raio de impacto) -> file_outline (esqueleto antes de ler o arquivo inteiro) -> grep (texto com linhas) -> editar -> recent_changes (conferir o que mudou). Prefira estas ferramentas a varrer diretórios (dir /s, Get-ChildItem -Recurse, find, glob) ou a ler arquivos inteiros. project é um caminho absoluto; .gitignore é respeitado. Para espaço em disco: disk_usage (o que ocupa) e find_junk (o que dá para liberar); nenhuma ferramenta apaga arquivos.";

const QUERY_HELP: &str = "Consulta na sintaxe do BuscaUltra. Exemplos: \
`relatorio final` (nome contém as duas palavras), `foto | imagem` (OU), `!temp` (NÃO), `*.pdf` ou `ext:pdf;docx` (extensão), \
`\"nota fiscal\"` (texto exato), `C:\\Users\\ projeto` (texto com \\ casa com o caminho), `parent:C:\\Downloads` (só filhos diretos), \
`path:backup` (procura no caminho também), `pasta:` / `arquivo:` (só pastas / só arquivos), `size:>100mb`, `size:1mb..10mb`, \
`dm:hoje`, `dm:ultimos7dias`, `dm:2024`, `dc:31/12/2023` (modificado/criado), `regex:^IMG_\\d+`, `content:\"senha\" ext:txt` \
(busca dentro dos arquivos, mais lento), `dupe:` (nomes duplicados), `depth:2`.";

pub fn run() -> std::io::Result<()> {
    let mut stdin = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = stdin.by_ref().take(MAX_MESSAGE_BYTES + 1).read_until(b'\n', &mut line)?;
        if read == 0 { break; }
        if read as u64 > MAX_MESSAGE_BYTES {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "mensagem MCP grande demais"));
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let reply = match serde_json::from_slice::<Value>(&line) {
            Ok(Value::Array(batch)) if batch.is_empty() => Some(error(Value::Null, -32600, "requisição vazia")),
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.iter().filter_map(handle).collect();
                (!replies.is_empty()).then(|| Value::Array(replies))
            }
            Ok(msg) => handle(&msg),
            Err(e) => Some(error(Value::Null, -32700, &format!("JSON inválido: {e}"))),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut out, &reply)?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}

/// Trata uma mensagem; `None` para notificações (sem `id`) e respostas.
fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    if !msg.is_object() || msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || id.as_ref().is_some_and(|id| !(id.is_string() || id.is_number() || id.is_null()))
    {
        return Some(error(Value::Null, -32600, "requisição JSON-RPC inválida"));
    }
    if id.is_some() && msg.get("method").is_none() && (msg.get("result").is_some() ^ msg.get("error").is_some()) {
        return None;
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return Some(error(id.unwrap_or(Value::Null), -32600, "método JSON-RPC ausente ou inválido"));
    };
    let id = id?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
            ok(id, json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "buscaultra", "title": "BuscaUltra", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(error(id, -32602, "arguments precisa ser um objeto"));
            }
            let result = match name {
                "search_files" => search_files(&args),
                "index_status" => index_status(),
                "project_overview" => tools::project::project_overview(&args),
                "find_symbol" => tools::symbols::find_symbol(&args),
                "find_references" => tools::symbols::find_references(&args),
                "impact" => tools::symbols::impact(&args),
                "file_outline" => tools::symbols::file_outline(&args),
                "grep" => tools::text::grep(&args),
                "recent_changes" => tools::project::recent_changes(&args),
                "disk_usage" => tools::disk::disk_usage(&args),
                "find_junk" => tools::disk::find_junk(&args),
                _ => return Some(error(id, -32602, &format!("ferramenta desconhecida: {name}"))),
            };
            ok(id, match result {
                Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            })
        }
        _ => error(id, -32601, &format!("método não suportado: {method}")),
    })
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tools() -> Value {
    let project = json!({ "type": "string", "description": "Pasta do projeto (caminho absoluto); uma subpasta restringe a busca a ela." });
    let gitignore = json!({ "type": "boolean", "default": true, "description": "Pular o que o .gitignore ignora." });
    let read_only = json!({ "readOnlyHint": true, "openWorldHint": false });
    json!([
        {
            "name": "search_files",
            "title": "Buscar arquivos e pastas",
            "description": format!("Busca instantânea por nome/caminho em todo o computador (índice do BuscaUltra). \
Retorna uma linha por item: caminho completo, tamanho em bytes (ou <pasta>) e data de modificação. {QUERY_HELP}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Consulta de nome/caminho (veja a descrição da ferramenta). Pode ficar vazia se usar folder ou content." },
                    "folder": { "type": "string", "description": "Só itens dentro desta pasta (e subpastas), ex.: C:\\Users\\ana\\Documentos." },
                    "content": { "type": "string", "description": "Texto que precisa aparecer DENTRO dos arquivos (mais lento; combine com folder ou extensão)." },
                    "project": { "type": "string", "description": "Como folder, mas pula o que o .gitignore do repositório ignora." },
                    "max_results": { "type": "integer", "minimum": 1, "maximum": MAX_RESULTS, "default": DEFAULT_RESULTS },
                    "sort": { "type": "string", "enum": ["name", "path", "size", "extension", "modified", "created"], "default": "name" },
                    "descending": { "type": "boolean", "default": false, "description": "Ordem decrescente (ex.: sort=modified + descending=true para os mais recentes)." },
                    "match_case": { "type": "boolean", "default": false },
                    "whole_word": { "type": "boolean", "default": false },
                    "match_path": { "type": "boolean", "default": false, "description": "Casar os termos com o caminho completo, não só o nome." },
                    "regex": { "type": "boolean", "default": false, "description": "A consulta inteira é uma expressão regular." }
                }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        },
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
        {
            "name": "grep",
            "title": "Buscar texto com linhas",
            "description": "Linhas que contêm um texto ou regex em todos os arquivos de texto do projeto, com número da linha e contexto. \
O índice de conteúdo escolhe os arquivos antes de ler: rápido mesmo em projetos grandes.",
            "inputSchema": { "type": "object", "required": ["pattern", "project"], "properties": {
                "pattern": { "type": "string" },
                "project": project,
                "regex": { "type": "boolean", "default": false },
                "case_sensitive": { "type": "boolean", "default": false },
                "whole_word": { "type": "boolean", "default": false },
                "context": { "type": "integer", "minimum": 0, "maximum": 5, "default": 0, "description": "Linhas antes e depois." },
                "ext": { "type": "string", "description": "Só estas extensões, ex.: \"rs;ts\"." },
                "max_matches": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 100 },
                "max_per_file": { "type": "integer", "minimum": 1, "maximum": 500, "default": 20 },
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
        {
            "name": "index_status",
            "title": "Estado do índice",
            "description": "Volumes indexados, método (MFT em tempo real ou varredura), estado e número de itens. Use se uma busca parecer incompleta.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        }
    ])
}

fn search_files(args: &Value) -> Result<String, String> {
    let mut client = connect()?;
    let project = match text_arg(args, "project")? {
        "" => None,
        p => Some(Project::open(&mut client, p, flag_or(args, "respect_gitignore", true)?)?),
    };
    let regex = flag(args, "regex")?;
    let folder = project.as_ref().map_or(text_arg(args, "folder")?, |p| p.scope.as_str());
    let query = match &project {
        // Regex: a consulta inteira é a expressão; as exclusões ficam para o filtro depois.
        Some(p) if !regex => format!("{}{}", text_arg(args, "query")?, p.exclusions),
        _ => text_arg(args, "query")?.to_owned(),
    };
    let filter_query = filter_of(folder, text_arg(args, "content")?)?;
    if query.trim().is_empty() && filter_query.is_none() {
        return Err("informe query, folder ou content".into());
    }
    let limit = match args.get("max_results") {
        None => DEFAULT_RESULTS,
        Some(value) => value.as_u64().filter(|&n| (1..=MAX_RESULTS as u64).contains(&n))
            .ok_or("max_results precisa ser um inteiro entre 1 e 1000")? as usize,
    };
    let sort: SortField = match args.get("sort") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| "sort inválido: use name, path, size, extension, modified ou created")?,
        None => SortField::Name,
    };
    let params = SearchParams {
        query,
        filter_query,
        options: SearchOptions {
            match_case: flag(args, "match_case")?,
            whole_word: flag(args, "whole_word")?,
            match_path: flag(args, "match_path")?,
            regex,
        },
        sort,
        descending: flag(args, "descending")?,
        then_by: Vec::new(),
        offset: 0,
        count: limit.min(MAX_ROWS),
        snapshot: None,
        cancel_key: None,
        skip_missing: true,
    };
    match client.call(&Request::Search(params)).map_err(|e| e.to_string())? {
        Response::Search(mut page) => {
            if let Some(p) = &project {
                page.rows.retain(|r| !p.rules.ignored(&r.full_path(), r.is_dir));
            }
            let mut text = if page.total > page.rows.len() {
                format!("{} resultados (mostrando {}; refine a consulta ou aumente max_results)\n", page.total, page.rows.len())
            } else {
                format!("{} resultados\n", page.total)
            };
            for r in &page.rows {
                let size = if r.is_dir { "<pasta>".to_owned() } else { r.size.to_string() };
                let date = tools::local_time(r.modified, false);
                text.push_str(&format!("{}\t{size}\t{date}\n", r.full_path()));
            }
            Ok(text)
        }
        Response::Error { message } => Err(format!("Consulta inválida: {message}")),
        _ => Err("Resposta inesperada do serviço".into()),
    }
}

fn index_status() -> Result<String, String> {
    match connect()?.call(&Request::Status).map_err(|e| e.to_string())? {
        Response::Status(s) => Ok(status_text(&s)),
        Response::Error { message } => Err(message),
        _ => Err("Resposta inesperada do serviço".into()),
    }
}

/// "C: · NTFS · tempo real (MFT) · pronto · 4431181 itens".
fn volume_line(v: &VolumeStatus) -> String {
    let method = if v.method == Method::Mft { "tempo real (MFT)" } else { "varredura" };
    let state = match v.state {
        VolumeState::Ready => "pronto".to_string(),
        VolumeState::Scanning => "indexando".to_string(),
        VolumeState::Error => format!("erro: {}", v.error.as_deref().unwrap_or("desconhecido")),
    };
    [v.root.as_str(), v.filesystem.as_str(), method, &state, &format!("{} itens", v.entries)]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn status_text(s: &StatusResponse) -> String {
    let mut text = format!("BuscaUltra {} · {} itens indexados\n", s.version, s.total);
    for v in &s.volumes {
        text.push_str(&volume_line(v));
        text.push('\n');
    }
    if let Some(c) = &s.content {
        let pct = (c.indexed * 100).checked_div(c.indexed + c.pending).unwrap_or(100);
        text.push_str(&if c.ready {
            format!("Conteúdo: pronto ({} arquivos)\n", c.indexed)
        } else {
            format!("Conteúdo: {pct}% indexado ({} arquivos, {} na fila); content: sem folder pode ser parcial\n", c.indexed, c.pending)
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_and_tool_listing() {
        let init = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let list = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["search_files", "project_overview", "find_symbol", "find_references", "impact", "file_outline", "grep", "recent_changes", "disk_usage", "find_junk", "index_status"]);
        let bad = handle(&json!({"jsonrpc":"2.0","id":3,"method":"nada"})).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
        let missing = handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_files","arguments":{}}})).unwrap();
        assert_eq!(missing["result"]["isError"], true);
    }

    #[test]
    fn status_lines_are_readable() {
        let v = VolumeStatus {
            root: "C:".into(),
            label: String::new(),
            filesystem: "NTFS".into(),
            method: Method::Mft,
            state: VolumeState::Ready,
            entries: 42,
            scan_ms: 0,
            error: None,
        };
        assert_eq!(volume_line(&v), "C: · NTFS · tempo real (MFT) · pronto · 42 itens");
    }
}
