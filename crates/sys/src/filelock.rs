//! "Quem está usando este arquivo" (time ARQUIVOS). Duas fontes: o Restart Manager (rápido, sem
//! varredura) e o helper `buscaultra-handles`, que varre handles num processo filho matável.

mod rm;
mod run;
pub mod wire;

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::SysError;
use crate::process::ProcessKey;

/// Nome do helper de handles, instalado ao lado do BuscaUltra.exe.
pub const HELPER_EXE: &str = "buscaultra-handles.exe";
/// Prazo da varredura de handles. Passou disso, o helper é morto e o resultado fica parcial.
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(15);

/// Como o processo foi encontrado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detection {
    /// Restart Manager (rápido, sem risco).
    RestartManager,
    /// Varredura de handles no processo helper `buscaultra-handles`.
    HandleScan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    /// Horário de criação (FILETIME): PID sozinho não basta, o Windows reutiliza PIDs.
    pub birth: u64,
    pub name: String,
    pub image_path: Option<PathBuf>,
    pub via: Detection,
}

impl Holder {
    /// Chave para as ações de processo (`sys::actions`), que conferem PID e horário.
    pub fn key(&self) -> ProcessKey {
        ProcessKey {
            pid: self.pid,
            birth: self.birth,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub holders: Vec<Holder>,
    /// Processos que não puderam ser consultados (sem administrador ou protegidos).
    pub denied: usize,
    /// A varredura não terminou (prazo estourado ou helper falhou): a lista pode estar incompleta.
    pub incomplete: bool,
    /// Pasta com mais arquivos que o limite: só parte foi verificada.
    pub truncated: bool,
    /// O helper `buscaultra-handles.exe` não está ao lado do BuscaUltra.
    pub helper_missing: bool,
}

/// Lista quem segura `path` (arquivo ou pasta). Pasta: recursão limitada.
/// Bloqueia enquanto a varredura roda: chame numa thread própria.
pub fn who_uses(path: &Path) -> Result<Report, SysError> {
    let found = rm::holders(path)?;
    let mut report = Report {
        truncated: found.truncated,
        denied: found.unchecked,
        ..Report::default()
    };
    let mut holders = found.holders;
    match helper_beside_exe() {
        None => report.helper_missing = true,
        Some(helper) => {
            let scan = run::scan(&helper, path, SCAN_TIMEOUT)?;
            report.denied += scan.denied;
            report.incomplete = !scan.done;
            holders = merge(holders, scan.hits);
        }
    }
    holders.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.pid.cmp(&b.pid))
    });
    report.holders = holders;
    Ok(report)
}

/// Caminho do helper ao lado do executável atual, se existir.
pub fn helper_beside_exe() -> Option<PathBuf> {
    let helper = std::env::current_exe().ok()?.parent()?.join(HELPER_EXE);
    helper.is_file().then_some(helper)
}

/// Junta as duas fontes: o que o Restart Manager já achou (nome melhor) fica, a varredura só
/// acrescenta processos novos (mesmo PID e horário são o mesmo processo).
fn merge(mut holders: Vec<Holder>, hits: Vec<wire::Line>) -> Vec<Holder> {
    for line in hits {
        let wire::Line::Hit {
            pid, birth, image, ..
        } = line
        else {
            continue;
        };
        if holders.iter().any(|h| h.pid == pid && h.birth == birth) {
            continue;
        }
        let image = PathBuf::from(&image);
        let name = image
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        holders.push(Holder {
            pid,
            birth,
            name,
            image_path: Some(image),
            via: Detection::HandleScan,
        });
    }
    holders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(pid: u32, birth: u64, image: &str) -> wire::Line {
        wire::Line::Hit {
            pid,
            birth,
            image: image.into(),
            file: String::new(),
            count: 1,
        }
    }

    #[test]
    fn scan_adds_only_processes_the_restart_manager_missed() {
        let rm = vec![Holder {
            pid: 10,
            birth: 1,
            name: "Nome amigável".into(),
            image_path: None,
            via: Detection::RestartManager,
        }];
        let merged = merge(
            rm,
            vec![hit(10, 1, r"C:\a\x.exe"), hit(20, 2, r"C:\b\y.exe")],
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name, "Nome amigável");
        assert_eq!(merged[1].name, "y.exe");
        assert_eq!(merged[1].via, Detection::HandleScan);
    }

    #[test]
    fn reused_pid_with_another_birth_is_a_different_process() {
        let rm = vec![Holder {
            pid: 10,
            birth: 1,
            name: "antigo".into(),
            image_path: None,
            via: Detection::RestartManager,
        }];
        let merged = merge(rm, vec![hit(10, 2, r"C:\c\z.exe")]);
        assert_eq!(merged.len(), 2);
    }
}
