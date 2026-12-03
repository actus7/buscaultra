//! Resultado da busca: páginas carregadas sob demanda e seleção.
//!
//! Só a primeira página vem com a busca; as demais são pedidas ao serviço
//! (com o mesmo `snapshot`) quando a lista precisa delas.

use std::collections::{BTreeSet, HashMap, HashSet};

use buscaultra_core::protocol::{SearchParams, SearchResponse};
use buscaultra_core::search::Row;

pub const PAGE: usize = 200;
/// Teto de "selecionar tudo" (mesmo da versão web).
const SELECT_ALL_LIMIT: usize = 1_000_000;

#[derive(Default)]
pub struct Results {
    pub total: usize,
    pub highlights: Vec<String>,
    /// Muda a cada resultado novo; respostas de páginas antigas são descartadas.
    pub epoch: u64,
    pub selected: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    pages: HashMap<usize, Vec<Row>>,
    inflight: HashSet<usize>,
    snapshot: String,
    params: Option<SearchParams>,
    /// Caminhos a restaurar quando a página do cursor chegar (atualização com `keep`).
    pending_restore: Option<Restore>,
}

struct Restore {
    page: usize,
    selected: HashSet<String>,
    cursor: Option<String>,
    anchor: Option<String>,
}

impl Results {
    pub fn row(&self, i: usize) -> Option<&Row> {
        self.pages.get(&(i / PAGE))?.get(i % PAGE)
    }

    /// Instala um resultado novo. Com `keep`, preserva a seleção pelos caminhos.
    pub fn set(&mut self, params: SearchParams, result: Option<SearchResponse>, keep: bool) {
        let path_at = |s: &Self, i: Option<usize>| i.and_then(|i| s.row(i)).map(|r| r.full_path());
        let selected: HashSet<String> = if keep {
            self.selected.iter().filter_map(|&i| path_at(self, Some(i))).collect()
        } else {
            HashSet::new()
        };
        let cursor_path = if keep { path_at(self, self.cursor) } else { None };
        let anchor_path = if keep { path_at(self, self.anchor) } else { None };
        let cursor_page = self.cursor.map(|c| c / PAGE).unwrap_or(0);
        // Linhas selecionadas que nunca foram carregadas não têm caminho: ficam pelo índice.
        let unloaded: Vec<usize> = if keep { self.selected.iter().copied().filter(|&i| self.row(i).is_none()).collect() } else { Vec::new() };
        let old_cursor = self.cursor.filter(|_| keep && cursor_path.is_none());
        let old_anchor = self.anchor.filter(|_| keep && anchor_path.is_none());

        let result = result.unwrap_or_default();
        self.epoch += 1;
        self.total = result.total;
        self.highlights = result.highlights;
        self.snapshot = result.snapshot;
        self.params = Some(params);
        self.pages = HashMap::from([(0, result.rows)]);
        self.inflight.clear();
        self.pending_restore = None;
        self.selected.clear();

        if !keep {
            self.cursor = (self.total > 0).then_some(0);
            self.anchor = self.cursor;
            self.selected.extend(self.cursor);
            return;
        }
        self.cursor = None;
        self.anchor = None;
        let mut restore = Restore { page: 0, selected, cursor: cursor_path, anchor: anchor_path };
        self.restore(&restore);
        let total = self.total;
        self.selected.extend(unloaded.into_iter().filter(|&i| i < total));
        self.cursor = self.cursor.or(old_cursor.filter(|&c| c < total));
        self.anchor = self.anchor.or(old_anchor.filter(|&a| a < total));
        if cursor_page > 0 && cursor_page * PAGE < self.total && restore.cursor.is_some() && self.cursor.is_none() {
            restore.page = cursor_page;
            self.pending_restore = Some(restore);
        }
    }

    fn restore(&mut self, r: &Restore) {
        let Some(rows) = self.pages.get(&r.page) else { return };
        for (offset, row) in rows.iter().enumerate() {
            let index = r.page * PAGE + offset;
            let path = row.full_path();
            if r.selected.contains(&path) {
                self.selected.insert(index);
            }
            if r.cursor.as_ref() == Some(&path) {
                self.cursor = Some(index);
            }
            if r.anchor.as_ref() == Some(&path) {
                self.anchor = Some(index);
            }
        }
    }

