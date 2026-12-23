//! Painel de detalhes: miniatura do Windows, metadados e prévia de texto.
//!
//! A miniatura e o texto carregam numa thread, com um pequeno atraso para não
//! travar a navegação pela lista. Uma assinatura do item evita redesenhar (e
//! piscar) quando a atualização automática devolve o mesmo item.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use buscaultra_core::search::Row;
use eframe::egui::{self, RichText};

use super::App;
use crate::actions::{Action, RowSource, TextKind};
use crate::service::Service;
use crate::{icons, shell, theme};
use buscaultra_view::format;

const SINGLE_DELAY: Duration = Duration::from_millis(90);
const MULTI_DELAY: Duration = Duration::from_millis(60);
/// Acima disso o resumo de vários itens não é calculado.
const MULTI_LIMIT: usize = 5000;
const THUMB: i32 = 256;
const TEXT_MAX_BYTES: u64 = 8 << 20;
const TEXT_MAX_CHARS: usize = 20_000;
/// Sem texto a destacar, basta o começo do arquivo.
const TEXT_HEAD_BYTES: u64 = 32 * 1024;
/// Linhas mostradas antes da primeira ocorrência.
const CONTEXT_LINES: usize = 3;
pub(super) const MIN_W: f32 = 300.0;
pub(super) const MAX_W: f32 = 640.0;

const TEXT_EXT: &[&str] = &[
    "txt", "md", "log", "json", "jsonc", "yaml", "yml", "toml", "ini", "cfg", "conf", "csv", "tsv", "xml", "html", "htm", "css",
    "scss", "js", "mjs", "cjs", "ts", "tsx", "jsx", "rs", "py", "rb", "go", "java", "kt", "cs", "c", "h", "cpp", "hpp", "sh",
    "ps1", "bat", "cmd", "sql", "lua", "php", "vue", "svelte", "env", "gitignore", "editorconfig", "dockerfile", "makefile",
];

const ATTRS: [(u32, &str); 7] = [
    (0x1, "Somente leitura"),
    (0x2, "Oculto"),
    (0x4, "Sistema"),
    (0x20, "Arquivo"),
    (0x400, "Ponto de nova análise"),
    (0x800, "Compactado"),
    (0x4000, "Criptografado"),
];

enum Job {
    /// `find`: texto procurado (modo Conteúdo), em minúsculas.
    Single { token: u64, path: String, text: bool, find: Option<String> },
    Multi { token: u64, source: RowSource },
}

enum Loaded {
    Single { token: u64, thumb: Option<shell::Rgba>, text: Option<Excerpt> },
    Multi { token: u64, files: usize, bytes: u64 },
}

enum Shown {
    Nothing,
    Single { row: Row, thumb: Option<egui::TextureHandle>, text: Option<Excerpt> },
    Multi { count: usize, files: Option<(usize, u64)> },
}

pub(super) struct Preview {
    signature: String,
    token: u64,
    due: Option<(Instant, Job)>,
    shown: Shown,
    jobs: Sender<Job>,
    loaded: Receiver<Loaded>,
}

fn wants_text(row: &Row) -> bool {
    let ext = format::ext_of(&row.name);
    !row.is_dir && row.size < TEXT_MAX_BYTES && (ext.is_empty() || TEXT_EXT.contains(&ext.as_str()))
}

/// Trecho do arquivo mostrado na prévia, com as ocorrências já localizadas.
struct Excerpt {
    text: String,
    /// Trechos `[início, fim)` (bytes de `text`) a destacar.
    marks: Vec<(usize, usize)>,
    /// Linha do arquivo em que `text` começa (1 = início).
    first_line: usize,
    /// Ocorrências no arquivo inteiro (lido até `TEXT_MAX_BYTES`).
    total: usize,
}

