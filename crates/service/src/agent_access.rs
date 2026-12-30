//! Árbitro das permissões do MCP (regras em `buscaultra_core::agent_access`).
//!
//! - A política fica em `access.json` na pasta de dados (protegida). Arquivo ausente ou
//!   ilegível vale o padrão (`confirmar` para todos), que é o lado mais restrito.
//! - Pedidos pendentes ficam em memória, com validade e limite de quantidade.
//! - O registro vai para `access.log` (JSON por linha), com rotação por tamanho.
//! - Mudar a política e decidir pedidos só vêm da interface (BuscaUltra.exe da pasta de
//!   instalação do serviço) e passam pela autorização de sempre (`Caller::authorize`).
//!   A build `test-pipe` aceita qualquer cliente autorizado, para os testes ponta a ponta.

use std::io::{self, Write};
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use buscaultra_core::agent_access::{decide, AccessRequest, Decision, LogEntry, Outcome, PendingInfo, Policy, Verdict, MAX_AGENT_CHARS};
use buscaultra_core::config::ServiceConfig;
use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use buscaultra_core::protocol::{Request, Response};

use crate::security::Caller;

/// Validade de um pedido sem decisão (e de uma aprovação ainda não usada).
const PENDING_TTL: Duration = Duration::from_secs(300);
/// Pedidos guardados ao mesmo tempo (pendentes, aprovados ou negados à espera do agente).
const MAX_ENTRIES: usize = 32;
/// Espera máxima de um `AccessWait`, para não prender a thread do cliente.
const MAX_WAIT: Duration = Duration::from_secs(60);
const MAX_LOG_BYTES: u64 = 2 << 20;
/// Limite de textos vindos do cliente (resumo, detalhe).
const MAX_TEXT_CHARS: usize = 500;
const MAX_ARGS_BYTES: usize = 16 << 10;
const MAX_TOOL_CHARS: usize = 64;
const MAX_LOG_READ: usize = 500;
const POLICY_FILE: &str = "access.json";
const LOG_FILE: &str = "access.log";
const LOG_OLD_FILE: &str = "access.old.log";
#[cfg(not(feature = "test-pipe"))]
const INTERFACE_EXE: &str = "BuscaUltra.exe";

enum State {
    Pending,
    Approved,
    Denied(String),
}

struct Entry {
    id: u64,
    request: AccessRequest,
    created: Instant,
    state: State,
}

/// Fila de pedidos. Os métodos recebem o instante, para os testes controlarem o tempo.
struct Queue {
    next_id: u64,
    entries: Vec<Entry>,
}

impl Queue {
    const fn new() -> Self {
        Queue { next_id: 1, entries: Vec::new() }
    }

    /// Tira da fila o que passou da validade. Pendente que expira vira registro.
    fn expire(&mut self, now: Instant, events: &mut Vec<LogEntry>) {
        self.entries.retain(|e| {
            let alive = now.saturating_duration_since(e.created) < PENDING_TTL;
            if !alive && matches!(e.state, State::Pending) {
                events.push(event(&e.request, Outcome::Expired, "sem resposta do dono"));
            }
            alive
        });
    }

    /// Pedido igual a um existente (mesmo agente, ferramenta e argumentos) reaproveita a
    /// entrada: aprovado ou negado é consumido; pendente devolve o mesmo id.
    fn open(&mut self, request: AccessRequest, now: Instant, events: &mut Vec<LogEntry>) -> Verdict {
        self.expire(now, events);
        if let Some(pos) = self.entries.iter().position(|e| same_request(&e.request, &request)) {
            return match &self.entries[pos].state {
                State::Pending => Verdict::Pending { id: self.entries[pos].id },
                State::Approved => {
                    self.entries.remove(pos);
                    Verdict::Allowed
                }
                State::Denied(reason) => {
                    let reason = reason.clone();
                    self.entries.remove(pos);
                    Verdict::Denied { reason }
                }
            };
        }
        if self.entries.len() >= MAX_ENTRIES {
            events.push(event(&request, Outcome::Denied, "fila de pedidos cheia"));
            return Verdict::Denied { reason: "há pedidos demais aguardando o dono; tente mais tarde".into() };
        }
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(Entry { id, request, created: now, state: State::Pending });
        Verdict::Pending { id }
    }

