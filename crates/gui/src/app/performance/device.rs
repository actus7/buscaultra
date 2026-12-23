//! Dispositivos da aba Desempenho: quais existem, como se chamam e o que mostram na barra lateral.
//! Lógica pura, sem janela.

use buscaultra_sys::hardware::net::NetKind;
use buscaultra_sys::snapshot::Snapshot;
use buscaultra_view::series::Series;

use crate::charts;

use super::fmt;

const PERCENT_MAX: f32 = 100.0;
/// Escala mínima do gráfico de rede: 1 KB/s, para que tráfego pequeno não encha a altura toda.
const NET_FLOOR_BPS: f32 = 1024.0;

/// Um dispositivo selecionável. Discos, redes, GPUs e NPUs são identificados pela posição na lista.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Memory,
    Disk(usize),
    Net(usize),
    Gpu(usize),
    Npu(usize),
    Battery,
}

/// Linha da barra lateral: nome, valor atual e o dispositivo que ela abre.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub device: Device,
    pub title: String,
    pub value: String,
}

impl Device {
    /// Nomes aceitos por `--perf`: `cpu`, `memoria`, `disco0`, `rede0`, `gpu0`, `npu0`, `bateria`.
    pub fn parse(arg: &str) -> Option<Self> {
        let arg = arg.to_lowercase();
        match arg.as_str() {
            "cpu" => Some(Self::Cpu),
            "memoria" => Some(Self::Memory),
            "bateria" => Some(Self::Battery),
            _ => indexed(&arg, "disco")
                .map(Self::Disk)
                .or_else(|| indexed(&arg, "rede").map(Self::Net))
                .or_else(|| indexed(&arg, "gpu").map(Self::Gpu))
                .or_else(|| indexed(&arg, "npu").map(Self::Npu)),
        }
    }
}

/// `indexed("disco2", "disco")` → `Some(2)`.
fn indexed(arg: &str, prefix: &str) -> Option<usize> {
    arg.strip_prefix(prefix)?.parse().ok()
}

/// Escala do gráfico: porcentagem fixa em 100, ou o pico da série para a rede (bytes/s).
pub fn chart_max(device: Device, series: &Series<f32>) -> f32 {
    match device {
        Device::Net(_) => charts::peak(series, NET_FLOOR_BPS),
        _ => PERCENT_MAX,
    }
}

/// Rótulo de uma rede pelo tipo do adaptador.
pub fn net_label(kind: NetKind) -> &'static str {
    match kind {
        NetKind::Ethernet => "Ethernet",
        NetKind::Wifi => "Wi-Fi",
        NetKind::Other => "Outra rede",
    }
}

/// Barra lateral: CPU e memória sempre; o resto só quando há hardware na amostra.
pub fn entries(snap: &Snapshot) -> Vec<Entry> {
    let mut out = vec![
        Entry {
            device: Device::Cpu,
            title: "Processador".into(),
            value: fmt::percent(snap.cpu.total_percent),
        },
        Entry {
            device: Device::Memory,
            title: "Memória".into(),
            value: format!("{}%", snap.memory.load_percent),
        },
    ];
    let Some(hw) = snap.hardware.as_deref() else {
        return out;
    };
    out.extend(hw.disks.iter().enumerate().map(|(i, disk)| Entry {
        device: Device::Disk(i),
        title: format!("Disco {i}"),
        value: fmt::percent(disk.active_percent),
    }));
    out.extend(hw.nets.iter().enumerate().map(|(i, net)| Entry {
        device: Device::Net(i),
        title: net_label(net.kind).into(),
        value: fmt::rate(net.sent_bytes_per_sec + net.received_bytes_per_sec),
    }));
    out.extend(hw.gpus.iter().enumerate().map(|(i, gpu)| Entry {
        device: Device::Gpu(i),
        title: format!("GPU {i}"),
        value: fmt::percent(gpu.busy_percent),
    }));
    out.extend(hw.npus.iter().enumerate().map(|(i, npu)| Entry {
        device: Device::Npu(i),
        title: format!("NPU {i}"),
        value: fmt::opt(npu.busy_percent, fmt::percent),
    }));
    if let Some(battery) = &hw.battery {
        out.push(Entry {
            device: Device::Battery,
            title: "Bateria".into(),
            value: format!("{}%", battery.percent),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fixed_device_names_ignoring_case() {
        assert_eq!(Device::parse("CPU"), Some(Device::Cpu));
        assert_eq!(Device::parse("memoria"), Some(Device::Memory));
        assert_eq!(Device::parse("Bateria"), Some(Device::Battery));
    }

    #[test]
    fn parses_indexed_device_names() {
        assert_eq!(Device::parse("disco0"), Some(Device::Disk(0)));
        assert_eq!(Device::parse("rede12"), Some(Device::Net(12)));
        assert_eq!(Device::parse("gpu1"), Some(Device::Gpu(1)));
        assert_eq!(Device::parse("npu0"), Some(Device::Npu(0)));
    }

    #[test]
    fn rejects_unknown_or_malformed_device_names() {
        assert_eq!(Device::parse("disco"), None);
        assert_eq!(Device::parse("disco-1"), None);
        assert_eq!(Device::parse("tela"), None);
    }

    #[test]
    fn net_label_names_the_adapter_kind() {
        assert_eq!(net_label(NetKind::Wifi), "Wi-Fi");
        assert_eq!(net_label(NetKind::Ethernet), "Ethernet");
        assert_eq!(net_label(NetKind::Other), "Outra rede");
    }
}
