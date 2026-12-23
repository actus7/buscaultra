//! Helper de handles: roda em processo próprio, para a GUI poder matá-lo se o NtQueryObject travar.
//! Uso: `buscaultra-handles <caminho>`. Saída: uma linha JSON por evento (protocolo em
//! `buscaultra_sys::filelock::wire`). Erro fatal vai para o stderr com código de saída 1.

mod close;
mod ntapi;
mod scan;

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use close::Victim;

/// Modo de fechamento: `buscaultra-handles --fechar <caminho> <pid>:<horário> ...`.
const CLOSE_FLAG: &str = "--fechar";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == CLOSE_FLAG) {
        return fechar(&args[1..]);
    }
    let Some(target) = args.first() else {
        eprintln!("uso: buscaultra-handles <caminho> | --fechar <caminho> <pid:horário>...");
        return ExitCode::from(2);
    };
    let mut out = std::io::stdout().lock();
    let result = scan::scan(Path::new(&target), std::process::id(), &mut |line| {
        if let Ok(text) = serde_json::to_string(&line) {
            // Cada linha sai já: o pai pode matar o helper a qualquer momento.
            let _ = writeln!(out, "{text}");
            let _ = out.flush();
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Fecha os handles do alvo nos processos dados. Saída: `{"closed":N}` numa linha.
fn fechar(args: &[OsString]) -> ExitCode {
    let Some((target, pairs)) = args.split_first() else {
        eprintln!("uso: --fechar <caminho> <pid:horário>...");
        return ExitCode::from(2);
    };
    let victims: Result<Vec<Victim>, String> =
        pairs.iter().map(|p| parse_victim(&p.to_string_lossy())).collect();
    let Ok(victims) = victims else {
        eprintln!("alvo inválido");
        return ExitCode::from(2);
    };
    match close::close_handles(Path::new(target), &victims) {
        Ok(closed) => {
            println!("{}", serde_json::json!({ "closed": closed }));
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// `pid:horário` (decimal). Qualquer outra forma é recusada.
fn parse_victim(text: &str) -> Result<Victim, String> {
    let (pid, birth) = text.split_once(':').ok_or("formato inválido")?;
    Ok(Victim {
        pid: pid.parse().map_err(|_| "pid inválido")?,
        birth: birth.parse().map_err(|_| "horário inválido")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pid_and_birth_pairs_only() {
        assert_eq!(parse_victim("12:99"), Ok(Victim { pid: 12, birth: 99 }));
        assert!(parse_victim("12").is_err());
        assert!(parse_victim("x:1").is_err());
        assert!(parse_victim("1:-2").is_err());
    }
}
