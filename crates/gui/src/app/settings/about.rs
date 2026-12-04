//! Aba Sobre das Configurações: versão, atualizações e licenças.

use buscaultra_view::format;
use eframe::egui::{self, RichText};

use super::widgets::{field, group, switch, value};
use crate::{shell, theme};
use super::super::App;

/// Largura aproximada da linha de links do Sobre, para centralizá-la.
const ABOUT_LINKS_W: f32 = 290.0;

/// `THIRD_PARTY_LICENSES.html` instalado ao lado do executável.
fn third_party_licenses() -> Option<String> {
    let path = std::env::current_exe().ok()?.with_file_name("THIRD_PARTY_LICENSES.html");
    path.exists().then(|| path.to_string_lossy().into_owned())
}

impl App {
    fn updates_group(&mut self, ui: &mut egui::Ui) {
        use crate::update::Phase;
        let p = theme::palette(ui.ctx());
        let st = self.updater.status();
        group(ui, "Atualizações", |ui| {
            field(ui, "Verificar automaticamente", "Procura uma versão nova a cada 30 minutos", |ui| {
                if switch(ui, &mut self.prefs.auto_update) {
                    self.updater.set_auto(self.prefs.auto_update);
                    self.save_prefs();
                }
            });
            let (title, hint) = match (&st.phase, &st.available, &st.error) {
                (Phase::Checking, ..) => ("Verificando…".to_string(), String::new()),
                (Phase::Downloading | Phase::Installing, Some(r), _) => (format!("Instalando a versão {}…", r.version), "O BuscaUltra reabre sozinho ao terminar".to_string()),
                (_, Some(r), _) => (format!("Versão {} disponível", r.version), format!("Você usa a {}", env!("CARGO_PKG_VERSION"))),
                (_, None, Some(e)) => ("Não foi possível verificar".to_string(), e.clone()),
                (_, None, None) => (
                    "Você tem a versão mais recente".to_string(),
                    st.checked_at.as_ref().map_or_else(|| format!("Versão {}", env!("CARGO_PKG_VERSION")), |t| format!("Versão {} · verificado às {t}", env!("CARGO_PKG_VERSION"))),
                ),
            };
            field(ui, &title, &hint, |ui| {
                let idle = st.phase == Phase::Idle;
                if st.available.is_some() {
                    let button = egui::Button::new(RichText::new("Atualizar agora").color(p.on_accent)).fill(p.accent).min_size(egui::vec2(0.0, 28.0));
                    if ui.add_enabled(idle, button).clicked() {
                        self.updater.install();
                    }
                } else if st.phase == Phase::Checking {
                    ui.add(egui::Spinner::new());
                } else if ui.add_enabled(idle, egui::Button::new("Buscar atualizações").min_size(egui::vec2(0.0, 28.0))).clicked() {
                    self.updater.check_now();
                }
            });
        });
    }

    pub(super) fn about_tab(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.heading("Sobre");
        ui.add_space(8.0);
        let version = self.status.as_ref().map_or(env!("CARGO_PKG_VERSION").to_string(), |s| s.version.clone());
        ui.vertical_centered(|ui| {
            ui.add(egui::Image::new(&self.logo).max_width(80.0));
            ui.add_space(8.0);
            ui.label(RichText::new("BuscaUltra").font(theme::semibold(18.0)).color(p.text));
            ui.label(RichText::new(format!("Versão {version}")).color(p.text3));
            ui.add_space(6.0);
            ui.label(RichText::new("Busca instantânea de arquivos para Windows, em tempo real.").color(p.text2));
        });
        ui.add_space(16.0);
        group(ui, "", |ui| {
            if let Some(s) = &self.status {
                value(ui, "Itens indexados", &format::count(s.total));
                value(ui, "Unidades e pastas", &format::count(s.volumes.len()));
            }
            value(ui, "Linha de comando", "bu.exe <consulta>");
            value(ui, "Agentes de IA", "bu.exe mcp");
        });
        self.updates_group(ui);
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("© 2026 Alex Schmitt · uso não comercial (PolyForm Noncommercial 1.0.0)").small().color(p.text3));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                // Centraliza a linha de links (o `horizontal` alinha à esquerda).
                ui.add_space(((ui.available_width() - ABOUT_LINKS_W) / 2.0).max(0.0));
                ui.hyperlink_to("Código-fonte", env!("CARGO_PKG_REPOSITORY"));
                ui.label(RichText::new("·").color(p.text3));
                ui.hyperlink_to("Licença", format!("{}/blob/main/LICENSE", env!("CARGO_PKG_REPOSITORY")));
                if let Some(path) = third_party_licenses() {
                    ui.label(RichText::new("·").color(p.text3));
                    if ui.link("Licenças de terceiros").clicked() {
                        if let Err(e) = shell::open(&path) {
                            self.toast_error(e);
                        }
                    }
                }
            });
        });
    }
}
