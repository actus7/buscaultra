//! Painel de detalhes do processo selecionado, embaixo da tabela: título, campos em grade e
//! altura ajustável pela alça do topo. Sem seleção, some. Em janela baixa abre recolhido numa linha.
//! Lê só o cache de fatos (a consulta roda em outra thread).

use buscaultra_sys::process::{ProcessFacts, ProcessKey};
use eframe::egui::{self, RichText};

use super::menu::priority_label;
use super::state::ProcessesState;
use super::GLYPH;
use crate::theme::{self, space};

const PANEL_ID: &str = "processos-detalhes";
const COLLAPSED_ID: &str = "processos-detalhes-recolhido";
/// Altura mínima do painel aberto, em pixels.
const MIN_H: f32 = 120.0;
/// Fração da área útil que o painel aberto pode ocupar no máximo.
const MAX_SHARE: f32 = 0.5;
/// Fração da área útil que o painel ocupa quando se abre pela primeira vez.
const START_SHARE: f32 = 0.4;
/// Área útil (altura da aba, sem cabeçalho) abaixo da qual o painel abre recolhido.
const LOW_AREA_H: f32 = 420.0;
/// Altura do painel recolhido: só o título.
const COLLAPSED_H: f32 = 40.0;
const TITLE_SIZE: f32 = 13.0;
const CAPTION_ICON_SIZE: f32 = 15.0;
const CLOSE_ICON: &str = "\u{E8BB}";
const CLOSE_ICON_SIZE: f32 = 12.0;
const NONE: &str = "—";

/// Desenha o painel no fundo de `ui`. Deve vir antes da tabela, que ocupa o resto.
pub(super) fn panel(ui: &mut egui::Ui, st: &mut ProcessesState) {
    let Some(key) = st.single_key() else { return };
    let area = ui.available_height();
    let low = area < LOW_AREA_H;
    let collapsed = low && !st.details_open;
    let pad = space::S2 as i8;
    let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(0, pad));
    let panel = egui::Panel::bottom(if collapsed { COLLAPSED_ID } else { PANEL_ID })
        .resizable(!collapsed)
        .frame(frame)
        .default_size(if collapsed { COLLAPSED_H } else { (area * START_SHARE).clamp(MIN_H, max_h(area)) });
    let panel = if collapsed { panel } else { panel.size_range(MIN_H..=max_h(area)) };
    panel.show(ui, |ui| card(ui, st, key, low, collapsed));
}

/// Maior altura do painel aberto: metade da área, nunca abaixo do mínimo.
fn max_h(area: f32) -> f32 {
    (area * MAX_SHARE).max(MIN_H)
}

/// Moldura do painel: título sempre; campos só quando aberto.
fn card(ui: &mut egui::Ui, st: &mut ProcessesState, key: ProcessKey, low: bool, collapsed: bool) {
    let p = theme::palette(ui.ctx());
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.line))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(space::S3 as i8, space::S2 as i8))
        .show(ui, |ui| {
            title_row(ui, st, key, low);
            if collapsed {
                return;
            }
            ui.add_space(space::S1);
            match st.facts_of(key) {
                None => {
                    ui.label(RichText::new("Carregando detalhes…").color(p.text3));
                }
                Some(None) => {
                    ui.label(RichText::new("Detalhes indisponíveis: o Windows negou o acesso a este processo.").color(p.text3));
                }
                Some(Some(facts)) => fields_grid(ui, facts),
            }
        });
}

/// Ícone, nome e PID; à direita, o recolher/expandir (janela baixa) e o fechar.
fn title_row(ui: &mut egui::Ui, st: &mut ProcessesState, key: ProcessKey, low: bool) {
    let p = theme::palette(ui.ctx());
    let name = st.display_name(key).unwrap_or("Processo").to_owned();
    ui.horizontal(|ui| {
        ui.label(RichText::new(GLYPH).font(theme::icon_font(CAPTION_ICON_SIZE)).color(p.accent));
        ui.add(egui::Label::new(RichText::new(name).font(theme::semibold(TITLE_SIZE)).color(p.text)).truncate());
        ui.label(RichText::new(format!("PID {}", key.pid)).color(p.text3));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, CLOSE_ICON, "Fechar detalhes") {
                st.selection.retain(|_| false);
            }
            if low {
                let (icon, tip) = if st.details_open { (theme::icon::CHEVRON, "Recolher detalhes") } else { (theme::icon::CHEVRON_UP, "Expandir detalhes") };
                if icon_button(ui, icon, tip) {
                    st.details_open = !st.details_open;
                }
            }
        });
    });
}

fn icon_button(ui: &mut egui::Ui, icon: &str, tip: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let button = egui::Button::new(RichText::new(icon).font(theme::icon_font(CLOSE_ICON_SIZE)).color(p.text2)).frame(false);
    ui.add(button).on_hover_text(tip).clicked()
}

/// Campos em grade de 2 colunas: rótulo em `text3`, valor selecionável (copiar com Ctrl+C).
fn fields_grid(ui: &mut egui::Ui, f: &ProcessFacts) {
    let p = theme::palette(ui.ctx());
    egui::Grid::new("processos-detalhes-campos").num_columns(2).spacing([space::S3, space::S1]).show(ui, |ui| {
        for (label, value) in fields(f) {
            ui.label(RichText::new(label).color(p.text3));
            ui.add(egui::Label::new(RichText::new(value).color(p.text)).wrap().selectable(true));
            ui.end_row();
        }
    });
}

/// Rótulo e valor de cada campo, na ordem da grade.
fn fields(f: &ProcessFacts) -> Vec<(&'static str, String)> {
    let who = [f.description.as_deref(), f.company.as_deref(), f.version.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    vec![
        ("Caminho", f.image_path.as_deref().unwrap_or(NONE).to_owned()),
        ("Linha de comando", f.command_line.as_deref().unwrap_or(NONE).to_owned()),
        ("Descrição", if who.is_empty() { NONE.to_owned() } else { who }),
        ("Arquitetura", f.architecture.unwrap_or(NONE).to_owned()),
        ("Elevado", yes_no(f.elevated).to_owned()),
        ("Prioridade", f.priority.map_or(NONE, priority_label).to_owned()),
        ("Eficiência", if f.efficiency_mode { "ativado" } else { "desligado" }.to_owned()),
    ]
}

fn yes_no(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "sim",
        Some(false) => "não",
        None => NONE,
    }
}
