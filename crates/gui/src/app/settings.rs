//! Janela de configurações: Geral (local), Índice e Exclusões (serviço),
//! Agentes de IA (MCP) e Sobre.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use buscaultra_core::agents::{self, AgentInfo};
use buscaultra_core::config::ServiceConfig;
use buscaultra_core::protocol::{Request, Response, VolumeState, VolumeStatus};
use eframe::egui::{self, RichText};

use super::App;
use crate::actions::Outcome;
use crate::prefs::{Density, Theme};
use crate::service::Service;
use crate::{autostart, shell, theme};
use buscaultra_view::format;

const SETTINGS_MARGIN: i8 = 14;
/// Largura reservada ao controle à direita de cada linha.
const CONTROL_W: f32 = 200.0;
/// Espera depois da última mudança antes de enviar a configuração ao serviço.
const SAVE_DELAY: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Index,
    Exclusions,
    Agents,
    System,
    About,
}

/// Posição da aba Índice em `TABS` (atalho do popover de status).
pub(super) const INDEX_TAB: usize = 1;

const TABS: [(Tab, &str); 6] = [
    (Tab::General, "Geral"),
    (Tab::Index, "Índice"),
    (Tab::Exclusions, "Exclusões"),
    (Tab::Agents, "Agentes de IA"),
    (Tab::System, "Sistema"),
    (Tab::About, "Sobre"),
];

pub(super) struct Settings {
    tab: Tab,
    /// `None` enquanto carrega; `Some(None)` = serviço indisponível.
    config: Option<Option<ServiceConfig>>,
    loading: Option<Receiver<Option<ServiceConfig>>>,
    save_at: Option<Instant>,
    autostart: bool,
    capturing_hotkey: bool,
    new_folder: String,
    new_exclude: String,
    agents: Vec<AgentInfo>,
}

fn bu_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("bu.exe");
    if exe.exists() { Ok(exe) } else { Err("bu.exe não encontrado ao lado do aplicativo".into()) }
}

/// Nome do acelerador no formato aceito pelo `global-hotkey` (ex.: `Ctrl+Alt+Space`).
fn accelerator(key: egui::Key, mods: egui::Modifiers) -> Option<String> {
    use egui::Key;
    let name = match key {
        Key::Space => "Space".to_string(),
        Key::Comma => "Comma".into(),
        Key::Period => "Period".into(),
        Key::Minus => "Minus".into(),
        Key::Slash => "Slash".into(),
        Key::Semicolon => "Semicolon".into(),
        Key::Backtick => "Backquote".into(),
        k => {
            let n = k.name();
            let ok = (n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()))
                || (n.starts_with('F') && n[1..].parse::<u8>().is_ok_and(|f| (1..=24).contains(&f)));
            if !ok {
                return None;
            }
            n.to_string()
        }
    };
    let is_fn = name.starts_with('F') && name.len() > 1;
    let parts: Vec<&str> =
        [(mods.ctrl, "Ctrl"), (mods.alt, "Alt"), (mods.shift, "Shift")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect();
    if parts.is_empty() && !is_fn {
        return None;
    }
    Some(parts.into_iter().chain(std::iter::once(name.as_str())).collect::<Vec<_>>().join("+"))
}

