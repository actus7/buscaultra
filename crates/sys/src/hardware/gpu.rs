//! GPUs: nome, driver, memória, engines (D3DKMT), temperatura/potência/clock opcionais. TIME GPU.
//! Só o driver WDDM: sem NVML, ADL ou IGCL nesta onda, então potência e temperatura podem faltar.
//! Adaptador em D1 a D3 não é consultado; adaptador que o Windows desliga quando ocioso é
//! consultado só com trabalho ou de tempos em tempos.

pub(crate) mod counter;
pub(crate) mod device;
pub(crate) mod kmt;

use std::time::{Duration, Instant};

use windows::Wdk::Graphics::Direct3D::{
    DXGK_ENGINE_TYPE, DXGK_ENGINE_TYPE_3D, DXGK_ENGINE_TYPE_COPY, DXGK_ENGINE_TYPE_CRYPTO,
    DXGK_ENGINE_TYPE_OVERLAY, DXGK_ENGINE_TYPE_SCENE_ASSEMBLY, DXGK_ENGINE_TYPE_VIDEO_DECODE,
    DXGK_ENGINE_TYPE_VIDEO_ENCODE, DXGK_ENGINE_TYPE_VIDEO_PROCESSING,
};

use self::counter::{celsius, is_asleep, mhz, should_read, watts, NodeCounter};
use self::device::{Device, PnpAdapter};
use self::kmt::KmtAdapter;

