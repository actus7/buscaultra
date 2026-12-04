//! Estado e laço principal da interface.

mod act;
mod dialogs;
mod dragdrop;
mod export;
mod filelock;
mod filters;
mod history;
mod keys;
mod layout;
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
mod settings_system_taskmgr;
mod space;
mod status;
mod tabs;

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
const REFRESH_MIN: Duration = Duration::from_millis(1500);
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

    fn params(&self) -> SearchParams {
        let mut options = self.prefs.options.clone();
        let query = if self.prefs.search_content {
            // No modo conteúdo só "Aa" vale: as outras opções se referem ao nome.
            options.whole_word = false;
            options.match_path = false;
            options.regex = false;
            to_content_query(&self.query).query
        } else {
            self.query.clone()
        };
        SearchParams {
            query,
            filter_query: filter_query(self.prefs.scope.as_deref(), &[&self.chip, &self.date_filter, &self.size_filter]),
            options,
            sort: self.prefs.sort,
            descending: self.prefs.descending,
            offset: 0,
            count: PAGE,
            snapshot: None,
            cancel_key: None,
        }
    }

    /// Conteúdo sem pasta nem filtro com o índice incompleto: o serviço pula o
    /// que ainda não foi indexado, então os resultados saem parciais.
    fn content_partial(&self) -> bool {
        let ready = self.status.as_ref().and_then(|s| s.content.as_ref()).is_none_or(|c| c.ready);
        let filtered = self.prefs.scope.is_some()
            || !self.chip.is_empty()
            || !self.date_filter.is_empty()
            || !self.size_filter.is_empty()
            || to_content_query(&self.query).has_filter;
        self.prefs.search_content && !ready && !filtered
    }

    /// Digitação: no modo Conteúdo espera uma pausa; por nome busca na hora.
    fn search_typed(&mut self) {
        if self.prefs.search_content {
            self.search_at = Some(Instant::now() + CONTENT_DEBOUNCE);
            self.ctx.request_repaint_after(CONTENT_DEBOUNCE);
        } else {
            self.search(false);
        }
    }

    fn apply_debounce(&mut self, ctx: &egui::Context) {
        let Some(at) = self.search_at else { return };
        let now = Instant::now();
        if now >= at {
            self.search(false);
        } else {
            ctx.request_repaint_after(at - now);
        }
    }

    /// `keep` = atualização (mesma busca, preserva seleção e rolagem).
    fn search(&mut self, keep: bool) {
        self.search_at = None;
        // No modo Espaço o texto só destaca itens no mapa; F5 e mudanças atualizam o mapa.
        if self.space_mode() {
            if keep {
                self.space_refresh();
            }
            return;
        }
        if !keep {
            self.seq += 1;
            self.search_error = None;
            self.index_retries = 0;
            self.list.reset();
        }
        if self.prefs.search_content && to_content_query(&self.query).query.is_empty() {
            self.empty = Empty::Hint(
                "Buscar dentro dos arquivos".into(),
                "Digite o texto que os arquivos devem conter. Funciona com arquivos de texto, como código, TXT, Markdown, JSON, CSV e logs. Para ir mais rápido, escolha uma pasta em \"Em:\".".into(),
            );
            self.count_text = "—".into();
            self.time_text.clear();
            self.searching = false;
            self.results.set(self.params(), None, false);
            return;
        }
        if self.prefs.search_content && !keep {
            self.empty = Empty::Hint(
                "Buscando dentro dos arquivos…".into(),
                "Lendo o conteúdo dos arquivos que passam pelos filtros. Pode levar alguns segundos.".into(),
            );
            self.count_text = "Buscando dentro dos arquivos…".into();
            self.time_text.clear();
            self.results.set(self.params(), None, false);
        }
        self.searching = true;
        self.worker.send(Job::Search { seq: self.seq, keep, params: self.params() });
    }

    fn on_search(&mut self, seq: u64, keep: bool, params: SearchParams, result: Result<SearchResponse, String>) {
        if seq != self.seq {
            return;
        }
        self.searching = false;
        match result {
            Ok(res) => {
                self.last_generation = res.generation;
                self.last_elapsed_ms = res.elapsed_ms;
                self.last_refresh = Instant::now();
                self.count_text = format!("{} {}", format::count(res.total), if res.total == 1 { "objeto" } else { "objetos" });
                self.time_text = if res.elapsed_ms < 1.0 { "<1 ms".into() } else { format!("{} ms", res.elapsed_ms.round()) };
                self.search_error = None;
                self.index_retries = 0;
                self.empty = Empty::Normal;
                self.results.set(params, Some(res), keep);
                if !keep {
                    let query = self.query.clone();
                    self.prefs.push_history(&query);
                }
            }
            // Substituída por uma busca mais nova, que já está a caminho.
            Err(e) if e == crate::service::SEARCH_CANCELLED => {}
            Err(e) if e == UNAVAILABLE => {
                self.empty = Empty::ServiceDown;
                self.results.set(params, None, false);
            }
            Err(e) if e == "search_index_changed" && self.index_retries < INDEX_RETRIES => {
                // O índice mudou no meio da busca (indexação em paralelo): tenta de novo.
                self.index_retries += 1;
                self.searching = true;
                self.refresh_at = Some(Instant::now() + INDEX_RETRY);
                self.ctx.request_repaint_after(INDEX_RETRY);
            }
            Err(e) if e == "search_index_changed" => {
                let msg = "O índice mudou durante a busca. Tente novamente.";
                self.empty = Empty::Hint("Índice em atualização".into(), msg.into());
                self.count_text = msg.into();
                self.time_text.clear();
                self.results.set(params, None, false);
            }
            Err(e) => {
                self.empty = Empty::Hint("Consulta inválida".into(), e.clone());
                self.count_text = e.clone();
                self.time_text.clear();
                self.search_error = Some(e);
                self.results.set(params, None, false);
            }
        }
    }

    fn on_status(&mut self, result: Result<StatusResponse, String>) {
        match result {
            Ok(s) => {
                let was_down = matches!(self.empty, Empty::ServiceDown);
                let min_gap = REFRESH_MIN.max(Duration::from_secs_f64(self.last_elapsed_ms * 6.0 / 1000.0));
                let changed = s.generation != self.last_generation;
                let generation = s.generation;
                self.status = Some(s);
                self.space_live(generation);
                if was_down {
                    self.search(false);
                } else if changed
                    && self.visible
                    && self.prefs.tab == Tab::Busca
                    && !self.searching
                    && !self.prefs.search_content
                    && self.dialog.is_none()
                    && self.last_refresh.elapsed() > min_gap
                {
                    self.search(true);
                }
            }
            Err(e) if e == UNAVAILABLE => {
                self.status = None;
                if !matches!(self.empty, Empty::ServiceDown) {
                    self.empty = Empty::ServiceDown;
                    self.results.set(self.params(), None, false);
                }
            }
            Err(_) => {}
        }
    }

    fn install_service(&mut self) {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .map(|exe| exe.with_file_name(buscaultra_sys::actions::SERVICE_IMAGE))
            .and_then(|svc| {
                if svc.exists() {
                    shell::run_elevated(&svc.to_string_lossy(), "install")
                } else {
                    Err("buscaultra-service.exe não encontrado ao lado do aplicativo".into())
                }
            });
        if let Err(e) = result {
            self.count_text = e;
        }
        self.worker.request_status();
    }

    // ------------------------------------------------------------ janela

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

    // ------------------------------------------------------------ desenho

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        self.tab_bar(ui);
        ui.add_space(6.0);
        // Da direita para a esquerda: ferramentas, modo e, com o resto, a busca.
        let size = egui::vec2(ui.available_width(), SEARCH_BOX_H);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(Align::Center), |ui| {
            self.tools(ui);
            ui.add_space(4.0);
            let tab = self.prefs.tab;
            if !has_search_box(tab) {
                self.tab_filter_box(ui, tab);
                return;
            }
            if tab == Tab::Busca {
                self.mode_switch(ui, SEARCH_BOX_H);
            }
            ui.add_space(4.0);
            ui.allocate_ui(egui::vec2(ui.available_width(), SEARCH_BOX_H), |ui| self.search_box(ui));
        });
    }

    fn tool_button(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
        let btn = egui::Button::new(RichText::new(glyph).font(theme::icon_font(15.0)))
            .min_size(egui::vec2(32.0, SEARCH_BOX_H))
            .frame(false);
        ui.add(btn).on_hover_text(tip)
    }

    /// Avisa uma vez de cada versão nova e de cada erro; fecha para o instalador.
    fn poll_update(&mut self, ctx: &egui::Context) {
        use crate::update::Phase;
        let st = self.updater.status();
        if let Some(r) = st.available.as_ref().filter(|r| self.update_seen.as_ref() != Some(&r.version)) {
            self.update_seen = Some(r.version.clone());
            self.toast(format!("BuscaUltra {} disponível. Clique em Atualizar.", r.version));
        }
        if let Some(e) = st.error.filter(|e| self.update_error_seen.as_ref() != Some(e)) {
            self.update_error_seen = Some(e.clone());
            self.toast_error(e);
        }
        if st.phase == Phase::Installing && !self.quitting {
            self.save_prefs();
            self.quit(ctx);
        }
    }

    /// Botão Atualizar, pulsando, enquanto há versão nova.
    fn update_button(&mut self, ui: &mut egui::Ui) {
        use crate::update::Phase;
        const PULSE_HZ: f64 = 0.8;
        const FRAME_MS: u64 = 40;
        let st = self.updater.status();
        let Some(release) = &st.available else { return };
        let p = theme::palette(ui.ctx());
        let busy = matches!(st.phase, Phase::Downloading | Phase::Installing);
        let label = if busy { "Atualizando…" } else { "Atualizar" };
        let button = egui::Button::new(RichText::new(label).color(p.on_accent).strong())
            .fill(p.accent)
            .corner_radius(14)
            .min_size(egui::vec2(0.0, 30.0));
        let resp = ui.add_enabled(!busy, button).on_hover_text(format!("Instalar a versão {} agora", release.version));
        if busy {
            ui.add(egui::Spinner::new());
        } else {
            // Brilho que respira em volta do botão.
            let t = ((ui.input(|i| i.time) * PULSE_HZ * std::f64::consts::TAU).sin() * 0.5 + 0.5) as f32;
            let glow = p.accent.gamma_multiply(0.15 + 0.45 * (1.0 - t));
            ui.painter().rect_stroke(resp.rect.expand(1.5 + 3.0 * t), 14.0 + 3.0 * t, egui::Stroke::new(2.0, glow), egui::StrokeKind::Outside);
            ui.ctx().request_repaint_after(Duration::from_millis(FRAME_MS));
        }
        if resp.clicked() {
            self.updater.install();
        }
        ui.add_space(6.0);
    }

    /// Em ordem inversa (o layout é da direita para a esquerda): ⋯ fica na ponta.
    fn tools(&mut self, ui: &mut egui::Ui) {
        let more = Self::tool_button(ui, theme::icon::MORE, "Mais");
        let mut pick = None;
        let mut who_file = false;
        egui::Popup::menu(&more).width(240.0).show(|ui| {
            if widgets::menu_item(ui, "Exportar resultados…", "Ctrl+E") {
                pick = Some(false);
            }
            if widgets::menu_item(ui, "Configurações", "Ctrl+,") {
                pick = Some(true);
            }
            if widgets::menu_item(ui, "Quem está usando um arquivo…", "") {
                who_file = true;
            }
        });
        if who_file {
            egui::Popup::close_all(ui.ctx());
            self.pick_file_for_who(ui.ctx());
        }
        if let Some(settings) = pick {
            egui::Popup::close_all(ui.ctx());
            if settings { self.open_settings() } else { self.export() }
        }
        if Self::tool_button(ui, theme::icon::PREVIEW, "Painel de detalhes (Alt+P)").clicked() {
            self.toggle_preview();
        }
        self.help_button(ui);
        let fav = Self::tool_button(ui, theme::icon::STAR, "Favoritos e recentes");
        let mut fav_choice = None;
        egui::Popup::menu(&fav).show(|ui| fav_choice = menu::favorites_menu(ui, self));
        if let Some(c) = fav_choice {
            egui::Popup::close_all(ui.ctx());
            self.apply_favorite_choice(c);
        }
        self.update_button(ui);
    }

    fn toggle_preview(&mut self) {
        self.prefs.show_preview = !self.prefs.show_preview;
        self.save_prefs();
    }

    fn search_box(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let border = if self.search_error.is_some() { p.danger } else { p.line };
        egui::Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, border))
            .corner_radius(10)
            .inner_margin(egui::Margin { left: 12, right: 4, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.set_height(SEARCH_BOX_H);
                // Explícito: o pai é da direita para a esquerda e `horizontal` herdaria isso.
                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(theme::icon::SEARCH).font(theme::icon_font(15.0)).color(p.text3));
                    // Estreita: a dica perde o exemplo (que sairia cortado).
                    let example = ui.available_width() >= EXAMPLE_HINT_W;
                    let hint = match (self.prefs.search_content, example) {
                        (true, true) => "Texto dentro dos arquivos…   ex.: senha ext:txt   ou   TODO C:\\projetos",
                        (true, false) => "Texto dentro dos arquivos…",
                        (false, true) => "Buscar arquivos e pastas…   ex.: relatorio *.pdf dm:hoje",
                        (false, false) => "Buscar arquivos e pastas…",
                    };
                    // Da direita para a esquerda: botões e "limpar" primeiro; o texto fica com o resto.
                    let resp = ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        self.options_button(ui);
                        if !self.query.is_empty() {
                            let clear = egui::Button::new(RichText::new(theme::icon::CLEAR).font(theme::icon_font(11.0))).frame(false);
                            if ui.add(clear).on_hover_text("Limpar (Esc)").clicked() {
                                self.query.clear();
                                self.focus_search = true;
                                self.search(false);
                            }
                        }
                        let edit = egui::TextEdit::singleline(&mut self.query)
                            .id(self.search_id)
                            .hint_text(hint)
                            .frame(egui::Frame::NONE)
                            .font(egui::FontId::proportional(15.0))
                            .desired_width(ui.available_width());
                        ui.add(edit)
                    }).inner;
                    if let Some(e) = &self.search_error {
                        resp.clone().on_hover_text(e);
                    }
                    if self.focus_search {
                        resp.request_focus();
                        self.focus_search = false;
                    }
                    if resp.changed() {
                        self.search_typed();
                    }
                });
            });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        if matches!(self.empty, Empty::Normal) && self.searching {
            return;
        }
        let content = self.prefs.search_content;
        let pick = "Escolher pasta…";
        let (glyph, title, text, button) = match &self.empty {
            Empty::ServiceDown => (
                theme::icon::BOLT,
                "O serviço de indexação não está rodando".to_string(),
                "O BuscaUltra usa um serviço do Windows para ler a MFT e manter o índice em tempo real.\nEle precisa de permissão de administrador uma única vez.".to_string(),
                Some("Instalar serviço"),
            ),
            Empty::Hint(title, text) => {
                let button = (content && self.prefs.scope.is_none()).then_some(pick);
                (if content { theme::icon::DOC } else { theme::icon::SEARCH }, title.clone(), text.clone(), button)
            }
            Empty::Normal => (
                theme::icon::SEARCH,
                "Nada encontrado".to_string(),
                if self.content_partial() {
                    "O índice de conteúdo ainda não terminou. Escolha uma pasta para buscar em tudo agora.".to_string()
                } else {
                    "Tente menos palavras, remova filtros ou use curingas como *.pdf. Pressione F1 para ver a sintaxe.".to_string()
                },
                self.content_partial().then_some(pick),
            ),
        };
        let clicked = empty_view(ui, glyph, &title, &text, button);
        match (clicked, &self.empty) {
            (true, Empty::ServiceDown) => self.install_service(),
            (true, _) => self.pick_scope_folder(),
            _ => {}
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
        self.filelock.show(ctx);
        self.sync_sampler(ctx);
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
