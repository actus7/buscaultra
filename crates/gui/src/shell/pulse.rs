//! Pulso de 1 s para a bandeja e os monitores. Uma janela só de mensagens recebe o `WM_TIMER`
//! pela fila da thread da interface, então atualiza mesmo com a janela principal escondida,
//! sem pedir repaint do egui.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, KillTimer, SetTimer, WM_TIMER,
};

use super::win::{self, wide};

const CLASS: &str = "BuscaUltraPulse";
const TIMER_ID: usize = 1;
pub const PULSE_MS: u32 = 1000;

/// Janela de mensagens com o timer ligado. Ao cair, o timer e a janela somem.
pub struct Pulse {
    hwnd: HWND,
    /// Dono do callback: a janela só guarda o ponteiro, que é liberado no `Drop`.
    callback: *mut Box<dyn Fn()>,
}

impl Pulse {
    pub fn start(callback: Box<dyn Fn()>) -> Result<Self, String> {
        let class = wide(CLASS);
        win::register_class(&class, Some(pulse_proc))?;
        // SAFETY: nome UTF-16 vive durante a chamada; janela só de mensagens, sem estilo visível.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err("não foi possível criar o pulso da bandeja".into());
        }
        let callback = Box::into_raw(Box::new(callback));
        win::set_data(hwnd, callback as *const Box<dyn Fn()>);
        // SAFETY: a janela acabou de ser criada; o timer é liberado no `Drop`.
        unsafe { SetTimer(hwnd, TIMER_ID, PULSE_MS, None) };
        Ok(Self { hwnd, callback })
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        // SAFETY: a janela ainda existe; o timer e a janela são removidos antes de liberar o callback.
        unsafe {
            KillTimer(self.hwnd, TIMER_ID);
            DestroyWindow(self.hwnd);
        }
        // SAFETY: o callback foi criado por `Box::into_raw` em `start` e a janela já não o usa mais.
        drop(unsafe { Box::from_raw(self.callback) });
    }
}

unsafe extern "system" fn pulse_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_TIMER {
        // SAFETY: o ponteiro vem de `start` e vive até o `Drop`, que mata o timer antes de liberá-lo.
        if let Some(callback) = unsafe { win::data::<Box<dyn Fn()>>(hwnd) } {
            callback();
        }
        return 0;
    }
    // SAFETY: repassa a mensagem sem alteração ao tratamento padrão.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
