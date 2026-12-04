//! Preferências da interface, favoritos e histórico, salvos em
//! `%APPDATA%\BuscaUltra\prefs.json`.

use std::collections::HashMap;
use std::path::PathBuf;

use buscaultra_core::query::SearchOptions;
use buscaultra_core::search::SortField;
use buscaultra_sys::history::Retention;
use buscaultra_view::sort::SortSpec;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const MAX_FAVORITES: usize = 50;
const MAX_HISTORY: usize = 20;
const MAX_RECENT_SCOPES: usize = 8;
const MIB: u64 = 1024 * 1024;

/// Colunas da Busca gravadas como pares `[campo, decrescente]`.
mod sort_keys_serde {
    use super::*;

    pub fn serialize<S: Serializer>(sort: &SortSpec<SortField>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(sort.keys())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<SortSpec<SortField>, D::Error> {
        let keys = Vec::<(SortField, bool)>::deserialize(d)?;
        Ok(spec_from_keys(&keys))
    }
}

/// Monta a ordenação a partir de pares (campo, decrescente). Cada coluna entra no fim
/// (crescente) e, se for decrescente, avança mais um passo do ciclo; repetidas são ignoradas.
fn spec_from_keys(keys: &[(SortField, bool)]) -> SortSpec<SortField> {
    let mut spec = SortSpec::default();
    for &(field, desc) in keys {
        if spec.get(field).is_some() {
            continue;
        }
        spec.cycle(field);
        if desc {
            spec.cycle(field);
        }
    }
    spec
}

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

/// Aba do topo. A ordem de `ALL` é a de Ctrl+1..8.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    Busca,
    Espaco,
    Processos,
    Desempenho,
    Historico,
    Conexoes,
    Servicos,
    Inicializacao,
}

impl Tab {
    pub const ALL: [Tab; 8] = [
        Tab::Busca,
        Tab::Espaco,
        Tab::Processos,
        Tab::Desempenho,
        Tab::Historico,
        Tab::Conexoes,
        Tab::Servicos,
        Tab::Inicializacao,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Busca => "Busca",
            Tab::Espaco => "Espaço",
            Tab::Processos => "Processos",
            Tab::Desempenho => "Desempenho",
            Tab::Historico => "Histórico",
            Tab::Conexoes => "Conexões",
            Tab::Servicos => "Serviços",
            Tab::Inicializacao => "Inicialização",
        }
    }

    /// Nome de `--tab <nome>`: o mesmo snake_case gravado no prefs.json.
    pub fn from_arg(arg: &str) -> Option<Tab> {
        serde_json::from_value(serde_json::Value::String(arg.to_lowercase())).ok()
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
    /// Aba aberta no topo.
    pub tab: Tab,
    /// Busca o texto digitado dentro dos arquivos (`content:`).
    pub search_content: bool,
    /// Versões antigas guardavam o modo Espaço aqui; vira `tab` ao ler.
    #[serde(default, skip_serializing)]
    space_mode: Option<bool>,
    /// Última unidade vista no modo Espaço.
    pub space_root: Option<String>,
    pub preview_width: f32,
    pub show_created: bool,
    pub options: SearchOptions,
    /// Colunas ordenadas da Busca, em ordem de prioridade (vazio = nome crescente).
    #[serde(default, rename = "sort_keys", with = "sort_keys_serde")]
    pub sort: SortSpec<SortField>,
    /// Formato antigo (uma coluna): lido em `parse` e não é mais gravado.
    #[serde(default, rename = "sort", skip_serializing)]
    legacy_sort: Option<SortField>,
    #[serde(default, rename = "descending", skip_serializing)]
    legacy_descending: bool,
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
    /// Visão da aba Processos: `apps`, `arvore`, `lista` ou `usuarios` (ver `Grouping::key`).
    pub proc_view: String,
    /// Grava uma amostra de desempenho a cada 5 s enquanto o app estiver aberto (também na bandeja).
    #[serde(default = "default_history_enabled")]
    pub history_enabled: bool,
    /// Dias de histórico mantidos.
    #[serde(default = "default_history_days")]
    pub history_days: u32,
    /// Limite de tamanho do histórico, em MiB (padrão 2 GiB).
    #[serde(default = "default_history_max_mib")]
    pub history_max_mib: u32,
    /// O ícone da bandeja mostra a CPU ao vivo.
    pub tray_cpu: bool,
    /// Atalho que mostra ou oculta a janela (vazio = nenhum).
    pub task_hotkey: String,
    /// Monitor flutuante na área de trabalho (janela pequena, sem foco).
    pub monitor_desktop: bool,
    /// Monitor da área de trabalho sempre no topo.
    pub monitor_desktop_on_top: bool,
    /// Clique passa através do monitor da área de trabalho.
    pub monitor_desktop_click_through: bool,
    /// Monitor compacto na barra de tarefas.
    pub monitor_taskbar: bool,
}

fn default_history_enabled() -> bool {
    true
}

fn default_history_days() -> u32 {
    30
}

