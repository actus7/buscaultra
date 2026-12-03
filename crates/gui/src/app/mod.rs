//! Estado e laço principal da interface.

mod act;
mod dialogs;
mod filters;
mod keys;
mod menu;
mod preview;
mod settings;

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use buscaultra_core::protocol::{SearchParams, SearchResponse, StatusResponse, VolumeState};
use eframe::egui::{self, Align, Layout, RichText};

use crate::actions::Outcome;
use crate::content::to_content_query;
use crate::icons::Icons;
use crate::list::{self, ListEvent, ListInput, ListState};
use crate::prefs::Prefs;
use crate::results::{Results, PAGE};
use crate::service::{Job, Reply, Worker, UNAVAILABLE};
use crate::system::{SysEvent, System};
use crate::{format, shell, theme};

const STATUS_EVERY: Duration = Duration::from_millis(1500);
/// Intervalo mínimo entre atualizações automáticas (multiplicado pelo tempo da busca).
const REFRESH_MIN: Duration = Duration::from_millis(1500);
const SEARCH_BOX_H: f32 = 36.0;
/// Abaixo desta largura (caixa de busca), o botão "Conteúdo" mostra só o ícone.
const COMPACT_SEARCH_W: f32 = 520.0;
/// Abaixo desta largura, a dica da busca não mostra o exemplo.
const EXAMPLE_HINT_W: f32 = 820.0;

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
    list: ListState,
    query: String,
    search_id: egui::Id,
    focus_search: bool,
    /// Filtros da barra (prefixo do tipo, data, tamanho); entram em `filter_query`.
    chip: String,
    date_filter: String,
    size_filter: String,
    icons: Icons,
    outcomes_tx: Sender<Outcome>,
    outcomes: Receiver<Outcome>,
    toasts: Vec<dialogs::Toast>,
    dialog: Option<dialogs::Dialog>,
    /// Atualizar a busca neste instante (depois de excluir/renomear).
    refresh_at: Option<Instant>,
    preview: preview::Preview,
    open_help: bool,
    settings: Option<settings::Settings>,
    logo: egui::TextureHandle,
    /// Busca atual (respostas de buscas antigas são descartadas).
    seq: u64,
    searching: bool,
    status: Option<StatusResponse>,
    status_pending: bool,
    last_poll: Option<Instant>,
    last_generation: u64,
    last_elapsed_ms: f64,
    last_refresh: Instant,
    count_text: String,
    time_text: String,
    search_error: Option<String>,
    empty: Empty,
    visible: bool,
    quitting: bool,
    hwnd: isize,
}

