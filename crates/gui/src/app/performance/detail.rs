//! Painel de detalhes da aba Desempenho: cabeçalho, gráfico e dados do dispositivo selecionado.

mod hw;

use buscaultra_sys::hardware::cpu::Cpu;
use buscaultra_sys::hardware::Hardware;
use buscaultra_sys::snapshot::Snapshot;
use buscaultra_view::format;
use eframe::egui::{self, vec2, RichText, Sense};

use super::cores;
use super::device::{self, Device};
use super::fmt;
use super::menu::{self, PerfAct};
use super::sensors;
use super::state::PerfState;
use super::window;
use crate::{charts, theme, widgets};

/// Chave do canal de ação do gráfico (o gráfico é desenhado antes de quem aplica a ação).
pub(super) fn action_slot() -> egui::Id {
    egui::Id::NULL.with("desempenho-acao-grafico")
}

const CHART_H: f32 = 220.0;
const CHART_RADIUS: f32 = 8.0;
const GRID_SPACING: [f32; 2] = [28.0, 6.0];

/// Desenha o painel do dispositivo selecionado, com rolagem.
pub fn show(ui: &mut egui::Ui, state: &PerfState, snap: &Snapshot) {
    let hw = snap.hardware.as_deref();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // A rolagem herda o layout horizontal de quem chama; o painel é uma coluna.
            ui.vertical(|ui| match state.selected {
                Device::Cpu => cpu(ui, state, snap, hw),
                Device::Memory => memory(ui, state, snap, hw),
                Device::Battery => battery(ui, hw),
                device => hw::show(ui, state, device, hw),
            });
        });
}

/// Título, valor grande, linha de apoio e, se houver, pico e média de 60 s.
fn header(ui: &mut egui::Ui, title: &str, value: &str, subtitle: &str, window: Option<String>) {
    let p = theme::palette(ui.ctx());
    ui.label(
        RichText::new(title)
            .font(theme::semibold(15.0))
            .color(p.text2),
    );
    ui.label(
        RichText::new(value)
            .font(theme::semibold(30.0))
            .color(p.text),
    );
    ui.label(RichText::new(subtitle).color(p.text3));
    if let Some(window) = window {
        ui.label(RichText::new(window).color(p.text3));
    }
    ui.add_space(8.0);
}

/// Gráfico de 60 s do dispositivo, se ele tem histórico.
fn chart(ui: &mut egui::Ui, state: &PerfState, device: Device) {
    let Some(series) = state.series(device) else {
        return;
    };
    let p = theme::palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), CHART_H), Sense::click());
    if let Some(act) = widgets::context_menu(&resp, &menu::chart_menu()) {
        // Ação escolhida no menu: guardada até `performance_view` aplicar, depois do desenho.
        ui.ctx()
            .data_mut(|d| d.insert_temp::<PerfAct>(action_slot(), act));
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CHART_RADIUS, p.surface2);
    let max = device::chart_max(device, series);
    let trace = charts::Trace {
        series,
        max,
        color: p.accent,
    };
    let axis = charts::Axis {
        grid: p.line,
        text: p.text3,
        top: &top_label(device, max),
    };
    charts::area_chart(&painter, rect.shrink(8.0), &trace, &axis);
    ui.add_space(12.0);
}

/// Valor do topo do gráfico: a porcentagem, ou a taxa máxima na rede.
fn top_label(device: Device, max: f32) -> String {
    match device {
        Device::Net(_) => format!("{}/s", format::size(max as u64)),
        _ => format!("{}%", max as u32),
    }
}

/// Pares chave/valor em duas colunas.
fn facts(ui: &mut egui::Ui, id: &str, rows: &[(&str, String)]) {
    let p = theme::palette(ui.ctx());
    egui::Grid::new(id)
        .num_columns(2)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            for (key, value) in rows {
                ui.label(RichText::new(*key).color(p.text2));
                ui.label(RichText::new(value).color(p.text));
                ui.end_row();
            }
        });
}

fn cpu(ui: &mut egui::Ui, state: &PerfState, snap: &Snapshot, hw: Option<&Hardware>) {
    let name = hw.map_or("", |h| h.cpu.name.as_str());
    header(
        ui,
        "Processador",
        &fmt::percent(snap.cpu.total_percent),
        name,
        window::summary(state.series(Device::Cpu), fmt::percent),
    );
    chart(ui, state, Device::Cpu);
    let kinds = hw.map_or(&[][..], |h| h.cpu.core_kinds.as_slice());
    cores::show(ui, snap, kinds);
    ui.add_space(12.0);
    if let Some(cpu) = hw.map(|h| &h.cpu) {
        cpu_facts(ui, cpu);
    }
    sensors_section(ui, state);
}

