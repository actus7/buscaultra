//! Tráfego de rede por processo via ETW (sessão privada do sistema, com
//! fallback no provedor Microsoft-Windows-Kernel-Network).
//!
//! Só o serviço privilegiado abre a sessão (`NetTracker`); a decodificação
//! dos eventos e a soma ficam em funções puras, testadas com eventos
//! fabricados, sem sessão real.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FLAG_NETWORK_TCPIP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, EVENT_TRACE_SYSTEM_LOGGER_MODE,
    EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    PROCESSTRACE_HANDLE, ProcessTrace, StartTraceW, TRACE_LEVEL_INFORMATION, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, PCWSTR, PWSTR};

const KERNEL_NETWORK: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
const TCP_IP: GUID = GUID::from_u128(0x9a280ac0_c8e0_11d1_84e2_00c04fb998a2);
const UDP_IP: GUID = GUID::from_u128(0xbf3a50c5_a9c9_4988_a005_2df0b7c80f80);
const KEYWORD_IPV4: u64 = 0x10;
const KEYWORD_IPV6: u64 = 0x20;
/// Valor de falha do `OpenTraceW` (INVALID_PROCESSTRACE_HANDLE).
const INVALID_TRACE: u64 = u64::MAX;
/// Bytes de payload necessários: PID (u32) e tamanho (u32).
const PAYLOAD_LEN: usize = 8;
/// Folga para o nome da sessão que o ETW copia de volta (em UTF-16).
const NAME_ROOM_CHARS: usize = 1024;

/// Bytes acumulados por PID desde a última leitura: (enviados, recebidos).
pub type Totals = HashMap<u32, (u64, u64)>;

/// Decide o sentido de um evento: `Some(true)` = enviado, `Some(false)` =
/// recebido, `None` = não é dado de rede (retransmissões e controle ficam de fora).
pub fn direction(provider: GUID, id: u16, opcode: u8, version: u8) -> Option<bool> {
    if provider == KERNEL_NETWORK {
        match id {
            10 | 26 | 42 | 58 => Some(true),
            11 | 27 | 43 | 59 => Some(false),
            _ => None,
        }
    } else if (provider == TCP_IP || provider == UDP_IP) && version >= 2 {
        match opcode {
            10 | 26 => Some(true),
            11 | 27 => Some(false),
            _ => None,
        }
    } else {
        None
    }
}

/// Lê PID e tamanho (u32 little-endian cada) do início do payload.
pub fn decode(payload: &[u8]) -> Option<(u32, u64)> {
    let head = payload.get(..PAYLOAD_LEN)?;
    let pid = u32::from_le_bytes(head[0..4].try_into().ok()?);
    let size = u32::from_le_bytes(head[4..8].try_into().ok()?);
    Some((pid, u64::from(size)))
}

/// Soma um evento aos totais; saturante para nunca estourar.
pub fn add(totals: &mut Totals, pid: u32, sent: bool, bytes: u64) {
    let entry = totals.entry(pid).or_default();
    if sent {
        entry.0 = entry.0.saturating_add(bytes);
    } else {
        entry.1 = entry.1.saturating_add(bytes);
    }
}

/// Sessão ETW ativa. Ao cair (`Drop`), para a sessão e espera a thread de consumo.
pub struct NetTracker {
    session: CONTROLTRACE_HANDLE,
    trace: PROCESSTRACE_HANDLE,
    totals: Arc<Mutex<Totals>>,
    consumer: Option<JoinHandle<()>>,
}

impl NetTracker {
    /// Abre a sessão. Sem direito (ou sem ETW), devolve o erro do Windows.
    pub fn start(session_name: &str) -> io::Result<Self> {
        match Self::start_source(session_name, Source::System) {
            Ok(tracker) => Ok(tracker),
            Err(_) => Self::start_source(session_name, Source::Manifest),
        }
    }

