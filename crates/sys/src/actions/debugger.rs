//! Anexar o depurador registrado em AeDebug (o mesmo que o Gerenciador de Tarefas usa).

use std::iter::once;
use std::mem::size_of;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::{
    CreateEventW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTUPINFOEXW, STARTUPINFOW,
    UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR, w};

use super::guard::open_checked;
use super::win::os_error;
use crate::error::SysError;
use crate::process::ProcessKey;

/// Quanto espera o depurador sinalizar que já se anexou.
const ATTACH_WAIT_MS: u32 = 5_000;

/// Anexa o depurador registrado ao processo. Sem depurador registrado, `Unsupported`.
pub fn attach_debugger(key: ProcessKey) -> Result<(), SysError> {
    let _handle = open_checked(key, 0)?;
    let template = registered_command().ok_or(SysError::Unsupported)?;
    let event = inheritable_event()?;
    let result = launch_and_wait(&template, key.pid, event);
    unsafe { CloseHandle(event) }.map_err(|error| os_error("CloseHandle", error))?;
    result
}

fn launch_and_wait(template: &str, pid: u32, event: HANDLE) -> Result<(), SysError> {
    let line = command_line(template, pid, event.0 as usize).ok_or(SysError::Unsupported)?;
    spawn(&line, event)?;
    if unsafe { WaitForSingleObject(event, ATTACH_WAIT_MS) } == WAIT_OBJECT_0 {
        return Ok(());
    }
    eprintln!("o depurador não sinalizou o anexo em {ATTACH_WAIT_MS} ms");
    Err(SysError::Failed)
}

fn inheritable_event() -> Result<HANDLE, SysError> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: true.into(),
    };
    unsafe { CreateEventW(Some(&attributes), false, false, PCWSTR::null()) }
        .map_err(|error| os_error("CreateEventW", error))
}

/// Inicia a linha de comando herdando só o evento (lista de handles), não todos os herdáveis.
fn spawn(line: &str, event: HANDLE) -> Result<(), SysError> {
    let mut wide: Vec<u16> = line.encode_utf16().chain(once(0)).collect();
    let mut events = [event];
    let mut size = 0usize;
    // Primeira chamada só mede o tamanho da lista de atributos; a falha dela é esperada.
    let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut size) };
    let mut buffer = vec![0u8; size];
    let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
    unsafe { InitializeProcThreadAttributeList(Some(list), 1, None, &mut size) }
        .map_err(|error| os_error("InitializeProcThreadAttributeList", error))?;
    let attributes = AttributeList(list);
    unsafe {
        UpdateProcThreadAttribute(
            attributes.0,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(events.as_mut_ptr().cast()),
            size_of::<HANDLE>(),
            None,
            None,
        )
    }
    .map_err(|error| os_error("UpdateProcThreadAttribute", error))?;
    let startup = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            ..Default::default()
        },
        lpAttributeList: attributes.0,
    };
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(wide.as_mut_ptr())),
            None,
            None,
            true,
            EXTENDED_STARTUPINFO_PRESENT,
            None,
            PCWSTR::null(),
            &startup.StartupInfo,
            &mut info,
        )
    }
    .map_err(|error| os_error("CreateProcessW", error))?;
    unsafe {
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
    }
    Ok(())
}

/// Lista de atributos de processo: `DeleteProcThreadAttributeList` no `Drop`.
struct AttributeList(LPPROC_THREAD_ATTRIBUTE_LIST);

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: a lista foi inicializada por `InitializeProcThreadAttributeList` e não é usada depois.
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

/// Valor de `AeDebug\Debugger`, se existir e não for vazio.
fn registered_command() -> Option<String> {
    let flags = RRF_RT_REG_SZ;
    let key = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug");
    let value = w!("Debugger");
    let mut bytes = 0u32;
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, value, flags, None, None, Some(&mut bytes)) }
        .ok()
        .ok()?;
    let mut buffer = vec![0u16; bytes as usize / 2 + 1];
    let mut size = (buffer.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            flags,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..end]);
    (!text.trim().is_empty()).then_some(text)
}

/// Preenche o primeiro `%ld` do modelo do AeDebug com o PID e o segundo com o evento.
/// `None` se o modelo não tiver `%ld`.
fn command_line(template: &str, pid: u32, event: usize) -> Option<String> {
    if !template.contains("%ld") {
        return None;
    }
    Some(
        template
            .replacen("%ld", &pid.to_string(), 1)
            .replacen("%ld", &event.to_string(), 1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_pid_then_event_in_the_aedebug_template() {
        let line = command_line(r#""C:\dbg.exe" -p %ld -e %ld"#, 42, 7);
        assert_eq!(line.as_deref(), Some(r#""C:\dbg.exe" -p 42 -e 7"#));
    }

    #[test]
    fn template_without_a_process_id_is_unsupported() {
        assert_eq!(command_line(r#""C:\dbg.exe" -q"#, 42, 7), None);
    }
}
