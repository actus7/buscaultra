//! Aba Histórico: gráficos empilhados das últimas horas e dias e quem pesou no instante ou intervalo.
//! A leitura roda em thread de fundo; a aba só desenha o que já chegou.

mod actions;
mod chart;
mod header;
mod menu;
mod procs;
mod summary;

use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use buscaultra_sys::history::{report, Bucket, Range, TopProcess, METRICS};
use buscaultra_view::format;
use buscaultra_view::history::{self as hist, ProcUse, Sort};
use eframe::egui::{self, Color32};
use mpsc::{Receiver, TryRecvError};

use super::layout::empty_view;
use super::App;
use crate::table::TableState;
use crate::theme::{self, Palette};
use crate::widgets;
use chart::Lane;
use menu::lane_menu;

/// Buckets por gráfico (aproximadamente um por pixel).
const BUCKETS: usize = 480;
/// Intervalo de releitura enquanto a aba estiver aberta (janelas de até 6 h).
const REFRESH: Duration = Duration::from_secs(5);
/// Releitura de janelas longas: lê dias brutos inteiros (~30 MB/dia), então é espaçada.
// ponytail: releitura fixa de 60 s; cache incremental do último dia se a janela de 7 dias pesar.
const REFRESH_LONG: Duration = Duration::from_secs(60);
/// Escala mínima de disco e rede (bytes/s), para não ampliar ruído.
const RATE_FLOOR: f32 = 1024.0;
const PERCENT_MAX: f32 = 100.0;
const GLYPH: &str = "\u{E81C}";
/// Padrão: 24 h. Personalizado começa em 48 h.
const DEFAULT_WINDOW: usize = 2;
const DEFAULT_CUSTOM_HOURS: u32 = 48;
const HIST_ARG: &str = "--hist";
const AXIS_H: f32 = 16.0;
const AXIS_FONT: f32 = 12.0;

