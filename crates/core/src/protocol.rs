//! Protocolo IPC entre o serviço (SYSTEM) e os clientes (interface e CLI).
//!
//! Transporte: named pipe `\\.\pipe\buscaultra`, mensagens JSON com prefixo de
//! tamanho (u32 little-endian).

use std::io::{self, Read, Write};
use std::os::windows::io::OwnedHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::agent_access::{AccessRequest, LogEntry, PendingInfo, Policy, Verdict};
use crate::config::ServiceConfig;
use crate::pipe::Pipe;
use crate::privileged::{ActionError, AdminStartupStatus, DiskDetails, DriverStatus, HandleReport, NetworkSnapshot, PriorityLevel, ProcessRef, SensorSnapshot, ServiceOp, ServiceStartKind, TaskManagerStatus};
use crate::query::SearchOptions;
use crate::search::{Row, SortField};

pub const PIPE_NAME: &str = r"\\.\pipe\buscaultra";

/// Nome do pipe usado por servidor e cliente. Só builds com a feature `test-pipe`
/// aceitam trocar o nome (`BUSCAULTRA_TEST_PIPE`), para testes ponta a ponta.
pub fn pipe_name() -> String {
    #[cfg(feature = "test-pipe")]
    if let Ok(name) = std::env::var("BUSCAULTRA_TEST_PIPE") {
        return name;
    }
    PIPE_NAME.to_string()
}
/// Nome do serviço no SCM (o cliente confere o PID do servidor contra ele).
pub const SERVICE_NAME: &str = "BuscaUltra";
/// Limite para mensagens vindas de clientes (proteção do serviço).
pub const MAX_REQUEST: usize = 1 << 20;
/// Limite para respostas (exportações grandes).
pub const MAX_RESPONSE: usize = 512 << 20;
/// Máximo de linhas por página.
pub const MAX_ROWS: usize = 5000;
/// Versão do protocolo. Sobe quando uma mudança quebra a compatibilidade.
pub const PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchParams {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_query: Option<String>,
    #[serde(default)]
    pub options: SearchOptions,
    #[serde(default)]
    pub sort: SortField,
    #[serde(default)]
    pub descending: bool,
    /// Chaves de desempate depois de `sort`/`descending`, em ordem de prioridade.
    /// Serviços antigos ignoram este campo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub then_by: Vec<(SortField, bool)>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_count")]
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    /// Chave do cliente para [`Request::Cancel`] (só a busca mais recente com
    /// esta chave pode ser cancelada). `None` = não cancelável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_key: Option<u64>,
    /// Item apagado depois da busca só some da página, em vez de invalidar o resultado. Para
    /// listagens longas: a página pode vir menor, então a seguinte começa em `offset + count`.
    /// Serviços antigos ignoram este campo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_missing: bool,
}

impl SearchParams {
    /// Todas as chaves de ordenação: a principal seguida das de desempate.
    pub fn sort_keys(&self) -> Vec<(SortField, bool)> {
        std::iter::once((self.sort, self.descending)).chain(self.then_by.iter().copied()).collect()
    }
}

/// Erro de uma busca interrompida por [`Request::Cancel`].
pub const SEARCH_CANCELLED: &str = "search_cancelled";

fn default_count() -> usize {
    100
}

/// Itens por resposta de espaço (o treemap agrupa o resto).
pub const SPACE_BUDGET: usize = 20_000;
pub const MAX_SPACE_BUDGET: usize = 100_000;

fn default_space_budget() -> usize {
    SPACE_BUDGET
}

