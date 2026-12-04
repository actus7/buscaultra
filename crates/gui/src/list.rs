//! Lista de resultados da Busca: adaptador fino sobre `table`.
//!
//! Traduz os eventos da tabela em ações sobre `Results` e `Prefs` (seleção,
//! ordenação, páginas e abertura). O desenho e a rolagem ficam em `table`.

use buscaultra_core::search::{Row, SortField, MAX_SORT_KEYS};
use eframe::egui::{self, text::LayoutJob, Color32, FontId, TextFormat};

use buscaultra_view::format;
use crate::prefs::Prefs;
use crate::results::Results;
use crate::table::{self, simple_job, Cell, Column, Lead, TableConfig, TableEvent, TableSource, TableState};
use crate::theme::{self, Palette};

const ATTR_HIDDEN: u32 = 0x2;
const TABLE_ID: &str = "busca";
const DATE_FONT_SIZE: f32 = 12.0;

/// Colunas da Busca. `sort` é o campo que o serviço ordena; `min_w` (px) e `prio` (0 some
/// primeiro) decidem o que cabe na largura.
struct Col {
    key: &'static str,
    label: &'static str,
    sort: SortField,
    num: bool,
    default: f32,
    min_w: f32,
    prio: u8,
}

const COLS: [Col; 5] = [
    Col { key: "name", label: "Nome", sort: SortField::Name, num: false, default: 34.0, min_w: 180.0, prio: u8::MAX },
    Col { key: "path", label: "Pasta", sort: SortField::Path, num: false, default: 38.0, min_w: 140.0, prio: 3 },
    Col { key: "size", label: "Tamanho", sort: SortField::Size, num: true, default: 10.0, min_w: 76.0, prio: 5 },
    Col { key: "modified", label: "Modificado", sort: SortField::Modified, num: true, default: 18.0, min_w: 130.0, prio: 6 },
    Col { key: "created", label: "Criado", sort: SortField::Created, num: true, default: 18.0, min_w: 130.0, prio: 2 },
];

impl Col {
    fn column(&self) -> Column {
        Column { key: self.key, title: self.label, default: self.default, numeric: self.num, min_w: self.min_w, prio: self.prio }
    }
}

fn shown(show_created: bool) -> &'static [Col] {
    if show_created { &COLS } else { &COLS[..4] }
}

pub enum ListEvent {
    /// Duplo clique: abrir (`reveal` = Ctrl, mostrar na pasta).
    Open { index: usize, reveal: bool },
    SortChanged,
    /// Arrastar a seleção para fora da janela.
    DragOut,
    SelectionChanged,
    /// Faixa visível (para pedir páginas que faltam).
    Visible(std::ops::Range<usize>),
}

pub struct ListInput<'a> {
    pub results: &'a mut Results,
    pub prefs: &'a mut Prefs,
    /// Ícone por linha (textura já carregada), se houver.
    pub icon: &'a dyn Fn(&Row) -> Option<egui::TextureId>,
}

/// Desenha a lista inteira no espaço disponível. `menu` monta o menu de contexto.
pub fn show(ui: &mut egui::Ui, state: &mut TableState, input: ListInput<'_>, menu: impl FnOnce(&mut egui::Ui)) -> Vec<ListEvent> {
    let ListInput { results, prefs, icon } = input;
    let cols = table::fit_columns(shown(prefs.show_created).iter().map(Col::column).collect(), ui.available_width());
    let sort = prefs.sort.map(column_key);
    let cfg = TableConfig { id: TABLE_ID, cols: &cols, sort: &sort, row_h: prefs.density.row_height() };
    let src = BuscaRows { results: &*results, match_path: prefs.options.match_path, icon, today: format::today() };
    let events = table::show(ui, state, &cfg, &src, &mut prefs.widths, menu);

    let mut out = Vec::new();
    for ev in events {
        apply(ev, results, prefs, &mut out);
    }
    // A seleção muda depois do desenho: pede um quadro novo para mostrá-la.
    if !out.is_empty() {
        ui.ctx().request_repaint();
    }
    out
}

