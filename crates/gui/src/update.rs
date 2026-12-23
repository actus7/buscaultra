//! Atualização automática pelas releases do GitHub.
//!
//! Uma thread verifica a última release ao abrir (depois de alguns segundos) e
//! a cada 30 minutos. Com versão nova, a interface mostra o botão Atualizar: ele
//! baixa o instalador e o executa em modo silencioso (`/S /RELAUNCH`), que
//! reabre o BuscaUltra já atualizado. O HTTPS fica com o `curl.exe` do Windows.
//! O instalador só roda se o SHA-256 bater com o `SHA256SUMS.txt` da mesma release, e fica
//! aberto sem permitir escrita da conferência até a execução: a pasta temporária é gravável por
//! qualquer programa do usuário, e o instalador roda como administrador.

use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const LATEST: &str = "https://api.github.com/repos/actus7/buscaultra/releases/latest";
/// Intervalo entre verificações automáticas.
pub const INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Primeira verificação: depois que a janela e o índice já subiram.
const FIRST_CHECK: Duration = Duration::from_secs(10);
const CHECK_TIMEOUT_S: &str = "20";
const DOWNLOAD_TIMEOUT_S: &str = "900";
/// Sufixo do instalador nas releases (`BuscaUltra_1.2.0_x64-setup.exe`).
const ASSET_SUFFIX: &str = "_x64-setup.exe";
const SUMS_ASSET: &str = "SHA256SUMS.txt";
const FILE_SHARE_READ: u32 = 0x1;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Endereço do `SHA256SUMS.txt` da mesma release.
    pub sums_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// Instalador aberto: o aplicativo deve fechar para ele trabalhar.
    Installing,
}

/// O que a interface mostra.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub phase: Phase,
    /// Versão mais nova que a instalada, se houver.
    pub available: Option<Release>,
    /// Hora da última verificação bem-sucedida ("15:04").
    pub checked_at: Option<String>,
    /// Erro da última ação pedida pelo usuário.
    pub error: Option<String>,
}

/// Altera o estado compartilhado e acorda a interface.
type SetStatus<'a> = dyn Fn(&dyn Fn(&mut Status)) + 'a;

enum Cmd {
    Check,
    Install,
    SetAuto(bool),
}

pub struct Updater {
    cmds: Sender<Cmd>,
    status: Arc<Mutex<Status>>,
}

