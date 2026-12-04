//! Aba Desempenho: barra lateral com cada dispositivo e painel de detalhes, alimentados pela thread de amostragem.

mod cores;
mod detail;
mod device;
mod fmt;
mod menu;
mod sensors;
mod sidebar;
mod state;
mod window;

use buscaultra_sys::sampler::Cadence;
use eframe::egui::{self, RichText};

use super::App;
use crate::prefs::Tab;
use crate::theme;
use device::Device;
use menu::PerfAct;
pub(super) use sensors::SensorFeed;
pub(super) use state::PerfState;

/// Opção de linha de comando que abre a aba no dispositivo indicado (`--perf gpu0`).
const DEVICE_ARG: &str = "--perf";

impl App {
    /// Coleta só com a aba visível. Fora dela, a thread fica pausada, a não ser que haja regras de
    /// processo (roster lento) ou bandeja/monitores ligados (CPU a cada segundo, hardware só com monitor de área
    /// ou barra de tarefas, sem avisar a interface).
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
        let hardware = crate::shell::needs_hardware(&self.prefs);
        let cadence = match (self.visible && !minimized, self.prefs.tab) {
            (true, Tab::Desempenho) => Cadence::Performance { roster: rules },
            (true, Tab::Processos) => Cadence::Processes { hardware },
            _ if monitors => Cadence::Monitors { roster: rules, hardware },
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
        let slot = detail::action_slot();
        let act = ui.ctx().data_mut(|d| {
            let act = d.get_temp::<PerfAct>(slot);
            d.remove::<PerfAct>(slot);
            act
        });
        if let Some(act) = act {
            self.perf_act(ui.ctx(), act);
        }
    }

    /// Ação do menu do gráfico: copiar o resumo de 60 s, ir para processos ou abrir o Monitor.
    fn perf_act(&mut self, ctx: &egui::Context, act: PerfAct) {
        match act {
            PerfAct::CopyValues => {
                let selected = self.desempenho.selected;
                if let Some(text) = self.desempenho.summary_text(selected) {
                    ctx.copy_text(text);
                }
            }
            PerfAct::ShowProcesses => self.set_tab(Tab::Processos),
            PerfAct::OpenResourceMonitor => {
                if let Err(e) = crate::shell::open("resmon.exe") {
                    self.toast_error(format!("Não foi possível abrir o Monitor de Recursos: {e}"));
                }
            }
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
