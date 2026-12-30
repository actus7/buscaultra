//! Ferramentas de consulta do sistema: processos, desempenho, histórico, conexões, serviços,
//! inicialização, quem usa um arquivo, e o estado do próprio BuscaUltra. Nada aqui altera algo.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use buscaultra_core::agent_access::{Level, Outcome};
use buscaultra_core::privileged::{DriverState, ProcessNetwork, SensorSnapshot, TaskManagerState};
use buscaultra_core::protocol::{Request, Response};
use buscaultra_sys::connections::ConnectionsCollector;
use buscaultra_sys::hardware::{Hardware, HardwareCollector};
use buscaultra_sys::history::{default_dir, report, Metric, METRICS};
use buscaultra_sys::process::collect::ProcessCollector;
use buscaultra_sys::process::facts::facts;
use buscaultra_sys::process::Process;
use buscaultra_sys::services::{Service, ServiceState, ServicesCollector, StartType};
use buscaultra_sys::startup::StartupCollector;
use buscaultra_sys::{filelock, rules, snapshot};
use buscaultra_view::action_text::action_error;
use buscaultra_view::history::{parse_span, range_ending_at};
use serde_json::{json, Value};

use super::project::human;
use super::{choice, local_time, number, read_only, required, service, text_arg, tool};
use crate::processes::{matches_filter, resolve};

/// Tempo entre as duas leituras que dão as taxas (CPU, disco, rede).
const SAMPLE_GAP: Duration = Duration::from_secs(1);
/// O "processo ocioso" é o tempo livre da CPU, não um consumidor.
const IDLE_PID: u32 = 0;
const HISTORY_BUCKETS: usize = 24;
const HISTORY_TOP: usize = 15;

fn rate(bytes: u64) -> String {
    format!("{}/s", human(bytes))
}

fn network() -> Option<Vec<ProcessNetwork>> {
    match service(&Request::NetworkSnapshot) {
        Ok(Response::Network(n)) => Some(n.processes),
        _ => None,
    }
}

/// Bytes/s por PID.
type NetByPid = HashMap<u32, u64>;

/// Processos com as taxas do último segundo e a rede por PID (`None` = serviço sem a medição).
fn measured() -> Result<(Arc<[Process]>, Option<NetByPid>), String> {
    let mut collector = ProcessCollector::new();
    // A primeira chamada liga a medição de rede; a segunda traz as taxas.
    let warm = network().is_some();
    collector.sample().map_err(action_error)?;
    std::thread::sleep(SAMPLE_GAP);
    let procs = collector.sample().map_err(action_error)?;
    let net = warm.then(network).flatten();
    Ok((procs, net.map(|n| n.into_iter().map(|p| (p.pid, p.sent_per_sec + p.received_per_sec)).collect())))
}

fn list_processes(args: &Value) -> Result<String, String> {
    let filter = text_arg(args, "filter")?.to_lowercase();
    let sort = choice(args, "sort", &["cpu", "memory", "disk", "network", "gpu", "name"])?.unwrap_or("cpu");
    let max = number(args, "max_results", 40, 1..=2000)?;
    let (procs, net) = measured()?;
    let net_of = |p: &Process| net.as_ref().and_then(|n| n.get(&p.key.pid)).copied().unwrap_or(0);
    let mut rows: Vec<&Process> = procs.iter().filter(|p| p.key.pid != IDLE_PID && matches_filter(p, &filter)).collect();
    match sort {
        "memory" => rows.sort_by_key(|p| std::cmp::Reverse(p.private_bytes)),
        "disk" => rows.sort_by_key(|p| std::cmp::Reverse(p.disk_bytes_per_sec)),
        "network" => rows.sort_by_key(|p| std::cmp::Reverse(net_of(p))),
        "gpu" => rows.sort_by(|a, b| b.gpu_percent.unwrap_or(0.0).total_cmp(&a.gpu_percent.unwrap_or(0.0))),
        "name" => rows.sort_by_key(|p| p.name.to_lowercase()),
        _ => rows.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent)),
    }
    let mut text = format!("{} processo(s), por {sort}\nPID\tNome\tCPU\tMemória\tDisco\tRede\tGPU\tUsuário\n", rows.len());
    for p in rows.iter().take(max) {
        let net = net.as_ref().map_or("?".into(), |_| rate(net_of(p)));
        let gpu = p.gpu_percent.map_or("?".into(), |g| format!("{g:.1}%"));
        let _ = writeln!(
            text,
            "{}\t{}\t{:.1}%\t{}\t{}\t{net}\t{gpu}\t{}",
            p.key.pid, p.name, p.cpu_percent, human(p.private_bytes), rate(p.disk_bytes_per_sec), p.user.as_deref().unwrap_or("?"),
        );
    }
    if rows.len() > max {
        let _ = writeln!(text, "… mais {}; use filter ou aumente max_results", rows.len() - max);
    }
    Ok(text)
}