impl Updater {
    pub fn spawn(ctx: egui::Context, auto: bool) -> Self {
        let (cmds, rx) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        let _ = std::thread::Builder::new().name("atualizacao".into()).spawn(move || {
            let set = |f: &dyn Fn(&mut Status)| {
                f(&mut shared.lock().unwrap_or_else(|p| p.into_inner()));
                ctx.request_repaint();
            };
            let mut auto = auto;
            let mut next = Instant::now() + FIRST_CHECK;
            loop {
                let wait = if auto { next.saturating_duration_since(Instant::now()) } else { INTERVAL };
                let manual = match rx.recv_timeout(wait) {
                    Ok(Cmd::SetAuto(on)) => {
                        auto = on;
                        continue;
                    }
                    Ok(Cmd::Install) => {
                        install(&shared, &set);
                        continue;
                    }
                    Ok(Cmd::Check) => true,
                    Err(RecvTimeoutError::Timeout) if auto => false,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                check(manual, &set);
                next = Instant::now() + INTERVAL;
            }
        });
        Self { cmds, status }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn check_now(&self) {
        let _ = self.cmds.send(Cmd::Check);
    }

    pub fn install(&self) {
        let _ = self.cmds.send(Cmd::Install);
    }

    pub fn set_auto(&self, on: bool) {
        let _ = self.cmds.send(Cmd::SetAuto(on));
    }
}

fn check(manual: bool, set: &SetStatus) {
    set(&|s| {
        s.phase = Phase::Checking;
        s.error = None;
    });
    let found = latest().map(|r| newer(&r.version, env!("CARGO_PKG_VERSION")).then_some(r));
    let now = jiff::Zoned::now().strftime("%H:%M").to_string();
    set(&|s| {
        s.phase = Phase::Idle;
        match &found {
            Ok(r) => {
                s.available = r.clone();
                s.checked_at = Some(now.clone());
            }
            // Falha na verificação automática (sem rede, limite da API): tenta na próxima.
            Err(e) if manual => s.error = Some(e.clone()),
            Err(_) => {}
        }
    });
}

fn install(shared: &Mutex<Status>, set: &SetStatus) {
    let Some(release) = shared.lock().unwrap_or_else(|p| p.into_inner()).available.clone() else { return };
    set(&|s| {
        s.phase = Phase::Downloading;
        s.error = None;
    });
    let result = download(&release).and_then(|(path, locked)| {
        crate::shell::run_elevated(&path.to_string_lossy(), "/S /RELAUNCH")?;
        // O instalador relê o próprio arquivo ao começar: segue travado até este aplicativo fechar.
        std::mem::forget(locked);
        Ok(())
    });
    set(&|s| match &result {
        Ok(()) => s.phase = Phase::Installing,
        Err(e) => {
            s.phase = Phase::Idle;
            s.error = Some(e.clone());
        }
    });
}

fn curl() -> Command {
    let exe = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join(r"System32\curl.exe");
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn latest() -> Result<Release, String> {
    let out = curl()
        .args(["-fsSL", "--max-time", CHECK_TIMEOUT_S, "-H", "Accept: application/vnd.github+json"])
        .args(["-H", &format!("User-Agent: BuscaUltra/{}", env!("CARGO_PKG_VERSION")), LATEST])
        .output()
        .map_err(|e| format!("Não foi possível verificar atualizações ({e})"))?;
    if !out.status.success() {
        return Err("Não foi possível verificar atualizações. Confira a conexão com a internet.".into());
    }
    parse_release(&out.stdout)
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

fn parse_release(json: &[u8]) -> Result<Release, String> {
    let r: GhRelease = serde_json::from_slice(json).map_err(|e| format!("Resposta inesperada do GitHub ({e})"))?;
    let find = |wanted: &dyn Fn(&str) -> bool| r.assets.iter().find(|a| wanted(&a.name));
    let asset = find(&|n| n.ends_with(ASSET_SUFFIX)).ok_or("A última versão ainda não tem instalador.")?;
    let sums = find(&|n| n == SUMS_ASSET).ok_or("A última versão ainda não tem o arquivo de conferência.")?;
    Ok(Release {
        version: r.tag_name.trim_start_matches('v').to_string(),
        name: asset.name.clone(),
        url: asset.browser_download_url.clone(),
        size: asset.size,
        sums_url: sums.browser_download_url.clone(),
    })
}

/// `a` é mais nova que `b` ("1.10.0" > "1.9.2")?
fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| v.split(['.', '-', '+']).take(3).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(a) > parse(b)
}

const DOWNLOAD_FAILED: &str = "O download da atualização falhou. Tente de novo.";

/// Baixa e confere o instalador. O arquivo volta aberto e travado contra escrita e exclusão.
fn download(r: &Release) -> Result<(PathBuf, File), String> {
    let trusted = |url: &str| url.starts_with("https://github.com/");
    if r.name.contains(['/', '\\']) || !trusted(&r.url) || !trusted(&r.sums_url) {
        return Err("Endereço de atualização inválido".into());
    }
    let expected = expected_hash(&r.sums_url, &r.name)?;
    let dir = std::env::temp_dir().join("BuscaUltra-atualizacao");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Não foi possível preparar o download ({e})"))?;
    let path = dir.join(&r.name);
    let ok = curl()
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-time", DOWNLOAD_TIMEOUT_S, "-o"])
        .arg(&path)
        .arg(&r.url)
        .status()
        .map_err(|e| format!("Não foi possível baixar a atualização ({e})"))?
        .success();
    let checked = if ok { open_verified(&path, r.size, &expected) } else { Err(DOWNLOAD_FAILED.into()) };
    checked.map(|file| (path.clone(), file)).inspect_err(|_| {
        let _ = std::fs::remove_file(&path);
    })
}

fn expected_hash(url: &str, name: &str) -> Result<String, String> {
    let out = curl()
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-time", CHECK_TIMEOUT_S, url])
        .output()
        .map_err(|e| format!("Não foi possível baixar a atualização ({e})"))?;
    if !out.status.success() {
        return Err(DOWNLOAD_FAILED.into());
    }
    hash_in(&String::from_utf8_lossy(&out.stdout), name).ok_or_else(|| "A conferência da atualização não foi encontrada.".into())
}

/// SHA-256 de `name` num arquivo no formato do `sha256sum` ("<hash>  <nome>").
fn hash_in(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let is_hash = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (is_hash && file.trim_start().trim_start_matches('*') == name).then(|| hash.to_ascii_lowercase())
    })
}

/// Trava o arquivo e só então confere tamanho e hash: o que foi conferido é o que vai rodar.
fn open_verified(path: &Path, size: u64, expected: &str) -> Result<File, String> {
    let read = |e: std::io::Error| format!("Não foi possível conferir a atualização ({e})");
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path).map_err(read)?;
    if file.metadata().map_err(read)?.len() != size {
        return Err(DOWNLOAD_FAILED.into());
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf).map_err(read)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let found: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if found != expected {
        return Err("A atualização baixada não confere com a publicada e foi descartada.".into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_numerically() {
        assert!(newer("1.10.0", "1.9.2"));
        assert!(newer("2.0.0", "1.99.99"));
        assert!(!newer("1.1.0", "1.1.0"));
        assert!(!newer("1.0.9", "1.1.0"));
    }

    #[test]
    fn picks_the_installer_asset() {
        let json = br#"{"tag_name":"v1.2.0","assets":[
            {"name":"SHA256SUMS.txt","browser_download_url":"https://github.com/x/SHA256SUMS.txt","size":90},
            {"name":"BuscaUltra_1.2.0_x64-setup.exe","browser_download_url":"https://github.com/x/setup.exe","size":4096}]}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, "1.2.0");
        assert_eq!(r.name, "BuscaUltra_1.2.0_x64-setup.exe");
        assert_eq!(r.size, 4096);
        assert_eq!(r.sums_url, "https://github.com/x/SHA256SUMS.txt");
        assert!(parse_release(br#"{"tag_name":"v1.2.0","assets":[]}"#).is_err());
        let no_sums = br#"{"tag_name":"v1.2.0","assets":[{"name":"BuscaUltra_1.2.0_x64-setup.exe","browser_download_url":"https://github.com/x/s.exe","size":1}]}"#;
        assert!(parse_release(no_sums).is_err(), "sem conferência não há atualização");
    }

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn finds_the_hash_of_the_exact_file_name() {
        let sums = format!("{}  outro.exe\r\n{}  setup.exe\r\n", "0".repeat(64), ABC.to_uppercase());
        assert_eq!(hash_in(&sums, "setup.exe").as_deref(), Some(ABC));
        assert_eq!(hash_in(&sums, "up.exe"), None);
        assert_eq!(hash_in("abc  setup.exe", "setup.exe"), None, "hash curto");
    }

    #[test]
    fn tampered_installer_is_rejected_and_a_good_one_stays_locked() {
        let path = std::env::temp_dir().join(format!("buscaultra-atualizacao-{}.tmp", std::process::id()));
        std::fs::write(&path, b"abd").unwrap();
        assert!(open_verified(&path, 3, ABC).is_err(), "mesmo tamanho, conteúdo trocado");
        std::fs::write(&path, b"abc").unwrap();
        assert!(open_verified(&path, 4, ABC).is_err(), "tamanho diferente");
        let locked = open_verified(&path, 3, ABC).unwrap();
        assert!(std::fs::write(&path, b"xyz").is_err(), "travado: não pode ser trocado");
        assert!(std::fs::remove_file(&path).is_err());
        drop(locked);
        std::fs::remove_file(&path).unwrap();
    }
}
