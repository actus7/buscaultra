//! Abas Índice e Exclusões das Configurações: unidades, pastas extras e
//! atributos ignorados. Alterações vão ao serviço com um atraso curto.

use std::time::Instant;

use buscaultra_core::protocol::{Request, VolumeState, VolumeStatus};
use buscaultra_view::format;
use eframe::egui::{self, RichText};

use super::widgets::{editable_list, field, group, locked_banner, switch, value};
use super::{Settings, Tab, SAVE_DELAY};
use crate::actions::Outcome;
use crate::service::Service;
use crate::theme;
use super::super::App;

/// "NTFS · tempo real · 4.430.060 itens" sob o nome da unidade.
fn volume_hint(v: Option<&VolumeStatus>) -> String {
    let Some(v) = v else { return "Fora do índice".into() };
    let method = if v.method == buscaultra_core::index::Method::Mft { "tempo real" } else { "varredura" };
    let state = match v.state {
        VolumeState::Ready => format!("{} itens", format::count(v.entries)),
        VolumeState::Scanning => "indexando…".into(),
        VolumeState::Error => format!("erro: {}", v.error.clone().unwrap_or_default()),
    };
    [v.filesystem.as_str(), method, state.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

impl App {
    pub(super) fn index_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Índice");
        ui.add_space(8.0);
        if Self::service_missing(ui, s) {
            return;
        }
        let Some(status) = self.status.clone() else {
            ui.add(egui::Spinner::new());
            return;
        };
        let manage = status.can_manage_index;
        if !manage && locked_banner(ui) {
            self.elevate(Tab::Index);
        }
        if !status.elevated {
            ui.label(RichText::new("O serviço está sem privilégio de administrador e usa varredura (mais lenta). Reinstale o serviço para usar a MFT.").color(p.warn));
            ui.add_space(8.0);
        }
        let Some(Some(cfg)) = &mut s.config else { return };
        let mut changed = false;
        let mut rescan = false;
        let mut drives: Vec<String> =
            status.volumes.iter().map(|v| v.root.clone()).filter(|r| r.len() == 2 && r.ends_with(':')).chain(cfg.excluded_drives.iter().cloned()).collect();
        drives.sort();
        drives.dedup();
        ui.add_enabled_ui(manage, |ui| {
            group(ui, "Unidades", |ui| {
                for d in drives {
                    let vol = status.volumes.iter().find(|v| v.root == d);
                    let title = match vol.map(|v| v.label.as_str()).filter(|l| !l.is_empty()) {
                        Some(label) => format!("{d}  {label}"),
                        None => d.clone(),
                    };
                    let mut on = !cfg.excluded_drives.contains(&d);
                    field(ui, &title, &volume_hint(vol), |ui| {
                        if switch(ui, &mut on) {
                            if on { cfg.excluded_drives.retain(|x| x != &d) } else { cfg.excluded_drives.push(d.clone()) }
                            changed = true;
                        }
                    });
                }
                field(ui, "Unidades removíveis", "Pendrives e HDs externos", |ui| changed |= switch(ui, &mut cfg.include_removable));
            });
        });
        if let Some(c) = &status.content {
            group(ui, "Conteúdo dos arquivos", |ui| {
                value(ui, "Arquivos indexados", &format::count(c.indexed as usize));
                if c.pending > 0 {
                    value(ui, "Na fila", &format::count(c.pending as usize));
                }
                value(ui, "Espaço em disco", &format::size(c.bytes_on_disk));
            });
        }
        ui.add_enabled_ui(manage, |ui| {
            group(ui, "Pastas extras", |ui| {
                let empty = "Nenhuma. Use para pastas de rede ou fora das unidades (ex.: \\\\nas\\fotos).";
                changed |= editable_list(ui, "pastas-extras", &mut cfg.folders, &mut s.new_folder, "\\\\servidor\\compartilhamento", empty);
            });
            group(ui, "Manutenção", |ui| {
                field(ui, "Reindexar", "Normalmente não é necessário: o índice se atualiza sozinho.", |ui| {
                    rescan = ui.button("Reindexar tudo").clicked();
                });
            });
        });
        if changed {
            s.save_at = Some(Instant::now() + SAVE_DELAY);
        }
        if rescan {
            let (ctx, tx) = (self.ctx.clone(), self.outcomes_tx.clone());
            std::thread::spawn(move || {
                let outcome = match Service::default().call(Request::Rescan) {
                    Ok(_) => Outcome::Info("Reindexação iniciada".into()),
                    Err(e) => Outcome::Error(e),
                };
                let _ = tx.send(outcome);
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn exclusions_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Exclusões");
        ui.add_space(8.0);
        if Self::service_missing(ui, s) {
            return;
        }
        let manage = self.status.as_ref().is_some_and(|st| st.can_manage_index);
        if !manage && locked_banner(ui) {
            self.elevate(Tab::Exclusions);
        }
        let Some(Some(cfg)) = &mut s.config else { return };
        let mut changed = false;
        ui.add_enabled_ui(manage, |ui| {
            group(ui, "Atributos", |ui| {
                field(ui, "Ocultar arquivos ocultos", "Atributo H", |ui| changed |= switch(ui, &mut cfg.exclude_hidden));
                field(ui, "Ocultar arquivos de sistema", "Atributo S", |ui| changed |= switch(ui, &mut cfg.exclude_system));
            });
            group(ui, "Pastas ignoradas", |ui| {
                ui.label(RichText::new("Tudo dentro delas some dos resultados. Aceita curingas: *\\node_modules, *\\.git, C:\\Windows\\WinSxS").small().color(p.text3));
                ui.add_space(8.0);
                changed |= editable_list(ui, "exclusoes", &mut cfg.exclude_paths, &mut s.new_exclude, "*\\node_modules", "Nenhuma pasta ignorada.");
            });
        });
        if changed {
            s.save_at = Some(Instant::now() + SAVE_DELAY);
        }
    }
}
