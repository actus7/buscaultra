//! Ações sobre processos. Primeiro com os direitos do próprio usuário; se o Windows negar, pelo
//! serviço. Os dois conferem PID + horário de criação e recusam processos críticos.

use buscaultra_core::privileged::{PriorityLevel, ProcessRef};
use buscaultra_core::protocol::Request;
use buscaultra_sys::error::SysError;
use buscaultra_sys::launch::{shell_open, split_command};
use buscaultra_sys::process::collect::ProcessCollector;
use buscaultra_sys::process::{PriorityClass, ProcessKey};
use buscaultra_sys::{actions, rules};
use buscaultra_view::action_text::action_error;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use super::Acao;
use crate::tools::system::{find_process, process_arg};
use crate::tools::{choice, flag, required, service};

/// Mesmos nomes de `PriorityLevel` e `PriorityClass` no JSON.
pub const PRIORITIES: &[&str] = &["idle", "below_normal", "normal", "above_normal", "high", "realtime"];

fn with_service(local: Result<(), SysError>, request: Request) -> Result<(), String> {
    match local {
        Err(SysError::AccessDenied) => service(&request).map(drop),
        other => other.map_err(action_error),
    }
}

/// Espera o processo sair: o Windows encerra de forma assíncrona, e o agente age logo em seguida
/// (por exemplo, apagando o arquivo que ele usava).
fn wait_exit(key: ProcessKey) -> Result<(), String> {
    const LIMIT: Duration = Duration::from_secs(5);
    let started = Instant::now();
    loop {
        let procs = ProcessCollector::new().sample().map_err(action_error)?;
        if !procs.iter().any(|p| p.key == key) {
            return Ok(());
        }
        if started.elapsed() > LIMIT {
            return Err("O encerramento foi pedido, mas o processo ainda não saiu; confira com list_processes.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn target(key: ProcessKey) -> ProcessRef {
    ProcessRef { pid: key.pid, birth: key.birth }
}

fn priority(args: &Value) -> Result<Option<(PriorityLevel, PriorityClass)>, String> {
    let parse = |name: &str| Some((serde_json::from_value(json!(name)).ok()?, serde_json::from_value(json!(name)).ok()?));
    choice(args, "priority", PRIORITIES)?.map(|name| parse(name).ok_or_else(|| format!("priority inválida: {name}"))).transpose()
}

pub fn end(args: &Value) -> Result<Acao, String> {
    let p = find_process(&process_arg(args)?)?;
    let tree = flag(args, "tree")?;
    let label = format!("{} (PID {})", p.name, p.key.pid);
    let resumo = format!("Encerrar {label}{}", if tree { " e os processos filhos" } else { "" });
    let alvo = json!({ "name": &*p.name, "pid": p.key.pid, "birth": p.key.birth, "tree": tree });
    let key = p.key;
    Ok(Acao::new(resumo, alvo, move || {
        let request = Request::Terminate { target: target(key), tree };
        if !tree {
            with_service(actions::terminate(key), request)?;
            wait_exit(key)?;
            return Ok(format!("Encerrado: {label}."));
        }
        let done = match actions::terminate_tree(key) {
            Ok(r) => format!("Encerrados: {} processo(s); pulados (protegidos ou já terminados): {}.", r.ended.len(), r.skipped.len()),
            Err(e) => with_service(Err(e), request).map(|()| format!("Encerrado: {label} e filhos."))?,
        };
        wait_exit(key)?;
        Ok(done)
    }))
}

pub fn set(args: &Value) -> Result<Acao, String> {
    let process = process_arg(args)?;
    let priority = priority(args)?;
    let optional = |key: &str| args.get(key).filter(|v| !v.is_null()).map(|_| flag(args, key)).transpose();
    let (efficiency, suspended) = (optional("efficiency")?, optional("suspended")?);
    let mut changes = Vec::new();
    changes.extend(priority.map(|(level, _)| format!("prioridade {}", json!(level).as_str().unwrap_or("?"))));
    changes.extend(efficiency.map(|on| format!("modo de eficiência {}", if on { "ligado" } else { "desligado" })));
    changes.extend(suspended.map(|on| if on { "suspender" } else { "retomar" }.to_owned()));
    if changes.is_empty() {
        return Err("informe priority, efficiency ou suspended".into());
    }
    let p = find_process(&process)?;
    let key = p.key;
    let resumo = format!("Ajustar {} (PID {}): {}", p.name, key.pid, changes.join(", "));
    let alvo = json!({ "name": &*p.name, "pid": key.pid, "birth": key.birth, "changes": changes });
    Ok(Acao::new(resumo, alvo, move || {
        // Eficiência antes da prioridade: ela força a classe ociosa, e a prioridade pedida deve prevalecer.
        if let Some(on) = efficiency {
            with_service(actions::set_efficiency(key, on), Request::Efficiency { target: target(key), on })?;
        }
        if let Some((level, class)) = priority {
            with_service(actions::set_priority(key, class), Request::Priority { target: target(key), level })?;
        }
        if let Some(suspend) = suspended {
            let local = if suspend { actions::suspend(key) } else { actions::resume(key) };
            with_service(local, Request::Suspend { target: target(key), suspend })?;
        }
        Ok(format!("Feito: {}.", changes.join(", ")))
    }))
}

pub fn dump(args: &Value) -> Result<Acao, String> {
    let p = find_process(&process_arg(args)?)?;
    let key = p.key;
    let resumo = format!("Gravar o despejo de memória de {} (PID {})", p.name, key.pid);
    Ok(Acao::new(resumo, json!({ "name": &*p.name, "pid": key.pid, "birth": key.birth }), move || {
        let path = actions::dump_path(key);
        actions::dump(key, &path).map_err(action_error)?;
        Ok(format!("Gravado em {}. Pode conter dados que estavam na memória do programa.", path.display()))
    }))
}

pub fn rule(args: &Value) -> Result<Acao, String> {
    let path = rules::default_path().ok_or("APPDATA não definido")?;
    let image = required(args, "image")?.to_lowercase();
    if flag(args, "remove")? {
        if !rules::load().iter().any(|r| r.image == image) {
            return Err(format!("Não há regra para {image}."));
        }
        return Ok(Acao::new(format!("Apagar a regra de {image}"), json!({ "image": image, "remove": true }), move || {
            let mut all = rules::load();
            rules::remove(&mut all, &image);
            rules::save_to(&path, &all)?;
            Ok(format!("Regra de {image} apagada."))
        }));
    }
    let rule = rules::checked(&image, priority(args)?.map(|(_, class)| class), flag(args, "efficiency")?)?;
    let alvo = json!(rule);
    Ok(Acao::new(format!("Regra permanente para {image}: {alvo}"), alvo, move || {
        let mut all = rules::load();
        rules::upsert(&mut all, rule);
        rules::save_to(&path, &all)?;
        Ok(format!("Regra de {image} gravada; vale para os processos iniciados com o BuscaUltra aberto."))
    }))
}

pub fn run_program(args: &Value) -> Result<Acao, String> {
    let command = required(args, "command")?.to_owned();
    let admin = flag(args, "admin")?;
    let (file, params) = split_command(&command)?;
    let resumo = format!("Executar{}: {command}", if admin { " como ADMINISTRADOR" } else { "" });
    Ok(Acao::new(resumo, json!({ "command": command, "admin": admin }), move || {
        shell_open(&file, &params, admin.then_some("runas"))?;
        Ok("Iniciado.".into())
    }))
}

pub fn restart_explorer(_args: &Value) -> Result<Acao, String> {
    Ok(Acao::new("Reiniciar o Explorador do Windows", json!({}), || {
        actions::restart_explorer().map_err(action_error)?;
        Ok("Explorador reiniciado.".into())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_tied_to_the_process_instance_not_only_its_pid() {
        let acao = end(&json!({ "process": std::process::id() })).unwrap();
        assert!(acao.alvo["birth"].as_u64().is_some_and(|b| b > 0));
        assert!(acao.resumo.contains(&std::process::id().to_string()));
    }

    #[test]
    fn every_priority_name_maps_to_both_types() {
        for name in PRIORITIES {
            assert!(priority(&json!({ "priority": name })).unwrap().is_some(), "{name}");
        }
        assert!(priority(&json!({ "priority": "maxima" })).is_err());
        assert_eq!(priority(&json!({})), Ok(None));
    }

    #[test]
    fn adjusting_a_process_needs_at_least_one_change() {
        let me = std::process::id();
        assert!(set(&json!({ "process": me })).is_err());
        let acao = set(&json!({ "process": me, "efficiency": false, "priority": "normal" })).unwrap();
        assert!(acao.resumo.ends_with("prioridade normal, modo de eficiência desligado"), "{}", acao.resumo);
    }
}
