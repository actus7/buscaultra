//! Bloco Serviço da aba Sistema: estado do serviço privilegiado (em execução,
//! versão, protocolo, autorização desta conta) e o botão Instalar/Reparar.

use std::thread;
use std::time::{Duration, Instant};

use buscaultra_core::protocol::{Request, Response, PROTOCOL_VERSION};
use eframe::egui::{self, RichText};

use super::{read_state, shared_state, update, Shared};
use crate::app::settings::widgets::{field, group};
use crate::app::App;
use crate::service::Service;
use crate::theme;

/// Intervalo de releitura enquanto a aba Sistema está aberta.
const REFRESH_EVERY: Duration = Duration::from_secs(3);
const STATE_NAME: &str = "buscaultra.sistema.servico";

/// Resposta do serviço ao `Hello`: `None` = não respondeu (parado ou não instalado).
#[derive(Clone, Default)]
struct Health {
    hello: Option<(u32, String)>,
    checked_at: Option<Instant>,
    pending: bool,
}

impl App {
    pub(super) fn service_group(&mut self, ui: &mut egui::Ui) {
        let shared: Shared<Health> = shared_state(ui, STATE_NAME);
        let health = read_state(&shared);
        if !health.pending && health.checked_at.is_none_or(|t| t.elapsed() >= REFRESH_EVERY) {
            refresh(shared.clone(), ui.ctx().clone());
        }
        ui.ctx().request_repaint_after(REFRESH_EVERY);

        let p = theme::palette(ui.ctx());
        let (state, state_color) = match &health.hello {
            Some((_, v)) => (format!("Em execução · versão {v}"), p.ok),
            None => ("Não instalado ou parado".to_string(), p.warn),
        };
        let (proto_text, proto_color) = match &health.hello {
            Some((proto, _)) if *proto == PROTOCOL_VERSION => (format!("{proto} · compatível"), p.ok),
            Some((proto, _)) => (format!("{proto} · esperado {PROTOCOL_VERSION}"), p.warn),
            None => ("—".to_string(), p.text3),
        };
        let authorized = self.status.as_ref().map(|s| s.can_manage_index);
        let (auth_text, auth_color) = match authorized {
            Some(true) => ("Sim", p.ok),
            Some(false) => ("Não", p.warn),
            None => ("Desconhecido", p.text3),
        };
        let mut install = false;
        group(ui, "Serviço privilegiado", |ui| {
            field(
                ui,
                "Estado",
                "Faz as ações de administrador sem um aviso do UAC a cada uso. Sem ele, essas ações e a leitura da MFT ficam indisponíveis.",
                |ui| {
                    ui.label(RichText::new(state.as_str()).color(state_color));
                },
            );
            field(ui, "Protocolo", "Precisa ser o mesmo do BuscaUltra instalado. Divergência pede reparar o serviço.", |ui| {
                ui.label(RichText::new(proto_text).color(proto_color));
            });
            field(
                ui,
                "Autorizado para esta conta",
                "Contas autorizadas: o dono do serviço e administradores. As demais não alteram o índice nem usam ações privilegiadas.",
                |ui| {
                    ui.label(RichText::new(auth_text).color(auth_color));
                },
            );
            field(
                ui,
                "Instalar ou reparar",
                "Instala o serviço e o inicia, ou corrige uma instalação com problema. O Windows pede confirmação (UAC).",
                |ui| {
                    install = ui.button("Instalar/Reparar serviço").clicked();
                },
            );
        });
        ui.add_space(4.0);
        if install {
            self.install_service();
        }
    }
}

/// Pergunta ao serviço a versão e o protocolo, em segundo plano.
fn refresh(shared: Shared<Health>, ctx: egui::Context) {
    thread::spawn(move || {
        let hello = match Service::default().call(Request::Hello { proto: PROTOCOL_VERSION }) {
            Ok(Response::Hello { proto, version }) => Some((proto, version)),
            _ => None,
        };
        update(&shared, |h| {
            h.hello = hello;
            h.checked_at = Some(Instant::now());
            h.pending = false;
        });
        ctx.request_repaint();
    });
}
