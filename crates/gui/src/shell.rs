//! Integração com o shell do Windows: abrir, mostrar na pasta, propriedades,
//! área de transferência (arquivos), lixeira, renomear, ícones e miniaturas.

mod desk;
mod monitors;
mod paint;
mod pulse;
mod stats;
mod taskbar;
mod tray;
mod win;

pub use monitors::{needs_hardware, needs_samples, Shell};

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;

use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, SHGetFileInfoW, SHObjectProperties, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, FO_DELETE,
    SHFILEINFOW, SHFILEOPSTRUCTW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHOP_FILEPATH,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn literal_file_path(path: &str) -> bool {
    use std::path::{Component, Prefix};

    let rest = path.strip_prefix(r"\\?\").unwrap_or(path);
    let path = Path::new(path);
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(
            prefix.kind(), Prefix::Disk(_) | Prefix::UNC(_, _) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)
        ))
        && !rest.contains(['\0', '*', '?', '"'])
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

/// Reabre este próprio executável como administrador com `args` (o UAC é
/// confirmado pelo usuário). Sempre com `--takeover`: sem ele a instância nova
/// só repassaria o pedido para esta (que segue sem privilégio) e sairia.
pub fn relaunch_elevated(args: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    run_elevated(&exe.to_string_lossy(), &elevated_args(args))
}

fn elevated_args(args: &str) -> String {
    if args.split_whitespace().any(|a| a == "--takeover") {
        args.to_owned()
    } else {
        format!("--takeover {args}").trim_end().to_owned()
    }
}

/// Abre `file` sem privilégio de administrador, com o token do Explorador
/// (de um processo elevado, ShellExecute herdaria a elevação).
pub fn run_unelevated(file: &str, args: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID,
        TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessWithTokenW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        STARTUPINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: handle aberto por nós e fechado uma única vez.
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    let fail = |what: &str| format!("{what} ({})", std::io::Error::last_os_error());
    // SAFETY: chamadas Win32 com ponteiros para locais válidos; handles fechados por `Handle`.
    unsafe {
        let shell = GetShellWindow();
        let mut pid = 0;
        if shell.is_null() || GetWindowThreadProcessId(shell, &mut pid) == 0 {
            return Err("Explorador do Windows não encontrado".into());
        }
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid));
        if process.0.is_null() {
            return Err(fail("OpenProcess"));
        }
        let mut token = Handle(std::ptr::null_mut());
        if OpenProcessToken(process.0, TOKEN_DUPLICATE, &mut token.0) == 0 {
            return Err(fail("OpenProcessToken"));
        }
        let access = TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
        let mut primary = Handle(std::ptr::null_mut());
        if DuplicateTokenEx(token.0, access, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut primary.0) == 0 {
            return Err(fail("DuplicateTokenEx"));
        }
        let exe = wide(file);
        let mut cmd = wide(&format!("\"{file}\" {args}"));
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessWithTokenW(primary.0, 0, exe.as_ptr(), cmd.as_mut_ptr(), 0, std::ptr::null(), std::ptr::null(), &si, &mut pi) == 0 {
            return Err(fail("CreateProcessWithTokenW"));
        }
        drop((Handle(pi.hProcess), Handle(pi.hThread)));
    }
    Ok(())
}

pub fn run_as_admin(path: &str) -> Result<(), String> {
    shell_execute(Some("runas"), path, None, None)
}

