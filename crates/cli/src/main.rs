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

mod mcp;
mod processes;
mod tools;
mod who;

use buscaultra_core::agents;
use buscaultra_core::protocol::{Client, Request, Response, SearchParams};
use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::SortField;

fn usage(code: i32) -> ! {
    if code == 0 { println!("{}", include_str!("usage.txt")); }
    else { eprintln!("{}", include_str!("usage.txt")); }
    std::process::exit(code)
}

fn main() {
    // Subcomandos (para buscar literalmente "mcp" ou "agents": bu -- mcp)
    match std::env::args().nth(1).as_deref() {
        Some("mcp") => {
            if let Err(e) = mcp::run() {
                eprintln!("erro: {e}");
                std::process::exit(1);
            }
            return;
        }
        Some("agents") => std::process::exit(agents_cmd(std::env::args().skip(2).collect())),
        Some("ps") => std::process::exit(processes::ps(&std::env::args().skip(2).collect::<Vec<_>>())),
        Some("kill") => std::process::exit(processes::kill(&std::env::args().skip(2).collect::<Vec<_>>())),
        Some("who") => std::process::exit(who::who(&std::env::args().skip(2).collect::<Vec<_>>())),
        _ => {}
    }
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
            "-n" => limit = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage(2)),
            "-s" => {
                sort = match args.next().as_deref() {
                    Some("name") => SortField::Name,
                    Some("path") => SortField::Path,
                    Some("size") => SortField::Size,
                    Some("ext") => SortField::Extension,
                    Some("modified") => SortField::Modified,
                    Some("created") => SortField::Created,
                    _ => usage(2),
                }
            }
            "-d" => desc = true,
            "-i" => opts.match_case = true,
            "-w" => opts.whole_word = true,
            "-p" => opts.match_path = true,
            "-r" => opts.regex = true,
            "--size" => details = true,
            "--status" => status = true,
            "-h" | "--help" => usage(0),
            "--" => { terms.extend(args); break; }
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
    let params = SearchParams {
        query: terms.join(" "),
        filter_query: None,
        options: opts,
        sort,
        descending: desc,
        then_by: Vec::new(),
        offset: 0,
        count: 0,
        snapshot: None,
        cancel_key: None,
        skip_missing: true,
    };
    if let Err(e) = print_results(&mut client, params, limit, details, status) {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("erro: {e}");
            std::process::exit(1);
        }
    }
}

/// `bu agents [list | install <ids...|--detected|--all> | uninstall <ids...|--all> | snippet]`
fn agents_cmd(args: Vec<String>) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("erro: {e}");
            return 1;
        }
    };
    let all = agents::list();
    let pick = |rest: &[String]| -> Vec<String> {
        match rest.first().map(String::as_str) {
            Some("--all") => all.iter().map(|a| a.id.clone()).collect(),
            Some("--detected") => all.iter().filter(|a| a.detected).map(|a| a.id.clone()).collect(),
            _ => rest.to_vec(),
        }
    };
    let (action, rest) = args.split_first().map_or(("list", &[][..]), |(a, r)| (a.as_str(), r));
    match action {
        "list" => {
            for a in &all {
                let det = if a.detected { "detectado" } else { "-" };
                let ins = if a.installed { "instalado" } else { "-" };
                println!("{:<16} {:<20} {:<10} {:<10} {}", a.id, a.name, det, ins, a.config_path);
            }
            0
        }
        "names" => {
            // Agentes detectados que ainda não têm o MCP (usado pelo instalador)
            println!("{}", all.iter().filter(|a| a.detected && !a.installed).map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "));
            0
        }
        "snippet" => {
            println!("{}", agents::snippet(&exe));
            0
        }
        "install" | "uninstall" => {
            let ids = pick(rest);
            let mut code = 0;
            for id in &ids {
                let r = if action == "install" { agents::install(id, &exe) } else { agents::uninstall(id) };
                match r {
                    Ok(()) => println!("{id}: ok"),
                    Err(e) => {
                        eprintln!("{id}: {e}");
                        code = 1;
                    }
                }
            }
            code
        }
        _ => usage(2),
    }
}

fn print_results(client: &mut Client, mut params: SearchParams, limit: usize, details: bool, status: bool) -> std::io::Result<()> {
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    if status {
        match client.call(&Request::Status)? {
            Response::Status(s) => {
                writeln!(out, "BuscaUltra {} — {} itens", s.version, s.total)?;
                for v in s.volumes {
                    writeln!(out, "  {:<12} {:<6} {:?} {:?} {} itens", v.root, v.filesystem, v.method, v.state, v.entries)?;
                }
            }
            Response::Error { message } => return Err(std::io::Error::other(message)),
            _ => return Err(std::io::Error::other("Resposta inesperada do serviço")),
        }
        return out.flush();
    }
    while params.offset < limit {
        params.count = (limit - params.offset).min(buscaultra_core::protocol::MAX_ROWS);
        match client.call(&Request::Search(params.clone()))? {
            Response::Search(page) => {
                // Pelo tamanho pedido: itens apagados no meio da listagem deixam a página menor.
                params.offset = page.offset + params.count;
                if !page.snapshot.is_empty() { params.snapshot = Some(page.snapshot); }
                for row in page.rows {
                    if details {
                        writeln!(out, "{:>14}  {}  {}", row.size, row.modified, row.full_path())?;
                    } else {
                        writeln!(out, "{}", row.full_path())?;
                    }
                }
                if params.offset >= page.total { break; }
            }
            Response::Error { message } if message == "search_snapshot_expired" => {
                return Err(std::io::Error::other("O índice mudou durante a listagem. Execute a consulta novamente."));
            }
            Response::Error { message } if message == "search_index_changed" => {
                return Err(std::io::Error::other("O índice mudou durante a busca. Execute a consulta novamente."));
            }
            Response::Error { message } => return Err(std::io::Error::other(message)),
            _ => return Err(std::io::Error::other("Resposta inesperada do serviço")),
        }
    }
    out.flush()
}
