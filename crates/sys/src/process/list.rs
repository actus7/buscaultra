//! Lista bruta de processos (NtQuerySystemInformation, classe SystemProcessInformation).
//! Layout lido por deslocamento (x64, 64 bits): não depende de structs do `windows` crate.

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};

use crate::error::SysError;
use crate::process::ProcessKey;

const INITIAL_BYTES: usize = 512 * 1024;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_ATTEMPTS: usize = 4;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
const SLACK_BYTES: usize = 16 * 1024;

// Deslocamentos do SYSTEM_PROCESS_INFORMATION (x64).
const OFF_NEXT_ENTRY: usize = 0;
const OFF_THREADS: usize = 4;
/// `PrivatePageCount` (commit privado, a "Memória privada" do Gerenciador de Tarefas).
const OFF_PRIVATE_PAGE_COUNT: usize = 200;
const OFF_CREATE_TIME: usize = 32;
const OFF_USER_TIME: usize = 40;
const OFF_KERNEL_TIME: usize = 48;
const OFF_IMAGE_NAME: usize = 56;
const OFF_PID: usize = 80;
const OFF_PARENT_PID: usize = 88;
const OFF_HANDLE_COUNT: usize = 96;
const OFF_SESSION_ID: usize = 100;
const OFF_WORKING_SET: usize = 144;
/// `IoCounters` (IO_COUNTERS, 48 bytes): leitura e escrita em bytes ficam em +24 e +32.
const OFF_IO_READ_BYTES: usize = 232;
const OFF_IO_WRITE_BYTES: usize = 240;
/// Até o fim de `IoCounters` (208 + 48): tudo o que a leitura precisa cabe aqui.
const HEADER_BYTES: usize = 256;

/// Um processo como o kernel o descreve, antes da CPU por delta e das contas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RawProcess {
    pub key: ProcessKey,
    pub parent_pid: u32,
    pub name: String,
    pub session_id: u32,
    pub threads: u32,
    pub handles: u32,
    /// Usuário + kernel, em unidades de 100 ns, acumulados desde a criação.
    pub cpu_100ns: u64,
    pub private_bytes: u64,
    pub working_set_bytes: u64,
    /// Leitura + escrita acumuladas, bytes (IO_COUNTERS: inclui também rede e pipes).
    pub io_bytes: u64,
}

/// Uma amostra completa do kernel. Erro da API vira `SysError`.
pub(super) fn read_list() -> Result<Vec<RawProcess>, SysError> {
    let mut buffer = vec![0u8; INITIAL_BYTES];
    for _ in 0..MAX_ATTEMPTS {
        let mut needed = 0u32;
        // SAFETY: o buffer tem `buffer.len()` bytes válidos; `needed` é um slot local.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut needed,
            )
        };
        if status.is_ok() {
            let returned = (needed as usize).min(buffer.len());
            return parse(&buffer[..returned], buffer.as_ptr() as usize).ok_or(SysError::Failed);
        }
        let needed = needed as usize;
        if status.0 != STATUS_INFO_LENGTH_MISMATCH || needed > MAX_BYTES {
            return Err(SysError::Os {
                call: "NtQuerySystemInformation",
                code: status.0 as u32,
            });
        }
        // A lista cresce entre as chamadas: deixa folga.
        buffer.resize(needed + needed / 8 + SLACK_BYTES, 0);
    }
    Err(SysError::Failed)
}

/// Percorre os registros. `base` é o endereço de `buf[0]`: os ponteiros de nome apontam para dentro dele.
/// Dado malformado devolve `None` (a amostra inteira é descartada, nunca lida pela metade).
pub(super) fn parse(buf: &[u8], base: usize) -> Option<Vec<RawProcess>> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    loop {
        let header_end = offset.checked_add(HEADER_BYTES)?;
        if header_end > buf.len() {
            return None;
        }
        let next = u32::from_le_bytes(read_le(buf, offset + OFF_NEXT_ENTRY)?) as usize;
        let end = if next == 0 { buf.len() } else { offset.checked_add(next)? };
        if end < header_end || end > buf.len() {
            return None;
        }
        out.push(record(buf, base, offset)?);
        if next == 0 {
            return Some(out);
        }
        offset = end;
    }
}

