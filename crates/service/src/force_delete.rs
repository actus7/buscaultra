//! Exclusão forçada (permanente) pelo serviço SYSTEM: arranca do sistema o que está em uso.
//! Ordem por caminho: guardas → caminho real (sem `..`, nome curto nem junction) e guardas de
//! novo, com as pastas presas para ninguém trocá-las no meio → (kill) encerrar os donos não críticos → fechar os handles
//! deles → apagar com semântica POSIX (tomando posse se negado) → agendar para o reinício.
//! Lógica pura aqui (guardas e escada); as chamadas ao Windows ficam em `force_delete/win.rs`.

mod win;

pub use win::WinSteps;

use std::path::{Component, Path};

use buscaultra_core::protocol::{ForceOutcome, ForceResult};

/// Caminhos por pedido; mais que isso é recusado.
pub const MAX_PATHS: usize = 50;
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

/// Pasta aberta sem permitir que a renomeiem ou apaguem: enquanto viver, ninguém a troca por um
/// link para desviar a exclusão. `None` só no sistema de arquivos falso dos testes.
pub type Hold = Option<std::fs::File>;

/// Passos da escada, abstraídos para testar a decisão sem tocar no disco.
pub trait Steps {
    /// Caminho real do item (links do meio resolvidos, o do fim não) com a pasta-mãe presa.
    /// `None`: não existe mais.
    fn resolve(&self, path: &str) -> Result<Option<(String, Hold)>, String>;
    /// Pasta de verdade (não link nem junction, que não são seguidos).
    fn is_dir(&self, path: &str) -> bool;
    /// Conteúdo da pasta, que fica presa até o fim da exclusão dele.
    fn children(&self, path: &str) -> Result<(Vec<String>, Hold), String>;
    /// Encerra (se `kill`) e fecha os handles dos processos que seguram `path` (ou o que há dentro).
    /// Falhas aqui não param a escada: o passo seguinte tenta mesmo assim.
    fn release_holders(&self, path: &str, kill: bool);
    fn delete_now(&self, path: &str) -> Result<(), DeleteError>;
    fn take_ownership(&self, path: &str) -> Result<(), String>;
    fn schedule_reboot(&self, path: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteError {
    /// Acesso negado: vale tomar posse e tentar de novo.
    Denied,
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    Removed,
    AtReboot,
}

/// Remove `path` pela escada: (a) handles já foram fechados em `release_holders`, (b) apaga
/// com semântica POSIX (pastas: filhos primeiro), (c) o que ainda falhar vai para o reinício.
pub fn remove(path: &str, kill: bool, steps: &dyn Steps) -> ForceResult {
    steps.release_holders(path, kill);
    match remove_entry(path, steps) {
        Ok(Removal::Removed) => ForceResult::Removed,
        Ok(Removal::AtReboot) => ForceResult::AtReboot,
        Err(reason) => ForceResult::Failed { reason },
    }
}

fn remove_entry(path: &str, steps: &dyn Steps) -> Result<Removal, String> {
    if steps.is_dir(path) {
        let mut rebooting = false;
        let (children, hold) = steps.children(path)?;
        for child in children {
            rebooting |= remove_entry(&child, steps)? == Removal::AtReboot;
        }
        // Solta a pasta: presa, ela mesma não poderia ser apagada.
        drop(hold);
        if rebooting {
            return schedule(path, steps);
        }
    }
    match steps.delete_now(path) {
        Ok(()) => Ok(Removal::Removed),
        Err(DeleteError::Denied) if owned_and_deleted(path, steps) => Ok(Removal::Removed),
        Err(_) => schedule(path, steps),
    }
}

/// Acesso negado: toma posse e tenta apagar de novo.
fn owned_and_deleted(path: &str, steps: &dyn Steps) -> bool {
    steps.take_ownership(path).is_ok() && steps.delete_now(path).is_ok()
}

fn schedule(path: &str, steps: &dyn Steps) -> Result<Removal, String> {
    steps.schedule_reboot(path).map(|()| Removal::AtReboot)
}

/// Um resultado por caminho, na ordem pedida. Recusados nunca chegam à escada.
pub fn run(paths: &[String], kill: bool, guard: &Guard, steps: &dyn Steps) -> Vec<ForceOutcome> {
    paths
        .iter()
        .map(|path| ForceOutcome { path: path.clone(), result: run_one(path, kill, guard, steps) })
        .collect()
}

/// Confere o caminho como veio e de novo depois de resolvido: `C:\x\..\Windows`, `C:/Windows`,
/// `PROGRA~1` e uma junction para o Windows só se revelam no caminho real.
fn run_one(path: &str, kill: bool, guard: &Guard, steps: &dyn Steps) -> ForceResult {
    if let Some(reason) = refusal(path, guard) {
        return ForceResult::Refused { reason: reason.into() };
    }
    match steps.resolve(path) {
        Err(reason) => ForceResult::Failed { reason },
        Ok(None) => ForceResult::Removed,
        Ok(Some((real, _hold))) => match refusal(&real, guard) {
            Some(reason) => ForceResult::Refused { reason: reason.into() },
            None => remove(&real, kill, steps),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};

    fn guard() -> Guard {
        Guard {
            system_root: r"C:\Windows".into(),
            program_files: r"C:\Program Files".into(),
            program_files_x86: r"C:\Program Files (x86)".into(),
            users: r"C:\Users".into(),
            protected: vec![r"C:\Program Files\BuscaUltra".into(), r"C:\ProgramData\BuscaUltra".into()],
            caller_sid: Some("S-1-5-21-1".into()),
        }
    }

    #[test]
    fn refuses_system_windows_apps_and_app_folders() {
        let g = guard();
        assert!(refusal(r"C:\Windows\System32\x.dll", &g).is_some());
        assert!(refusal(r"C:\Windows", &g).is_some());
        assert!(refusal(r"C:\Program Files\WindowsApps\pkg", &g).is_some());
        assert!(refusal(r"C:\Program Files\BuscaUltra\buscaultra.exe", &g).is_some());
        assert!(refusal(r"C:\ProgramData\BuscaUltra\db", &g).is_some());
    }

    #[test]
    fn refuses_parents_of_protected_folders() {
        let g = guard();
        assert!(refusal(r"C:\Program Files", &g).is_some());
        assert!(refusal(r"C:\ProgramData", &g).is_some());
    }

    #[test]
    fn refuses_whole_profiles_program_folders_and_boot_files_but_not_their_contents() {
        let g = guard();
        for path in [r"C:\Users", r"C:\Users\ana", r"C:\Users\ana\", r"C:\Program Files (x86)", r"C:\bootmgr", r"C:\Boot\BCD", r"D:\EFI"] {
            assert!(refusal(path, &g).is_some(), "{path}");
        }
        for path in [r"C:\Users\ana\a.txt", r"C:\Program Files (x86)\App", r"D:\Dados\boot", r"C:\Usersx"] {
            assert!(refusal(path, &g).is_none(), "{path}");
        }
    }

    #[test]
    fn refuses_everything_when_the_windows_folder_is_unknown() {
        assert!(refusal(r"D:\a.txt", &Guard { system_root: String::new(), ..guard() }).is_some());
    }

    #[test]
    fn refuses_a_path_whose_real_location_is_protected() {
        let fs = FakeFs { real: [(r"D:\atalho\System32".to_string(), r"C:\Windows\System32".to_string())].into(), ..Default::default() };
        let out = run(&[r"D:\atalho\System32".into()], true, &guard(), &fs);
        assert!(matches!(out[0].result, ForceResult::Refused { .. }));
        assert!(fs.log.borrow().is_empty(), "nada pode ser tocado");
    }

    #[test]
    fn refuses_volume_root_and_memory_files() {
        let g = guard();
        assert!(refusal(r"C:\", &g).is_some());
        assert!(refusal(r"D:\pagefile.sys", &g).is_some());
        assert!(refusal(r"C:\hiberfil.sys", &g).is_some());
        assert!(refusal(r"C:\swapfile.sys", &g).is_some());
    }

    #[test]
    fn refuses_volume_information_and_other_users_recycle_bin() {
        let g = guard();
        assert!(refusal(r"D:\System Volume Information\x", &g).is_some());
        assert!(refusal(r"C:\$Recycle.Bin\S-1-5-21-2\a.txt", &g).is_some());
        assert!(refusal(r"C:\$Recycle.Bin\S-1-5-21-1\a.txt", &g).is_none());
    }

    #[test]
    fn refuses_relative_and_empty_paths() {
        let g = guard();
        assert!(refusal("", &g).is_some());
        assert!(refusal(r"pasta\x.txt", &g).is_some());
    }

    #[test]
    fn allows_ordinary_user_files() {
        assert!(refusal(r"D:\Dados\relatorio.docx", &guard()).is_none());
        assert!(refusal(r"C:\Users\ana\Downloads\pasta", &guard()).is_none());
    }

    /// Sistema de arquivos falso: `files` tem os arquivos, `dirs` as pastas, `locked` os que
    /// negam o apagar comum, `owned` os que só apagam depois de tomar posse.
    #[derive(Default)]
    struct FakeFs {
        files: BTreeSet<String>,
        dirs: BTreeMap<String, Vec<String>>,
        denied: BTreeSet<String>,
        unownable: BTreeSet<String>,
        /// Caminho pedido -> caminho real, para simular links.
        real: BTreeMap<String, String>,
        broken: BTreeSet<String>,
        log: RefCell<Vec<String>>,
        kills: RefCell<Vec<bool>>,
        rebooted: RefCell<Vec<String>>,
    }

    impl Steps for FakeFs {
        fn resolve(&self, path: &str) -> Result<Option<(String, Hold)>, String> {
            if let Some(real) = self.real.get(path) {
                return Ok(Some((real.clone(), None)));
            }
            let exists = self.files.contains(path) || self.dirs.contains_key(path);
            Ok(exists.then(|| (path.to_string(), None)))
        }
        fn is_dir(&self, path: &str) -> bool {
            self.dirs.contains_key(path)
        }
        fn children(&self, path: &str) -> Result<(Vec<String>, Hold), String> {
            Ok((self.dirs.get(path).cloned().unwrap_or_default(), None))
        }
        fn release_holders(&self, path: &str, kill: bool) {
            self.kills.borrow_mut().push(kill);
            self.log.borrow_mut().push(format!("release {path}"));
        }
        fn delete_now(&self, path: &str) -> Result<(), DeleteError> {
            if self.broken.contains(path) {
                return Err(DeleteError::Other("sharing".into()));
            }
            if self.denied.contains(path) {
                return Err(DeleteError::Denied);
            }
            self.log.borrow_mut().push(format!("delete {path}"));
            Ok(())
        }
        fn take_ownership(&self, path: &str) -> Result<(), String> {
            if self.unownable.contains(path) {
                return Err("sem posse".into());
            }
            self.log.borrow_mut().push(format!("own {path}"));
            Ok(())
        }
        fn schedule_reboot(&self, path: &str) -> Result<(), String> {
            self.rebooted.borrow_mut().push(path.into());
            Ok(())
        }
    }

    #[test]
    fn missing_path_counts_as_removed() {
        let fs = FakeFs::default();
        assert_eq!(run(&[r"D:\nada".into()], false, &guard(), &fs)[0].result, ForceResult::Removed);
    }

    #[test]
    fn plain_file_is_deleted_and_kill_flag_reaches_release() {
        let fs = FakeFs { files: [r"D:\a.bin".to_string()].into(), ..Default::default() };
        assert_eq!(remove(r"D:\a.bin", true, &fs), ForceResult::Removed);
        assert_eq!(*fs.kills.borrow(), vec![true]);
    }

    #[test]
    fn denied_file_takes_ownership_and_still_denied_goes_to_reboot() {
        let fs = FakeFs {
            files: [r"D:\a.bin".to_string()].into(),
            denied: [r"D:\a.bin".to_string()].into(),
            ..Default::default()
        };
        // Posse tomada, mas o segundo apagar continua negado: vai para o reinício.
        assert_eq!(remove(r"D:\a.bin", false, &fs), ForceResult::AtReboot);
        assert!(fs.log.borrow().iter().any(|l| l == r"own D:\a.bin"));
    }

    #[test]
    fn locked_file_goes_to_reboot_when_delete_keeps_failing() {
        let fs = FakeFs {
            files: [r"D:\a.bin".to_string()].into(),
            broken: [r"D:\a.bin".to_string()].into(),
            ..Default::default()
        };
        assert_eq!(remove(r"D:\a.bin", false, &fs), ForceResult::AtReboot);
        assert_eq!(*fs.rebooted.borrow(), vec![r"D:\a.bin".to_string()]);
    }

    #[test]
    fn failed_ownership_still_schedules_reboot() {
        let fs = FakeFs {
            files: [r"D:\a.bin".to_string()].into(),
            denied: [r"D:\a.bin".to_string()].into(),
            unownable: [r"D:\a.bin".to_string()].into(),
            ..Default::default()
        };
        assert_eq!(remove(r"D:\a.bin", false, &fs), ForceResult::AtReboot);
    }

    #[test]
    fn folder_is_emptied_before_itself_and_rebooting_child_keeps_folder_for_reboot() {
        let fs = FakeFs {
            files: [r"D:\p\a.bin".to_string(), r"D:\p\b.bin".to_string()].into(),
            dirs: [(r"D:\p".to_string(), vec![r"D:\p\a.bin".to_string(), r"D:\p\b.bin".to_string()])].into(),
            broken: [r"D:\p\b.bin".to_string()].into(),
            ..Default::default()
        };
        assert_eq!(remove(r"D:\p", false, &fs), ForceResult::AtReboot);
        assert!(fs.log.borrow().iter().any(|l| l == r"delete D:\p\a.bin"));
        // O filho preso vai para o reinício, e a pasta (que ainda o contém) junto.
        assert_eq!(*fs.rebooted.borrow(), vec![r"D:\p\b.bin".to_string(), r"D:\p".to_string()]);
    }

    #[test]
    fn run_refuses_guarded_paths_without_touching_the_disk() {
        let fs = FakeFs::default();
        let out = run(&[r"C:\Windows\x.dll".into(), r"C:\".into()], false, &guard(), &fs);
        assert!(out.iter().all(|o| matches!(o.result, ForceResult::Refused { .. })));
        assert!(fs.log.borrow().is_empty());
    }
}
