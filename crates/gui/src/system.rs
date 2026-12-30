//! Integração com o Windows: ícone na bandeja e atalhos globais.
//!
//! Os eventos chegam por callbacks na thread da interface; viram [`SysEvent`]
//! num canal e acordam o laço do eframe (que roda `App::logic` mesmo com a
//! janela oculta). A bandeja ao vivo e os monitores ficam em `shell::Shell`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use buscaultra_sys::sampler::SamplerHandle;
use eframe::egui;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use crate::prefs::Prefs;
use crate::shell::Shell;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysEvent {
    Toggle,
    /// Atalho de tarefas (`task_hotkey`): mostra a janela na aba Processos ou a esconde.
    ToggleTasks,
    Show,
    OpenSettings,
    /// Um agente de IA pediu permissão (`--approvals`, chamado pelo `bu.exe`).
    Approvals,
    Quit,
    /// Consulta vinda de outra instância (`--folder`/`--search`).
    SetQuery(String),
    /// Pasta do "Em:" (menu "Buscar nesta pasta" do Explorer).
    SetScope(String),
}

pub struct System {
    pub events: Receiver<SysEvent>,
    pub sender: Sender<SysEvent>,
    shell: Rc<RefCell<Shell>>,
    hotkeys: GlobalHotKeyManager,
    hotkey: Option<HotKey>,
    task_hotkey: Option<HotKey>,
    /// Id do atalho de tarefas para o callback distinguir os dois atalhos (0 = nenhum).
    task_id: Arc<AtomicU32>,
}

fn send(tx: &Sender<SysEvent>, ctx: &egui::Context, ev: SysEvent) {
    let _ = tx.send(ev);
    ctx.request_repaint();
}

impl System {
    pub fn new(
        ctx: &egui::Context,
        icon: &egui::IconData,
        sampler: Rc<SamplerHandle>,
    ) -> Result<Self, String> {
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
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                send(&t, &c, SysEvent::Toggle);
            }
        }));
        let task_id = Arc::new(AtomicU32::new(0));
        let (t, c, id) = (tx.clone(), ctx.clone(), Arc::clone(&task_id));
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            if ev.state != HotKeyState::Pressed {
                return;
            }
            let ev = if ev.id == id.load(Ordering::Relaxed) {
                SysEvent::ToggleTasks
            } else {
                SysEvent::Toggle
            };
            send(&t, &c, ev);
        }));

        let hotkeys = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let shell = Shell::new(tray, icon.clone(), sampler);
        Ok(Self {
            events,
            sender: tx,
            shell,
            hotkeys,
            hotkey: None,
            task_hotkey: None,
            task_id,
        })
    }

    /// Troca o atalho de busca (texto vazio = nenhum). Mantém o anterior se o novo falhar.
    pub fn set_hotkey(&mut self, text: &str) -> Result<(), String> {
        self.hotkey = swap_hotkey(&self.hotkeys, self.hotkey, text)?;
        Ok(())
    }

    /// Troca o atalho de tarefas (texto vazio = nenhum). Mantém o anterior se o novo falhar.
    pub fn set_task_hotkey(&mut self, text: &str) -> Result<(), String> {
        let next = swap_hotkey(&self.hotkeys, self.task_hotkey, text)?;
        self.task_hotkey = next;
        self.task_id
            .store(next.map_or(0, |hk| hk.id()), Ordering::Relaxed);
        Ok(())
    }

    /// Bandeja ao vivo e monitores, conforme as preferências. Chamado a cada quadro (é barato).
    pub fn apply_shell(&self, ctx: &egui::Context, prefs: &Prefs) {
        self.shell.borrow_mut().apply(ctx, prefs);
    }
}

/// Registra `text` (vazio = nenhum) e cancela `current`. Se o cancelamento falhar, desfaz o novo registro.
fn swap_hotkey(
    manager: &GlobalHotKeyManager,
    current: Option<HotKey>,
    text: &str,
) -> Result<Option<HotKey>, String> {
    let next = if text.trim().is_empty() {
        None
    } else {
        Some(
            text.parse::<HotKey>()
                .map_err(|e| format!("Atalho inválido: {e}"))?,
        )
    };
    if current == next {
        return Ok(next);
    }
    if let Some(hk) = next {
        manager
            .register(hk)
            .map_err(|e| format!("Atalho em uso: {e}"))?;
    }
    if let Some(old) = current {
        if let Err(e) = manager.unregister(old) {
            if let Some(hk) = next {
                let _ = manager.unregister(hk);
            }
            return Err(e.to_string());
        }
    }
    Ok(next)
}
