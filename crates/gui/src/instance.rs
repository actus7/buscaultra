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

fn create(name: &[u16], first: bool) -> Option<isize> {
    let flags = PIPE_ACCESS_INBOUND | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: `name` termina em zero; atributos de segurança nulos = DACL padrão
    // (só o dono escreve).
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            flags,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            0,
            MAX_MESSAGE as u32,
            0,
            std::ptr::null(),
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(h as isize)
}

/// `Ok` = somos a primeira instância. `Err(())` = outra já roda e recebeu `query`.
pub fn claim(query: Option<&str>) -> Result<Listener, ()> {
    let name = pipe_name();
    if let Some(h) = create(&name, true) {
        return Ok(Listener(h));
    }
    let path = String::from_utf16_lossy(&name[..name.len() - 1]);
    let message = query.map(|q| format!("{QUERY_PREFIX}{q}")).unwrap_or_default();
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

fn parse(message: &str) -> SysEvent {
    match message.strip_prefix(QUERY_PREFIX) {
        Some(q) => SysEvent::SetQuery(q.to_string()),
        None => SysEvent::Show,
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

/// `--folder <pasta>` (menu do Explorer) ou `--search <texto>`.
pub fn query_from_args(args: &[String]) -> Option<String> {
    let mut it = args.iter().skip(1);
    let mut query = None;
    while let Some(a) = it.next() {
        let next = match a.as_str() {
            "--folder" => it.next().map(|f| {
                let f = f.trim_matches('"');
                let f = f.strip_suffix("\\.").unwrap_or(f).trim_end_matches('\\');
                format!("\"{f}\\\" ")
            }),
            "--search" => it.next().cloned(),
            _ => None,
        };
        if next.is_some() {
            query = next;
        }
    }
    query
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_arguments_keep_drive_and_folder_boundaries() {
        for (path, expected) in [(r"C:\\.", "\"C:\\\" "), (r"E:\Teste A\.", "\"E:\\Teste A\\\" ")] {
            let args = ["BuscaUltra.exe".into(), "--folder".into(), path.into()];
            assert_eq!(query_from_args(&args).as_deref(), Some(expected));
        }
    }

    #[test]
    fn messages_become_events() {
        assert_eq!(parse(""), SysEvent::Show);
        assert_eq!(parse("q:\"C:\\\" "), SysEvent::SetQuery("\"C:\\\" ".into()));
    }
}
