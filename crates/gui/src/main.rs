//! BuscaUltra — aplicativo desktop (egui/eframe).
//!
//! A janela é um cliente sem privilégios do serviço `buscaultra-service`
//! (named pipe). Este processo cuida da interface, bandeja, atalho global,
//! inicialização com o Windows e das ações sobre arquivos, sempre com as
//! permissões do usuário logado.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod autostart;
mod chrome;
mod charts;
mod content;
mod icons;
mod instance;
mod list;
mod perf;
mod prefs;
mod results;
mod service;
mod shell;
mod system;
mod table;
mod theme;
mod treemap;
mod update;
mod widgets;

use eframe::egui;

/// Como o processo foi iniciado.
pub struct Start {
    pub launch: Option<instance::Launch>,
    /// `--hidden` (inicialização com o Windows): só a bandeja.
    pub hidden: bool,
    pub listener: instance::Listener,
    /// `--elevated <aba>`: reaberto como administrador para editar o índice.
    pub settings_tab: Option<usize>,
    /// `--settings <aba>`: abre as configurações nesta aba (sem modo administrador).
    pub settings_open: Option<usize>,
    /// `--tab <nome>`: abre direto nesta aba do topo.
    pub tab: Option<prefs::Tab>,
    /// `--who <caminho>`: abre o diálogo "Quem está usando" para o caminho.
    pub who: Option<std::path::PathBuf>,
}

/// Valor logo após `flag` (por exemplo `--tab processos`).
fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let launch = instance::launch_from_args(&args);
    let settings_tab = args.iter().position(|a| a == "--elevated").map(|i| args.get(i + 1).and_then(|t| t.parse().ok()).unwrap_or(0));
    let settings_open = arg_after(&args, "--settings").and_then(|t| t.parse().ok());
    // `--takeover`: a instância elevada devolvendo a janela ao modo normal.
    let take_over = settings_tab.is_some() || args.iter().any(|a| a == "--takeover");
    let listener = if take_over { instance::take_over().ok_or(()) } else { instance::claim(launch.as_ref()) };
    let Ok(listener) = listener else {
        return Ok(());
    };
    let hidden = launch.is_none() && args.iter().any(|a| a == "--hidden");
    let tab = arg_after(&args, "--tab").and_then(prefs::Tab::from_arg);
    // `--perf <dispositivo>`: abre a aba Desempenho direto no dispositivo (lido pela própria aba).
    let tab = tab.or_else(|| arg_after(&args, "--perf").map(|_| prefs::Tab::Desempenho));
    let who = arg_after(&args, "--who").map(std::path::PathBuf::from);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../icons/128x128.png"))
        .expect("ícone embutido válido");
    let mut prefs = prefs::Prefs::load();
    // `--proc-view <apps|arvore|lista|usuarios>`: visão da aba Processos (fica salva nas preferências).
    if let Some(view) = arg_after(&args, "--proc-view").filter(|v| buscaultra_view::process_model::Grouping::from_key(v).is_some()) {
        prefs.proc_view = view.to_owned();
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(if buscaultra_sys::elevation::is_elevated() { "BuscaUltra (Administrador)" } else { "BuscaUltra" })
        .with_inner_size([1180.0, 740.0])
        .with_min_inner_size([560.0, 380.0])
        .with_icon(icon.clone());
    if let Some([x, y, w, h]) = prefs.window {
        viewport = viewport.with_position([x, y]).with_inner_size([w, h]);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: prefs.window.is_none(),
        ..Default::default()
    };
    eframe::run_native(
        "BuscaUltra",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, &icon, prefs, Start { launch, hidden, listener, settings_tab, settings_open, tab, who })?))),
    )
}
