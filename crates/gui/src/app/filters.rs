//! Barra de filtros (escopo, tipos, data, tamanho), opções da busca, modo
//! Conteúdo e cartão de ajuda.

use eframe::egui::{self, RichText};

use super::App;
use crate::theme;
use crate::widgets::{capsule, clear_button, pill, segmented, switch};

/// Filtros por tipo: (prefixo na consulta, rótulo).
const CHIPS: [(&str, &str); 8] = [
    ("", "Tudo"),
    ("pasta:", "Pastas"),
    ("doc:", "Documentos"),
    ("pic:", "Imagens"),
    ("audio:", "Áudio"),
    ("video:", "Vídeo"),
    ("zip:", "Compactados"),
    ("exe:", "Executáveis"),
];

/// (filtro, rótulo); o primeiro é "sem filtro" e dá nome à pílula.
const DATES: [(&str, &str); 7] = [
    ("", "Data"),
    ("dm:hoje", "Hoje"),
    ("dm:ontem", "Ontem"),
    ("dm:ultimos7dias", "Últimos 7 dias"),
    ("dm:ultimos30dias", "Últimos 30 dias"),
    ("dm:esteano", "Este ano"),
    ("dm:<ultimos1anos", "Há mais de 1 ano"),
];

const SIZES: [(&str, &str); 6] = [
    ("", "Tamanho"),
    ("size:vazio", "Vazio"),
    ("size:<100kb", "< 100 KB"),
    ("size:100kb..10mb", "100 KB – 10 MB"),
    ("size:10mb..1gb", "10 MB – 1 GB"),
    ("size:>1gb", "> 1 GB"),
];

/// Opções da busca: (rótulo, atalho, tecla Alt+). Só "Aa" vale no modo Conteúdo.
pub(super) const OPTIONS: [(&str, &str, egui::Key); 4] = [
    ("Diferenciar maiúsculas", "Alt+C", egui::Key::C),
    ("Palavra inteira", "Alt+W", egui::Key::W),
    ("Buscar também no caminho", "Alt+U", egui::Key::U),
    ("Expressão regular", "Alt+R", egui::Key::R),
];

const OPTIONS_POPUP_W: f32 = 300.0;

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

/// Pílula com menu de opções; devolve se o valor mudou.
fn menu_pill(ui: &mut egui::Ui, value: &mut String, options: &[(&str, &str)]) -> bool {
    let p = theme::palette(ui.ctx());
    let active = !value.is_empty();
    let label = options.iter().find(|(v, _)| v == value).map_or(options[0].1, |(_, l)| l);
    let resp = pill(ui, label, active);
    let mut picked = None;
    egui::Popup::menu(&resp).width(190.0).show(|ui| {
        for (i, (v, l)) in options.iter().enumerate() {
            let text = if i == 0 { format!("Qualquer {}", l.to_lowercase()) } else { (*l).to_string() };
            let on = v == value;
            let check = RichText::new(if on { theme::icon::CHECK } else { " " }).font(theme::icon_font(11.0)).color(p.accent);
            ui.horizontal(|ui| {
                ui.add_sized([14.0, 22.0], egui::Label::new(check));
                if ui.add(egui::Button::new(text).frame(false).min_size(egui::vec2(ui.available_width(), 22.0))).clicked() {
                    picked = Some((*v).to_string());
                }
            });
        }
    });
    if active && clear_button(ui, "Limpar filtro") {
        picked = Some(String::new());
    }
    match picked {
        Some(v) if v != *value => {
            egui::Popup::close_all(ui.ctx());
            *value = v;
            true
        }
        Some(_) => {
            egui::Popup::close_all(ui.ctx());
            false
        }
        None => false,
    }
}

impl App {
    /// `[ Nome | Conteúdo ]` ao lado da caixa de busca (Alt+T alterna).
    pub(super) fn mode_switch(&mut self, ui: &mut egui::Ui, height: f32) {
        let mut mode = if self.prefs.space_mode { 2 } else { usize::from(self.prefs.search_content) };
        let resp = segmented(ui, &mut mode, &["Nome", "Conteúdo", "Espaço"], height)
            .on_hover_text("Buscar pelo nome, pelo texto dentro dos arquivos (Alt+T) ou ver o que ocupa espaço no disco");
        if resp.changed() {
            if mode == 2 {
                self.set_space_mode(true);
            } else {
                self.prefs.space_mode = false;
                if self.prefs.search_content != (mode == 1) {
                    self.toggle_content_mode();
                } else {
                    self.set_space_mode(false);
                }
            }
        }
    }

