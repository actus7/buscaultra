//! Registro do servidor MCP do BuscaUltra (`bu mcp`) nos agentes de IA do usuário.
//!
//! Cada agente guarda os servidores MCP num arquivo de configuração global do
//! usuário. Aqui só a entrada `buscaultra` é criada ou removida; o resto do
//! arquivo é preservado. Arquivo que não dá para ler (ex.: JSON com comentários)
//! gera erro em vez de ser sobrescrito.

use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Map, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

pub const SERVER_NAME: &str = "buscaultra";

#[derive(Clone, Copy)]
enum Format {
    /// `{ "<chave>": { "buscaultra": { ... } } }`
    Json { key: &'static str, typed: bool },
    /// `[mcp_servers.buscaultra]` no config.toml do Codex
    CodexToml,
}

#[derive(Clone, Copy)]
enum Base {
    Home,
    AppData,
}

struct Spec {
    id: &'static str,
    name: &'static str,
    base: Base,
    /// Pasta cuja existência indica que o agente está instalado.
    marker: &'static str,
    /// Arquivo de configuração, relativo à base.
    file: &'static str,
    format: Format,
}

const SPECS: &[Spec] = &[
    Spec { id: "claude-code", name: "Claude Code", base: Base::Home, marker: ".claude", file: ".claude.json", format: Format::Json { key: "mcpServers", typed: true } },
    Spec { id: "claude-desktop", name: "Claude Desktop", base: Base::AppData, marker: "Claude", file: r"Claude\claude_desktop_config.json", format: Format::Json { key: "mcpServers", typed: false } },
    Spec { id: "cursor", name: "Cursor", base: Base::Home, marker: ".cursor", file: r".cursor\mcp.json", format: Format::Json { key: "mcpServers", typed: false } },
    Spec { id: "vscode", name: "VS Code (Copilot)", base: Base::AppData, marker: r"Code\User", file: r"Code\User\mcp.json", format: Format::Json { key: "servers", typed: true } },
    Spec { id: "windsurf", name: "Windsurf", base: Base::Home, marker: r".codeium\windsurf", file: r".codeium\windsurf\mcp_config.json", format: Format::Json { key: "mcpServers", typed: false } },
    Spec { id: "gemini", name: "Gemini CLI", base: Base::Home, marker: ".gemini", file: r".gemini\settings.json", format: Format::Json { key: "mcpServers", typed: false } },
    Spec { id: "codex", name: "Codex CLI", base: Base::Home, marker: ".codex", file: r".codex\config.toml", format: Format::CodexToml },
];

#[derive(Debug, Clone, Serialize)]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    /// O agente parece instalado nesta conta.
    pub detected: bool,
    /// A entrada do BuscaUltra já está na configuração.
    pub installed: bool,
    pub config_path: String,
}

fn base_dir(base: Base) -> Option<PathBuf> {
    let var = match base {
        Base::Home => "USERPROFILE",
        Base::AppData => "APPDATA",
    };
    std::env::var_os(var).map(PathBuf::from)
}

fn paths(spec: &Spec) -> Option<(PathBuf, PathBuf)> {
    if matches!(spec.format, Format::CodexToml) {
        if let Some(base) = std::env::var_os("CODEX_HOME").filter(|dir| !dir.is_empty()) {
            let base = PathBuf::from(base);
            return Some((base.clone(), base.join("config.toml")));
        }
    }
    let base = base_dir(spec.base)?;
    Some((base.join(spec.marker), base.join(spec.file)))
}

fn spec(id: &str) -> io::Result<&'static Spec> {
    SPECS.iter().find(|s| s.id == id).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("agente desconhecido: {id}")))
}

/// Nome do produto de um agente conhecido.
pub fn name_of(id: &str) -> Option<&'static str> {
    SPECS.iter().find(|s| s.id == id).map(|s| s.name)
}

/// Ids dos agentes conhecidos (também o nome normalizado usado nas permissões).
pub fn ids() -> impl Iterator<Item = &'static str> {
    SPECS.iter().map(|s| s.id)
}

