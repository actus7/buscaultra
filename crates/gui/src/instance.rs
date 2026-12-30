//! Instância única por sessão do Windows.
//!
//! O próprio pipe local serve de trava: a primeira instância cria
//! `\\.\pipe\BuscaUltra-ui-<sessão>` com `FILE_FLAG_FIRST_PIPE_INSTANCE`. As
//! seguintes não conseguem criá-lo, então mandam a consulta (ou um pedido para
//! mostrar a janela) por ele e saem.

use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::mpsc::Sender;
use std::time::Duration;

use eframe::egui;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use crate::system::SysEvent;

/// Mensagens maiores que isso são cortadas (uma consulta nunca chega perto).
const MAX_MESSAGE: u64 = 64 * 1024;
const QUERY_PREFIX: &str = "q:";
const FOLDER_PREFIX: &str = "f:";
const APPROVALS_MESSAGE: &str = "a:";
/// Pede à instância atual que feche (a versão administrador vai assumir).
const QUIT_MESSAGE: &str = "x:";
/// Quanto a versão administrador espera a anterior fechar.
const TAKE_OVER_TRIES: u32 = 100;

/// O que a linha de comando pede ao abrir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Menu "Buscar nesta pasta" do Explorer: vira o escopo "Em:".
    Folder(String),
    Search(String),
    /// `--approvals`: mostra os pedidos dos agentes de IA.
    Approvals,
}

impl Launch {
    fn message(&self) -> String {
        match self {
            Launch::Folder(f) => format!("{FOLDER_PREFIX}{f}"),
            Launch::Search(q) => format!("{QUERY_PREFIX}{q}"),
            Launch::Approvals => APPROVALS_MESSAGE.into(),
        }
    }
}

/// Instância do pipe já criada (handle como `isize` para cruzar threads).
pub struct Listener(isize);

fn pipe_name() -> Vec<u16> {
    let mut session = 0;
    // SAFETY: ponteiro válido para um u32; em caso de falha fica a sessão 0.
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    // Build de desenvolvimento não disputa a instância com o app instalado.
    let dev = if cfg!(debug_assertions) { "dev-" } else { "" };
    format!(r"\\.\pipe\BuscaUltra-ui-{dev}{session}").encode_utf16().chain([0]).collect()
}

/// SID textual do usuário deste processo (o mesmo elevado ou não).
fn user_sid() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token = std::ptr::null_mut();
    // SAFETY: pseudo-handle do próprio processo; o token é fechado abaixo.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let mut buf = [0u64; 64]; // 512 bytes, alinhado: sobra para TOKEN_USER + SID
    let mut len = 0u32;
    // SAFETY: buffer válido do tamanho informado.
    let ok = unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), 512, &mut len) } != 0;
    // SAFETY: token aberto acima.
    unsafe { CloseHandle(token) };
    if !ok {
        return None;
    }
    // SAFETY: GetTokenInformation preencheu um TOKEN_USER no início do buffer.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text = std::ptr::null_mut();
    // SAFETY: SID válido dentro de `buf`; a string é liberada com LocalFree.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    // SAFETY: string terminada em zero alocada pelo Windows.
    let out = unsafe {
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        s
    };
    Some(out)
}

/// DACL do pipe: o próprio usuário escreve mesmo quando a instância dona está
/// elevada (a DACL padrão de um token elevado só libera Administradores), e o
/// rótulo médio deixa a instância normal escrever num pipe de processo elevado.
fn pipe_sddl(sid: &str) -> String {
    format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{sid})S:(ML;;NW;;;ME)")
}

fn create(name: &[u16], first: bool) -> Option<isize> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    let flags = PIPE_ACCESS_INBOUND | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    let mut sd = std::ptr::null_mut();
    if let Some(sid) = user_sid() {
        let sddl: Vec<u16> = pipe_sddl(&sid).encode_utf16().chain([0]).collect();
        // SAFETY: SDDL terminada em zero; o descritor é liberado com LocalFree abaixo.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut())
        } != 0;
        if !ok {
            sd = std::ptr::null_mut();
        }
    }
    let attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    // Sem descritor (falha improvável), cai na DACL padrão.
    let attrs_ptr = if sd.is_null() { std::ptr::null() } else { &attrs as *const SECURITY_ATTRIBUTES };
    // SAFETY: `name` termina em zero; `attrs` vive até o fim da chamada.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            flags,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            0,
            MAX_MESSAGE as u32,
            0,
            attrs_ptr,
        )
    };
    if !sd.is_null() {
        // SAFETY: alocado por ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sd) };
    }
    (h != INVALID_HANDLE_VALUE).then_some(h as isize)
}

