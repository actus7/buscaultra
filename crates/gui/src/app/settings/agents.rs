//! Aba Agentes de IA das Configurações: liga o MCP do BuscaUltra aos agentes
//! instalados neste computador.

use std::path::PathBuf;

use buscaultra_core::agents::{self, AgentInfo};
use eframe::egui::{self, RichText};

use super::widgets::{field, group, row, switch};
use super::Settings;
use crate::theme;
use super::super::App;

fn bu_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("bu.exe");
    if exe.exists() { Ok(exe) } else { Err("bu.exe não encontrado ao lado do aplicativo".into()) }
}

impl App {
    pub(super) fn agents_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Agentes de IA");
        ui.add_space(4.0);
        ui.label(RichText::new("Conecta o BuscaUltra aos seus agentes de IA pelo protocolo MCP: eles acham arquivos pelo índice em milissegundos, em vez de varrer pastas. Vale para todos os projetos.").color(p.text2));
        ui.add_space(10.0);
        let (found, missing): (Vec<&AgentInfo>, Vec<&AgentInfo>) = s.agents.iter().partition(|a| a.detected || a.installed);
        let pending: Vec<String> = found.iter().filter(|a| !a.installed).map(|a| a.id.clone()).collect();
        let installed: Vec<String> = found.iter().filter(|a| a.installed).map(|a| a.id.clone()).collect();
        let mut apply: Option<(Vec<String>, bool)> = None;
        group(ui, "Neste computador", |ui| {
            if found.is_empty() {
                ui.label(RichText::new("Nenhum agente encontrado.").color(p.text3));
                ui.add_space(6.0);
            }
            for a in &found {
                let mut on = a.installed;
                let path = |ui: &mut egui::Ui| {
                    ui.add(egui::Label::new(RichText::new(&a.config_path).small().color(p.text3)).truncate());
                };
                row(ui, &a.name, Some(path), |ui| {
                    if switch(ui, &mut on) {
                        apply = Some((vec![a.id.clone()], on));
                    }
                });
            }
        });
        if pending.len() > 1 || installed.len() > 1 {
            ui.horizontal(|ui| {
                if pending.len() > 1 && ui.button(format!("Ativar em todos ({})", pending.len())).clicked() {
                    apply = Some((pending.clone(), true));
                }
                if installed.len() > 1 && ui.button("Desativar em todos").clicked() {
                    apply = Some((installed.clone(), false));
                }
            });
            ui.add_space(10.0);
        }
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(|a| a.name.as_str()).collect();
            ui.label(RichText::new(format!("Não encontrados: {}", names.join(", "))).small().color(p.text3));
            ui.add_space(10.0);
        }
        if !installed.is_empty() {
            self.agent_access_groups(ui, &mut s.access, &installed);
            ui.add_space(10.0);
        }
        let mut copy = false;
        group(ui, "Outros agentes", |ui| {
            field(ui, "Configuração manual", "Cole no arquivo de servidores MCP do agente (comando: bu.exe mcp).", |ui| {
                copy = ui.button(format!("{}  Copiar JSON", theme::icon::COPY)).clicked();
            });
        });
        if copy {
            match bu_exe() {
                Ok(exe) => {
                    ui.ctx().copy_text(agents::snippet(&exe));
                    self.toast("Configuração copiada");
                }
                Err(e) => self.toast_error(e),
            }
        }
        let Some((ids, enabled)) = apply else { return };
        let exe = if enabled {
            match bu_exe() {
                Ok(e) => Some(e),
                Err(e) => return self.toast_error(e),
            }
        } else {
            None
        };
        let failures: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                let r = match &exe {
                    Some(exe) => agents::install(id, exe),
                    None => agents::uninstall(id),
                };
                r.err().map(|e| format!("{id}: {e}"))
            })
            .collect();
        if failures.len() < ids.len() {
            self.toast(if enabled { "MCP ativado. Reinicie o agente para ele aparecer." } else { "MCP desativado" });
        }
        for f in failures {
            self.toast_error(f);
        }
        s.agents = agents::list();
    }
}
