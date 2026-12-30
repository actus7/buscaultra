//! Estado e laço principal da interface.

mod act;
mod approvals;
mod dialogs;
mod dragdrop;
mod export;
mod filelock;
mod filters;
mod force_delete;
mod history;
mod keys;
pub(crate) mod layout;
mod menu;
mod performance;
mod preview;
mod processes;
mod connections;
mod services;
mod startup;
mod scope;
mod settings;
mod settings_system;
mod search_flow;
mod settings_system_taskmgr;
mod space;
mod status;
mod tabs;
mod toolbar;

use std::sync::mpsc::{channel, Receiver, Sender};
use std::rc::Rc;
use std::time::{Duration, Instant};

use buscaultra_core::protocol::{SearchParams, SearchResponse, StatusResponse};
use buscaultra_sys::history::open_default as open_history;
use buscaultra_sys::rules;
use buscaultra_sys::sampler::{self, SamplerHandle};
use eframe::egui::{self, Align, RichText};

use crate::actions::Outcome;
use crate::content::to_content_query;
use crate::icons::Icons;
use crate::list::ListEvent;
use crate::table::TableState;
use crate::prefs::{Prefs, Tab};
use crate::results::{Results, PAGE};
use crate::service::{Job, Reply, Worker, UNAVAILABLE};
use crate::system::{SysEvent, System};
use crate::{shell, theme, widgets};
use buscaultra_view::format;
use filters::filter_query;
use layout::empty_view;
use tabs::has_search_box;

/// Intervalo mínimo entre atualizações automáticas (multiplicado pelo tempo da busca).
const REFRESH_MIN: Duration = Duration::from_millis(5000);
const SEARCH_BOX_H: f32 = 36.0;
/// Abaixo desta largura, a dica da busca não mostra o exemplo.
const EXAMPLE_HINT_W: f32 = 820.0;
/// Espera entre teclas antes de buscar no modo Conteúdo.
// ponytail: o serviço não cancela busca de conteúdo em andamento, então cada
// tecla viraria leitura de disco na fila; flag de cancelamento em
// `content_as_client` se buscas longas em pastas grandes incomodarem.
const CONTENT_DEBOUNCE: Duration = Duration::from_millis(300);
/// `search_index_changed`: repete sozinho depois disso, até `INDEX_RETRIES` vezes.
const INDEX_RETRY: Duration = Duration::from_millis(400);
const INDEX_RETRIES: u8 = 3;

/// O que mostrar quando a lista está vazia.
enum Empty {
    Normal,
    ServiceDown,
    Hint(String, String),
}