/// Cartão arredondado com linhas separadas por traço fino (Ajustes do iOS).
fn group<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = theme::palette(ui.ctx());
    if !title.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(title).small().color(p.text3));
    }
    let r = egui::Frame::new()
        .fill(p.surface2)
        .corner_radius(10)
        .inner_margin(egui::Margin { left: 14, right: 12, top: 10, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(10.0);
    r
}

/// Linha de cartão: título, dica opcional (desenhada por `hint`) e controle à direita.
fn row(ui: &mut egui::Ui, title: &str, hint: Option<impl FnOnce(&mut egui::Ui)>, control: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    // Traço entre linhas do mesmo cartão (não antes da primeira).
    if ui.cursor().top() > ui.min_rect().top() + 1.0 {
        let y = ui.cursor().top() - 5.0;
        ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, p.line));
    }
    // Medido fora: dentro do `vertical` a largura disponível já é zero.
    let text_w = (ui.available_width() - CONTROL_W).max(120.0);
    ui.horizontal(|ui| {
        let title = RichText::new(title).color(p.text);
        match hint {
            Some(hint) => {
                ui.vertical(|ui| {
                    ui.set_width(text_w);
                    ui.label(title);
                    hint(ui);
                });
            }
            // Direto na linha: fica centrado na altura do controle.
            None => {
                let used = ui.label(title).rect.width();
                ui.add_space((text_w - used).max(0.0));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(4.0);
}

fn field(ui: &mut egui::Ui, title: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    let hint = (!hint.is_empty()).then_some(|ui: &mut egui::Ui| {
        ui.label(RichText::new(hint).small().color(p.text3));
    });
    row(ui, title, hint, control);
}

/// Valor só de leitura à direita de uma linha.
fn value(ui: &mut egui::Ui, title: &str, text: &str) {
    let p = theme::palette(ui.ctx());
    field(ui, title, "", |ui| {
        ui.label(RichText::new(text).font(theme::data_font(12.5)).color(p.text2));
    });
}

fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    crate::widgets::switch(ui, on).changed()
}

/// Botão só com ícone, sem moldura até passar o mouse.
fn icon_button(ui: &mut egui::Ui, icon: &str, tip: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let text = RichText::new(icon).font(theme::icon_font(12.0)).color(p.text2);
    ui.add(egui::Button::new(text).frame_when_inactive(false).min_size(egui::vec2(26.0, 26.0))).on_hover_text(tip).clicked()
}

/// Lista editável dentro de um cartão (pastas extras, exclusões). Devolve se mudou.
fn editable_list(ui: &mut egui::Ui, id: &str, items: &mut Vec<String>, input: &mut String, placeholder: &str, empty: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let mut changed = false;
    if items.is_empty() {
        ui.label(RichText::new(empty).color(p.text3));
        ui.add_space(8.0);
    }
    let mut remove = None;
    for (i, it) in items.iter().enumerate() {
        row(ui, it, None::<fn(&mut egui::Ui)>, |ui| {
            if icon_button(ui, theme::icon::DELETE, "Remover") {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        items.remove(i);
        changed = true;
    }
    if !items.is_empty() {
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top() - 1.0, egui::Stroke::new(1.0, p.line));
        ui.add_space(6.0);
    }
    let (mut add, mut enter) = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            add = ui.add_enabled(!input.trim().is_empty(), egui::Button::new("Adicionar")).clicked();
            if ui.button("Procurar…").clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_folder() {
                    *input = f.display().to_string();
                }
            }
            // Fundo do cartão é surface2: a caixa usa surface para aparecer.
            let edit = egui::TextEdit::singleline(input).id_salt(id).hint_text(placeholder).background_color(p.surface).desired_width(ui.available_width());
            let resp = ui.add(edit);
            enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
    });
    ui.add_space(6.0);
    let t = input.trim().to_string();
    if (add || enter) && !t.is_empty() {
        if !items.contains(&t) {
            items.push(t);
            changed = true;
        }
        input.clear();
    }
    changed
}

/// Faixa das abas do índice para quem não é administrador. Devolve se pediu para desbloquear.
fn locked_banner(ui: &mut egui::Ui) -> bool {
    let p = theme::palette(ui.ctx());
    let mut clicked = false;
    egui::Frame::new().fill(p.accent_soft).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(theme::icon::LOCK).font(theme::icon_font(16.0)).color(p.accent));
            ui.add_space(6.0);
            let text_w = (ui.available_width() - CONTROL_W).max(120.0);
            ui.vertical(|ui| {
                ui.set_width(text_w);
                ui.label(RichText::new("Somente administradores alteram o índice").color(p.text));
                ui.label(RichText::new("Ele é compartilhado por todos os usuários deste computador.").small().color(p.text2));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = egui::Button::new(RichText::new("Desbloquear…").color(p.on_accent)).fill(p.accent).min_size(egui::vec2(0.0, 28.0));
                clicked = ui.add(button).on_hover_text("Reabre o BuscaUltra como administrador").clicked();
            });
        });
    });
    ui.add_space(12.0);
    clicked
}

/// Largura aproximada da linha de links do Sobre, para centralizá-la.
const ABOUT_LINKS_W: f32 = 290.0;

