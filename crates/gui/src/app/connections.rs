//! Aba Conexões: TCP e UDP com o processo dono. Uma thread própria amostra só enquanto a aba é
//! desenhada; sem desenho por `IDLE_AFTER`, ela encerra. O estado fica na memória do contexto.

mod actions;
mod columns;
mod header;
mod menu;
mod top_line;

use buscaultra_view::sort::SortSpec;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use buscaultra_sys::connections::{Connection, ConnectionsCollector};
use buscaultra_sys::process::collect::ProcessCollector;
use buscaultra_sys::process::facts::facts;
use buscaultra_sys::process::{Process, ProcessKey};
use buscaultra_view::action_text::action_error;
use buscaultra_view::format;
use eframe::egui::{self, Id, RichText};

use super::App;
use super::layout::empty_view;
use super::status::FooterFacts;
use crate::prefs::Tab;
use crate::app::processes::net_data::Rates;
use crate::table::{self, csv, MenuTarget, TableConfig, TableEvent, TableState};
use crate::theme;
use actions::Dialog;
use columns::{ConnRows, Entry};
use header::Summary;
use menu::{connection_menu, MenuCtx};
use top_line::Rotation;

const TABLE_ID: &str = "conexoes";
const GLYPH: &str = "\u{E774}";
const STATE_ID: &str = "conexoes-estado";
const SAMPLE_EVERY: Duration = Duration::from_millis(1000);
/// Sem a aba desenhada por este tempo, a thread de amostragem encerra.
const IDLE_AFTER: Duration = Duration::from_secs(2);

/// Dono de uma conexão: chave do processo (para encerrar), nome e executável (para o ícone).
#[derive(Debug, Clone)]
pub(super) struct Owner {
    pub key: ProcessKey,
    pub name: Arc<str>,
    pub image: Option<String>,
}

type Owners = Arc<HashMap<u32, Owner>>;
/// Caminho do executável por processo, consultado uma vez por processo dono de conexão.
type Images = HashMap<ProcessKey, Option<String>>;

/// Última amostra e o que a thread precisa saber para continuar.
#[derive(Default)]
struct Feed {
    conns: Option<Arc<[Connection]>>,
    /// Motivo da última amostra ter falhado (a lista mostrada é a anterior).
    error: Option<String>,
    owners: Owners,
    /// Último desenho da aba; `None` antes do primeiro.
    seen: Option<Instant>,
    running: bool,
}

/// Linhas visíveis já filtradas e ordenadas, com a entrada que as produziu.
struct View {
    conns: Arc<[Connection]>,
    owners: Owners,
    filter: String,
    sort: SortSpec<&'static str>,
    rates: Option<Rates>,
    grouped: bool,
    entries: Arc<[Entry]>,
}

/// Contagens e tráfego da amostra, com as chaves (ponteiros) que o produziram.
struct SummaryCache {
    conns: Arc<[Connection]>,
    owners: Owners,
    rates: Option<Rates>,
    value: Arc<Summary>,
}

impl SummaryCache {
    fn is_for(&self, conns: &Arc<[Connection]>, owners: &Owners, rates: Option<&Rates>) -> bool {
        Arc::ptr_eq(&self.conns, conns) && Arc::ptr_eq(&self.owners, owners) && same_rates(self.rates.as_ref(), rates)
    }
}

