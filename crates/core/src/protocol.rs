//! Protocolo IPC entre o serviço (SYSTEM) e os clientes (interface e CLI).
//!
//! Transporte: named pipe `\\.\pipe\buscaultra`, mensagens JSON com prefixo de
//! tamanho (u32 little-endian).

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::ServiceConfig;
use crate::query::SearchOptions;
use crate::search::{Row, SortField};

pub const PIPE_NAME: &str = r"\\.\pipe\buscaultra";
/// Limite para mensagens vindas de clientes (proteção do serviço).
pub const MAX_REQUEST: usize = 1 << 20;
/// Limite para respostas (exportações grandes).
pub const MAX_RESPONSE: usize = 512 << 20;
/// Máximo de linhas por página.
pub const MAX_ROWS: usize = 5000;
/// Versão do protocolo. Sobe quando uma mudança quebra a compatibilidade.
pub const PROTOCOL_VERSION: u32 = 1;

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

/// Cliente síncrono do serviço.
pub struct Client {
    pipe: std::fs::File,
}

#[cfg(windows)]
fn validate_pipe_owner(pipe: &std::fs::File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION};

    let mut owner = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: o pipe permite READ_CONTROL e o descritor retornado mantém o SID vivo.
    let result = unsafe {
        GetSecurityInfo(pipe.as_raw_handle(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION,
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
                    FILE_APPEND_DATA, FILE_GENERIC_READ, FILE_GENERIC_WRITE, SECURITY_IMPERSONATION,
                };
                // FILE_APPEND_DATA equivale a FILE_CREATE_PIPE_INSTANCE para named pipes.
                options.access_mode((FILE_GENERIC_READ | FILE_GENERIC_WRITE) & !FILE_APPEND_DATA)
                    .security_qos_flags(SECURITY_IMPERSONATION);
            }
            match options.open(PIPE_NAME) {
                Ok(pipe) => {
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
        write_frame(&mut self.pipe, req)?;
        read_frame(&mut self.pipe, MAX_RESPONSE)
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
    fn protocol_hello_wire_format_is_snake_case() {
        let json = serde_json::to_string(&Request::Hello { proto: 1 }).unwrap();
        assert_eq!(json, r#"{"type":"hello","proto":1}"#);
    }
}
