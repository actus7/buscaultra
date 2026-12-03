//! Moldura da janela pelo DWM: barra de título na cor do fundo do app (como no
//! Finder), modo escuro e cantos arredondados. A barra continua sendo a do
//! Windows, então Snap Layouts, arrastar e o menu da janela seguem funcionando.

use eframe::egui::Color32;
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};

fn colorref(c: Color32) -> u32 {
    u32::from(c.r()) | u32::from(c.g()) << 8 | u32::from(c.b()) << 16
}

pub fn apply(hwnd: isize, dark: bool, caption: Color32, border: Color32, text: Color32) {
    if hwnd == 0 {
        return;
    }
    let set = |attr, value: u32| {
        // SAFETY: `hwnd` é a janela do app; o valor é um u32 vivo durante a chamada.
        // No Windows 10 alguns atributos não existem: o erro é ignorado e fica o padrão.
        unsafe { DwmSetWindowAttribute(hwnd as _, attr as _, (&raw const value).cast(), size_of::<u32>() as u32) };
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(dark));
    set(DWMWA_CAPTION_COLOR, colorref(caption));
    set(DWMWA_BORDER_COLOR, colorref(border));
    set(DWMWA_TEXT_COLOR, colorref(text));
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32);
}
