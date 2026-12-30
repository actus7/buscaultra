//! Ações sobre arquivos. Os caminhos são conferidos ao montar o pedido e de novo ao executar: entre
//! um e outro o dono pode ter levado minutos, e uma pasta pode ter virado um link.

use std::path::Path;

use buscaultra_core::protocol::{ForceOutcome, ForceResult, Request, Response};
use buscaultra_sys::files::{self, literal_file_path};
use buscaultra_sys::launch::shell_open;
use buscaultra_sys::protect::{self, Guard};
use serde_json::{json, Value};

use super::Acao;
use crate::tools::{flag, list_arg, required, service};

/// Itens por chamada. O serviço aceita até 50 na exclusão forçada, e o dono precisa conseguir ler a lista.
pub const MAX_PATHS: usize = 50;
/// Caminhos citados no resumo; a lista completa vai no pedido.
const NAMED: usize = 3;

fn guard() -> Guard {
    let install = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    Guard::new(install.as_deref(), None)
}

/// Barra normal do Windows; sem barra final (o shell não aceita `C:\pasta\`), menos na raiz.
fn tidy(path: &str) -> String {
    let path = path.trim_matches('"').replace('/', "\\");
    let short = path.trim_end_matches('\\');
    if short.ends_with(':') { format!("{short}\\") } else { short.to_owned() }
}

fn literal(path: &str) -> Result<String, String> {
    let path = tidy(path);
    if literal_file_path(&path) { Ok(path) } else { Err(format!("caminho inválido (precisa ser absoluto e sem curingas): {path}")) }
}

fn paths_arg(args: &Value) -> Result<Vec<String>, String> {
    let paths = list_arg(args, "paths")?.filter(|p| !p.is_empty()).ok_or("informe paths")?;
    if paths.len() > MAX_PATHS {
        return Err(format!("no máximo {MAX_PATHS} itens por chamada"));
    }
    paths.iter().map(|p| literal(p)).collect()
}

/// Nenhum caminho protegido, e todos existem.
fn check_sources(paths: &[String]) -> Result<(), String> {
    let guard = guard();
    for path in paths {
        if std::fs::symlink_metadata(path).is_err() {
            return Err(format!("Item não encontrado: {path}"));
        }
        protect::check(path, &guard)?;
    }
    Ok(())
}

fn count(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} itens") }
}

fn named(paths: &[String]) -> String {
    let more = paths.len().saturating_sub(NAMED);
    let shown = paths.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{shown} e mais {more}") } else { shown }
}

pub fn delete(args: &Value) -> Result<Acao, String> {
    let paths = paths_arg(args)?;
    let permanent = flag(args, "permanent")?;
    check_sources(&paths)?;
    let what = count(paths.len());
    let resumo = if permanent { format!("APAGAR PARA SEMPRE {what}: {}", named(&paths)) } else { format!("Mover {what} para a Lixeira: {}", named(&paths)) };
    let alvo = json!({ "paths": paths, "permanent": permanent });
    Ok(Acao::new(resumo, alvo, move || {
        check_sources(&paths)?;
        match files::delete_quiet(&paths, permanent) {
            Ok(true) => Ok(if permanent { format!("Apagado de vez: {what}.") } else { format!("Na Lixeira: {what}.") }),
            Ok(false) => Err("O usuário cancelou no aviso do Windows; parte dos itens pode ter sido excluída.".into()),
            Err(e) if e.locked => Err(format!("{} Veja who_uses; force_delete remove mesmo em uso.", e.message)),
            Err(e) => Err(e.message),
        }
    }))
}

pub fn force_delete(args: &Value) -> Result<Acao, String> {
    let paths = paths_arg(args)?;
    let kill = flag(args, "kill_holders")?;
    check_sources(&paths)?;
    let extra = if kill { ", encerrando os processos que usam" } else { "" };
    let resumo = format!("APAGAR PARA SEMPRE à força{extra} {}: {}", count(paths.len()), named(&paths));
    let alvo = json!({ "paths": paths, "kill_holders": kill });
    Ok(Acao::new(resumo, alvo, move || match service(&Request::ForceDelete { paths, kill })? {
        Response::ForceDeleted { results } => force_text(&results),
        _ => Err("Resposta inesperada do serviço".into()),
    }))
}

