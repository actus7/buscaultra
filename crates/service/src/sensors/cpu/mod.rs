//! Leituras de CPU pelo PawnIO: Intel por MSR, AMD Zen por SMN/MSR e SMU.
//! A escolha do caminho vem do CPUID. Sem módulo carregado, nada é lido.

mod amd;
mod intel;
mod smu;

use std::time::Instant;

use crate::driver::{Device, Module};

/// Maior intervalo entre duas amostras de energia aceito; mais que isso reinicia a base.
const MAX_GAP_SECS: f64 = 65.0;
/// Menor intervalo entre duas amostras de energia aceito.
const MIN_GAP_SECS: f64 = 0.05;
/// Potência plausível de um pacote, em W.
const MAX_WATTS: f64 = 2000.0;
/// Núcleos lógicos lidos por amostra (grupo 0 do Windows).
const MAX_PROCESSORS: usize = 64;

/// Família Intel (`GenuineIntel`) ou AMD (`AuthenticAMD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    Intel,
    Amd,
}

/// Identidade do processador, decodificada do CPUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub vendor: Vendor,
    pub family: u32,
    pub model: u32,
    /// CPUID folha 6, EAX: bit 0 = DTS por núcleo, bit 6 = DTS do pacote.
    pub thermal: u32,
}

impl Identity {
    /// Decodifica vendor (EBX, EDX, ECX da folha 0), EAX da folha 1 e EAX da folha 6.
    pub fn from_cpuid(vendor_regs: (u32, u32, u32), leaf1_eax: u32, thermal_eax: u32) -> Option<Self> {
        const INTEL: (u32, u32, u32) = (0x756e_6547, 0x4965_6e69, 0x6c65_746e);
        const AMD: (u32, u32, u32) = (0x6874_7541, 0x6974_6e65, 0x444d_4163);
        let vendor = match vendor_regs {
            INTEL => Vendor::Intel,
            AMD => Vendor::Amd,
            _ => return None,
        };
        let base_family = (leaf1_eax >> 8) & 15;
        let family = base_family + if base_family == 15 { (leaf1_eax >> 20) & 255 } else { 0 };
        let base_model = (leaf1_eax >> 4) & 15;
        let model = base_model
            | if matches!(base_family, 6 | 15) {
                (leaf1_eax >> 12) & 0xf0
            } else {
                0
            };
        Some(Self {
            vendor,
            family,
            model,
            thermal: thermal_eax,
        })
    }

    /// Identidade do processador em execução.
    #[cfg(target_arch = "x86_64")]
    pub fn current() -> Option<Self> {
        use std::arch::x86_64::__cpuid;
        let vendor = __cpuid(0);
        let thermal = if vendor.eax >= 6 { __cpuid(6).eax } else { 0 };
        Self::from_cpuid(
            (vendor.ebx, vendor.edx, vendor.ecx),
            __cpuid(1).eax,
            thermal,
        )
    }

    #[cfg(not(target_arch = "x86_64"))]
    pub fn current() -> Option<Self> {
        None
    }
}

/// Nome do processador (folhas 0x80000002..4), usado só para o deslocamento de Tctl.
#[cfg(target_arch = "x86_64")]
fn brand() -> String {
    use std::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return String::new();
    }
    let mut bytes = Vec::with_capacity(48);
    for leaf in 0x8000_0002..=0x8000_0004u32 {
        let regs = __cpuid(leaf);
        for reg in [regs.eax, regs.ebx, regs.ecx, regs.edx] {
            bytes.extend_from_slice(&reg.to_le_bytes());
        }
    }
    String::from_utf8_lossy(&bytes).trim_end_matches('\0').trim().to_string()
}

/// Potência em W a partir de dois contadores de energia (32 bits, com volta).
/// Intervalos fora de `[MIN_GAP_SECS, MAX_GAP_SECS]` não geram leitura.
pub fn energy_watts(before: u32, after: u32, seconds: f64, unit: f64) -> Option<f32> {
    if !(MIN_GAP_SECS..=MAX_GAP_SECS).contains(&seconds) {
        return None;
    }
    let watts = f64::from(after.wrapping_sub(before)) * unit / seconds;
    (0.0..=MAX_WATTS).contains(&watts).then_some(watts as f32)
}

