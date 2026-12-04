//! Fatos sob demanda (caminho, linha de comando, versão, prioridade, EcoQoS). Chamada bloqueante:
//! a UI roda isto fora da thread de UI e guarda o resultado por `ProcessKey`.
//! Cada fato é independente: o que o Windows negar fica `None`, sem derrubar os outros.

use std::mem::size_of;

use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION};
use windows::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
    IMAGE_FILE_MACHINE_ARMNT, IMAGE_FILE_MACHINE_I386,
};
use windows::Win32::System::Threading::{
    GetPriorityClass, GetProcessInformation, IsWow64Process2, ProcessPowerThrottling,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE,
};

use crate::error::SysError;
use crate::process::identity::{image_path as read_image_path, open_token, open_verified, ProcessHandle};
use crate::process::list::{read_le, utf16_at};
use crate::process::priority::class_of;
use crate::process::version::version_info;
use crate::process::{PriorityClass, ProcessFacts, ProcessKey};

/// Linha de comando: até 32 767 caracteres UTF-16, mais o cabeçalho UNICODE_STRING (16 bytes).
const MAX_COMMAND_LINE_CHARS: usize = 32_767;
const COMMAND_LINE_BUFFER_BYTES: usize = 16 + MAX_COMMAND_LINE_CHARS * 2;

pub fn facts(key: ProcessKey) -> Result<ProcessFacts, SysError> {
    let process = open_verified(key, 0)?;
    let image_path = read_image_path(&process).ok();
    let version = image_path.as_deref().and_then(version_info).unwrap_or_default();
    Ok(ProcessFacts {
        command_line: command_line(&process),
        architecture: architecture(&process),
        elevated: elevated(&process),
        priority: priority(&process),
        efficiency_mode: efficiency_mode(&process).unwrap_or(false),
        description: version.description,
        company: version.company,
        version: version.version,
        image_path,
    })
}

fn command_line(process: &ProcessHandle) -> Option<String> {
    let mut buffer = vec![0u8; COMMAND_LINE_BUFFER_BYTES];
    let mut returned = 0u32;
    // SAFETY: o buffer tem `len` bytes; a classe devolve UNICODE_STRING seguido dos caracteres.
    let status = unsafe {
        NtQueryInformationProcess(
            process.raw(),
            ProcessCommandLineInformation,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut returned,
        )
    };
    if !status.is_ok() {
        return None;
    }
    let length = u16::from_le_bytes(read_le(&buffer, 0)?) as usize;
    let pointer = u64::from_le_bytes(read_le(&buffer, 8)?);
    utf16_at(&buffer, buffer.as_ptr() as usize, pointer, length)
}

fn architecture(process: &ProcessHandle) -> Option<&'static str> {
    let mut machine = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    // SAFETY: os dois ponteiros apontam para slots locais; o handle é válido.
    unsafe { IsWow64Process2(process.raw(), &mut machine, Some(&mut native)) }.ok()?;
    // Processo nativo: `machine` vem zerado; a arquitetura é a do sistema.
    let code = if machine == IMAGE_FILE_MACHINE(0) { native } else { machine };
    architecture_name(code)
}

fn architecture_name(machine: IMAGE_FILE_MACHINE) -> Option<&'static str> {
    [
        (IMAGE_FILE_MACHINE_AMD64, "x64"),
        (IMAGE_FILE_MACHINE_ARM64, "arm64"),
        (IMAGE_FILE_MACHINE_I386, "x86"),
        (IMAGE_FILE_MACHINE_ARMNT, "arm"),
    ]
    .iter()
    .find(|(code, _)| *code == machine)
    .map(|(_, name)| *name)
}

fn elevated(process: &ProcessHandle) -> Option<bool> {
    let token = open_token(process).ok()?;
    let mut info = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `info` tem o tamanho exato de TOKEN_ELEVATION; o token é válido.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenElevation,
            Some((&mut info as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    }
    .ok()?;
    Some(info.TokenIsElevated != 0)
}

fn priority(process: &ProcessHandle) -> Option<PriorityClass> {
    // SAFETY: o handle é válido; 0 = falha (sem dado), que não está na tabela.
    class_of(unsafe { GetPriorityClass(process.raw()) })
}

/// EcoQoS: `ControlMask` diz se o controle está ativo, `StateMask` se está ligado.
fn efficiency_mode(process: &ProcessHandle) -> Option<bool> {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    // SAFETY: `state` tem o tamanho da estrutura pedida pela classe.
    unsafe {
        GetProcessInformation(
            process.raw(),
            ProcessPowerThrottling,
            (&mut state as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .ok()?;
    let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    Some(state.ControlMask & bit != 0 && state.StateMask & bit != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::identity::own_key;

    #[test]
    fn own_process_reports_image_path_architecture_and_command_line() {
        let found = facts(own_key()).expect("fatos do próprio teste");
        assert!(found.image_path.as_deref().is_some_and(|path| path.ends_with(".exe")));
        assert!(found.architecture.is_some());
        assert!(found.command_line.is_some_and(|line| !line.is_empty()));
        assert!(found.priority.is_some());
    }

    #[test]
    fn stale_key_is_not_found_and_reads_nothing() {
        let real = own_key();
        let stale = ProcessKey { birth: real.birth.wrapping_add(1), ..real };
        assert_eq!(facts(stale), Err(SysError::NotFound));
    }

    #[test]
    fn architecture_names_cover_the_supported_machines() {
        assert_eq!(architecture_name(IMAGE_FILE_MACHINE_AMD64), Some("x64"));
        assert_eq!(architecture_name(IMAGE_FILE_MACHINE(0x1234)), None);
    }
}
