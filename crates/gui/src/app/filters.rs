//! Barra de filtros (tipo, data, tamanho), botões de opção da busca, modo
//! Conteúdo, banner de indexação e cartão de ajuda.

use buscaultra_core::protocol::VolumeState;
use eframe::egui::{self, Color32, RichText};

use super::App;
use crate::theme;

/// Filtros por tipo: (prefixo na consulta, rótulo, cor do marcador).
const CHIPS: [(&str, &str, u32); 8] = [
    ("", "Tudo", 0x8a8a99),
    ("pasta:", "Pastas", 0xffc857),
    ("doc:", "Documentos", 0x4ea8ff),
    ("pic:", "Imagens", 0x3ddc97),
    ("audio:", "Áudio", 0xff7ab6),
    ("video:", "Vídeo", 0xb388ff),
    ("zip:", "Compactados", 0xff9f43),
    ("exe:", "Executáveis", 0xff6b7a),
];

const DATES: [(&str, &str); 7] = [
    ("", "qualquer data"),
    ("dm:hoje", "hoje"),
    ("dm:ontem", "ontem"),
    ("dm:ultimos7dias", "últimos 7 dias"),
    ("dm:ultimos30dias", "últimos 30 dias"),
    ("dm:esteano", "este ano"),
    ("dm:<ultimos1anos", "há mais de 1 ano"),
];

const SIZES: [(&str, &str); 6] = [
    ("", "qualquer tamanho"),
    ("size:vazio", "vazio"),
    ("size:<100kb", "< 100 KB"),
    ("size:100kb..10mb", "100 KB – 10 MB"),
    ("size:10mb..1gb", "10 MB – 1 GB"),
    ("size:>1gb", "> 1 GB"),
];

/// Opções da busca: (rótulo, dica, atalho Alt+tecla).
pub(super) const OPTIONS: [(&str, &str, egui::Key); 4] = [
    ("Aa", "Diferenciar maiúsculas/minúsculas (Alt+C)", egui::Key::C),
    ("ab", "Palavra inteira (Alt+W)", egui::Key::W),
    ("C:\\", "Buscar também no caminho (Alt+U)", egui::Key::U),
    (".*", "Expressão regular (Alt+R)", egui::Key::R),
];

const HELP: [(&str, &[(&str, &str)]); 6] = [
    ("Básico", &[
        ("relatorio final", "nomes com as duas palavras (E)"),
        ("foto | imagem", "uma OU outra"),
        ("!temp", "sem a palavra (NÃO)"),
        ("<jpg | png> praia", "agrupamento com < >"),
        ("\"nota fiscal\"", "texto exato com espaço"),
    ]),
    ("Curingas e caminho", &[
        ("*.pdf", "nome inteiro casando com curinga"),
        ("relat??.docx", "? = um caractere"),
        ("C:\\Users\\ projeto", "texto com \\ busca no caminho"),
        ("parent:C:\\Downloads", "só itens diretamente nessa pasta"),
        ("path:backup", "procura também no caminho"),
    ]),
    ("Tipos", &[
        ("pasta:", "só pastas (folder:)"),
        ("arquivo:", "só arquivos (file:)"),
        ("ext:pdf;docx", "por extensão"),
        ("imagem:  video:  audio:", "também doc:  zip:  exe:"),
    ]),
    ("Tamanho e datas", &[
        ("size:>100mb", "maior que 100 MB (kb, mb, gb)"),
        ("size:1mb..10mb", "intervalo"),
        ("dm:hoje", "modificados hoje (ontem, estasemana, estemes…)"),
        ("dm:ultimos7dias", "também ultimos3horas, ultimos2semanas"),
        ("dm:2024  dc:31/12/2023", "ano, mês ou dia (dm = modificado, dc = criado)"),
    ]),
    ("Avançado", &[
        ("regex:^IMG_\\d+", "expressão regular"),
        ("case:Readme", "diferencia maiúsculas"),
        ("ww:ata", "palavra inteira"),
        ("content:\"senha\" ext:txt", "busca dentro dos arquivos (mais lento)"),
        ("dupe: ext:mp3", "nomes duplicados"),
        ("attrib:H", "atributos (R H S A C E…)"),
        ("depth:2  len:>50", "profundidade e tamanho do nome"),
    ]),
    ("Atalhos", &[
        ("Enter / Ctrl+Enter", "abrir / mostrar na pasta"),
        ("Ctrl+C  Ctrl+X", "copiar / recortar arquivos"),
        ("Ctrl+Shift+C", "copiar caminho completo"),
        ("F2  Del  Shift+Del", "renomear / lixeira / excluir de vez"),
        ("Alt+Enter", "propriedades"),
        ("Ctrl+Alt+Espaço", "mostrar/ocultar de qualquer lugar"),
    ]),
];

fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Botão alternável no estilo "pílula".
fn toggle(ui: &mut egui::Ui, on: bool, text: RichText, tip: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let fill = if on { p.sel } else { Color32::TRANSPARENT };
    let stroke = egui::Stroke::new(1.0, if on { p.sel_line } else { Color32::TRANSPARENT });
    let text = text.color(if on { p.text } else { p.text2 });
    ui.add(egui::Button::new(text).fill(fill).stroke(stroke).corner_radius(6)).on_hover_text(tip).clicked()
}

/// Largura de cada menu de data/tamanho.
const SELECT_W: f32 = 150.0;

fn select(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[(&str, &str)]) -> bool {
    let p = theme::palette(ui.ctx());
    let current = options.iter().find(|(v, _)| v == value).map_or(options[0].1, |(_, l)| l);
    let mut changed = false;
    let text = RichText::new(current).color(if value.is_empty() { p.text2 } else { p.accent });
    egui::ComboBox::from_id_salt(id).selected_text(text).width(SELECT_W).show_ui(ui, |ui| {
        for (v, l) in options {
            changed |= ui.selectable_value(value, (*v).to_string(), *l).changed();
        }
    });
    changed
}

impl App {
    /// Botões dentro da caixa de busca: Conteúdo e as quatro opções.
    pub(super) fn option_toggles(&mut self, ui: &mut egui::Ui, compact: bool) {
        let label = if compact { theme::icon::DOC.to_string() } else { format!("{}  Conteúdo", theme::icon::DOC) };
        let content = RichText::new(label).font(egui::FontId::proportional(12.5));
        if toggle(ui, self.prefs.search_content, content, "Buscar o texto dentro dos arquivos (Alt+T)") {
            self.toggle_content_mode();
        }
        let opts = &mut self.prefs.options;
        let flags = [&mut opts.match_case, &mut opts.whole_word, &mut opts.match_path, &mut opts.regex];
        let mut changed = false;
        for ((label, tip, _), flag) in OPTIONS.iter().zip(flags) {
            if toggle(ui, *flag, RichText::new(*label).font(theme::data_font(12.0)), tip) {
                *flag = !*flag;
                changed = true;
            }
        }
        if changed {
            self.save_prefs();
            self.search(false);
        }
    }

    /// Alt+C/W/U/R.
    pub(super) fn toggle_option(&mut self, k: usize) {
        let o = &mut self.prefs.options;
        let flag = [&mut o.match_case, &mut o.whole_word, &mut o.match_path, &mut o.regex].into_iter().nth(k);
        if let Some(f) = flag {
            *f = !*f;
            self.save_prefs();
            self.search(false);
        }
    }

    pub(super) fn toggle_content_mode(&mut self) {
        self.prefs.search_content = !self.prefs.search_content;
        self.save_prefs();
        self.focus_search = true;
        self.search(false);
    }