/// Seção de sensores do serviço (temperatura, potência, clock e ventoinhas).
fn sensors_section(ui: &mut egui::Ui, state: &PerfState) {
    let p = theme::palette(ui.ctx());
    ui.add_space(12.0);
    ui.label(
        RichText::new("Sensores")
            .font(theme::semibold(15.0))
            .color(p.text2),
    );
    facts(ui, "sensor_facts", &sensors::rows(state.sensors()));
}

fn cpu_facts(ui: &mut egui::Ui, cpu: &Cpu) {
    facts(
        ui,
        "cpu_facts",
        &[
            ("Velocidade base", fmt::mhz(cpu.base_mhz)),
            ("Velocidade atual", fmt::opt(cpu.current_mhz, fmt::mhz)),
            ("Núcleos", cpu.cores.to_string()),
            ("Processadores lógicos", cpu.logical.to_string()),
            ("Sockets", cpu.sockets.to_string()),
            ("Processos", cpu.processes.to_string()),
            ("Threads", cpu.threads.to_string()),
            ("Identificadores", cpu.handles.to_string()),
            ("Tempo ligado", fmt::uptime(cpu.uptime_secs)),
            ("Virtualização", fmt::opt(cpu.virtualization, fmt::yes_no)),
            ("Cache L1", fmt::opt(cpu.l1_kb, fmt::cache_kib)),
            ("Cache L2", fmt::opt(cpu.l2_kb, fmt::cache_kib)),
            ("Cache L3", fmt::opt(cpu.l3_kb, fmt::cache_kib)),
            ("Potência", fmt::opt(cpu.power_watts, fmt::watts)),
        ],
    );
}

fn memory(ui: &mut egui::Ui, state: &PerfState, snap: &Snapshot, hw: Option<&Hardware>) {
    let total = snap.memory.total_bytes;
    let used = total.saturating_sub(snap.memory.available_bytes);
    let subtitle = format!("{} em uso de {}", format::size(used), format::size(total));
    header(
        ui,
        "Memória",
        &fmt::percent(snap.memory.load_percent as f32),
        &subtitle,
        window::summary(state.series(Device::Memory), fmt::percent),
    );
    chart(ui, state, Device::Memory);
    let Some(mem) = hw.map(|h| &h.memory) else {
        return;
    };
    let size = format::size;
    facts(
        ui,
        "mem_facts",
        &[
            ("Em uso", size(mem.in_use_bytes)),
            ("Disponível", size(mem.available_bytes)),
            ("Em cache", size(mem.cached_bytes)),
            (
                "Commit",
                format!(
                    "{} de {}",
                    size(mem.committed_bytes),
                    size(mem.commit_limit_bytes)
                ),
            ),
            ("Pool paginado", size(mem.paged_pool_bytes)),
            ("Pool não paginado", size(mem.nonpaged_pool_bytes)),
            ("Compactada", size(mem.compressed_bytes)),
            (
                "Velocidade",
                fmt::opt(mem.speed_mts, |v| format!("{v} MT/s")),
            ),
            (
                "Slots em uso",
                fmt::opt(mem.slots_used.zip(mem.slots_total), |(u, t)| {
                    format!("{u} de {t}")
                }),
            ),
        ],
    );
}

fn battery(ui: &mut egui::Ui, hw: Option<&Hardware>) {
    let Some(bat) = hw.and_then(|h| h.battery.as_ref()) else {
        header(ui, "Bateria", "—", "Sem bateria neste equipamento", None);
        return;
    };
    let status = if bat.charging {
        "Carregando"
    } else if bat.ac_online {
        "Na tomada"
    } else {
        "Na bateria"
    };
    header(ui, "Bateria", &format!("{}%", bat.percent), status, None);
    facts(
        ui,
        "battery_facts",
        &[
            ("Tomada", fmt::yes_no(bat.ac_online)),
            ("Taxa", fmt::opt(bat.rate_mw, fmt::milliwatts)),
            (
                "Tempo restante",
                fmt::opt(bat.remaining_minutes, fmt::minutes_left),
            ),
            ("Desgaste", fmt::opt(bat.wear_percent, fmt::percent)),
        ],
    );
}