pub fn open_with(path: &str) -> Result<(), String> {
    use windows::core::{HRESULT, PCWSTR};
    use windows::Win32::UI::Shell::{SHOpenWithDialog, OPENASINFO, OAIF_ALLOW_REGISTRATION, OAIF_EXEC};

    if !literal_file_path(path) {
        return Err("Caminho inválido".into());
    }
    let _com = ComApartment::new().ok_or("Não foi possível iniciar o diálogo do Windows")?;
    let path = wide(path);
    let info = OPENASINFO {
        pcszFile: PCWSTR(path.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
    };
    // SAFETY: OPENASINFO e seu caminho terminado em zero vivem durante a chamada.
    match unsafe { SHOpenWithDialog(None, &info) } {
        Err(e) if e.code() == HRESULT::from_win32(1223) => Ok(()),
        result => result.map_err(|e| e.to_string()),
    }
}

/// Abre o Explorer com o item selecionado.
pub fn reveal(path: &str) -> Result<(), String> {
    shell_execute(None, "explorer.exe", Some(&format!("/select,\"{path}\"")), None)
}

/// Abre o Windows Terminal (ou cmd) na pasta.
pub fn open_terminal(dir: &str) -> Result<(), String> {
    if !literal_file_path(dir) {
        return Err("Caminho inválido".into());
    }
    let terminal_dir = if dir.ends_with(['\\', '/']) { format!("{dir}.") } else { dir.to_owned() };
    shell_execute(None, "wt.exe", Some(&format!("-d \"{terminal_dir}\"")), None)
        .or_else(|_| shell_execute(None, "cmd.exe", Some("/K"), Some(dir)))
}

pub fn properties(path: &str) -> Result<(), String> {
    let p = wide(path);
    // SAFETY: caminho terminado em zero; o diálogo é assíncrono e gerenciado pelo shell.
    let ok = unsafe { SHObjectProperties(std::ptr::null_mut(), SHOP_FILEPATH as _, p.as_ptr(), std::ptr::null()) };
    if ok != 0 { Ok(()) } else { Err("Não foi possível abrir as propriedades".into()) }
}

/// Copia (ou recorta) arquivos para a área de transferência, como o Explorer.
pub fn copy_files(hwnd: isize, paths: &[String], cut: bool) -> Result<(), String> {
    if paths.is_empty() || paths.iter().any(|path| !literal_file_path(path)) {
        return Err("Lista de caminhos inválida".into());
    }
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
        if OpenClipboard(hwnd as _) == 0 {
            return Err("Área de transferência ocupada".into());
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("Não foi possível limpar a área de transferência".into());
        }
        let set = |format: u32, data: &[u8]| -> bool {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if h.is_null() {
                return false;
            }
            let ptr = GlobalLock(h) as *mut u8;
            if ptr.is_null() {
                GlobalFree(h);
                return false;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            GlobalUnlock(h);
            if SetClipboardData(format, h).is_null() {
                GlobalFree(h);
                return false;
            }
            true
        };
        let mut buf = vec![0u8; bytes];
        let df = DropFiles { p_files: header as u32, pt: [0, 0], f_nc: 0, f_wide: 1 };
        std::ptr::copy_nonoverlapping(&df as *const DropFiles as *const u8, buf.as_mut_ptr(), header);
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, buf.as_mut_ptr().add(header), list.len() * 2);
        const CF_HDROP: u32 = 15;
        let ok = set(CF_HDROP, &buf);
        let effect_fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let effect: u32 = if cut { 2 } else { 1 }; // MOVE : COPY
        let effect_ok = ok && effect_fmt != 0 && set(effect_fmt, &effect.to_le_bytes());
        if cut && !effect_ok { EmptyClipboard(); }
        CloseClipboard();
        if ok && (!cut || effect_ok) { Ok(()) } else { Err("Falha ao preparar a área de transferência".into()) }
    }
}

/// Falha de `delete`. `locked`: arquivo em uso ou sem permissão, então cabe a exclusão forçada.
#[derive(Debug, PartialEq, Eq)]
pub struct DeleteFailure {
    pub locked: bool,
    pub message: String,
}

/// Traduz o código de retorno de `SHFileOperationW` (`DE_*` do shellapi.h, ou um código do
/// Win32 quando o shell repassa um). Só o "acesso negado da origem" vira "em uso".
fn delete_failure(code: i32) -> DeleteFailure {
    const DE_ACCESSDENIEDSRC: i32 = 0x78;
    const DE_FILENAMETOOLONG: i32 = 0x81;
    const DE_INVALIDFILES: i32 = 0x7C;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    let (locked, message) = match code {
        DE_ACCESSDENIEDSRC | ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => {
            (true, "Arquivo em uso ou sem permissão para excluir.".to_string())
        }
        DE_FILENAMETOOLONG => (false, "Nome do caminho longo demais.".into()),
        DE_INVALIDFILES => (false, "Caminho inválido para excluir.".into()),
        other => (false, format!("O Windows não conseguiu excluir (código {other:#x}).")),
    };
    DeleteFailure { locked, message }
}

/// Exclui (para a Lixeira, salvo `permanent`). A confirmação é feita pela interface.
pub fn delete(paths: &[String], permanent: bool) -> Result<bool, DeleteFailure> {
    if paths.is_empty() || paths.iter().any(|path| !literal_file_path(path) || Path::new(path).file_name().is_none()) {
        return Err(DeleteFailure { locked: false, message: "Lista de caminhos inválida".into() });
    }
    let from = multi_sz(paths);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (if permanent { FOF_NOCONFIRMATION } else { FOF_ALLOWUNDO | FOF_WANTNUKEWARNING }) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: estrutura preenchida corretamente; `from` vive durante a chamada.
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 {
        return Err(delete_failure(r));
    }
    Ok(op.fAnyOperationsAborted == 0)
}

/// Renomeia mantendo a pasta. Retorna o novo caminho completo.
pub fn rename(path: &str, new_name: &str) -> Result<String, String> {
    if new_name.is_empty() || new_name.ends_with(['.', ' ']) || new_name.chars().any(|c| c < ' ')
        || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || !literal_file_path(path)
        || Path::new(path).file_name().is_none() {
        return Err("Nome inválido. Não use \\ / : * ? \" < > |".into());
    }
    let src = Path::new(path);
    let dst = src.with_file_name(new_name);
    let src = wide(path);
    let dest = wide(&dst.to_string_lossy());
    // SAFETY: os dois caminhos estão terminados em zero. Sem REPLACE_EXISTING, o destino é preservado.
    if unsafe { MoveFileExW(src.as_ptr(), dest.as_ptr(), 0) } == 0 {
        return Err(format!("Não foi possível renomear: {}", std::io::Error::last_os_error()));
    }
    Ok(dst.to_string_lossy().into_owned())
}