    /// `None` enquanto o pedido ainda está pendente. Decidido ou desconhecido: consome e responde.
    fn take_decision(&mut self, id: u64, now: Instant, events: &mut Vec<LogEntry>) -> Option<Verdict> {
        self.expire(now, events);
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return Some(Verdict::Denied { reason: "pedido não encontrado ou expirado; repita a chamada".into() });
        };
        match &self.entries[pos].state {
            State::Pending => None,
            State::Approved => {
                self.entries.remove(pos);
                Some(Verdict::Allowed)
            }
            State::Denied(reason) => {
                let reason = reason.clone();
                self.entries.remove(pos);
                Some(Verdict::Denied { reason })
            }
        }
    }

    fn decide(&mut self, id: u64, approve: bool, now: Instant, events: &mut Vec<LogEntry>) -> Result<(), String> {
        self.expire(now, events);
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && matches!(e.state, State::Pending))
            .ok_or("pedido não está pendente (pode ter expirado)")?;
        if approve {
            entry.state = State::Approved;
            events.push(event(&entry.request, Outcome::Approved, ""));
        } else {
            entry.state = State::Denied("negado pelo dono".into());
            events.push(event(&entry.request, Outcome::Denied, "negado pelo dono"));
        }
        Ok(())
    }

    fn pending(&mut self, now: Instant, events: &mut Vec<LogEntry>) -> Vec<PendingInfo> {
        self.expire(now, events);
        self.entries
            .iter()
            .filter(|e| matches!(e.state, State::Pending))
            .map(|e| PendingInfo {
                id: e.id,
                agent: e.request.agent.clone(),
                tool: e.request.tool.clone(),
                class: e.request.class,
                summary: e.request.summary.clone(),
                args: e.request.args.clone(),
                age_secs: now.saturating_duration_since(e.created).as_secs(),
            })
            .collect()
    }
}

static QUEUE: (Mutex<Queue>, Condvar) = (Mutex::new(Queue::new()), Condvar::new());
static POLICY_LOCK: Mutex<()> = Mutex::new(());
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn lock_queue() -> MutexGuard<'static, Queue> {
    QUEUE.0.lock().unwrap_or_else(|p| p.into_inner())
}

fn same_request(a: &AccessRequest, b: &AccessRequest) -> bool {
    a.agent == b.agent && a.tool == b.tool && a.class == b.class && a.args == b.args
}

fn event(request: &AccessRequest, outcome: Outcome, detail: &str) -> LogEntry {
    LogEntry {
        at_ms: 0,
        agent: request.agent.clone(),
        tool: request.tool.clone(),
        class: request.class,
        outcome,
        summary: request.summary.clone(),
        detail: detail.into(),
    }
}

/// Atende os pedidos de permissões. Os registros são gravados fora da trava da fila.
pub fn handle(caller: &Caller, req: Request) -> Response {
    let dir = ServiceConfig::dir();
    match req {
        Request::AccessPolicyGet => Response::AccessPolicy { policy: load_policy(&dir) },
        Request::AccessPolicySet { policy } => interface_only(caller, || set_policy(&dir, &policy)),
        Request::AccessOpen { request } => open(&dir, request),
        Request::AccessWait { id, wait_ms } => {
            let verdict = wait(&dir, id, Duration::from_millis(wait_ms).min(MAX_WAIT));
            Response::Access { verdict }
        }
        Request::AccessList => {
            let mut events = Vec::new();
            let pending = lock_queue().pending(Instant::now(), &mut events);
            flush(&dir, events);
            Response::AccessList { pending }
        }
        Request::AccessDecide { id, approve } => interface_only(caller, || {
            let mut events = Vec::new();
            let result = lock_queue().decide(id, approve, Instant::now(), &mut events);
            QUEUE.1.notify_all();
            flush(&dir, events);
            match result {
                Ok(()) => Response::Ok,
                Err(message) => Response::Error { message },
            }
        }),
        Request::AccessRecord { mut entry } => {
            if !fits(&entry.summary, MAX_TEXT_CHARS) || !fits(&entry.detail, MAX_TEXT_CHARS) || !fits(&entry.tool, MAX_TOOL_CHARS) {
                return Response::Error { message: "registro inválido: texto grande demais".into() };
            }
            entry.at_ms = now_ms();
            match append_log(&dir, &[entry]) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: format!("Não foi possível gravar o registro: {e}") },
            }
        }
        Request::AccessLog { max } => Response::AccessLog { entries: read_log(&dir, max.min(MAX_LOG_READ)) },
        _ => Response::Error { message: "pedido de permissões desconhecido".into() },
    }
}