    pub(super) fn filter_bar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut changed = false;
        // Quebra em linhas quando a janela é estreita, em vez de sobrepor.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (prefix, label, color) in CHIPS {
                let on = self.chip == prefix;
                let text = RichText::new(format!("●  {label}"));
                let job = text.color(if on { p.text } else { p.text2 });
                let fill = if on { p.surface3 } else { p.surface };
                let stroke = egui::Stroke::new(1.0, if on { hex(color) } else { p.line });
                let resp = ui.add(egui::Button::new(job).fill(fill).stroke(stroke).corner_radius(12));
                // Pinta o marcador com a cor do tipo por cima do "●".
                let dot = egui::pos2(resp.rect.left() + 13.0, resp.rect.center().y);
                ui.painter().circle_filled(dot, 3.5, hex(color));
                if resp.clicked() && !on {
                    self.chip = prefix.to_string();
                    changed = true;
                }
            }
            // Menus alinhados à direita se couberem na linha dos chips; senão, na próxima.
            let spacing = ui.spacing().item_spacing.x;
            let selects_w = 2.0 * (SELECT_W + ui.spacing().button_padding.x * 2.0 + ui.spacing().icon_width) + 4.0 * spacing;
            // A estimativa só decide a linha; a posição vem do layout (encostado na borda).
            let room = ui.max_rect().right() - ui.cursor().min.x;
            if room >= selects_w {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    changed |= select(ui, "filtro-tamanho", &mut self.size_filter, &SIZES);
                    changed |= select(ui, "filtro-data", &mut self.date_filter, &DATES);
                });
            } else {
                ui.end_row();
                changed |= select(ui, "filtro-data", &mut self.date_filter, &DATES);
                changed |= select(ui, "filtro-tamanho", &mut self.size_filter, &SIZES);
            }
        });
        if changed {
            self.search(false);
        }
    }

    pub(super) fn help_button(&mut self, ui: &mut egui::Ui) {
        let resp = Self::tool_button(ui, theme::icon::HELP, "Sintaxe de busca (F1)");
        if std::mem::take(&mut self.open_help) {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
        }
        let mut picked = None;
        egui::Popup::menu(&resp).width(560.0).show(|ui| picked = help_card(ui));
        if let Some(example) = picked {
            egui::Popup::close_all(ui.ctx());
            let first = example.split("  ").next().unwrap_or(example);
            let q = self.query.trim();
            self.query = if q.is_empty() { first.to_string() } else { format!("{q} {first}") };
            self.focus_search = true;
            self.search(false);
        }
    }

    /// Indexando / serviço sem privilégio. Devolve se algo foi desenhado.
    pub(super) fn banner(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.status else { return };
        let p = theme::palette(ui.ctx());
        let scanning: Vec<&str> = s.volumes.iter().filter(|v| v.state == VolumeState::Scanning).map(|v| v.root.as_str()).collect();
        let not_elevated = !s.elevated && !s.volumes.is_empty();
        if scanning.is_empty() && !not_elevated {
            return;
        }
        let (fill, color) = if scanning.is_empty() { (p.surface2, p.warn) } else { (p.surface2, p.accent) };
        let mut fix = false;
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.5)))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if scanning.is_empty() {
                        ui.label(RichText::new("Serviço sem privilégio de administrador: usando varredura lenta em vez da MFT.").color(p.warn));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| fix = ui.button("Corrigir").clicked());
                    } else {
                        ui.add(egui::Spinner::new().color(p.accent));
                        ui.label(format!("Indexando {}…", scanning.join(", ")));
                    }
                });
            });
        if fix {
            self.install_service();
        }
    }
}

/// Cartão com a sintaxe; devolve o exemplo clicado.
fn help_card(ui: &mut egui::Ui) -> Option<&'static str> {
    let p = theme::palette(ui.ctx());
    let mut picked = None;
    egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
        for (title, rows) in HELP {
            ui.label(RichText::new(title).font(theme::semibold(13.0)).color(p.text));
            egui::Grid::new(title).num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                for (code, desc) in rows {
                    let code_text = RichText::new(*code).font(theme::data_font(12.0)).color(p.mark_fg);
                    if title == "Atalhos" {
                        ui.label(code_text);
                    } else if ui.add(egui::Button::new(code_text).fill(p.surface2).small()).on_hover_text("Aplicar").clicked() {
                        picked = Some(*code);
                    }
                    ui.label(RichText::new(*desc).color(p.text2));
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
        }
    });
    picked
}