// ------------------------------------------------------------ ícones e miniaturas

struct ComApartment;

impl ComApartment {
    fn new() -> Option<Self> {
        // SAFETY: inicializa COM na thread atual.
        (unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) } >= 0).then(|| Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: equilibra a inicialização bem-sucedida nesta thread.
        unsafe { CoUninitialize() };
    }
}

/// Imagem RGBA (8 bits por canal, sem pré-multiplicação).
#[derive(Clone)]
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Converte um HBITMAP 32bpp em RGBA.
fn hbitmap_to_rgba(hbm: HBITMAP, mask: Option<HBITMAP>) -> Option<Rgba> {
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
        let has_alpha = px.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p.swap(0, 2); // BGRA → RGBA
            if !has_alpha {
                let transparent = mask_px.get(i * 4).is_some_and(|&m| m != 0);
                p[3] = if transparent { 0 } else { 255 };
            }
        }
        Some(Rgba { width: w as usize, height: h as usize, pixels: px })
    }
}

/// Ícone 32px do shell. `key` é `folder`, `.ext` ou um caminho completo.
fn icon_for(key: &str) -> Option<Rgba> {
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
        let img = if ok { hbitmap_to_rgba(ii.hbmColor, Some(ii.hbmMask)) } else { None };
        if ok {
            DeleteObject(ii.hbmColor);
            DeleteObject(ii.hbmMask);
        }
        DestroyIcon(sfi.hIcon);
        img
    }
}

pub fn icons(keys: Vec<String>) -> HashMap<String, Rgba> {
    let _com = ComApartment::new();
    keys.into_iter().take(256).filter_map(|k| icon_for(&k).map(|v| (k, v))).collect()
}

/// Miniatura do Windows (imagens, vídeos, PDFs, Office...) ou ícone grande.
pub fn thumbnail(path: &str, size: i32) -> Option<Rgba> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK};
    let _com = ComApartment::new();
    let size = size.clamp(16, 1024);
    let w = wide(path);
    // SAFETY: chamadas COM com caminho válido; o HBITMAP é liberado após a conversão.
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let hbm = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK).ok()?;
        let raw = hbm.0 as HBITMAP;
        let img = hbitmap_to_rgba(raw, None);
        DeleteObject(raw);
        img
    }
}

/// Prévia de texto (primeiros 32 KB) se o arquivo parecer texto.
/// Lê até `max_bytes` como texto (UTF-8 ou UTF-16 com BOM); binário → `None`.
pub fn text_preview(path: &str, max_bytes: u64) -> Option<String> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(max_bytes).read_to_end(&mut buf).ok()?;
    if buf.starts_with(&[0xFF, 0xFE]) || buf.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = buf[2..].as_chunks::<2>().0.iter().map(|&c| {
            if buf[0] == 0xFF { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) }
        }).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    let sample = &buf[..buf.len().min(4096)];
    let binary = sample.iter().filter(|&&b| b == 0 || (b < 9) || (b > 13 && b < 32 && b != 27)).count();
    if binary > sample.len() / 100 {
        return None;
    }
    let text = buf.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&buf);
    Some(String::from_utf8_lossy(text).into_owned())
}

/// Identificador Win32 da janela (0 se não houver).
pub(crate) fn window_hwnd(w: &impl raw_window_handle::HasWindowHandle) -> isize {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(raw_window_handle::RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

/// A janela `hwnd` é a que está em primeiro plano?
pub(crate) fn is_foreground(hwnd: isize) -> bool {
    // SAFETY: GetForegroundWindow não tem pré-condições.
    let fg = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    fg as isize == hwnd
}

#[cfg(test)]
mod tests {
    #[test]
    fn shell_codes_for_locked_files_offer_force_and_others_do_not() {
        assert!(super::delete_failure(0x78).locked);
        assert!(super::delete_failure(32).locked);
        assert!(super::delete_failure(5).locked);
        assert!(!super::delete_failure(0x81).locked);
        assert!(super::delete_failure(0x9999).message.contains("0x9999"));
    }

    #[test]
    fn elevated_relaunch_always_takes_over_the_running_instance() {
        assert_eq!(super::elevated_args(""), "--takeover");
        assert_eq!(super::elevated_args("--tab servicos"), "--takeover --tab servicos");
        assert_eq!(super::elevated_args("--takeover --tab conexoes"), "--takeover --tab conexoes");
    }

    #[test]
    fn rename_does_not_replace_an_existing_file() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("original.txt");
        let destination = folder.path().join("existente.txt");
        std::fs::write(&source, b"origem").unwrap();
        std::fs::write(&destination, b"destino").unwrap();
        assert!(super::rename(source.to_str().unwrap(), "existente.txt").is_err());
        assert_eq!(std::fs::read(&source).unwrap(), b"origem");
        assert_eq!(std::fs::read(&destination).unwrap(), b"destino");
        let new_path = super::rename(source.to_str().unwrap(), "Original.txt").unwrap();
        assert!(new_path.ends_with("Original.txt"));
    }
}
