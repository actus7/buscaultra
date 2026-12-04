//! Barra de status: contagem à esquerda; à direita, a atividade do serviço
//! (indexação, conteúdo) num item discreto que abre os detalhes.

use buscaultra_core::protocol::{ContentStatus, StatusResponse, VolumeState};
use eframe::egui::{self, Align, Layout, RichText};

use super::{connections, settings, App, Empty};
use crate::prefs::Tab;
use crate::{theme};
use buscaultra_view::format;

const PROGRESS_W: f32 = 56.0;
const DETAILS_W: f32 = 380.0;

/// Escolha no popover de detalhes do índice.
enum Detail {
    Fix,
    Settings,
}

/// Porcentagem do conteúdo já indexado (0–100).
fn content_percent(c: &ContentStatus) -> u8 {
    let total = c.indexed + c.pending;
    if total == 0 {
        return 100;
    }
    (c.indexed.saturating_mul(100) / total).min(100) as u8
}

/// O que o item de atividade mostra (um estado por vez, do mais importante).
enum Activity {
    Scanning(String),
    Content(u8),
    Idle,
}

fn activity(s: &StatusResponse) -> Activity {
    let scanning: Vec<&str> = s.volumes.iter().filter(|v| v.state == VolumeState::Scanning).map(|v| v.root.as_str()).collect();
    if !scanning.is_empty() {
        return Activity::Scanning(scanning.join(", "));
    }
    match &s.content {
        Some(c) if !c.ready => Activity::Content(content_percent(c)),
        _ => Activity::Idle,
    }
}