fn record(buf: &[u8], base: usize, at: usize) -> Option<RawProcess> {
    let user = u64::from_le_bytes(read_le(buf, at + OFF_USER_TIME)?);
    let kernel = u64::from_le_bytes(read_le(buf, at + OFF_KERNEL_TIME)?);
    Some(RawProcess {
        key: ProcessKey {
            pid: field_u64(buf, at + OFF_PID)? as u32,
            birth: u64::from_le_bytes(read_le(buf, at + OFF_CREATE_TIME)?),
        },
        parent_pid: field_u64(buf, at + OFF_PARENT_PID)? as u32,
        name: image_name(buf, base, at)?,
        session_id: u32::from_le_bytes(read_le(buf, at + OFF_SESSION_ID)?),
        threads: u32::from_le_bytes(read_le(buf, at + OFF_THREADS)?),
        handles: u32::from_le_bytes(read_le(buf, at + OFF_HANDLE_COUNT)?),
        cpu_100ns: user.wrapping_add(kernel),
        private_bytes: u64::from_le_bytes(read_le(buf, at + OFF_PRIVATE_PAGE_COUNT)?),
        working_set_bytes: field_u64(buf, at + OFF_WORKING_SET)?,
        io_bytes: field_u64(buf, at + OFF_IO_READ_BYTES)?
            .saturating_add(field_u64(buf, at + OFF_IO_WRITE_BYTES)?),
    })
}

/// `UNICODE_STRING` do nome: Length (u16) em +0, Buffer (ponteiro) em +8.
fn image_name(buf: &[u8], base: usize, at: usize) -> Option<String> {
    let name = at + OFF_IMAGE_NAME;
    let length = u16::from_le_bytes(read_le(buf, name)?) as usize;
    let pointer = field_u64(buf, name + 8)?;
    utf16_at(buf, base, pointer, length)
}

fn field_u64(buf: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(read_le(buf, at)?))
}

