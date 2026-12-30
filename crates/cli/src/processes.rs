//! `bu ps [filtro]` e `bu kill <pid|nome> [--tree]`. Usa a mesma camada do app (`buscaultra-sys`).

use buscaultra_sys::actions;
use buscaultra_sys::error::SysError;
use buscaultra_sys::process::collect::ProcessCollector;
use buscaultra_sys::process::{Process, ProcessKey};
use buscaultra_view::action_text::action_error;
use buscaultra_view::format;

const USAGE_KILL: &str = "uso: bu kill <pid|nome> [--tree]";
const LIST_FAILED: &str = "não foi possível listar os processos";

/// Lista os processos (PID, nome, memória privada, threads, usuário), filtrados por nome ou PID.
pub fn ps(args: &[String]) -> i32 {
    let filter = args.join(" ").to_lowercase();
    let Ok(procs) = ProcessCollector::new().sample() else {
        eprintln!("{LIST_FAILED}");
        return 1;
    };
    let mut rows: Vec<&Process> = procs.iter().filter(|p| matches_filter(p, &filter)).collect();
    rows.sort_by_key(|p| p.key.pid);
    println!("{:>7}  {:<28} {:>12} {:>8}  Usuário", "PID", "Nome", "Memória", "Threads");
    for p in &rows {
        println!(
            "{:>7}  {:<28} {:>12} {:>8}  {}",
            p.key.pid,
            p.name,
            format::size(p.private_bytes),
            p.threads,
            p.user.as_deref().unwrap_or("-"),
        );
    }
    println!("{} processo(s)", rows.len());
    0
}

/// Encerra um processo (ou a árvore, com `--tree`). O alvo por nome precisa ser único.
pub fn kill(args: &[String]) -> i32 {
    let tree = args.iter().any(|a| a == "--tree");
    let targets: Vec<&String> = args.iter().filter(|a| a.as_str() != "--tree").collect();
    let [target] = targets.as_slice() else {
        eprintln!("{USAGE_KILL}");
        return 2;
    };
    let Ok(procs) = ProcessCollector::new().sample() else {
        eprintln!("{LIST_FAILED}");
        return 1;
    };
    let key = match resolve(target, &procs) {
        Ok(key) => key,
        Err(message) => {
            eprintln!("{message}");
            return 1;
        }
    };
    if tree {
        return match actions::terminate_tree(key) {
            Ok(report) => {
                println!(
                    "{} encerrado(s), {} pulado(s)",
                    report.ended.len(),
                    report.skipped.len()
                );
                0
            }
            Err(error) => report_failure(error),
        };
    }
    match actions::terminate(key) {
        Ok(()) => {
            println!("processo {} encerrado", key.pid);
            0
        }
        Err(error) => report_failure(error),
    }
}

fn report_failure(error: SysError) -> i32 {
    eprintln!("{}", action_error(error));
    1
}

pub fn matches_filter(proc: &Process, filter: &str) -> bool {
    filter.is_empty()
        || proc.name.to_lowercase().contains(filter)
        || proc.key.pid.to_string() == filter
}

/// Acha o alvo: PID exato, ou nome de imagem que tenha exatamente um processo.
pub fn resolve(target: &str, procs: &[Process]) -> Result<ProcessKey, String> {
    if let Ok(pid) = target.parse::<u32>() {
        return procs
            .iter()
            .find(|p| p.key.pid == pid)
            .map(|p| p.key)
            .ok_or_else(|| format!("nenhum processo com PID {pid}"));
    }
    let matches: Vec<&Process> = procs
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(target))
        .collect();
    match matches.as_slice() {
        [] => Err(format!("nenhum processo chamado {target}")),
        [only] => Ok(only.key),
        many => {
            let pids: Vec<String> = many.iter().map(|p| p.key.pid.to_string()).collect();
            Err(format!(
                "{} processos chamados {target} (PIDs {}); use o PID",
                many.len(),
                pids.join(", ")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn proc(pid: u32, name: &str) -> Process {
        Process {
            key: ProcessKey { pid, birth: u64::from(pid) },
            parent_pid: 0,
            name: Arc::from(name),
            session_id: 1,
            user: None,
            system: false,
            has_window: false,
            cpu_percent: 0.0,
            cpu_time_ms: 0,
            private_bytes: 0,
            working_set_bytes: 0,
            threads: 1,
            handles: 1,
            disk_total_bytes: 0,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        }
    }

    #[test]
    fn resolves_a_unique_name_to_its_key() {
        let procs = [proc(10, "notepad.exe"), proc(11, "chrome.exe")];
        let key = resolve("NOTEPAD.EXE", &procs).expect("um alvo");
        assert_eq!(key.pid, 10);
    }

    #[test]
    fn refuses_an_ambiguous_name_and_lists_the_pids() {
        let procs = [proc(10, "chrome.exe"), proc(11, "chrome.exe")];
        let error = resolve("chrome.exe", &procs).expect_err("ambíguo");
        assert!(error.contains("10, 11"), "{error}");
    }

    #[test]
    fn resolves_a_pid_and_reports_a_missing_one() {
        let procs = [proc(10, "a.exe")];
        assert_eq!(resolve("10", &procs).map(|k| k.pid), Ok(10));
        assert!(resolve("99", &procs).is_err());
    }

    #[test]
    fn filter_matches_name_substring_or_exact_pid() {
        let p = proc(42, "explorer.exe");
        assert!(matches_filter(&p, "plor"));
        assert!(matches_filter(&p, "42"));
        assert!(!matches_filter(&p, "chrome"));
        assert!(matches_filter(&p, ""));
    }
}
