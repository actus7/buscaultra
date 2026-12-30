//! "Remover com segurança": o Windows só ejeta um pendrive se ninguém mantiver nada aberto nele, e o
//! índice mantém o volume aberto. Aqui o serviço segura um handle registrado em cada unidade que não
//! é a do sistema; antes de ejetar (`DBT_DEVICEQUERYREMOVE`) ou de travar o volume
//! (`GUID_IO_VOLUME_LOCK`, que é como mídia removível sai), o Windows avisa a janela oculta deste
//! módulo, e o serviço solta tudo. Se a ejeção falhar, a unidade volta a ser indexada.
//!
//! Portado de rustyfiles (`rf-win/src/removal.rs`), MIT, Copyright (c) 2026 Özer Güzel (gelenmedya).

use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, RegisterDeviceNotificationW, SetTimer,
    UnregisterDeviceNotification, DBT_CUSTOMEVENT, DBT_DEVICEARRIVAL, DBT_DEVICEQUERYREMOVE, DBT_DEVICEQUERYREMOVEFAILED,
    DBT_DEVICEREMOVECOMPLETE, DBT_DEVTYP_HANDLE, DEVICE_NOTIFY_WINDOW_HANDLE, DEV_BROADCAST_HANDLE, DEV_BROADCAST_HDR,
    GUID_IO_VOLUME_DISMOUNT, GUID_IO_VOLUME_DISMOUNT_FAILED, GUID_IO_VOLUME_LOCK, GUID_IO_VOLUME_LOCK_FAILED, GUID_IO_VOLUME_MOUNT,
    GUID_IO_VOLUME_UNLOCK, MSG, WM_DEVICECHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::log;
use crate::manager::Manager;

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
/// Quanto o pedido do Windows espera o serviço soltar a unidade; a ejeção segue de qualquer forma.
const LET_GO_WAIT: Duration = Duration::from_secs(3);
/// Depois de solta, por quanto tempo não registrar de novo sem um desfecho do Windows.
const GRACE: Duration = Duration::from_secs(20);
/// Reserva para unidades que aparecem sem aviso e carências vencidas.
const SYNC_EVERY_MS: u32 = 3000;

/// Handle da pasta raiz e o registro do aviso (como `isize`, para viver num `static`).
struct Watch {
    handle: isize,
    notify: isize,
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: registro e handle criados em `watch`, de posse exclusiva deste valor.
        unsafe {
            UnregisterDeviceNotification(self.notify as _);
            CloseHandle(self.handle as _);
        }
    }
}