fn window_hwnd(w: &impl raw_window_handle::HasWindowHandle) -> isize {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(raw_window_handle::RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

fn is_foreground(hwnd: isize) -> bool {
    // SAFETY: GetForegroundWindow não tem pré-condições.
    let fg = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    fg as isize == hwnd
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, icon: &egui::IconData, prefs: Prefs, start: crate::Start) -> Result<Self, String> {
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        theme::apply(ctx, prefs.theme);
        let mut system = System::new(ctx, icon)?;
        if let Err(e) = system.set_hotkey(&prefs.hotkey) {
            eprintln!("atalho global: {e}");
        }
        start.listener.spawn(system.sender.clone(), ctx.clone());
        let (outcomes_tx, outcomes) = channel();
        let mut app = Self {
            ctx: ctx.clone(),
            prefs,
            system,
            worker: Worker::spawn(ctx.clone()),
            results: Results::default(),
            list: ListState::default(),
            query: String::new(),
            search_id: egui::Id::unique("busca"),
            focus_search: true,
            chip: String::new(),
            date_filter: String::new(),
            size_filter: String::new(),
            icons: Icons::new(ctx),
            outcomes_tx,
            outcomes,
            toasts: Vec::new(),
            dialog: None,
            refresh_at: None,
            preview: preview::Preview::new(ctx),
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
            status_pending: false,
            last_poll: None,
            last_generation: 0,
            last_elapsed_ms: 0.0,
            last_refresh: Instant::now(),
            count_text: String::new(),
            time_text: String::new(),
            search_error: None,
            empty: Empty::Normal,
            visible: !start.hidden,
            quitting: false,
            hwnd: window_hwnd(cc),
        };
        if start.hidden {
            // ponytail: o eframe sempre mostra a janela após o 1º quadro (pode piscar
            // por um instante); esconder aqui é o que ele permite.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if let Some(q) = start.query {
            app.query = q;
        }
        app.search(false);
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
            filter_query: {
                let parts: Vec<&str> = [&self.chip, &self.date_filter, &self.size_filter]
                    .into_iter()
                    .map(String::as_str)
                    .filter(|s| !s.is_empty())
                    .collect();
                (!parts.is_empty()).then(|| parts.join(" "))
            },
            options,
            sort: self.prefs.sort,
            descending: self.prefs.descending,
            offset: 0,
            count: PAGE,
            snapshot: None,
        }
    }

    fn has_filter_bar(&self) -> bool {
        !self.chip.is_empty() || !self.date_filter.is_empty() || !self.size_filter.is_empty()
    }

    /// No modo conteúdo, sem o índice pronto, é preciso algum filtro (ler o disco todo seria lento).
    fn can_search_content(&self) -> bool {
        let q = to_content_query(&self.query);
        let ready = self.status.as_ref().and_then(|s| s.content.as_ref()).is_some_and(|c| c.ready);
        !q.query.is_empty() && (ready || q.has_filter || self.has_filter_bar())
    }

    /// `keep` = atualização (mesma busca, preserva seleção e rolagem).
    fn search(&mut self, keep: bool) {
        if !keep {
            self.seq += 1;
            self.search_error = None;
            self.list.reset();
        }
        if self.prefs.search_content && !self.can_search_content() {
            let (title, text) = if to_content_query(&self.query).query.is_empty() {
                ("Buscar dentro dos arquivos", "Digite o texto que os arquivos devem conter. Funciona com arquivos de texto, como código, TXT, Markdown, JSON, CSV e logs.")
            } else {
                ("Restrinja onde procurar", "Para buscar dentro dos arquivos, escolha um tipo (ex.: Documentos), uma data ou digite um filtro junto do texto, como ext:txt ou C:\\projetos. Quando o índice de conteúdo terminar, isso deixa de ser necessário.")
            };
            self.empty = Empty::Hint(title.into(), text.into());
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
                self.empty = Empty::Normal;
                self.results.set(params, Some(res), keep);
                if !keep {
                    let query = self.query.clone();
                    self.prefs.push_history(&query);
                }
            }
            Err(e) if e == UNAVAILABLE => {
                self.empty = Empty::ServiceDown;
                self.results.set(params, None, false);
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
        self.status_pending = false;
        match result {
            Ok(s) => {
                let was_down = matches!(self.empty, Empty::ServiceDown);
                let min_gap = REFRESH_MIN.max(Duration::from_secs_f64(self.last_elapsed_ms * 6.0 / 1000.0));
                let changed = s.generation != self.last_generation;
                self.status = Some(s);
                if was_down {
                    self.search(false);
                } else if changed
                    && self.visible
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

    fn poll_status(&mut self, ctx: &egui::Context) {
        if !self.visible {
            return;
        }
        let due = self.last_poll.is_none_or(|t| t.elapsed() >= STATUS_EVERY);
        if due && !self.status_pending {
            self.status_pending = true;
            self.last_poll = Some(Instant::now());
            self.worker.send(Job::Status);
        }
        ctx.request_repaint_after(STATUS_EVERY);
    }

    fn install_service(&mut self) {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .map(|exe| exe.with_file_name("buscaultra-service.exe"))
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
        self.last_poll = None;
    }

    // ------------------------------------------------------------ janela

    fn show(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.focus_search = true;
        self.last_poll = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.visible = false;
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
        ui.horizontal(|ui| {
            let tools_w = 5.0 * 36.0;
            ui.allocate_ui(egui::vec2(ui.available_width() - tools_w, SEARCH_BOX_H), |ui| self.search_box(ui));
            self.tools(ui);
        });
    }

    fn tool_button(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
        let btn = egui::Button::new(RichText::new(glyph).font(theme::icon_font(15.0)))
            .min_size(egui::vec2(30.0, SEARCH_BOX_H))
            .frame(false);
        ui.add(btn).on_hover_text(tip)
    }

    fn tools(&mut self, ui: &mut egui::Ui) {
        let fav = Self::tool_button(ui, theme::icon::STAR, "Favoritos e recentes");
        let mut fav_choice = None;
        egui::Popup::menu(&fav).show(|ui| fav_choice = menu::favorites_menu(ui, self));
        if let Some(c) = fav_choice {
            egui::Popup::close_all(ui.ctx());
            self.apply_favorite_choice(c);
        }
        self.help_button(ui);
        if Self::tool_button(ui, theme::icon::EXPORT, "Exportar resultados (Ctrl+E)").clicked() {
            self.export();
        }
        if Self::tool_button(ui, theme::icon::PREVIEW, "Painel de detalhes (Alt+P)").clicked() {
            self.toggle_preview();
        }
        if Self::tool_button(ui, theme::icon::SETTINGS, "Configurações (Ctrl+,)").clicked() {
            self.open_settings();
        }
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
            .inner_margin(egui::Margin::symmetric(10, 0))
            .show(ui, |ui| {
                ui.set_height(SEARCH_BOX_H);
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(theme::icon::SEARCH).font(theme::icon_font(15.0)).color(p.text3));
                    // Estreita: "Conteúdo" vira só o ícone e a dica perde o exemplo (que sairia cortado).
                    let compact = ui.available_width() < COMPACT_SEARCH_W;
                    let example = ui.available_width() >= EXAMPLE_HINT_W;
                    let hint = match (self.prefs.search_content, example) {
                        (true, true) => "Texto dentro dos arquivos…   ex.: senha ext:txt   ou   TODO C:\\projetos",
                        (true, false) => "Texto dentro dos arquivos…",
                        (false, true) => "Buscar arquivos e pastas…   ex.: relatorio *.pdf dm:hoje",
                        (false, false) => "Buscar arquivos e pastas…",
                    };
                    // Da direita para a esquerda: botões e "limpar" primeiro; o texto fica com o resto.
                    let resp = ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        // `horizontal` mantém a ordem dos botões da esquerda para a direita.
                        ui.horizontal(|ui| self.option_toggles(ui, compact));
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
                        self.search(false);
                    }
                });
            });
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.count_text).color(p.text2));
            ui.label(RichText::new(&self.time_text).color(p.text3).font(theme::data_font(11.5)));
            let n = self.results.selected.len();
            if n > 1 {
                ui.label(RichText::new(format!("· {} selecionados", format::count(n))).color(p.text3));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let Some(s) = &self.status else {
                    if matches!(self.empty, Empty::ServiceDown) {
                        ui.label(RichText::new("● serviço parado").color(p.danger));
                    }
                    return;
                };
                if let Some(c) = &s.content {
                    let (color, text) = if c.ready {
                        (p.ok, "conteúdo".to_string())
                    } else {
                        (p.warn, format!("conteúdo {}", format::count(c.pending as usize)))
                    };
                    ui.label(RichText::new(format!("● {text}")).color(color));
                }
                for v in s.volumes.iter().rev() {
                    let color = match v.state {
                        VolumeState::Ready => p.ok,
                        VolumeState::Scanning => p.warn,
                        VolumeState::Error => p.danger,
                    };
                    let name = if v.root.len() == 2 { v.root.clone() } else { v.root.rsplit('\\').next().unwrap_or(&v.root).to_string() };
                    let method = if v.method == buscaultra_core::index::Method::Mft { "MFT/USN" } else { "varredura" };
                    let mut tip = format!("{} {} · {} · {method} · {} itens", v.root, v.label, v.filesystem, format::count(v.entries));
                    if let Some(e) = &v.error {
                        tip.push_str(&format!(" · {e}"));
                    }
                    ui.label(RichText::new(format!("● {name}")).color(color)).on_hover_text(tip);
                }
            });
        });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let scanning = self.status.as_ref().is_some_and(|s| s.volumes.iter().any(|v| v.state == VolumeState::Scanning));
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            match &self.empty {
                Empty::ServiceDown => {
                    ui.label(RichText::new(theme::icon::BOLT).font(theme::icon_font(36.0)).color(p.accent));
                    ui.add_space(8.0);
                    ui.heading("O serviço de indexação não está rodando");
                    ui.add_space(4.0);
                    ui.label(RichText::new("O BuscaUltra usa um serviço do Windows para ler a MFT e manter o índice em tempo real.\nEle precisa de permissão de administrador uma única vez.").color(p.text2));
                    ui.add_space(12.0);
                    if ui.button("Instalar / iniciar serviço").clicked() {
                        self.install_service();
                    }
                }
                Empty::Hint(title, text) => {
                    ui.heading(title);
                    ui.label(RichText::new(text).color(p.text2));
                }
                Empty::Normal if self.searching => {}
                Empty::Normal if scanning => {
                    ui.heading("Indexando…");
                    ui.label(RichText::new("Os resultados aparecem assim que as unidades terminarem de ser lidas.").color(p.text2));
                }
                Empty::Normal => {
                    ui.heading("Nada encontrado");
                    ui.label(RichText::new("Tente menos palavras, remova filtros ou use curingas como *.pdf. Pressione F1 para ver a sintaxe.").color(p.text2));
                }
            }
        });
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
        while let Ok(ev) = self.system.events.try_recv() {
            match ev {
                SysEvent::Toggle => {
                    // `viewport().focused` fica desatualizado com a janela oculta.
                    if self.visible && is_foreground(self.hwnd) { self.hide(ctx) } else { self.show(ctx) }
                }
                SysEvent::Show => self.show(ctx),
                SysEvent::OpenSettings => {
                    self.show(ctx);
                    if self.settings.is_none() {
                        self.open_settings();
                    }
                }
                SysEvent::SetQuery(q) => {
                    self.query = q;
                    self.search(false);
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
            }
        }
        while let Ok(outcome) = self.outcomes.try_recv() {
            self.on_outcome(outcome);
        }
        self.icons.receive(ctx);
        self.apply_refresh(ctx);
        self.poll_status(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.prefs.close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide(ctx);
            } else {
                self.quitting = true;
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.remember_geometry(&ctx);
        self.handle_keys(&ctx);
        let p = theme::palette(&ctx);
        ui.painter().rect_filled(ui.max_rect(), 0.0, p.bg);
        egui::Panel::top("topo")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 8 }))
            .show(ui, |ui| {
                self.top_bar(ui);
                ui.add_space(6.0);
                self.filter_bar(ui);
                self.banner(ui);
            });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(p.bg2).inner_margin(egui::Margin::symmetric(12, 5)))
            .show(ui, |ui| self.status_bar(ui));
        if self.prefs.show_preview {
            self.update_preview(&ctx);
            let panel = egui::Panel::right("previa")
                .resizable(true)
                .default_size(self.prefs.preview_width)
                .size_range(preview::MIN_W..=preview::MAX_W)
                .frame(egui::Frame::new().fill(p.bg2).inner_margin(egui::Margin::symmetric(14, 0)))
                .show(ui, |ui| self.preview_panel(ui));
            self.prefs.preview_width = panel.response.rect.width().clamp(preview::MIN_W, preview::MAX_W);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show(ui, |ui| {
                if self.results.total == 0 {
                    self.empty_state(ui);
                    return;
                }
                let single = self.single_row().cloned();
                let mut choice = None;
                let icons = &self.icons;
                let icon = |r: &buscaultra_core::search::Row| icons.get(r);
                let input = ListInput { results: &mut self.results, prefs: &mut self.prefs, icon: &icon };
                let events = list::show(ui, &mut self.list, input, |ui| choice = menu::context_menu(ui, single.as_ref()));
                if let Some(c) = choice {
                    egui::Popup::close_all(ui.ctx());
                    self.apply_menu(c);
                }
                self.handle_list_events(events, frame);
            });
        self.show_dialog(&ctx);
        self.show_settings(&ctx);
        self.show_toasts(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_prefs();
    }
}