/// Último contador de energia lido, para calcular a potência na amostra seguinte.
#[derive(Default)]
struct EnergyBaseline {
    previous: Option<(u32, Instant)>,
}

impl EnergyBaseline {
    fn watts(&mut self, raw: u32, unit: f64, now: Instant) -> Option<f32> {
        let (before, at) = self.previous.replace((raw, now))?;
        energy_watts(before, raw, now.saturating_duration_since(at).as_secs_f64(), unit)
    }
}

/// Pino da thread atual a um núcleo lógico, restaurado ao sair do escopo.
struct Pin {
    previous: usize,
}

impl Pin {
    fn to(processor: usize) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};
        let mask = 1usize.checked_shl(processor as u32)?;
        // SAFETY: GetCurrentThread devolve pseudo-handle da própria thread; a máscara é um bit.
        let previous = unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) };
        (previous != 0).then_some(Self { previous })
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};
        // SAFETY: mesma thread e a máscara anterior veio de SetThreadAffinityMask.
        unsafe { SetThreadAffinityMask(GetCurrentThread(), self.previous) };
    }
}

/// Resultado de uma amostra de CPU. `None` = o valor não pôde ser lido agora.
#[derive(Debug, Default, PartialEq)]
pub struct CpuSample {
    pub temperature_c: Option<f32>,
    pub core_temperatures_c: Vec<f32>,
    pub power_w: Option<f32>,
    pub clock_mhz: Option<u32>,
}

/// Leitor com o módulo de CPU já carregado.
pub struct CpuReader {
    id: Identity,
    device: Device,
    smu: Option<smu::Smu>,
    energy: EnergyBaseline,
    tctl_offset: f32,
}

impl CpuReader {
    /// Carrega o módulo do fabricante. `None` se o CPU não é suportado ou o módulo não abre.
    pub fn open() -> Option<Self> {
        let id = Identity::current()?;
        let module = match (id.vendor, id.family) {
            (Vendor::Intel, 6) => Module::IntelMsr,
            (Vendor::Amd, 0x17..=0x1a) => Module::AmdFamily17,
            _ => return None,
        };
        let device = Device::open(module).ok()?;
        let amd = id.vendor == Vendor::Amd;
        Some(Self {
            id,
            device,
            smu: amd.then(smu::Smu::open).flatten(),
            energy: EnergyBaseline::default(),
            tctl_offset: amd_offset(&id),
        })
    }

    pub fn sample(&mut self, now: Instant) -> CpuSample {
        match self.id.vendor {
            Vendor::Intel => self.intel(now),
            Vendor::Amd => self.amd(now),
        }
    }

    fn msr(&self, register: u32) -> Option<u64> {
        self.device.read("ioctl_read_msr", &[u64::from(register)])
    }

    fn intel(&mut self, now: Instant) -> CpuSample {
        let mut sample = CpuSample::default();
        let processors = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(MAX_PROCESSORS);
        for processor in 0..processors {
            let Some(_pin) = Pin::to(processor) else {
                continue;
            };
            let target = self.msr(intel::TJ_TARGET).and_then(intel::tj_max);
            let core = target.zip(self.msr(intel::THERM_STATUS)).and_then(|(tj, status)| {
                intel::temperature(status, tj)
            });
            sample.core_temperatures_c.extend(core);
            if processor == 0 {
                sample.clock_mhz = self.msr(intel::PERF_STATUS).and_then(intel::clock_mhz);
                sample.temperature_c = self.intel_package(target);
            }
        }
        let atom = matches!(self.id.model, 0x37 | 0x4a | 0x4d | 0x5a | 0x4c);
        let unit = self.msr(intel::RAPL_POWER_UNIT).map(|u| intel::energy_unit(u, atom));
        sample.power_w = self.energy_from(intel::PKG_ENERGY_STATUS, unit, now);
        sample
    }