fn apply(ev: TableEvent, results: &mut Results, prefs: &mut Prefs, out: &mut Vec<ListEvent>) {
    match ev {
        TableEvent::Sort(key) => {
            sort_by(key, prefs);
            out.push(ListEvent::SortChanged);
        }
        TableEvent::Visible(range) => out.push(ListEvent::Visible(range)),
        TableEvent::Pressed { row, ctrl, shift } => {
            results.click(row, ctrl, shift);
            out.push(ListEvent::SelectionChanged);
        }
        TableEvent::Released { row, ctrl, shift } => {
            results.release(row, ctrl, shift);
            out.push(ListEvent::SelectionChanged);
        }
        // Só arrasta para fora a seleção; arrastar outra linha não faz nada.
        TableEvent::DragStarted(row) => {
            if results.selected.contains(&row) {
                out.push(ListEvent::DragOut);
            }
        }
        TableEvent::Activated { row, ctrl } => out.push(ListEvent::Open { index: row, reveal: ctrl }),
        TableEvent::SecondaryClicked(row) => {
            if !results.selected.contains(&row) {
                results.select_only(row);
                out.push(ListEvent::SelectionChanged);
            }
        }
    }
}

/// Clique no cabeçalho: Padrão → Crescente → Decrescente → Padrão. A coluna entra no fim
/// das ordenações, então várias colunas funcionam como desempate umas das outras.
fn sort_by(key: &str, prefs: &mut Prefs) {
    let Some(col) = COLS.iter().find(|c| c.key == key) else { return };
    // O serviço ordena por até MAX_SORT_KEYS colunas: a coluna nova toma o lugar do último desempate,
    // para o cabeçalho nunca mostrar uma ordenação que não é aplicada.
    if prefs.sort.get(col.sort).is_none() && prefs.sort.keys().len() >= MAX_SORT_KEYS {
        let (last, _) = prefs.sort.keys()[MAX_SORT_KEYS - 1];
        prefs.sort.remove(last);
    }
    prefs.sort.cycle(col.sort);
}

/// Chave do cabeçalho de um campo. Campos sem coluna (extensão) viram chave vazia: a
/// busca os ordena, mas o cabeçalho não mostra indicador para eles.
fn column_key(field: SortField) -> &'static str {
    COLS.iter().find(|c| c.sort == field).map_or("", |c| c.key)
}

/// Linhas da Busca vistas pela tabela: texto com destaque, ícone e cores de linha oculta.
struct BuscaRows<'a> {
    results: &'a Results,
    match_path: bool,
    icon: &'a dyn Fn(&Row) -> Option<egui::TextureId>,
    /// Dia de hoje, lido uma vez por quadro para as datas relativas.
    today: jiff::civil::Date,
}

impl TableSource for BuscaRows<'_> {
    fn total(&self) -> usize {
        self.results.total
    }

    fn loaded(&self, row: usize) -> bool {
        self.results.row(row).is_some()
    }

    fn selected(&self, row: usize) -> bool {
        self.results.selected.contains(&row)
    }

    fn cursor(&self) -> Option<usize> {
        self.results.cursor
    }

    /// Nome e pasta truncados ganham o caminho completo como dica.
    fn tooltip(&self, row: usize, key: &str) -> Option<String> {
        let r = self.results.row(row)?;
        match key {
            "name" | "path" => Some(r.full_path()),
            _ => None,
        }
    }

    fn cell(&self, i: usize, key: &str, p: &Palette) -> Option<Cell> {
        let row = self.results.row(i)?;
        let dim = row.attrs & ATTR_HIDDEN != 0;
        let fg = |c: Color32| dimmed(c, dim);
        let font = FontId::proportional(theme::UI_SIZE);
        let data = theme::data_font(DATE_FONT_SIZE);
        let highlights = &self.results.highlights;
        let cell = match key {
            "name" => Cell { job: highlighted(&row.name, highlights, font, fg(p.text), p), right: false, lead: Some(self.lead(row, dim, p)) },
            "path" => {
                let terms: &[String] = if self.match_path { highlights } else { &[] };
                Cell { job: highlighted(&row.path, terms, font, fg(p.text2), p), right: false, lead: None }
            }
            "size" => {
                let text = if row.is_dir { String::new() } else { format::size(row.size) };
                Cell { job: simple_job(&text, data, fg(p.text2)), right: true, lead: None }
            }
            "modified" => date_cell(row.modified, self.today, data, fg(p.text2)),
            "created" => date_cell(row.created, self.today, data, fg(p.text2)),
            _ => return None,
        };
        Some(cell)
    }
}