/// Árvore de espaço a partir de uma pasta.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpaceResponse {
    /// Caminho completo da pasta em foco.
    pub path: String,
    pub root: crate::space::SpaceNode,
    pub categories: Vec<crate::space::CategoryTotal>,
    /// Tamanho e espaço livre da unidade (0 se desconhecido).
    pub capacity: u64,
    pub free: u64,
    pub generation: u64,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Handshake de versão. Serviços antigos não conhecem este pedido e fecham o pipe.
    Hello { proto: u32 },
    Search(SearchParams),
    /// Interrompe a busca de conteúdo em andamento com esta `cancel_key`.
    Cancel { key: u64 },
    Status,
    /// Uso de espaço a partir de uma unidade (`C:`) ou pasta, com no máximo `budget` itens.
    Space {
        path: String,
        #[serde(default = "default_space_budget")]
        budget: usize,
    },
    GetConfig,
    SetConfig { config: ServiceConfig },
    Rescan,
    /// Encerra um processo (e, com `tree`, a árvore dele). Exige autorização do chamador.
    Terminate { target: ProcessRef, tree: bool },
    Priority { target: ProcessRef, level: PriorityLevel },
    Efficiency { target: ProcessRef, on: bool },
    Suspend { target: ProcessRef, suspend: bool },
    ApplyRule { target: ProcessRef, priority: Option<PriorityLevel>, efficiency: Option<bool> },
    ControlService { name: String, op: ServiceOp },
    ServiceStartType { name: String, start: ServiceStartKind },
    CloseConnection { local_address: String, local_port: u16, remote_address: String, remote_port: u16 },
    FindHandles { paths: Vec<String> },
    NetworkSnapshot,
    DiskDetails { index: u32 },
    SensorSnapshot,
    DriverStatus,
    DriverInstall,
    TaskManagerStatus,
    TaskManagerEnable,
    TaskManagerDisable,
    AdminStartupStatus,
    AdminStartupEnable,
    AdminStartupDisable,
    /// Liga ou desliga um item de inicialização da máquina (HKLM, pasta comum ou tarefa).
    /// `source`: `StartupSource::id` do `sys`. Serviços antigos não conhecem este pedido.
    SetStartup { name: String, source: String, enabled: bool },
    /// Exclusão forçada (permanente) de arquivos/pastas em uso ou bloqueados. `kill` encerra
    /// antes os processos donos não críticos. Serviços antigos não conhecem este pedido.
    ForceDelete {
        paths: Vec<String>,
        #[serde(default)]
        kill: bool,
    },
    /// Política de permissões do MCP. Ler política, pendentes e registro: qualquer cliente.
    /// Mudar a política e decidir pedidos: só a interface (ver `service/src/agent_access.rs`).
    /// Serviços antigos não conhecem estes pedidos e fecham o pipe: o cliente nega a ação.
    AccessPolicyGet,
    AccessPolicySet { policy: Policy },
    /// Abre (ou reaproveita) o pedido de uma ação; a resposta já traz o veredito.
    AccessOpen { request: AccessRequest },
    /// Espera até `wait_ms` a decisão do pedido `id` (0 = só consulta).
    AccessWait { id: u64, wait_ms: u64 },
    AccessList,
    AccessDecide { id: u64, approve: bool },
    /// Registra o resultado de uma ação executada ou que falhou.
    AccessRecord { entry: LogEntry },
    AccessLog { max: usize },
}

