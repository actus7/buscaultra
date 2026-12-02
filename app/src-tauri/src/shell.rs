//! Integração com o shell do Windows: abrir, mostrar na pasta, propriedades,
//! área de transferência (arquivos), lixeira, renomear, ícones e miniaturas.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::Cursor;
use std::path::Path;

use base64::Engine;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, SHGetFileInfoW, SHObjectProperties, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FO_DELETE,
    SHFILEINFOW, SHFILEOPSTRUCTW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHOP_FILEPATH,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Lista de caminhos no formato "a\0b\0\0" exigido por SHFileOperation/CF_HDROP.
fn multi_sz(paths: &[String]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

fn shell_execute(verb: Option<&str>, file: &str, params: Option<&str>, dir: Option<&str>) -> Result<(), String> {
    let verb_w = verb.map(wide);
    let file_w = wide(file);
    let params_w = params.map(wide);
    let dir_w = dir.map(wide);
    let p = |o: &Option<Vec<u16>>| o.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    // SAFETY: todas as strings terminam em zero e vivem durante a chamada.
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), p(&verb_w), file_w.as_ptr(), p(&params_w), p(&dir_w), SW_SHOWNORMAL)
    };
    if r as isize > 32 {
        Ok(())
    } else {
        Err(format!("Não foi possível abrir \"{file}\" (código {})", r as isize))
    }
}

pub fn open(path: &str) -> Result<(), String> {
    let dir = Path::new(path).parent().map(|p| p.to_string_lossy().into_owned());
    shell_execute(None, path, None, dir.as_deref())
}

pub fn run_elevated(file: &str, params: &str) -> Result<(), String> {
    shell_execute(Some("runas"), file, Some(params), None)
}

pub fn run_as_admin(path: &str) -> Result<(), String> {
    shell_execute(Some("runas"), path, None, None)
}

pub fn open_with(path: &str) -> Result<(), String> {
    shell_execute(None, "rundll32.exe", Some(&format!("shell32.dll,OpenAs_RunDLL {path}")), None)
}

/// Abre o Explorer com o item selecionado.
pub fn reveal(path: &str) -> Result<(), String> {
    shell_execute(None, "explorer.exe", Some(&format!("/select,\"{path}\"")), None)
}

/// Abre o Windows Terminal (ou cmd) na pasta.
pub fn open_terminal(dir: &str) -> Result<(), String> {
    shell_execute(None, "wt.exe", Some(&format!("-d \"{dir}\"")), None)
        .or_else(|_| shell_execute(None, "cmd.exe", Some("/K"), Some(dir)))
}

pub fn properties(path: &str) -> Result<(), String> {
    let p = wide(path);
    // SAFETY: caminho terminado em zero; o diálogo é assíncrono e gerenciado pelo shell.
    let ok = unsafe { SHObjectProperties(std::ptr::null_mut(), SHOP_FILEPATH as _, p.as_ptr(), std::ptr::null()) };
    if ok != 0 { Ok(()) } else { Err("Não foi possível abrir as propriedades".into()) }
}

/// Copia (ou recorta) arquivos para a área de transferência, como o Explorer.
pub fn copy_files(paths: &[String], cut: bool) -> Result<(), String> {
    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt: [i32; 2],
        f_nc: i32,
        f_wide: i32,
    }
    let list = multi_sz(paths);
    let header = size_of::<DropFiles>();
    let bytes = header + list.len() * 2;
    // SAFETY: memória global alocada e preenchida dentro dos limites; posse passa ao clipboard.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("Área de transferência ocupada".into());
        }
        EmptyClipboard();
        let set = |format: u32, data: &[u8]| -> bool {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if h.is_null() {
                return false;
            }
            let ptr = GlobalLock(h) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            GlobalUnlock(h);
            !SetClipboardData(format, h).is_null()
        };
        let mut buf = vec![0u8; bytes];
        let df = DropFiles { p_files: header as u32, pt: [0, 0], f_nc: 0, f_wide: 1 };
        std::ptr::copy_nonoverlapping(&df as *const DropFiles as *const u8, buf.as_mut_ptr(), header);
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, buf.as_mut_ptr().add(header), list.len() * 2);
        const CF_HDROP: u32 = 15;
        let ok = set(CF_HDROP, &buf);
        let effect_fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let effect: u32 = if cut { 2 } else { 5 }; // MOVE : COPY|LINK
        set(effect_fmt, &effect.to_le_bytes());
        CloseClipboard();
        if ok { Ok(()) } else { Err("Falha ao copiar".into()) }
    }
}