/// Recorte de até `TEXT_MAX_CHARS` caracteres começando `CONTEXT_LINES` linhas
/// antes da primeira ocorrência de `find` (ou no início, se não houver).
fn excerpt(text: &str, find: Option<&str>) -> Excerpt {
    let all = find.map(|f| format::marks(text, &[f.to_string()])).unwrap_or_default();
    let start = all.first().map_or(0, |&(s, _)| {
        text[..s].char_indices().rev().filter(|&(_, c)| c == '\n').nth(CONTEXT_LINES).map_or(0, |(i, _)| i + 1)
    });
    let end = text[start..].char_indices().nth(TEXT_MAX_CHARS).map_or(text.len(), |(i, _)| start + i);
    Excerpt {
        text: text[start..end].to_string(),
        marks: all.iter().filter(|&&(s, e)| s >= start && e <= end).map(|&(s, e)| (s - start, e - start)).collect(),
        first_line: text[..start].matches('\n').count() + 1,
        total: all.len(),
    }
}

fn load(job: Job) -> Loaded {
    match job {
        Job::Single { token, path, text, find } => {
            let thumb = shell::thumbnail(&path, THUMB);
            let limit = if find.is_some() { TEXT_MAX_BYTES } else { TEXT_HEAD_BYTES };
            let text = if text { shell::text_preview(&path, limit).map(|t| excerpt(&t, find.as_deref())) } else { None };
            Loaded::Single { token, thumb, text }
        }
        Job::Multi { token, source } => {
            let rows = source.gather(&mut Service::default()).unwrap_or_default();
            let files: Vec<&Row> = rows.iter().filter(|r| !r.is_dir).collect();
            Loaded::Multi { token, files: files.len(), bytes: files.iter().map(|r| r.size).sum() }
        }
    }
}

impl Preview {
    pub(super) fn new(ctx: &egui::Context) -> Self {
        let (jobs, job_rx) = channel::<Job>();
        let (tx, loaded) = channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("previa".into())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    // Só o pedido mais recente importa.
                    let job = job_rx.try_iter().last().unwrap_or(job);
                    if tx.send(load(job)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("thread da prévia");
        Self { signature: String::new(), token: 0, due: None, shown: Shown::Nothing, jobs, loaded }
    }
}

impl App {
    /// Atualiza o painel conforme a seleção (chamado a cada quadro com o painel visível).
    pub(super) fn update_preview(&mut self, ctx: &egui::Context) {
        let selected = &self.results.selected;
        let count = selected.len();
        let single = (count == 1).then(|| selected.first().and_then(|&i| self.results.row(i))).flatten();
        // Modo Conteúdo: o texto procurado vai para a prévia (e muda a assinatura).
        let find = self
            .prefs
            .search_content
            .then(|| crate::content::to_content_query(&self.query).phrase.to_lowercase())
            .filter(|f| !f.is_empty());
        let signature = match single {
            Some(r) => format!("{}|{}|{}|{}|{}|{find:?}", r.full_path(), r.size, r.modified, r.created, r.attrs),
            None if count == 1 => "carregando".into(),
            None => format!("n{count}|{}|{:?}|{:?}", self.results.epoch, selected.first(), selected.last()),
        };
        let pv = &mut self.preview;
        if signature != pv.signature {
            pv.signature = signature;
            pv.token += 1;
            let token = pv.token;
            match single {
                Some(row) => {
                    let job = Job::Single { token, path: row.full_path(), text: wants_text(row), find };
                    pv.shown = Shown::Single { row: row.clone(), thumb: None, text: None };
                    pv.due = Some((Instant::now() + SINGLE_DELAY, job));
                }
                None if count > 1 && count <= MULTI_LIMIT => {
                    let source = self.results.source(selected.iter().copied().collect());
                    pv.shown = Shown::Multi { count, files: None };
                    pv.due = Some((Instant::now() + MULTI_DELAY, Job::Multi { token, source }));
                }
                None => {
                    pv.shown = if count > 1 { Shown::Multi { count, files: None } } else { Shown::Nothing };
                    pv.due = None;
                }
            }
        }
        if let Some((at, _)) = &pv.due {
            let now = Instant::now();
            if now >= *at {
                if let Some((_, job)) = pv.due.take() {
                    let _ = pv.jobs.send(job);
                }
            } else {
                ctx.request_repaint_after(*at - now);
            }
        }
        while let Ok(loaded) = pv.loaded.try_recv() {
            match (loaded, &mut pv.shown) {
                (Loaded::Single { token, thumb, text }, Shown::Single { row, thumb: t, text: x }) if token == pv.token => {
                    *t = thumb.map(|img| icons::texture(ctx, &format!("miniatura:{}", row.full_path()), &img));
                    *x = text;
                }
                (Loaded::Multi { token, files, bytes }, Shown::Multi { files: f, .. }) if token == pv.token => {
                    *f = Some((files, bytes));
                }
                _ => {}
            }
        }
    }