    /// Páginas que faltam para mostrar `range`; marca-as como pedidas.
    /// Devolve os parâmetros de cada pedido (com offset/count/snapshot certos).
    pub fn request_pages(&mut self, range: std::ops::Range<usize>) -> Vec<(usize, SearchParams)> {
        let Some(params) = &self.params else { return Vec::new() };
        if self.snapshot.is_empty() || range.is_empty() {
            return Vec::new();
        }
        let first = range.start / PAGE;
        let last = (range.end - 1).min(self.total.saturating_sub(1)) / PAGE;
        let mut out = Vec::new();
        for page in first..=last {
            if self.pages.contains_key(&page) || !self.inflight.insert(page) {
                continue;
            }
            let p = SearchParams { offset: page * PAGE, count: PAGE, snapshot: Some(self.snapshot.clone()), ..params.clone() };
            out.push((page, p));
        }
        out
    }

    /// Chegou uma página pedida. `Err("search_snapshot_expired")` exige nova busca.
    pub fn page_arrived(&mut self, epoch: u64, page: usize, result: Result<SearchResponse, String>) -> Result<(), String> {
        if epoch != self.epoch {
            return Ok(());
        }
        self.inflight.remove(&page);
        match result {
            Ok(res) => {
                self.pages.insert(page, res.rows);
                if self.pending_restore.as_ref().is_some_and(|r| r.page == page) {
                    if let Some(r) = self.pending_restore.take() {
                        self.restore(&r);
                    }
                }
                Ok(())
            }
            Err(e) => {
                if e == "search_snapshot_expired" {
                    self.snapshot.clear();
                }
                Err(e)
            }
        }
    }

    pub fn selected_indices(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    /// Fonte para reunir as linhas `indices` (as carregadas vão junto; as outras são buscadas).
    pub fn source(&self, indices: Vec<usize>) -> crate::actions::RowSource {
        let loaded = indices.iter().filter_map(|&i| self.row(i).map(|r| (i, r.clone()))).collect();
        let params = self.params.as_ref().filter(|_| !self.snapshot.is_empty()).map(|p| SearchParams {
            snapshot: Some(self.snapshot.clone()),
            ..p.clone()
        });
        crate::actions::RowSource { params, indices, loaded }
    }

    // ------------------------------------------------------------ seleção

    pub fn select_only(&mut self, i: usize) {
        if i >= self.total {
            return;
        }
        self.pending_restore = None;
        self.selected = BTreeSet::from([i]);
        self.cursor = Some(i);
        self.anchor = Some(i);
    }

    pub fn select_all(&mut self) {
        self.pending_restore = None;
        self.selected = (0..self.total.min(SELECT_ALL_LIMIT)).collect();
    }

    fn select_range(&mut self, a: usize, b: usize) {
        self.selected.extend(a.min(b)..=a.max(b));
    }

    /// Clique com o botão principal (`ctrl`/`shift` como no Explorer).
    pub fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
        if i >= self.total {
            return;
        }
        self.pending_restore = None;
        match (shift, self.anchor) {
            (true, Some(anchor)) => {
                if !ctrl {
                    self.selected.clear();
                }
                self.select_range(anchor, i);
                self.cursor = Some(i);
            }
            _ if ctrl => {
                if !self.selected.remove(&i) {
                    self.selected.insert(i);
                }
                self.cursor = Some(i);
                self.anchor = Some(i);
            }
            _ if !self.selected.contains(&i) => self.select_only(i),
            _ => self.cursor = Some(i),
        }
    }

    /// Soltar o botão sobre um item de uma seleção múltipla (sem modificadores) o isola.
    pub fn release(&mut self, i: usize, ctrl: bool, shift: bool) {
        if !ctrl && !shift && self.selected.len() > 1 && self.selected.contains(&i) {
            self.select_only(i);
        }
    }