impl App {
    /// Rodapé da aba atual: Busca e Espaço mostram o índice; as demais, o próprio estado.
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        match self.prefs.tab {
            Tab::Busca | Tab::Espaco => self.index_status(ui),
            tab => {
                let text = footer_for(&self.tab_facts(tab, ui.ctx()));
                if !text.is_empty() {
                    ui.label(RichText::new(text).color(theme::palette(ui.ctx()).text2));
                }
            }
        }
    }

    /// Fatos do rodapé de cada aba (só o que já está em memória, sem coleta nova).
    fn tab_facts(&self, tab: Tab, ctx: &egui::Context) -> FooterFacts {
        match tab {
            Tab::Processos => {
                let t = &self.processes.totals;
                FooterFacts {
                    items: Some(format!("{} processos", format::count(t.processes))),
                    extra: Some(format!("CPU {:.0}%", t.cpu_percent)),
                    updated_secs: None,
                }
            }
            Tab::Conexoes => connections::footer_facts(ctx),
            Tab::Servicos => super::services::footer_facts(),
            Tab::Inicializacao => super::startup::footer_facts(ctx),
            Tab::Historico => self.history.footer_facts(),
            Tab::Desempenho => self.sampler.latest().map_or_else(FooterFacts::default, |snap| FooterFacts {
                items: Some(format!("CPU {:.0}%", snap.cpu.total_percent)),
                extra: Some(format!("Memória {}%", snap.memory.load_percent.min(100))),
                updated_secs: None,
            }),
            Tab::Busca | Tab::Espaco => FooterFacts::default(),
        }
    }

    /// Contagem, tempo e atividade do índice (rodapé da Busca e do Espaço).
    fn index_status(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.count_text).color(p.text2));
            ui.label(RichText::new(&self.time_text).color(p.text3).font(theme::data_font(11.5)));
            let n = self.results.selected.len();
            if n > 1 {
                ui.label(RichText::new(format!("· {} selecionados", format::count(n))).color(p.text3));
            }
            if self.content_partial() {
                ui.label(RichText::new("· resultados parciais").color(p.warn))
                    .on_hover_text("O índice de conteúdo ainda não terminou: arquivos não indexados ficam de fora.\nEscolha uma pasta em \"Em:\" para buscar em tudo agora.");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.activity_item(ui));
        });
    }

    fn activity_item(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let Some(s) = &self.status else {
            if matches!(self.empty, Empty::ServiceDown) {
                ui.label(RichText::new("● serviço parado").color(p.danger));
            }
            return;
        };
        let not_elevated = !s.elevated && !s.volumes.is_empty();
        let act = activity(s);
        // Da direita para a esquerda: o botão é o próprio item; spinner/barra ao lado.
        let (text, color) = match &act {
            Activity::Scanning(roots) => (format!("Indexando {roots}…"), p.text2),
            Activity::Content(pct) => (format!("Conteúdo {pct}%"), p.text2),
            Activity::Idle => ("● Índice em dia".to_string(), p.ok),
        };
        let resp = ui.add(egui::Button::new(RichText::new(text).color(color).small()).frame(false)).on_hover_text("Detalhes do índice");
        match act {
            Activity::Scanning(_) => {
                ui.add(egui::Spinner::new().size(11.0).color(p.accent));
            }
            Activity::Content(pct) => {
                let bar = egui::ProgressBar::new(f32::from(pct) / 100.0).desired_width(PROGRESS_W).desired_height(4.0).fill(p.accent);
                ui.add(bar);
            }
            Activity::Idle => {}
        }
        if not_elevated {
            ui.label(RichText::new(theme::icon::WARN).font(theme::icon_font(12.0)).color(p.warn))
                .on_hover_text("Serviço sem privilégio de administrador: usando varredura lenta em vez da MFT. Clique em \"Detalhes do índice\" para corrigir.");
        }
        let mut pick = None;
        egui::Popup::menu(&resp).width(DETAILS_W).show(|ui| pick = self.index_details(ui));
        if let Some(d) = pick {
            egui::Popup::close_all(ui.ctx());
            match d {
                Detail::Fix => self.install_service(),
                Detail::Settings => self.open_settings_at(settings::INDEX_TAB),
            }
        }
    }

    /// Popover do item de atividade.
    fn index_details(&self, ui: &mut egui::Ui) -> Option<Detail> {
        let p = theme::palette(ui.ctx());
        let s = self.status.as_ref()?;
        let mut pick = None;
        ui.label(RichText::new("Índice").font(theme::semibold(14.0)).color(p.text));
        ui.add_space(6.0);
        for v in &s.volumes {
            ui.horizontal(|ui| {
                ui.label(RichText::new(theme::icon::DRIVE).font(theme::icon_font(13.0)).color(p.text3));
                let name = if v.label.is_empty() { v.root.clone() } else { format!("{} ({})", v.label, v.root) };
                ui.label(RichText::new(name).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (text, color) = match v.state {
                        VolumeState::Ready => (format!("{} itens", format::count(v.entries)), p.text2),
                        VolumeState::Scanning => ("Indexando…".to_string(), p.accent),
                        VolumeState::Error => (format!("Erro: {}", v.error.clone().unwrap_or_default()), p.danger),
                    };
                    ui.label(RichText::new(text).font(theme::data_font(12.0)).color(color));
                });
            });
        }
        if let Some(c) = &s.content {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Conteúdo dos arquivos").color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (text, color) = if c.ready { ("Pronto".to_string(), p.ok) } else { (format!("{}%", content_percent(c)), p.text2) };
                    ui.label(RichText::new(text).font(theme::data_font(12.0)).color(color));
                });
            });
            if !c.ready {
                let bar = egui::ProgressBar::new(f32::from(content_percent(c)) / 100.0).desired_height(4.0).fill(p.accent);
                ui.add(bar);
            }
            let mut detail = format!("{} indexados", format::count(c.indexed as usize));
            if c.pending > 0 {
                detail += &format!(" · {} na fila", format::count(c.pending as usize));
            }
            detail += &format!(" · {} em disco", format::size(c.bytes_on_disk));
            ui.label(RichText::new(detail).small().color(p.text3));
        }
        if !s.elevated && !s.volumes.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("O serviço está sem privilégio de administrador e usa varredura (mais lenta) em vez da MFT.").color(p.warn));
            if ui.button("Corrigir").clicked() {
                pick = Some(Detail::Fix);
            }
        }
        ui.add_space(6.0);
        ui.separator();
        if crate::widgets::menu_item(ui, "Configurações do índice…", "") {
            pick = Some(Detail::Settings);
        }
        pick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(indexed: u64, pending: u64) -> ContentStatus {
        ContentStatus { indexed, pending, bytes_on_disk: 0, ready: pending == 0 }
    }

    #[test]
    fn content_percent_rounds_down_and_handles_empty() {
        assert_eq!(content_percent(&content(0, 0)), 100);
        assert_eq!(content_percent(&content(62, 38)), 62);
        assert_eq!(content_percent(&content(1, 2)), 33);
        assert_eq!(content_percent(&content(0, 5)), 0);
    }
}

/// Fatos da aba atual para o rodapé. Cada aba preenche os seus com uma função pura.
#[derive(Default)]
pub struct FooterFacts {
    /// Ex.: "326 conexões".
    pub items: Option<String>,
    /// Ex.: "CPU 6%" ou "2 MB/s"; mostrado só quando há dado.
    pub extra: Option<String>,
    /// Segundos desde a última atualização do snapshot.
    pub updated_secs: Option<u64>,
}

/// Texto do rodapé: "326 conexões · 2 MB/s · atualizado há 1 s". Partes sem dado somem.
pub fn footer_for(facts: &FooterFacts) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    parts.extend(facts.items.clone());
    parts.extend(facts.extra.clone());
    if let Some(secs) = facts.updated_secs {
        parts.push(format!("atualizado há {secs} s"));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod footer_tests {
    use super::*;

    #[test]
    fn footer_joins_available_parts_and_skips_missing_ones() {
        let full = FooterFacts { items: Some("326 conexões".into()), extra: Some("2 MB/s".into()), updated_secs: Some(1) };
        assert_eq!(footer_for(&full), "326 conexões · 2 MB/s · atualizado há 1 s");
        let none = FooterFacts::default();
        assert_eq!(footer_for(&none), "");
        let only_time = FooterFacts { updated_secs: Some(3), ..Default::default() };
        assert_eq!(footer_for(&only_time), "atualizado há 3 s");
    }
}