/// Um resultado por linha. Qualquer item que ficou faz a chamada falhar, com a lista completa.
fn force_text(results: &[ForceOutcome]) -> Result<String, String> {
    let lines: Vec<String> = results
        .iter()
        .map(|r| match &r.result {
            ForceResult::Removed => format!("removido\t{}", r.path),
            ForceResult::AtReboot => format!("sai no próximo reinício\t{}", r.path),
            ForceResult::Refused { reason } => format!("recusado ({reason})\t{}", r.path),
            ForceResult::Failed { reason } => format!("falhou ({reason})\t{}", r.path),
        })
        .collect();
    let text = lines.join("\n");
    let ok = results.iter().all(|r| matches!(r.result, ForceResult::Removed | ForceResult::AtReboot));
    if ok { Ok(text) } else { Err(text) }
}

pub fn move_to(args: &Value) -> Result<Acao, String> {
    transfer(args, false)
}

pub fn copy_to(args: &Value) -> Result<Acao, String> {
    transfer(args, true)
}

fn transfer(args: &Value, copy: bool) -> Result<Acao, String> {
    let paths = paths_arg(args)?;
    let destination = literal(required(args, "destination")?)?;
    let check = move |paths: &[String], destination: &str| {
        // Copiar não mexe na origem: arquivo do Windows pode ser copiado, não movido.
        if !copy {
            check_sources(paths)?;
        }
        let guard = guard();
        paths.iter().filter_map(|p| Path::new(p).file_name()).try_for_each(|name| protect::check(&Path::new(destination).join(name).to_string_lossy(), &guard))
    };
    if !Path::new(&destination).is_dir() {
        return Err(format!("A pasta de destino não existe: {destination}"));
    }
    check(&paths, &destination)?;
    let (verb, done) = if copy { ("Copiar", "Copiado") } else { ("Mover", "Movido") };
    let what = count(paths.len());
    let resumo = format!("{verb} {what} para {destination}: {}", named(&paths));
    let alvo = json!({ "paths": paths, "destination": destination });
    Ok(Acao::new(resumo, alvo, move || {
        check(&paths, &destination)?;
        match files::transfer(&paths, &destination, copy)? {
            true => Ok(format!("{done}: {what} para {destination}.")),
            false => Err("O Windows interrompeu a operação; parte dos itens pode já estar no destino.".into()),
        }
    }))
}

pub fn rename(args: &Value) -> Result<Acao, String> {
    let bad = "informe items: [{ path, new_name }]";
    let items = args.get("items").and_then(Value::as_array).filter(|i| !i.is_empty()).ok_or(bad)?;
    if items.len() > MAX_PATHS {
        return Err(format!("no máximo {MAX_PATHS} itens por chamada"));
    }
    let items: Vec<(String, String)> = items
        .iter()
        .map(|i| Ok((literal(required(i, "path")?)?, required(i, "new_name")?.to_owned())))
        .collect::<Result<_, String>>()?;
    let paths: Vec<String> = items.iter().map(|(p, _)| p.clone()).collect();
    check_sources(&paths)?;
    let list: Vec<String> = items.iter().map(|(p, n)| format!("{p} -> {n}")).collect();
    let resumo = format!("Renomear {}: {}", count(items.len()), named(&list));
    let alvo = json!({ "items": list });
    Ok(Acao::new(resumo, alvo, move || {
        check_sources(&paths)?;
        let mut done = Vec::new();
        for (path, name) in &items {
            match files::rename(path, name) {
                Ok(new) => done.push(new),
                Err(e) => return Err(format!("{e} ({path}). Renomeados antes da falha: {}", if done.is_empty() { "nenhum".into() } else { done.join(", ") })),
            }
        }
        Ok(format!("Renomeado:\n{}", done.join("\n")))
    }))
}