/// `THIRD_PARTY_LICENSES.html` instalado ao lado do executável.
fn third_party_licenses() -> Option<String> {
    let path = std::env::current_exe().ok()?.with_file_name("THIRD_PARTY_LICENSES.html");
    path.exists().then(|| path.to_string_lossy().into_owned())
}

/// "NTFS · tempo real · 4.430.060 itens" sob o nome da unidade.
fn volume_hint(v: Option<&VolumeStatus>) -> String {
    let Some(v) = v else { return "Fora do índice".into() };
    let method = if v.method == buscaultra_core::index::Method::Mft { "tempo real" } else { "varredura" };
    let state = match v.state {
        VolumeState::Ready => format!("{} itens", format::count(v.entries)),
        VolumeState::Scanning => "indexando…".into(),
        VolumeState::Error => format!("erro: {}", v.error.clone().unwrap_or_default()),
    };
    [v.filesystem.as_str(), method, state.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

impl App {
    /// Abre direto numa aba (índice de `TABS`), ao voltar como administrador.
    pub(super) fn open_settings_at(&mut self, tab: usize) {
        self.open_settings();
        if let (Some(s), Some((t, _))) = (self.settings.as_mut(), TABS.get(tab)) {
            s.tab = *t;
        }
    }

    pub(super) fn open_settings(&mut self) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let config = match Service::default().call(Request::GetConfig) {
                Ok(Response::Config { config }) => Some(config),
                _ => None,
            };
            let _ = tx.send(config);
        });
        self.settings = Some(Settings {
            tab: Tab::General,
            config: None,
            loading: Some(rx),
            save_at: None,
            autostart: autostart::is_enabled(),
            capturing_hotkey: false,
            new_folder: String::new(),
            new_exclude: String::new(),
            agents: agents::list(),
        });
        self.worker.request_status();
    }

    fn save_config_now(&mut self) {
        let Some(Some(Some(config))) = self.settings.as_ref().map(|s| s.config.clone()) else { return };
        let (ctx, tx) = (self.ctx.clone(), self.outcomes_tx.clone());
        std::thread::spawn(move || {
            let outcome = match Service::default().call(Request::SetConfig { config }) {
                Ok(_) => Outcome::Refresh("Configuração do índice salva".into()),
                Err(e) => Outcome::Error(e),
            };
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    pub(super) fn show_settings(&mut self, ctx: &egui::Context) {
        const CLOSE_SIZE: f32 = 28.0;
        let Some(mut s) = self.settings.take() else { return };
        if let Some(rx) = &s.loading {
            if let Ok(cfg) = rx.try_recv() {
                s.config = Some(cfg);
                s.loading = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        let p = theme::palette(ctx);
        let mut close = false;
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(SETTINGS_MARGIN);
        let modal = egui::Modal::new(egui::Id::unique("configuracoes")).frame(frame).show(ctx, |ui| {
            ui.set_width(760.0);
            ui.set_height(520.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    ui.heading("Configurações");
                    ui.add_space(10.0);
                    for (tab, label) in TABS {
                        let on = s.tab == tab;
                        let text = RichText::new(label).color(if on { p.text } else { p.text2 });
                        if ui.add(egui::Button::selectable(on, text).min_size(egui::vec2(140.0, 28.0))).clicked() {
                            s.tab = tab;
                            s.capturing_hotkey = false;
                        }
                    }
                    if self.admin_mode {
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(theme::icon::LOCK).font(theme::icon_font(11.0)).color(p.warn));
                            ui.label(RichText::new("Modo administrador").small().color(p.warn));
                        })
                        .response
                        .on_hover_text("Ao fechar as Configurações, o BuscaUltra volta ao modo normal.");
                    }
                });
                ui.separator();
                // `vertical`: senão o conteúdo herda o layout horizontal da linha.
                ui.vertical(|ui| egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 8.0);
                    match s.tab {
                        Tab::General => self.general_tab(ui, &mut s),
                        Tab::Index => self.index_tab(ui, &mut s),
                        Tab::Exclusions => self.exclusions_tab(ui, &mut s),
                        Tab::Agents => self.agents_tab(ui, &mut s),
                        Tab::System => self.system_tab(ui),
                        Tab::About => self.about_tab(ui),
                    }
                }));
            });
            // Tudo é aplicado na hora: só falta fechar (✕, Esc ou clique fora).
            let r = ui.min_rect();
            let at = egui::Rect::from_min_size(egui::pos2(r.right() - CLOSE_SIZE, r.top()), egui::vec2(CLOSE_SIZE, CLOSE_SIZE));
            let icon = RichText::new(theme::icon::CLEAR).font(theme::icon_font(11.0)).color(p.text2);
            let button = egui::Button::new(icon).frame_when_inactive(false).corner_radius(6);
            close = ui.put(at, button).on_hover_text("Fechar (Esc)").clicked();
        });
        let esc = !s.capturing_hotkey && modal.should_close();
        let due = s.save_at.is_some_and(|t| Instant::now() >= t);
        if let Some(t) = s.save_at {
            ctx.request_repaint_after(t.saturating_duration_since(Instant::now()));
        }
        if close || esc {
            let pending = s.save_at.is_some();
            self.settings = Some(s);
            if pending {
                self.save_config_now();
            }
            self.settings = None;
            self.focus_search = true;
            if self.admin_mode {
                self.leave_admin_mode(ctx);
            }
            return;
        }
        if due {
            s.save_at = None;
            self.settings = Some(s);
            self.save_config_now();
        } else {
            self.settings = Some(s);
        }
    }

    fn general_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        ui.heading("Geral");
        ui.add_space(8.0);
        let mut theme_changed = false;
        let mut changed = false;
        group(ui, "Aparência", |ui| {
        field(ui, "Tema", "", |ui| {
            egui::ComboBox::from_id_salt("tema")
                .selected_text(match self.prefs.theme {
                    Theme::System => "Igual ao Windows",
                    Theme::Dark => "Escuro",
                    Theme::Light => "Claro",
                })
                .show_ui(ui, |ui| {
                    for (t, l) in [(Theme::System, "Igual ao Windows"), (Theme::Dark, "Escuro"), (Theme::Light, "Claro")] {
                        theme_changed |= ui.selectable_value(&mut self.prefs.theme, t, l).changed();
                    }
                });
        });
        field(ui, "Densidade da lista", "", |ui| {
            egui::ComboBox::from_id_salt("densidade")
                .selected_text(match self.prefs.density {
                    Density::Compact => "Compacta",
                    Density::Normal => "Normal",
                    Density::Comfortable => "Confortável",
                })
                .show_ui(ui, |ui| {
                    for (d, l) in [(Density::Compact, "Compacta"), (Density::Normal, "Normal"), (Density::Comfortable, "Confortável")] {
                        changed |= ui.selectable_value(&mut self.prefs.density, d, l).changed();
                    }
                });
        });
        field(ui, "Coluna \"Criado\"", "Mostra a data de criação na lista", |ui| changed |= switch(ui, &mut self.prefs.show_created));
        });
        group(ui, "Comportamento", |ui| {
        self.hotkey_field(ui, s);
        field(ui, "Iniciar com o Windows", "Abre minimizado na bandeja ao entrar", |ui| {
            if switch(ui, &mut s.autostart) {
                if let Err(e) = autostart::set(s.autostart) {
                    s.autostart = !s.autostart;
                    self.toasts_error_later(e);
                }
            }
        });
        field(ui, "Fechar envia para a bandeja", "O X da janela apenas esconde o aplicativo", |ui| {
            changed |= switch(ui, &mut self.prefs.close_to_tray);
        });
        field(ui, "Esc esconde a janela", "Com a busca vazia, Esc oculta o BuscaUltra", |ui| {
            changed |= switch(ui, &mut self.prefs.esc_hides);
        });
        });
        changed |= self.monitors_group(ui);
        changed |= theme_changed;
        if theme_changed {
            theme::apply(ui.ctx(), self.prefs.theme);
        }
        if changed {
            self.save_prefs();
        }
    }

    fn monitors_group(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        group(ui, "Monitores", |ui| {
            field(ui, "CPU no ícone da bandeja", "Atualiza a cada segundo, mesmo com a janela escondida", |ui| {
                changed |= switch(ui, &mut self.prefs.tray_cpu);
            });
            field(ui, "Monitor de área de trabalho", "Janela pequena com CPU, memória, GPU e rede", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_desktop);
            });
            field(ui, "Monitor sempre no topo", "Mantém o monitor de área de trabalho acima das outras janelas", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_desktop_on_top);
            });
            field(ui, "Monitor com clique através", "Os cliques passam para a janela de baixo", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_desktop_click_through);
            });
            field(ui, "Monitor na barra de tarefas", "Texto compacto à esquerda da bandeja", |ui| {
                changed |= switch(ui, &mut self.prefs.monitor_taskbar);
            });
        });
        changed
    }

    fn toasts_error_later(&mut self, e: String) {
        let _ = self.outcomes_tx.send(Outcome::Error(e));
    }

    fn hotkey_field(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        let label = if s.capturing_hotkey {
            "Pressione a combinação…".to_string()
        } else if self.prefs.hotkey.is_empty() {
            "Nenhum".to_string()
        } else {
            self.prefs.hotkey.clone()
        };
        let mut clicked = false;
        field(ui, "Atalho global", "Mostra/oculta o BuscaUltra de qualquer lugar. Clique e pressione as teclas; Backspace remove.", |ui| {
            let text = RichText::new(label).font(theme::data_font(12.5)).color(if s.capturing_hotkey { p.accent } else { p.text });
            clicked = ui.add(egui::Button::new(text).min_size(egui::vec2(180.0, 26.0))).clicked();
        });
        if clicked {
            s.capturing_hotkey = !s.capturing_hotkey;
        }
        if !s.capturing_hotkey {
            return;
        }
        let pressed = ui.input_mut(|i| {
            let found = i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            });
            i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            found
        });
        let Some((key, mods)) = pressed else { return };
        let next = match key {
            egui::Key::Escape => {
                s.capturing_hotkey = false;
                return;
            }
            egui::Key::Backspace | egui::Key::Delete => String::new(),
            k => match accelerator(k, mods) {
                Some(a) => a,
                None => return,
            },
        };
        s.capturing_hotkey = false;
        match self.system.set_hotkey(&next) {
            Ok(()) => {
                let msg = if next.is_empty() { "Atalho removido".to_string() } else { format!("Atalho definido: {next}") };
                self.prefs.hotkey = next;
                self.save_prefs();
                self.toast(msg);
            }
            Err(e) => self.toast_error(e),
        }
    }

    fn service_missing(ui: &mut egui::Ui, s: &Settings) -> bool {
        let p = theme::palette(ui.ctx());
        match &s.config {
            None => {
                ui.add(egui::Spinner::new());
                true
            }
            Some(None) => {
                ui.label(RichText::new("O serviço de indexação não está disponível. Instale ou inicie o serviço para alterar estas opções.").color(p.text2));
                true
            }
            Some(Some(_)) => false,
        }
    }

    /// Fora das Configurações a elevação só atrapalha (arrastar e soltar entre
    /// o Explorador e uma janela elevada é bloqueado): volta ao modo normal.
    fn leave_admin_mode(&mut self, ctx: &egui::Context) {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| shell::run_unelevated(&exe.to_string_lossy(), "--takeover"));
        match result {
            Ok(()) => self.quit(ctx),
            Err(e) => {
                self.admin_mode = false;
                self.toast_error(format!("Reabra o BuscaUltra para sair do modo administrador ({e})"));
            }
        }
    }

    /// Reabre como administrador nesta aba (a instância nova fecha esta).
    fn elevate(&mut self, tab: Tab) {
        let i = TABS.iter().position(|(t, _)| *t == tab).unwrap_or(0);
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| shell::run_elevated(&exe.to_string_lossy(), &format!("--elevated {i}")));
        if result.is_err() {
            self.toast_error("Permissão de administrador não concedida".to_string());
        }
    }

    fn index_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Índice");
        ui.add_space(8.0);
        if Self::service_missing(ui, s) {
            return;
        }
        let Some(status) = self.status.clone() else {
            ui.add(egui::Spinner::new());
            return;
        };
        let manage = status.can_manage_index;
        if !manage && locked_banner(ui) {
            self.elevate(Tab::Index);
        }
        if !status.elevated {
            ui.label(RichText::new("O serviço está sem privilégio de administrador e usa varredura (mais lenta). Reinstale o serviço para usar a MFT.").color(p.warn));
            ui.add_space(8.0);
        }
        let Some(Some(cfg)) = &mut s.config else { return };
        let mut changed = false;
        let mut rescan = false;
        let mut drives: Vec<String> =
            status.volumes.iter().map(|v| v.root.clone()).filter(|r| r.len() == 2 && r.ends_with(':')).chain(cfg.excluded_drives.iter().cloned()).collect();
        drives.sort();
        drives.dedup();
        ui.add_enabled_ui(manage, |ui| {
            group(ui, "Unidades", |ui| {
                for d in drives {
                    let vol = status.volumes.iter().find(|v| v.root == d);
                    let title = match vol.map(|v| v.label.as_str()).filter(|l| !l.is_empty()) {
                        Some(label) => format!("{d}  {label}"),
                        None => d.clone(),
                    };
                    let mut on = !cfg.excluded_drives.contains(&d);
                    field(ui, &title, &volume_hint(vol), |ui| {
                        if switch(ui, &mut on) {
                            if on { cfg.excluded_drives.retain(|x| x != &d) } else { cfg.excluded_drives.push(d.clone()) }
                            changed = true;
                        }
                    });
                }
                field(ui, "Unidades removíveis", "Pendrives e HDs externos", |ui| changed |= switch(ui, &mut cfg.include_removable));
            });
        });
        if let Some(c) = &status.content {
            group(ui, "Conteúdo dos arquivos", |ui| {
                value(ui, "Arquivos indexados", &format::count(c.indexed as usize));
                if c.pending > 0 {
                    value(ui, "Na fila", &format::count(c.pending as usize));
                }
                value(ui, "Espaço em disco", &format::size(c.bytes_on_disk));
            });
        }
        ui.add_enabled_ui(manage, |ui| {
            group(ui, "Pastas extras", |ui| {
                let empty = "Nenhuma. Use para pastas de rede ou fora das unidades (ex.: \\\\nas\\fotos).";
                changed |= editable_list(ui, "pastas-extras", &mut cfg.folders, &mut s.new_folder, "\\\\servidor\\compartilhamento", empty);
            });
            group(ui, "Manutenção", |ui| {
                field(ui, "Reindexar", "Normalmente não é necessário: o índice se atualiza sozinho.", |ui| {
                    rescan = ui.button("Reindexar tudo").clicked();
                });
            });
        });
        if changed {
            s.save_at = Some(Instant::now() + SAVE_DELAY);
        }
        if rescan {
            let (ctx, tx) = (self.ctx.clone(), self.outcomes_tx.clone());
            std::thread::spawn(move || {
                let outcome = match Service::default().call(Request::Rescan) {
                    Ok(_) => Outcome::Info("Reindexação iniciada".into()),
                    Err(e) => Outcome::Error(e),
                };
                let _ = tx.send(outcome);
                ctx.request_repaint();
            });
        }
    }

    fn exclusions_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Exclusões");
        ui.add_space(8.0);
        if Self::service_missing(ui, s) {
            return;
        }
        let manage = self.status.as_ref().is_some_and(|st| st.can_manage_index);
        if !manage && locked_banner(ui) {
            self.elevate(Tab::Exclusions);
        }
        let Some(Some(cfg)) = &mut s.config else { return };
        let mut changed = false;
        ui.add_enabled_ui(manage, |ui| {
            group(ui, "Atributos", |ui| {
                field(ui, "Ocultar arquivos ocultos", "Atributo H", |ui| changed |= switch(ui, &mut cfg.exclude_hidden));
                field(ui, "Ocultar arquivos de sistema", "Atributo S", |ui| changed |= switch(ui, &mut cfg.exclude_system));
            });
            group(ui, "Pastas ignoradas", |ui| {
                ui.label(RichText::new("Tudo dentro delas some dos resultados. Aceita curingas: *\\node_modules, *\\.git, C:\\Windows\\WinSxS").small().color(p.text3));
                ui.add_space(8.0);
                changed |= editable_list(ui, "exclusoes", &mut cfg.exclude_paths, &mut s.new_exclude, "*\\node_modules", "Nenhuma pasta ignorada.");
            });
        });
        if changed {
            s.save_at = Some(Instant::now() + SAVE_DELAY);
        }
    }

    fn agents_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Agentes de IA");
        ui.add_space(4.0);
        ui.label(RichText::new("Conecta o BuscaUltra aos seus agentes de IA pelo protocolo MCP: eles acham arquivos pelo índice em milissegundos, em vez de varrer pastas. Vale para todos os projetos.").color(p.text2));
        ui.add_space(10.0);
        let (found, missing): (Vec<&AgentInfo>, Vec<&AgentInfo>) = s.agents.iter().partition(|a| a.detected || a.installed);
        let pending: Vec<String> = found.iter().filter(|a| !a.installed).map(|a| a.id.clone()).collect();
        let installed: Vec<String> = found.iter().filter(|a| a.installed).map(|a| a.id.clone()).collect();
        let mut apply: Option<(Vec<String>, bool)> = None;
        group(ui, "Neste computador", |ui| {
            if found.is_empty() {
                ui.label(RichText::new("Nenhum agente encontrado.").color(p.text3));
                ui.add_space(6.0);
            }
            for a in &found {
                let mut on = a.installed;
                let path = |ui: &mut egui::Ui| {
                    ui.add(egui::Label::new(RichText::new(&a.config_path).small().color(p.text3)).truncate());
                };
                row(ui, &a.name, Some(path), |ui| {
                    if switch(ui, &mut on) {
                        apply = Some((vec![a.id.clone()], on));
                    }
                });
            }
        });
        if pending.len() > 1 || installed.len() > 1 {
            ui.horizontal(|ui| {
                if pending.len() > 1 && ui.button(format!("Ativar em todos ({})", pending.len())).clicked() {
                    apply = Some((pending.clone(), true));
                }
                if installed.len() > 1 && ui.button("Desativar em todos").clicked() {
                    apply = Some((installed.clone(), false));
                }
            });
            ui.add_space(10.0);
        }
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(|a| a.name.as_str()).collect();
            ui.label(RichText::new(format!("Não encontrados: {}", names.join(", "))).small().color(p.text3));
            ui.add_space(10.0);
        }
        let mut copy = false;
        group(ui, "Outros agentes", |ui| {
            field(ui, "Configuração manual", "Cole no arquivo de servidores MCP do agente (comando: bu.exe mcp).", |ui| {
                copy = ui.button(format!("{}  Copiar JSON", theme::icon::COPY)).clicked();
            });
        });
        if copy {
            match bu_exe() {
                Ok(exe) => {
                    ui.ctx().copy_text(agents::snippet(&exe));
                    self.toast("Configuração copiada");
                }
                Err(e) => self.toast_error(e),
            }
        }
        let Some((ids, enabled)) = apply else { return };
        let exe = if enabled {
            match bu_exe() {
                Ok(e) => Some(e),
                Err(e) => return self.toast_error(e),
            }
        } else {
            None
        };
        let failures: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                let r = match &exe {
                    Some(exe) => agents::install(id, exe),
                    None => agents::uninstall(id),
                };
                r.err().map(|e| format!("{id}: {e}"))
            })
            .collect();
        if failures.len() < ids.len() {
            self.toast(if enabled { "MCP ativado. Reinicie o agente para ele aparecer." } else { "MCP desativado" });
        }
        for f in failures {
            self.toast_error(f);
        }
        s.agents = agents::list();
    }

    fn updates_group(&mut self, ui: &mut egui::Ui) {
        use crate::update::Phase;
        let p = theme::palette(ui.ctx());
        let st = self.updater.status();
        group(ui, "Atualizações", |ui| {
            field(ui, "Verificar automaticamente", "Procura uma versão nova a cada 30 minutos", |ui| {
                if switch(ui, &mut self.prefs.auto_update) {
                    self.updater.set_auto(self.prefs.auto_update);
                    self.save_prefs();
                }
            });
            let (title, hint) = match (&st.phase, &st.available, &st.error) {
                (Phase::Checking, ..) => ("Verificando…".to_string(), String::new()),
                (Phase::Downloading | Phase::Installing, Some(r), _) => (format!("Instalando a versão {}…", r.version), "O BuscaUltra reabre sozinho ao terminar".to_string()),
                (_, Some(r), _) => (format!("Versão {} disponível", r.version), format!("Você usa a {}", env!("CARGO_PKG_VERSION"))),
                (_, None, Some(e)) => ("Não foi possível verificar".to_string(), e.clone()),
                (_, None, None) => (
                    "Você tem a versão mais recente".to_string(),
                    st.checked_at.as_ref().map_or_else(|| format!("Versão {}", env!("CARGO_PKG_VERSION")), |t| format!("Versão {} · verificado às {t}", env!("CARGO_PKG_VERSION"))),
                ),
            };
            field(ui, &title, &hint, |ui| {
                let idle = st.phase == Phase::Idle;
                if st.available.is_some() {
                    let button = egui::Button::new(RichText::new("Atualizar agora").color(p.on_accent)).fill(p.accent).min_size(egui::vec2(0.0, 28.0));
                    if ui.add_enabled(idle, button).clicked() {
                        self.updater.install();
                    }
                } else if st.phase == Phase::Checking {
                    ui.add(egui::Spinner::new());
                } else if ui.add_enabled(idle, egui::Button::new("Buscar atualizações").min_size(egui::vec2(0.0, 28.0))).clicked() {
                    self.updater.check_now();
                }
            });
        });
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.heading("Sobre");
        ui.add_space(8.0);
        let version = self.status.as_ref().map_or(env!("CARGO_PKG_VERSION").to_string(), |s| s.version.clone());
        ui.vertical_centered(|ui| {
            ui.add(egui::Image::new(&self.logo).max_width(80.0));
            ui.add_space(8.0);
            ui.label(RichText::new("BuscaUltra").font(theme::semibold(18.0)).color(p.text));
            ui.label(RichText::new(format!("Versão {version}")).color(p.text3));
            ui.add_space(6.0);
            ui.label(RichText::new("Busca instantânea de arquivos para Windows, em tempo real.").color(p.text2));
        });
        ui.add_space(16.0);
        group(ui, "", |ui| {
            if let Some(s) = &self.status {
                value(ui, "Itens indexados", &format::count(s.total));
                value(ui, "Unidades e pastas", &format::count(s.volumes.len()));
            }
            value(ui, "Linha de comando", "bu.exe <consulta>");
            value(ui, "Agentes de IA", "bu.exe mcp");
        });
        self.updates_group(ui);
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("© 2026 Alex Schmitt · uso não comercial (PolyForm Noncommercial 1.0.0)").small().color(p.text3));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                // Centraliza a linha de links (o `horizontal` alinha à esquerda).
                ui.add_space(((ui.available_width() - ABOUT_LINKS_W) / 2.0).max(0.0));
                ui.hyperlink_to("Código-fonte", env!("CARGO_PKG_REPOSITORY"));
                ui.label(RichText::new("·").color(p.text3));
                ui.hyperlink_to("Licença", format!("{}/blob/main/LICENSE", env!("CARGO_PKG_REPOSITORY")));
                if let Some(path) = third_party_licenses() {
                    ui.label(RichText::new("·").color(p.text3));
                    if ui.link("Licenças de terceiros").clicked() {
                        if let Err(e) = shell::open(&path) {
                            self.toast_error(e);
                        }
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    #[test]
    fn accelerator_needs_modifier_except_function_keys() {
        assert_eq!(accelerator(Key::Space, Modifiers { ctrl: true, alt: true, ..Default::default() }).as_deref(), Some("Ctrl+Alt+Space"));
        assert_eq!(accelerator(Key::F9, Modifiers::NONE).as_deref(), Some("F9"));
        assert_eq!(accelerator(Key::A, Modifiers::NONE), None);
        assert_eq!(accelerator(Key::K, Modifiers::SHIFT | Modifiers::CTRL).as_deref(), Some("Ctrl+Shift+K"));
    }

    #[test]
    fn index_tab_constant_points_to_index() {
        assert!(TABS[INDEX_TAB].0 == Tab::Index);
    }

    #[test]
    fn accelerators_parse_as_global_hotkeys() {
        for text in ["Ctrl+Alt+Space", "F9", "Ctrl+Shift+K", "Alt+Backquote"] {
            assert!(text.parse::<global_hotkey::hotkey::HotKey>().is_ok(), "{text}");
        }
    }
}
