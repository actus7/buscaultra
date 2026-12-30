//! Pedidos dos agentes de IA: a janela em que o dono aprova ou nega cada ação do MCP. Quem abre é o
//! `bu.exe`, com `--approvals`, a cada pedido novo; sem pedidos, nada fica rodando. Com a janela
//! aberta, uma thread relê a fila do serviço a cada segundo (pedidos vencem em 5 minutos).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use buscaultra_core::agent_access::{Class, PendingInfo};
use buscaultra_core::agents;
use buscaultra_core::protocol::{Request, Response};
use eframe::egui::{self, RichText};

use super::App;
use crate::service::Service;
use crate::theme::{self, icon, Tone};
use crate::widgets::{primary_button, secondary_button, sheet, status_pill, Sheet};

const WIDTH: f32 = 560.0;
const POLL: Duration = Duration::from_secs(1);
/// A janela pode aparecer no meio de um clique: "Permitir" só vale depois deste tempo na tela.
const ARM_AFTER: Duration = Duration::from_millis(1200);

enum Msg {
    Pending(Vec<PendingInfo>),
    Failed(String),
}

#[derive(Default)]
pub struct Approvals {
    feed: Option<Feed>,
    pending: Vec<PendingInfo>,
    /// Primeira lista já chegou.
    loaded: bool,
    /// Desde quando a lista atual está na tela.
    shown_at: Option<Instant>,
    /// A janela estava na bandeja: volta para lá quando não houver mais pedidos.
    hide_after: bool,
}

struct Feed {
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Approvals {
    pub fn is_open(&self) -> bool {
        self.feed.is_some()
    }
}

/// Nome para o dono reconhecer: o do agente conhecido, ou o que o agente declarou.
pub fn agent_name(id: &str) -> String {
    agents::name_of(id).map_or_else(|| id.to_owned(), str::to_owned)
}

fn read_pending(svc: &mut Service) -> Msg {
    match svc.call(Request::AccessList) {
        Ok(Response::AccessList { pending }) => Msg::Pending(pending),
        Ok(_) => Msg::Failed("Resposta inesperada do serviço".into()),
        Err(e) => Msg::Failed(e),
    }
}

/// Mudou algo além da idade dos pedidos?
fn same_requests(a: &[PendingInfo], b: &[PendingInfo]) -> bool {
    a.iter().map(|p| p.id).eq(b.iter().map(|p| p.id))
}

/// Argumentos em linhas legíveis; texto que não é JSON sai como veio.
fn details(args: &str) -> String {
    serde_json::from_str::<serde_json::Value>(args).and_then(|v| serde_json::to_string_pretty(&v)).unwrap_or_else(|_| args.to_owned()).replace("\\\\", "\\")
}

impl App {
    /// Abre a janela de pedidos (de novo, se já estava aberta). `hide_after`: ao acabar, volta à bandeja.
    pub(super) fn open_approvals(&mut self, hide_after: bool) {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, stopped, ctx) = (tx.clone(), stop.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let mut svc = Service::default();
            while !stopped.load(Ordering::Relaxed) && sender.send(read_pending(&mut svc)).is_ok() {
                ctx.request_repaint();
                std::thread::sleep(POLL);
            }
        });
        let hide_after = hide_after || self.approvals.hide_after;
        self.approvals = Approvals { feed: Some(Feed { rx, tx, stop }), hide_after, ..Approvals::default() };
    }

    fn close_approvals(&mut self, ctx: &egui::Context) {
        let hide = std::mem::take(&mut self.approvals).hide_after;
        if hide {
            self.hide(ctx);
        }
    }

    /// Envia a decisão numa thread. O pedido sai da lista já: o serviço só aceita uma decisão.
    fn decide(&mut self, id: u64, approve: bool) {
        let Some(feed) = &self.approvals.feed else { return };
        self.approvals.pending.retain(|p| p.id != id);
        self.approvals.shown_at = Some(Instant::now());
        let (tx, ctx) = (feed.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            if let Err(e) = Service::default().call_action(Request::AccessDecide { id, approve }) {
                let _ = tx.send(Msg::Failed(e.detail));
            }
            ctx.request_repaint();
        });
    }

    /// Desenha a janela quando aberta. Chamado a cada quadro.
    pub(super) fn show_approvals(&mut self, ctx: &egui::Context) {
        let Some(feed) = &self.approvals.feed else { return };
        for msg in feed.rx.try_iter().collect::<Vec<_>>() {
            match msg {
                Msg::Pending(list) => {
                    if !same_requests(&list, &self.approvals.pending) {
                        self.approvals.shown_at = Some(Instant::now());
                    }
                    self.approvals.pending = list;
                    self.approvals.loaded = true;
                }
                Msg::Failed(e) => {
                    self.toast_error(format!("Pedidos dos agentes: {e}"));
                    return self.close_approvals(ctx);
                }
            }
        }
        if self.approvals.pending.is_empty() {
            if self.approvals.loaded {
                self.close_approvals(ctx);
            }
            return;
        }
        let waited = self.approvals.shown_at.map_or(Duration::ZERO, |t| t.elapsed());
        let armed = waited >= ARM_AFTER;
        if !armed {
            ctx.request_repaint_after(ARM_AFTER - waited);
        }
        let subtitle = match self.approvals.pending.len() {
            1 => "1 ação aguarda a sua decisão".to_owned(),
            n => format!("{n} ações aguardam a sua decisão"),
        };
        let s = Sheet { icon: Some(icon::LOCK), subtitle: Some(&subtitle), ..Sheet::new("pedidos-agentes", "Pedido de um agente de IA", WIDTH) };
        let mut later = false;
        let mut footer = |ui: &mut egui::Ui| later |= secondary_button(ui, "Decidir depois");
        let mut choice = None;
        let pending = &self.approvals.pending;
        // Sem atalho de teclado para permitir: Enter e Espaço podem ser do que o dono digitava.
        let closed = sheet(ctx, &s, |ui| {
            for (i, p) in pending.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                if let Some(approve) = request(ui, p, armed) {
                    choice = Some((p.id, approve));
                }
            }
        }, Some(&mut footer));
        if let Some((id, approve)) = choice {
            self.decide(id, approve);
        }
        if closed || later {
            self.close_approvals(ctx);
        }
    }
}

