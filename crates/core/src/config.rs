//! Configuração do serviço (`%ProgramData%\BuscaUltra\config.json`).

use std::path::PathBuf;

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
            .unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(Self::dir())?;
        let tmp = Self::path().with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, Self::path())
    }
    /// Normaliza e valida entradas vindas de clientes.
    pub fn sanitized(mut self) -> Self {
        let clean = |v: &mut Vec<String>| {
            v.iter_mut().for_each(|s| *s = s.trim().replace('/', "\\"));
            v.retain(|s| !s.is_empty() && s.len() < 1024);
            v.sort();
            v.dedup();
            v.truncate(256);
        };
        clean(&mut self.excluded_drives);
        clean(&mut self.folders);
        clean(&mut self.exclude_paths);
        self.excluded_drives = self
            .excluded_drives
            .into_iter()
            .filter_map(|d| d.chars().next().filter(|c| c.is_ascii_alphabetic()).map(|c| format!("{}:", c.to_ascii_uppercase())))
            .collect();
        self
    }
}