    /// Entrega os bytes acumulados desde a leitura anterior e zera os totais.
    pub fn take(&self) -> Totals {
        match self.totals.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    fn start_source(session_name: &str, source: Source) -> io::Result<Self> {
        let name = wide(session_name);
        let mut props = Properties::new(session_name, source)?;
        let mut session = CONTROLTRACE_HANDLE::default();
        let mut status = unsafe { StartTraceW(&mut session, PCWSTR(name.as_ptr()), props.as_mut()) };
        if status == ERROR_ALREADY_EXISTS {
            // Sobra de uma execução que não terminou limpa (ou do serviço): para e tenta de novo.
            stop_session(session_name);
            props = Properties::new(session_name, source)?;
            status = unsafe { StartTraceW(&mut session, PCWSTR(name.as_ptr()), props.as_mut()) };
        }
        check(status, "StartTraceW")?;
        if source == Source::Manifest {
            let enabled = unsafe {
                EnableTraceEx2(
                    session,
                    &KERNEL_NETWORK,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                    TRACE_LEVEL_INFORMATION as u8,
                    KEYWORD_IPV4 | KEYWORD_IPV6,
                    0,
                    0,
                    None,
                )
            };
            if let Err(error) = check(enabled, "EnableTraceEx2") {
                stop_session(session_name);
                return Err(error);
            }
        }
        let totals: Arc<Mutex<Totals>> = Arc::default();
        let mut logfile = EVENT_TRACE_LOGFILEW {
            LoggerName: PWSTR(name.as_ptr() as *mut u16),
            Context: Arc::as_ptr(&totals) as *mut c_void,
            ..Default::default()
        };
        logfile.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        let trace = unsafe { OpenTraceW(&mut logfile) };
        if trace.Value == INVALID_TRACE {
            let error = io::Error::last_os_error();
            stop_session(session_name);
            return Err(error);
        }
        let handle = trace.Value;
        let consumer = std::thread::Builder::new()
            .name("buscaultra-etw".into())
            .spawn(move || unsafe {
                // Entrega eventos nesta thread até a sessão parar.
                let _ = ProcessTrace(&[PROCESSTRACE_HANDLE { Value: handle }], None, None);
            });
        let consumer = match consumer {
            Ok(thread) => thread,
            Err(error) => {
                unsafe {
                    let _ = CloseTrace(trace);
                }
                stop_session(session_name);
                return Err(error);
            }
        };
        Ok(Self { session, trace, totals, consumer: Some(consumer) })
    }
}

impl Drop for NetTracker {
    fn drop(&mut self) {
        let mut props = Properties::header();
        unsafe {
            let _ = ControlTraceW(self.session, PCWSTR::null(), props.as_mut(), EVENT_TRACE_CONTROL_STOP);
        }
        // ProcessTrace só retorna depois do STOP: espera a thread antes de fechar o trace.
        if let Some(consumer) = self.consumer.take() {
            let _ = consumer.join();
        }
        unsafe {
            let _ = CloseTrace(self.trace);
        }
    }
}

/// Para a sessão pelo nome, de qualquer execução (sobra de crash inclusive).
pub fn stop_session(session_name: &str) {
    let mut props = Properties::header();
    let name = wide(session_name);
    unsafe {
        let _ = ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            PCWSTR(name.as_ptr()),
            props.as_mut(),
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    System,
    Manifest,
}

fn check(status: WIN32_ERROR, call: &str) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status.0 as i32).with_context(call))
    }
}

trait WithContext {
    fn with_context(self, call: &str) -> Self;
}

impl WithContext for io::Error {
    fn with_context(self, call: &str) -> Self {
        io::Error::new(self.kind(), format!("{call}: {self}"))
    }
}

/// Buffer de EVENT_TRACE_PROPERTIES seguido do nome da sessão. `u64` garante alinhamento.
struct Properties {
    buf: Vec<u64>,
}

impl Properties {
    fn new(session_name: &str, source: Source) -> io::Result<Self> {
        let mut props = Self::sized(session_name);
        let bytes = props.bytes() as u32;
        let value = props.value();
        value.Wnode.BufferSize = bytes;
        value.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        value.Wnode.ClientContext = 1;
        value.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        value.BufferSize = 64;
        value.MinimumBuffers = 4;
        value.MaximumBuffers = 32;
        value.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        if source == Source::System {
            // Logger de sistema com GUID próprio, separado do NT Kernel Logger.
            let guid = unsafe { CoCreateGuid() }.map_err(|error| io::Error::other(error.to_string()))?;
            let value = props.value();
            value.Wnode.Guid = guid;
            value.LogFileMode |= EVENT_TRACE_SYSTEM_LOGGER_MODE;
            value.EnableFlags = EVENT_TRACE_FLAG_NETWORK_TCPIP;
        }
        Ok(props)
    }

    /// Só o cabeçalho, para `ControlTraceW` (parada). O ETW confere `Wnode.BufferSize`
    /// e `LoggerNameOffset`: sem eles a parada falha em silêncio e a sessão sobra.
    fn header() -> Self {
        let mut props = Self::sized("");
        let bytes = props.bytes() as u32;
        let value = props.value();
        value.Wnode.BufferSize = bytes;
        value.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        props
    }

