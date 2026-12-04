//! Bandeja ao vivo e monitores de área de trabalho e barra de tarefas. Uma única peça:
//! o pulso de 1 s lê a última amostra, atualiza o ícone e as janelas, sem pedir repaint do egui.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use buscaultra_sys::sampler::SamplerHandle;
use buscaultra_sys::snapshot::Snapshot;
use eframe::egui;
use tray_icon::{Icon, TrayIcon};

use super::desk::{DeskMonitor, DeskOpts};
use super::paint::Colors;
use super::pulse::Pulse;
use super::stats::{self, Model, Reading};
use super::taskbar::TaskbarMonitor;
use super::tray::{self, ICON_PX};
use crate::prefs::Prefs;
use crate::theme;

const TOOLTIP_DEFAULT: &str = "BuscaUltra";

/// O que o usuário pediu (vem das preferências a cada quadro).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Want {
    tray_cpu: bool,
    desk: Option<DeskOpts>,
    taskbar: bool,
}

/// Precisa da thread de amostragem coletando CPU, memória e hardware?
pub fn needs_samples(prefs: &Prefs) -> bool {
    prefs.tray_cpu || prefs.monitor_desktop || prefs.monitor_taskbar
}

pub struct Shell {
    me: Weak<RefCell<Shell>>,
    tray: TrayIcon,
    logo: egui::IconData,
    tray_live: bool,
    sampler: Rc<SamplerHandle>,
    model: Model,
    last: Option<Arc<Snapshot>>,
    desk: Option<DeskMonitor>,
    taskbar: Option<TaskbarMonitor>,
    pulse: Option<Pulse>,
    want: Want,
    colors: Colors,
}

impl Shell {
    pub fn new(
        tray: TrayIcon,
        logo: egui::IconData,
        sampler: Rc<SamplerHandle>,
    ) -> Rc<RefCell<Self>> {
        Rc::new_cyclic(|me| {
            RefCell::new(Self {
                me: me.clone(),
                tray,
                logo,
                tray_live: false,
                sampler,
                model: Model::default(),
                last: None,
                desk: DeskMonitor::new()
                    .map_err(|e| eprintln!("monitor de área de trabalho: {e}"))
                    .ok(),
                taskbar: TaskbarMonitor::new()
                    .map_err(|e| eprintln!("monitor da barra: {e}"))
                    .ok(),
                pulse: None,
                want: Want::default(),
                colors: Colors::default(),
            })
        })
    }

    /// Aplica as preferências a cada quadro. Só refaz as janelas quando o pedido ou as cores mudam.
    pub fn apply(&mut self, ctx: &egui::Context, prefs: &Prefs) {
        let want = Want {
            tray_cpu: prefs.tray_cpu,
            desk: prefs.monitor_desktop.then_some(DeskOpts {
                topmost: prefs.monitor_desktop_on_top,
                click_through: prefs.monitor_desktop_click_through,
            }),
            taskbar: prefs.monitor_taskbar,
        };
        let colors = Colors::from_palette(&theme::palette(ctx));
        let changed = want != self.want || colors != self.colors;
        self.want = want;
        self.colors = colors;
        self.set_pulse(needs_samples(prefs));
        if changed {
            self.refresh();
        }
    }

    fn set_pulse(&mut self, on: bool) {
        match (on, self.pulse.is_some()) {
            (true, false) => {
                let weak = self.me.clone();
                let callback = Box::new(move || {
                    if let Some(shell) = weak.upgrade() {
                        if let Ok(mut shell) = shell.try_borrow_mut() {
                            shell.tick();
                        }
                    }
                });
                match Pulse::start(callback) {
                    Ok(pulse) => self.pulse = Some(pulse),
                    Err(e) => eprintln!("pulso da bandeja: {e}"),
                }
            }
            (false, true) => self.pulse = None,
            _ => {}
        }
    }

    /// Pulso de 1 s: lê a última amostra (uma vez só, mesmo se a thread não avançou) e atualiza tudo.
    fn tick(&mut self) {
        if let Some(snapshot) = self.sampler.latest() {
            if !self
                .last
                .as_ref()
                .is_some_and(|last| Arc::ptr_eq(last, &snapshot))
            {
                self.model.push(Reading::from_snapshot(&snapshot));
                self.last = Some(snapshot);
            }
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        self.refresh_tray();
        let (model, colors) = (&self.model, self.colors);
        if let Some(desk) = self.desk.as_mut() {
            desk.sync(self.want.desk, model, colors);
        }
        if let Some(taskbar) = self.taskbar.as_mut() {
            taskbar.sync(self.want.taskbar, model, colors);
        }
    }

    fn refresh_tray(&mut self) {
        match (self.want.tray_cpu, self.model.reading) {
            (true, Some(reading)) => {
                self.set_tray(
                    tray::cpu_icon_rgba(reading.cpu),
                    ICON_PX,
                    &stats::tooltip(&reading),
                );
                self.tray_live = true;
            }
            (false, _) if self.tray_live => {
                self.tray_live = false;
                let (logo, px) = (self.logo.rgba.clone(), self.logo.width);
                self.set_tray(logo, px, TOOLTIP_DEFAULT);
            }
            _ => {}
        }
    }

    fn set_tray(&self, rgba: Vec<u8>, px: u32, tooltip: &str) {
        match Icon::from_rgba(rgba, px, px) {
            Ok(icon) => {
                if let Err(e) = self.tray.set_icon(Some(icon)) {
                    eprintln!("ícone da bandeja: {e}");
                }
            }
            Err(e) => eprintln!("ícone da bandeja: {e}"),
        }
        if let Err(e) = self.tray.set_tooltip(Some(tooltip)) {
            eprintln!("dica da bandeja: {e}");
        }
    }
}
