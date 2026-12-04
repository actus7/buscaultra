//! Identidade da CPU: marca e fabricante (CPUID) e frequência nominal do registro, a mesma que o Gerenciador de Tarefas mostra.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

const CPUID_EXTENDED_MAX: u32 = 0x8000_0000;
const CPUID_BRAND_FIRST: u32 = 0x8000_0002;
const CPUID_BRAND_LAST: u32 = 0x8000_0004;

pub struct Identity {
    pub name: String,
    pub vendor: String,
    pub base_mhz: u32,
}

pub fn read() -> Identity {
    Identity {
        name: brand(),
        vendor: vendor(),
        base_mhz: base_mhz(),
    }
}

#[cfg(target_arch = "x86_64")]
fn cpuid(leaf: u32) -> [u32; 4] {
    let r = std::arch::x86_64::__cpuid(leaf);
    [r.eax, r.ebx, r.ecx, r.edx]
}

#[cfg(not(target_arch = "x86_64"))]
fn cpuid(_leaf: u32) -> [u32; 4] {
    [0; 4]
}

fn vendor() -> String {
    let [_, ebx, ecx, edx] = cpuid(0);
    text([ebx, edx, ecx])
}

fn brand() -> String {
    if cpuid(CPUID_EXTENDED_MAX)[0] < CPUID_BRAND_LAST {
        return String::new();
    }
    text((CPUID_BRAND_FIRST..=CPUID_BRAND_LAST).flat_map(cpuid))
}

/// Texto de registradores CPUID (little-endian), sem NUL nem espaços das pontas.
fn text(registers: impl IntoIterator<Item = u32>) -> String {
    let bytes: Vec<u8> = registers.into_iter().flat_map(u32::to_le_bytes).collect();
    String::from_utf8_lossy(&bytes)
        .trim_matches(|c: char| c == '\0' || c == ' ')
        .to_owned()
}

/// MHz nominais de `HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0\~MHz`. Falha → 0 + log.
fn base_mhz() -> u32 {
    let mut mhz = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("~MHz"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut mhz as *mut u32).cast::<c_void>()),
            Some(&mut size as *mut u32),
        )
    };
    match status.ok() {
        Ok(()) => mhz,
        Err(error) => {
            eprintln!("buscaultra: frequência nominal da CPU indisponível: {error}");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_vendor_bytes_in_cpuid_register_order() {
        // "GenuineIntel" espalhado em EBX, EDX, ECX (nessa ordem).
        let registers = [
            u32::from_le_bytes(*b"Genu"),
            u32::from_le_bytes(*b"ineI"),
            u32::from_le_bytes(*b"ntel"),
        ];
        assert_eq!(text(registers), "GenuineIntel");
    }

    #[test]
    fn trims_nul_and_padding_spaces_from_brand_text() {
        let registers = [
            u32::from_le_bytes(*b"  AB"),
            u32::from_le_bytes(*b"C   "),
            0,
        ];
        assert_eq!(text(registers), "ABC");
    }
}
