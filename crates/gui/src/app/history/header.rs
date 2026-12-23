//! Cabeçalho do Histórico: totais do intervalo, pico com horário e processo que mais consumiu.

use buscaultra_view::format;
use buscaultra_view::history as hist;
use eframe::egui;

use super::summary::{self, Stats};
use super::{percent, rate, App, Loaded, BUCKETS};
use crate::theme::Tone;
use crate::widgets::{page_header, Metric};

/// Posição das faixas em `Loaded::series` (mesma ordem de `lane_style`).
const CPU: usize = 0;
const MEMORY: usize = 1;
const NET: usize = 3;
const NO_DATA: &str = "sem dados";

/// Texto de um cartão. Dono das strings, porque `Metric` só empresta.
pub struct Card {
    title: String,
    value: String,
    sub: String,
}

/// "HH:MM" de um instante Unix. Recorta a data de `clock` (dd/mm HH:MM:SS) para caber no cartão.
fn hour_minute(unix: i64) -> String {
    hist::clock(unix).get(6..11).unwrap_or_default().to_owned()
}

fn lane_card(title: &str, stats: Option<Stats>, format: fn(f32) -> String) -> Card {
    let (value, sub) = match stats {
        Some(s) => (
            format(s.avg),
            format!("pico {} às {}", format(s.peak), hour_minute(s.peak_at)),
        ),
        None => ("—".to_owned(), NO_DATA.to_owned()),
    };
    Card {
        title: title.to_owned(),
        value,
        sub,
    }
}

fn lane(loaded: &Loaded, index: usize) -> &[Option<buscaultra_sys::history::Bucket>] {
    loaded.series.get(index).map_or(&[], Vec::as_slice)
}

/// Os quatro cartões do intervalo: CPU e memória (média e pico), rede total e o processo mais pesado.
pub fn summary_cards(loaded: &Loaded, secs_per_bucket: f64) -> Vec<Card> {
    let net = lane(loaded, NET);
    let net_sub = summary::stats(net).map_or(NO_DATA.to_owned(), |s| {
        format!("pico {} às {}", rate(s.peak), hour_minute(s.peak_at))
    });
    let busiest = match &loaded.busiest {
        Some(p) => Card {
            title: "Mais consumiu".into(),
            value: p.name.clone(),
            sub: format!("CPU média {}", percent(p.cpu_percent)),
        },
        None => Card {
            title: "Mais consumiu".into(),
            value: "—".into(),
            sub: NO_DATA.into(),
        },
    };
    vec![
        lane_card("CPU média", summary::stats(lane(loaded, CPU)), percent),
        lane_card(
            "Memória média",
            summary::stats(lane(loaded, MEMORY)),
            percent,
        ),
        Card {
            title: "Rede no intervalo".into(),
            value: format::size(summary::total_bytes(net, secs_per_bucket) as u64),
            sub: net_sub,
        },
        busiest,
    ]
}

impl App {
    /// Cabeçalho com o resumo do intervalo lido. Não aparece sem dados ou em janela baixa (`page_header`).
    pub(super) fn history_summary(&self, ui: &mut egui::Ui) {
        let Some(loaded) = &self.history.loaded else {
            return;
        };
        let range = loaded.range;
        let secs_per_bucket = (range.to_unix - range.from_unix) as f64 / BUCKETS as f64;
        let cards = summary_cards(loaded, secs_per_bucket);
        let metrics: Vec<Metric<'_>> = cards
            .iter()
            .map(|c| Metric {
                title: &c.title,
                value: &c.value,
                sub: Some(&c.sub),
                tone: Tone::Neutral,
                spark: None,
            })
            .collect();
        let subtitle = super::actions::period_label(range);
        page_header(ui, "Histórico", &subtitle, &metrics);
        ui.add_space(8.0);
    }
}
