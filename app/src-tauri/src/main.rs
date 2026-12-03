//! BuscaUltra — aplicativo desktop (Tauri 2).
//!
//! A janela é um cliente sem privilégios do serviço `buscaultra-service`
//! (named pipe). Este processo cuida da interface, bandeja, atalho global,
//! inicialização com o Windows e das ações sobre arquivos (abrir, copiar,
//! excluir...), sempre com as permissões do usuário logado.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod shell;

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::sync::Mutex;
use std::time::Duration;

use buscaultra_core::config::ServiceConfig;
use buscaultra_core::protocol::{Client, Request, Response, SearchParams, SearchResponse, StatusResponse};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Default)]
struct ActiveShortcut(Mutex<Option<Shortcut>>);

struct InitialQuery(Mutex<Option<String>>);

/// Conexão com o serviço, recriada automaticamente se cair.
#[derive(Default)]
struct Service(Mutex<Option<Client>>);

impl Service {
    fn call(&self, req: Request) -> Result<Response, String> {
        let mut guard = self.0.lock().unwrap_or_else(|p| p.into_inner());
        for attempt in 0..2 {
            if guard.is_none() {
                *guard = Some(Client::connect(Duration::from_secs(2)).map_err(|_| "service_unavailable".to_string())?);
            }
            let Some(client) = guard.as_mut() else { continue };
            match client.call(&req) {
                Ok(Response::Error { message }) => return Err(message),
                Ok(r) => return Ok(r),
                Err(e) => {
                    *guard = None;
                    if attempt != 0 || matches!(req, Request::SetConfig { .. } | Request::Rescan) {
                        return Err(format!("Falha de comunicação com o serviço: {e}"));
                    }
                }
            }
        }
        Err("service_unavailable".into())
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn search(app: AppHandle, params: SearchParams) -> Result<SearchResponse, String> {
    blocking(move || match app.state::<Service>().call(Request::Search(params))? {
        Response::Search(r) => Ok(r),
        _ => Err("resposta inesperada".into()),
    })
    .await?
}

#[tauri::command]
async fn status(app: AppHandle) -> Result<StatusResponse, String> {
    blocking(move || match app.state::<Service>().call(Request::Status)? {
        Response::Status(s) => Ok(s),
        _ => Err("resposta inesperada".into()),
    })
    .await?
}

#[tauri::command]
async fn get_config(app: AppHandle) -> Result<ServiceConfig, String> {
    blocking(move || match app.state::<Service>().call(Request::GetConfig)? {
        Response::Config { config } => Ok(config),
        _ => Err("resposta inesperada".into()),
    })
    .await?
}

#[tauri::command]
async fn set_config(app: AppHandle, config: ServiceConfig) -> Result<(), String> {
    blocking(move || app.state::<Service>().call(Request::SetConfig { config }).map(|_| ())).await?
}

#[tauri::command]
async fn rescan(app: AppHandle) -> Result<(), String> {
    blocking(move || app.state::<Service>().call(Request::Rescan).map(|_| ())).await?
}

fn csv_text(value: &str) -> String {
    let formula = value.trim_start().starts_with(['=', '+', '-', '@']) || value.starts_with(['\t', '\r', '\n']);
    format!("\"{}{}\"", if formula { "'" } else { "" }, value.replace('"', "\"\""))
}

/// Exporta todos os resultados para CSV, TXT ou EFU (lista do Everything).
#[tauri::command]
async fn export_results(app: AppHandle, params: SearchParams) -> Result<Option<String>, String> {
    let Some(file) = app
        .dialog()
        .file()
        .set_file_name("resultados.csv")
        .add_filter("CSV", &["csv"])
        .add_filter("Lista do Everything (EFU)", &["efu"])
        .add_filter("Texto (um caminho por linha)", &["txt"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|e| e.to_string())?;
    blocking(move || -> Result<Option<String>, String> {
        // Conexão dedicada: a busca interativa tem seu próprio cache de páginas.
        let svc = Service::default();
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let parent = path.parent().ok_or("Destino da exportação inválido")?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        let mut writer = BufWriter::new(file.as_file_mut());
        // BOM para Excel e Bloco de Notas reconhecerem UTF-8.
        writer.write_all(&[0xEF, 0xBB, 0xBF]).map_err(|e| e.to_string())?;
        {
            let txt = ext == "txt";
            let efu = ext == "efu";
            let mut out = String::from(if txt { "" } else if efu {
                "Filename,Size,Date Modified,Date Created,Attributes\r\n"
            } else {
                "Nome,Pasta,Tamanho,Modificado,Criado\r\n"
            });
            let mut offset = 0;
            let mut snapshot = None;
            loop {
                let page = SearchParams { offset, count: buscaultra_core::protocol::MAX_ROWS, snapshot, ..params.clone() };
                let reply = svc.call(Request::Search(page)).map_err(|message| {
                    if matches!(message.as_str(), "search_snapshot_expired" | "search_index_changed") { "O índice mudou durante a exportação. Tente novamente.".into() }
                    else { message }
                })?;
                let Response::Search(r) = reply else { return Err("Resposta inesperada do serviço".into()) };
                snapshot = (!r.snapshot.is_empty()).then_some(r.snapshot);
                for row in &r.rows {
                    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
                    if txt {
                        out.push_str(&row.full_path());
                        out.push_str("\r\n");
                    } else if efu {
                        let ft = |ms: i64| if ms == 0 { 0 } else { ((i128::from(ms) + 11_644_473_600_000) * 10_000).clamp(0, i128::from(u64::MAX)) as u64 };
                        out.push_str(&format!(
                            "{},{},{},{},{}\r\n",
                            q(&row.full_path()),
                            if row.is_dir { String::new() } else { row.size.to_string() },
                            ft(row.modified),
                            ft(row.created),
                            row.attrs
                        ));
                    } else {
                        let d = |ms: i64| {
                            if ms == 0 { return String::new(); }
                            jiff::Timestamp::from_millisecond(ms)
                                .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%d/%m/%Y %H:%M").to_string())
                                .unwrap_or_default()
                        };
                        out.push_str(&format!(
                            "{},{},{},{},{}\r\n",
                            csv_text(&row.name),
                            csv_text(&row.path),
                            if row.is_dir { String::new() } else { row.size.to_string() },
                            d(row.modified),
                            d(row.created)
                        ));
                    }
                }
                writer.write_all(out.as_bytes()).map_err(|e| e.to_string())?;
                out.clear();
                offset += r.rows.len();
                if r.rows.is_empty() || offset >= r.total {
                    break;
                }
            }
        }
        writer.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| e.to_string())?;
        file.persist(&path).map_err(|e| format!("Não foi possível salvar: {e}"))?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await?
}

#[tauri::command]
async fn file_action(action: String, path: String) -> Result<(), String> {
    blocking(move || match action.as_str() {
        _ if !shell::literal_file_path(&path) => Err("Caminho inválido".into()),
        "open" => shell::open(&path),
        "open_with" => shell::open_with(&path),
        "reveal" => shell::reveal(&path),
        "terminal" => shell::open_terminal(&path),
        "admin" => shell::run_as_admin(&path),
        "properties" => shell::properties(&path),
        _ => Err("ação desconhecida".into()),
    })
    .await?
}

#[tauri::command]
async fn copy_files(window: tauri::WebviewWindow, paths: Vec<String>, cut: bool) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    blocking(move || shell::copy_files(hwnd, &paths, cut)).await?
}

#[tauri::command]
async fn delete_paths(paths: Vec<String>, permanent: bool) -> Result<bool, String> {
    blocking(move || shell::delete(&paths, permanent)).await?
}

#[tauri::command]
fn rename_path(path: String, new_name: String) -> Result<String, String> {
    shell::rename(&path, &new_name)
}

#[tauri::command]
async fn icons(keys: Vec<String>) -> Result<HashMap<String, String>, String> {
    blocking(move || shell::icons(keys)).await
}

#[tauri::command]
async fn thumbnail(path: String, size: i32) -> Result<Option<String>, String> {
    blocking(move || shell::thumbnail(&path, size.clamp(16, 512))).await
}

#[tauri::command]
async fn text_preview(path: String) -> Result<Option<String>, String> {
    blocking(move || shell::text_preview(&path)).await
}

/// Caminho de uma imagem PNG usada como ícone ao arrastar arquivos.
#[tauri::command]
fn drag_icon() -> Result<String, String> {
    let p = std::env::temp_dir().join("buscaultra-drag.png");
    if !p.exists() {
        std::fs::write(&p, include_bytes!("../icons/32x32.png")).map_err(|e| e.to_string())?;
    }
    Ok(p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    let picked = app.dialog().file().blocking_pick_folder();
    Ok(picked.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
fn set_hotkey(app: AppHandle, hotkey: String, active: tauri::State<'_, ActiveShortcut>) -> Result<(), String> {
    let gs = app.global_shortcut();
    let next = if hotkey.trim().is_empty() { None } else {
        Some(hotkey.parse::<Shortcut>().map_err(|e| format!("Atalho inválido: {e}"))?)
    };
    let mut current = active.0.lock().unwrap_or_else(|p| p.into_inner());
    if *current == next { return Ok(()); }
    if let Some(shortcut) = next {
        gs.register(shortcut).map_err(|e| format!("Atalho em uso: {e}"))?;
    }
    if let Some(shortcut) = *current {
        if let Err(e) = gs.unregister(shortcut) {
            if let Some(next) = next { let _ = gs.unregister(next); }
            return Err(e.to_string());
        }
    }
    *current = next;
    Ok(())
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    let al = app.autolaunch();
    if enabled { al.enable() } else { al.disable() }.map_err(|e| e.to_string())
}

/// Instala/inicia o serviço com elevação (UAC), caso não esteja rodando.
#[tauri::command]
fn install_service() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let svc = exe.with_file_name("buscaultra-service.exe");
    if !svc.exists() {
        return Err("buscaultra-service.exe não encontrado ao lado do aplicativo".into());
    }
    shell::run_elevated(&svc.to_string_lossy(), "install")
}

// ------------------------------------------------------------ agentes de IA (MCP)
/// `bu.exe` instalado ao lado do app: é ele que os agentes executam (`bu mcp`).
fn bu_exe() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("bu.exe");
    if exe.exists() { Ok(exe) } else { Err("bu.exe não encontrado ao lado do aplicativo".into()) }
}

#[tauri::command]
fn agents_list() -> Vec<buscaultra_core::agents::AgentInfo> {
    buscaultra_core::agents::list()
}

/// Instala ou remove o MCP do BuscaUltra nos agentes indicados; devolve os erros por agente.
#[tauri::command]
fn agents_set(ids: Vec<String>, enabled: bool) -> Result<Vec<String>, String> {
    let exe = if enabled { Some(bu_exe()?) } else { None };
    Ok(ids
        .iter()
        .filter_map(|id| {
            let r = match &exe {
                Some(exe) => buscaultra_core::agents::install(id, exe),
                None => buscaultra_core::agents::uninstall(id),
            };
            r.err().map(|e| format!("{id}: {e}"))
        })
        .collect())
}

#[tauri::command]
fn agents_snippet() -> Result<String, String> {
    Ok(buscaultra_core::agents::snippet(&bu_exe()?))
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("app://focus-search", ());
    }
}

fn toggle_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
            let _ = w.hide();
        } else {
            show_main(app);
        }
    }
}