/// Mesma medição de taxas (ou ausência dela nos dois lados).
fn same_rates(a: Option<&Rates>, b: Option<&Rates>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

/// Estado da aba: amostra, tabela, seleção e diálogo aberto. Compartilhado com a thread.
#[derive(Default)]
struct State {
    feed: Feed,
    view: Option<View>,
    /// Resumo da amostra atual; refeito só quando a amostra, o dono ou as taxas trocam.
    summary: Option<SummaryCache>,
    table: TableState,
    /// Colunas ordenadas, em ordem de prioridade (clicar cicla a coluna).
    sort: SortSpec<&'static str>,
    /// Cabeçalhos por app (botão "Agrupar por app").
    grouped: bool,
    selected: Option<Connection>,
    dialog: Option<Dialog>,
    /// Relógio da linha de maior banda (troca de app e pausa sobre a linha).
    rotation: Rotation,
}

/// Linhas visíveis, reaproveitadas enquanto amostra, dono, taxas, filtro e ordem não mudam.
fn visible_rows(state: &mut State, conns: &Arc<[Connection]>, owners: &Owners, filter: &str, rates: Option<&Rates>) -> Arc<[Entry]> {
    let grouped = state.grouped;
    if let Some(v) = &state.view {
        let same = Arc::ptr_eq(&v.conns, conns)
            && Arc::ptr_eq(&v.owners, owners)
            && v.filter == filter
            && v.sort == state.sort
            && v.grouped == grouped
            && same_rates(v.rates.as_ref(), rates);
        if same {
            return Arc::clone(&v.entries);
        }
    }
    let rows = columns::visible(conns, owners, filter, &state.sort, rates);
    let entries: Arc<[Entry]> = if grouped {
        columns::grouped(conns, owners, &rows).into()
    } else {
        rows.into_iter().map(Entry::Conn).collect()
    };
    state.view = Some(View {
        conns: Arc::clone(conns),
        owners: Arc::clone(owners),
        filter: filter.to_owned(),
        sort: state.sort.clone(),
        rates: rates.cloned(),
        grouped,
        entries: Arc::clone(&entries),
    });
    entries
}

type Shared = Arc<Mutex<State>>;

impl App {
    pub(super) fn connections_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let shared = shared(&ctx);
        let mut guard = lock(&shared);
        ensure_sampling(&ctx, &shared, &mut guard);
        let Some(conns) = guard.feed.conns.clone() else {
            let text = guard
                .feed
                .error
                .clone()
                .map_or_else(|| "Coletando conexões…".to_owned(), |e| format!("Não foi possível ler as conexões: {e}"));
            drop(guard);
            empty_view(ui, GLYPH, "Conexões", &text, None);
            return;
        };
        let owners = Arc::clone(&guard.feed.owners);
        self.icons.request_keys(owners.values().filter_map(|o| o.image.clone()));
        if let Some(error) = &guard.feed.error {
            ui.label(RichText::new(format!("Amostra atual falhou, mostrando a anterior: {error}")).color(theme::palette(&ctx).danger));
        }
        self.net.touch();
        let rates = self.net.rates();
        let entries = visible_rows(&mut guard, &conns, &owners, self.tab_filter(Tab::Conexoes), rates.as_ref());
        let reason = self.net.unavailable();
        let summary = current_summary(&mut guard, &conns, &owners, rates.as_ref());
        header::show(ui, &summary, reason.as_deref(), &mut guard.rotation);
        if let Some(reason) = &reason {
            let p = theme::palette(&ctx);
            ui.label(RichText::new(format!("Rede por processo indisponível: {reason}")).color(p.text3).font(theme::data_font(11.5)));
        }
        let state = &mut *guard;
        let shown = entries.iter().filter(|e| matches!(e, Entry::Conn(_))).count();
        let export = toolbar(ui, shown, &mut state.grouped);
        ui.add_space(6.0);
        let cols = columns::columns(rates.is_some(), ui.available_width());
        let cfg = TableConfig {
            id: TABLE_ID,
            cols: &cols,
            sort: &state.sort,
            row_h: self.prefs.density.row_height(),
        };
        let src = ConnRows {
            conns: &conns,
            entries: &entries,
            owners: &owners,
            icons: &self.icons,
            selected: state.selected.as_ref(),
            rates: rates.as_ref(),
        };
        let mut used = MenuCtx::default();
        let (events, pick) = table::show_with_menu(ui, &mut state.table, &cfg, &src, &mut self.prefs.widths, |target| {
            used = menu_ctx(&entries, &conns, &owners, target);
            connection_menu(&used)
        });
        if export {
            let flat: Vec<Entry> = entries.iter().filter(|e| matches!(e, Entry::Conn(_))).cloned().collect();
            let flat_src = ConnRows { entries: &flat, ..src };
            let result = csv::save_dialog("conexoes.csv", &cols, &flat_src, &theme::palette(&ctx));
            self.after_export(result);
        }
        drop(guard);
        apply_events(&shared, &conns, &entries, events);
        if let Some(act) = pick {
            self.connection_act(&ctx, &shared, act, &used);
        }
        self.connection_dialog(&ctx, &shared);
    }
}

/// Linha sob o menu: a conexão do alvo e o dono dela (se ainda estiver no roster).
fn menu_ctx(entries: &[Entry], conns: &[Connection], owners: &HashMap<u32, Owner>, target: &MenuTarget) -> MenuCtx {
    let conn = target.rows.first().and_then(|&row| match entries.get(row) {
        Some(Entry::Conn(i)) => conns.get(*i).cloned(),
        _ => None,
    });
    let owner = conn.as_ref().and_then(|c| owners.get(&c.pid).cloned());
    MenuCtx { conn, owner }
}

/// Contagem de conexões na linha de cima da aba.
fn toolbar(ui: &mut egui::Ui, shown: usize, grouped: &mut bool) -> bool {
    let p = theme::palette(ui.ctx());
    let text = format!("{} conexões", format::count(shown));
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).color(p.text2).font(theme::data_font(11.5)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let export = ui.button("Exportar lista…").clicked();
            ui.checkbox(grouped, "Agrupar por app");
            export
        })
        .inner
    })
    .inner
}