impl BuscaRows<'_> {
    fn lead(&self, row: &Row, dim: bool, p: &Palette) -> Lead {
        match (self.icon)(row) {
            Some(tex) => Lead::Image(tex, if dim { Color32::from_white_alpha(150) } else { Color32::WHITE }),
            None if row.is_dir => Lead::Glyph(theme::icon::FOLDER, dimmed(p.warn, dim)),
            None => Lead::Glyph(theme::icon::DOC, dimmed(p.text3, dim)),
        }
    }
}

fn dimmed(c: Color32, dim: bool) -> Color32 {
    if dim { c.gamma_multiply(0.6) } else { c }
}

fn date_cell(ms: i64, today: jiff::civil::Date, font: FontId, color: Color32) -> Cell {
    Cell { job: simple_job(&format::date_short(ms, today), font, color), right: true, lead: None }
}

fn highlighted(text: &str, terms: &[String], font: FontId, color: Color32, p: &Palette) -> LayoutJob {
    let plain = TextFormat { font_id: font.clone(), color, ..Default::default() };
    let mark = TextFormat { font_id: font, color: p.mark_fg, background: p.mark_bg, ..Default::default() };
    let mut job = LayoutJob::default();
    let mut pos = 0;
    for (s, e) in format::marks(text, terms) {
        job.append(&text[pos..s], 0.0, plain.clone());
        job.append(&text[s..e], 0.0, mark.clone());
        pos = e;
    }
    job.append(&text[pos..], 0.0, plain);
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fifth_column_replaces_the_last_tie_breaker() {
        let mut prefs = Prefs::default();
        for key in ["name", "path", "size", "modified"] {
            sort_by(key, &mut prefs);
        }
        sort_by("modified", &mut prefs); // último desempate fica decrescente
        sort_by("created", &mut prefs);
        let fields: Vec<SortField> = prefs.sort.keys().iter().map(|&(f, _)| f).collect();
        assert_eq!(fields, [SortField::Name, SortField::Path, SortField::Size, SortField::Created]);
    }

    #[test]
    fn header_click_cycles_each_column_through_three_states() {
        let mut prefs = Prefs::default();
        sort_by("size", &mut prefs);
        assert_eq!(prefs.sort.keys(), &[(SortField::Size, false)]);
        sort_by("size", &mut prefs);
        assert_eq!(prefs.sort.keys(), &[(SortField::Size, true)]);
        sort_by("size", &mut prefs);
        assert!(prefs.sort.is_empty(), "terceiro clique volta ao padrão");
    }

    #[test]
    fn header_clicks_stack_columns_and_removing_the_first_keeps_the_rest() {
        let mut prefs = Prefs::default();
        sort_by("name", &mut prefs);
        sort_by("size", &mut prefs);
        sort_by("size", &mut prefs);
        assert_eq!(prefs.sort.keys(), &[(SortField::Name, false), (SortField::Size, true)]);
        sort_by("name", &mut prefs);
        sort_by("name", &mut prefs);
        assert_eq!(prefs.sort.keys(), &[(SortField::Size, true)]);
    }

    #[test]
    fn column_keys_map_back_to_headers() {
        assert_eq!(column_key(SortField::Modified), "modified");
        assert_eq!(column_key(SortField::Extension), "", "sem coluna, sem indicador");
    }

    #[test]
    fn drag_out_only_when_pressed_row_is_selected() {
        let mut results = Results::default();
        results.selected.insert(2);
        let mut prefs = Prefs::default();
        let mut out = Vec::new();
        apply(TableEvent::DragStarted(1), &mut results, &mut prefs, &mut out);
        assert!(out.is_empty());
        apply(TableEvent::DragStarted(2), &mut results, &mut prefs, &mut out);
        assert!(matches!(out.as_slice(), [ListEvent::DragOut]));
    }

    #[test]
    fn secondary_click_keeps_existing_selection() {
        let mut results = Results::default();
        results.selected.insert(4);
        let mut prefs = Prefs::default();
        let mut out = Vec::new();
        apply(TableEvent::SecondaryClicked(4), &mut results, &mut prefs, &mut out);
        assert!(out.is_empty(), "clique direito em linha já selecionada não muda a seleção");
        assert!(results.selected.contains(&4));
    }
}