fn open(dir: &Path, request: AccessRequest) -> Response {
    if !valid(&request) {
        return Response::Error { message: "pedido de permissão inválido".into() };
    }
    let level = load_policy(dir).level(&request.agent);
    let verdict = match decide(level, request.class) {
        Decision::Allow => Verdict::Allowed,
        Decision::Deny => {
            let reason = "o nível deste agente é leitura: ações não são permitidas; o dono pode mudar isso nas configurações";
            flush(dir, vec![event(&request, Outcome::Denied, reason)]);
            Verdict::Denied { reason: reason.into() }
        }
        Decision::Confirm => {
            let mut events = Vec::new();
            let verdict = lock_queue().open(request, Instant::now(), &mut events);
            flush(dir, events);
            verdict
        }
    };
    Response::Access { verdict }
}

/// Espera a decisão até `timeout`. Sem decisão, devolve `Pending` (o cliente pode repetir).
fn wait(dir: &Path, id: u64, timeout: Duration) -> Verdict {
    let deadline = Instant::now() + timeout;
    let mut events = Vec::new();
    let mut queue = lock_queue();
    let verdict = loop {
        if let Some(verdict) = queue.take_decision(id, Instant::now(), &mut events) {
            break verdict;
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break Verdict::Pending { id };
        };
        queue = QUEUE.1.wait_timeout(queue, left).unwrap_or_else(|p| p.into_inner()).0;
    };
    drop(queue);
    flush(dir, events);
    verdict
}

fn valid(r: &AccessRequest) -> bool {
    !r.agent.is_empty()
        && r.agent.chars().count() <= MAX_AGENT_CHARS
        && !r.tool.is_empty()
        && fits(&r.tool, MAX_TOOL_CHARS)
        && fits(&r.summary, MAX_TEXT_CHARS)
        && r.args.len() <= MAX_ARGS_BYTES
}

fn fits(text: &str, max_chars: usize) -> bool {
    text.chars().count() <= max_chars
}

/// Só a interface, autorizada. A ordem barata primeiro: confere o processo antes de personificar.
fn interface_only(caller: &Caller, f: impl FnOnce() -> Response) -> Response {
    if !caller.is_interface() {
        return Response::Error { message: "Só a interface do BuscaUltra pode fazer isso.".into() };
    }
    match caller.authorize() {
        Ok(()) => f(),
        Err(error) => Response::Failed { error },
    }
}

fn set_policy(dir: &Path, policy: &Policy) -> Response {
    let _guard = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    match save_policy(dir, policy) {
        Ok(()) => Response::Ok,
        Err(e) => Response::Failed {
            error: ActionError::new(ActionErrorKind::Failed, format!("Não foi possível salvar a política: {e}")),
        },
    }
}

/// Lê a política. Ilegível vale o padrão (confirmar para todos), que é o mais restrito.
pub fn load_policy(dir: &Path) -> Policy {
    let path = dir.join(POLICY_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            crate::log(&format!("Política de permissões ilegível ({e}); usando confirmar para todos"));
            Policy::default()
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Policy::default(),
        Err(e) => {
            crate::log(&format!("Política de permissões não lida ({e}); usando confirmar para todos"));
            Policy::default()
        }
    }
}