    pub(super) fn preview_panel(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(12.0);
            match &self.preview.shown {
                Shown::Nothing => {
                    ui.label(RichText::new("Selecione um item para ver os detalhes").color(p.text3));
                }
                Shown::Multi { count, files } => {
                    ui.label(RichText::new(format!("{} itens selecionados", format::count(*count))).color(p.text2));
                    if let Some((n, bytes)) = files {
                        ui.label(RichText::new(format!("{} arquivos · {}", format::count(*n), format::size(*bytes))).color(p.text3));
                    }
                }
                Shown::Single { row, thumb, text } => {
                    let size = egui::vec2(ui.available_width(), 180.0);
                    ui.allocate_ui(size, |ui| {
                        ui.centered_and_justified(|ui| match (thumb, self.icons.get(row)) {
                            (Some(t), _) => {
                                ui.add(egui::Image::new(t).max_size(size).maintain_aspect_ratio(true).corner_radius(10));
                            }
                            (None, Some(icon)) => {
                                ui.add(egui::Image::new((icon, egui::vec2(64.0, 64.0))));
                            }
                            (None, None) => {}
                        });
                    });
                    ui.add_space(10.0);
                    ui.add(egui::Label::new(RichText::new(&row.name).font(theme::semibold(15.0)).color(p.text)).wrap());
                    ui.label(RichText::new(subtitle(row)).color(p.text3));
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        let open = egui::Button::new(RichText::new("Abrir").color(p.on_accent)).fill(p.accent).min_size(egui::vec2(72.0, 28.0));
                        if ui.add(open).clicked() {
                            action = Some(Action::Open { reveal: false });
                        }
                        let reveal = format!("{}  Mostrar na pasta", theme::icon::FOLDER_OPEN);
                        if ui.add(egui::Button::new(reveal).min_size(egui::vec2(0.0, 28.0))).clicked() {
                            action = Some(Action::Open { reveal: true });
                        }
                        let copy = egui::Button::new(theme::icon::COPY).min_size(egui::vec2(28.0, 28.0));
                        if ui.add(copy).on_hover_text("Copiar caminho").clicked() {
                            action = Some(Action::CopyText(TextKind::FullPath));
                        }
                    });
                    ui.add_space(14.0);
                    // Achou o texto procurado: o trecho vem antes dos metadados.
                    let found = text.as_ref().filter(|ex| ex.total > 0);
                    if let Some(ex) = found {
                        text_box(ui, ex);
                        ui.add_space(14.0);
                    }
                    details(ui, row);
                    if let Some(ex) = text.as_ref().filter(|_| found.is_none()) {
                        ui.add_space(8.0);
                        text_box(ui, ex);
                    }
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }
}

fn kind(row: &Row) -> String {
    let ext = format::ext_of(&row.name);
    if row.is_dir {
        "Pasta".into()
    } else if ext.is_empty() {
        "Arquivo".into()
    } else {
        format!("Arquivo {}", ext.to_uppercase())
    }
}

/// "Arquivo PDF · 1,5 MB" sob o nome.
fn subtitle(row: &Row) -> String {
    if row.is_dir { kind(row) } else { format!("{} · {}", kind(row), format::size(row.size)) }
}

/// Seção "Informações": rótulo à esquerda, valor à direita, traço fino entre linhas.
const DETAIL_LABEL_W: f32 = 84.0;

fn details(ui: &mut egui::Ui, row: &Row) {
    let p = theme::palette(ui.ctx());
    let kind = kind(row);
    let attrs: Vec<&str> = ATTRS.iter().filter(|(m, _)| row.attrs & m != 0).map(|(_, n)| *n).collect();
    let dash = |s: String| if s.is_empty() { "—".to_string() } else { s };
    let mut lines = vec![("Tipo", kind, false)];
    if !row.is_dir {
        lines.push(("Tamanho", format!("{} ({} bytes)", format::size(row.size), format::count(row.size as usize)), true));
    }
    lines.push(("Pasta", row.path.clone(), false));
    lines.push(("Modificado", dash(format::date(row.modified)), true));
    lines.push(("Criado", dash(format::date(row.created)), true));
    if !attrs.is_empty() {
        lines.push(("Atributos", attrs.join(", "), false));
    }
    ui.label(RichText::new("Informações").font(theme::semibold(12.0)).color(p.text2));
    ui.add_space(2.0);
    for (label, value, data) in lines {
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), egui::Stroke::new(1.0, p.line));
        ui.add_space(6.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(DETAIL_LABEL_W, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(DETAIL_LABEL_W);
                ui.label(RichText::new(label).color(p.text3));
            });
            let text = RichText::new(value).color(p.text);
            ui.add(egui::Label::new(if data { text.font(theme::data_font(12.0)) } else { text }).wrap());
        });
    }
}

