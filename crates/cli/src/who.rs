//! `bu who <caminho>`: lista os processos que seguram um arquivo ou pasta (mesma camada do diálogo
//! "Quem está usando" da janela, em `buscaultra-sys`).

use std::path::Path;

use buscaultra_sys::filelock::{self, Holder, Report};
use buscaultra_view::action_text::action_error;

const USAGE_WHO: &str = "uso: bu who <caminho>";

/// Consulta e imprime os processos que usam o caminho. Código de saída: 0 ok, 1 falha, 2 uso.
pub fn who(args: &[String]) -> i32 {
    let [target] = args else {
        eprintln!("{USAGE_WHO}");
        return 2;
    };
    let path = Path::new(target);
    if !path.exists() {
        eprintln!("caminho não encontrado: {target}");
        return 1;
    }
    match filelock::who_uses(path) {
        Ok(report) => {
            print!("{}", format_report(&report));
            0
        }
        Err(e) => {
            eprintln!("{}", action_error(e));
            1
        }
    }
}

/// Texto da consulta: uma linha por processo e os avisos de verificação incompleta.
pub fn format_report(report: &Report) -> String {
    let mut out = String::new();
    if report.holders.is_empty() {
        out.push_str("Nenhum processo está usando este caminho.\n");
    } else {
        out.push_str(&format!("{:>7}  {:<28} Caminho\n", "PID", "Processo"));
        for holder in &report.holders {
            out.push_str(&format_holder(holder));
            out.push('\n');
        }
        out.push_str(&format!("{} processo(s)\n", report.holders.len()));
    }
    if report.incomplete || report.denied > 0 {
        out.push_str(&format!(
            "Verificação incompleta: {} processo(s) não puderam ser consultados (execute como administrador).\n",
            report.denied
        ));
    }
    if report.helper_missing {
        out.push_str("O helper buscaultra-handles.exe não está instalado: só o Gerenciador de Reinício foi consultado.\n");
    }
    if report.truncated {
        out.push_str("Pasta grande: só os primeiros arquivos foram verificados.\n");
    }
    out
}

fn format_holder(holder: &Holder) -> String {
    let name = if holder.name.is_empty() {
        format!("Processo {}", holder.pid)
    } else {
        holder.name.clone()
    };
    let image = holder
        .image_path
        .as_ref()
        .map_or("-".to_owned(), |p| p.display().to_string());
    format!("{:>7}  {:<28} {image}", holder.pid, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::filelock::Detection;
    use std::path::PathBuf;

    fn holder(pid: u32, name: &str) -> Holder {
        Holder {
            pid,
            birth: 1,
            name: name.into(),
            image_path: Some(PathBuf::from(r"C:\apps\editor.exe")),
            via: Detection::RestartManager,
        }
    }

    #[test]
    fn empty_report_says_nobody_is_using_the_path() {
        let text = format_report(&Report::default());
        assert_eq!(text, "Nenhum processo está usando este caminho.\n");
    }

    #[test]
    fn lists_each_holder_and_its_count() {
        let report = Report {
            holders: vec![holder(42, "editor.exe"), holder(7, "")],
            ..Report::default()
        };
        let text = format_report(&report);
        assert!(text.contains("editor.exe"));
        assert!(text.contains("Processo 7"));
        assert!(text.ends_with("2 processo(s)\n"));
    }

    #[test]
    fn warns_when_the_scan_is_incomplete() {
        let report = Report {
            denied: 3,
            incomplete: true,
            ..Report::default()
        };
        assert!(format_report(&report).contains("3 processo(s) não puderam ser consultados"));
    }

    #[test]
    fn missing_path_is_a_failure_not_a_scan() {
        let missing = std::env::temp_dir().join("buscaultra-who-inexistente-7f3a");
        let args = vec![missing.display().to_string()];
        assert_eq!(who(&args), 1);
    }

    #[test]
    fn wrong_argument_count_is_a_usage_error() {
        assert_eq!(who(&[]), 2);
    }
}