pub struct App {
    ctx: egui::Context,
    prefs: Prefs,
    system: System,
    worker: Worker,
    results: Results,
    list: TableState,
    query: String,
    search_id: egui::Id,
    focus_search: bool,
    /// Filtros da barra (prefixo do tipo, data, tamanho); entram em `filter_query`.
    chip: String,
    date_filter: String,
    size_filter: String,
    /// Filtros das abas Conexões, Serviços e Inicialização (Processos guarda o seu em `processes`).
    connections_filter: String,
    services_filter: String,
    startup_filter: String,
    /// Diálogo "Quem está usando" (aberto pela Busca, pela linha de comando ou pelo ⋯).
    filelock: filelock::FileLock,
    force: force_delete::ForceDelete,
    approvals: approvals::Approvals,
    icons: Icons,
    outcomes_tx: Sender<Outcome>,
    outcomes: Receiver<Outcome>,
    toasts: Vec<dialogs::Toast>,
    dialog: Option<dialogs::Dialog>,
    /// Atualizar a busca neste instante (depois de excluir/renomear).
    refresh_at: Option<Instant>,
    /// Busca adiada (digitação no modo Conteúdo).
    search_at: Option<Instant>,
    index_retries: u8,
    preview: preview::Preview,
    space: space::SpaceView,
    open_help: bool,
    /// Janela estreita: painel de detalhes aberto em tela cheia (não é salvo em prefs).
    compact_preview: bool,
    settings: Option<settings::Settings>,
    logo: egui::TextureHandle,
    /// Busca atual (respostas de buscas antigas são descartadas).
    seq: u64,
    searching: bool,
    status: Option<StatusResponse>,
    last_generation: u64,
    last_elapsed_ms: f64,
    last_refresh: Instant,
    count_text: String,
    time_text: String,
    search_error: Option<String>,
    empty: Empty,
    visible: bool,
    quitting: bool,
    /// Aberto como administrador só para as Configurações (`--elevated`).
    admin_mode: bool,
    hwnd: isize,
    /// Tema da moldura do DWM já aplicado (reaplica ao trocar).
    chrome_dark: Option<bool>,
    focused: bool,
    perf: crate::perf::Perf,
    /// Estado da aba Desempenho: histórico e dispositivo selecionado.
    desempenho: performance::PerfState,
    /// Amostragem de CPU e memória (aba Desempenho).
    sampler: Rc<SamplerHandle>,
    /// Estado da aba Processos (TIME UI). Só o arquiteto edita este campo.
    processes: processes::ProcessesState,
    history: history::HistoryState,
    /// Rede por processo (coluna Rede): medição em segundo plano, ligada à aba Processos.
    net: processes::net_data::NetFeed,
    /// Sensores (aba Desempenho): consulta em segundo plano enquanto a aba está aberta.
    sensors: performance::SensorFeed,
    updater: crate::update::Updater,
    /// Última versão anunciada e último erro mostrado (avisos uma vez só).
    update_seen: Option<String>,
    update_error_seen: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, icon: &egui::IconData, mut prefs: Prefs, start: crate::Start) -> Result<Self, String> {
        let ctx = &cc.egui_ctx;
        if let Some(tab) = start.tab {
            prefs.tab = tab;
        }
        theme::install_fonts(ctx);
        theme::load_accent();
        theme::apply(ctx, prefs.theme);
        // Gravador do histórico: vive com o app aberto, inclusive na bandeja.
        let recorder = prefs.history_enabled.then(|| open_history(prefs.history_retention())).flatten();
        let sampler = Rc::new({
            let repaint = ctx.clone();
            let sampler = sampler::spawn_with_recorder(move || repaint.request_repaint(), recorder);
            sampler.set_rules(rules::load().into());
            sampler
        });
        let mut system = System::new(ctx, icon, Rc::clone(&sampler))?;
        if let Err(e) = system.set_hotkey(&prefs.hotkey) {
            eprintln!("atalho global: {e}");
        }
        if let Err(e) = system.set_task_hotkey(&prefs.task_hotkey) {
            eprintln!("atalho de tarefas: {e}");
        }
        start.listener.spawn(system.sender.clone(), ctx.clone());
        let (outcomes_tx, outcomes) = channel();
        let updater = crate::update::Updater::spawn(ctx.clone(), prefs.auto_update);
        let mut app = Self {
            ctx: ctx.clone(),
            prefs,
            system,
            worker: Worker::spawn(ctx.clone()),
            results: Results::default(),
            list: TableState::default(),
            query: String::new(),
            search_id: egui::Id::unique("busca"),
            focus_search: true,
            chip: String::new(),
            date_filter: String::new(),
            size_filter: String::new(),
            connections_filter: String::new(),
            services_filter: String::new(),
            startup_filter: String::new(),
            filelock: filelock::FileLock::default(),
            force: force_delete::ForceDelete::default(),
            approvals: approvals::Approvals::default(),
            icons: Icons::new(ctx),
            outcomes_tx,
            outcomes,
            toasts: Vec::new(),
            dialog: None,
            refresh_at: None,
            search_at: None,
            index_retries: 0,
            preview: preview::Preview::new(ctx),
            space: space::SpaceView::default(),
            open_help: false,
            compact_preview: false,
            settings: None,
            logo: ctx.load_texture(
                "logo",
                egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba),
                egui::TextureOptions::LINEAR,
            ),
            seq: 0,
            searching: false,
            status: None,
            last_generation: 0,
            last_elapsed_ms: 0.0,
            last_refresh: Instant::now(),
            count_text: String::new(),
            time_text: String::new(),
            search_error: None,
            empty: Empty::Normal,
            visible: !start.hidden,
            quitting: false,
            admin_mode: start.settings_tab.is_some(),
            hwnd: shell::window_hwnd(cc),
            chrome_dark: None,
            focused: true,
            perf: crate::perf::Perf::new(),
            desempenho: performance::PerfState::new(performance::initial_device()),
            sampler,
            processes: processes::ProcessesState::default(),
            history: history::HistoryState::new(),
            net: processes::net_data::NetFeed::new(ctx.clone()),
            sensors: performance::SensorFeed::spawn(ctx.clone()),
            updater,
            update_seen: None,
            update_error_seen: None,
        };
        app.worker.set_status_visible(app.visible);
        app.worker.request_status();
        if let Some(tab) = start.settings_tab.or(start.settings_open) {
            app.open_settings_at(tab);
        }
        if start.hidden {
            // ponytail: o eframe sempre mostra a janela após o 1º quadro (pode piscar
            // por um instante); esconder aqui é o que ele permite.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        match start.launch {
            Some(crate::instance::Launch::Folder(f)) => {
                app.show_search_tab();
                app.set_scope(Some(&f));
            }
            Some(crate::instance::Launch::Search(q)) => {
                app.show_search_tab();
                app.query = q;
                app.search(false);
            }
            Some(crate::instance::Launch::Approvals) => {
                app.search(false);
                app.open_approvals(app.prefs.close_to_tray);
            }
            None => app.search(false),
        }
        if let Some(path) = start.who {
            app.filelock.open(ctx, path);
        }
        if app.space_mode() {
            app.enter_space();
        }
        Ok(app)
    }

    // ------------------------------------------------------------ busca
    fn show(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.worker.set_status_visible(true);
        self.focus_search = true;
        self.worker.request_status();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.visible = false;
        self.worker.set_status_visible(false);
        self.save_prefs();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn save_prefs(&self) {
        if let Err(e) = self.prefs.save() {
            eprintln!("preferências: {e}");
        }
    }

    fn remember_geometry(&mut self, ctx: &egui::Context) {
        let geometry = ctx.input(|i| {
            let v = i.viewport();
            if v.minimized == Some(true) || v.maximized == Some(true) {
                return None;
            }
            Some([v.outer_rect?.min.x, v.outer_rect?.min.y, v.inner_rect?.width(), v.inner_rect?.height()])
        });
        if geometry.is_some() {
            self.prefs.window = geometry;
        }
    }

    fn handle_list_events(&mut self, events: Vec<ListEvent>, frame: &eframe::Frame) {
        for ev in events {
            match ev {
                ListEvent::SortChanged => {
                    self.save_prefs();
                    self.search(false);
                }
                ListEvent::Visible(range) => {
                    let results = &self.results;
                    self.icons.request(range.clone().filter_map(|i| results.row(i)));
                    for (page, params) in self.results.request_pages(range) {
                        self.worker.send(Job::Page { epoch: self.results.epoch, page, params });
                    }
                }
                ListEvent::Open { index, reveal } => {
                    self.run_action(crate::actions::Action::Open { reveal }, vec![index]);
                }
                ListEvent::DragOut => self.drag_out(frame),
                ListEvent::SelectionChanged => {}
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_update(ctx);
        while let Ok(ev) = self.system.events.try_recv() {
            match ev {
                SysEvent::Toggle => {
                    // `viewport().focused` fica desatualizado com a janela oculta.
                    if self.visible && shell::is_foreground(self.hwnd) { self.hide(ctx) } else { self.show(ctx) }
                }
                SysEvent::ToggleTasks => {
                    if self.visible && shell::is_foreground(self.hwnd) {
                        self.hide(ctx)
                    } else {
                        self.prefs.tab = Tab::Processos;
                        self.show(ctx)
                    }
                }
                SysEvent::Show => self.show(ctx),
                SysEvent::OpenSettings => {
                    self.show(ctx);
                    if self.settings.is_none() {
                        self.open_settings();
                    }
                }
                SysEvent::SetQuery(q) => {
                    self.show_search_tab();
                    self.query = q;
                    self.search(false);
                    self.show(ctx);
                }
                SysEvent::SetScope(f) => {
                    self.show_search_tab();
                    self.set_scope(Some(&f));
                    self.show(ctx);
                }
                SysEvent::Approvals => {
                    self.open_approvals(!self.visible);
                    self.show(ctx);
                }
                SysEvent::Quit => self.quit(ctx),
            }
        }
        while let Ok(reply) = self.worker.replies.try_recv() {
            match reply {
                Reply::Search { seq, keep, params, result } => self.on_search(seq, keep, params, result),
                Reply::Page { epoch, page, result } => {
                    if let Err(e) = self.results.page_arrived(epoch, page, result) {
                        if e == "search_snapshot_expired" {
                            self.search(true);
                        } else {
                            self.count_text = e;
                        }
                    }
                }
                Reply::Status(result) => self.on_status(result),
                Reply::Space { seq, result } => self.on_space(seq, result),
            }
        }
        while let Ok(outcome) = self.outcomes.try_recv() {
            self.on_outcome(outcome);
        }
        self.icons.receive(ctx);
        self.apply_refresh(ctx);
        self.apply_debounce(ctx);
        // O usuário pode ter trocado a cor de destaque do Windows enquanto a janela estava atrás.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if focused && !self.focused {
            theme::load_accent();
            theme::apply(ctx, self.prefs.theme);
        }
        self.focused = focused;
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.prefs.close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide(ctx);
            } else {
                self.quitting = true;
            }
        }
        if let Some(name) = self.filelock.show(ctx) {
            self.processes.focus_name = Some(name);
            self.set_tab(Tab::Processos);
        }
        self.show_force(ctx);
        self.show_approvals(ctx);
        self.sync_sampler(ctx);
        self.sync_sensors();
        self.system.apply_shell(ctx, &self.prefs);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let started = self.perf.start();
        self.draw(ui, frame);
        self.perf.end(started);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_prefs();
    }
}
