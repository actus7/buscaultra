//! Módulos de memória pela tabela SMBIOS (tipo 17, Memory Device). Lida uma vez por processo.

use windows::Win32::System::SystemInformation::{
    FIRMWARE_TABLE_PROVIDER, GetSystemFirmwareTable,
};

const RSMB: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
/// Cabeçalho do RawSMBIOSData: 1 byte de uso, versão, revisão, 4 bytes de tamanho da tabela.
const RAW_HEADER_BYTES: usize = 8;
const TABLE_LEN_OFFSET: usize = 4;
const TYPE_MEMORY_DEVICE: u8 = 17;
const TYPE_END_OF_TABLE: u8 = 127;
const OFFSET_SIZE: usize = 0x0C;
const OFFSET_SPEED: usize = 0x15;
const OFFSET_CONFIGURED_SPEED: usize = 0x20;
const UNKNOWN_WORD: u16 = 0xFFFF;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Smbios {
    /// Menor velocidade configurada entre os módulos instalados, MT/s.
    pub speed_mts: Option<u32>,
    pub slots_used: u32,
    pub slots_total: u32,
}

/// Lê a tabela SMBIOS do firmware. Falha → valor padrão + log.
pub fn read() -> Smbios {
    match raw_table() {
        Some(table) => parse(&table),
        None => Smbios::default(),
    }
}

fn raw_table() -> Option<Vec<u8>> {
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) } as usize;
    if size < RAW_HEADER_BYTES {
        eprintln!("buscaultra: tabela SMBIOS indisponível");
        return None;
    }
    let mut raw = vec![0u8; size];
    let written = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut raw)) } as usize;
    if written < RAW_HEADER_BYTES {
        eprintln!("buscaultra: falha ao ler a tabela SMBIOS");
        return None;
    }
    raw.truncate(written);
    let len_bytes: [u8; 4] = raw[TABLE_LEN_OFFSET..RAW_HEADER_BYTES].try_into().ok()?;
    let table_len = u32::from_le_bytes(len_bytes) as usize;
    let end = (RAW_HEADER_BYTES + table_len).min(raw.len());
    Some(raw[RAW_HEADER_BYTES..end].to_vec())
}

/// Percorre a tabela de estruturas (formato SMBIOS) e lê os tipos 17.
pub fn parse(table: &[u8]) -> Smbios {
    let mut out = Smbios::default();
    let mut pos = 0usize;
    while pos + 4 <= table.len() {
        let kind = table[pos];
        let len = usize::from(table[pos + 1]);
        if len < 4 || pos + len > table.len() || kind == TYPE_END_OF_TABLE {
            break;
        }
        if kind == TYPE_MEMORY_DEVICE {
            memory_device(&table[pos..pos + len], &mut out);
        }
        // A área de strings termina em NUL duplo; a próxima estrutura começa depois dele.
        pos = string_set_end(table, pos + len) + 2;
    }
    out
}

fn string_set_end(table: &[u8], start: usize) -> usize {
    table[start..]
        .windows(2)
        .position(|pair| pair == [0, 0])
        .map_or(table.len(), |i| start + i)
}

fn memory_device(device: &[u8], out: &mut Smbios) {
    let word = |offset: usize| {
        device
            .get(offset..offset + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let Some(size) = word(OFFSET_SIZE) else {
        return;
    };
    out.slots_total += 1;
    // 0 ou 0xFFFF: slot vazio ou tamanho desconhecido.
    if size == 0 || size == UNKNOWN_WORD {
        return;
    }
    out.slots_used += 1;
    let valid = |speed: &u16| *speed != 0 && *speed != UNKNOWN_WORD;
    // A velocidade configurada vale mais que a nominal, quando o módulo a informa.
    let speed = word(OFFSET_CONFIGURED_SPEED)
        .filter(valid)
        .or_else(|| word(OFFSET_SPEED).filter(valid));
    if let Some(speed) = speed {
        let speed = u32::from(speed);
        out.speed_mts = Some(out.speed_mts.map_or(speed, |min| min.min(speed)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Estrutura tipo 17 de 0x22 bytes com tamanho, velocidade nominal e configurada, seguida de NUL duplo.
    fn memory_device(size: u16, speed: u16, configured: u16) -> Vec<u8> {
        let mut d = vec![0u8; 0x22];
        d[0] = TYPE_MEMORY_DEVICE;
        d[1] = 0x22;
        d[OFFSET_SIZE..OFFSET_SIZE + 2].copy_from_slice(&size.to_le_bytes());
        d[OFFSET_SPEED..OFFSET_SPEED + 2].copy_from_slice(&speed.to_le_bytes());
        d[OFFSET_CONFIGURED_SPEED..OFFSET_CONFIGURED_SPEED + 2]
            .copy_from_slice(&configured.to_le_bytes());
        d.extend_from_slice(&[0, 0]);
        d
    }

    #[test]
    fn reads_used_empty_and_slowest_configured_modules() {
        let mut table = memory_device(0x2000, 4800, 4000);
        table.extend(memory_device(0, 0, 0)); // slot vazio
        table.extend(memory_device(0x2000, 4800, 3200));
        table.extend([TYPE_END_OF_TABLE, 4, 0, 0, 0, 0]);
        let smbios = parse(&table);
        assert_eq!(smbios.slots_total, 3);
        assert_eq!(smbios.slots_used, 2);
        assert_eq!(smbios.speed_mts, Some(3200));
    }

    #[test]
    fn falls_back_to_nominal_speed_when_configured_is_unknown() {
        let table = memory_device(0x1000, 2666, 0);
        assert_eq!(parse(&table).speed_mts, Some(2666));
    }

    #[test]
    fn empty_table_has_no_slots_or_speed() {
        assert_eq!(parse(&[]), Smbios::default());
    }
}
