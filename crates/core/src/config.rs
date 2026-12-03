//! Configuração do serviço (`%ProgramData%\BuscaUltra\config.json`).

use std::path::PathBuf;
use std::io::Write;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ServiceConfig {
    /// Unidades que NÃO devem ser indexadas (ex.: `["D:"]`).
    pub excluded_drives: Vec<String>,
    /// Indexar pendrives e HDs externos.
    pub include_removable: bool,
    /// Pastas extras (ex.: compartilhamentos de rede `\nas\fotos`).
    pub folders: Vec<String>,
    /// Pastas ignoradas nas buscas; aceita curingas (`*\node_modules`).
    pub exclude_paths: Vec<String>,
    pub exclude_hidden: bool,
    pub exclude_system: bool,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            excluded_drives: Vec::new(),
            include_removable: true,
            folders: Vec::new(),
            exclude_paths: Vec::new(),
            exclude_hidden: false,
            exclude_system: false,
        }
    }
}

impl ServiceConfig {
    /// Pasta de dados. `BUSCAULTRA_DATA` sobrescreve (útil em desenvolvimento).
    pub fn dir() -> PathBuf {
        if let Some(d) = std::env::var_os("BUSCAULTRA_DATA") {
            return PathBuf::from(d);
        }
        let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("BuscaUltra")
    }
    pub fn path() -> PathBuf {
        Self::dir().join("config.json")
    }
    /// Carrega do disco (ou padrão, se não existir/estiver inválido).
    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(Self::dir())?;
        let mut tmp = tempfile::NamedTempFile::new_in(Self::dir())?;
        serde_json::to_writer_pretty(&mut tmp, self).map_err(std::io::Error::other)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(Self::path()).map(|_| ()).map_err(|e| e.error)
    }
    /// Normaliza e valida entradas vindas de clientes.
    pub fn sanitized(mut self) -> Self {
        let clean = |v: &mut Vec<String>| {
            v.iter_mut().for_each(|s| *s = s.trim().replace('/', "\\"));
            v.retain(|s| !s.is_empty() && s.len() < 1024 && !s.chars().any(char::is_control));
            v.sort();
            v.dedup();
            v.truncate(256);
        };
        clean(&mut self.excluded_drives);
        clean(&mut self.folders);
        clean(&mut self.exclude_paths);
        self.excluded_drives.retain_mut(|drive| {
            match drive.trim_end_matches('\\').as_bytes() {
                [letter] | [letter, b':'] if letter.is_ascii_alphabetic() => {
                    *drive = format!("{}:", (*letter as char).to_ascii_uppercase());
                    true
                }
                _ => false,
            }
        });
        self.excluded_drives.sort_unstable();
        self.excluded_drives.dedup();
        #[cfg(windows)]
        self.folders.retain(|folder| {
            use std::path::{Component, Path, Prefix};
            let path = Path::new(folder);
            path.is_absolute() && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(
                prefix.kind(), Prefix::Disk(_) | Prefix::UNC(_, _) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)
            ))
        });
        self
    }
}