/// Processo pelo `target` (PID ou nome único), numa amostra nova.
pub fn find_process(target: &str) -> Result<Process, String> {
    let procs = ProcessCollector::new().sample().map_err(action_error)?;
    let key = resolve(target, &procs)?;
    procs.iter().find(|p| p.key == key).cloned().ok_or_else(|| "O processo já terminou.".into())
}

fn process_details(args: &Value) -> Result<String, String> {
    let target = process_arg(args)?;
    let procs = ProcessCollector::new().sample().map_err(action_error)?;
    let key = resolve(&target, &procs)?;
    let p = procs.iter().find(|p| p.key == key).ok_or("O processo já terminou.")?;
    let f = facts(key).map_err(action_error)?;
    let unknown = || "?".to_owned();
    let name_of = |pid: u32| procs.iter().find(|p| p.key.pid == pid).map_or_else(|| "já terminou".to_owned(), |p| p.name.to_string());
    let children: Vec<String> = procs.iter().filter(|c| c.parent_pid == key.pid && c.key != key).map(|c| format!("{} ({})", c.name, c.key.pid)).collect();
    let mut text = format!("{} (PID {})\n", p.name, key.pid);
    let rows = [
        ("Descrição", f.description.unwrap_or_else(unknown)),
        ("Empresa", f.company.unwrap_or_else(unknown)),
        ("Versão", f.version.unwrap_or_else(unknown)),
        ("Caminho", f.image_path.unwrap_or_else(unknown)),
        ("Linha de comando", f.command_line.unwrap_or_else(unknown)),
        ("Usuário", p.user.as_deref().unwrap_or("?").to_owned()),
        ("Administrador", f.elevated.map_or_else(unknown, |e| if e { "sim" } else { "não" }.into())),
        ("Prioridade", f.priority.map_or_else(unknown, |c| json!(c).as_str().unwrap_or("?").to_owned())),
        ("Modo de eficiência", if f.efficiency_mode { "ligado" } else { "desligado" }.into()),
        ("Memória privada", human(p.private_bytes)),
        ("Threads / handles", format!("{} / {}", p.threads, p.handles)),
        ("Pai", format!("{} ({})", name_of(p.parent_pid), p.parent_pid)),
        ("Filhos", if children.is_empty() { "nenhum".into() } else { children.join(", ") }),
    ];
    for (label, value) in rows {
        let _ = writeln!(text, "{label}: {value}");
    }
    Ok(text)
}

/// `process`: PID (número ou texto) ou nome do executável.
pub fn process_arg(args: &Value) -> Result<String, String> {
    match args.get("process") {
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => required(args, "process").map(str::to_owned),
    }
}

fn system_performance() -> Result<String, String> {
    let mut collector = HardwareCollector::default();
    let first = snapshot::take_snapshot(None);
    collector.sample();
    std::thread::sleep(SAMPLE_GAP);
    let hardware = collector.sample();
    let cpu = snapshot::take_snapshot(first.as_ref().map(|(_, sample)| sample)).map(|(s, _)| s.cpu.total_percent);
    let sensors = match service(&Request::SensorSnapshot) {
        Ok(Response::Sensors(s)) => Some(s),
        _ => None,
    };
    Ok(performance_text(&hardware, cpu, sensors.as_ref()))
}

