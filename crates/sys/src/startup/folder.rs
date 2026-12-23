//! Pasta Inicializar (usuário e todos os usuários). Atalhos `.lnk` mostram o alvo e os argumentos.

use std::fs;
use std::path::{Path, PathBuf};

use windows::core::Interface;
use windows::core::PCWSTR;
use windows::Win32::System::Com::STGM_READ;
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use super::registry::{is_enabled, FOLDER_SUBKEY};
use super::{wide, StartupEntry, StartupSource};

const STARTUP_SUBDIR: &str = r"Microsoft\Windows\Start Menu\Programs\Startup";
/// Caminho de texto usado por atalhos (alvo e argumentos), com folga para caminhos longos.
const LINK_CHARS: usize = 1_024;
const DESKTOP_INI: &str = "desktop.ini";

/// Pasta Inicializar do usuário (`APPDATA`) ou de todos os usuários (`ProgramData`).
pub(super) fn dir(all_users: bool) -> Option<PathBuf> {
    let root = if all_users { "ProgramData" } else { "APPDATA" };
    std::env::var_os(root).map(|root| PathBuf::from(root).join(STARTUP_SUBDIR))
}

/// Arquivos da pasta. O nome guarda a extensão, como o StartupApproved espera.
pub(super) fn entries(all_users: bool) -> Vec<StartupEntry> {
    let Some(dir) = dir(all_users) else {
        return Vec::new();
    };
    let Ok(read) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    read.flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .filter(|entry| !entry.file_name().eq_ignore_ascii_case(DESKTOP_INI))
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let command = command_of(&entry.path());
            let enabled = is_enabled(all_users, FOLDER_SUBKEY, &name);
            StartupEntry {
                name,
                command,
                source: StartupSource::StartupFolder { all_users },
                enabled,
            }
        })
        .collect()
}

/// Comando de um arquivo: o alvo do atalho (com argumentos), ou o próprio caminho.
fn command_of(path: &Path) -> String {
    let is_link = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
    let target = if is_link { shortcut(path) } else { None };
    target.unwrap_or_else(|| path.display().to_string())
}

/// Alvo e argumentos de um atalho `.lnk`; `None` se o COM ou o arquivo não puderem ser lidos.
fn shortcut(path: &Path) -> Option<String> {
    // SAFETY: classe e interface de atalho do shell; o objeto é liberado ao sair (windows-rs).
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file = wide(&path.display().to_string());
    // SAFETY: caminho terminado em nulo, vivo na chamada.
    let persist: IPersistFile = link.cast().ok()?;
    unsafe { persist.Load(PCWSTR(file.as_ptr()), STGM_READ) }.ok()?;
    let mut target = vec![0u16; LINK_CHARS];
    // SAFETY: buffer com o tamanho informado; sem dados de localizar (ponteiro nulo).
    unsafe { link.GetPath(&mut target, std::ptr::null_mut(), 0) }.ok()?;
    let mut args = vec![0u16; LINK_CHARS];
    // SAFETY: buffer com o tamanho informado.
    unsafe { link.GetArguments(&mut args) }.ok()?;
    let target = text_of(&target);
    if target.is_empty() {
        return None;
    }
    let args = text_of(&args);
    Some(if args.is_empty() {
        target
    } else {
        format!("{target} {args}")
    })
}

/// Texto UTF-16 até o primeiro nulo.
fn text_of(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("buscaultra-startup-{tag}-{nanos}"));
        fs::create_dir_all(&dir).expect("cria a pasta de teste");
        dir
    }

    #[test]
    fn plain_file_command_is_its_own_path() {
        let dir = temp_dir("comando");
        let file = dir.join("ajuda.cmd");
        fs::write(&file, "@echo off").expect("escreve o arquivo de teste");
        assert_eq!(command_of(&file), file.display().to_string());
        fs::remove_dir_all(&dir).expect("remove a pasta de teste");
    }

    #[test]
    fn broken_shortcut_falls_back_to_its_path() {
        let dir = temp_dir("lnk");
        let file = dir.join("quebrado.lnk");
        fs::write(&file, b"nao e um atalho").expect("escreve o arquivo de teste");
        // COM precisa estar ativo, senão `shortcut()` nunca é exercitado.
        let _com = crate::startup::ComGuard::enter();
        assert!(shortcut(&file).is_none(), "o atalho quebrado deve falhar em Load");
        assert_eq!(command_of(&file), file.display().to_string());
        fs::remove_dir_all(&dir).expect("remove a pasta de teste");
    }

    #[test]
    fn text_stops_at_the_first_nul() {
        let units: Vec<u16> = "ab\0cd".encode_utf16().collect();
        assert_eq!(text_of(&units), "ab");
    }
}
