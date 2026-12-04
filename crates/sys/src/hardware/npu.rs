//! NPU (aceleradores de IA): lista pelo DXCore e ocupação pelos nós do D3DKMT. TIME GPU.
//! Mesmo gate de energia da GPU: NPU desligada (D1 a D3) não é consultada.

use std::collections::HashSet;
use std::time::Instant;

use windows::core::GUID;
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::DXCore::{
    DXCoreCreateAdapterFactory, IDXCoreAdapter, IDXCoreAdapterFactory, IDXCoreAdapterList,
    InstanceLuid,
};

use super::gpu::counter::{is_asleep, NodeCounter};
use super::gpu::device::{adapters_by_luid, Device, PnpAdapter};
use super::gpu::kmt::{self, KmtAdapter};

// windows 0.62 não traz os atributos de tipo de hardware de dxcore_interface.h.
const ATTRIBUTE_GPU: GUID = GUID::from_u128(0xb69eb219_3ded_4464_979f_a00bd4687006);
const ATTRIBUTE_NPU: GUID = GUID::from_u128(0xd46140c4_add7_451b_9e56_06fe8c3b58ed);
const MAX_ADAPTERS: u32 = 64;
const UNNAMED: &str = "NPU";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Npu {
    pub index: u32,
    pub name: String,
    /// Uso, 0.0..=100.0. `None` = sem contador.
    pub busy_percent: Option<f32>,
    pub powered_on: bool,
}

struct NpuAdapter {
    kmt: KmtAdapter,
    name: String,
    device: Option<Device>,
    nodes: Vec<NodeCounter>,
}

/// Coletor de NPUs. A lista é lida na primeira amostra e guardada.
#[derive(Default)]
pub struct NpuCollector {
    adapters: Option<Vec<NpuAdapter>>,
}

impl NpuCollector {
    pub fn sample(&mut self) -> Vec<Npu> {
        let now = Instant::now();
        let adapters = self.adapters.get_or_insert_with(open_adapters);
        adapters
            .iter_mut()
            .enumerate()
            .map(|(index, adapter)| adapter.sample(index as u32, now))
            .collect()
    }
}

/// LUIDs dos adaptadores NPU, para o coletor de GPU deixá-los de fora.
pub(crate) fn npu_luids() -> HashSet<u64> {
    npu_list().into_iter().map(kmt::luid_key).collect()
}

fn open_adapters() -> Vec<NpuAdapter> {
    let npus = npu_luids();
    let mut pnp = adapters_by_luid();
    let mut out = Vec::new();
    for kmt in kmt::open_all() {
        if !npus.contains(&kmt.key()) {
            kmt::close(kmt.handle);
            continue;
        }
        let pnp: Option<PnpAdapter> = pnp.remove(&kmt.key());
        if let Some(adapter) = NpuAdapter::open(kmt, pnp) {
            out.push(adapter);
        }
    }
    out
}

fn npu_list() -> Vec<LUID> {
    // SAFETY: a fábrica é criada uma vez pela API do sistema e liberada ao sair de escopo.
    let Ok(factory) = (unsafe { DXCoreCreateAdapterFactory::<IDXCoreAdapterFactory>() }) else {
        return Vec::new();
    };
    // SAFETY: `factory` é válida; o atributo é um GUID de constante estática.
    let Ok(list): Result<IDXCoreAdapterList, _> =
        (unsafe { factory.CreateAdapterList(&[ATTRIBUTE_NPU]) })
    else {
        return Vec::new();
    };
    // SAFETY: `list` é válida e o índice está dentro da contagem.
    let count = unsafe { list.GetAdapterCount() }.min(MAX_ADAPTERS);
    (0..count)
        // SAFETY: índice menor que a contagem devolvida pela própria lista.
        .filter_map(|i| unsafe { list.GetAdapter(i) }.ok())
        .filter_map(npu_luid)
        .collect()
}

/// LUID de um adaptador que suporta o atributo NPU e não o de GPU.
fn npu_luid(adapter: IDXCoreAdapter) -> Option<LUID> {
    // SAFETY: `adapter` é válido enquanto a lista existe; GUIDs são constantes estáticas.
    let is_npu = unsafe {
        adapter.IsValid()
            && adapter.IsAttributeSupported(&ATTRIBUTE_NPU)
            && !adapter.IsAttributeSupported(&ATTRIBUTE_GPU)
    };
    if !is_npu {
        return None;
    }
    let mut luid = LUID::default();
    // SAFETY: `luid` tem o tamanho que a propriedade InstanceLuid exige.
    unsafe { adapter.GetProperty(InstanceLuid, size_of::<LUID>(), (&raw mut luid).cast()) }
        .ok()
        .map(|()| luid)
        .filter(|luid| kmt::luid_key(*luid) != 0)
}

impl NpuAdapter {
    fn open(kmt: KmtAdapter, pnp: Option<PnpAdapter>) -> Option<Self> {
        let Some((nodes, _segments)) = kmt::adapter_counts(kmt.luid) else {
            kmt::close(kmt.handle);
            return None;
        };
        let name = kmt::adapter_name(kmt.handle);
        Some(Self {
            name: if name.is_empty() {
                UNNAMED.into()
            } else {
                name
            },
            device: pnp.map(|pnp| pnp.device),
            nodes: vec![NodeCounter::default(); nodes as usize],
            kmt,
        })
    }

    fn sample(&mut self, index: u32, now: Instant) -> Npu {
        let working = self.device.as_ref().and_then(Device::working);
        let powered_on = !is_asleep(working);
        if !powered_on {
            return Npu {
                index,
                name: self.name.clone(),
                busy_percent: None,
                powered_on,
            };
        }
        let luid = self.kmt.luid;
        let busy_percent = self
            .nodes
            .iter_mut()
            .enumerate()
            .filter_map(|(node, counter)| {
                counter.sample(kmt::node_running_time(luid, node as u32), now)
            })
            .reduce(f32::max);
        Npu {
            index,
            name: self.name.clone(),
            busy_percent,
            powered_on,
        }
    }
}