/// Todos os agentes conhecidos, com detecção e estado da instalação.
pub fn list() -> Vec<AgentInfo> {
    SPECS
        .iter()
        .filter_map(|s| {
            let (marker, file) = paths(s)?;
            Some(AgentInfo {
                id: s.id.into(),
                name: s.name.into(),
                detected: marker.exists(),
                installed: is_installed(s.format, &file),
                config_path: file.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// Registra `<bu_exe> mcp` no agente `id`.
pub fn install(id: &str, bu_exe: &Path) -> io::Result<()> {
    let s = spec(id)?;
    let (_, file) = paths(s).ok_or_else(|| io::Error::other("pasta do usuário não encontrada"))?;
    let exe = bu_exe.to_string_lossy();
    match s.format {
        Format::Json { key, typed } => edit_json(&file, key, Some(server_entry(&exe, typed))),
        Format::CodexToml => edit_toml(&file, Some(&exe)),
    }
}

/// Remove a entrada do BuscaUltra do agente `id` (não faz nada se não existir).
pub fn uninstall(id: &str) -> io::Result<()> {
    let s = spec(id)?;
    let Some((_, file)) = paths(s) else { return Ok(()) };
    if !file.exists() {
        return Ok(());
    }
    match s.format {
        Format::Json { key, .. } => edit_json(&file, key, None),
        Format::CodexToml => edit_toml(&file, None),
    }
}

/// Configuração JSON para colar em agentes não listados.
pub fn snippet(bu_exe: &Path) -> String {
    let cfg = json!({ "mcpServers": { SERVER_NAME: server_entry(&bu_exe.to_string_lossy(), false) } });
    serde_json::to_string_pretty(&cfg).unwrap_or_default()
}

fn server_entry(exe: &str, typed: bool) -> Value {
    let mut m = Map::new();
    if typed {
        m.insert("type".into(), json!("stdio"));
    }
    m.insert("command".into(), json!(exe));
    m.insert("args".into(), json!(["mcp"]));
    Value::Object(m)
}

fn is_installed(format: Format, file: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    match format {
        Format::Json { key, .. } => serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
            .ok()
            .and_then(|v| v.get(key)?.get(SERVER_NAME).cloned())
            .is_some(),
        Format::CodexToml => text.trim_start_matches('\u{feff}').parse::<DocumentMut>().ok().is_some_and(|doc| {
            doc.get("mcp_servers").and_then(Item::as_table_like).and_then(|servers| servers.get(SERVER_NAME)).is_some()
        }),
    }
}

fn read_or_empty(file: &Path) -> io::Result<String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

fn edit_json(file: &Path, key: &str, entry: Option<Value>) -> io::Result<()> {
    let text = read_or_empty(file)?;
    let mut root: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("não foi possível ler {} ({e}); edite-o manualmente", file.display()))
        })?
    };
    let obj = root.as_object_mut().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{} não é um objeto JSON", file.display())))?;
    match entry {
        Some(entry) => {
            let servers = obj.entry(key).or_insert_with(|| json!({}));
            let servers = servers.as_object_mut().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("\"{key}\" em {} não é um objeto", file.display())))?;
            servers.insert(SERVER_NAME.into(), entry);
        }
        None => {
            let Some(servers) = obj.get_mut(key).and_then(Value::as_object_mut) else { return Ok(()) };
            if servers.remove(SERVER_NAME).is_none() {
                return Ok(());
            }
        }
    }
    let mut out = serde_json::to_string_pretty(&root).map_err(io::Error::other)?;
    out.push('\n');
    write_atomic(file, &text, &out)
}

fn edit_toml(file: &Path, executable: Option<&str>) -> io::Result<()> {
    let text = read_or_empty(file)?;
    let mut doc = text.trim_start_matches('\u{feff}').parse::<DocumentMut>().map_err(|e| {
        io::Error::new(io::ErrorKind::InvalidData, format!("não foi possível ler {} ({e}); edite-o manualmente", file.display()))
    })?;
    if executable.is_some() && !doc.contains_key("mcp_servers") {
        doc.insert("mcp_servers", Item::Table(Table::new()));
    }
    let Some(servers) = doc.get_mut("mcp_servers") else { return Ok(()) };
    let servers = servers.as_table_like_mut().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "mcp_servers precisa ser uma tabela TOML"))?;
    if let Some(exe) = executable {
        // O Codex usa "url" para selecionar o transporte HTTP.
        if !servers.contains_key(SERVER_NAME) {
            servers.insert(SERVER_NAME, Item::Table(Table::new()));
        }
        let server = servers.get_mut(SERVER_NAME).and_then(Item::as_table_like_mut)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "mcp_servers.buscaultra precisa ser uma tabela TOML"))?;
        let mut args = Array::new();
        args.push("mcp");
        server.remove("url");
        server.insert("command", value(exe));
        server.insert("args", value(args));
    } else if servers.remove(SERVER_NAME).is_none() {
        return Ok(());
    }
    write_atomic(file, &text, &doc.to_string())
}

fn write_atomic(file: &Path, original: &str, text: &str) -> io::Result<()> {
    if original == text { return Ok(()); }
    // Config em symlink (dotfiles): grava no alvo, sem trocar o link por um arquivo comum.
    let target;
    let file = if std::fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) {
        target = std::fs::canonicalize(file)?;
        target.as_path()
    } else {
        file
    };
    let dir = file.parent().ok_or_else(|| io::Error::other("caminho inválido"))?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    io::Write::write_all(&mut tmp, text.as_bytes())?;
    tmp.as_file().sync_all()?;
    if read_or_empty(file)? != original {
        return Err(io::Error::other("o arquivo de configuração mudou. Tente novamente."));
    }
    tmp.persist(file).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_section_is_replaced_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let src = "model = 'x'\n\n[mcp_servers.\"buscaultra\"]\ncommand = 'a'\n\n[mcp_servers.buscaultra.env]\nA = '1'\n[mcp_servers.outro]\ncommand = 'b'\n";
        std::fs::write(&file, src).unwrap();
        let exe = r"C:\O'Brien\bu.exe";
        edit_toml(&file, Some(exe)).unwrap();
        let doc = std::fs::read_to_string(&file).unwrap().parse::<DocumentMut>().unwrap();
        assert_eq!(doc["mcp_servers"][SERVER_NAME]["command"].as_str(), Some(exe));
        assert_eq!(doc["mcp_servers"][SERVER_NAME]["env"]["A"].as_str(), Some("1"));
        edit_toml(&file, None).unwrap();
        assert!(!is_installed(Format::CodexToml, &file));
        assert!(std::fs::read_to_string(&file).unwrap().contains("[mcp_servers.outro]\ncommand = 'b'"));
    }

    #[test]
    fn json_edit_preserves_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("mcp.json");
        std::fs::write(&f, r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#).unwrap();
        edit_json(&f, "mcpServers", Some(server_entry(r"C:\bu.exe", false))).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["buscaultra"]["command"], r"C:\bu.exe");
        assert!(is_installed(Format::Json { key: "mcpServers", typed: false }, &f));
        edit_json(&f, "mcpServers", None).unwrap();
        assert!(!is_installed(Format::Json { key: "mcpServers", typed: false }, &f));
        // JSON com comentários não é sobrescrito
        std::fs::write(&f, "{ // comentário\n}").unwrap();
        assert!(edit_json(&f, "mcpServers", Some(json!({}))).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ // comentário\n}");
    }
}
