//! Instalação do PawnIO por ação explícita do dono: baixa o instalador oficial com URL e
//! SHA-256 fixados em `vendor/pawnio/installer.json`, confere e executa em modo silencioso.
//! Este código não é executado em desenvolvimento nem em testes.
//! A conferência é feita no mesmo handle que a execução usa (ver `download_and_run`).

use std::fs;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use buscaultra_core::config::ServiceConfig;
use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use serde::Deserialize;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use super::modules::hex_sha256;

const INSTALLER: &str = include_str!("../../vendor/pawnio/installer.json");
const SETUP_FILE: &str = "PawnIO_setup.exe";
const INSTALL_ARGS: [&str; 2] = ["-install", "-silent"];
/// `CREATE_NO_WINDOW`: o instalador não abre janela.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Tempo máximo do download e da instalação.
const DOWNLOAD_TIMEOUT_SECS: &str = "120";

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Installer {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// Lê o `installer.json` embutido e recusa qualquer valor que não seja HTTPS e SHA-256 válido.
fn pinned_installer() -> Result<Installer, ActionError> {
    parse_installer(INSTALLER)
}

fn parse_installer(text: &str) -> Result<Installer, ActionError> {
    let installer: Installer = serde_json::from_str(text).map_err(|error| {
        failed(format!("instalador do PawnIO inválido: {error}"))
    })?;
    if !installer.url.starts_with("https://")
        || installer.size == 0
        || installer.sha256.len() != 64
        || !installer.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(failed("instalador do PawnIO fora do esperado".into()));
    }
    Ok(installer)
}

/// Confere tamanho e SHA-256 do arquivo baixado antes de executá-lo.
fn verify_package(bytes: &[u8], pinned: &Installer) -> Result<(), ActionError> {
    if bytes.len() as u64 != pinned.size {
        return Err(failed("tamanho do instalador do PawnIO não confere".into()));
    }
    if hex_sha256(bytes) != pinned.sha256.to_ascii_lowercase() {
        return Err(failed("SHA-256 do instalador do PawnIO não confere".into()));
    }
    Ok(())
}

/// Baixa, confere e executa o instalador oficial do PawnIO em modo silencioso.
pub fn install() -> Result<(), ActionError> {
    let pinned = pinned_installer()?;
    let dir = fresh_dir()?;
    let setup = dir.join(SETUP_FILE);
    let result = download_and_run(&pinned, &dir, &setup);
    // Limpeza best effort: o diretório é só do instalador e falhar aqui não muda o resultado.
    let _ = fs::remove_dir_all(&dir);
    result
}

fn download_and_run(pinned: &Installer, dir: &Path, setup: &Path) -> Result<(), ActionError> {
    download(&pinned.url, setup)?;
    // O handle fica aberto até o fim da execução: sem FILE_SHARE_WRITE/DELETE ninguém troca o
    // arquivo entre a conferência do hash e a execução.
    let mut locked = open_locked(setup)?;
    let mut bytes = Vec::new();
    locked
        .read_to_end(&mut bytes)
        .map_err(|error| failed(format!("ler instalador: {error}")))?;
    verify_package(&bytes, pinned)?;
    drop(bytes);
    run_silent(setup, dir)
}

/// Abre o instalador só para leitura e compartilhando apenas a leitura.
fn open_locked(path: &Path) -> Result<fs::File, ActionError> {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|error| failed(format!("abrir instalador: {error}")))
}

/// Pasta nova e vazia dentro da pasta de dados do serviço (ACL só para SYSTEM e Administradores).
/// Falha se já existir, para nunca reaproveitar conteúdo.
fn fresh_dir() -> Result<PathBuf, ActionError> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let dir = ServiceConfig::dir().join(format!("instalador-pawnio-{stamp}"));
    fs::create_dir(&dir).map_err(|error| failed(format!("criar pasta de instalação: {error}")))?;
    Ok(dir)
}

/// Usa o `curl.exe` do Windows com argumentos fixos. A URL vem só de `installer.json`.
fn download(url: &str, target: &Path) -> Result<(), ActionError> {
    let curl = system_root().join("System32").join("curl.exe");
    let status = Command::new(curl)
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            DOWNLOAD_TIMEOUT_SECS,
            "--output",
        ])
        .arg(target)
        .arg(url)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| failed(format!("baixar instalador: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(failed(format!("download do instalador falhou: {status}")))
    }
}

fn run_silent(setup: &Path, dir: &Path) -> Result<(), ActionError> {
    let status = Command::new(setup)
        .args(INSTALL_ARGS)
        .current_dir(dir)
        .env("TEMP", dir)
        .env("TMP", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| failed(format!("executar instalador: {error}")))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => Err(failed(format!("instalador do PawnIO saiu com código {code}"))),
        None => Err(failed("instalador do PawnIO terminou sem código".into())),
    }
}

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

fn failed(detail: String) -> ActionError {
    ActionError::new(ActionErrorKind::Failed, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned_for(bytes: &[u8]) -> Installer {
        Installer {
            url: "https://example.invalid/PawnIO_setup.exe".into(),
            size: bytes.len() as u64,
            sha256: hex_sha256(bytes),
        }
    }

    #[test]
    fn pinned_installer_is_https_with_full_length_digest() {
        let installer = pinned_installer().expect("installer.json válido");
        assert!(installer.url.starts_with("https://"));
        assert_eq!(installer.sha256.len(), 64);
        assert!(installer.size > 0);
    }

    #[test]
    fn package_with_matching_size_and_digest_is_accepted() {
        let bytes = b"instalador de teste";
        assert!(verify_package(bytes, &pinned_for(bytes)).is_ok());
    }

    #[test]
    fn altered_package_is_refused_by_digest() {
        let bytes = b"instalador de teste";
        let pinned = pinned_for(bytes);
        assert!(verify_package(b"instalador de tesTe", &pinned).is_err());
    }

    #[test]
    fn package_of_another_size_is_refused_before_hashing() {
        let bytes = b"abc";
        let mut pinned = pinned_for(bytes);
        pinned.size += 1;
        assert!(verify_package(bytes, &pinned).is_err());
    }

    #[test]
    fn non_https_or_malformed_pins_are_refused() {
        let http = r#"{"url":"http://x/a.exe","size":1,"sha256":"00"}"#;
        assert!(parse_installer(http).is_err());
        let short = r#"{"url":"https://x/a.exe","size":1,"sha256":"00"}"#;
        assert!(parse_installer(short).is_err());
    }
}
