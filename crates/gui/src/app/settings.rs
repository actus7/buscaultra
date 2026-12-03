//! Janela de configurações: Geral (local), Índice e Exclusões (serviço),
//! Agentes de IA (MCP) e Sobre.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use buscaultra_core::agents::{self, AgentInfo};
use buscaultra_core::config::ServiceConfig;
use buscaultra_core::protocol::{Request, Response, VolumeState};
use eframe::egui::{self, RichText};

use super::App;
use crate::actions::Outcome;
use crate::prefs::{Density, Theme};
use crate::service::Service;
use crate::{autostart, format, theme};

/// Espera depois da última mudança antes de enviar a configuração ao serviço.
const SAVE_DELAY: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Index,
    Exclusions,
    Agents,
    About,
}

const TABS: [(Tab, &str); 5] =
    [(Tab::General, "Geral"), (Tab::Index, "Índice"), (Tab::Exclusions, "Exclusões"), (Tab::Agents, "Agentes de IA"), (Tab::About, "Sobre")];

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

fn field(ui: &mut egui::Ui, title: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    // Traço entre linhas do mesmo cartão (não antes da primeira).
    if ui.cursor().top() > ui.min_rect().top() + 1.0 {
        let y = ui.cursor().top() - 5.0;
        ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, p.line));
    }
    // Medido fora: dentro do `vertical` a largura disponível já é zero.
    let text_w = (ui.available_width() - 200.0).max(120.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(text_w);
            ui.label(RichText::new(title).color(p.text));
            if !hint.is_empty() {
                ui.label(RichText::new(hint).small().color(p.text3));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(4.0);
}

fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    crate::widgets::switch(ui, on).changed()
}

/// Lista editável (pastas extras, exclusões). Devolve se mudou.
fn editable_list(ui: &mut egui::Ui, id: &str, items: &mut Vec<String>, input: &mut String, placeholder: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let mut changed = false;
    if items.is_empty() {
        ui.label(RichText::new("Nenhum item").color(p.text3));
    }
    let mut remove = None;
    for (i, it) in items.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(it).font(theme::data_font(12.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Remover").clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        items.remove(i);
        changed = true;
    }
    ui.horizontal(|ui| {
        let resp = ui.add(egui::TextEdit::singleline(input).id_salt(id).hint_text(placeholder).desired_width(300.0));
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Procurar…").clicked() {
            if let Some(f) = rfd::FileDialog::new().pick_folder() {
                *input = f.display().to_string();
            }
        }
        if ui.button("Adicionar").clicked() || enter {
            let t = input.trim().to_string();
            if !t.is_empty() && !items.contains(&t) {
                items.push(t);
                changed = true;
            }
            input.clear();
        }
    });
    changed
}