fn performance_text(h: &Hardware, cpu: Option<f32>, sensors: Option<&SensorSnapshot>) -> String {
    let mut text = String::new();
    let c = &h.cpu;
    let usage = cpu.map_or("?".into(), |v| format!("{v:.0}%"));
    let _ = writeln!(text, "CPU: {usage} · {} · {} núcleos, {} lógicos · {} MHz · {} processos · ligado há {} h",
        c.name, c.cores, c.logical, c.current_mhz.unwrap_or(c.base_mhz), c.processes, c.uptime_secs / 3600);
    if let Some(s) = sensors {
        let mut parts = Vec::new();
        parts.extend(s.cpu_temperature_c.map(|t| format!("{t:.0} °C")));
        parts.extend(s.cpu_power_w.or(c.power_watts).map(|w| format!("{w:.0} W")));
        parts.extend((!s.fan_rpm.is_empty()).then(|| format!("ventoinhas {:?} RPM", s.fan_rpm)));
        if s.driver != Some(DriverState::Installed) {
            parts.push("driver de sensores não instalado".into());
        }
        let _ = writeln!(text, "Sensores: {}", if parts.is_empty() { "sem leitura".into() } else { parts.join(" · ") });
    }
    let m = &h.memory;
    let _ = writeln!(text, "Memória: {} em uso de {} · disponível {} · confirmada {} de {}",
        human(m.in_use_bytes), human(m.total_bytes), human(m.available_bytes), human(m.committed_bytes), human(m.commit_limit_bytes));
    for d in &h.disks {
        let _ = writeln!(text, "Disco {} ({}): {:.0}% ativo · lê {} · grava {} · {} {} · temperatura {} · saúde {}",
            d.number, d.volumes.join(" "), d.active_percent, rate(d.read_bytes_per_sec), rate(d.write_bytes_per_sec), d.model, human(d.capacity_bytes),
            d.temperature_c.map_or("?".into(), |t| format!("{t:.0} °C")), d.health.as_deref().unwrap_or("?"));
    }
    for n in h.nets.iter().filter(|n| n.connected) {
        let _ = writeln!(text, "Rede {}: envia {} · recebe {} · {}", n.name, rate(n.sent_bytes_per_sec), rate(n.received_bytes_per_sec), n.ipv4.as_deref().unwrap_or("sem IPv4"));
    }
    for g in &h.gpus {
        let _ = writeln!(text, "GPU {}: {:.0}% · memória {} de {} · temperatura {}",
            g.name, g.busy_percent, human(g.dedicated_used_bytes), human(g.dedicated_total_bytes), g.temperature_c.map_or("?".into(), |t| format!("{t:.0} °C")));
    }
    for n in &h.npus {
        let _ = writeln!(text, "NPU {}: {}", n.name, n.busy_percent.map_or("?".into(), |b| format!("{b:.0}%")));
    }
    if let Some(b) = &h.battery {
        let _ = writeln!(text, "Bateria: {}%{} · desgaste {}", b.percent, if b.charging { ", carregando" } else { "" },
            b.wear_percent.map_or("?".into(), |w| format!("{w:.0}%")));
    }
    text
}

fn system_history(args: &Value) -> Result<String, String> {
    let span = match text_arg(args, "span")? {
        "" => "1h",
        s => s,
    };
    let secs = parse_span(span).ok_or("span inválido (use 1h, 24h ou 7d)")?;
    let range = range_ending_at(jiff::Timestamp::now().as_second(), secs);
    let dir = default_dir().ok_or("LOCALAPPDATA não definido")?;
    let r = report(&dir, range, HISTORY_BUCKETS, HISTORY_TOP).map_err(|e| format!("Histórico ilegível: {e}"))?;
    if r.top.is_empty() && r.series.iter().flatten().all(Option::is_none) {
        return Ok("Sem histórico neste período (o BuscaUltra grava enquanto está aberto, se o histórico estiver ligado).".into());
    }
    let mut text = format!("Últimas {span}, média (máximo) por faixa\nInício\tCPU\tMemória\tDisco\tRede\tGPU\n");
    for i in 0..HISTORY_BUCKETS {
        let cells: Vec<String> = METRICS
            .iter()
            .zip(&r.series)
            .map(|(metric, row)| row[i].map_or("-".into(), |b| match metric {
                Metric::Disk | Metric::Network => format!("{} ({})", rate(b.avg as u64), rate(b.max as u64)),
                _ => format!("{:.0}% ({:.0}%)", b.avg, b.max),
            }))
            .collect();
        if cells.iter().any(|c| c != "-") {
            let start = range.from_unix + secs * i as i64 / HISTORY_BUCKETS as i64;
            let _ = writeln!(text, "{}\t{}", local_time(start * 1000, false), cells.join("\t"));
        }
    }
    text.push_str("\nProcessos que mais pesaram (CPU média, memória, disco):\n");
    for p in &r.top {
        let _ = writeln!(text, "{} ({})\t{:.1}%\t{}\t{}", p.name, p.pid, p.cpu_percent, human(p.memory_bytes), rate(p.disk_bytes_per_sec));
    }
    Ok(text)
}

