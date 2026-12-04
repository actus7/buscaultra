//! Conversa com o serviço `buscaultra-service` pelo named pipe.
//!
//! [`Worker`] roda em threads próprias: a interface nunca bloqueia esperando o
//! serviço. Buscas em sequência são agrupadas (só a mais recente roda). O
//! status tem conexão separada, para não esperar atrás de uma busca de
//! conteúdo demorada.

use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use buscaultra_core::protocol::{
    Client, Request, Response, SearchParams, SearchResponse, SpaceResponse, SPACE_BUDGET, StatusResponse, MAX_ROWS, PROTOCOL_VERSION,
};
pub use buscaultra_core::protocol::SEARCH_CANCELLED;
use eframe::egui;

use buscaultra_view::format;

mod action;
mod verify;

// ponytail: reexporta para os botões (ainda sem uso) chamarem `service::run_action`.
#[allow(unused_imports)]
pub use action::run_action;

/// Intervalo de consulta do status com a janela visível.
const STATUS_EVERY: Duration = Duration::from_millis(1500);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Erro devolvido quando o serviço não está rodando.
pub const UNAVAILABLE: &str = "service_unavailable";
/// Erro devolvido quando o serviço fala outra versão do protocolo.
pub const OUTDATED: &str = "Serviço desatualizado; reinicie/atualize o BuscaUltra.";

/// Mensagem quando o pipe não é do processo do serviço registrado no SCM.
pub const NOT_VERIFIED: &str = "Não foi possível confirmar que o pipe é do serviço BuscaUltra.";

/// Conexão aberta, a versão de protocolo que o serviço declarou (0 = serviço antigo)
/// e se o PID do servidor já foi conferido contra o SCM.
struct Link {
    client: Client,
    proto: u32,
    verified: bool,
}

/// Repetir após falha de comunicação só quando não duplica efeito: ações que mudam
/// algo (matar, instalar, ligar tarefa/cópia) não são reenviadas.
fn can_retry(req: &Request) -> bool {
    !matches!(
        req,
        Request::SetConfig { .. }
            | Request::Rescan
            | Request::Terminate { .. }
            | Request::ControlService { .. }
            | Request::DriverInstall
            | Request::TaskManagerEnable
            | Request::AdminStartupEnable
    )
}

/// Conexão com o serviço, recriada automaticamente se cair.
#[derive(Default)]
pub struct Service(Option<Link>);

impl Service {
    pub fn call(&mut self, req: Request) -> Result<Response, String> {
        self.call_with(req, false)
    }

    /// `need_verified`: só fala por uma conexão cujo servidor foi conferido (ações privilegiadas).
    fn call_with(&mut self, req: Request, need_verified: bool) -> Result<Response, String> {
        for attempt in 0..2 {
            if self.0.is_none() {
                self.0 = Some(open().map_err(|_| UNAVAILABLE.to_string())?);
            }
            let Some(link) = self.0.as_mut() else { continue };
            if !compatible(link.proto) || (need_verified && link.proto != PROTOCOL_VERSION) {
                return Err(OUTDATED.into());
            }
            if need_verified && !link.verified {
                if verify::check(&link.client).is_err() {
                    self.0 = None;
                    return Err(NOT_VERIFIED.into());
                }
                link.verified = true;
            }
            match link.client.call(&req) {
                Ok(Response::Error { message }) => return Err(message),
                Ok(r) => return Ok(r),
                Err(e) => {
                    self.0 = None;
                    if attempt != 0 || !can_retry(&req) {
                        return Err(format!("Falha de comunicação com o serviço: {e}"));
                    }
                }
            }
        }
        Err(UNAVAILABLE.into())
    }

    pub fn search(&mut self, params: SearchParams) -> Result<SearchResponse, String> {
        match self.call(Request::Search(params))? {
            Response::Search(r) => Ok(r),
            _ => Err("resposta inesperada".into()),
        }
    }

    pub fn status(&mut self) -> Result<StatusResponse, String> {
        match self.call(Request::Status)? {
            Response::Status(s) => Ok(s),
            _ => Err("resposta inesperada".into()),
        }
    }
}