    fn intel_package(&self, target: Option<u32>) -> Option<f32> {
        if self.id.thermal & (1 << 6) == 0 {
            return None;
        }
        let status = self.msr(intel::PACKAGE_THERM_STATUS)?;
        target.and_then(|tj| intel::temperature(status, tj))
    }

    fn amd(&mut self, now: Instant) -> CpuSample {
        let temperature_c = self
            .device
            .read("ioctl_read_smn", &[u64::from(amd::TCTL)])
            .and_then(|raw| u32::try_from(raw).ok())
            .and_then(amd::tctl_celsius)
            .map(|tctl| tctl - self.tctl_offset)
            .filter(|c| (-20.0..=125.0).contains(c));
        let unit = self.msr(0xC001_0299).map(|u| intel::energy_unit(u, false));
        let power_w = self
            .energy_from(0xC001_029B, unit, now)
            .or_else(|| self.smu.as_ref().and_then(smu::Smu::core_watts));
        CpuSample {
            temperature_c,
            power_w,
            ..CpuSample::default()
        }
    }

    fn energy_from(&mut self, register: u32, unit: Option<f64>, now: Instant) -> Option<f32> {
        let raw = u32::try_from(self.msr(register)?).ok()?;
        self.energy.watts(raw, unit?, now)
    }
}

/// Deslocamento de Tctl pelo nome do processador (só AMD).
fn amd_offset(id: &Identity) -> f32 {
    if id.vendor != Vendor::Amd {
        return 0.0;
    }
    #[cfg(target_arch = "x86_64")]
    {
        amd::tctl_offset(id.family, &brand())
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTEL_VENDOR: (u32, u32, u32) = (0x756e_6547, 0x4965_6e69, 0x6c65_746e);
    const AMD_VENDOR: (u32, u32, u32) = (0x6874_7541, 0x6974_6e65, 0x444d_4163);

    #[test]
    fn cpuid_family_and_model_include_extended_fields() {
        // Família 0x19 (15 + 10), modelo 0x21 (1 + ext 2 em bits 19:16)
        let eax = (10 << 20) | (2 << 16) | (15 << 8) | (1 << 4);
        let id = Identity::from_cpuid(AMD_VENDOR, eax, 0).expect("AMD");
        assert_eq!((id.vendor, id.family, id.model), (Vendor::Amd, 0x19, 0x21));
    }

    #[test]
    fn intel_client_family_six_is_decoded() {
        // Família 6, modelo 0x9e (base 0xe + ext 9 em bits 19:16)
        let eax = (9 << 16) | (6 << 8) | (0xe << 4);
        let id = Identity::from_cpuid(INTEL_VENDOR, eax, 1).expect("Intel");
        assert_eq!((id.vendor, id.family, id.model), (Vendor::Intel, 6, 0x9e));
        assert_eq!(id.thermal, 1);
    }

    #[test]
    fn unknown_vendor_is_not_a_supported_cpu() {
        assert!(Identity::from_cpuid((1, 2, 3), 0, 0).is_none());
    }

    #[test]
    fn energy_power_uses_delta_with_wraparound() {
        // 0xFFFFFF00 -> 0x100 são 512 contagens; unidade 1/1024 J em 1 s -> 0.5 W
        let watts = energy_watts(0xFFFF_FF00, 0x100, 1.0, 1.0 / 1024.0);
        assert!((watts.expect("leitura") - 0.5).abs() < 1e-6);
    }

    #[test]
    fn energy_power_needs_a_plausible_interval() {
        assert_eq!(energy_watts(0, 100, 0.01, 1.0), None);
        assert_eq!(energy_watts(0, 100, 70.0, 1.0), None);
    }

    #[test]
    fn first_energy_sample_only_sets_the_baseline() {
        let mut baseline = EnergyBaseline::default();
        let start = Instant::now();
        assert_eq!(baseline.watts(1000, 1.0, start), None);
        let later = start + std::time::Duration::from_secs(1);
        assert!(baseline.watts(1100, 1.0, later).is_some());
    }
}