fn list_connections(args: &Value) -> Result<String, String> {
    let filter = text_arg(args, "filter")?.to_lowercase();
    let max = number(args, "max_results", 200, 1..=5000)?;
    let conns = ConnectionsCollector.sample().map_err(action_error)?;
    let procs = ProcessCollector::new().sample().map_err(action_error)?;
    let names: HashMap<u32, &str> = procs.iter().map(|p| (p.key.pid, &*p.name)).collect();
    let lines: Vec<String> = conns
        .iter()
        .map(|c| {
            let remote = c.remote.map_or("-".into(), |r| r.to_string());
            format!("{:?}\t{}\t{remote}\t{}\t{} ({})", c.protocol, c.local, if c.state.is_empty() { "-" } else { &c.state }, names.get(&c.pid).unwrap_or(&"?"), c.pid)
        })
        .filter(|line| filter.is_empty() || line.to_lowercase().contains(&filter))
        .collect();
    Ok(listing("conexão(ões)", "Protocolo\tLocal\tRemoto\tEstado\tProcesso", &lines, max))
}

/// Contagem, cabeçalho e até `max` linhas.
fn listing(what: &str, header: &str, lines: &[String], max: usize) -> String {
    let mut text = format!("{} {what}\n{header}\n", lines.len());
    for line in lines.iter().take(max) {
        text.push_str(line);
        text.push('\n');
    }
    if lines.len() > max {
        let _ = writeln!(text, "… mais {}; use filter ou aumente max_results", lines.len() - max);
    }
    text
}

fn start_text(start: StartType) -> &'static str {
    match start {
        StartType::Automatic => "automatic",
        StartType::AutomaticDelayed => "automatic_delayed",
        StartType::Manual => "manual",
        StartType::Disabled => "disabled",
        StartType::Unknown => "?",
    }
}

/// Serviços do Windows. Lista parcial vira erro: um agente não deve concluir por ela.
pub fn services() -> Result<Vec<Service>, String> {
    let sample = ServicesCollector::default().sample();
    sample.error.map_or(Ok(sample.services), |e| Err(action_error(e)))
}

fn list_services(args: &Value) -> Result<String, String> {
    let filter = text_arg(args, "filter")?.to_lowercase();
    let state = choice(args, "state", &["running", "stopped"])?;
    let max = number(args, "max_results", 100, 1..=2000)?;
    let lines: Vec<String> = services()?
        .iter()
        .filter(|s| match state {
            Some("running") => s.state == ServiceState::Running,
            Some(_) => s.state == ServiceState::Stopped,
            None => true,
        })
        .filter(|s| filter.is_empty() || format!("{} {} {}", s.name, s.display_name, s.image_path).to_lowercase().contains(&filter))
        .map(|s| format!("{}\t{}\t{:?}\t{}\t{}\t{}", s.name, s.display_name, s.state, start_text(s.start_type), s.pid, s.image_path))
        .collect();
    Ok(listing("serviço(s)", "Nome\tExibição\tEstado\tInício\tPID\tCaminho", &lines, max))
}

fn list_startup() -> Result<String, String> {
    let lines: Vec<String> = StartupCollector
        .sample()
        .iter()
        .map(|e| format!("{}\t{}\t{}\t{}", if e.enabled { "ligado" } else { "desligado" }, e.source.id(), e.name, e.command))
        .collect();
    Ok(listing("item(ns) de inicialização", "Estado\tOrigem\tNome\tComando", &lines, usize::MAX))
}

