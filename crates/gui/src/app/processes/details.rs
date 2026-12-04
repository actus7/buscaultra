//! Faixa de detalhes do processo selecionado: caminho, linha de comando e fatos.
//! Lê só o cache de fatos (a consulta roda em outra thread).

use buscaultra_sys::process::ProcessFacts;
use eframe::egui::{self, RichText};

use super::menu::priority_label;
use super::state::ProcessesState;
use crate::theme;

pub(super) fn details(ui: &mut egui::Ui, st: &ProcessesState) {
    let p = theme::palette(ui.ctx());
    let Some(key) = st.single_key() else { return };
    match st.facts_of(key) {
        None => {
            ui.label(RichText::new("Carregando detalhes…").color(p.text3));
        }
        Some(None) => {
            ui.label(RichText::new("Detalhes indisponíveis: o Windows negou o acesso a este processo.").color(p.text3));
        }
        Some(Some(f)) => facts_lines(ui, f),
    }
}

fn facts_lines(ui: &mut egui::Ui, f: &ProcessFacts) {
    let p = theme::palette(ui.ctx());
    let path = f.image_path.as_deref().unwrap_or("—");
    let cmd = f.command_line.as_deref().unwrap_or("—");
    let who = [f.description.as_deref(), f.company.as_deref(), f.version.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let eco = if f.efficiency_mode { "ativado" } else { "desligado" };
    let facts = format!(
        "Arquitetura {} · Elevado {} · Prioridade {} · Eficiência {eco}",
        f.architecture.unwrap_or("—"),
        yes_no(f.elevated),
        f.priority.map_or("—", priority_label),
    );
    for line in [format!("Caminho: {path}"), format!("Linha de comando: {cmd}"), who, facts] {
        if !line.is_empty() {
            ui.add(egui::Label::new(RichText::new(line).color(p.text2)).truncate());
        }
    }
}

fn yes_no(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "sim",
        Some(false) => "não",
        None => "—",
    }
}