fn save_policy(dir: &Path, policy: &Policy) -> io::Result<()> {
    let text = serde_json::to_string_pretty(policy).map_err(io::Error::other)?;
    let path = dir.join(POLICY_FILE);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

/// Acrescenta ao registro; passou de `MAX_LOG_BYTES`, o atual vira `access.old.log`.
pub fn append_log(dir: &Path, entries: &[LogEntry]) -> io::Result<()> {
    append_log_limited(dir, entries, MAX_LOG_BYTES)
}

fn append_log_limited(dir: &Path, entries: &[LogEntry], max_bytes: u64) -> io::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let _guard = LOG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let path = dir.join(LOG_FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > max_bytes) {
        std::fs::rename(&path, dir.join(LOG_OLD_FILE))?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    for entry in entries {
        let mut line = serde_json::to_string(entry).map_err(io::Error::other)?;
        line.push('\n');
        file.write_all(line.as_bytes())?;
    }
    Ok(())
}

/// Últimos `max` registros (o antigo antes do atual). Linha que não lê é pulada: pode ser
/// uma gravação interrompida, e o registro é só de consulta.
pub fn read_log(dir: &Path, max: usize) -> Vec<LogEntry> {
    let mut entries = Vec::new();
    for name in [LOG_OLD_FILE, LOG_FILE] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        entries.extend(text.lines().filter_map(|line| serde_json::from_str::<LogEntry>(line).ok()));
    }
    let skip = entries.len().saturating_sub(max);
    entries.split_off(skip)
}

