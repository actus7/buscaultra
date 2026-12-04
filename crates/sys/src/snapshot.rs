//! Fotografia de CPU e memória, lida das APIs do Windows.

use std::mem::size_of;
use std::sync::Arc;

use crate::error::SysError;
use crate::hardware::Hardware;
use crate::process::Process;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetActiveProcessorCount, ALL_PROCESSOR_GROUPS};

/// Classe `SystemProcessorPerformanceInformation` do `NtQuerySystemInformation`.
const SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION: i32 = 8;
const PERCENT_MAX: f64 = 100.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub cpu: CpuUsage,
    pub memory: MemoryUsage,
    /// Roster de processos: só vem com a cadência `Cadence::Processes`.
    pub roster: Roster,
    /// Hardware: só vem com a cadência `Cadence::Performance`. `None` = não coletado ou falhou.
    pub hardware: Option<Arc<Hardware>>,
}

/// Estado do roster num snapshot: não coletado (outra cadência), falho (com o motivo) ou pronto.
#[derive(Debug, Clone, PartialEq)]
pub enum Roster {
    NotCollected,
    Failed(SysError),
    Ready(Arc<[Process]>),
}

/// Uso de CPU em `0.0..=100.0`, total e por núcleo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CpuUsage {
    pub total_percent: f32,
    pub per_core_percent: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryUsage {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub load_percent: u32,
}

/// Contadores acumulados de um núcleo, em unidades de 100 ns. `kernel` inclui `idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// Leitura bruta de CPU, guardada entre amostras para calcular o delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSample {
    times: Vec<CpuTimes>,
}

/// Layout de `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPerformance {
    idle: u64,
    kernel: u64,
    user: u64,
    dpc: u64,
    interrupt: u64,
    interrupt_count: u32,
}

/// Uso entre duas leituras. Sem leitura anterior (`prev` vazio), cada núcleo fica em zero.
pub fn cpu_delta_percent(prev: &[CpuTimes], now: &[CpuTimes]) -> CpuUsage {
    let mut busy_sum = 0;
    let mut all_sum = 0;
    let mut per_core_percent = Vec::with_capacity(now.len());
    for (index, current) in now.iter().enumerate() {
        let Some(before) = prev.get(index) else {
            per_core_percent.push(0.0);
            continue;
        };
        let all = (current.kernel + current.user).saturating_sub(before.kernel + before.user);
        let idle = current.idle.saturating_sub(before.idle).min(all);
        let busy = all - idle;
        busy_sum += busy;
        all_sum += all;
        per_core_percent.push(percent(busy, all));
    }
    CpuUsage {
        total_percent: percent(busy_sum, all_sum),
        per_core_percent,
    }
}

fn percent(busy: u64, all: u64) -> f32 {
    if all == 0 {
        return 0.0;
    }
    (busy as f64 / all as f64 * PERCENT_MAX).clamp(0.0, PERCENT_MAX) as f32
}

/// Monta um snapshot. Devolve também a leitura de CPU atual, que o chamador guarda para a próxima chamada.
/// `None` quando alguma API do Windows falha.
pub fn take_snapshot(prev: Option<&CpuSample>) -> Option<(Snapshot, CpuSample)> {
    let now = read_cpu()?;
    let before: &[CpuTimes] = prev.map_or(&[], |cpu| cpu.times.as_slice());
    let snapshot = Snapshot {
        cpu: cpu_delta_percent(before, &now.times),
        memory: read_memory()?,
        roster: Roster::NotCollected,
        hardware: None,
    };
    Some((snapshot, now))
}

fn read_cpu() -> Option<CpuSample> {
    // SAFETY: a função não recebe ponteiros e não tem pré-condições.
    let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
    if count == 0 {
        return None;
    }
    let mut buffer = vec![ProcessorPerformance::default(); count];
    let capacity = u32::try_from(count * size_of::<ProcessorPerformance>()).ok()?;
    let mut returned = 0;
    // SAFETY: o buffer tem `capacity` bytes e é `repr(C)` com o layout da classe pedida.
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_INFORMATION_CLASS(SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION),
            buffer.as_mut_ptr().cast(),
            capacity,
            &mut returned,
        )
    };
    if !status.is_ok() {
        return None;
    }
    let filled = (returned as usize / size_of::<ProcessorPerformance>()).min(count);
    if filled == 0 {
        return None;
    }
    let times = buffer[..filled]
        .iter()
        .map(|core| CpuTimes {
            idle: core.idle,
            kernel: core.kernel,
            user: core.user,
        })
        .collect();
    Some(CpuSample { times })
}

fn read_memory() -> Option<MemoryUsage> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` foi preenchido com o tamanho da struct, como a API exige.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(memory_usage(
        status.ullTotalPhys,
        status.ullAvailPhys,
        status.dwMemoryLoad,
    ))
}

/// Limita a memória disponível ao total e a carga a 100%.
pub fn memory_usage(total_bytes: u64, available_bytes: u64, load_percent: u32) -> MemoryUsage {
    MemoryUsage {
        total_bytes,
        available_bytes: available_bytes.min(total_bytes),
        load_percent: load_percent.min(100),
    }
}
