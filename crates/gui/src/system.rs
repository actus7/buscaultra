//! Integração com o Windows: ícone na bandeja e atalho global.
//!
//! Os eventos chegam por callbacks na thread da interface; viram [`SysEvent`]
//! num canal e acordam o laço do eframe (que roda `App::logic` mesmo com a
//! janela oculta).

use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysEvent {
    Toggle,
    Show,
    OpenSettings,
    Quit,
    /// Consulta vinda de outra instância (`--folder`/`--search`).
    SetQuery(String),
    /// Pasta do "Em:" (menu "Buscar nesta pasta" do Explorer).
    SetScope(String),
}

pub struct System {
    pub events: Receiver<SysEvent>,
    pub sender: Sender<SysEvent>,
    _tray: TrayIcon,
    hotkeys: GlobalHotKeyManager,
    hotkey: Option<HotKey>,
}

fn send(tx: &Sender<SysEvent>, ctx: &egui::Context, ev: SysEvent) {
    let _ = tx.send(ev);
    ctx.request_repaint();
}

impl System {
    pub fn new(ctx: &egui::Context, icon: &egui::IconData) -> Result<Self, String> {
        let (tx, events) = channel();

        let show = MenuItem::with_id("show", "Abrir BuscaUltra", true, None);
        let settings = MenuItem::with_id("settings", "Configurações", true, None);
        let quit = MenuItem::with_id("quit", "Sair", true, None);
        let menu = Menu::with_items(&[&show, &settings, &quit]).map_err(|e| e.to_string())?;
        let tray_icon = tray_icon::Icon::from_rgba(icon.rgba.clone(), icon.width, icon.height)
            .map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_icon(tray_icon)
            .with_tooltip("BuscaUltra")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| e.to_string())?;

        let (t, c) = (tx.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            let ev = match ev.id().as_ref() {
                "show" => SysEvent::Show,
                "settings" => SysEvent::OpenSettings,
                "quit" => SysEvent::Quit,
                _ => return,
            };
            send(&t, &c, ev);
        }));
        let (t, c) = (tx.clone(), ctx.clone());
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                send(&t, &c, SysEvent::Toggle);
            }
        }));
        let (t, c) = (tx.clone(), ctx.clone());
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            if ev.state == HotKeyState::Pressed {
                send(&t, &c, SysEvent::Toggle);
            }
        }));

        let hotkeys = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        Ok(Self { events, sender: tx, _tray: tray, hotkeys, hotkey: None })
    }

    /// Troca o atalho global (texto vazio = nenhum). Mantém o anterior se o novo falhar.
    pub fn set_hotkey(&mut self, text: &str) -> Result<(), String> {
        let next = if text.trim().is_empty() {
            None
        } else {
            Some(text.parse::<HotKey>().map_err(|e| format!("Atalho inválido: {e}"))?)
        };
        if self.hotkey == next {
            return Ok(());
        }
        if let Some(hk) = next {
            self.hotkeys.register(hk).map_err(|e| format!("Atalho em uso: {e}"))?;
        }
        if let Some(old) = self.hotkey {
            if let Err(e) = self.hotkeys.unregister(old) {
                if let Some(hk) = next {
                    let _ = self.hotkeys.unregister(hk);
                }
                return Err(e.to_string());
            }
        }
        self.hotkey = next;
        Ok(())
    }
}
