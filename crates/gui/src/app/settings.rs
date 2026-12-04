//! Janela de configurações: moldura (abas, fechar, salvar) e estado compartilhado.
//! Cada aba vive no seu módulo (Geral, Índice e Exclusões, Agentes de IA, Sobre);
//! a aba Sistema fica em `settings_system.rs`.

mod about;
mod agents;
mod general;
mod index;
pub(super) mod widgets;

use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use buscaultra_core::agents::{self as agents_core, AgentInfo};
use buscaultra_core::config::ServiceConfig;
use buscaultra_core::protocol::{Request, Response};
use eframe::egui::{self, RichText};

use super::App;
use crate::actions::Outcome;
use crate::service::Service;
use crate::{autostart, shell, theme};
use general::HotkeyKind;

const SETTINGS_MARGIN: i8 = 14;
/// Espera depois da última mudança antes de enviar a configuração ao serviço.
const SAVE_DELAY: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Index,
    Exclusions,
    Agents,
    System,
    About,
}

/// Posição da aba Índice em `TABS` (atalho do popover de status).
pub(super) const INDEX_TAB: usize = 1;

const TABS: [(Tab, &str); 6] = [
    (Tab::General, "Geral"),
    (Tab::Index, "Índice"),
    (Tab::Exclusions, "Exclusões"),
    (Tab::Agents, "Agentes de IA"),
    (Tab::System, "Sistema"),
    (Tab::About, "Sobre"),
];

pub(super) struct Settings {
    tab: Tab,
    /// `None` enquanto carrega; `Some(None)` = serviço indisponível.
    config: Option<Option<ServiceConfig>>,
    loading: Option<Receiver<Option<ServiceConfig>>>,
    save_at: Option<Instant>,
    autostart: bool,
    capturing_hotkey: Option<HotkeyKind>,
    new_folder: String,
    new_exclude: String,
    agents: Vec<AgentInfo>,
}

impl App {
    /// Abre direto numa aba (índice de `TABS`), ao voltar como administrador.
    pub(super) fn open_settings_at(&mut self, tab: usize) {
        self.open_settings();
        if let (Some(s), Some((t, _))) = (self.settings.as_mut(), TABS.get(tab)) {
            s.tab = *t;
        }
    }