/// Exclui (para a Lixeira, salvo `permanent`). A confirmação é feita pela interface.
pub fn delete(paths: &[String], permanent: bool) -> Result<bool, String> {
    let from = multi_sz(paths);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_NOCONFIRMATION | if permanent { 0 } else { FOF_ALLOWUNDO }) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: estrutura preenchida corretamente; `from` vive durante a chamada.
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 {
        return Err(format!("Não foi possível excluir (código {r})"));
    }
    Ok(op.fAnyOperationsAborted == 0)
}

/// Renomeia mantendo a pasta. Retorna o novo caminho completo.
pub fn rename(path: &str, new_name: &str) -> Result<String, String> {
    let new_name = new_name.trim();
    if new_name.is_empty() || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Nome inválido. Não use \\ / : * ? \" < > |".into());
    }
    let src = Path::new(path);
    let dst = src.with_file_name(new_name);
    std::fs::rename(src, &dst).map_err(|e| format!("Não foi possível renomear: {e}"))?;
    Ok(dst.to_string_lossy().into_owned())
}

// ------------------------------------------------------------ ícones e miniaturas

fn init_com() {
    // SAFETY: inicializa COM na thread atual (chamadas repetidas são inofensivas).
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
}

/// Converte um HBITMAP 32bpp em PNG (data URL).
fn hbitmap_to_png(hbm: HBITMAP, mask: Option<HBITMAP>) -> Option<String> {
    // SAFETY: consulta de dimensões e cópia de pixels para buffers do tamanho certo.
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(hbm, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 2048 || h > 2048 {
            return None;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // de cima para baixo
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut px = vec![0u8; (w * h * 4) as usize];
        let got = GetDIBits(dc, hbm, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
        let mut mask_px = Vec::new();
        if let Some(m) = mask {
            mask_px = vec![0u8; (w * h * 4) as usize];
            GetDIBits(dc, m, 0, h as u32, mask_px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
        }
        DeleteDC(dc);
        if got == 0 {
            return None;
        }
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2); // BGRA → RGBA
            if !has_alpha {
                let transparent = mask_px.get(i * 4).is_some_and(|&m| m != 0);
                p[3] = if transparent { 0 } else { 255 };
            }
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(Cursor::new(&mut out), w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().ok()?;
            wr.write_image_data(&px).ok()?;
        }
        Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out)))
    }
}

/// Ícone 32px do shell. `key` é `folder`, `.ext` ou um caminho completo.
fn icon_for(key: &str) -> Option<String> {
    let (target, attrs, flags) = if key == "folder" {
        ("folder".to_string(), 0x10u32, SHGFI_USEFILEATTRIBUTES)
    } else if let Some(ext) = key.strip_prefix('.') {
        (format!("arquivo.{ext}"), 0x80, SHGFI_USEFILEATTRIBUTES)
    } else {
        (key.to_string(), 0, 0)
    };
    let w = wide(&target);
    // SAFETY: estrutura zerada do tamanho correto; o HICON retornado é destruído abaixo.
    unsafe {
        let mut sfi: SHFILEINFOW = std::mem::zeroed();
        let r = SHGetFileInfoW(w.as_ptr(), attrs, &mut sfi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON | flags);
        if r == 0 || sfi.hIcon.is_null() {
            return None;
        }
        let mut ii: ICONINFO = std::mem::zeroed();
        let ok = GetIconInfo(sfi.hIcon, &mut ii) != 0;
        let png = if ok { hbitmap_to_png(ii.hbmColor, Some(ii.hbmMask)) } else { None };
        if ok {
            DeleteObject(ii.hbmColor);
            DeleteObject(ii.hbmMask);
        }
        DestroyIcon(sfi.hIcon);
        png
    }
}

pub fn icons(keys: Vec<String>) -> HashMap<String, String> {
    init_com();
    keys.into_iter().take(256).filter_map(|k| icon_for(&k).map(|v| (k, v))).collect()
}

/// Miniatura do Windows (imagens, vídeos, PDFs, Office...) ou ícone grande.
pub fn thumbnail(path: &str, size: i32) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK};
    init_com();
    let w = wide(path);
    // SAFETY: chamadas COM com caminho válido; o HBITMAP é liberado após a conversão.
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let hbm = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK).ok()?;
        let raw = hbm.0 as HBITMAP;
        let png = hbitmap_to_png(raw, None);
        DeleteObject(raw);
        png
    }
}

/// Prévia de texto (primeiros 32 KB) se o arquivo parecer texto.
pub fn text_preview(path: &str) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 32 * 1024];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    if buf.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = buf[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    let sample = &buf[..buf.len().min(4096)];
    let binary = sample.iter().filter(|&&b| b == 0 || (b < 9) || (b > 13 && b < 32 && b != 27)).count();
    if binary > sample.len() / 100 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}
