//! Memória física e do sistema: uso, commit, cache, pools, compressão, módulos (SMBIOS). TIME CPU-MEM.

mod compression;
mod smbios;

use std::mem::size_of;

use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Memory {
    pub total_bytes: u64,
    pub in_use_bytes: u64,
    pub available_bytes: u64,
    pub committed_bytes: u64,
    pub commit_limit_bytes: u64,
    pub cached_bytes: u64,
    pub paged_pool_bytes: u64,
    pub nonpaged_pool_bytes: u64,
    /// Memória física ocupada pelo armazenamento de compressão (processo Memory Compression).
    pub compressed_bytes: u64,
    /// Velocidade dos módulos (SMBIOS tipo 17), MT/s. `None` = sem dado.
    pub speed_mts: Option<u32>,
    pub slots_used: Option<u32>,
    pub slots_total: Option<u32>,
}

/// Coletor de memória. Módulos (SMBIOS) lidos na primeira amostra; o resto a cada uma.
#[derive(Default)]
pub struct MemoryCollector {
    modules: Option<smbios::Smbios>,
}

impl MemoryCollector {
    pub fn sample(&mut self) -> Memory {
        let modules = *self.modules.get_or_insert_with(smbios::read);
        let mut memory = Memory {
            speed_mts: modules.speed_mts,
            slots_used: known(modules.slots_total, modules.slots_used),
            slots_total: known(modules.slots_total, modules.slots_total),
            ..Default::default()
        };
        read_physical(&mut memory);
        read_system(&mut memory);
        memory.compressed_bytes = compression::resident_bytes().unwrap_or(0);
        memory
    }
}

/// Valor só quando há módulos conhecidos (slots_total > 0).
fn known(slots_total: u32, value: u32) -> Option<u32> {
    (slots_total > 0).then_some(value)
}

fn read_physical(memory: &mut Memory) {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if let Err(error) = unsafe { GlobalMemoryStatusEx(&mut status) } {
        eprintln!("buscaultra: falha ao ler a memória física: {error}");
        return;
    }
    memory.total_bytes = status.ullTotalPhys;
    memory.available_bytes = status.ullAvailPhys;
    memory.in_use_bytes = in_use_bytes(status.ullTotalPhys, status.ullAvailPhys);
}

fn read_system(memory: &mut Memory) {
    let Some(info) = performance_info() else {
        return;
    };
    let page = info.PageSize;
    memory.committed_bytes = pages_to_bytes(info.CommitTotal, page);
    memory.commit_limit_bytes = pages_to_bytes(info.CommitLimit, page);
    memory.cached_bytes = pages_to_bytes(info.SystemCache, page);
    memory.paged_pool_bytes = pages_to_bytes(info.KernelPaged, page);
    memory.nonpaged_pool_bytes = pages_to_bytes(info.KernelNonpaged, page);
}

/// Contadores de commit, cache, pools e de processos/threads/handles (também usados pela CPU).
pub(super) fn performance_info() -> Option<PERFORMANCE_INFORMATION> {
    let mut info = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    let cb = info.cb;
    match unsafe { GetPerformanceInfo(&mut info, cb) } {
        Ok(()) => Some(info),
        Err(error) => {
            eprintln!("buscaultra: falha ao ler os contadores de memória: {error}");
            None
        }
    }
}

/// Memória em uso = total − disponível (nunca negativa).
pub fn in_use_bytes(total: u64, available: u64) -> u64 {
    total.saturating_sub(available)
}

pub fn pages_to_bytes(pages: usize, page_size: usize) -> u64 {
    (pages as u64).saturating_mul(page_size as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_use_is_total_minus_available() {
        assert_eq!(in_use_bytes(16 << 30, 6 << 30), 10 << 30);
    }

    #[test]
    fn in_use_never_goes_negative() {
        assert_eq!(in_use_bytes(4 << 30, 5 << 30), 0);
    }

    #[test]
    fn pages_convert_to_bytes_with_the_page_size() {
        assert_eq!(pages_to_bytes(1000, 4096), 4_096_000);
    }

    #[test]
    fn reads_this_machine_memory() {
        let memory = MemoryCollector::default().sample();
        assert!(memory.total_bytes > 0);
        assert!(memory.available_bytes <= memory.total_bytes);
        assert_eq!(
            memory.in_use_bytes,
            in_use_bytes(memory.total_bytes, memory.available_bytes)
        );
    }
}