/// Lê uma string UTF-16 de `len_bytes` bytes apontada por `pointer` (endereço dentro de `buf`).
pub(super) fn utf16_at(buf: &[u8], base: usize, pointer: u64, len_bytes: usize) -> Option<String> {
    if len_bytes == 0 {
        return Some(String::new());
    }
    if !len_bytes.is_multiple_of(2) {
        return None;
    }
    let start = (pointer as usize).checked_sub(base)?;
    let bytes = buf.get(start..start.checked_add(len_bytes)?)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// Bytes little-endian em `at`, ou `None` se passar do fim.
pub(super) fn read_le<const N: usize>(buf: &[u8], at: usize) -> Option<[u8; N]> {
    buf.get(at..at.checked_add(N)?)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIVATE_BYTES: u64 = 4096 * 7;

    /// Monta um registro com nome, no formato x64, seguido de um registro final (`next = 0`).
    fn build(records: &[(u32, u32, &str, u32)]) -> Vec<u8> {
        let mut buf = Vec::new();
        for (index, (pid, parent, name, session)) in records.iter().enumerate() {
            let at = buf.len();
            let name_units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let record_len = HEADER_BYTES + name_units.len();
            let next = if index + 1 == records.len() { 0 } else { record_len as u32 };
            buf.resize(at + HEADER_BYTES, 0);
            buf[at..at + 4].copy_from_slice(&next.to_le_bytes());
            buf[at + OFF_THREADS..at + OFF_THREADS + 4].copy_from_slice(&7u32.to_le_bytes());
            buf[at + OFF_CREATE_TIME..at + OFF_CREATE_TIME + 8]
                .copy_from_slice(&123u64.to_le_bytes());
            buf[at + OFF_USER_TIME..at + OFF_USER_TIME + 8].copy_from_slice(&40u64.to_le_bytes());
            buf[at + OFF_KERNEL_TIME..at + OFF_KERNEL_TIME + 8]
                .copy_from_slice(&2u64.to_le_bytes());
            buf[at + OFF_IMAGE_NAME..at + OFF_IMAGE_NAME + 2]
                .copy_from_slice(&(name_units.len() as u16).to_le_bytes());
            buf[at + OFF_PID..at + OFF_PID + 8].copy_from_slice(&u64::from(*pid).to_le_bytes());
            buf[at + OFF_PARENT_PID..at + OFF_PARENT_PID + 8]
                .copy_from_slice(&u64::from(*parent).to_le_bytes());
            buf[at + OFF_SESSION_ID..at + OFF_SESSION_ID + 4]
                .copy_from_slice(&session.to_le_bytes());
            buf[at + OFF_PRIVATE_PAGE_COUNT..at + OFF_PRIVATE_PAGE_COUNT + 8]
                .copy_from_slice(&PRIVATE_BYTES.to_le_bytes());
            buf[at + OFF_IO_READ_BYTES..at + OFF_IO_READ_BYTES + 8]
                .copy_from_slice(&1000u64.to_le_bytes());
            buf[at + OFF_IO_WRITE_BYTES..at + OFF_IO_WRITE_BYTES + 8]
                .copy_from_slice(&24u64.to_le_bytes());
            buf.extend_from_slice(&name_units);
        }
        buf
    }

    /// Escreve os ponteiros de nome (depois de montar, o buffer não muda de lugar).
    fn point_names(buf: &mut [u8], base: usize) {
        let mut at = 0usize;
        loop {
            let next = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap()) as usize;
            let length = u16::from_le_bytes(
                buf[at + OFF_IMAGE_NAME..at + OFF_IMAGE_NAME + 2].try_into().unwrap(),
            ) as usize;
            let name_end = if next == 0 { buf.len() } else { at + next };
            let pointer = (base + name_end - length) as u64;
            buf[at + OFF_IMAGE_NAME + 8..at + OFF_IMAGE_NAME + 16]
                .copy_from_slice(&pointer.to_le_bytes());
            if next == 0 {
                return;
            }
            at += next;
        }
    }

    #[test]
    fn parses_pid_parent_name_session_and_cpu_from_each_record() {
        let mut buf = build(&[(10, 4, "explorer.exe", 1), (20, 10, "x.exe", 0)]);
        let base = buf.as_ptr() as usize;
        point_names(&mut buf, base);
        let procs = parse(&buf, base).expect("registros válidos");
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].key, ProcessKey { pid: 10, birth: 123 });
        assert_eq!(procs[0].parent_pid, 4);
        assert_eq!(procs[0].name, "explorer.exe");
        assert_eq!(procs[0].session_id, 1);
        assert_eq!(procs[0].cpu_100ns, 42);
        assert_eq!(procs[0].threads, 7);
        assert_eq!(procs[0].private_bytes, PRIVATE_BYTES);
        assert_eq!(procs[0].io_bytes, 1024);
        assert_eq!(procs[1].name, "x.exe");
    }

    #[test]
    fn name_pointer_outside_the_buffer_makes_the_sample_malformed() {
        let mut buf = build(&[(10, 4, "a.exe", 1)]);
        buf[OFF_IMAGE_NAME + 8..OFF_IMAGE_NAME + 16].copy_from_slice(&1u64.to_le_bytes());
        assert_eq!(parse(&buf, buf.as_ptr() as usize), None);
    }

    #[test]
    fn next_offset_past_the_end_makes_the_sample_malformed() {
        let mut buf = build(&[(10, 4, "a.exe", 1)]);
        buf[0..4].copy_from_slice(&100_000u32.to_le_bytes());
        assert_eq!(parse(&buf, buf.as_ptr() as usize), None);
    }

    #[test]
    fn utf16_rejects_odd_lengths_and_empty_is_empty() {
        let buf = [0u8; 8];
        assert_eq!(utf16_at(&buf, buf.as_ptr() as usize, 0, 3), None);
        assert_eq!(utf16_at(&buf, 0, 0, 0), Some(String::new()));
    }
}
