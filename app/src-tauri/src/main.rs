//! BuscaUltra — aplicativo desktop (Tauri 2).
//!
//! A janela é um cliente sem privilégios do serviço `buscaultra-service`
//! (named pipe). Este processo cuida da interface, bandeja, atalho global,
//! inicialização com o Windows e das ações sobre arquivos (abrir, copiar,
//! excluir...), sempre com as permissões do usuário logado.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod shell;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use buscaultra_core::config::ServiceConfig;
use buscaultra_core::protocol::{Client, Request, Response, SearchParams, SearchResponse, StatusResponse};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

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
                Err(_) if attempt == 0 => *guard = None,
                Err(e) => return Err(format!("Falha de comunicação com o serviço: {e}")),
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
        let svc = app.state::<Service>();
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mut out = String::new();
        if ext == "txt" {
            if let Response::Export { paths } = svc.call(Request::Export(params))? {
                for p in paths {
                    out.push_str(&p);
                    out.push_str("\r\n");
                }
            }
        } else {
            let efu = ext == "efu";
            out.push_str(if efu {
                "Filename,Size,Date Modified,Date Created,Attributes\r\n"
            } else {
                "Nome,Pasta,Tamanho,Modificado,Criado\r\n"
            });
            let mut offset = 0;
            loop {
                let page = SearchParams { offset, count: 5000, ..params.clone() };
                let Response::Search(r) = svc.call(Request::Search(page))? else { break };
                for row in &r.rows {
                    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
                    if efu {
                        let ft = |ms: i64| if ms == 0 { 0 } else { (ms + 11_644_473_600_000) * 10_000 };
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
                            chrono::DateTime::from_timestamp_millis(ms)
                                .map(|t| t.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M").to_string())
                                .unwrap_or_default()
                        };
                        out.push_str(&format!(
                            "{},{},{},{},{}\r\n",
                            q(&row.name),
                            q(&row.path),
                            if row.is_dir { String::new() } else { row.size.to_string() },
                            d(row.modified),
                            d(row.created)
                        ));
                    }
                }
                offset += r.rows.len();
                if r.rows.is_empty() || offset >= r.total {
                    break;
                }
            }
        }
        // BOM para o Excel reconhecer UTF-8.
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(out.as_bytes());
        std::fs::write(&path, bytes).map_err(|e| format!("Não foi possível salvar: {e}"))?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await?
}

#[tauri::command]
async fn file_action(action: String, path: String) -> Result<(), String> {
    blocking(move || match action.as_str() {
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
async fn copy_files(paths: Vec<String>, cut: bool) -> Result<(), String> {
    blocking(move || shell::copy_files(&paths, cut)).await?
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
fn set_hotkey(app: AppHandle, hotkey: String) -> Result<(), String> {
    let gs = app.global_shortcut();
    gs.unregister_all().map_err(|e| e.to_string())?;
    if hotkey.trim().is_empty() {
        return Ok(());
    }
    gs.register(hotkey.as_str()).map_err(|e| format!("Atalho inválido ou em uso: {e}"))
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

/// Trata argumentos `--folder <pasta>` e `--search <consulta>` (menu do Explorer / linha de comando).
fn handle_args(app: &AppHandle, args: &[String]) {
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let query = match a.as_str() {
            "--folder" => it.next().map(|f| {
                let f = f.trim_matches('"').trim_end_matches('\\');
                format!("\"{f}\\\" ")
            }),
            "--search" => it.next().cloned(),
            _ => None,
        };
        if let Some(q) = query {
            let _ = app.emit("app://set-query", q);
            show_main(app);
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            show_main(app);
            handle_args(app, &args);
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
        .setup(|app| {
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

            let args: Vec<String> = std::env::args().collect();
            let hidden = args.iter().any(|a| a == "--hidden");
            if !hidden {
                show_main(&handle);
            }
            let h2 = handle.clone();
            // Espera a interface carregar antes de mandar a consulta inicial.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(900));
                handle_args(&h2, &args);
            });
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
