//! Permissões dos agentes na aba Agentes de IA: o nível de cada um, os pedidos abertos e o registro.

use std::collections::BTreeSet;
use std::sync::mpsc::{channel, Receiver};

use buscaultra_core::agent_access::{Level, LogEntry, Outcome, Policy};
use buscaultra_core::protocol::{Request, Response};
use eframe::egui::{self, RichText};

use super::super::approvals::agent_name;
use super::super::App;
use super::widgets::{group, row};
use crate::actions::Outcome as Notice;
use crate::service::Service;
use crate::theme;
use buscaultra_view::format;

const LOG_LINES: usize = 20;
const LEVELS: [(Level, &str); 3] = [(Level::Read, "Só leitura"), (Level::Confirm, "Confirmar cada ação"), (Level::Full, "Acesso total")];

/// Permissões lidas do serviço (`Err` = indisponível ou versão antiga).
type Loaded = Result<(Policy, Vec<LogEntry>), String>;

pub(super) struct Access {
    rx: Receiver<Loaded>,
    state: Option<Loaded>,
}

impl Access {
    /// Começa a ler numa thread; a aba mostra o andamento.
    pub(super) fn load(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(read());
            ctx.request_repaint();
        });
        Self { rx, state: None }
    }
}

fn read() -> Loaded {
    let mut svc = Service::default();
    let Response::AccessPolicy { policy } = svc.call(Request::AccessPolicyGet)? else {
        return Err("resposta inesperada do serviço".into());
    };
    let Response::AccessLog { entries } = svc.call(Request::AccessLog { max: LOG_LINES })? else {
        return Err("resposta inesperada do serviço".into());
    };
    Ok((policy, entries))
}

fn label(level: Level) -> &'static str {
    LEVELS.iter().find(|(l, _)| *l == level).map_or("", |(_, text)| text)
}

fn outcome_text(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Approved => "aprovada",
        Outcome::Denied => "negada",
        Outcome::Expired => "expirou",
        Outcome::Executed => "executada",
        Outcome::Failed => "falhou",
    }
}

/// Agentes com linha própria: os conectados aqui, os que já têm nível e os que já pediram algo.
fn listed(connected: &[String], policy: &Policy, log: &[LogEntry]) -> BTreeSet<String> {
    connected.iter().chain(policy.agents.keys()).chain(log.iter().map(|e| &e.agent)).cloned().collect()
}

impl App {
    pub(super) fn agent_access_groups(&mut self, ui: &mut egui::Ui, access: &mut Access, connected: &[String]) {
        let p = theme::palette(ui.ctx());
        if let Ok(loaded) = access.rx.try_recv() {
            access.state = Some(loaded);
        }
        let (policy, log) = match &mut access.state {
            None => {
                ui.add(egui::Spinner::new());
                return;
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("Permissões indisponíveis: {e}")).color(p.warn));
                return;
            }
            Some(Ok(loaded)) => (&mut loaded.0, &loaded.1),
        };
        let mut change = None;
        group(ui, "O que cada agente pode fazer", |ui| {
            for id in listed(connected, policy, log) {
                let current = policy.level(&id);
                let note = (current == Level::Full).then_some(|ui: &mut egui::Ui| {
                    ui.label(RichText::new("Exclui, move e encerra sem perguntar.").small().color(p.warn));
                });
                row(ui, &agent_name(&id), note, |ui| {
                    egui::ComboBox::from_id_salt(("nivel", &id)).width(180.0).selected_text(label(current)).show_ui(ui, |ui| {
                        for (level, text) in LEVELS {
                            if ui.selectable_label(level == current, text).clicked() && level != current {
                                change = Some((id.clone(), level));
                            }
                        }
                    });
                });
            }
        });
        ui.label(RichText::new("Consultas nunca pedem permissão. Em qualquer nível, as ações ficam no registro e as pastas do Windows são recusadas. O nome é o que o próprio agente informa.").small().color(p.text3));
        ui.add_space(8.0);
        if ui.button("Ver pedidos em aberto").clicked() {
            self.open_approvals(false);
        }
        ui.add_space(10.0);
        group(ui, "Últimas ações", |ui| {
            if log.is_empty() {
                ui.label(RichText::new("Nenhuma ação ainda.").color(p.text3));
            }
            for e in log.iter().rev() {
                let color = if matches!(e.outcome, Outcome::Failed | Outcome::Denied) { p.warn } else { p.text2 };
                let line = format!("{} · {} · {} · {}", format::date(e.at_ms), agent_name(&e.agent), outcome_text(e.outcome), e.summary);
                let tip = if e.detail.is_empty() { e.summary.clone() } else { format!("{}\n{}", e.summary, e.detail) };
                ui.add(egui::Label::new(RichText::new(line).small().color(color)).truncate()).on_hover_text(tip);
            }
        });
        if let Some((id, level)) = change {
            policy.agents.insert(id, level);
            let (policy, ctx, tx) = (policy.clone(), self.ctx.clone(), self.outcomes_tx.clone());
            std::thread::spawn(move || {
                let notice = match Service::default().call_action(Request::AccessPolicySet { policy }) {
                    Ok(()) => Notice::Info("Permissão salva".into()),
                    Err(e) => Notice::Error(format!("Permissão não salva: {}", e.detail)),
                };
                let _ = tx.send(notice);
                ctx.request_repaint();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_core::agent_access::Class;

    #[test]
    fn agents_seen_anywhere_get_one_row_each() {
        let mut policy = Policy::default();
        policy.agents.insert("cursor".into(), Level::Full);
        let entry = LogEntry { at_ms: 0, agent: "meu-agente".into(), tool: String::new(), class: Class::DestructiveAction, outcome: Outcome::Denied, summary: String::new(), detail: String::new() };
        let rows: Vec<String> = listed(&["claude-code".into(), "cursor".into()], &policy, &[entry]).into_iter().collect();
        assert_eq!(rows, ["claude-code", "cursor", "meu-agente"]);
    }

    #[test]
    fn every_level_has_a_label() {
        assert!([Level::Read, Level::Confirm, Level::Full].iter().all(|l| !label(*l).is_empty()));
    }
}
