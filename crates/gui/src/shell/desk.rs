//! Monitor de área de trabalho: janela pequena e translúcida no canto superior direito da área útil.
//! Nunca ativa nem rouba foco (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`).

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HDC, InvalidateRect};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetWindowLongPtrW,
    HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE, SPI_GETWORKAREA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, WM_ERASEBKGND,
    WM_MOUSEACTIVATE, WM_PAINT, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use super::paint::{self, Canvas, Colors, DESK_HEIGHT, DESK_WIDTH};
use super::stats::Model;
use super::win::{self, wide, zero_rect};

const CLASS: &str = "BuscaUltraDesk";
/// Opacidade da janela (0..=255): translúcida, mas legível sobre o papel de parede.
const DESK_ALPHA: u8 = 217;
/// Margem lógica entre a janela e a borda da área útil.
const MARGIN: f32 = 12.0;

/// Opções do monitor enquanto ele está ligado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeskOpts {
    pub topmost: bool,
    pub click_through: bool,
}

pub struct DeskMonitor {
    hwnd: HWND,
    canvas: Box<Canvas>,
    shown: bool,
    style: Option<DeskOpts>,
}

impl DeskMonitor {
    pub fn new() -> Result<Self, String> {
        let class = wide(CLASS);
        win::register_class(&class, Some(desk_proc))?;
        let title = wide("BuscaUltra · Monitor");
        // SAFETY: nomes UTF-16 terminados em zero vivem durante a chamada; HWND nulo = sem pai.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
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
            return Err("não foi possível criar o monitor de área de trabalho".into());
        }
        // SAFETY: janela recém-criada e válida.
        unsafe { SetLayeredWindowAttributes(hwnd, 0, DESK_ALPHA, LWA_ALPHA) };
        let canvas = Box::new(Canvas::default());
        win::set_data(hwnd, &*canvas as *const Canvas);
        Ok(Self {
            hwnd,
            canvas,
            shown: false,
            style: None,
        })
    }

    /// Aplica o estado desejado e redesenha com a última leitura. `None` = desligado.
    pub fn sync(&mut self, want: Option<DeskOpts>, model: &Model, colors: Colors) {
        let Some(opts) = want else {
            self.hide();
            return;
        };
        let z_changed = self.style.map(|s| s.topmost) != Some(opts.topmost);
        if self.style.map(|s| s.click_through) != Some(opts.click_through) {
            self.set_click_through(opts.click_through);
        }
        self.style = Some(opts);
        self.canvas.model = model.clone();
        self.canvas.colors = colors;
        self.place(z_changed.then_some(opts.topmost));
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

    fn set_click_through(&self, on: bool) {
        // SAFETY: lê e grava o estilo estendido da própria janela.
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let ex = if on {
                ex | WS_EX_TRANSPARENT as isize
            } else {
                ex & !(WS_EX_TRANSPARENT as isize)
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex);
        }
    }

    /// Canto superior direito da área útil, no tamanho do DPI atual. `z` só quando muda a ordem.
    fn place(&mut self, z: Option<bool>) {
        let scale = paint::scale_of(self.hwnd);
        let work = work_area();
        let (w, h) = ((DESK_WIDTH * scale) as i32, (DESK_HEIGHT * scale) as i32);
        let margin = (MARGIN * scale) as i32;
        let x = work.right - w - margin;
        let y = work.top + margin;
        let insert = match z {
            Some(true) => HWND_TOPMOST,
            Some(false) => HWND_NOTOPMOST,
            None => null_mut(),
        };
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | if z.is_none() { SWP_NOZORDER } else { 0 };
        // SAFETY: janela válida; só move e redimensiona, sem ativar.
        unsafe { SetWindowPos(self.hwnd, insert, x, y, w, h, flags) };
        if !self.shown {
            self.shown = true;
            // SAFETY: mostra sem ativar a janela.
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
    }
}

impl Drop for DeskMonitor {
    fn drop(&mut self) {
        // SAFETY: a janela ainda existe; o ponteiro de dados é zerado antes de liberar o Canvas.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

/// Área útil do monitor principal (sem a barra de tarefas).
fn work_area() -> RECT {
    let mut rect = zero_rect();
    // SAFETY: SPI_GETWORKAREA grava um RECT no ponteiro dado.
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut rect as *mut RECT).cast(), 0) };
    rect
}

unsafe extern "system" fn desk_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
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
    paint::draw_desk(hdc, client, scale, canvas);
}