/// Título, cor, formatação e escala fixa (`None` = escala pelo pico) de um gráfico.
type LaneStyle = (&'static str, Color32, fn(f32) -> String, Option<f32>);

/// Estilo de cada gráfico, na ordem da tela.
fn lane_style(p: &Palette, index: usize) -> LaneStyle {
    match index {
        0 => ("CPU", p.accent, percent, Some(PERCENT_MAX)),
        1 => ("Memória", p.ok, percent, Some(PERCENT_MAX)),
        2 => ("Disco", p.warn, rate, None),
        3 => ("Rede", p.text2, rate, None),
        _ => ("GPU", p.accent, percent, Some(PERCENT_MAX)),
    }
}

fn percent(value: f32) -> String {
    format!("{value:.0}%")
}

fn rate(value: f32) -> String {
    format!("{}/s", format::size(value.max(0.0) as u64))
}

/// Dados de um intervalo já lidos: processos que mais pesaram e uma série por métrica.
pub struct Loaded {
    range: Range,
    top: Arc<Vec<TopProcess>>,
    series: Vec<Vec<Option<Bucket>>>,
    /// Processo com mais CPU média no intervalo inteiro (calculado na leitura de fundo).
    busiest: Option<ProcUse>,
}

pub struct HistoryState {
    /// Índice em `hist::WINDOWS`; `None` = personalizado (horas em `custom_hours`).
    window: Option<usize>,
    custom_hours: u32,
    loaded: Option<Loaded>,
    pending: Option<Receiver<Loaded>>,
    /// Último pedido de leitura: duração da janela e quando foi feito.
    requested: Option<(i64, Instant)>,
    /// Seleção por instantes (âncora e ponta), em segundos Unix; `None` = sem seleção.
    selection: Option<(i64, i64)>,
    hover: Option<usize>,
    sort: Sort,
    procs: Vec<ProcUse>,
    procs_key: Option<(Range, Sort)>,
    procs_pending: Option<Receiver<Vec<ProcUse>>>,
    proc_row: Option<usize>,
    table: TableState,
    /// Valor do ponto sob o ponteiro no último clique direito num gráfico.
    menu_value: Option<String>,
}

impl HistoryState {
    /// Rodapé da aba: duração do intervalo mostrado e amostras gravadas nele.
    pub fn footer_facts(&self) -> super::status::FooterFacts {
        let Some(loaded) = &self.loaded else { return super::status::FooterFacts::default() };
        let hours = (loaded.range.to_unix - loaded.range.from_unix) / hist::HOUR_SECS;
        let span = if hours >= 48 { format!("Últimos {} dias", hours / 24) } else { format!("Últimas {hours} h") };
        let samples: u32 = loaded.series.first().map_or(0, |s| s.iter().flatten().map(|b| b.samples).sum());
        super::status::FooterFacts {
            items: Some(span),
            extra: Some(format!("{} amostras", format::count(samples as usize))),
            updated_secs: None,
        }
    }

    /// Lê `--hist <1h|24h|7d>` para abrir já na janela pedida (para captura).
    pub fn new() -> Self {
        let (window, custom_hours) = initial_window();
        Self {
            window,
            custom_hours,
            loaded: None,
            pending: None,
            requested: None,
            selection: None,
            hover: None,
            sort: Sort::Cpu,
            procs: Vec::new(),
            procs_key: None,
            procs_pending: None,
            proc_row: None,
            table: TableState::default(),
            menu_value: None,
        }
    }

    fn span(&self) -> i64 {
        match self.window {
            Some(i) => hist::WINDOWS[i].1,
            None => i64::from(self.custom_hours) * hist::HOUR_SECS,
        }
    }

    /// Busca nova quando a janela mudou ou a última leitura envelheceu. Nunca há duas leituras ao mesmo tempo.
    fn ensure_loaded(&mut self, ctx: &egui::Context, now: i64) {
        if self.pending.is_some() {
            return;
        }
        let span = self.span();
        let due = self
            .requested
            .is_none_or(|(s, at)| s != span || at.elapsed() >= refresh_every(span));
        if !due {
            return;
        }
        self.requested = Some((span, Instant::now()));
        self.pending = Some(spawn_load(ctx, hist::range_ending_at(now, span)));
    }

    fn poll_load(&mut self) {
        let Some(rx) = &self.pending else {
            return;
        };
        match rx.try_recv() {
            Ok(loaded) => {
                self.loaded = Some(loaded);
                self.pending = None;
                // Dados novos: "quem pesou" é recalculado para a seleção atual.
                self.procs_key = None;
            }
            Err(TryRecvError::Empty) => {}
            // A thread morreu sem resposta: a próxima tentativa vem na releitura seguinte.
            Err(TryRecvError::Disconnected) => self.pending = None,
        }
    }

    fn poll_procs(&mut self) {
        let Some(rx) = &self.procs_pending else {
            return;
        };
        match rx.try_recv() {
            Ok(rows) => {
                self.procs = rows;
                self.procs_pending = None;
                self.proc_row = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.procs_pending = None,
        }
    }

    /// Calcula "quem pesou" em thread de fundo quando a seleção, a ordem ou os dados mudam.
    fn ensure_procs(&mut self, ctx: &egui::Context) {
        let Some(range) = self.selected_range() else {
            self.procs.clear();
            self.procs_key = None;
            return;
        };
        let key = (range, self.sort);
        if self.procs_key == Some(key) || self.procs_pending.is_some() {
            return;
        }
        let Some(loaded) = &self.loaded else {
            return;
        };
        self.procs_key = Some(key);
        self.procs_pending = Some(spawn_top(ctx, Arc::clone(&loaded.top), self.sort));
    }

    /// Intervalo selecionado, em segundos Unix: do bucket mais cedo ao fim do mais tarde.
    fn selected_range(&self) -> Option<Range> {
        let (a, b) = self.selection?;
        let width = (self.span() / BUCKETS as i64).max(1);
        Some(Range {
            from_unix: a.min(b),
            to_unix: a.max(b) + width,
        })
    }

    /// Slots (buckets) do intervalo selecionado, para destacar nos gráficos.
    fn selected_slots(&self, range: Range) -> Option<(usize, usize)> {
        let selected = self.selected_range()?;
        Some((
            hist::slot_of(range, selected.from_unix, BUCKETS),
            hist::slot_of(range, selected.to_unix - 1, BUCKETS),
        ))
    }

    /// Converte um bucket do gráfico em instante e atualiza a seleção (clique ou arrasto).
    fn select_slot(&mut self, slot: usize, drag: bool) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let at = hist::bucket_start(loaded.range, BUCKETS, slot);
        self.selection = match (drag, self.selection) {
            (true, Some((anchor, _))) => Some((anchor, at)),
            _ => Some((at, at)),
        };
    }
}

impl Default for HistoryState {
    fn default() -> Self {
        Self::new()
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Janela inicial: a de `--hist`, se houver, senão 24 h.
fn initial_window() -> (Option<usize>, u32) {
    let args: Vec<String> = std::env::args().collect();
    let span = args
        .iter()
        .position(|a| a == HIST_ARG)
        .and_then(|i| args.get(i + 1))
        .and_then(|text| hist::parse_span(text));
    let Some(secs) = span else {
        return (Some(DEFAULT_WINDOW), DEFAULT_CUSTOM_HOURS);
    };
    match hist::WINDOWS.iter().position(|(_, s)| *s == secs) {
        Some(i) => (Some(i), DEFAULT_CUSTOM_HOURS),
        None => (
            None,
            (secs / hist::HOUR_SECS).clamp(1, i64::from(hist::MAX_CUSTOM_HOURS)) as u32,
        ),
    }
}

/// Período de releitura de uma janela de `span` segundos.
fn refresh_every(span: i64) -> Duration {
    if span <= 6 * hist::HOUR_SECS {
        REFRESH
    } else {
        REFRESH_LONG
    }
}

/// Leitura do intervalo (uma passada no arquivo) em thread de fundo.
fn spawn_load(ctx: &egui::Context, range: Range) -> Receiver<Loaded> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        // Se a aba já foi fechada o envio falha; o resultado simplesmente não tem para quem ir.
        let _ = tx.send(read_report(range));
        ctx.request_repaint();
    });
    rx
}