/// Abre o pipe e faz o handshake. Serviço antigo não conhece `Hello` e fecha o
/// pipe sem responder: nesse caso (ou em qualquer erro) vale proto 0 e a conexão é refeita.
fn open() -> std::io::Result<Link> {
    let mut client = Client::connect(CONNECT_TIMEOUT)?;
    let proto = proto_of(client.call(&Request::Hello { proto: PROTOCOL_VERSION }));
    if proto == 0 {
        client = Client::connect(CONNECT_TIMEOUT)?;
    }
    Ok(Link { client, proto, verified: false })
}

/// Versão declarada na resposta ao `Hello`; qualquer outra coisa vale proto 0.
fn proto_of(reply: std::io::Result<Response>) -> u32 {
    match reply {
        Ok(Response::Hello { proto, .. }) => proto,
        _ => 0,
    }
}

/// Serviço antigo (0) segue funcionando; outra versão declarada é incompatível.
fn compatible(proto: u32) -> bool {
    proto == 0 || proto == PROTOCOL_VERSION
}

// ------------------------------------------------------------ worker

pub enum Job {
    /// `seq` identifica a busca; `keep` = atualização que preserva a seleção.
    Search { seq: u64, keep: bool, params: SearchParams },
    Page { epoch: u64, page: usize, params: SearchParams },
    /// Árvore de espaço de uma unidade ou pasta (modo Espaço).
    Space { seq: u64, path: String },
}

pub enum Reply {
    Search { seq: u64, keep: bool, params: SearchParams, result: Result<SearchResponse, String> },
    Page { epoch: u64, page: usize, result: Result<SearchResponse, String> },
    Status(Result<StatusResponse, String>),
    Space { seq: u64, result: Result<SpaceResponse, String> },
}

pub struct Worker {
    jobs: Sender<Job>,
    /// Identifica as buscas desta janela para o serviço poder cancelá-las.
    cancel_key: u64,
    /// Há uma busca rodando no serviço agora.
    busy: Arc<AtomicBool>,
    status: Sender<()>,
    status_visible: Arc<AtomicBool>,
    pub replies: Receiver<Reply>,
}