/// Adaptador ligado e ocioso que o Windows pode desligar: é consultado a cada tanto.
const IDLE_READ_EVERY: Duration = Duration::from_secs(20);
const UNNAMED: &str = "GPU";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuEngine {
    /// Ex.: `3D`, `Copy`, `Video Decode`.
    pub name: String,
    pub percent: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gpu {
    pub index: u32,
    pub name: String,
    pub driver_version: Option<String>,
    pub dedicated_total_bytes: u64,
    pub dedicated_used_bytes: u64,
    pub shared_total_bytes: u64,
    pub shared_used_bytes: u64,
    /// Engine de maior uso, 0.0..=100.0.
    pub busy_percent: f32,
    pub engines: Vec<GpuEngine>,
    pub temperature_c: Option<f32>,
    pub power_watts: Option<f32>,
    pub clock_mhz: Option<u32>,
    /// Ligada (D0). Em D3 não é consultada, para não acordar a placa.
    pub powered_on: bool,
}

/// Leituras que o driver devolve (memória em uso, temperatura, potência, clock).
#[derive(Default, Clone, Copy)]
struct DriverReadings {
    dedicated_used: u64,
    shared_used: u64,
    temperature_c: Option<f32>,
    power_watts: Option<f32>,
    clock_mhz: Option<u32>,
}

/// Um adaptador de vídeo com o handle aberto e os dados estáticos já lidos.
struct Adapter {
    kmt: KmtAdapter,
    name: String,
    driver_version: Option<String>,
    device: Option<Device>,
    dedicated_total: u64,
    shared_total: u64,
    /// Nome do engine de cada nó e índice dele em `engine_names`.
    engine_names: Vec<&'static str>,
    node_engine: Vec<usize>,
    nodes: Vec<NodeCounter>,
    node_3d: Option<u32>,
    segments: u32,
    last_read: Option<Instant>,
    /// Última leitura de engines; sem trabalho nela, o adaptador pode ser pulado.
    engines: Vec<GpuEngine>,
    kept: DriverReadings,
}

/// Coletor de GPUs. Lista e nomes são lidos na primeira amostra e guardados.
#[derive(Default)]
pub struct GpuCollector {
    adapters: Option<Vec<Adapter>>,
}

impl GpuCollector {
    pub fn sample(&mut self) -> Vec<Gpu> {
        let now = Instant::now();
        let adapters = self.adapters.get_or_insert_with(open_adapters);
        adapters
            .iter_mut()
            .enumerate()
            .map(|(index, adapter)| adapter.sample(index as u32, now))
            .collect()
    }
}

/// Adaptadores de renderização de hardware, excluindo NPUs. Os demais handles são fechados.
fn open_adapters() -> Vec<Adapter> {
    let npus = super::npu::npu_luids();
    let mut pnp = device::adapters_by_luid();
    let mut out = Vec::new();
    for kmt in kmt::open_all() {
        if !kmt.is_hardware_renderer() || npus.contains(&kmt.key()) {
            kmt::close(kmt.handle);
            continue;
        }
        let pnp = pnp.remove(&kmt.key());
        if let Some(adapter) = Adapter::open(kmt, pnp) {
            out.push(adapter);
        }
    }
    out
}

impl Adapter {
    /// Lê os dados estáticos. `None` se o adaptador não tiver contagem de nós (sem engines).
    fn open(kmt: KmtAdapter, pnp: Option<PnpAdapter>) -> Option<Self> {
        let Some((nodes, segments)) = kmt::adapter_counts(kmt.luid) else {
            kmt::close(kmt.handle);
            return None;
        };
        let handle = kmt.handle;
        let (dedicated_total, shared_total) = kmt::memory_totals(handle);
        let mut engine_names: Vec<&'static str> = Vec::new();
        let mut node_engine = Vec::with_capacity(nodes as usize);
        let mut node_3d = None;
        for node in 0..nodes {
            let kind = kmt::node_engine_kind(handle, node);
            if kind == Some(DXGK_ENGINE_TYPE_3D) && node_3d.is_none() {
                node_3d = Some(node);
            }
            let name = kind.map_or("Outro", engine_name);
            let index = engine_names
                .iter()
                .position(|known| *known == name)
                .unwrap_or_else(|| {
                    engine_names.push(name);
                    engine_names.len() - 1
                });
            node_engine.push(index);
        }
        let (device, driver_version) = match pnp {
            Some(pnp) => (Some(pnp.device), pnp.driver_version),
            None => (None, None),
        };
        let name = kmt::adapter_name(handle);
        Some(Self {
            kmt,
            name: if name.is_empty() {
                UNNAMED.into()
            } else {
                name
            },
            driver_version,
            device,
            dedicated_total,
            shared_total,
            engine_names,
            node_engine,
            nodes: vec![NodeCounter::default(); nodes as usize],
            node_3d,
            segments,
            last_read: None,
            engines: Vec::new(),
            kept: DriverReadings::default(),
        })
    }

    fn sample(&mut self, index: u32, now: Instant) -> Gpu {
        let working = self.device.as_ref().and_then(Device::working);
        if is_asleep(working) {
            return self.frame(index, false, &[], DriverReadings::default());
        }
        // Adaptador que o Windows desliga quando ocioso: consultá-lo o mantém em D0, então
        // só lê com trabalho recente ou quando a última leitura está velha.
        let since_read = self.last_read.map(|at| now.saturating_duration_since(at));
        let worked = self.engines.iter().any(|e| e.percent > 0.0);
        if should_read(self.kmt.powers_down(), worked, since_read, IDLE_READ_EVERY) {
            self.last_read = Some(now);
            self.engines = self.read_engines(now);
            self.kept = self.read_driver();
        }
        self.frame(index, true, &self.engines, self.kept)
    }

    /// Ocupação de cada engine desde a amostra anterior; o engine de um nó é o maior entre eles.
    fn read_engines(&mut self, now: Instant) -> Vec<GpuEngine> {
        let mut percents = vec![0.0f32; self.engine_names.len()];
        for node in 0..self.nodes.len() {
            let running = kmt::node_running_time(self.kmt.luid, node as u32);
            if let Some(pct) = self.nodes[node].sample(running, now) {
                let engine = self.node_engine[node];
                percents[engine] = percents[engine].max(pct);
            }
        }
        self.engine_names
            .iter()
            .zip(percents)
            .map(|(name, percent)| GpuEngine {
                name: (*name).to_owned(),
                percent,
            })
            .collect()
    }

    /// Memória em uso pelos segmentos, temperatura, potência e clock do driver.
    fn read_driver(&self) -> DriverReadings {
        let (mut dedicated_used, mut shared_used) = (0u64, 0u64);
        for segment in 0..self.segments {
            if let Some((bytes, aperture)) = kmt::segment_resident(self.kmt.luid, segment) {
                if aperture {
                    shared_used += bytes;
                } else {
                    dedicated_used += bytes;
                }
            }
        }
        let perf = kmt::adapter_perf(self.kmt.handle);
        let clock = self
            .node_3d
            .and_then(|node| kmt::node_perf(self.kmt.handle, node))
            .and_then(|node| mhz(node.Frequency));
        DriverReadings {
            dedicated_used,
            shared_used,
            temperature_c: perf.and_then(|p| celsius(p.Temperature)),
            power_watts: perf.and_then(|p| watts(p.Power)),
            clock_mhz: clock,
        }
    }

    fn frame(
        &self,
        index: u32,
        powered_on: bool,
        engines: &[GpuEngine],
        readings: DriverReadings,
    ) -> Gpu {
        let busy_percent = engines.iter().map(|e| e.percent).fold(0.0, f32::max);
        Gpu {
            index,
            name: self.name.clone(),
            driver_version: self.driver_version.clone(),
            dedicated_total_bytes: self.dedicated_total,
            dedicated_used_bytes: readings.dedicated_used,
            shared_total_bytes: self.shared_total,
            shared_used_bytes: readings.shared_used,
            busy_percent,
            engines: engines.to_vec(),
            temperature_c: readings.temperature_c,
            power_watts: readings.power_watts,
            clock_mhz: readings.clock_mhz,
            powered_on,
        }
    }
}

/// Nome do engine pelo tipo do nó, como o Gerenciador de Tarefas mostra.
fn engine_name(kind: DXGK_ENGINE_TYPE) -> &'static str {
    match kind {
        DXGK_ENGINE_TYPE_3D => "3D",
        DXGK_ENGINE_TYPE_VIDEO_DECODE => "Video Decode",
        DXGK_ENGINE_TYPE_VIDEO_ENCODE => "Video Encode",
        DXGK_ENGINE_TYPE_VIDEO_PROCESSING => "Video Processing",
        DXGK_ENGINE_TYPE_SCENE_ASSEMBLY => "Scene Assembly",
        DXGK_ENGINE_TYPE_COPY => "Copy",
        DXGK_ENGINE_TYPE_OVERLAY => "Overlay",
        DXGK_ENGINE_TYPE_CRYPTO => "Crypto",
        _ => "Outro",
    }
}