/// Flush dos registros de um pedido. Falha de gravação não derruba o pedido: vai para o log do serviço.
fn flush(dir: &Path, mut events: Vec<LogEntry>) {
    let now = now_ms();
    for entry in &mut events {
        entry.at_ms = now;
    }
    if let Err(e) = append_log(dir, &events) {
        crate::log(&format!("Não foi possível gravar o registro de permissões: {e}"));
    }
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// O cliente é o BuscaUltra.exe instalado ao lado do serviço.
#[cfg(feature = "test-pipe")]
pub fn is_interface(_pipe: isize) -> bool {
    true
}

#[cfg(not(feature = "test-pipe"))]
pub fn is_interface(pipe: isize) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    let Some(expected) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join(INTERFACE_EXE))) else {
        return false;
    };
    let mut pid = 0u32;
    // SAFETY: handle do pipe da conexão atual e ponteiro de saída válido.
    if unsafe { GetNamedPipeClientProcessId(pipe as HANDLE, &mut pid) } == 0 {
        return false;
    }
    // SAFETY: consulta de processo sem herança; o handle é fechado logo abaixo.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    // SAFETY: buffer com `len` posições; o Windows grava no máximo `len` caracteres.
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len) } != 0;
    // SAFETY: handle aberto acima e ainda não fechado.
    unsafe { CloseHandle(process) };
    ok && String::from_utf16_lossy(&buf[..len as usize]).eq_ignore_ascii_case(&expected.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_core::agent_access::{Class, Level};

    fn request(tool: &str, args: &str) -> AccessRequest {
        AccessRequest { agent: "cursor".into(), tool: tool.into(), class: Class::DestructiveAction, summary: "Apagar".into(), args: args.into() }
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bu-access-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn same_request_waits_on_the_same_pending_id() {
        let mut q = Queue::new();
        let mut ev = Vec::new();
        let now = Instant::now();
        let first = q.open(request("delete", "{}"), now, &mut ev);
        let again = q.open(request("delete", "{}"), now, &mut ev);
        assert_eq!(first, Verdict::Pending { id: 1 });
        assert_eq!(again, first);
        assert_eq!(q.entries.len(), 1);
    }

    #[test]
    fn approval_is_used_once_and_only_for_same_arguments() {
        let mut q = Queue::new();
        let mut ev = Vec::new();
        let now = Instant::now();
        let Verdict::Pending { id } = q.open(request("delete", "{\"a\":1}"), now, &mut ev) else { panic!("devia abrir pendente") };
        q.decide(id, true, now, &mut ev).unwrap();
        assert_eq!(q.open(request("delete", "{\"a\":2}"), now, &mut ev), Verdict::Pending { id: 2 }, "outros argumentos não usam a aprovação");
        let other_class = AccessRequest { class: Class::ReversibleAction, ..request("delete", "{\"a\":1}") };
        assert_eq!(q.open(other_class, now, &mut ev), Verdict::Pending { id: 3 }, "outra classe não usa a aprovação");
        assert_eq!(q.take_decision(id, now, &mut ev), Some(Verdict::Allowed));
        assert!(matches!(q.open(request("delete", "{\"a\":1}"), now, &mut ev), Verdict::Pending { .. }), "aprovação não vale duas vezes");
    }

    #[test]
    fn denial_reaches_the_waiting_agent_and_is_consumed() {
        let mut q = Queue::new();
        let mut ev = Vec::new();
        let now = Instant::now();
        let Verdict::Pending { id } = q.open(request("delete", "{}"), now, &mut ev) else { panic!("devia abrir pendente") };
        assert_eq!(q.take_decision(id, now, &mut ev), None, "ainda sem decisão");
        q.decide(id, false, now, &mut ev).unwrap();
        assert_eq!(q.take_decision(id, now, &mut ev), Some(Verdict::Denied { reason: "negado pelo dono".into() }));
        assert_eq!(q.take_decision(id, now, &mut ev), Some(Verdict::Denied { reason: "pedido não encontrado ou expirado; repita a chamada".into() }));
    }

    #[test]
    fn pending_requests_expire_and_are_logged() {
        let mut q = Queue::new();
        let mut ev = Vec::new();
        let now = Instant::now();
        let Verdict::Pending { id } = q.open(request("delete", "{}"), now, &mut ev) else { panic!("devia abrir pendente") };
        let later = now + PENDING_TTL + Duration::from_secs(1);
        assert!(q.take_decision(id, later, &mut ev).is_some());
        assert!(q.entries.is_empty());
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].outcome, Outcome::Expired);
    }

    #[test]
    fn queue_refuses_new_requests_when_full() {
        let mut q = Queue::new();
        let mut ev = Vec::new();
        let now = Instant::now();
        for n in 0..MAX_ENTRIES {
            assert!(matches!(q.open(request("delete", &n.to_string()), now, &mut ev), Verdict::Pending { .. }));
        }
        let verdict = q.open(request("delete", "extra"), now, &mut ev);
        assert!(matches!(verdict, Verdict::Denied { .. }));
        assert_eq!(ev.last().map(|e| e.outcome), Some(Outcome::Denied));
    }

    #[test]
    fn only_pending_requests_can_be_decided() {
        let mut q = Queue::new();
        let mut ev = Vec::new();
        assert!(q.decide(99, true, Instant::now(), &mut ev).is_err());
    }

    #[test]
    fn policy_round_trips_and_corrupt_file_falls_back_to_confirm() {
        let dir = temp_dir("policy");
        let mut policy = Policy::default();
        policy.agents.insert("cursor".into(), Level::Full);
        save_policy(&dir, &policy).unwrap();
        assert_eq!(load_policy(&dir).level("cursor"), Level::Full);
        std::fs::write(dir.join(POLICY_FILE), "{ não é json").unwrap();
        assert_eq!(load_policy(&dir).level("cursor"), Level::Confirm);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn log_rotates_by_size_and_keeps_order() {
        let dir = temp_dir("log");
        let entries: Vec<LogEntry> = (0..6).map(|n| event(&request("delete", "{}"), Outcome::Executed, &n.to_string())).collect();
        for entry in &entries {
            append_log_limited(&dir, std::slice::from_ref(entry), 200).unwrap();
        }
        assert!(dir.join(LOG_OLD_FILE).exists(), "o arquivo passou de 200 bytes e deve ter girado");
        // Duas gerações no disco: as mais antigas somem de propósito, para o registro ter teto.
        let back = read_log(&dir, 100);
        assert!(back.len() < 6, "o giro descarta a geração mais antiga");
        assert_eq!(back.last().map(|e| e.detail.as_str()), Some("5"));
        assert_eq!(read_log(&dir, 2).iter().map(|e| e.detail.as_str()).collect::<Vec<_>>(), ["4", "5"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_requests_are_refused_before_queueing() {
        let mut long = request("delete", "{}");
        long.agent = String::new();
        assert!(!valid(&long));
        assert!(!valid(&request("delete", &"x".repeat(MAX_ARGS_BYTES + 1))));
        assert!(valid(&request("delete", "{}")));
    }
}