fn default_history_max_mib() -> u32 {
    2048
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
            proc_view: "apps".into(),
            tab: Tab::Busca,
            search_content: false,
            space_mode: None,
            space_root: None,
            preview_width: 300.0,
            show_created: false,
            options: SearchOptions::default(),
            sort: SortSpec::default(),
            legacy_sort: None,
            legacy_descending: false,
            widths: HashMap::new(),
            window: None,
            favorites: Vec::new(),
            history: Vec::new(),
            scope: None,
            pinned_folders: Vec::new(),
            recent_scopes: Vec::new(),
            auto_update: true,
            history_enabled: true,
            history_days: 30,
            history_max_mib: 2048,
            tray_cpu: true,
            task_hotkey: "Ctrl+Alt+Escape".into(),
            monitor_desktop: false,
            monitor_desktop_on_top: false,
            monitor_desktop_click_through: false,
            monitor_taskbar: false,
        }
    }
}

/// Versões antigas gravavam a largura das colunas da Busca pela chave nua (`name`);
/// hoje a chave é `busca.name`. Renomeia as antigas sem sobrescrever as novas.
fn migrate_widths(widths: &mut HashMap<String, f32>) {
    let legacy: Vec<String> = widths.keys().filter(|k| !k.contains('.')).cloned().collect();
    for key in legacy {
        if let Some(w) = widths.remove(&key) {
            widths.entry(format!("busca.{key}")).or_insert(w);
        }
    }
}

fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("BuscaUltra").join("prefs.json"))
}

impl Prefs {
    /// Retenção do histórico (dias e tamanho máximo) a partir das preferências.
    pub fn history_retention(&self) -> Retention {
        Retention { days: self.history_days, max_bytes: u64::from(self.history_max_mib) * MIB }
    }

    /// Lê do disco; arquivo ausente ou inválido → padrões.
    pub fn load() -> Self {
        file().and_then(|f| std::fs::read(f).ok()).and_then(|raw| Self::parse(&raw)).unwrap_or_default()
    }

    fn parse(raw: &[u8]) -> Option<Self> {
        // Notepad and PowerShell save UTF-8 with a BOM; serde_json rejects it.
        let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
        let mut prefs: Self = serde_json::from_slice(raw).ok()?;
        if prefs.space_mode.take() == Some(true) {
            prefs.tab = Tab::Espaco;
        }
        if let Some(field) = prefs.legacy_sort.take() {
            if prefs.sort.is_empty() {
                prefs.sort = SortSpec::by(field, prefs.legacy_descending);
            }
        }
        migrate_widths(&mut prefs.widths);
        Some(prefs)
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
        assert!(p.close_to_tray);
        assert_eq!(p.hotkey, "Ctrl+Alt+Space");
    }

    #[test]
    fn legacy_single_sort_becomes_first_key() {
        let p = Prefs::parse(br#"{"sort":"size","descending":true}"#).unwrap();
        assert_eq!(p.sort.keys(), &[(SortField::Size, true)]);
        let asc = Prefs::parse(br#"{"sort":"modified"}"#).unwrap();
        assert_eq!(asc.sort.keys(), &[(SortField::Modified, false)]);
    }

    #[test]
    fn sort_keys_round_trip_in_priority_order() {
        let mut p = Prefs::default();
        p.sort.cycle(SortField::Size);
        p.sort.cycle(SortField::Size);
        p.sort.cycle(SortField::Name);
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("\"sort\":"), "formato antigo não é mais gravado");
        let back = Prefs::parse(json.as_bytes()).unwrap();
        assert_eq!(back.sort.keys(), &[(SortField::Size, true), (SortField::Name, false)]);
    }

    #[test]
    fn new_sort_keys_win_over_legacy_fields() {
        let p = Prefs::parse(br#"{"sort":"size","sort_keys":[["name",true]]}"#).unwrap();
        assert_eq!(p.sort.keys(), &[(SortField::Name, true)]);
    }

    #[test]
    fn legacy_space_mode_becomes_espaco_tab() {
        let p = Prefs::parse(br#"{"space_mode":true,"space_root":"E:"}"#).unwrap();
        assert_eq!(p.tab, Tab::Espaco);
        let old = Prefs::parse(br#"{"space_mode":false}"#).unwrap();
        assert_eq!(old.tab, Tab::Busca);
        let none = Prefs::parse(b"{}").unwrap();
        assert_eq!(none.tab, Tab::Busca);
    }

    #[test]
    fn prefs_saved_with_utf8_bom_still_load() {
        let p = Prefs::parse(b"\xEF\xBB\xBF{\"tab\":\"processos\"}").unwrap();
        assert_eq!(p.tab, Tab::Processos);
    }

    #[test]
    fn legacy_column_widths_move_to_busca_table_keys() {
        let p = Prefs::parse(br#"{"widths":{"name":40.0,"path":12.0,"busca.name":55.0}}"#).unwrap();
        assert_eq!(p.widths.get("busca.name"), Some(&55.0), "chave nova tem prioridade");
        assert_eq!(p.widths.get("busca.path"), Some(&12.0));
        assert!(!p.widths.contains_key("path"));
        assert_eq!(p.widths.len(), 2);
    }

    #[test]
    fn tab_from_arg_ignores_case() {
        assert_eq!(Tab::from_arg("processos"), Some(Tab::Processos));
        assert_eq!(Tab::from_arg("Inicializacao"), Some(Tab::Inicializacao));
        assert_eq!(Tab::from_arg("inexistente"), None);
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
