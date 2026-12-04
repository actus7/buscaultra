//! Aba Desempenho: barra lateral com cada dispositivo e painel de detalhes, alimentados pela thread de amostragem.

mod cores;
mod detail;
mod device;
mod fmt;
mod sensors;
mod sidebar;
mod state;

use buscaultra_sys::sampler::Cadence;
use eframe::egui::{self, RichText};

use super::App;
use crate::prefs::Tab;
use crate::theme;
use device::Device;
pub(super) use sensors::SensorFeed;
pub(super) use state::PerfState;

/// Opção de linha de comando que abre a aba no dispositivo indicado (`--perf gpu0`).
const DEVICE_ARG: &str = "--perf";

impl App {
    /// Coleta só com a aba visível. Fora dela, a thread fica pausada, a não ser que haja regras de
    /// processo (roster lento) ou bandeja/monitores ligados (CPU e hardware a cada segundo, sem avisar a interface).
    /// Chamada a cada quadro (o envio só acontece quando a cadência ou as regras mudam).
    /// Consulta os sensores só com a aba Desempenho visível e entrega a última leitura.
    pub(super) fn sync_sensors(&mut self) {
        let reading = self.visible && self.prefs.tab == Tab::Desempenho;
        self.sensors.set_open(reading);
        if let Some(latest) = self.sensors.latest() {
            self.desempenho.set_sensors(latest);
        }
    }

    pub(super) fn sync_sampler(&mut self, ctx: &egui::Context) {
        if let Some(rules) = self.processes.take_rules_update() {
            self.sampler.set_rules(rules);
        }
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let rules = self.processes.has_rules();
        let monitors = crate::shell::needs_samples(&self.prefs);
        let cadence = match (self.visible && !minimized, self.prefs.tab) {
            (true, Tab::Desempenho) => Cadence::Performance { roster: rules },
            (true, Tab::Processos) => Cadence::Processes { hardware: monitors },
            _ if monitors => Cadence::Monitors { roster: rules },
            _ if rules => Cadence::Rules,
            _ => Cadence::Paused,
        };
        self.sampler.set_cadence(cadence);
    }

    pub(super) fn performance_view(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let Some(snap) = self.sampler.latest() else {
            ui.label(RichText::new("Coletando dados…").color(p.text2));
            return;
        };
        if self.desempenho.ingest(&snap) {
            self.desempenho.entries = device::entries(&snap);
        }
        let mut clicked = None;
        ui.horizontal_top(|ui| {
            clicked = sidebar::show(ui, &self.desempenho.entries, &self.desempenho);
            detail::show(ui, &self.desempenho, &snap);
        });
        if let Some(device) = clicked {
            self.desempenho.selected = device;
        }
    }
}

/// Dispositivo indicado por `--perf`, ou CPU.
pub(super) fn initial_device() -> Device {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == DEVICE_ARG)
        .and_then(|i| args.get(i + 1))
        .and_then(|name| Device::parse(name))
        .unwrap_or(Device::Cpu)
}
