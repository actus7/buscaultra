//! `bu` — BuscaUltra na linha de comando.
//!
//! ```text
//! bu [opções] <consulta...>
//!   -n <N>        máximo de resultados (padrão: todos)
//!   -s <campo>    ordenar por name|path|size|ext|modified|created
//!   -d            ordem decrescente
//!   -i            diferenciar maiúsculas/minúsculas
//!   -w            palavra inteira
//!   -p            casar com o caminho completo
//!   -r            consulta é uma expressão regular
//!   --size        mostra tamanho e data
//!   --status      mostra o estado do índice
//! ```

use std::io::Write;
use std::time::Duration;

use buscaultra_core::protocol::{Client, Request, Response, SearchParams};
use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::SortField;

fn usage() -> ! {
    eprintln!("{}", include_str!("usage.txt"));
    std::process::exit(2)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut opts = SearchOptions::default();
    let mut sort = SortField::Name;
    let mut desc = false;
    let mut limit = usize::MAX;
    let mut details = false;
    let mut status = false;
    let mut terms: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-n" => limit = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage()),
            "-s" => {
                sort = match args.next().as_deref() {
                    Some("name") => SortField::Name,
                    Some("path") => SortField::Path,
                    Some("size") => SortField::Size,
                    Some("ext") => SortField::Extension,
                    Some("modified") => SortField::Modified,
                    Some("created") => SortField::Created,
                    _ => usage(),
                }
            }
            "-d" => desc = true,
            "-i" => opts.match_case = true,
            "-w" => opts.whole_word = true,
            "-p" => opts.match_path = true,
            "-r" => opts.regex = true,
            "--size" => details = true,
            "--status" => status = true,
            "-h" | "--help" => usage(),
            _ => terms.push(a),
        }
    }
    let mut client = match Client::connect(Duration::from_secs(3)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Serviço BuscaUltra indisponível ({e}). Ele está instalado e em execução?");
            std::process::exit(1);
        }
    };
    if status {
        if let Ok(Response::Status(s)) = client.call(&Request::Status) {
            println!("BuscaUltra {} — {} itens", s.version, s.total);
            for v in s.volumes {
                println!("  {:<12} {:<6} {:?} {:?} {} itens", v.root, v.filesystem, v.method, v.state, v.entries);
            }
        }
        return;
    }
    let params = SearchParams {
        query: terms.join(" "),
        options: opts,
        sort,
        descending: desc,
        offset: 0,
        count: if details { limit.min(5000) } else { 0 },
    };
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    let req = if details { Request::Search(params) } else { Request::Export(params) };
    match client.call(&req) {
        Ok(Response::Export { paths }) => {
            for p in paths.into_iter().take(limit) {
                let _ = writeln!(out, "{p}");
            }
        }
        Ok(Response::Search(r)) => {
            for row in r.rows {
                let _ = writeln!(out, "{:>14}  {}  {}", row.size, row.modified, row.full_path());
            }
        }
        Ok(Response::Error { message }) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
        Ok(_) => {}
        Err(e) => {
            eprintln!("erro: {e}");
            std::process::exit(1);
        }
    }
}
