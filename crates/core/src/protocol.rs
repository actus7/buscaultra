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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchParams {
    pub query: String,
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
}

fn default_count() -> usize {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Search(SearchParams),
    /// Todos os caminhos completos do resultado (para exportar/CLI).
    Export(SearchParams),
    Status,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Search(SearchResponse),
    Export { paths: Vec<String> },
    Status(StatusResponse),
    Config { config: ServiceConfig },
    Ok,
    Error { message: String },
}

pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let data = serde_json::to_vec(msg).map_err(io::Error::other)?;
    let mut frame = Vec::with_capacity(4 + data.len());
    frame.extend_from_slice(&(data.len() as u32).to_le_bytes());
    frame.extend_from_slice(&data);
    w.write_all(&frame)?;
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

impl Client {
    /// Conecta ao serviço, esperando até `timeout` se todas as instâncias estiverem ocupadas.
    pub fn connect(timeout: Duration) -> io::Result<Client> {
        let start = Instant::now();
        loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
                Ok(pipe) => return Ok(Client { pipe }),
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
