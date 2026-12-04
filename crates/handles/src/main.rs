//! Helper de handles: roda em processo próprio, para a GUI poder matá-lo se o NtQueryObject travar.
//! Uso: `buscaultra-handles <caminho>`. Saída: uma linha JSON por evento (protocolo em
//! `buscaultra_sys::filelock::wire`). Erro fatal vai para o stderr com código de saída 1.

mod ntapi;
mod scan;

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(target) = std::env::args_os().nth(1) else {
        eprintln!("uso: buscaultra-handles <caminho>");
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