/// Traduz eventos da tabela em ordenação e seleção.
fn apply_events(shared: &Shared, conns: &[Connection], entries: &[Entry], events: Vec<TableEvent>) {
    let mut st = lock(shared);
    for event in events {
        match event {
            TableEvent::Sort(key) => st.sort.cycle(key),
            TableEvent::Pressed { row, .. } | TableEvent::SecondaryClicked(row) => {
                st.selected = match entries.get(row) {
                    Some(Entry::Conn(i)) => conns.get(*i).cloned(),
                    _ => None,
                };
            }
            TableEvent::Released { .. }
            | TableEvent::Visible(_)
            | TableEvent::DragStarted(_)
            | TableEvent::Activated { .. } => {}
        }
    }
}

/// Resumo da amostra atual (contagens e tráfego), reaproveitado enquanto a amostra não muda.
fn current_summary(st: &mut State, conns: &Arc<[Connection]>, owners: &Owners, rates: Option<&Rates>) -> Arc<Summary> {
    if let Some(cache) = st.summary.as_ref().filter(|c| c.is_for(conns, owners, rates)) {
        return Arc::clone(&cache.value);
    }
    let value = Arc::new(Summary::of(conns, owners, rates));
    st.summary = Some(SummaryCache {
        conns: Arc::clone(conns),
        owners: Arc::clone(owners),
        rates: rates.cloned(),
        value: Arc::clone(&value),
    });
    value
}

/// Rodapé da aba: lê só o resumo já calculado pela aba (sem coleta nova).
pub(super) fn footer_facts(ctx: &egui::Context) -> FooterFacts {
    let Some(shared) = ctx.data(|d| d.get_temp::<Shared>(Id::unique(STATE_ID))) else {
        return FooterFacts::default();
    };
    let st = lock(&shared);
    st.summary.as_ref().map(|c| header::footer(&c.value)).unwrap_or_default()
}

/// Estado compartilhado da aba, guardado na memória do contexto (uma instância por janela).
fn shared(ctx: &egui::Context) -> Shared {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Shared>(Id::unique(STATE_ID))
            .clone()
    })
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Marca que a aba foi desenhada e inicia a thread, se ela não estiver rodando.
fn ensure_sampling(ctx: &egui::Context, shared: &Shared, st: &mut State) {
    st.feed.seen = Some(Instant::now());
    if st.feed.running {
        return;
    }
    st.feed.running = true;
    let (ctx, shared) = (ctx.clone(), Arc::clone(shared));
    thread::spawn(move || sample_loop(&ctx, &shared));
}

fn sample_loop(ctx: &egui::Context, shared: &Shared) {
    let mut conns = ConnectionsCollector;
    let mut procs = ProcessCollector::default();
    let mut images = Images::new();
    loop {
        let sample = conns.sample();
        let busy: HashSet<u32> = sample.iter().flatten().map(|c| c.pid).collect();
        let owners = procs
            .sample()
            .ok()
            .map(|list| owners_of(&list, &busy, &mut images));
        {
            let mut st = lock(shared);
            if st.feed.seen.is_none_or(|seen| seen.elapsed() > IDLE_AFTER) {
                st.feed.running = false;
                return;
            }
            match sample {
                Ok(found) => {
                    st.feed.conns = Some(found.into());
                    st.feed.error = None;
                }
                Err(error) => st.feed.error = Some(action_error(error)),
            }
            if let Some(owners) = owners {
                st.feed.owners = Arc::new(owners);
            }
        }
        ctx.request_repaint();
        thread::sleep(SAMPLE_EVERY);
    }
}

/// Dono de cada PID. O executável só é consultado para processos com conexão (`busy`); os
/// caminhos já vistos ficam em `images` enquanto o processo estiver vivo.
fn owners_of(list: &[Process], busy: &HashSet<u32>, images: &mut Images) -> HashMap<u32, Owner> {
    let alive: HashSet<ProcessKey> = list.iter().map(|p| p.key).collect();
    images.retain(|key, _| alive.contains(key));
    list.iter()
        .map(|p| {
            let image = busy
                .contains(&p.key.pid)
                .then(|| {
                    images
                        .entry(p.key)
                        .or_insert_with(|| facts(p.key).ok().and_then(|f| f.image_path))
                        .clone()
                })
                .flatten();
            (
                p.key.pid,
                Owner {
                    key: p.key,
                    name: Arc::clone(&p.name),
                    image,
                },
            )
        })
        .collect()
}
