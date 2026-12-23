//! Linha do app de maior banda, logo abaixo do cabeçalho: um app por vez, trocado a cada
//! `SWITCH_EVERY` segundos com um esmaecimento curto. Para enquanto o ponteiro está sobre ela
//! (a dica mostra o ranking completo). Pede desenho só no ritmo da troca, nunca continuamente.

use std::time::Duration;

use buscaultra_view::format;
use eframe::egui::{self, RichText, Sense};

use super::header::AppRate;
use crate::theme::{self, TextRole};

/// Tempo em que cada app fica à mostra.
const SWITCH_EVERY: f64 = 3.0;
/// Duração do esmaecimento no começo de cada troca.
const FADE: f64 = 0.25;
/// Intervalo entre quadros enquanto o app novo esmaece.
const FADE_FRAME: Duration = Duration::from_millis(33);
/// Altura fixa reservada: a linha existe sempre, então trocar o texto não empurra a tabela.
pub const LINE_H: f32 = 18.0;
const EMPTY: &str = "Sem tráfego no momento";
const UNMEASURED: &str = "Sem medição de rede";

/// Relógio da linha: tempo virtual (parado enquanto o ponteiro está sobre ela) e o instante
/// do último quadro, em segundos da interface.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rotation {
    clock: f64,
    last: Option<f64>,
}

impl Rotation {
    /// Avança o tempo virtual até `now`; não avança enquanto `hovered`.
    pub fn advance(self, now: f64, hovered: bool) -> Self {
        let clock = match self.last {
            Some(last) if !hovered => self.clock + (now - last).max(0.0),
            _ => self.clock,
        };
        Self { clock, last: Some(now) }
    }
}

/// Índice do app da vez: muda a cada `SWITCH_EVERY` segundos e volta ao início no fim da lista.
pub fn slot(clock: f64, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (clock.max(0.0) / SWITCH_EVERY).floor() as usize % count
}

/// Opacidade do app da vez: sobe de 0 a 1 nos primeiros `FADE` segundos de cada troca.
pub fn alpha(clock: f64) -> f32 {
    let into = clock.rem_euclid(SWITCH_EVERY);
    (into / FADE).min(1.0) as f32
}

/// Até o próximo quadro útil: o esmaecimento anda em `FADE_FRAME`; fora dele, só na troca.
fn next_frame(clock: f64) -> Duration {
    let into = clock.rem_euclid(SWITCH_EVERY);
    if into < FADE {
        FADE_FRAME
    } else {
        Duration::from_secs_f64(SWITCH_EVERY - into)
    }
}

/// Texto de um app: "chrome.exe ↑ 30 KB/s ↓ 1 MB/s".
fn rates_text(app: &AppRate) -> String {
    format!("{} ↑ {}/s ↓ {}/s", app.name, format::size(app.rate.sent), format::size(app.rate.received))
}

/// Texto da linha no instante `clock`: o app da vez, ou o aviso sem tráfego / sem medição.
pub fn line_text(top: Option<&[AppRate]>, clock: f64) -> String {
    match top {
        None => UNMEASURED.to_owned(),
        Some([]) => EMPTY.to_owned(),
        Some(apps) => format!("Mais tráfego: {}", rates_text(&apps[slot(clock, apps.len())])),
    }
}

/// Dica ao passar o ponteiro: o ranking completo, um app por linha.
pub fn tip_text(top: &[AppRate]) -> String {
    top.iter().map(rates_text).collect::<Vec<_>>().join("\n")
}

/// Desenha a linha de altura fixa e avança o relógio. `top` é `None` sem medição de rede.
pub fn show(ui: &mut egui::Ui, top: Option<&[AppRate]>, rotation: &mut Rotation) {
    let p = theme::palette(ui.ctx());
    let now = ui.ctx().input(|i| i.time);
    let text = line_text(top, rotation.clock);
    let color = p.text2.linear_multiply(alpha(rotation.clock));
    let label = egui::Label::new(RichText::new(text).font(theme::text_font(TextRole::Label)).color(color))
        .truncate()
        .sense(Sense::hover());
    // Alinhada à esquerda, como o título; `add_sized` centralizaria.
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let resp = ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), LINE_H), layout, |ui| {
        ui.set_min_size(ui.available_size());
        ui.add(label)
    }).inner;
    if let Some(apps) = top.filter(|apps| !apps.is_empty()) {
        resp.clone().on_hover_text(tip_text(apps));
    }
    *rotation = rotation.advance(now, resp.hovered());
    if top.is_some_and(|apps| !apps.is_empty()) && !resp.hovered() {
        ui.ctx().request_repaint_after(next_frame(rotation.clock));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::processes::net_data::Rate;

    fn app(name: &str, sent: u64, received: u64) -> AppRate {
        AppRate { name: name.to_owned(), rate: Rate { sent, received } }
    }

    #[test]
    fn slot_changes_every_three_seconds_and_wraps_around() {
        assert_eq!(slot(0.0, 3), 0);
        assert_eq!(slot(2.9, 3), 0);
        assert_eq!(slot(3.0, 3), 1);
        assert_eq!(slot(8.9, 3), 2);
        assert_eq!(slot(9.0, 3), 0, "volta ao primeiro app no fim da lista");
        assert_eq!(slot(4.0, 0), 0, "lista vazia não indexa nada");
    }

    #[test]
    fn fade_ramps_up_at_the_start_of_each_switch() {
        assert_eq!(alpha(0.0), 0.0);
        assert!((alpha(0.125) - 0.5).abs() < 1e-6);
        assert_eq!(alpha(1.0), 1.0);
        assert_eq!(alpha(3.0), 0.0, "cada troca recomeça o esmaecimento");
    }

    #[test]
    fn advance_stops_while_hovered_and_resumes_without_a_jump() {
        let r = Rotation::default().advance(10.0, false).advance(11.0, false);
        assert_eq!(r.clock, 1.0);
        let paused = r.advance(16.0, true);
        assert_eq!(paused.clock, 1.0, "sobre a linha o tempo não anda");
        assert_eq!(paused.advance(17.0, false).clock, 2.0, "ao sair, anda só o tempo fora da linha");
    }

    #[test]
    fn line_text_shows_one_app_and_the_idle_messages() {
        let top = [app("chrome.exe", 2048, 1_048_576), app("spotify.exe", 10, 0)];
        assert_eq!(line_text(Some(&top), 0.0), "Mais tráfego: chrome.exe ↑ 2 KB/s ↓ 1 MB/s");
        assert_eq!(line_text(Some(&top), 3.5), "Mais tráfego: spotify.exe ↑ 10 B/s ↓ 0 B/s");
        assert_eq!(line_text(Some(&[]), 0.0), "Sem tráfego no momento");
        assert_eq!(line_text(None, 0.0), "Sem medição de rede");
    }

    #[test]
    fn tip_lists_every_app_on_its_own_line() {
        let top = [app("a.exe", 1, 0), app("b.exe", 0, 2)];
        assert_eq!(tip_text(&top), "a.exe ↑ 1 B/s ↓ 0 B/s\nb.exe ↑ 0 B/s ↓ 2 B/s");
    }
}