pub fn create_folder(args: &Value) -> Result<Acao, String> {
    let path = literal(required(args, "path")?)?;
    if Path::new(&path).exists() {
        return Err(format!("Já existe: {path}"));
    }
    // A pasta-mãe pode não existir ainda: confere a partir da primeira que existe.
    let check = |path: &str| {
        let base = Path::new(path).ancestors().skip(1).find(|p| p.exists()).ok_or("Unidade não encontrada")?;
        let rest = Path::new(path).strip_prefix(base).map_err(|e| e.to_string())?;
        let first = rest.components().next().ok_or("Caminho inválido")?;
        protect::check(&base.join(first).to_string_lossy(), &guard())
    };
    check(&path)?;
    Ok(Acao::new(format!("Criar a pasta {path}"), json!({ "path": path }), move || {
        check(&path)?;
        std::fs::create_dir_all(&path).map_err(|e| format!("Não foi possível criar a pasta: {e}"))?;
        Ok(format!("Criada: {path}"))
    }))
}

pub fn open(args: &Value) -> Result<Acao, String> {
    let path = literal(required(args, "path")?)?;
    let reveal = flag(args, "reveal")?;
    if !Path::new(&path).exists() {
        return Err(format!("Item não encontrado: {path}"));
    }
    let resumo = if reveal { format!("Mostrar no Explorador: {path}") } else { format!("Abrir (ou executar, se for programa): {path}") };
    Ok(Acao::new(resumo, json!({ "path": path, "reveal": reveal }), move || {
        if reveal { shell_open("explorer.exe", &format!("/select,\"{path}\""), None)? } else { shell_open(&path, "", None)? }
        Ok("Aberto na tela do usuário.".into())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("buscaultra-acoes-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn system_paths_are_refused_for_delete_move_and_create() {
        let windows = std::env::var("SystemRoot").unwrap();
        let hosts = format!(r"{windows}\System32\drivers\etc\hosts");
        let temp = std::env::temp_dir();
        assert!(delete(&json!({ "paths": [windows] })).is_err());
        assert!(delete(&json!({ "paths": [hosts.replace('\\', "/")] })).is_err(), "com barra comum também");
        assert!(move_to(&json!({ "paths": [hosts], "destination": temp })).is_err());
        assert!(create_folder(&json!({ "path": format!(r"{windows}\a\b") })).is_err());
        assert!(copy_to(&json!({ "paths": [hosts], "destination": temp })).is_ok(), "copiar não tira nada do lugar");
    }

    #[test]
    fn approved_target_lists_every_path_even_when_the_summary_does_not() {
        let dir = scratch("alvo");
        let paths: Vec<String> = (0..5).map(|i| dir.join(format!("{i}.txt")).to_str().unwrap().to_owned()).collect();
        paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        let acao = delete(&json!({ "paths": paths })).unwrap();
        assert!(acao.resumo.contains("5 itens") && acao.resumo.ends_with("e mais 2"), "{}", acao.resumo);
        assert_eq!(acao.alvo["paths"].as_array().unwrap().len(), 5);
        assert!(paths.iter().all(|p| Path::new(p).exists()), "montar o pedido não apaga nada");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn batch_rename_reports_what_was_done_before_a_failure() {
        let dir = scratch("renomear");
        let file = |n: &str| dir.join(n).to_str().unwrap().to_owned();
        ["a.txt", "b.txt", "c.txt"].iter().for_each(|n| std::fs::write(dir.join(n), "x").unwrap());
        let acao = rename(&json!({ "items": [{ "path": file("a.txt"), "new_name": "1.txt" }, { "path": file("b.txt"), "new_name": "c.txt" }] })).unwrap();
        let error = (acao.executar)().unwrap_err();
        assert!(error.contains("1.txt") && Path::new(&file("1.txt")).exists() && Path::new(&file("b.txt")).exists(), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn trailing_slash_is_dropped_except_at_the_root() {
        assert_eq!(tidy("C:/a/b/"), r"C:\a\b");
        assert_eq!(tidy(r"E:\"), r"E:\");
        assert!(literal("relativo.txt").is_err() && literal(r"C:\*.txt").is_err());
    }

    #[test]
    fn partial_force_delete_is_a_failure_with_the_whole_list() {
        let one = |path: &str, result| ForceOutcome { path: path.into(), result };
        assert!(force_text(&[one("a", ForceResult::Removed), one("b", ForceResult::AtReboot)]).is_ok());
        let error = force_text(&[one("a", ForceResult::Removed), one("b", ForceResult::Failed { reason: "x".into() })]).unwrap_err();
        assert!(error.contains("removido\ta") && error.contains("falhou (x)\tb"));
    }
}
