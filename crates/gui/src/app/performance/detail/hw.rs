//! Detalhes de disco, rede, GPU e NPU na aba Desempenho.

use buscaultra_sys::hardware::disk::{Disk, DiskKind};
use buscaultra_sys::hardware::gpu::Gpu;
use buscaultra_sys::hardware::net::Net;
use buscaultra_sys::hardware::npu::Npu;
use buscaultra_sys::hardware::Hardware;
use buscaultra_view::format;
use eframe::egui::{self, RichText};

use super::super::device::{net_label, Device};
use super::super::fmt;
use super::super::state::PerfState;
use super::super::window;
use super::{chart, facts, header};
use crate::theme;

/// Painel de um dispositivo de hardware. Se o índice não existe mais na amostra, avisa.
pub fn show(ui: &mut egui::Ui, state: &PerfState, device: Device, hw: Option<&Hardware>) {
    let Some(hw) = hw else {
        waiting(ui);
        return;
    };
    let shown = match device {
        Device::Disk(i) => hw.disks.get(i).map(|d| disk(ui, state, device, i, d)),
        Device::Net(i) => hw.nets.get(i).map(|n| net(ui, state, device, n)),
        Device::Gpu(i) => hw.gpus.get(i).map(|g| gpu(ui, state, device, i, g)),
        Device::Npu(i) => hw.npus.get(i).map(|n| npu(ui, i, n)),
        Device::Cpu | Device::Memory | Device::Battery => None,
    };
    if shown.is_none() {
        let p = theme::palette(ui.ctx());
        ui.label(RichText::new("Dispositivo indisponível nesta amostra.").color(p.text2));
    }
}

fn waiting(ui: &mut egui::Ui) {
    let p = theme::palette(ui.ctx());
    ui.label(RichText::new("Coletando dados…").color(p.text2));
}

fn disk(ui: &mut egui::Ui, state: &PerfState, device: Device, index: usize, disk: &Disk) {
    header(
        ui,
        &format!("Disco {index}"),
        &fmt::percent(disk.active_percent),
        &disk.model,
        window::summary(state.series(device), fmt::percent),
    );
    chart(ui, state, device);
    let status = if disk.spun_down {
        "Em repouso (girando parado)"
    } else {
        "Ativo"
    };
    let volumes = fmt::opt(
        (!disk.volumes.is_empty()).then(|| disk.volumes.join(", ")),
        |v| v,
    );
    facts(
        ui,
        "disk_facts",
        &[
            ("Tipo", disk_kind(disk.kind).into()),
            ("Capacidade", format::size(disk.capacity_bytes)),
            ("Volumes", volumes),
            ("Leitura", fmt::rate(disk.read_bytes_per_sec)),
            ("Gravação", fmt::rate(disk.write_bytes_per_sec)),
            (
                "Tempo de resposta",
                fmt::opt(disk.response_ms, |ms| {
                    format!("{} ms", fmt::decimal(f64::from(ms), 1))
                }),
            ),
            (
                "Temperatura",
                fmt::opt(disk.temperature_c, |t| {
                    format!("{} °C", fmt::decimal(f64::from(t), 0))
                }),
            ),
            ("Saúde", fmt::opt(disk.health.clone(), |h| h)),
            ("Estado", status.into()),
        ],
    );
}

fn disk_kind(kind: DiskKind) -> &'static str {
    match kind {
        DiskKind::Unknown => "Desconhecido",
        DiskKind::Hdd => "HDD",
        DiskKind::Ssd => "SSD",
        DiskKind::Nvme => "NVMe",
    }
}

fn net(ui: &mut egui::Ui, state: &PerfState, device: Device, net: &Net) {
    let total = net.sent_bytes_per_sec + net.received_bytes_per_sec;
    header(
        ui,
        net_label(net.kind),
        &fmt::rate(total),
        &net.name,
        window::summary(state.series(device), |v| fmt::rate(v as u64)),
    );
    chart(ui, state, device);
    let status = if net.connected {
        "Conectado"
    } else {
        "Desconectado"
    };
    facts(
        ui,
        "net_facts",
        &[
            ("Estado", status.into()),
            ("Rede Wi-Fi", fmt::opt(net.ssid.clone(), |s| s)),
            ("Endereço IPv4", fmt::opt(net.ipv4.clone(), |s| s)),
            ("Endereço IPv6", fmt::opt(net.ipv6.clone(), |s| s)),
            (
                "Velocidade do link",
                fmt::opt(net.link_mbps, |m| format!("{m} Mbps")),
            ),
            ("Enviado", fmt::rate(net.sent_bytes_per_sec)),
            ("Recebido", fmt::rate(net.received_bytes_per_sec)),
        ],
    );
}

fn gpu(ui: &mut egui::Ui, state: &PerfState, device: Device, index: usize, gpu: &Gpu) {
    header(
        ui,
        &format!("GPU {index}"),
        &fmt::percent(gpu.busy_percent),
        &gpu.name,
        window::summary(state.series(device), fmt::percent),
    );
    chart(ui, state, device);
    let dedicated = format!(
        "{} de {}",
        format::size(gpu.dedicated_used_bytes),
        format::size(gpu.dedicated_total_bytes)
    );
    let shared = format!(
        "{} de {}",
        format::size(gpu.shared_used_bytes),
        format::size(gpu.shared_total_bytes)
    );
    let status = if gpu.powered_on {
        "Ligada"
    } else {
        "Em repouso (D3)"
    };
    facts(
        ui,
        "gpu_facts",
        &[
            ("Driver", fmt::opt(gpu.driver_version.clone(), |s| s)),
            ("Memória dedicada", dedicated),
            ("Memória compartilhada", shared),
            (
                "Temperatura",
                fmt::opt(gpu.temperature_c, |t| {
                    format!("{} °C", fmt::decimal(f64::from(t), 0))
                }),
            ),
            ("Potência", fmt::opt(gpu.power_watts, fmt::watts)),
            ("Clock", fmt::opt(gpu.clock_mhz, fmt::mhz)),
            ("Estado", status.into()),
        ],
    );
    if gpu.engines.is_empty() {
        return;
    }
    let p = theme::palette(ui.ctx());
    ui.add_space(12.0);
    ui.label(RichText::new("Motores").color(p.text2));
    let rows: Vec<(&str, String)> = gpu
        .engines
        .iter()
        .map(|e| (e.name.as_str(), fmt::percent(e.percent)))
        .collect();
    facts(ui, "gpu_engines", &rows);
}

fn npu(ui: &mut egui::Ui, index: usize, npu: &Npu) {
    header(
        ui,
        &format!("NPU {index}"),
        &fmt::opt(npu.busy_percent, fmt::percent),
        &npu.name,
        None,
    );
    let status = if npu.powered_on {
        "Ligada"
    } else {
        "Em repouso (D3)"
    };
    facts(ui, "npu_facts", &[("Estado", status.into())]);
}