impl App {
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
        let modal = egui::Modal::new(egui::Id::unique("configuracoes")).show(ctx, |ui| {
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
                    ui.add_space(ui.available_height() - 34.0);
                    let done = egui::Button::new(RichText::new("Concluir").color(p.on_accent)).fill(p.accent);
                    close = ui.add(done).clicked();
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
                        Tab::About => self.about_tab(ui),
                    }
                }));
            });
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
        changed |= theme_changed;
        if theme_changed {
            theme::apply(ui.ctx(), self.prefs.theme);
        }
        if changed {
            self.save_prefs();
        }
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
                ui.label(RichText::new("O serviço de indexação não está disponível. Instale/inicie o serviço para alterar estas opções.").color(p.text2));
                true
            }
            Some(Some(_)) => false,
        }
    }

    fn admin_hint(ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.label(RichText::new("Para alterar o índice, saia do aplicativo pela bandeja e abra o BuscaUltra como administrador.").color(p.text2));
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
        volume_grid(ui, &status);
        ui.add_space(10.0);
        if !status.can_manage_index {
            Self::admin_hint(ui);
            return;
        }
        if !status.elevated {
            ui.label(RichText::new("O serviço está sem privilégio de administrador: usando varredura (mais lenta). Reinstale o serviço para usar a MFT.").color(p.warn));
        }
        let Some(Some(cfg)) = &mut s.config else { return };
        let mut changed = false;
        let mut drives: Vec<String> =
            status.volumes.iter().map(|v| v.root.clone()).filter(|r| r.len() == 2 && r.ends_with(':')).chain(cfg.excluded_drives.iter().cloned()).collect();
        drives.sort();
        drives.dedup();
        group(ui, "Unidades", |ui| {
        for d in drives {
            let mut on = !cfg.excluded_drives.contains(&d);
            field(ui, &format!("Indexar {d}"), "", |ui| {
                if switch(ui, &mut on) {
                    if on { cfg.excluded_drives.retain(|x| x != &d) } else { cfg.excluded_drives.push(d.clone()) }
                    changed = true;
                }
            });
        }
        field(ui, "Unidades removíveis", "Pendrives e HDs externos", |ui| changed |= switch(ui, &mut cfg.include_removable));
        });
        ui.label(RichText::new("Pastas extras").font(theme::semibold(13.0)));
        ui.label(RichText::new("Pastas de rede ou fora das unidades indexadas (ex.: \\\\nas\\fotos).").small().color(p.text3));
        changed |= editable_list(ui, "pastas-extras", &mut cfg.folders, &mut s.new_folder, "\\\\servidor\\compartilhamento");
        ui.add_space(10.0);
        let mut rescan = false;
        group(ui, "", |ui| {
            field(ui, "Reindexar", "Normalmente não é necessário: o índice se atualiza sozinho.", |ui| {
                rescan = ui.button("Reindexar tudo agora").clicked();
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
        if !self.status.as_ref().is_some_and(|st| st.can_manage_index) {
            Self::admin_hint(ui);
            return;
        }
        let Some(Some(cfg)) = &mut s.config else { return };
        let mut changed = false;
        group(ui, "Atributos", |ui| {
            field(ui, "Ocultar arquivos ocultos", "Atributo H", |ui| changed |= switch(ui, &mut cfg.exclude_hidden));
            field(ui, "Ocultar arquivos de sistema", "Atributo S", |ui| changed |= switch(ui, &mut cfg.exclude_system));
        });
        ui.label(RichText::new("Pastas ignoradas").font(theme::semibold(13.0)));
        ui.label(RichText::new("Tudo dentro delas some dos resultados. Aceita curingas: *\\node_modules, *\\.git, C:\\Windows\\WinSxS").small().color(p.text3));
        changed |= editable_list(ui, "exclusoes", &mut cfg.exclude_paths, &mut s.new_exclude, "*\\node_modules");
        if changed {
            s.save_at = Some(Instant::now() + SAVE_DELAY);
        }
    }

    fn agents_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let p = theme::palette(ui.ctx());
        ui.heading("Agentes de IA");
        ui.add_space(4.0);
        ui.label(RichText::new("Conecta o BuscaUltra aos seus agentes de IA pelo protocolo MCP. Eles passam a achar arquivos pelo índice em milissegundos, em vez de varrer pastas. A configuração é global (vale para todos os projetos).").color(p.text2));
        ui.add_space(8.0);
        let detected: Vec<String> = s.agents.iter().filter(|a| a.detected && !a.installed).map(|a| a.id.clone()).collect();
        let installed: Vec<String> = s.agents.iter().filter(|a| a.installed).map(|a| a.id.clone()).collect();
        let mut apply: Option<(Vec<String>, bool)> = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(!detected.is_empty(), egui::Button::new(format!("Instalar em todos os detectados ({})", detected.len()))).clicked() {
                apply = Some((detected.clone(), true));
            }
            if ui.add_enabled(!installed.is_empty(), egui::Button::new("Remover de todos")).clicked() {
                apply = Some((installed.clone(), false));
            }
        });
        ui.add_space(8.0);
        for a in &s.agents {
            let hint = if a.detected { a.config_path.clone() } else { "Não encontrado neste computador".into() };
            let mut on = a.installed;
            field(ui, &a.name, &hint, |ui| {
                if a.detected || a.installed {
                    if switch(ui, &mut on) {
                        apply = Some((vec![a.id.clone()], on));
                    }
                } else {
                    ui.label(RichText::new("—").color(p.text3));
                }
            });
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Outros agentes").font(theme::semibold(13.0)));
        ui.label(RichText::new("Para agentes que não estão na lista, cole esta configuração no arquivo de servidores MCP dele (comando: bu.exe mcp).").small().color(p.text3));
        if ui.button("Copiar configuração JSON").clicked() {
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
            self.toast(if enabled { "MCP instalado. Reinicie o agente para ele aparecer." } else { "MCP removido" });
        }
        for f in failures {
            self.toast_error(f);
        }
        s.agents = agents::list();
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.heading("Sobre");
        ui.add_space(10.0);
        ui.add(egui::Image::new(&self.logo).max_width(72.0));
        let version = self.status.as_ref().map(|s| format!(" v{}", s.version)).unwrap_or_else(|| format!(" v{}", env!("CARGO_PKG_VERSION")));
        ui.label(RichText::new(format!("BuscaUltra{version}")).font(theme::semibold(16.0)));
        ui.label(RichText::new("Busca instantânea de arquivos para Windows. Lê a MFT do NTFS e acompanha o USN Journal em tempo real, como o Everything — com uma interface moderna.").color(p.text2));
        if let Some(s) = &self.status {
            let indexed = format!("{} itens indexados em {} local(is).", format::count(s.total), s.volumes.len());
            ui.label(RichText::new(indexed).color(p.text2));
        }
        ui.label(RichText::new("Linha de comando: bu.exe <consulta>  (veja bu --help)").color(p.text3));
    }
}

/// Tabela das unidades indexadas (Configurações e barra de status).
pub(super) fn volume_grid(ui: &mut egui::Ui, status: &buscaultra_core::protocol::StatusResponse) {
    let p = theme::palette(ui.ctx());
    egui::Grid::new("volumes").striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
        for h in ["Unidade", "Sistema", "Método", "Estado", "Itens"] {
            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.text2));
        }
        ui.end_row();
        for v in &status.volumes {
            let name = if v.label.is_empty() { v.root.clone() } else { format!("{} ({})", v.root, v.label) };
            ui.label(RichText::new(name).font(theme::data_font(12.0)));
            ui.label(if v.filesystem.is_empty() { "—" } else { v.filesystem.as_str() });
            ui.label(if v.method == buscaultra_core::index::Method::Mft { "MFT + USN (tempo real)" } else { "Varredura + monitor" });
            ui.label(match v.state {
                VolumeState::Ready => "Pronto".to_string(),
                VolumeState::Scanning => "Indexando…".into(),
                VolumeState::Error => format!("Erro: {}", v.error.clone().unwrap_or_default()),
            });
            ui.label(RichText::new(format::count(v.entries)).font(theme::data_font(12.0)));
            ui.end_row();
        }
    });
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
    fn accelerators_parse_as_global_hotkeys() {
        for text in ["Ctrl+Alt+Space", "F9", "Ctrl+Shift+K", "Alt+Backquote"] {
            assert!(text.parse::<global_hotkey::hotkey::HotKey>().is_ok(), "{text}");
        }
    }
}
