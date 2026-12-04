//! Ajudas Win32 comuns às janelas de monitor: texto UTF-16, classe e dados por janela.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{GetLastError, HWND, RECT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWLP_USERDATA, GetWindowLongPtrW, RegisterClassW, SetWindowLongPtrW, WNDCLASSW, WNDPROC,
};

/// `RegisterClassW` devolve este erro se a classe já existe no processo.
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

pub fn zero_rect() -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Registra a classe da janela. Classe já registrada não é erro.
pub fn register_class(name: &[u16], proc: WNDPROC) -> Result<(), String> {
    let class = WNDCLASSW {
        style: 0,
        lpfnWndProc: proc,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: `class` e o nome viven até o fim da chamada; o Windows copia ambos.
    let atom = unsafe { RegisterClassW(&class) };
    // SAFETY: GetLastError só lê o erro da thread atual.
    if atom == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
        return Err("não foi possível registrar a classe da janela".into());
    }
    Ok(())
}

/// Guarda um ponteiro nos dados da janela (`GWLP_USERDATA`). Quem guarda garante que ele viva enquanto a janela existir.
pub fn set_data<T>(hwnd: HWND, data: *const T) {
    // SAFETY: só guarda um inteiro; o uso do ponteiro é responsabilidade de `data`.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, data as isize) };
}

/// Lê o ponteiro guardado por `set_data`.
///
/// # Safety
/// O ponteiro precisa ter sido guardado com um `T` que ainda está vivo e não é mutado durante a leitura.
pub unsafe fn data<'a, T>(hwnd: HWND) -> Option<&'a T> {
    // SAFETY: o chamador garante a validade do ponteiro (ver doc).
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const T).as_ref() }
}
