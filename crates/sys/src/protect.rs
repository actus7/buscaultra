//! Caminhos que nenhuma ação de arquivo pode apagar ou tirar do lugar (Windows, perfis, programas,
//! inicialização e o próprio BuscaUltra). Usado pela exclusão forçada do serviço e pelas ações do MCP.

use std::path::{Component, Path, PathBuf};

/// Limite do Windows para caminhos longos.
const MAX_PATH_CHARS: usize = 32_767;
/// Arquivos de memória virtual do sistema: apagar derruba o Windows.
const RESERVED_FILES: [&str; 3] = ["pagefile.sys", "hiberfil.sys", "swapfile.sys"];
/// Itens da raiz de um volume sem os quais o Windows não inicia ou não se recupera.
const BOOT_ENTRIES: [&str; 5] = ["bootmgr", "bootnxt", "boot", "efi", "recovery"];
const VOLUME_DIR: &str = "system volume information";
const RECYCLE_BIN: &str = "$recycle.bin";
const APP_DATA_DIR: &str = "BuscaUltra";

/// Pastas que a exclusão forçada não toca: o caminho não pode estar dentro delas nem conter
/// nenhuma delas. Montado a partir do ambiente e da instalação, e o SID de quem pediu.
pub struct Guard {
    pub system_root: String,
    pub program_files: String,
    pub program_files_x86: String,
    /// Pasta dos perfis (`C:\Users`): ela e a raiz de cada perfil são recusadas, o conteúdo não.
    pub users: String,
    pub protected: Vec<String>,
    pub caller_sid: Option<String>,
}

impl Guard {
    /// Pastas de `%SystemRoot%`, `%ProgramFiles%`, da instalação e de `%ProgramData%\BuscaUltra`.
    pub fn new(install_dir: Option<&Path>, caller_sid: Option<String>) -> Self {
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let mut protected = Vec::new();
        if let Some(dir) = install_dir {
            protected.push(dir.display().to_string());
        }
        protected.push(format!("{}\\{APP_DATA_DIR}", env("ProgramData")));
        Self {
            system_root: env("SystemRoot"),
            program_files: env("ProgramFiles"),
            program_files_x86: env("ProgramFiles(x86)"),
            users: format!("{}\\Users", env("SystemDrive")),
            protected,
            caller_sid,
        }
    }
}

/// Minúsculo, sem barra final: comparação de caminhos do Windows.
fn norm(path: &str) -> String {
    path.trim_end_matches('\\').to_lowercase()
}

/// `path` é `base` ou está dentro dele (fronteira de componente).
fn under(path: &str, base: &str) -> bool {
    path == base || path.strip_prefix(base).is_some_and(|rest| rest.starts_with('\\'))
}

/// Um dos dois contém o outro: apagar `path` levaria a pasta protegida junto (ou está dentro dela).
fn overlaps(path: &str, base: &str) -> bool {
    under(path, base) || under(base, path)
}

fn is_volume_root(path: &Path) -> bool {
    !path.components().any(|c| matches!(c, Component::Normal(_)))
}

/// Motivo da recusa, ou `None` quando o caminho pode ser excluído à força.
pub fn refusal(path: &str, guard: &Guard) -> Option<&'static str> {
    if path.is_empty() || path.len() > MAX_PATH_CHARS || !Path::new(path).is_absolute() {
        return Some("Caminho inválido.");
    }
    if is_volume_root(Path::new(path)) {
        return Some("Raiz de volume não pode ser excluída.");
    }
    if guard.system_root.is_empty() {
        return Some("Não foi possível identificar a pasta do Windows.");
    }
    let p = norm(path);
    let users = norm(&guard.users);
    if under(&users, &p) || p.rsplit_once('\\').is_some_and(|(parent, _)| parent == users) {
        return Some("Pasta de perfis de usuário: não pode ser excluída inteira.");
    }
    if under(&norm(&guard.program_files_x86), &p) {
        return Some("Pasta de programas: não pode ser excluída inteira.");
    }
    let windows_apps = format!("{}\\windowsapps", norm(&guard.program_files));
    if overlaps(&p, &norm(&guard.system_root)) {
        return Some("Arquivo do Windows: não pode ser excluído.");
    }
    if overlaps(&p, &windows_apps) {
        return Some("Pacote do Windows Store (WindowsApps): não pode ser excluído.");
    }
    if guard.protected.iter().any(|base| overlaps(&p, &norm(base))) {
        return Some("Pasta do BuscaUltra ou que a contém: não pode ser excluída.");
    }
    if let Some(reason) = special_entry(path, guard) {
        return Some(reason);
    }
    None
}

/// Regras por nome: volume do sistema, lixeira de outro usuário e arquivos de memória.
fn special_entry(path: &str, guard: &Guard) -> Option<&'static str> {
    let parts: Vec<String> = Path::new(path)
        .components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    if parts.iter().any(|p| p == VOLUME_DIR) {
        return Some("Volume do sistema (System Volume Information): não pode ser excluído.");
    }
    if let Some(i) = parts.iter().position(|p| p == RECYCLE_BIN) {
        let owner = parts.get(i + 1).map(String::as_str);
        let mine = guard.caller_sid.as_deref().is_some_and(|sid| owner == Some(sid.to_lowercase().as_str()));
        if !mine {
            return Some("Lixeira de outro usuário: não pode ser excluída.");
        }
    }
    if parts.first().is_some_and(|p| BOOT_ENTRIES.contains(&p.as_str())) {
        return Some("Arquivo de inicialização do Windows: não pode ser excluído.");
    }
    let name = parts.last().map(String::as_str).unwrap_or_default();
    RESERVED_FILES.contains(&name).then_some("Arquivo de memória do sistema: não pode ser excluído.")
}

/// Confere o caminho como veio e o caminho real: `C:\x\..\Windows`, `PROGRA~1` e uma junction no
/// meio só se revelam depois de resolvidos. O link do fim não é seguido: a ação age sobre ele.
pub fn check(path: &str, guard: &Guard) -> Result<(), String> {
    let refuse = |p: &str| refusal(p, guard).map_or(Ok(()), |reason| Err(format!("{reason} ({p})")));
    refuse(path)?;
    match real_path(Path::new(path)) {
        Some(real) => refuse(&real),
        None => Err(format!("Não foi possível conferir o caminho ({path}).")),
    }
}

/// Caminho sem `..`, nomes curtos nem links no meio. Item que ainda não existe: vale a pasta-mãe.
fn real_path(path: &Path) -> Option<String> {
    let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let real: PathBuf = if path.exists() && !is_link {
        path.canonicalize().ok()?
    } else {
        path.parent()?.canonicalize().ok()?.join(path.file_name()?)
    };
    let text = real.to_str()?;
    Some(match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(text).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_folder_is_found_through_dots_and_junctions() {
        let guard = Guard::new(None, None);
        let dir = std::env::temp_dir().join(format!("buscaultra-protect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let windows = guard.system_root.clone();
        let (drive, name) = windows.rsplit_once('\\').unwrap();
        let dotted = format!(r"{drive}\Users\..\{name}");
        assert!(check(&dotted, &guard).is_err(), "{dotted}");
        let link = dir.join("atalho");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&windows).output().unwrap();
        assert!(made.status.success());
        assert!(check(link.join("System32").to_str().unwrap(), &guard).is_err(), "dentro da junction é o Windows");
        assert!(check(link.to_str().unwrap(), &guard).is_ok(), "a junction em si pode sair");
        assert!(check(dir.join("novo.txt").to_str().unwrap(), &guard).is_ok(), "item que ainda não existe");
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
