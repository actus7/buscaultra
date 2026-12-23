//! Hardware: CPU, memória, discos, rede, GPU, NPU e bateria.
//! Cada submódulo é de um time (ver `.ref/onda2-contrato.md`). Coleta infalível: erro vira valor padrão + log.

pub mod battery;
pub mod cpu;
pub mod disk;
pub mod gpu;
pub mod memory;
pub mod net;
pub mod npu;
pub mod nvml;

use self::battery::{Battery, BatteryCollector};
use self::cpu::{Cpu, CpuCollector};
use self::disk::{Disk, DiskCollector};
use self::gpu::{Gpu, GpuCollector};
use self::memory::{Memory, MemoryCollector};
use self::net::{Net, NetCollector};
use self::npu::{Npu, NpuCollector};

/// Fotografia do hardware numa amostra. Campos estáticos (nome, topologia) são preenchidos uma vez.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hardware {
    pub cpu: Cpu,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub gpus: Vec<Gpu>,
    pub npus: Vec<Npu>,
    pub battery: Option<Battery>,
}

/// Dono dos coletores de hardware, dentro da thread de amostragem (um por subsistema).
#[derive(Default)]
pub struct HardwareCollector {
    cpu: CpuCollector,
    memory: MemoryCollector,
    disks: DiskCollector,
    nets: NetCollector,
    gpus: GpuCollector,
    npus: NpuCollector,
    battery: BatteryCollector,
}

impl HardwareCollector {
    /// Uma amostra completa. Chamada a cada segundo com a aba Desempenho visível.
    pub fn sample(&mut self) -> Hardware {
        Hardware {
            cpu: self.cpu.sample(),
            memory: self.memory.sample(),
            disks: self.disks.sample(),
            nets: self.nets.sample(),
            gpus: self.gpus.sample(),
            npus: self.npus.sample(),
            battery: self.battery.sample(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Mede o custo por subsistema: primeira amostra (inicialização) e a seguinte (regime).
    /// Só leitura. Rodar com: cargo test -p buscaultra-sys measure_hardware_cost -- --ignored --nocapture
    #[test]
    #[ignore = "mede hardware real; rodar manualmente"]
    fn measure_hardware_cost() {
        let mut collector = HardwareCollector::default();
        for round in 1..=3 {
            let start = Instant::now();
            let _ = collector.cpu.sample();
            let cpu = start.elapsed();
            let start = Instant::now();
            let _ = collector.memory.sample();
            let memory = start.elapsed();
            let start = Instant::now();
            let _ = collector.disks.sample();
            let disks = start.elapsed();
            let start = Instant::now();
            let _ = collector.nets.sample();
            let nets = start.elapsed();
            let start = Instant::now();
            let _ = collector.gpus.sample();
            let gpus = start.elapsed();
            let start = Instant::now();
            let _ = collector.npus.sample();
            let npus = start.elapsed();
            let start = Instant::now();
            let _ = collector.battery.sample();
            let battery = start.elapsed();
            println!(
                "amostra {round}: cpu {cpu:?}, memoria {memory:?}, discos {disks:?}, rede {nets:?}, gpu {gpus:?}, npu {npus:?}, bateria {battery:?}"
            );
        }
    }
}
