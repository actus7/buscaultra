//! Preferências da interface, favoritos e histórico, salvos em
//! `%APPDATA%\BuscaUltra\prefs.json`.

use std::collections::HashMap;
use std::path::PathBuf;

use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::SortField;
use serde::{Deserialize, Serialize};

const MAX_FAVORITES: usize = 50;
const MAX_HISTORY: usize = 20;
const MAX_RECENT_SCOPES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    Normal,
    Comfortable,
}

impl Density {
    pub fn row_height(self) -> f32 {
        match self {
            Density::Compact => 25.0,
            Density::Normal => 28.0,
            Density::Comfortable => 36.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSearch {
    pub name: String,
    pub query: String,
    pub chip: String,
    pub date: String,
    pub size: String,
    #[serde(default)]
    pub search_content: bool,
    /// Pasta da busca ("Em:"); `None` = todo o computador.
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: Theme,
    pub density: Density,
    pub hotkey: String,
    pub close_to_tray: bool,
    pub esc_hides: bool,
    pub show_preview: bool,
    /// Busca o texto digitado dentro dos arquivos (`content:`).
    pub search_content: bool,
    /// Modo Espaço (mapa de uso de disco) no lugar da lista.
    pub space_mode: bool,
    /// Última unidade vista no modo Espaço.
    pub space_root: Option<String>,
    pub preview_width: f32,
    pub show_created: bool,
    pub options: SearchOptions,
    pub sort: SortField,
    pub descending: bool,
    /// Larguras relativas das colunas (por id).
    pub widths: HashMap<String, f32>,
    /// Posição e tamanho da janela: `[x, y, largura, altura]` em pontos.
    pub window: Option<[f32; 4]>,
    pub favorites: Vec<SavedSearch>,
    pub history: Vec<String>,
    /// Pasta onde procurar ("Em:"), sem barra final (`C:`, `E:\projetos`).
    pub scope: Option<String>,
    pub pinned_folders: Vec<String>,
    pub recent_scopes: Vec<String>,
    /// Verifica novas versões a cada 30 minutos.
    pub auto_update: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            density: Density::Normal,
            hotkey: "Ctrl+Alt+Space".into(),
            close_to_tray: true,
            esc_hides: true,
            show_preview: true,
            search_content: false,
            space_mode: false,
            space_root: None,
            preview_width: 300.0,
            show_created: false,
            options: SearchOptions::default(),
            sort: SortField::Name,
            descending: false,
            widths: HashMap::new(),
            window: None,
            favorites: Vec::new(),
            history: Vec::new(),
            scope: None,
            pinned_folders: Vec::new(),
            recent_scopes: Vec::new(),
            auto_update: true,
        }
    }
}

fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("BuscaUltra").join("prefs.json"))
}

impl Prefs {
    /// Lê do disco; arquivo ausente ou inválido → padrões.
    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// Grava de forma atômica (arquivo temporário + renomear).
    pub fn save(&self) -> Result<(), String> {
        let path = file().ok_or("APPDATA não definido")?;
        let dir = path.parent().ok_or("caminho de preferências inválido")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    pub fn add_favorite(&mut self, fav: SavedSearch) {
        self.favorites.retain(|f| f.name != fav.name);
        self.favorites.insert(0, fav);
        self.favorites.truncate(MAX_FAVORITES);
    }

    pub fn remove_favorite(&mut self, name: &str) {
        self.favorites.retain(|f| f.name != name);
    }

    /// Guarda a busca no histórico; descarta prefixos dela ("rel" some quando vem "relatorio").
    pub fn push_history(&mut self, query: &str) {
        let q = query.trim();
        if q.chars().count() < 2 {
            return;
        }
        self.history.retain(|h| h != q && !q.starts_with(h.as_str()));
        self.history.insert(0, q.to_string());
        self.history.truncate(MAX_HISTORY);
    }

    /// Pasta usada por último vai para o topo das recentes (sem repetir).
    pub fn push_recent_scope(&mut self, folder: &str) {
        self.recent_scopes.retain(|f| !f.eq_ignore_ascii_case(folder));
        self.recent_scopes.insert(0, folder.to_string());
        self.recent_scopes.truncate(MAX_RECENT_SCOPES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_drops_prefixes_and_duplicates() {
        let mut p = Prefs::default();
        for q in ["re", "rel", "relatorio", "x", "outro", "relatorio"] {
            p.push_history(q);
        }
        assert_eq!(p.history, vec!["relatorio", "outro"]);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let p: Prefs = serde_json::from_str(r#"{"density":"compact","sort":"size"}"#).unwrap();
        assert_eq!(p.density, Density::Compact);
        assert_eq!(p.sort, SortField::Size);
        assert!(p.close_to_tray);
        assert_eq!(p.hotkey, "Ctrl+Alt+Space");
    }

    #[test]
    fn favorites_replace_by_name_newest_first() {
        let mut p = Prefs::default();
        let fav = |name: &str, query: &str| SavedSearch {
            name: name.into(),
            query: query.into(),
            chip: String::new(),
            date: String::new(),
            size: String::new(),
            search_content: false,
            scope: None,
        };
        p.add_favorite(fav("a", "1"));
        p.add_favorite(fav("b", "2"));
        p.add_favorite(fav("a", "3"));
        assert_eq!(p.favorites.iter().map(|f| f.query.as_str()).collect::<Vec<_>>(), ["3", "2"]);
    }

    #[test]
    fn recent_scopes_are_unique_newest_first_and_capped() {
        let mut p = Prefs::default();
        for i in 0..10 {
            p.push_recent_scope(&format!(r"C:\p{i}"));
        }
        p.push_recent_scope(r"c:\P5");
        assert_eq!(p.recent_scopes.len(), 8);
        assert_eq!(p.recent_scopes[0], r"c:\P5");
        assert_eq!(p.recent_scopes.iter().filter(|f| f.eq_ignore_ascii_case(r"C:\p5")).count(), 1);
    }
}