    pub(super) fn open_settings(&mut self) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let config = match Service::default().call(Request::GetConfig) {
                Ok(Response::Config { config }) => Some(config),
                _ => None,
            };
            let _ = tx.send(config);
        });
        self.settings = Some(Settings {
            tab: Tab::General,
            config: None,
            loading: Some(rx),
            save_at: None,
            autostart: autostart::is_enabled(),
            capturing_hotkey: None,
            new_folder: String::new(),
            new_exclude: String::new(),
            agents: agents_core::list(),
        });
        self.worker.request_status();
    }
    fn save_config_now(&mut self) {
        let Some(Some(Some(config))) = self.settings.as_ref().map(|s| s.config.clone()) else { return };
        let (ctx, tx) = (self.ctx.clone(), self.outcomes_tx.clone());
        std::thread::spawn(move || {
            let outcome = match Service::default().call(Request::SetConfig { config }) {
                Ok(_) => Outcome::Refresh("Configuração do índice salva".into()),
                Err(e) => Outcome::Error(e),
            };
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    pub(super) fn show_settings(&mut self, ctx: &egui::Context) {
        const CLOSE_SIZE: f32 = 28.0;
        let Some(mut s) = self.settings.take() else { return };
        if let Some(rx) = &s.loading {
            if let Ok(cfg) = rx.try_recv() {
                s.config = Some(cfg);
                s.loading = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        let p = theme::palette(ctx);
        let mut close = false;
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(SETTINGS_MARGIN);
        let modal = egui::Modal::new(egui::Id::unique("configuracoes")).frame(frame).show(ctx, |ui| {
            ui.set_width(760.0);
            ui.set_height(520.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    ui.heading("Configurações");
                    ui.add_space(10.0);
                    for (tab, label) in TABS {
                        let on = s.tab == tab;
                        let text = RichText::new(label).color(if on { p.text } else { p.text2 });
                        if ui.add(egui::Button::selectable(on, text).min_size(egui::vec2(140.0, 28.0))).clicked() {
                            s.tab = tab;
                            s.capturing_hotkey = None;
                        }
                    }
                    if self.admin_mode {
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(theme::icon::LOCK).font(theme::icon_font(11.0)).color(p.warn));
                            ui.label(RichText::new("Modo administrador").small().color(p.warn));
                        })
                        .response
                        .on_hover_text("Ao fechar as Configurações, o BuscaUltra volta ao modo normal.");
                    }
                });
                ui.separator();
                // `vertical`: senão o conteúdo herda o layout horizontal da linha.
                ui.vertical(|ui| egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 8.0);
                    match s.tab {
                        Tab::General => self.general_tab(ui, &mut s),
                        Tab::Index => self.index_tab(ui, &mut s),
                        Tab::Exclusions => self.exclusions_tab(ui, &mut s),
                        Tab::Agents => self.agents_tab(ui, &mut s),
                        Tab::System => self.system_tab(ui),
                        Tab::About => self.about_tab(ui),
                    }
                }));
            });
            // Tudo é aplicado na hora: só falta fechar (✕, Esc ou clique fora).
            let r = ui.min_rect();
            let at = egui::Rect::from_min_size(egui::pos2(r.right() - CLOSE_SIZE, r.top()), egui::vec2(CLOSE_SIZE, CLOSE_SIZE));
            let icon = RichText::new(theme::icon::CLEAR).font(theme::icon_font(11.0)).color(p.text2);
            let button = egui::Button::new(icon).frame_when_inactive(false).corner_radius(6);
            close = ui.put(at, button).on_hover_text("Fechar (Esc)").clicked();
        });
        let esc = s.capturing_hotkey.is_none() && modal.should_close();
        let due = s.save_at.is_some_and(|t| Instant::now() >= t);
        if let Some(t) = s.save_at {
            ctx.request_repaint_after(t.saturating_duration_since(Instant::now()));
        }
        if close || esc {
            let pending = s.save_at.is_some();
            self.settings = Some(s);
            if pending {
                self.save_config_now();
            }
            self.settings = None;
            self.focus_search = true;
            if self.admin_mode {
                self.leave_admin_mode(ctx);
            }
            return;
        }
        if due {
            s.save_at = None;
            self.settings = Some(s);
            self.save_config_now();
        } else {
            self.settings = Some(s);
        }
    }
    fn service_missing(ui: &mut egui::Ui, s: &Settings) -> bool {
        let p = theme::palette(ui.ctx());
        match &s.config {
            None => {
                ui.add(egui::Spinner::new());
                true
            }
            Some(None) => {
                ui.label(RichText::new("O serviço de indexação não está disponível. Instale ou inicie o serviço para alterar estas opções.").color(p.text2));
                true
            }
            Some(Some(_)) => false,
        }
    }

    /// Fora das Configurações a elevação só atrapalha (arrastar e soltar entre
    /// o Explorador e uma janela elevada é bloqueado): volta ao modo normal.
    fn leave_admin_mode(&mut self, ctx: &egui::Context) {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| shell::run_unelevated(&exe.to_string_lossy(), "--takeover"));
        match result {
            Ok(()) => self.quit(ctx),
            Err(e) => {
                self.admin_mode = false;
                self.toast_error(format!("Reabra o BuscaUltra para sair do modo administrador ({e})"));
            }
        }
    }

    /// Reabre como administrador nesta aba (a instância nova fecha esta).
    fn elevate(&mut self, tab: Tab) {
        let i = TABS.iter().position(|(t, _)| *t == tab).unwrap_or(0);
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| shell::run_elevated(&exe.to_string_lossy(), &format!("--elevated {i}")));
        if result.is_err() {
            self.toast_error("Permissão de administrador não concedida".to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_tab_constant_points_to_index() {
        assert!(TABS[INDEX_TAB].0 == Tab::Index);
    }
}
