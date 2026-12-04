//! AMD SMU por RyzenSMU: só a tabela PM de versão exata listada em `amd-smu.json`.
//! Chamadas fixas (resolver, atualizar e ler a tabela). Nenhum comando arbitrário.
//! Licença dos layouts: GPL-3.0-only (ver `vendor/cpu-layouts/COPYING-GPL-3.0`).

use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::driver::{Device, Module};

const LAYOUTS: &str = include_str!("../../../vendor/cpu-layouts/amd-smu.json");
/// Página de módulo: o SMU lê no máximo esta faixa.
const MAX_TABLE_BYTES: usize = 4096;
/// SMU_CmdRejectedPrereq chega como ERROR_INTERNAL_ERROR (1359) ou HRESULT 0x8007054F.
const RETRYABLE: [u32; 2] = [1359, 0x8007_054f];
const RETRY_PAUSE: Duration = Duration::from_millis(10);

/// Layout de uma versão de tabela PM. Campos não usados pela leitura são ignorados.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Layout {
    pub version: u32,
    pub bytes: usize,
    pub svi3: i32,
    pub stride: i32,
    pub rails: usize,
}

/// Todos os layouts embutidos. Um JSON inválido vira lista vazia, e o teste
/// `embedded_layouts_parse` garante que isso não acontece em build válido.
fn layouts() -> &'static [Layout] {
    static VALUE: OnceLock<Vec<Layout>> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str(LAYOUTS).unwrap_or_default())
}

/// Layout de correspondência exata para a versão informada.
pub fn layout_for(version: u32) -> Option<&'static Layout> {
    layouts().iter().find(|layout| layout.version == version)
}

/// Lê um escalar `f32` da tabela no deslocamento em bytes, se estiver na faixa.
fn scalar(table: &[f32], offset: i32, low: f64, high: f64) -> Option<f32> {
    if offset < 0 || offset % 4 != 0 {
        return None;
    }
    let value = *table.get(offset as usize / 4)?;
    let value = f64::from(value);
    (value.is_finite() && (low..=high).contains(&value)).then_some(value as f32)
}

/// Potência do rail de núcleo (SVI3): tensão vezes corrente do primeiro rail.
/// Só para layouts com trilhos SVI3. É uma aproximação do consumo do núcleo, não o PPT.
pub fn core_rail_watts(table: &[f32], layout: &Layout) -> Option<f32> {
    if layout.svi3 < 0 || layout.rails < 2 {
        return None;
    }
    let volts = scalar(table, layout.svi3 + 4, 0.1, 2.5)?;
    let amps = scalar(table, layout.svi3 + 8, 0.0, 2000.0)?;
    let watts = f64::from(volts) * f64::from(amps);
    (0.0..=2000.0).contains(&watts).then_some(watts as f32)
}

/// Converte células de 64 bits em pares de `f32` (baixo, alto), na ordem da memória.
fn to_floats(cells: &[u64]) -> Vec<f32> {
    cells
        .iter()
        .flat_map(|cell| {
            [
                f32::from_bits(*cell as u32),
                f32::from_bits((*cell >> 32) as u32),
            ]
        })
        .collect()
}

/// Sessão do RyzenSMU com a versão da tabela já resolvida.
pub struct Smu {
    device: Device,
    layout: &'static Layout,
}

impl Smu {
    /// Carrega o módulo e resolve a versão. `None` se o SMU não tem layout conhecido.
    pub fn open() -> Option<Self> {
        let device = Device::open(Module::RyzenSmu).ok()?;
        let mut info = [0u64; 2];
        device.call("ioctl_resolve_pm_table", &[], &mut info).ok()?;
        let version = u32::try_from(info[0]).ok()?;
        let layout = layout_for(version)?;
        Some(Self { device, layout })
    }

    /// Potência do núcleo por SVI3 a partir de uma tabela recém-lida. `None` se a leitura falhar.
    pub fn core_watts(&self) -> Option<f32> {
        let table = self.read_table()?;
        core_rail_watts(&table, self.layout)
    }

    fn read_table(&self) -> Option<Vec<f32>> {
        self.update_with_retry().ok()?;
        let cells = self.layout.bytes.min(MAX_TABLE_BYTES).div_ceil(8);
        let mut raw = vec![0u64; cells];
        self.device
            .call("ioctl_read_pm_table", &[], &mut raw)
            .ok()?;
        let values = to_floats(&raw);
        values
            .iter()
            .any(|v| v.is_finite() && *v != 0.0)
            .then_some(values)
    }

    /// `ioctl_update_pm_table` é um comando de mailbox do SMU (pede ao firmware que atualize a
    /// tabela de métricas), não uma leitura pura. Exceção documentada à regra de IOCTL só de leitura.
    fn update_with_retry(&self) -> Result<(), u32> {
        match self.device.call("ioctl_update_pm_table", &[], &mut []) {
            Err(code) if RETRYABLE.contains(&code) => {
                thread::sleep(RETRY_PAUSE);
                self.device.call("ioctl_update_pm_table", &[], &mut [])
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_with(entries: &[(usize, f32)], len: usize) -> Vec<f32> {
        let mut table = vec![0.0f32; len];
        for (index, value) in entries {
            table[*index] = *value;
        }
        table
    }

    fn layout(svi3: i32, rails: usize) -> Layout {
        Layout {
            version: 1,
            bytes: 720,
            svi3,
            stride: 20,
            rails,
        }
    }

    #[test]
    fn embedded_layouts_parse_and_are_found_by_exact_version() {
        assert!(!layouts().is_empty());
        assert_eq!(layout_for(2).map(|l| l.version), Some(2));
        assert!(layout_for(0xdead_beef).is_none());
    }

    #[test]
    fn core_watts_is_volts_times_amps_from_the_first_svi3_rail() {
        // offset 64 bytes -> índice 16; volts em +4 (índice 17), amps em +8 (índice 18)
        let table = table_with(&[(17, 1.25), (18, 40.0)], 64);
        let watts = core_rail_watts(&table, &layout(64, 2));
        assert!((watts.expect("potência") - 50.0).abs() < 1e-4);
    }

    #[test]
    fn no_svi3_rails_or_out_of_range_values_give_no_power() {
        let table = table_with(&[(17, 1.25), (18, 40.0)], 64);
        assert_eq!(core_rail_watts(&table, &layout(-1, 2)), None);
        assert_eq!(core_rail_watts(&table, &layout(64, 1)), None);
        let bad = table_with(&[(17, 9.0), (18, 40.0)], 64);
        assert_eq!(core_rail_watts(&bad, &layout(64, 2)), None);
    }

    #[test]
    fn cells_split_into_two_floats_low_word_first() {
        let cell = (2.0f32.to_bits() as u64) << 32 | 1.5f32.to_bits() as u64;
        assert_eq!(to_floats(&[cell]), vec![1.5, 2.0]);
    }
}