fn who_uses(args: &Value) -> Result<String, String> {
    let path = Path::new(required(args, "path")?);
    if !path.is_absolute() || !path.exists() {
        return Err(format!("caminho não encontrado (precisa ser absoluto): {}", path.display()));
    }
    filelock::who_uses(path).map(|r| crate::who::format_report(&r)).map_err(action_error)
}

fn settings(agente: &str) -> Result<String, String> {
    let mut text = String::new();
    // Uma parte indisponível não esconde as outras.
    let mut line = |label: &str, value: Result<String, String>| {
        let _ = writeln!(text, "{label}: {}", value.unwrap_or_else(|e| format!("indisponível ({e})")));
    };
    let unexpected = || Err("resposta inesperada do serviço".to_owned());
    line("Nível deste agente", service(&Request::AccessPolicyGet).and_then(|r| match r {
        Response::AccessPolicy { policy } => Ok(format!("{} ({agente})", match policy.level(agente) {
            Level::Read => "só leitura: ações são negadas",
            Level::Confirm => "confirmar: cada ação espera o ok do dono na janela do BuscaUltra",
            Level::Full => "acesso total: ações executam direto",
        })),
        _ => unexpected(),
    }));
    line("Índice (set_index_settings)", service(&Request::GetConfig).and_then(|r| match r {
        Response::Config { config } => serde_json::to_string(&config).map_err(|e| e.to_string()),
        _ => unexpected(),
    }));
    line("sensor_driver", service(&Request::DriverStatus).and_then(|r| match r {
        Response::Driver(d) => Ok(match d.state {
            DriverState::Missing => "não instalado",
            DriverState::Installed => "instalado",
            DriverState::Blocked => "bloqueado pelo Windows",
        }.into()),
        _ => unexpected(),
    }));
    line("task_manager (substitui o Gerenciador de Tarefas)", service(&Request::TaskManagerStatus).and_then(|r| match r {
        Response::TaskManager(s) => Ok(match s.state {
            TaskManagerState::Default => "desligado",
            TaskManagerState::Replaced => "ligado",
            TaskManagerState::Foreign => "outro programa já o substitui",
        }.into()),
        _ => unexpected(),
    }));
    line("admin_startup (inicia como administrador)", service(&Request::AdminStartupStatus).and_then(|r| match r {
        Response::AdminStartup(s) => Ok(if s.enabled { "ligado" } else { "desligado" }.into()),
        _ => unexpected(),
    }));
    line("Regras de processo (set_process_rule)", serde_json::to_string(&rules::load()).map_err(|e| e.to_string()));
    Ok(text)
}

fn action_log(args: &Value) -> Result<String, String> {
    let max = number(args, "max_results", 50, 1..=500)?;
    let Response::AccessLog { entries } = service(&Request::AccessLog { max })? else {
        return Err("Resposta inesperada do serviço".into());
    };
    let lines: Vec<String> = entries
        .iter()
        .rev()
        .map(|e| {
            let outcome = match e.outcome {
                Outcome::Approved => "aprovada",
                Outcome::Denied => "negada",
                Outcome::Expired => "expirou",
                Outcome::Executed => "executada",
                Outcome::Failed => "falhou",
            };
            format!("{}\t{}\t{outcome}\t{}\t{}\t{}", local_time(e.at_ms, true), e.agent, e.tool, e.summary, e.detail)
        })
        .collect();
    Ok(listing("registro(s), do mais recente ao mais antigo", "Quando\tAgente\tDesfecho\tFerramenta\tAção\tDetalhe", &lines, max))
}

pub const NOMES: &[&str] = &[
    "list_processes", "process_details", "system_performance", "system_history", "list_connections", "list_services", "list_startup",
    "who_uses", "app_settings", "action_log",
];

/// Propriedade `process` das ferramentas de processo.
pub fn process_prop() -> Value {
    json!({ "type": ["string", "integer"], "description": "PID, ou nome do executável se só houver um com esse nome." })
}

