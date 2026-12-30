//! Ações sobre serviços do Windows, conexões, inicialização, índice e recursos do BuscaUltra.
//! Quase tudo pelo serviço, que confere o alvo e recusa o que é essencial ao Windows.

use std::net::SocketAddr;

use buscaultra_core::privileged::{ServiceOp, ServiceStartKind};
use buscaultra_core::protocol::{Request, Response};
use buscaultra_sys::startup::{self, StartupCollector};
use buscaultra_view::action_text::action_error;
use serde_json::{json, Value};

use super::Acao;
use crate::tools::system::services;
use crate::tools::{choice, flag, list_arg, required, service, text_arg};

pub const SERVICE_ACTIONS: &[&str] = &["start", "stop", "restart", "automatic", "automatic_delayed", "manual", "disabled"];
pub const FEATURES: &[&str] = &["task_manager", "admin_startup", "sensor_driver"];
const INDEX_LISTS: &[&str] = &["excluded_drives", "folders", "exclude_paths"];
const INDEX_FLAGS: &[&str] = &["include_removable", "exclude_hidden", "exclude_system"];

pub fn control_service(args: &Value) -> Result<Acao, String> {
    let name = required(args, "name")?;
    let action = choice(args, "action", SERVICE_ACTIONS)?.ok_or("informe action")?.to_owned();
    let found = services()?.into_iter().find(|s| s.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("Serviço não encontrado: {name}"))?;
    let name = found.name;
    let request = match (serde_json::from_value::<ServiceOp>(json!(action)), serde_json::from_value::<ServiceStartKind>(json!(action))) {
        (Ok(op), _) => Request::ControlService { name: name.clone(), op },
        (_, Ok(start)) => Request::ServiceStartType { name: name.clone(), start },
        _ => return Err(format!("action inválida: {action}")),
    };
    let resumo = format!("Serviço {} ({name}): {action}", found.display_name);
    Ok(Acao::new(resumo, json!({ "name": name, "action": action }), move || {
        service(&request)?;
        Ok(format!("Feito: {name}, {action}."))
    }))
}

pub fn close_connection(args: &Value) -> Result<Acao, String> {
    let address = |key: &str| required(args, key)?.parse::<SocketAddr>().map_err(|_| format!("{key} inválido (use ip:porta, ex.: 203.0.113.5:443)"));
    let (local, remote) = (address("local")?, address("remote")?);
    let alvo = json!({ "local": local.to_string(), "remote": remote.to_string() });
    Ok(Acao::new(format!("Fechar a conexão {local} -> {remote}"), alvo, move || {
        service(&Request::CloseConnection {
            local_address: local.ip().to_string(),
            local_port: local.port(),
            remote_address: remote.ip().to_string(),
            remote_port: remote.port(),
        })?;
        Ok("Conexão fechada.".into())
    }))
}

pub fn startup_item(args: &Value) -> Result<Acao, String> {
    let (name, source) = (required(args, "name")?, text_arg(args, "source")?);
    if args.get("enabled").is_none() {
        return Err("informe enabled".into());
    }
    let enabled = flag(args, "enabled")?;
    let mut found: Vec<_> = StartupCollector.sample().into_iter().filter(|e| e.name.eq_ignore_ascii_case(name) && (source.is_empty() || e.source.id() == source)).collect();
    let entry = match found.len() {
        0 => return Err(format!("Item de inicialização não encontrado: {name}")),
        1 => found.remove(0),
        _ => return Err(format!("Há mais de um item chamado {name}; informe source: {}", found.iter().map(|e| e.source.id()).collect::<Vec<_>>().join(", "))),
    };
    let source = entry.source.id();
    let resumo = format!("{} na inicialização do Windows: {} ({source})", if enabled { "Ligar" } else { "Desligar" }, entry.name);
    let alvo = json!({ "name": entry.name, "source": source, "command": entry.command, "enabled": enabled });
    Ok(Acao::new(resumo, alvo, move || {
        if entry.source.is_machine_wide() {
            service(&Request::SetStartup { name: entry.name.clone(), source: source.into(), enabled })?;
        } else {
            startup::set_enabled(&entry, enabled).map_err(action_error)?;
        }
        Ok(format!("{}: {}.", if enabled { "Ligado" } else { "Desligado" }, entry.name))
    }))
}