#[derive(Default)]
struct State {
    watches: HashMap<char, Watch>,
    released: HashMap<char, Instant>,
    /// Unidades que não aceitam o aviso (ex.: Google Drive): não tentar de novo enquanto existirem.
    refused: HashSet<char>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static MANAGER: OnceLock<Arc<Manager>> = OnceLock::new();

fn state() -> MutexGuard<'static, State> {
    STATE.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Começa a vigiar as unidades, numa thread própria com a janela oculta.
pub fn start(manager: Arc<Manager>) {
    if MANAGER.set(manager).is_err() {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("ejecao".into()).spawn(run) {
        log(&format!("Aviso de ejeção desligado: {e}"));
    }
}

fn run() {
    let class = wide("BuscaUltra.Ejecao");
    // SAFETY: nomes terminados em zero e vivos durante as chamadas; `window` tem a assinatura exigida.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let info = WNDCLASSW { lpfnWndProc: Some(window), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&info);
        // Janela de nível superior oculta: as só de mensagem não recebem a chegada de volumes.
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), instance, null_mut());
        if hwnd.is_null() {
            return log(&format!("Aviso de ejeção desligado: {}", std::io::Error::last_os_error()));
        }
        sync(hwnd);
        SetTimer(hwnd, 1, SYNC_EVERY_MS, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

/// Registra as unidades novas e esquece as que sumiram.
fn sync(hwnd: HWND) {
    // SAFETY: chamada sem parâmetros.
    let mask = unsafe { GetLogicalDrives() };
    let present = |letter: char| mask & (1 << (letter as u8 - b'A')) != 0;
    let system = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase();
    let mut st = state();
    st.released.retain(|&letter, since| present(letter) && since.elapsed() < GRACE);
    st.refused.retain(|&letter| present(letter));
    st.watches.retain(|&letter, _| present(letter));
    for letter in ('A'..='Z').filter(|&l| present(l) && l != system) {
        if st.watches.contains_key(&letter) || st.released.contains_key(&letter) || st.refused.contains(&letter) {
            continue;
        }
        match watch(hwnd, letter) {
            Ok(Some(w)) => drop(st.watches.insert(letter, w)),
            Ok(None) => {}
            Err(()) => drop(st.refused.insert(letter)),
        }
    }
}

/// `Ok(None)`: nada a vigiar agora (rede, leitor sem cartão). `Err`: a unidade recusa o aviso.
fn watch(hwnd: HWND, letter: char) -> Result<Option<Watch>, ()> {
    let root = wide(&format!("{letter}:\\"));
    // SAFETY: `root` termina em zero; o handle criado passa a `Watch` ou é fechado aqui.
    unsafe {
        if !matches!(GetDriveTypeW(root.as_ptr()), DRIVE_REMOVABLE | DRIVE_FIXED) {
            return Ok(None);
        }
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let handle = CreateFileW(root.as_ptr(), 0, share, std::ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, null_mut());
        if handle == INVALID_HANDLE_VALUE {
            return Ok(None);
        }
        let filter = DEV_BROADCAST_HANDLE {
            dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32,
            dbch_devicetype: DBT_DEVTYP_HANDLE,
            dbch_handle: handle,
            ..std::mem::zeroed()
        };
        let notify = RegisterDeviceNotificationW(hwnd, (&raw const filter).cast(), DEVICE_NOTIFY_WINDOW_HANDLE);
        if notify.is_null() {
            log(&format!("{letter}: não aceita aviso de ejeção ({})", std::io::Error::last_os_error()));
            CloseHandle(handle);
            return Err(());
        }
        Ok(Some(Watch { handle: handle as isize, notify: notify as isize }))
    }
}

unsafe extern "system" fn window(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => sync(hwnd),
        WM_DEVICECHANGE => {
            device_change(hwnd, wp as u32, lp);
            return 1; // permite
        }
        // SAFETY: repassa a mensagem como veio.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    0
}

/// O que um aviso pede sobre a unidade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Notice {
    /// Vai sair, ser travada ou desmontada: soltar tudo, ou o pedido falha.
    LetGo,
    /// Não saiu (ou voltou): vigiar e indexar de novo.
    Stays,
}

fn notice(event: u32, guid: Option<&GUID>) -> Option<Notice> {
    let is = |g: &GUID| {
        guid.is_some_and(|x| (x.data1, x.data2, x.data3, x.data4) == (g.data1, g.data2, g.data3, g.data4))
    };
    match event {
        DBT_DEVICEQUERYREMOVE => Some(Notice::LetGo),
        DBT_DEVICEQUERYREMOVEFAILED => Some(Notice::Stays),
        DBT_CUSTOMEVENT if is(&GUID_IO_VOLUME_LOCK) || is(&GUID_IO_VOLUME_DISMOUNT) => Some(Notice::LetGo),
        DBT_CUSTOMEVENT
            if [GUID_IO_VOLUME_LOCK_FAILED, GUID_IO_VOLUME_DISMOUNT_FAILED, GUID_IO_VOLUME_UNLOCK, GUID_IO_VOLUME_MOUNT].iter().any(is) =>
        {
            Some(Notice::Stays)
        }
        _ => None,
    }
}

fn device_change(hwnd: HWND, event: u32, lp: LPARAM) {
    if matches!(event, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE) {
        return sync(hwnd);
    }
    // SAFETY: em WM_DEVICECHANGE, `lp` é zero ou aponta para um DEV_BROADCAST_HDR; o tipo diz se a
    // estrutura completa é DEV_BROADCAST_HANDLE.
    let info = unsafe {
        let header = lp as *const DEV_BROADCAST_HDR;
        (!header.is_null() && (*header).dbch_devicetype == DBT_DEVTYP_HANDLE).then(|| std::ptr::read_unaligned(lp as *const DEV_BROADCAST_HANDLE))
    };
    let guid = info.as_ref().filter(|_| event == DBT_CUSTOMEVENT).map(|i| i.dbch_eventguid);
    match notice(event, guid.as_ref()) {
        Some(Notice::LetGo) => {
            let Some(info) = info else { return };
            let (handle, notify) = (info.dbch_handle as isize, info.dbch_hdevnotify as isize);
            let letter = state().watches.iter().find(|(_, w)| w.handle == handle || w.notify == notify).map(|(l, _)| *l);
            if let Some(letter) = letter {
                let_go(letter);
            }
        }
        // O registro que recebeu o aviso já foi desfeito ao soltar: vale para todas as soltas.
        Some(Notice::Stays) => {
            let back: Vec<char> = state().released.drain().map(|(letter, _)| letter).collect();
            if let Some(manager) = MANAGER.get() {
                back.into_iter().for_each(|letter| manager.take_back(letter));
            }
            sync(hwnd);
        }
        None => {}
    }
}

fn let_go(letter: char) {
    {
        let mut st = state();
        st.watches.remove(&letter);
        st.released.insert(letter, Instant::now());
    }
    if let Some(manager) = MANAGER.get() {
        manager.let_go(letter, LET_GO_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::GUID_IO_VOLUME_NAME_CHANGE;

    #[test]
    fn lock_and_removal_release_the_drive_and_their_failure_brings_it_back() {
        assert_eq!(notice(DBT_DEVICEQUERYREMOVE, None), Some(Notice::LetGo));
        assert_eq!(notice(DBT_CUSTOMEVENT, Some(&GUID_IO_VOLUME_LOCK)), Some(Notice::LetGo));
        assert_eq!(notice(DBT_CUSTOMEVENT, Some(&GUID_IO_VOLUME_DISMOUNT)), Some(Notice::LetGo));
        assert_eq!(notice(DBT_DEVICEQUERYREMOVEFAILED, None), Some(Notice::Stays));
        assert_eq!(notice(DBT_CUSTOMEVENT, Some(&GUID_IO_VOLUME_LOCK_FAILED)), Some(Notice::Stays));
        assert_eq!(notice(DBT_CUSTOMEVENT, Some(&GUID_IO_VOLUME_UNLOCK)), Some(Notice::Stays));
        assert_eq!(notice(DBT_CUSTOMEVENT, Some(&GUID_IO_VOLUME_NAME_CHANGE)), None);
        assert_eq!(notice(DBT_CUSTOMEVENT, None), None);
    }
}