/// `Ok` = somos a primeira instância. `Err(())` = outra já roda e recebeu `launch`.
pub fn claim(launch: Option<&Launch>) -> Result<Listener, ()> {
    let name = pipe_name();
    if let Some(h) = create(&name, true) {
        return Ok(Listener(h));
    }
    let path = String::from_utf16_lossy(&name[..name.len() - 1]);
    let message = launch.map(Launch::message).unwrap_or_default();
    // A outra instância precisa poder trazer a janela para frente.
    // SAFETY: sem pré-condições.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    for _ in 0..20 {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&path) {
            let _ = f.write_all(message.as_bytes());
            return Err(());
        }
        // Pipe ocupado com outro cliente: tenta de novo.
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(())
}

/// Fecha a instância que estiver rodando e assume o lugar dela
/// (reabertura como administrador). `None` se ela não fechar a tempo.
pub fn take_over() -> Option<Listener> {
    let name = pipe_name();
    let path = String::from_utf16_lossy(&name[..name.len() - 1]);
    for _ in 0..TAKE_OVER_TRIES {
        if let Some(h) = create(&name, true) {
            return Some(Listener(h));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&path) {
            let _ = f.write_all(QUIT_MESSAGE.as_bytes());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn parse(message: &str) -> SysEvent {
    if message == QUIT_MESSAGE {
        SysEvent::Quit
    } else if message == APPROVALS_MESSAGE {
        SysEvent::Approvals
    } else if let Some(q) = message.strip_prefix(QUERY_PREFIX) {
        SysEvent::SetQuery(q.to_string())
    } else if let Some(f) = message.strip_prefix(FOLDER_PREFIX) {
        SysEvent::SetScope(f.to_string())
    } else {
        SysEvent::Show
    }
}

impl Listener {
    /// Atende as próximas instâncias numa thread.
    pub fn spawn(self, tx: Sender<SysEvent>, ctx: egui::Context) {
        let name = pipe_name();
        let mut current = self.0;
        let run = move || loop {
            // SAFETY: `current` é uma instância válida do pipe, de nossa posse.
            let ok = unsafe { ConnectNamedPipe(current as _, std::ptr::null_mut()) } != 0
                || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
            // Cria a próxima antes de fechar esta: nunca fica sem instância
            // (senão uma nova execução acharia que é a primeira).
            let Some(next) = create(&name, false) else { return };
            // SAFETY: handle válido e exclusivo; o `File` o fecha ao sair.
            let mut pipe = unsafe { File::from_raw_handle(current as _) };
            if ok {
                let mut message = String::new();
                if (&mut pipe).take(MAX_MESSAGE).read_to_string(&mut message).is_ok() {
                    let _ = tx.send(parse(&message));
                    ctx.request_repaint();
                }
            }
            current = next;
        };
        if let Err(e) = std::thread::Builder::new().name("instancia".into()).spawn(run) {
            eprintln!("instância única: {e}");
        }
    }
}

/// `--folder <pasta>` (menu do Explorer) ou `--search <texto>`; vale o último.
pub fn launch_from_args(args: &[String]) -> Option<Launch> {
    let mut it = args.iter().skip(1);
    let mut launch = None;
    while let Some(a) = it.next() {
        let next = match a.as_str() {
            "--folder" => it.next().map(|f| Launch::Folder(f.clone())),
            "--search" => it.next().map(|q| Launch::Search(q.clone())),
            "--approvals" => Some(Launch::Approvals),
            _ => None,
        };
        if next.is_some() {
            launch = next;
        }
    }
    launch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_lets_the_same_user_write_even_from_an_elevated_owner() {
        let sid = user_sid().expect("SID do usuário atual");
        assert!(sid.starts_with("S-1-"));
        let sddl = pipe_sddl(&sid);
        assert!(sddl.contains(&format!("(A;;GRGW;;;{sid})")));
        assert!(sddl.ends_with("S:(ML;;NW;;;ME)"));
    }

    #[test]
    fn last_launch_argument_wins() {
        let args: Vec<String> = ["BuscaUltra.exe", "--search", "x", "--folder", r"E:\Teste A\."].map(String::from).into();
        assert_eq!(launch_from_args(&args), Some(Launch::Folder(r"E:\Teste A\.".into())));
        assert_eq!(launch_from_args(&["BuscaUltra.exe".into(), "--hidden".into()]), None);
    }

    #[test]
    fn messages_become_events() {
        assert_eq!(parse(""), SysEvent::Show);
        assert_eq!(parse(&Launch::Search("relatorio".into()).message()), SysEvent::SetQuery("relatorio".into()));
        assert_eq!(parse(QUIT_MESSAGE), SysEvent::Quit);
        assert_eq!(parse(&Launch::Approvals.message()), SysEvent::Approvals);
        assert_eq!(parse(&Launch::Folder(r"C:\.".into()).message()), SysEvent::SetScope(r"C:\.".into()));
    }
}