pub fn definitions() -> Vec<Value> {
    let max = |default: u32, maximum: u32| json!({ "type": "integer", "minimum": 1, "maximum": maximum, "default": default });
    vec![
        tool("list_processes", "Processos", "Processos com CPU, memória, disco, rede e GPU medidos agora (leva cerca de 1 s).", &[], json!({
            "filter": { "type": "string", "description": "Parte do nome, ou um PID." },
            "sort": { "type": "string", "enum": ["cpu", "memory", "disk", "network", "gpu", "name"], "default": "cpu" },
            "max_results": max(40, 2000)
        }), read_only()),
        tool("process_details", "Detalhes de um processo", "Caminho, linha de comando, empresa, usuário, prioridade, pai e filhos de um processo.", &["process"],
            json!({ "process": process_prop() }), read_only()),
        tool("system_performance", "Desempenho agora", "CPU, memória, discos (com saúde e temperatura), rede, GPU, NPU, bateria e sensores, medidos agora (leva cerca de 1 s).",
            &[], json!({}), read_only()),
        tool("system_history", "Histórico de desempenho", "CPU, memória, disco, rede e GPU ao longo do tempo e os processos que mais pesaram. Use para saber o que deixou o computador lento.",
            &[], json!({ "span": { "type": "string", "default": "1h", "description": "Período até agora: 1h, 24h, 7d (até 30d)." } }), read_only()),
        tool("list_connections", "Conexões de rede", "Conexões TCP e UDP com o processo dono de cada uma.", &[], json!({
            "filter": { "type": "string", "description": "Texto em qualquer coluna: porta, IP, estado (LISTEN, ESTABLISHED) ou processo." },
            "max_results": max(200, 5000)
        }), read_only()),
        tool("list_services", "Serviços do Windows", "Serviços com estado, tipo de início, PID e caminho.", &[], json!({
            "filter": { "type": "string", "description": "Parte do nome, do nome de exibição ou do caminho." },
            "state": { "type": "string", "enum": ["running", "stopped"] },
            "max_results": max(100, 2000)
        }), read_only()),
        tool("list_startup", "Inicialização do Windows", "O que inicia com o Windows: chaves Run, pasta Inicializar e tarefas agendadas de logon ou boot.", &[], json!({}), read_only()),
        tool("who_uses", "Quem está usando", "Processos que mantêm um arquivo ou pasta aberto. Use quando algo não pode ser apagado, movido ou gravado.", &["path"],
            json!({ "path": { "type": "string", "description": "Arquivo ou pasta (caminho absoluto)." } }), read_only()),
        tool("app_settings", "Estado do BuscaUltra", "Nível de permissão deste agente, configuração do índice, recursos do sistema e regras de processo. Consulte antes de mudar algo.",
            &[], json!({}), read_only()),
        tool("action_log", "Registro de ações", "Ações pedidas por agentes: aprovadas, negadas, executadas ou que falharam.", &[], json!({ "max_results": max(50, 500) }), read_only()),
    ]
}

pub fn call(name: &str, args: &Value, agente: &str) -> Option<Result<String, String>> {
    Some(match name {
        "list_processes" => list_processes(args),
        "process_details" => process_details(args),
        "system_performance" => system_performance(),
        "system_history" => system_history(args),
        "list_connections" => list_connections(args),
        "list_services" => list_services(args),
        "list_startup" => list_startup(),
        "who_uses" => who_uses(args),
        "app_settings" => settings(agente),
        "action_log" => action_log(args),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_accepts_a_number_or_a_name() {
        assert_eq!(process_arg(&json!({ "process": 42 })), Ok("42".into()));
        assert_eq!(process_arg(&json!({ "process": " notepad.exe " })), Ok("notepad.exe".into()));
        assert!(process_arg(&json!({})).is_err());
    }

    #[test]
    fn own_process_is_listed_with_its_details() {
        let text = process_details(&json!({ "process": std::process::id() })).unwrap();
        assert!(text.contains(&format!("(PID {})", std::process::id())) && text.contains("Linha de comando"), "{text}");
    }

    #[test]
    fn long_listings_say_what_was_left_out() {
        let lines: Vec<String> = (0..5).map(|i| i.to_string()).collect();
        let text = listing("itens", "N", &lines, 2);
        assert!(text.starts_with("5 itens\nN\n0\n1\n…") && text.contains("mais 3"), "{text}");
    }

    #[test]
    fn invalid_choices_are_refused_with_the_options() {
        let error = list_services(&json!({ "state": "parado" })).unwrap_err();
        assert!(error.contains("running, stopped"), "{error}");
        assert!(system_history(&json!({ "span": "ontem" })).is_err());
    }
}
