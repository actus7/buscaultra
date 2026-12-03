//! `bu mcp`: servidor MCP (Model Context Protocol) via stdio para agentes de IA.
//!
//! JSON-RPC 2.0, uma mensagem por linha em stdin/stdout. Cada chamada de
//! ferramenta abre uma conexão nova com o serviço (sobrevive a reinícios dele).

use std::io::{BufRead, Read, Write};
use std::time::Duration;

use buscaultra_core::protocol::{Client, Request, Response, SearchParams, MAX_ROWS};
use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::SortField;
use serde_json::{json, Value};

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_RESULTS: usize = 100;
const MAX_RESULTS: usize = 1000;
const MAX_MESSAGE_BYTES: u64 = 1 << 20;

const INSTRUCTIONS: &str = "BuscaUltra indexa todos os arquivos e pastas dos discos NTFS do Windows (MFT + USN Journal) \
e responde em milissegundos. Prefira search_files a varrer diretórios (dir /s, Get-ChildItem -Recurse, find, glob) \
para localizar arquivos por nome, extensão, pasta, tamanho ou data.";

const QUERY_HELP: &str = "Consulta na sintaxe do BuscaUltra (compatível com o Everything). Exemplos: \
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
    json!([
        {
            "name": "search_files",
            "title": "Buscar arquivos e pastas",
            "description": format!("Busca instantânea por nome/caminho em todo o computador (índice do BuscaUltra). \
Retorna uma linha por item: caminho completo, tamanho em bytes (ou <pasta>) e data de modificação. {QUERY_HELP}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Consulta (veja a descrição da ferramenta)." },
                    "max_results": { "type": "integer", "minimum": 1, "maximum": MAX_RESULTS, "default": DEFAULT_RESULTS },
                    "sort": { "type": "string", "enum": ["name", "path", "size", "extension", "modified", "created"], "default": "name" },
                    "descending": { "type": "boolean", "default": false, "description": "Ordem decrescente (ex.: sort=modified + descending=true para os mais recentes)." },
                    "match_case": { "type": "boolean", "default": false },
                    "whole_word": { "type": "boolean", "default": false },
                    "match_path": { "type": "boolean", "default": false, "description": "Casar os termos com o caminho completo, não só o nome." },
                    "regex": { "type": "boolean", "default": false, "description": "A consulta inteira é uma expressão regular." }
                },
                "required": ["query"]
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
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

fn connect() -> Result<Client, String> {
    Client::connect(Duration::from_secs(3))
        .map_err(|e| format!("Serviço BuscaUltra indisponível ({e}). Abra o BuscaUltra ou reinstale o serviço."))
}

fn flag(args: &Value, key: &str) -> Result<bool, String> {
    match args.get(key) {
        Some(value) => value.as_bool().ok_or_else(|| format!("{key} precisa ser um booleano")),
        None => Ok(false),
    }
}

fn search_files(args: &Value) -> Result<String, String> {
    let query = args.get("query").and_then(Value::as_str).ok_or("o parâmetro \"query\" é obrigatório")?;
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
        query: query.to_owned(),
        filter_query: None,
        options: SearchOptions {
            match_case: flag(args, "match_case")?,
            whole_word: flag(args, "whole_word")?,
            match_path: flag(args, "match_path")?,
            regex: flag(args, "regex")?,
        },
        sort,
        descending: flag(args, "descending")?,
        offset: 0,
        count: limit.min(MAX_ROWS),
        snapshot: None,
    };
    match connect()?.call(&Request::Search(params)).map_err(|e| e.to_string())? {
        Response::Search(page) => {
            let mut text = if page.total > page.rows.len() {
                format!("{} resultados (mostrando {}; refine a consulta ou aumente max_results)\n", page.total, page.rows.len())
            } else {
                format!("{} resultados\n", page.total)
            };
            for r in &page.rows {
                let size = if r.is_dir { "<pasta>".to_owned() } else { r.size.to_string() };
                let date = jiff::Timestamp::from_millisecond(r.modified).ok()
                    .filter(|_| r.modified != 0)
                    .map(|d| d.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default();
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
        Response::Status(s) => {
            let mut text = format!("BuscaUltra {} — {} itens indexados\n", s.version, s.total);
            for v in s.volumes {
                text.push_str(&format!("{} {} {:?} {:?} {} itens{}\n", v.root, v.filesystem, v.method, v.state, v.entries, v.error.map(|e| format!(" ({e})")).unwrap_or_default()));
            }
            Ok(text)
        }
        Response::Error { message } => Err(message),
        _ => Err("Resposta inesperada do serviço".into()),
    }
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
        assert_eq!(names, ["search_files", "index_status"]);
        let bad = handle(&json!({"jsonrpc":"2.0","id":3,"method":"nada"})).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
        let missing = handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_files","arguments":{}}})).unwrap();
        assert_eq!(missing["result"]["isError"], true);
    }
}