/// Resultado da exclusão forçada de um caminho.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ForceResult {
    /// Removido agora.
    Removed,
    /// Bloqueado: será removido na próxima inicialização do Windows.
    AtReboot,
    /// Recusado antes de agir (caminho protegido, processo crítico...).
    Refused { reason: String },
    /// Falhou em todas as etapas.
    Failed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForceOutcome {
    pub path: String,
    pub result: ForceResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SearchResponse {
    pub total: usize,
    pub offset: usize,
    pub rows: Vec<Row>,
    pub highlights: Vec<String>,
    pub elapsed_ms: f64,
    pub generation: u64,
    #[serde(default)]
    pub snapshot: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum VolumeState {
    Scanning,
    Ready,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeStatus {
    pub root: String,
    pub label: String,
    pub filesystem: String,
    pub method: crate::index::Method,
    pub state: VolumeState,
    pub entries: usize,
    pub scan_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StatusResponse {
    pub version: String,
    pub total: usize,
    pub generation: u64,
    pub volumes: Vec<VolumeStatus>,
    pub elevated: bool,
    #[serde(default)]
    pub can_manage_index: bool,
    /// Índice de conteúdo (ausente quando desativado ou sem volumes NTFS).
    #[serde(default)]
    pub content: Option<ContentStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ContentStatus {
    pub indexed: u64,
    /// Arquivos aguardando leitura.
    pub pending: u64,
    pub bytes_on_disk: u64,
    /// Tudo conferido e indexado: `content:` sem outro filtro é confiável.
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Hello { proto: u32, version: String },
    Search(SearchResponse),
    Status(StatusResponse),
    Space(SpaceResponse),
    Config { config: ServiceConfig },
    Ok,
    Error { message: String },
    /// Falha estruturada de uma operação privilegiada.
    Failed { error: ActionError },
    Network(NetworkSnapshot),
    DiskDetails(DiskDetails),
    Sensors(SensorSnapshot),
    Handles(HandleReport),
    Driver(DriverStatus),
    TaskManager(TaskManagerStatus),
    AdminStartup(AdminStartupStatus),
    /// Um resultado por caminho pedido, na mesma ordem.
    ForceDeleted { results: Vec<ForceOutcome> },
    AccessPolicy { policy: Policy },
    Access { verdict: Verdict },
    AccessList { pending: Vec<PendingInfo> },
    AccessLog { entries: Vec<LogEntry> },
}

pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    struct Frame(Vec<u8>);
    impl Write for Frame {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > MAX_RESPONSE + 4 - self.0.len() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "mensagem grande demais"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    let mut frame = Frame(vec![0; 4]);
    serde_json::to_writer(&mut frame, msg).map_err(io::Error::other)?;
    let len = (frame.0.len() - 4) as u32;
    // O servidor personifica o autor da última mensagem lida do pipe.
    frame.0[..4].copy_from_slice(&len.to_le_bytes());
    w.write_all(&frame.0)?;
    w.flush()
}

pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(r: &mut R, max: usize) -> io::Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "mensagem grande demais"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Tempo máximo de uma chamada ao serviço (pedido e resposta). Fica acima do prazo de
/// varredura do serviço (`SCAN_TIMEOUT`, 60 s em `ops.rs`), para o serviço responder
/// "demorou demais" antes de o cliente desistir.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(90);

/// Cliente síncrono do serviço. O pipe é aberto com E/S sobreposta para que cada chamada tenha prazo.
pub struct Client {
    pipe: Pipe,
}

#[cfg(windows)]
fn validate_pipe_owner(pipe: &Pipe) -> io::Result<()> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION};

    let mut owner = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: o pipe permite READ_CONTROL e o descritor retornado mantém o SID vivo.
    let result = unsafe {
        GetSecurityInfo(pipe.raw(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION,
            &mut owner, null_mut(), null_mut(), null_mut(), &mut descriptor)
    };
    if result != 0 { return Err(io::Error::from_raw_os_error(result as i32)); }
    let trusted = !owner.is_null() && (unsafe {
        IsWellKnownSid(owner, WinLocalSystemSid) != 0 || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
    } || owned_by_current_standard_user(owner));
    unsafe { LocalFree(descriptor) };
    if trusted { Ok(()) } else { Err(io::Error::new(io::ErrorKind::PermissionDenied, "proprietário do pipe não confiável")) }
}

#[cfg(windows)]
fn owned_by_current_standard_user(owner: windows_sys::Win32::Security::PSID) -> bool {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token = null_mut();
    // SAFETY: handle do processo atual e ponteiro de saída válido.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 { return false; }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut read = 0;
    // SAFETY: buffers alinhados e tamanho fornecido para as duas consultas ao token.
    unsafe {
        if GetTokenInformation(token.as_raw_handle(), TokenElevation, (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32, &mut read) == 0 || elevation.TokenIsElevated != 0
        {
            return false;
        }
        let mut user = [0usize; 24]; // Espaço para TOKEN_USER seguido de um SID (até 68 bytes).
        if GetTokenInformation(token.as_raw_handle(), TokenUser, user.as_mut_ptr().cast(), size_of_val(&user) as u32, &mut read) == 0 {
            return false;
        }
        let user = &*user.as_ptr().cast::<TOKEN_USER>();
        EqualSid(owner, user.User.Sid) != 0
    }
}

impl Client {
    /// Conecta ao serviço, esperando até `timeout` se todas as instâncias estiverem ocupadas.
    pub fn connect(timeout: Duration) -> io::Result<Client> {
        let start = Instant::now();
        loop {
            let mut options = std::fs::OpenOptions::new();
            options.read(true).write(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::{
                    FILE_APPEND_DATA, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE, SECURITY_IMPERSONATION,
                };
                // FILE_APPEND_DATA equivale a FILE_CREATE_PIPE_INSTANCE para named pipes.
                options.access_mode((FILE_GENERIC_READ | FILE_GENERIC_WRITE) & !FILE_APPEND_DATA)
                    .security_qos_flags(SECURITY_IMPERSONATION)
                    .custom_flags(FILE_FLAG_OVERLAPPED);
            }
            match options.open(pipe_name()) {
                Ok(file) => {
                    let pipe = Pipe::new(OwnedHandle::from(file))?;
                    #[cfg(windows)]
                    validate_pipe_owner(&pipe)?;
                    return Ok(Client { pipe });
                }
                // 231 = ERROR_PIPE_BUSY
                Err(e) if e.raw_os_error() == Some(231) && start.elapsed() < timeout => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn call(&mut self, req: &Request) -> io::Result<Response> {
        self.call_with_timeout(req, CALL_TIMEOUT)
    }

    /// Como `call`, com prazo próprio (usado pelos testes).
    fn call_with_timeout(&mut self, req: &Request, timeout: Duration) -> io::Result<Response> {
        self.pipe.set_timeout(timeout);
        write_frame(&mut self.pipe, req)?;
        read_frame(&mut self.pipe, MAX_RESPONSE)
    }

    /// PID do processo que atende esta conexão (para conferir contra o SCM).
    #[cfg(windows)]
    pub fn server_pid(&self) -> io::Result<u32> {
        use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
        let mut pid = 0;
        // SAFETY: handle do pipe aberto por esta conexão; ponteiro de saída válido.
        if unsafe { GetNamedPipeServerProcessId(self.pipe.raw(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(req: &Request) -> Request {
        let mut buf = Vec::new();
        write_frame(&mut buf, req).unwrap();
        read_frame(&mut buf.as_slice(), MAX_REQUEST).unwrap()
    }

    #[test]
    fn protocol_hello_round_trips() {
        let back = round_trip(&Request::Hello { proto: PROTOCOL_VERSION });
        assert!(matches!(back, Request::Hello { proto } if proto == PROTOCOL_VERSION));

        let mut buf = Vec::new();
        let reply = Response::Hello { proto: PROTOCOL_VERSION, version: "1.3.1".into() };
        write_frame(&mut buf, &reply).unwrap();
        let back: Response = read_frame(&mut buf.as_slice(), MAX_RESPONSE).unwrap();
        assert!(matches!(back, Response::Hello { proto, version } if proto == PROTOCOL_VERSION && version == "1.3.1"));
    }

    #[test]
    fn privileged_requests_round_trip_with_snake_case_tags() {
        let target = ProcessRef { pid: 42, birth: 7 };
        let json = serde_json::to_string(&Request::Terminate { target, tree: true }).unwrap();
        assert_eq!(json, r#"{"type":"terminate","target":{"pid":42,"birth":7},"tree":true}"#);
        let back = round_trip(&Request::ControlService { name: "Spooler".into(), op: ServiceOp::Restart });
        assert!(matches!(back, Request::ControlService { op: ServiceOp::Restart, .. }));
    }

    #[test]
    fn search_without_then_by_keeps_single_key_sort() {
        let old: SearchParams = serde_json::from_str(r#"{"query":"x","sort":"size","descending":true}"#).unwrap();
        assert!(old.then_by.is_empty());
        assert_eq!(old.sort_keys(), vec![(SortField::Size, true)]);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("then_by"), "campo vazio não vai ao fio");
    }

    #[test]
    fn force_delete_round_trips_and_defaults_kill_to_false() {
        let back = round_trip(&Request::ForceDelete { paths: vec![r"C:\x.bin".into()], kill: true });
        assert!(matches!(back, Request::ForceDelete { kill: true, ref paths } if paths.len() == 1));
        let old: Request = serde_json::from_str(r#"{"type":"force_delete","paths":["C:\\a"]}"#).unwrap();
        assert!(matches!(old, Request::ForceDelete { kill: false, .. }));
    }

    #[test]
    fn force_results_carry_their_reason_on_the_wire() {
        let reply = Response::ForceDeleted {
            results: vec![ForceOutcome { path: r"C:\a".into(), result: ForceResult::Refused { reason: "protegido".into() } }],
        };
        let json = serde_json::to_string(&reply).unwrap();
        assert!(json.contains(r#""outcome":"refused""#) && json.contains("protegido"), "{json}");
        let mut buf = Vec::new();
        write_frame(&mut buf, &reply).unwrap();
        let back: Response = read_frame(&mut buf.as_slice(), MAX_RESPONSE).unwrap();
        assert!(matches!(back, Response::ForceDeleted { results } if results[0].result != ForceResult::AtReboot));
    }

    #[test]
    fn protocol_hello_wire_format_is_snake_case() {
        let json = serde_json::to_string(&Request::Hello { proto: 1 }).unwrap();
        assert_eq!(json, r#"{"type":"hello","proto":1}"#);
    }

    #[cfg(windows)]
    #[test]
    fn call_gives_up_when_server_stays_silent() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
        use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};
        let name = format!(r"\\.\pipe\buscaultra-test-silent-{}", std::process::id());
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: nome terminado em zero; sem descritor de segurança (padrão do sistema).
        let raw = unsafe {
            CreateNamedPipeW(wide.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_WAIT, 1, 4096, 4096, 0, std::ptr::null())
        };
        assert_ne!(raw, windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE, "{}", io::Error::last_os_error());
        // O servidor fica calado: nunca lê nem responde.
        // SAFETY: handle recém-criado, posse transferida ao `Pipe`.
        let server = Pipe::new(unsafe { OwnedHandle::from_raw_handle(raw) }).unwrap();
        let file = std::fs::OpenOptions::new().read(true).write(true).custom_flags(FILE_FLAG_OVERLAPPED).open(&name).unwrap();
        server.connect().unwrap();
        let mut client = Client { pipe: Pipe::new(OwnedHandle::from(file)).unwrap() };
        let started = Instant::now();
        let err = client.call_with_timeout(&Request::Hello { proto: PROTOCOL_VERSION }, Duration::from_millis(50)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(server);
    }
}
