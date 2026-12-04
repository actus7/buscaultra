//! CPU: nome, topologia (P/E), caches, frequência, virtualização, contadores do sistema. TIME CPU-MEM.
//! Sem PDH: nada de `\Thermal Zone Information`, e RAPL fica de fora (ver pendências do time).

mod identity;
mod topology;

use std::mem::size_of;

use windows::Win32::System::Power::{
    CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    GetActiveProcessorCount, IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED,
};

use super::memory::performance_info;

/// Processadores lógicos por grupo; o serviço de energia só enumera o grupo 0 aqui.
const GROUP_MAX_PROCESSORS: usize = 64;
const MS_PER_SEC: u64 = 1000;

/// Classe do núcleo lógico (híbrido Intel/AMD). `Standard` quando a CPU não é híbrida.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CoreKind {
    #[default]
    Standard,
    Performance,
    Efficiency,
    /// Reservado: o Windows não distingue o E de baixa potência (Intel LP-E); hoje vira `Efficiency`.
    LowPowerEfficiency,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cpu {
    pub name: String,
    pub vendor: String,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    /// Uma entrada por processador lógico, na ordem do sistema.
    pub core_kinds: Vec<CoreKind>,
    pub base_mhz: u32,
    /// Frequência atual (média dos processadores do grupo 0). `None` = sem dado.
    pub current_mhz: Option<u32>,
    pub l1_kb: Option<u32>,
    pub l2_kb: Option<u32>,
    pub l3_kb: Option<u32>,
    pub virtualization: Option<bool>,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
    pub uptime_secs: u64,
    /// Potência do pacote (RAPL via PDH Energy Meter, sem admin). `None` = sem dado.
    pub power_watts: Option<f32>,
}

/// Coletor de CPU. Campos estáticos lidos na primeira amostra; dinâmicos a cada uma.
#[derive(Default)]
pub struct CpuCollector {
    fixed: Option<Cpu>,
}

impl CpuCollector {
    pub fn sample(&mut self) -> Cpu {
        let mut cpu = self.fixed.get_or_insert_with(read_fixed).clone();
        cpu.current_mhz = current_mhz();
        cpu.uptime_secs = unsafe { GetTickCount64() } / MS_PER_SEC;
        if let Some(info) = performance_info() {
            cpu.processes = info.ProcessCount;
            cpu.threads = info.ThreadCount;
            cpu.handles = info.HandleCount;
        }
        cpu
    }
}

fn read_fixed() -> Cpu {
    let identity = identity::read();
    let topo = topology::read();
    Cpu {
        name: identity.name,
        vendor: identity.vendor,
        base_mhz: identity.base_mhz,
        sockets: topo.sockets,
        cores: topo.cores,
        logical: topo.logical_classes.len() as u32,
        core_kinds: classify_core_kinds(&topo.logical_classes),
        l1_kb: known(topo.l1_kb),
        l2_kb: known(topo.l2_kb),
        l3_kb: known(topo.l3_kb),
        virtualization: Some(unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) }.as_bool()),
        ..Default::default()
    }
}

fn known(kb: u32) -> Option<u32> {
    (kb > 0).then_some(kb)
}

/// Frequência média atual (MHz) dos processadores do grupo 0, pelo serviço de energia do Windows.
fn current_mhz() -> Option<u32> {
    let count = unsafe { GetActiveProcessorCount(0) } as usize;
    if !(1..=GROUP_MAX_PROCESSORS).contains(&count) {
        return None;
    }
    let mut info = vec![PROCESSOR_POWER_INFORMATION::default(); count];
    let len = u32::try_from(count * size_of::<PROCESSOR_POWER_INFORMATION>()).ok()?;
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(info.as_mut_ptr().cast()),
            len,
        )
    };
    if status.is_err() {
        eprintln!("buscaultra: frequência atual da CPU indisponível: {status:?}");
        return None;
    }
    average_mhz(info.iter().map(|p| p.CurrentMhz))
}

/// Classe de cada núcleo: em CPU híbrida, a classe mais alta é P e as demais são E.
/// Entrada uniforme (CPU não híbrida) vira `Standard`.
fn classify_core_kinds(classes: &[u8]) -> Vec<CoreKind> {
    let min = classes.iter().min();
    let max = classes.iter().max();
    let hybrid = min != max;
    classes
        .iter()
        .map(|class| match (hybrid, Some(class) == max) {
            (false, _) => CoreKind::Standard,
            (true, true) => CoreKind::Performance,
            (true, false) => CoreKind::Efficiency,
        })
        .collect()
}

/// Média das leituras não nulas; processador ocioso reporta 0 e fica de fora.
fn average_mhz(values: impl IntoIterator<Item = u32>) -> Option<u32> {
    let (sum, count) = values
        .into_iter()
        .filter(|mhz| *mhz > 0)
        .fold((0u64, 0u64), |(sum, count), mhz| {
            (sum + u64::from(mhz), count + 1)
        });
    (count > 0).then(|| (sum / count) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_cores_are_standard() {
        assert_eq!(classify_core_kinds(&[0, 0, 0]), vec![CoreKind::Standard; 3]);
    }

    #[test]
    fn highest_efficiency_class_is_performance_and_the_rest_efficiency() {
        assert_eq!(
            classify_core_kinds(&[0, 0, 1, 1]),
            vec![
                CoreKind::Efficiency,
                CoreKind::Efficiency,
                CoreKind::Performance,
                CoreKind::Performance,
            ]
        );
    }

    #[test]
    fn no_processors_yield_no_kinds() {
        assert!(classify_core_kinds(&[]).is_empty());
    }

    #[test]
    fn average_ignores_idle_processors_that_report_zero() {
        assert_eq!(average_mhz([0, 2000, 4000]), Some(3000));
    }

    #[test]
    fn average_is_none_without_readings() {
        assert_eq!(average_mhz([0, 0]), None);
        assert_eq!(average_mhz(std::iter::empty()), None);
    }

    #[test]
    fn reads_this_machine_topology() {
        let cpu = CpuCollector::default().sample();
        assert!(cpu.logical >= 1);
        assert!(cpu.cores >= 1 && cpu.cores <= cpu.logical);
        assert_eq!(cpu.core_kinds.len(), cpu.logical as usize);
    }
}