    /// Botão "Opções" dentro da caixa de busca, com as quatro opções num popover.
    pub(super) fn options_button(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let o = &self.prefs.options;
        let active = [o.match_case, o.whole_word, o.match_path, o.regex];
        let n = if self.prefs.search_content { usize::from(o.match_case) } else { active.iter().filter(|a| **a).count() };
        let mut job = egui::text::LayoutJob::default();
        let color = if n > 0 { p.accent } else { p.text3 };
        RichText::new(theme::icon::OPTIONS).font(theme::icon_font(14.0)).color(color).append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        if n > 0 {
            RichText::new(format!(" {n}")).color(color).append_to(&mut job, ui.style(), egui::FontSelection::Default, egui::Align::Center);
        }
        let fill = if n > 0 { p.accent_soft } else { egui::Color32::TRANSPARENT };
        let resp = ui.add(egui::Button::new(job).fill(fill).corner_radius(8)).on_hover_text("Opções da busca");
        let mut changed = false;
        egui::Popup::menu(&resp)
            .width(OPTIONS_POPUP_W)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| changed = self.options_popover(ui));
        if changed {
            self.save_prefs();
            self.search(false);
        }
    }

    fn options_popover(&mut self, ui: &mut egui::Ui) -> bool {
        let p = theme::palette(ui.ctx());
        let content = self.prefs.search_content;
        let o = &mut self.prefs.options;
        let flags = [&mut o.match_case, &mut o.whole_word, &mut o.match_path, &mut o.regex];
        let mut changed = false;
        ui.add_space(2.0);
        for (i, ((label, shortcut, _), flag)) in OPTIONS.iter().zip(flags).enumerate() {
            // No modo Conteúdo só "Aa" se aplica: as outras se referem ao nome.
            let enabled = !content || i == 0;
            ui.add_enabled_ui(enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(28.0);
                    ui.label(*label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= switch(ui, flag).changed();
                        ui.label(RichText::new(*shortcut).small().color(p.text3));
                    });
                });
            });
        }
        if content {
            ui.add_space(2.0);
            ui.label(RichText::new("No modo Conteúdo, só a primeira opção se aplica.").small().color(p.text3));
        }
        changed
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
        self.prefs.space_mode = false;
        self.prefs.search_content = !self.prefs.search_content;
        self.save_prefs();
        self.focus_search = true;
        self.search(false);
    }

    pub(super) fn filter_bar(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        // Quebra em linhas quando a janela é estreita, em vez de sobrepor.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            self.scope_button(ui);
            ui.add_space(10.0);
            for (prefix, label) in CHIPS {
                let on = self.chip == prefix;
                if capsule(ui, label, on).clicked() && !on {
                    self.chip = prefix.to_string();
                    changed = true;
                }
            }
            ui.add_space(10.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            changed |= menu_pill(ui, &mut self.date_filter, &DATES);
            changed |= menu_pill(ui, &mut self.size_filter, &SIZES);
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
}

/// Cartão com a sintaxe; devolve o exemplo clicado.
fn help_card(ui: &mut egui::Ui) -> Option<&'static str> {
    /// Mesma coluna de exemplos em todas as seções.
    const CODE_W: f32 = 200.0;
    let p = theme::palette(ui.ctx());
    let mut picked = None;
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Sintaxe de busca").font(theme::semibold(14.0)).color(p.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("Clique num exemplo para usar").small().color(p.text3));
        });
    });
    ui.add_space(6.0);
    egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
        for (title, rows) in HELP {
            ui.add_space(6.0);
            ui.label(RichText::new(title).small().color(p.text3));
            ui.add_space(2.0);
            egui::Grid::new(title).num_columns(2).min_col_width(CODE_W).spacing([12.0, 6.0]).show(ui, |ui| {
                for (code, desc) in rows {
                    let code_text = RichText::new(*code).font(theme::code_font(12.0)).color(p.text);
                    if title == "Atalhos" {
                        ui.label(code_text);
                    } else {
                        let chip = egui::Button::new(code_text).fill(p.surface3).stroke(egui::Stroke::NONE).corner_radius(6);
                        if ui.add(chip).on_hover_text("Usar na busca").clicked() {
                            picked = Some(*code);
                        }
                    }
                    ui.label(RichText::new(*desc).color(p.text2));
                    ui.end_row();
                }
            });
        }
    });
    picked
}
