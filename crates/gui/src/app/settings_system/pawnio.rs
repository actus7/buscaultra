//! Bloco Sensores da aba Sistema: driver PawnIO (temperatura, potência e ventoinhas).
//! A instalação é sempre pedida pelo usuário, confirmada num aviso e feita pelo serviço.

use std::thread;
use std::time::{Duration, Instant};

use buscaultra_core::privileged::{DriverState, DriverStatus};
use buscaultra_core::protocol::{Request, Response};
use eframe::egui::{self, Button, RichText};

use super::{read_state, shared_state, update, Shared};
use crate::app::settings::widgets::{field, group};
use crate::app::dialogs::warn_bar;
use crate::app::App;
use crate::service::Service;
use crate::theme::{self, space};
use crate::widgets::{primary_button, secondary_button, sheet, Sheet};

const REFRESH_EVERY: Duration = Duration::from_secs(3);
const STATE_NAME: &str = "buscaultra.sistema.pawnio";
const CONFIRM_ID: &str = "buscaultra.sistema.pawnio.confirmar";
const CONFIRM_W: f32 = 420.0;

/// Estado do driver. `status` = `None` quando o serviço não respondeu.
#[derive(Clone, Default)]
struct Driver {
    status: Option<DriverStatus>,
    checked_at: Option<Instant>,
    pending: bool,
    installing: bool,
    error: Option<String>,
    confirm: bool,
}

impl App {
    pub(super) fn pawnio_group(&mut self, ui: &mut egui::Ui) {
        let shared: Shared<Driver> = shared_state(ui, STATE_NAME);
        let driver = read_state(&shared);
        if !driver.pending && driver.checked_at.is_none_or(|t| t.elapsed() >= REFRESH_EVERY) {
            update(&shared, |d| d.pending = true);
            refresh(shared.clone(), ui.ctx().clone());
        }
        ui.ctx().request_repaint_after(REFRESH_EVERY);

        let p = theme::palette(ui.ctx());
        let (state, color) = match driver.status.as_ref().map(|s| &s.state) {
            Some(DriverState::Installed) => ("Instalado", p.ok),
            Some(DriverState::Missing) => ("Não instalado", p.warn),
            Some(DriverState::Blocked) => ("Bloqueado pelo Windows", p.danger),
            None => ("Indisponível sem o serviço", p.text3),
        };
        let can_install = driver.status.as_ref().is_some_and(|s| s.state == DriverState::Missing);
        let mut ask = false;
        group(ui, "Sensores de CPU e ventoinhas", |ui| {
            field(
                ui,
                "Driver PawnIO",
                "Lê temperatura, potência e ventoinhas da CPU, que o Windows não expõe. Sem ele esses valores ficam vazios; o resto do BuscaUltra funciona.",
                |ui| {
                    ui.label(RichText::new(state).color(color));
                },
            );
            field(
                ui,
                "Instalar PawnIO…",
                "Driver de terceiros (LGPL-2.1) que roda em modo kernel. Antes de instalar, o BuscaUltra pede confirmação. Instale só se confiar no BuscaUltra.",
                |ui| {
                    ui.add_enabled_ui(can_install && !driver.installing, |ui| {
                        ask = ui.add(Button::new("Instalar PawnIO…").min_size(egui::vec2(160.0, 28.0))).clicked();
                    });
                    if driver.installing {
                        ui.add(egui::Spinner::new());
                    }
                },
            );
        });
        if let Some(error) = &driver.error {
            ui.label(RichText::new(error).color(p.danger));
        }
        if ask {
            update(&shared, |d| d.confirm = true);
        }
        if driver.confirm {
            confirm_dialog(ui.ctx(), &shared);
        }
        ui.add_space(4.0);
    }
}

/// Aviso antes de instalar. Esc, ✕ ou Cancelar fecham sem instalar.
fn confirm_dialog(ctx: &egui::Context, shared: &Shared<Driver>) {
    let s = Sheet { icon: Some(theme::icon::WARN), ..Sheet::new(CONFIRM_ID, "Instalar o driver PawnIO?", CONFIRM_W) };
    let (mut install_now, mut cancel) = (false, false);
    let mut footer = |ui: &mut egui::Ui| {
        install_now |= primary_button(ui, "Instalar", false, true, "");
        cancel |= secondary_button(ui, "Cancelar");
    };
    let closed = sheet(ctx, &s, confirm_body, Some(&mut footer));
    if install_now {
        update(shared, |d| d.confirm = false);
        install(shared.clone(), ctx.clone());
    } else if cancel || closed {
        update(shared, |d| d.confirm = false);
    }
}

/// Texto do aviso: o que o driver faz, a origem e o alerta de que ele afeta o sistema todo.
fn confirm_body(ui: &mut egui::Ui) {
    let p = theme::palette(ui.ctx());
    ui.label(
        RichText::new(
            "O PawnIO carrega código no kernel do Windows. O instalador é baixado com verificação SHA-256 e o Windows pede a confirmação de administrador. Ele é um projeto de terceiros, sob LGPL-2.1.",
        )
        .color(p.text2),
    );
    ui.add_space(space::S2);
    warn_bar(ui, "Drivers afetam todo o sistema. Continue só se confiar no BuscaUltra.", None);
}

/// Lê o estado do driver no serviço, em segundo plano.
fn refresh(shared: Shared<Driver>, ctx: egui::Context) {
    thread::spawn(move || {
        let status = match Service::default().call(Request::DriverStatus) {
            Ok(Response::Driver(status)) => Some(status),
            _ => None,
        };
        update(&shared, |d| {
            d.status = status;
            d.checked_at = Some(Instant::now());
            d.pending = false;
        });
        ctx.request_repaint();
    });
}

/// Pede ao serviço a instalação (ação privilegiada), em segundo plano.
fn install(shared: Shared<Driver>, ctx: egui::Context) {
    update(&shared, |d| {
        d.installing = true;
        d.error = None;
    });
    thread::spawn(move || {
        let outcome = Service::default().call_action(Request::DriverInstall);
        update(&shared, |d| {
            d.installing = false;
            d.error = outcome.err().map(|e| e.detail);
            d.checked_at = None;
        });
        ctx.request_repaint();
    });
}