pub fn rescan(_args: &Value) -> Result<Acao, String> {
    Ok(Acao::new("Refazer o índice de arquivos do zero", json!({}), || {
        service(&Request::Rescan)?;
        Ok("Reindexação iniciada; acompanhe com index_status.".into())
    }))
}

/// Só os campos enviados, já com os tipos conferidos.
fn index_changes(args: &Value) -> Result<serde_json::Map<String, Value>, String> {
    let mut changes = serde_json::Map::new();
    for key in args.as_object().into_iter().flat_map(|o| o.keys()) {
        let value = match key.as_str() {
            k if INDEX_LISTS.contains(&k) => list_arg(args, k)?.map(|v| json!(v)),
            k if INDEX_FLAGS.contains(&k) => Some(json!(flag(args, k)?)),
            _ => return Err(format!("campo desconhecido: {key}")),
        };
        changes.extend(value.map(|v| (key.clone(), v)));
    }
    if changes.is_empty() { Err("informe ao menos um campo para mudar".into()) } else { Ok(changes) }
}

pub fn index_settings(args: &Value) -> Result<Acao, String> {
    let changes = index_changes(args)?;
    let alvo = Value::Object(changes.clone());
    Ok(Acao::new(format!("Mudar a configuração do índice: {alvo}"), alvo, move || {
        let Response::Config { config } = service(&Request::GetConfig)? else {
            return Err("Resposta inesperada do serviço".into());
        };
        let mut merged = json!(config);
        for (key, value) in changes {
            merged[key.as_str()] = value;
        }
        let config = serde_json::from_value(merged).map_err(|e| format!("Configuração inválida: {e}"))?;
        service(&Request::SetConfig { config })?;
        Ok("Configuração do índice salva; vale em alguns segundos.".into())
    }))
}

pub fn app_feature(args: &Value) -> Result<Acao, String> {
    let feature = choice(args, "feature", FEATURES)?.ok_or("informe feature")?.to_owned();
    if args.get("enabled").is_none() {
        return Err("informe enabled".into());
    }
    let enabled = flag(args, "enabled")?;
    let (request, what) = match (feature.as_str(), enabled) {
        ("task_manager", true) => (Request::TaskManagerEnable, "Substituir o Gerenciador de Tarefas pelo BuscaUltra"),
        ("task_manager", false) => (Request::TaskManagerDisable, "Restaurar o Gerenciador de Tarefas do Windows"),
        ("admin_startup", true) => (Request::AdminStartupEnable, "Iniciar o BuscaUltra como administrador, sem UAC"),
        ("admin_startup", false) => (Request::AdminStartupDisable, "Deixar de iniciar o BuscaUltra como administrador"),
        ("sensor_driver", true) => (Request::DriverInstall, "Baixar e instalar o driver de sensores PawnIO (roda no kernel)"),
        _ => return Err("O driver de sensores só pode ser removido em Aplicativos instalados, no Windows.".into()),
    };
    Ok(Acao::new(what, json!({ "feature": feature, "enabled": enabled }), move || {
        service(&request)?;
        Ok("Feito. Confira com app_settings.".into())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sent_index_fields_change_and_unknown_ones_are_refused() {
        let changes = index_changes(&json!({ "exclude_paths": ["*\\node_modules"], "exclude_hidden": true })).unwrap();
        assert_eq!(Value::Object(changes), json!({ "exclude_paths": ["*\\node_modules"], "exclude_hidden": true }));
        assert!(index_changes(&json!({ "exclude_path": [] })).is_err(), "erro de digitação não passa calado");
        assert!(index_changes(&json!({ "exclude_hidden": "sim" })).is_err());
        assert_eq!(index_changes(&json!({ "folders": [] })).unwrap()["folders"], json!([]), "lista vazia limpa");
    }

    #[test]
    fn addresses_need_ip_and_port() {
        assert!(close_connection(&json!({ "local": "10.0.0.1:5000", "remote": "203.0.113.5:443" })).is_ok());
        assert!(close_connection(&json!({ "local": "10.0.0.1", "remote": "203.0.113.5:443" })).is_err());
    }

    #[test]
    fn sensor_driver_can_only_be_installed() {
        assert!(app_feature(&json!({ "feature": "sensor_driver", "enabled": true })).is_ok());
        assert!(app_feature(&json!({ "feature": "sensor_driver", "enabled": false })).is_err());
        assert!(app_feature(&json!({ "feature": "task_manager" })).is_err(), "enabled é obrigatório");
    }
}
