//! Monitor na barra de tarefas: texto compacto à esquerda da área de notificação, sobre o `Shell_TrayWnd`.
//! Reposiciona a cada atualização (cobre troca de DPI e de barra). Nunca ativa nem rouba foco.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HDC, InvalidateRect};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, FindWindowW, GWLP_USERDATA,
    GetWindowRect, HWND_TOPMOST, MA_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ERASEBKGND,
    WM_MOUSEACTIVATE, WM_PAINT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::paint::{self, BAR_WIDTH, Canvas, Colors};
use super::stats::Model;
use super::win::{self, wide, zero_rect};

const CLASS: &str = "BuscaUltraTaskbar";
/// Folga lógica entre o monitor e a área de notificação.
const GAP: f32 = 8.0;

pub struct TaskbarMonitor {
    hwnd: HWND,
    canvas: Box<Canvas>,
    shown: bool,
}

impl TaskbarMonitor {
    pub fn new() -> Result<Self, String> {
        let class = wide(CLASS);
        win::register_class(&class, Some(taskbar_proc))?;
        let title = wide("BuscaUltra · Barra");
        // SAFETY: nomes UTF-16 terminados em zero vivem durante a chamada; HWND nulo = sem pai.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err("não foi possível criar o monitor da barra de tarefas".into());
        }
        let canvas = Box::new(Canvas::default());
        win::set_data(hwnd, &*canvas as *const Canvas);
        Ok(Self {
            hwnd,
            canvas,
            shown: false,
        })
    }

    /// Aplica o estado desejado e redesenha. `on = false` esconde. Sem barra horizontal visível, esconde também.
    pub fn sync(&mut self, on: bool, model: &Model, colors: Colors) {
        let spot = if on { find_spot() } else { None };
        let Some((x, y, w, h)) = spot else {
            self.hide();
            return;
        };
        self.canvas.model = model.clone();
        self.canvas.colors = colors;
        // SAFETY: janela válida; só move, sem ativar.
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER,
            )
        };
        if !self.shown {
            self.shown = true;
            // SAFETY: mostra sem ativar a janela.
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
        // SAFETY: janela válida; a pintura acontece depois, na fila de mensagens.
        unsafe { InvalidateRect(self.hwnd, null_mut(), 0) };
    }

    fn hide(&mut self) {
        if self.shown {
            // SAFETY: janela válida.
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.shown = false;
        }
    }
}

impl Drop for TaskbarMonitor {
    fn drop(&mut self) {
        // SAFETY: a janela ainda existe; o ponteiro de dados é zerado antes de liberar o Canvas.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

/// `(x, y, largura, altura)` em pixels, à esquerda da bandeja, ou `None` se não há barra horizontal.
fn find_spot() -> Option<(i32, i32, i32, i32)> {
    let class = wide("Shell_TrayWnd");
    // SAFETY: nome UTF-16 terminado em zero; nulo em nome de janela aceita qualquer título.
    let taskbar = unsafe { FindWindowW(class.as_ptr(), null_mut()) };
    if taskbar.is_null() {
        return None;
    }
    let tray_name = wide("TrayNotifyWnd");
    // SAFETY: filhos diretos da barra; nomes UTF-16 vivem durante a chamada.
    let tray = unsafe { FindWindowExW(taskbar, null_mut(), tray_name.as_ptr(), null_mut()) };
    if tray.is_null() {
        return None;
    }
    let bar = rect_of(taskbar);
    let notify = rect_of(tray);
    let (bar_w, bar_h) = (bar.right - bar.left, bar.bottom - bar.top);
    if bar_w < bar_h {
        // Barra vertical: sem espaço horizontal para o texto.
        return None;
    }
    let scale = paint::scale_of(taskbar);
    let width = (BAR_WIDTH * scale) as i32;
    let x = notify.left - width - (GAP * scale) as i32;
    Some((x, bar.top, width, bar_h))
}

fn rect_of(hwnd: HWND) -> RECT {
    let mut rect = zero_rect();
    // SAFETY: grava o retângulo no `rect` local.
    unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

unsafe extern "system" fn taskbar_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            // SAFETY: a mensagem WM_PAINT vem desta janela, com o Canvas ainda vivo.
            unsafe { paint::paint_window(hwnd, draw) };
            0
        }
        // SAFETY: repassa a mensagem sem alteração ao tratamento padrão.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn draw(hdc: HDC, client: RECT, scale: f32, canvas: &Canvas) {
    paint::draw_bar(hdc, client, scale, canvas);
}