/// Prévia de texto com as ocorrências destacadas.
fn text_box(ui: &mut egui::Ui, ex: &Excerpt) {
    let p = theme::palette(ui.ctx());
    if ex.total > 0 {
        let n = if ex.total == 1 { "1 ocorrência".to_string() } else { format!("{} ocorrências", format::count(ex.total)) };
        let from = if ex.first_line > 1 { format!(" · a partir da linha {}", format::count(ex.first_line)) } else { String::new() };
        ui.label(RichText::new(format!("{n}{from}")).small().color(p.text3));
        ui.add_space(2.0);
    }
    let font = theme::code_font(11.5);
    let plain = egui::TextFormat { font_id: font.clone(), color: p.text2, ..Default::default() };
    let mark = egui::TextFormat { font_id: font, color: p.mark_fg, background: p.mark_bg, ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    let mut pos = 0;
    for &(s, e) in &ex.marks {
        job.append(&ex.text[pos..s], 0.0, plain.clone());
        job.append(&ex.text[s..e], 0.0, mark.clone());
        pos = e;
    }
    job.append(&ex.text[pos..], 0.0, plain);
    egui::Frame::new().fill(p.surface2).corner_radius(6).inner_margin(8).show(ui, |ui| {
        ui.add(egui::Label::new(job).wrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_starts_a_few_lines_before_first_match() {
        let text: String = (1..=50).map(|i| if i == 40 { "x IdealDev y\n".to_string() } else { format!("linha {i}\n") }).collect();
        let ex = excerpt(&text, Some("idealdev"));
        assert_eq!(ex.first_line, 37);
        assert!(ex.text.starts_with("linha 37\n"));
        assert_eq!(ex.total, 1);
        let (s, e) = ex.marks[0];
        assert_eq!(&ex.text[s..e], "IdealDev");
    }

    #[test]
    fn excerpt_without_match_shows_the_beginning() {
        let ex = excerpt("a\nb\n", Some("zzz"));
        assert_eq!((ex.first_line, ex.total, ex.text.as_str()), (1, 0, "a\nb\n"));
        assert_eq!(excerpt("a\nb", None).marks, []);
    }
}