    fn sized(session_name: &str) -> Self {
        let chars = (session_name.encode_utf16().count() + 1).max(NAME_ROOM_CHARS);
        let bytes = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() + chars * 2;
        Self { buf: vec![0u64; bytes.div_ceil(8)] }
    }

    fn bytes(&self) -> usize {
        self.buf.len() * 8
    }

    fn value(&mut self) -> &mut EVENT_TRACE_PROPERTIES {
        unsafe { &mut *(self.buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES) }
    }

    fn as_mut(&mut self) -> *mut EVENT_TRACE_PROPERTIES {
        self.buf.as_mut_ptr().cast()
    }
}

/// Callback do ETW: `UserContext` aponta para os `Totals` vivos enquanto a
/// sessão existe (o `NetTracker` espera a thread antes de soltar o `Arc`).
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let Some(record) = (unsafe { record.as_ref() }) else {
        return;
    };
    if record.UserContext.is_null() || record.UserData.is_null() {
        return;
    }
    let len = usize::from(record.UserDataLength);
    if len < PAYLOAD_LEN {
        return;
    }
    let header = &record.EventHeader;
    let Some(sent) = direction(
        header.ProviderId,
        header.EventDescriptor.Id,
        header.EventDescriptor.Opcode,
        header.EventDescriptor.Version,
    ) else {
        return;
    };
    let payload = unsafe { std::slice::from_raw_parts(record.UserData as *const u8, len) };
    let Some((pid, bytes)) = decode(payload) else {
        return;
    };
    let totals = unsafe { &*(record.UserContext as *const Mutex<Totals>) };
    if let Ok(mut guard) = totals.lock() {
        add(&mut guard, pid, sent, bytes);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(pid: u32, size: u32) -> Vec<u8> {
        [pid.to_le_bytes(), size.to_le_bytes()].concat()
    }

    #[test]
    fn tcp_and_udp_ipv4_ipv6_send_and_receive_are_counted() {
        for (provider, version) in [(KERNEL_NETWORK, 0), (TCP_IP, 2), (UDP_IP, 2)] {
            assert_eq!(direction(provider, 10, 10, version), Some(true));
            assert_eq!(direction(provider, 11, 11, version), Some(false));
        }
    }

    #[test]
    fn retransmissions_and_control_events_are_not_counted() {
        for opcode in [12u8, 13, 14, 15, 18, 28, 29, 30, 34] {
            assert_eq!(direction(TCP_IP, 0, opcode, 2), None);
        }
        assert_eq!(direction(GUID::default(), 10, 10, 2), None);
        assert_eq!(direction(TCP_IP, 0, 10, 1), None, "versão antiga do evento");
    }

    #[test]
    fn decode_reads_pid_and_size_and_rejects_short_payloads() {
        assert_eq!(decode(&payload(42, 512)), Some((42, 512)));
        assert_eq!(decode(&payload(42, 512)[..7]), None);
    }

    #[test]
    fn add_accumulates_by_direction_per_pid() {
        let mut totals = Totals::new();
        add(&mut totals, 42, true, 100);
        add(&mut totals, 42, false, 200);
        add(&mut totals, 42, true, 1);
        assert_eq!(totals.get(&42), Some(&(101, 200)));
        assert_eq!(totals.get(&7), None);
    }

    #[test]
    fn add_saturates_instead_of_overflowing() {
        let mut totals = Totals::from([(1, (u64::MAX, 0))]);
        add(&mut totals, 1, true, 5);
        assert_eq!(totals.get(&1), Some(&(u64::MAX, 0)));
    }

    #[test]
    fn stop_header_declares_its_size_and_name_offset_for_control_trace() {
        let mut props = Properties::header();
        let bytes = props.bytes() as u32;
        let value = props.value();
        assert_eq!(value.Wnode.BufferSize, bytes, "ETW recusa o cabeçalho sem tamanho");
        assert_eq!(value.LoggerNameOffset, std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32);
    }

    #[test]
    fn system_properties_use_their_own_guid_and_only_network_flags() {
        let mut a = Properties::new("BuscaUltra teste a", Source::System).unwrap();
        let mut b = Properties::new("BuscaUltra teste b", Source::System).unwrap();
        let (a, b) = (a.value().Wnode.Guid, b.value().Wnode.Guid);
        assert_ne!(a, GUID::default());
        assert_ne!(a, b);
        let mut props = Properties::new("BuscaUltra teste c", Source::System).unwrap();
        let value = props.value();
        assert_eq!(value.LogFileMode, EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE);
        assert_eq!(value.EnableFlags, EVENT_TRACE_FLAG_NETWORK_TCPIP);
    }
}