    /// Move o cursor para `n` (setas, PgUp/PgDn, Home/End); `extend` = Shift.
    pub fn move_to(&mut self, n: usize, extend: bool) {
        if self.total == 0 {
            return;
        }
        self.pending_restore = None;
        let n = n.min(self.total - 1);
        if extend {
            let anchor = *self.anchor.get_or_insert(self.cursor.unwrap_or(n));
            self.selected.clear();
            self.select_range(anchor, n);
            self.cursor = Some(n);
        } else {
            self.select_only(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> Row {
        Row { name: name.into(), path: r"C:\".into(), size: 0, modified: 0, created: 0, attrs: 0, is_dir: false }
    }

    fn params() -> SearchParams {
        serde_json::from_str(r#"{"query":"x"}"#).unwrap()
    }

    fn results(names: &[&str], total: usize) -> Results {
        let mut r = Results::default();
        let rows = names.iter().map(|n| row(n)).collect();
        let res = SearchResponse { total, rows, snapshot: "s".into(), ..Default::default() };
        r.set(params(), Some(res), false);
        r
    }

    #[test]
    fn new_result_selects_first_row() {
        let r = results(&["a", "b"], 2);
        assert_eq!(r.selected_indices(), [0]);
        assert_eq!(r.cursor, Some(0));
        assert!(results(&[], 0).selected.is_empty());
    }

    #[test]
    fn shift_click_selects_range_from_anchor_and_ctrl_adds() {
        let mut r = results(&["a", "b", "c", "d", "e"], 5);
        r.click(1, false, false);
        r.click(3, false, true);
        assert_eq!(r.selected_indices(), [1, 2, 3]);
        r.click(0, true, false);
        assert_eq!(r.selected_indices(), [0, 1, 2, 3]);
        // Ctrl+Shift estende a partir da nova âncora sem limpar.
        r.click(4, true, true);
        assert_eq!(r.selected_indices(), [0, 1, 2, 3, 4]);
        r.click(2, true, false);
        assert_eq!(r.selected_indices(), [0, 1, 3, 4]);
    }

    #[test]
    fn release_on_multi_selection_isolates_item() {
        let mut r = results(&["a", "b", "c"], 3);
        r.select_all();
        r.click(1, false, false);
        assert_eq!(r.selected.len(), 3, "mousedown mantém a seleção (para arrastar)");
        r.release(1, false, false);
        assert_eq!(r.selected_indices(), [1]);
    }

    #[test]
    fn keyboard_extend_keeps_anchor() {
        let mut r = results(&["a", "b", "c", "d"], 4);
        r.move_to(1, false);
        r.move_to(3, true);
        assert_eq!(r.selected_indices(), [1, 2, 3]);
        r.move_to(0, true);
        assert_eq!(r.selected_indices(), [0, 1]);
        r.move_to(99, false);
        assert_eq!(r.cursor, Some(3));
    }

    #[test]
    fn keep_restores_selection_by_path_after_reorder() {
        let mut r = results(&["a", "b", "c"], 3);
        r.click(1, false, false);
        r.click(2, true, false);
        let res = SearchResponse { total: 3, rows: vec![row("c"), row("a"), row("b")], snapshot: "t".into(), ..Default::default() };
        r.set(params(), Some(res), true);
        assert_eq!(r.selected_indices(), [0, 2]);
        assert_eq!(r.cursor, Some(0));
    }

    #[test]
    fn keep_preserves_selection_on_unloaded_rows_by_index() {
        let mut r = results(&["a"], 1000);
        r.move_to(999, false);
        let res = SearchResponse { total: 1000, rows: vec![row("a")], snapshot: "t".into(), ..Default::default() };
        r.set(params(), Some(res), true);
        assert_eq!(r.selected_indices(), [999]);
        assert_eq!(r.cursor, Some(999));
    }

    #[test]
    fn pages_are_requested_once_and_stale_replies_ignored() {
        let mut r = results(&["a"], 1000);
        let asked = r.request_pages(150..450);
        assert_eq!(asked.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(asked[0].1.offset, 200);
        assert_eq!(asked[0].1.snapshot.as_deref(), Some("s"));
        assert!(r.request_pages(150..450).is_empty(), "já em andamento");
        let old = r.epoch - 1;
        r.page_arrived(old, 1, Ok(SearchResponse::default())).unwrap();
        assert!(r.row(200).is_none());
        let page = SearchResponse { rows: vec![row("x")], ..Default::default() };
        r.page_arrived(r.epoch, 1, Ok(page)).unwrap();
        assert_eq!(r.row(200).map(|x| x.name.as_str()), Some("x"));
    }

    #[test]
    fn expired_snapshot_stops_page_requests() {
        let mut r = results(&["a"], 1000);
        r.request_pages(200..201);
        let err = r.page_arrived(r.epoch, 1, Err("search_snapshot_expired".into()));
        assert!(err.is_err());
        assert!(r.request_pages(400..401).is_empty());
    }
}