fn query_from_args(args: &[String]) -> Option<String> {
    let mut it = args.iter().skip(1);
    let mut query = None;
    while let Some(a) = it.next() {
        let next = match a.as_str() {
            "--folder" => it.next().map(|f| {
                let f = f.trim_matches('"');
                let f = f.strip_suffix("\\.").unwrap_or(f).trim_end_matches('\\');
                format!("\"{f}\\\" ")
            }),
            "--search" => it.next().cloned(),
            _ => None,
        };
        if next.is_some() { query = next; }
    }
    query
}

#[tauri::command]
fn take_initial_query(state: tauri::State<'_, InitialQuery>) -> Option<String> {
    state.0.lock().unwrap_or_else(|p| p.into_inner()).take()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let initial_query = query_from_args(&args);
    let hidden = args.iter().any(|a| a == "--hidden") && initial_query.is_none();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            show_main(app);
            if let Some(query) = query_from_args(&args) {
                let _ = app.emit("app://set-query", query);
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_drag::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, ev| {
                    if ev.state() == ShortcutState::Pressed {
                        toggle_main(app);
                    }
                })
                .build(),
        )
        .manage(Service::default())
        .manage(ActiveShortcut::default())
        .manage(InitialQuery(Mutex::new(initial_query)))
        .setup(move |app| {
            let handle = app.handle().clone();
            let show = MenuItem::with_id(app, "show", "Abrir BuscaUltra", true, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "Configurações", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &settings, &quit])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().ok_or("sem ícone")?)
                .tooltip("BuscaUltra")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "show" => show_main(app),
                    "settings" => {
                        show_main(app);
                        let _ = app.emit("app://open-settings", ());
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        toggle_main(tray.app_handle());
                    }
                })
                .build(app)?;

            if !hidden {
                show_main(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Fechar a janela só esconde (o app continua na bandeja); a interface decide via evento.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.emit("app://close-requested", ());
            }
        })
        .invoke_handler(tauri::generate_handler![
            take_initial_query,
            search,
            status,
            get_config,
            set_config,
            rescan,
            export_results,
            file_action,
            copy_files,
            delete_paths,
            rename_path,
            icons,
            thumbnail,
            text_preview,
            drag_icon,
            set_hotkey,
            get_autostart,
            set_autostart,
            install_service,
            agents_list,
            agents_set,
            agents_snippet,
            pick_folder,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o BuscaUltra");
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_arguments_keep_drive_and_folder_boundaries() {
        for (path, expected) in [(r"C:\\.", "\"C:\\\" "), (r"E:\Teste A\.", "\"E:\\Teste A\\\" ")] {
            let args = ["BuscaUltra.exe".into(), "--folder".into(), path.into()];
            assert_eq!(query_from_args(&args).as_deref(), Some(expected));
        }
    }

    #[test]
    fn csv_quotes_text_and_disables_formulas() {
        assert_eq!(csv_text("normal,\"arquivo\""), "\"normal,\"\"arquivo\"\"\"");
        assert_eq!(csv_text("=1+2.txt"), "\"'=1+2.txt\"");
        assert_eq!(csv_text(" @arquivo"), "\"' @arquivo\"");
    }
}