/// Lê séries e processos do intervalo. Sem pasta ou com erro, vira lacuna e aviso no log.
fn read_report(range: Range) -> Loaded {
    let result = match buscaultra_sys::history::default_dir() {
        Some(dir) => report(&dir, range, BUCKETS, usize::MAX),
        None => Err(std::io::Error::other("LOCALAPPDATA não definido")),
    };
    match result {
        Ok(read) => {
            let busiest = hist::rank_top(&read.top, Sort::Cpu).into_iter().next();
            Loaded {
                range,
                top: Arc::new(read.top),
                series: read.series,
                busiest,
            }
        }
        Err(error) => {
            eprintln!("buscaultra: histórico ilegível: {error}");
            Loaded {
                range,
                top: Arc::new(Vec::new()),
                series: vec![vec![None; BUCKETS]; METRICS.len()],
                busiest: None,
            }
        }
    }
}

/// Eixo de tempo sob os gráficos: início, meio e "agora" do intervalo.
fn time_axis(ui: &mut egui::Ui, range: Range) {
    let p = theme::palette(ui.ctx());
    let [start, middle, end] = hist::axis_labels(range);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), AXIS_H),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    let font = egui::FontId::proportional(AXIS_FONT);
    painter.text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        start,
        font.clone(),
        p.text2,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        middle,
        font.clone(),
        p.text2,
    );
    painter.text(
        rect.right_center(),
        egui::Align2::RIGHT_CENTER,
        end,
        font,
        p.text2,
    );
}

fn spawn_top(ctx: &egui::Context, top: Arc<Vec<TopProcess>>, sort: Sort) -> Receiver<Vec<ProcUse>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(hist::rank_top(&top, sort));
        ctx.request_repaint();
    });
    rx
}