/// Um pedido: quem, o quê, os detalhes e os dois botões. `Some(true)` = permitir.
fn request(ui: &mut egui::Ui, p: &PendingInfo, armed: bool) -> Option<bool> {
    let c = theme::palette(ui.ctx());
    let destructive = p.class != Class::ReversibleAction;
    let mut choice = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(agent_name(&p.agent)).font(theme::text_font(theme::TextRole::Label)).color(c.text));
        if destructive {
            status_pill(ui, "Ação destrutiva", Tone::Danger);
        }
        ui.label(RichText::new(format!("há {} s", p.age_secs)).small().color(c.text3));
    });
    ui.add(egui::Label::new(RichText::new(&p.summary).color(c.text)).wrap());
    egui::CollapsingHeader::new(RichText::new("Ver tudo o que será feito").small().color(c.text2)).id_salt(("pedido", p.id)).show(ui, |ui| {
        ui.label(RichText::new(format!("{}\n{}", p.tool, details(&p.args))).monospace().small().color(c.text2));
    });
    ui.horizontal(|ui| {
        if primary_button(ui, "Permitir", destructive, armed, "Leia o pedido antes de permitir.") {
            choice = Some(true);
        }
        if secondary_button(ui, "Negar") {
            choice = Some(false);
        }
    });
    choice
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(id: u64, age_secs: u64) -> PendingInfo {
        PendingInfo { id, agent: "cursor".into(), tool: "delete_files".into(), class: Class::DestructiveAction, summary: String::new(), args: String::new(), age_secs }
    }

    #[test]
    fn only_a_different_request_restarts_the_wait_before_allowing() {
        assert!(same_requests(&[pending(1, 0)], &[pending(1, 9)]), "só a idade mudou");
        assert!(!same_requests(&[pending(1, 0)], &[pending(1, 0), pending(2, 0)]));
        assert!(!same_requests(&[pending(1, 0)], &[pending(2, 0)]));
    }

    #[test]
    fn details_show_every_path_readably() {
        let text = details(r#"{"paths":["C:\\a.txt","C:\\b.txt"],"permanent":true}"#);
        assert!(text.contains(r"C:\a.txt") && text.contains(r"C:\b.txt") && text.contains("\"permanent\": true"), "{text}");
        assert_eq!(details("não é json"), "não é json");
    }

    #[test]
    fn known_agents_show_their_product_name() {
        assert_eq!(agent_name("claude-code"), "Claude Code");
        assert_eq!(agent_name("meu-agente"), "meu-agente");
    }
}