impl Worker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (jobs, job_rx) = channel::<Job>();
        let (status, status_rx) = channel::<()>();
        let (reply_tx, replies) = channel();
        let (status_tx, status_ctx) = (reply_tx.clone(), ctx.clone());
        let status_visible = Arc::new(AtomicBool::new(true));
        let visible = status_visible.clone();
        let cancel_key = new_cancel_key();
        let busy = Arc::new(AtomicBool::new(false));
        let running = busy.clone();
        std::thread::Builder::new()
            .name("servico".into())
            .spawn(move || {
                let mut svc = Service::default();
                while let Ok(first) = job_rx.recv() {
                    let batch: Vec<Job> = std::iter::once(first).chain(job_rx.try_iter()).collect();
                    for reply in run_batch(&mut svc, batch, cancel_key, &running) {
                        if reply_tx.send(reply).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .expect("thread do serviço");
        std::thread::Builder::new()
            .name("status".into())
            .spawn(move || {
                // O relógio fica aqui, não na interface: ela só acorda quando o
                // status muda (com o índice em dia, a janela parada não repinta).
                let mut svc = Service::default();
                let mut last = None;
                loop {
                    match status_rx.recv_timeout(STATUS_EVERY) {
                        Ok(()) => {
                            // Pedido explícito: responde mesmo sem mudança.
                            status_rx.try_iter().for_each(drop);
                            last = None;
                        }
                        Err(RecvTimeoutError::Timeout) if !visible.load(Ordering::Relaxed) => continue,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let status = svc.status();
                    // ponytail: compara pelo Debug (StatusResponse não tem PartialEq).
                    let key = format!("{status:?}");
                    if last.as_ref() == Some(&key) {
                        continue;
                    }
                    last = Some(key);
                    if status_tx.send(Reply::Status(status)).is_err() {
                        return;
                    }
                    status_ctx.request_repaint();
                }
            })
            .expect("thread do status");
        Self { jobs, cancel_key, busy, status, status_visible, replies }
    }

    pub fn send(&self, job: Job) {
        // Busca nova do usuário com outra em andamento: a antiga fica obsoleta.
        // Atualizações automáticas (keep) não cancelam: com a indexação em
        // paralelo elas chegam o tempo todo e uma busca longa nunca terminaria.
        if matches!(job, Job::Search { keep: false, .. }) && self.busy.load(Ordering::Relaxed) {
            let key = self.cancel_key;
            let _ = std::thread::Builder::new().name("cancelar".into()).spawn(move || {
                let _ = Service::default().call(Request::Cancel { key });
            });
        }
        let _ = self.jobs.send(job);
    }

    /// Pede o status agora (ao mostrar a janela, depois de instalar o serviço…).
    pub fn request_status(&self) {
        let _ = self.status.send(());
    }

    /// Com a janela oculta o status não é consultado.
    pub fn set_status_visible(&self, visible: bool) {
        self.status_visible.store(visible, Ordering::Relaxed);
    }
}

/// O que fazer com um lote de pedidos acumulados.
#[derive(Default)]
struct Plan {
    search: Option<(u64, bool, SearchParams)>,
    pages: Vec<(u64, usize, SearchParams)>,
    /// Só o último pedido de espaço vale.
    space: Option<(u64, String)>,
}

/// Só a última busca vale (as anteriores ficaram obsoletas); páginas apenas se
/// não houver busca nova.
fn plan(batch: Vec<Job>) -> Plan {
    let mut plan = Plan::default();
    for job in batch {
        match job {
            Job::Search { seq, keep, params } => {
                // Uma busca nova (keep = false) descartada vence a preservação da seleção.
                let keep = keep && plan.search.as_ref().is_none_or(|(_, k, _)| *k);
                plan.search = Some((seq, keep, params));
            }
            Job::Page { epoch, page, params } => plan.pages.push((epoch, page, params)),
            Job::Space { seq, path } => plan.space = Some((seq, path)),
        }
    }
    if plan.search.is_some() {
        plan.pages.clear();
    }
    plan
}

/// Chave aleatória o bastante para outro processo não adivinhar.
fn new_cancel_key() -> u64 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(std::process::id())
}

fn run_batch(svc: &mut Service, batch: Vec<Job>, cancel_key: u64, busy: &AtomicBool) -> Vec<Reply> {
    let plan = plan(batch);
    let mut out = Vec::new();
    if let Some((seq, keep, params)) = plan.search {
        busy.store(true, Ordering::Relaxed);
        let result = svc.search(SearchParams { cancel_key: Some(cancel_key), ..params.clone() });
        busy.store(false, Ordering::Relaxed);
        out.push(Reply::Search { seq, keep, params, result });
    }
    for (epoch, page, params) in plan.pages {
        out.push(Reply::Page { epoch, page, result: svc.search(params) });
    }
    if let Some((seq, path)) = plan.space {
        let result = match svc.call(Request::Space { path, budget: SPACE_BUDGET }) {
            Ok(Response::Space(s)) => Ok(s),
            Ok(_) => Err("resposta inesperada".into()),
            Err(e) => Err(e),
        };
        out.push(Reply::Space { seq, result });
    }
    out
}

// ------------------------------------------------------------ exportação

fn csv_text(value: &str) -> String {
    let formula = value.trim_start().starts_with(['=', '+', '-', '@']) || value.starts_with(['\t', '\r', '\n']);
    format!("\"{}{}\"", if formula { "'" } else { "" }, value.replace('"', "\"\""))
}

/// ms Unix → FILETIME (formato do EFU).
fn filetime(ms: i64) -> u64 {
    if ms == 0 {
        return 0;
    }
    ((i128::from(ms) + 11_644_473_600_000) * 10_000).clamp(0, i128::from(u64::MAX)) as u64
}

/// Exporta todos os resultados para CSV, TXT ou EFU (lista de arquivos), pela extensão de `path`.
/// Bloqueia: chame fora da thread da interface.
pub fn export(path: &Path, params: &SearchParams) -> Result<(), String> {
    // Conexão dedicada: a busca interativa tem seu próprio cache de páginas.
    let mut svc = Service::default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (txt, efu) = (ext == "txt", ext == "efu");
    let parent = path.parent().ok_or("Destino da exportação inválido")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut writer = BufWriter::new(file.as_file_mut());
    // BOM para Excel e Bloco de Notas reconhecerem UTF-8.
    writer.write_all(&[0xEF, 0xBB, 0xBF]).map_err(|e| e.to_string())?;
    let mut out = String::from(if txt {
        ""
    } else if efu {
        "Filename,Size,Date Modified,Date Created,Attributes\r\n"
    } else {
        "Nome,Pasta,Tamanho,Modificado,Criado\r\n"
    });
    let mut offset = 0;
    let mut snapshot = None;
    loop {
        let page = SearchParams { offset, count: MAX_ROWS, snapshot, ..params.clone() };
        let r = svc.search(page).map_err(|message| {
            if matches!(message.as_str(), "search_snapshot_expired" | "search_index_changed") {
                "O índice mudou durante a exportação. Tente novamente.".into()
            } else {
                message
            }
        })?;
        snapshot = (!r.snapshot.is_empty()).then_some(r.snapshot);
        for row in &r.rows {
            let size = if row.is_dir { String::new() } else { row.size.to_string() };
            if txt {
                out.push_str(&row.full_path());
                out.push_str("\r\n");
            } else if efu {
                let q = format!("\"{}\"", row.full_path().replace('"', "\"\""));
                let line = format!("{q},{size},{},{},{}\r\n", filetime(row.modified), filetime(row.created), row.attrs);
                out.push_str(&line);
            } else {
                let line = format!(
                    "{},{},{size},{},{}\r\n",
                    csv_text(&row.name),
                    csv_text(&row.path),
                    format::date(row.modified),
                    format::date(row.created)
                );
                out.push_str(&line);
            }
        }
        writer.write_all(out.as_bytes()).map_err(|e| e.to_string())?;
        out.clear();
        offset += r.rows.len();
        if r.rows.is_empty() || offset >= r.total {
            break;
        }
    }
    writer.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| format!("Não foi possível salvar: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_text_and_disables_formulas() {
        assert_eq!(csv_text("normal,\"arquivo\""), "\"normal,\"\"arquivo\"\"\"");
        assert_eq!(csv_text("=1+2.txt"), "\"'=1+2.txt\"");
        assert_eq!(csv_text(" @arquivo"), "\"' @arquivo\"");
    }

    fn params() -> SearchParams {
        serde_json::from_str(r#"{"query":"x"}"#).unwrap()
    }

    #[test]
    fn batch_keeps_only_latest_search_and_drops_stale_pages() {
        let p = plan(vec![
            Job::Page { epoch: 1, page: 3, params: params() },
            Job::Search { seq: 1, keep: false, params: params() },
            Job::Search { seq: 2, keep: true, params: params() },
        ]);
        // A busca descartada não preservava a seleção, então a vencedora também não.
        assert!(matches!(p.search, Some((2, false, _))));
        assert!(p.pages.is_empty());
    }

    #[test]
    fn batch_without_search_fetches_all_pages() {
        let p = plan(vec![
            Job::Page { epoch: 1, page: 3, params: params() },
            Job::Page { epoch: 1, page: 4, params: params() },
        ]);
        assert!(p.search.is_none());
        assert_eq!(p.pages.iter().map(|(_, page, _)| *page).collect::<Vec<_>>(), [3, 4]);
    }

    #[test]
    fn hello_failure_from_old_service_means_proto_zero() {
        // Serviço antigo fecha o pipe no pedido desconhecido: EOF vira proto 0.
        let eof = std::io::Error::from(std::io::ErrorKind::UnexpectedEof);
        assert_eq!(proto_of(Err(eof)), 0);
        assert_eq!(proto_of(Ok(Response::Error { message: "x".into() })), 0);
        assert_eq!(proto_of(Ok(Response::Ok)), 0);
    }

    #[test]
    fn hello_reply_gives_the_declared_proto() {
        let reply = Response::Hello { proto: PROTOCOL_VERSION, version: "1.3.1".into() };
        assert_eq!(proto_of(Ok(reply)), PROTOCOL_VERSION);
    }

    #[test]
    fn old_and_matching_services_are_compatible_but_others_are_not() {
        assert!(compatible(0));
        assert!(compatible(PROTOCOL_VERSION));
        assert!(!compatible(PROTOCOL_VERSION + 1));
    }
}
