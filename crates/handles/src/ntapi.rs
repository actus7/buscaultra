//! Tabela de handles do sistema (NtQuerySystemInformation). O crate `windows` não expõe a
//! classe estendida sem features de WDK, então a chamada e o layout ficam aqui.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::NTSTATUS;

/// `SystemExtendedHandleInformation`.
const SYSTEM_EXTENDED_HANDLE_INFORMATION: u32 = 64;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
/// Teto para a tabela (uma máquina com muitos handles cabe folgado).
const MAX_TABLE_BYTES: usize = 512 << 20;
const FIRST_TABLE_BYTES: usize = 1 << 20;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        class: u32,
        info: *mut c_void,
        length: u32,
        return_length: *mut u32,
    ) -> NTSTATUS;
}

/// `SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX` (x64, 40 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub object: usize,
    pub pid: usize,
    pub handle: usize,
    pub access: u32,
    pub creator: u16,
    pub type_index: u16,
    pub attributes: u32,
    pub reserved: u32,
}

const _: () = assert!(size_of::<Entry>() == 40);

/// Snapshot de todos os handles do sistema. Repete com buffer maior enquanto o Windows pedir.
pub fn entries() -> Result<Vec<Entry>, String> {
    let mut size = FIRST_TABLE_BYTES;
    loop {
        // u64 garante alinhamento de 8 bytes para o cabeçalho e as entradas.
        let mut buf = vec![0u64; size / size_of::<u64>()];
        let mut needed = 0u32;
        let len = u32::try_from(buf.len() * size_of::<u64>())
            .map_err(|_| "tabela grande demais".to_owned())?;
        // SAFETY: `buf` tem `len` bytes válidos para escrita; `needed` recebe o tamanho exigido.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buf.as_mut_ptr().cast(),
                len,
                &mut needed,
            )
        };
        if status.0 == STATUS_INFO_LENGTH_MISMATCH {
            size = (needed as usize).max(size * 2);
            if size > MAX_TABLE_BYTES {
                return Err("tabela de handles grande demais".to_owned());
            }
            continue;
        }
        if status.0 < 0 {
            return Err(format!("NtQuerySystemInformation falhou ({:#x})", status.0));
        }
        return Ok(parse(&buf));
    }
}

/// Lê o cabeçalho (`NumberOfHandles`, `Reserved`) e as entradas, sem passar do fim do buffer.
fn parse(buf: &[u64]) -> Vec<Entry> {
    let header = 2 * size_of::<usize>();
    let bytes = std::mem::size_of_val(buf);
    if bytes < header {
        return Vec::new();
    }
    let base = buf.as_ptr().cast::<u8>();
    // SAFETY: o buffer tem ao menos `header` bytes (conferido acima) e a leitura não é alinhada.
    let count = unsafe { base.cast::<usize>().read_unaligned() };
    let fits = (bytes - header) / size_of::<Entry>();
    (0..count.min(fits))
        .map(|i| {
            // SAFETY: `i < fits`, então a entrada inteira cabe no buffer; a leitura não é alinhada.
            unsafe {
                base.add(header + i * size_of::<Entry>())
                    .cast::<Entry>()
                    .read_unaligned()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: usize, handle: usize, type_index: u16) -> Entry {
        Entry {
            object: 0,
            pid,
            handle,
            access: 0,
            creator: 0,
            type_index,
            attributes: 0,
            reserved: 0,
        }
    }

    #[test]
    fn parses_header_and_entries() {
        let mut buf = vec![0u64; 1 + 2 * size_of::<Entry>() / 8 + 1];
        let base = buf.as_mut_ptr().cast::<u8>();
        let items = [entry(10, 0x44, 37), entry(11, 0x8, 2)];
        // SAFETY: o buffer tem espaço para cabeçalho (2 usize, aqui 16 bytes) e as duas entradas.
        unsafe {
            base.cast::<usize>().write_unaligned(items.len());
            for (i, e) in items.iter().enumerate() {
                base.add(2 * size_of::<usize>() + i * size_of::<Entry>())
                    .cast::<Entry>()
                    .write_unaligned(*e);
            }
        }
        let parsed = parse(&buf);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            (parsed[0].pid, parsed[0].handle, parsed[0].type_index),
            (10, 0x44, 37)
        );
        assert_eq!(parsed[1].pid, 11);
    }

    #[test]
    fn count_larger_than_buffer_is_clamped() {
        let mut buf = vec![0u64; 3];
        // SAFETY: o buffer tem 24 bytes, o cabeçalho cabe.
        unsafe { buf.as_mut_ptr().cast::<usize>().write_unaligned(1_000_000) };
        assert!(parse(&buf).len() <= 1);
    }

    #[test]
    fn real_table_lists_handles() {
        let table = entries().expect("NtQuerySystemInformation responde");
        assert!(table.iter().any(|e| e.pid == std::process::id() as usize));
    }
}