impl App {
    pub(super) fn history_view(&mut self, ui: &mut egui::Ui) {
        if !self.prefs.history_enabled {
            empty_view(
                ui,
                GLYPH,
                "Histórico",
                "O histórico está desligado nas configurações.",
                None,
            );
            return;
        }
        let ctx = ui.ctx().clone();
        self.history.poll_load();
        self.history.poll_procs();
        self.history.ensure_loaded(&ctx, unix_now());
        self.history.ensure_procs(&ctx);
        ctx.request_repaint_after(REFRESH);
        // Barra sempre visível: sem ela, a última faixa (GPU) parece cortada e a rolagem fica escondida.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .show(ui, |ui| {
                self.history_windows(ui);
                self.history_summary(ui);
                self.history_charts(ui);
                self.history_selection(ui);
                self.history_procs(ui);
            });
    }

    /// Seletor de janela: presets e o personalizado em horas.
    fn history_windows(&mut self, ui: &mut egui::Ui) {
        let st = &mut self.history;
        ui.horizontal_wrapped(|ui| {
            for (i, (label, _)) in hist::WINDOWS.iter().enumerate() {
                if ui.selectable_label(st.window == Some(i), *label).clicked() {
                    st.window = Some(i);
                    st.selection = None;
                }
            }
            if ui
                .selectable_label(st.window.is_none(), "Personalizado")
                .clicked()
            {
                st.window = None;
                st.selection = None;
            }
            if st.window.is_none() {
                let max = hist::MAX_CUSTOM_HOURS;
                ui.add(
                    egui::DragValue::new(&mut st.custom_hours)
                        .range(1..=max)
                        .suffix(" h"),
                );
            }
        });
        ui.add_space(8.0);
    }

    /// Gráficos empilhados. Os eventos do ponteiro são aplicados depois de desenhar.
    fn history_charts(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let st = &self.history;
        let Some(loaded) = &st.loaded else {
            ui.label(egui::RichText::new("Lendo o histórico…").color(p.text2));
            return;
        };
        let selected = st.selected_slots(loaded.range);
        let cursor = st.hover;
        let mut press = None;
        let mut drag = None;
        let mut hover = None;
        let mut value = None;
        let mut choice = None;
        time_axis(ui, loaded.range);
        for (i, series) in loaded.series.iter().enumerate() {
            let (title, color, format, fixed) = lane_style(&p, i);
            let max = fixed.unwrap_or_else(|| hist::scale_max(series, RATE_FLOOR));
            let lane = Lane {
                title,
                series,
                range: loaded.range,
                max,
                color,
                format,
            };
            let response = chart::show(ui, &lane, cursor, selected);
            let slot = |r: &egui::Response| chart::pointer_slot(r, loaded.range, BUCKETS);
            hover = hover.or(slot(&response).filter(|_| response.hover_pos().is_some()));
            if response.clicked() || response.drag_started() {
                press = press.or(slot(&response));
            }
            if response.dragged() {
                drag = drag.or(slot(&response));
            }
            if response.secondary_clicked() {
                value = slot(&response)
                    .and_then(|slot| actions::point_text(&lane, slot));
            }
            choice = choice.or(widgets::context_menu(
                &response,
                &lane_menu(response.hover_pos().is_some()),
            ));
            ui.add_space(6.0);
        }
        self.apply_pointer(hover, press, drag);
        if value.is_some() {
            self.history.menu_value = value;
        }
        if let Some(act) = choice {
            self.lane_act(ui.ctx(), act);
        }
    }

    fn apply_pointer(&mut self, hover: Option<usize>, press: Option<usize>, drag: Option<usize>) {
        self.history.hover = hover;
        if let Some(slot) = press {
            self.history.select_slot(slot, false);
        } else if let Some(slot) = drag {
            self.history.select_slot(slot, true);
        }
    }

    /// Texto do intervalo escolhido e botão para limpar a seleção.
    fn history_selection(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let Some(range) = self.history.selected_range() else {
            ui.label(
                egui::RichText::new("Clique num ponto ou arraste para ver quem pesou.")
                    .color(p.text3),
            );
            return;
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(actions::period_label(range)).color(p.text2));
            if ui.button("Limpar seleção").clicked() {
                self.history.selection = None;
            }
        });
    }
}
