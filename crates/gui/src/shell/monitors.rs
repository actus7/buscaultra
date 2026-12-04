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

/// Precisa da thread de amostragem coletando CPU e memória?
pub fn needs_samples(prefs: &Prefs) -> bool {
    prefs.tray_cpu || needs_hardware(prefs)
}

/// Precisa de hardware (GPU, rede, discos) na amostragem? Só os monitores de área e barra de tarefas usam;
/// a bandeja usa só CPU.
pub fn needs_hardware(prefs: &Prefs) -> bool {
    prefs.monitor_desktop || prefs.monitor_taskbar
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
    /// Último texto da bandeja desenhado (valores arredondados): ícone e dica só mudam quando ele muda.
    drawn_tray: Option<String>,
    /// Último texto dos monitores desenhado (valores arredondados): as janelas só repintam quando ele muda.
    drawn_frame: Option<String>,
}

/// Guarda `next` se for diferente do último desenhado. `true` quando há o que redesenhar.
fn redraw_if_changed(drawn: &mut Option<String>, next: &str) -> bool {
    if drawn.as_deref() == Some(next) {
        return false;
    }
    *drawn = Some(next.to_string());
    true
}

/// Acrescenta ao modelo a amostra mais recente, se ela for nova. Amostra repetida não entra de novo.
/// Devolve `true` quando houve leitura nova.
fn absorb(model: &mut Model, last: &mut Option<Arc<Snapshot>>, latest: Option<Arc<Snapshot>>) -> bool {
    let Some(snapshot) = latest else {
        return false;
    };
    if last.as_ref().is_some_and(|seen| Arc::ptr_eq(seen, &snapshot)) {
        return false;
    }
    model.push(Reading::from_snapshot(&snapshot));
    *last = Some(snapshot);
    true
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
                drawn_tray: None,
                drawn_frame: None,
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
            self.refresh(true);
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
        absorb(&mut self.model, &mut self.last, self.sampler.latest());
        self.refresh(false);
    }

    /// Redesenha bandeja e monitores. Sem `force`, só quando o texto arredondado mudou.
    fn refresh(&mut self, force: bool) {
        self.refresh_tray();
        let frame = self.model.reading.as_ref().map(stats::compact_line).unwrap_or_default();
        let changed = redraw_if_changed(&mut self.drawn_frame, &frame);
        if !changed && !force {
            return;
        }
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
                let tooltip = stats::tooltip(&reading);
                if !redraw_if_changed(&mut self.drawn_tray, &tooltip) {
                    return;
                }
                self.set_tray(tray::cpu_icon_rgba(reading.cpu), ICON_PX, &tooltip);
                self.tray_live = true;
            }
            (false, _) if self.tray_live => {
                self.tray_live = false;
                self.drawn_tray = None;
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

#[cfg(test)]
mod tests {
    use buscaultra_sys::snapshot::{CpuUsage, MemoryUsage, Roster};

    use super::*;

    fn snapshot(cpu: f32) -> Arc<Snapshot> {
        Arc::new(Snapshot {
            cpu: CpuUsage {
                total_percent: cpu,
                per_core_percent: Vec::new(),
            },
            memory: MemoryUsage {
                total_bytes: 1,
                available_bytes: 1,
                load_percent: 40,
            },
            roster: Roster::NotCollected,
            hardware: None,
        })
    }

    #[test]
    fn redraw_only_when_the_rounded_text_changes() {
        let mut drawn = None;
        assert!(redraw_if_changed(&mut drawn, "CPU 12%"));
        assert!(!redraw_if_changed(&mut drawn, "CPU 12%"));
        assert!(redraw_if_changed(&mut drawn, "CPU 13%"));
    }

    #[test]
    fn new_snapshot_adds_one_reading() {
        let (mut model, mut last) = (Model::default(), None);
        assert!(absorb(&mut model, &mut last, Some(snapshot(10.0))));
        assert_eq!(model.cpu.values().collect::<Vec<_>>(), vec![10.0]);
    }

    #[test]
    fn same_snapshot_twice_is_not_counted_twice() {
        let (mut model, mut last) = (Model::default(), None);
        let first = snapshot(10.0);
        absorb(&mut model, &mut last, Some(Arc::clone(&first)));
        assert!(!absorb(&mut model, &mut last, Some(first)));
        assert_eq!(model.cpu.values().count(), 1);
    }

    #[test]
    fn missing_snapshot_keeps_the_model() {
        let (mut model, mut last) = (Model::default(), None);
        assert!(!absorb(&mut model, &mut last, None));
        assert!(model.reading.is_none());
    }

    #[test]
    fn each_new_tick_with_a_fresh_snapshot_advances_the_series() {
        let (mut model, mut last) = (Model::default(), None);
        for step in 0..5 {
            absorb(&mut model, &mut last, Some(snapshot(step as f32)));
        }
        assert_eq!(model.cpu.values().last(), Some(4.0));
        assert_eq!(model.cpu.values().count(), 5);
    }
}
