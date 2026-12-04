//! Barra de filtros (escopo, tipos, data, tamanho), opções da busca, modo
//! Conteúdo e cartão de ajuda.

use eframe::egui::{self, RichText};

use super::layout::{width_class, WidthClass};
use super::App;
use super::scope;
use crate::theme;
use crate::prefs::Tab;
use crate::widgets::{capsule, clear_button, pill, segmented, switch};

/// Quantos tipos ficam como cápsulas; o resto vai para o "Mais".
const PRIMARY_CHIPS: usize = 3;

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

/// Rótulo da pílula "Mais": o tipo escolhido, se for um dos que estão no menu.
fn more_label(chip: &str, options: &[(&'static str, &'static str)]) -> &'static str {
    options.iter().find(|(prefix, _)| *prefix == chip).map_or("Mais", |(_, label)| *label)
}

/// Pílula "Mais" com os tipos listados em `options`; devolve se o tipo mudou.
fn more_chips_pill(ui: &mut egui::Ui, chip: &mut String, options: &[(&'static str, &'static str)]) -> bool {
    let active = options.iter().any(|(prefix, _)| *prefix == chip.as_str());
    let resp = pill(ui, more_label(chip, options), active);
    let mut picked = None;
    egui::Popup::menu(&resp).width(190.0).show(|ui| {
        for (prefix, label) in options {
            if check_row(ui, *prefix == chip.as_str(), label) {
                picked = Some((*prefix).to_string());
            }
        }
    });
    match picked {
        Some(v) if v != *chip => {
            egui::Popup::close_all(ui.ctx());
            *chip = v;
            true
        }
        Some(_) => {
            egui::Popup::close_all(ui.ctx());
            false
        }
        None => false,
    }
}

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

/// Linha de menu com marca de seleção à esquerda; devolve se foi clicada.
fn check_row(ui: &mut egui::Ui, on: bool, text: &str) -> bool {
    let p = theme::palette(ui.ctx());
    let check = RichText::new(if on { theme::icon::CHECK } else { " " }).font(theme::icon_font(11.0)).color(p.accent);
    ui.horizontal(|ui| {
        ui.add_sized([14.0, 22.0], egui::Label::new(check));
        ui.add(egui::Button::new(text).frame(false).min_size(egui::vec2(ui.available_width(), 22.0))).clicked()
    })
    .inner
}

/// Pílula com menu de opções; devolve se o valor mudou.
fn menu_pill(ui: &mut egui::Ui, value: &mut String, options: &[(&str, &str)]) -> bool {
    let active = !value.is_empty();
    let label = options.iter().find(|(v, _)| v == value).map_or(options[0].1, |(_, l)| l);
    let resp = pill(ui, label, active);
    let mut picked = None;
    egui::Popup::menu(&resp).width(190.0).show(|ui| {
        for (i, (v, l)) in options.iter().enumerate() {
            let text = if i == 0 { format!("Qualquer {}", l.to_lowercase()) } else { (*l).to_string() };
            if check_row(ui, v == value, &text) {
                picked = Some((*v).to_string());
            }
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
        let mut mode = usize::from(self.prefs.search_content);
        let resp = segmented(ui, &mut mode, &["Nome", "Conteúdo"], height)
            .on_hover_text("Buscar pelo nome ou pelo texto dentro dos arquivos (Alt+T)");
        if resp.changed() && self.prefs.search_content != (mode == 1) {
            self.toggle_content_mode();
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
        let in_busca = self.prefs.tab == Tab::Busca;
        self.prefs.search_content = !self.prefs.search_content;
        self.focus_search = true;
        // `set_tab` já refaz a busca ao entrar na Busca; só buscar aqui se já estava nela.
        if in_busca {
            self.save_prefs();
            self.search(false);
        } else {
            self.set_tab(Tab::Busca);
        }
    }

    pub(super) fn filter_bar(&mut self, ui: &mut egui::Ui) {
        // Janela estreita: uma linha que rola na horizontal (chips não quebram). Larga: quebra em linhas.
        let changed = if width_class(ui.available_width()) == WidthClass::Compact {
            egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| ui.horizontal(|ui| self.filter_row(ui)).inner).inner
        } else {
            ui.horizontal_wrapped(|ui| self.filter_row(ui)).inner
        };
        if changed {
            self.search(false);
        }
    }

    /// Escopo, tipos, data e tamanho. Devolve se algum filtro mudou.
    fn filter_row(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.spacing_mut().item_spacing.x = 2.0;
        self.scope_button(ui);
        ui.add_space(10.0);
        // Largura Compact: nenhum tipo vira cápsula; todos ficam no menu, para a linha caber.
        let compact = width_class(ui.available_width()) == WidthClass::Compact;
        let (capsules, menu) = if compact { (&CHIPS[..0], &CHIPS[..]) } else { (&CHIPS[..PRIMARY_CHIPS], &CHIPS[PRIMARY_CHIPS..]) };
        for (prefix, label) in capsules {
            let on = self.chip == *prefix;
            if capsule(ui, label, on).clicked() && !on {
                self.chip = (*prefix).to_string();
                changed = true;
            }
        }
        changed |= more_chips_pill(ui, &mut self.chip, menu);
        ui.add_space(10.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        changed |= menu_pill(ui, &mut self.date_filter, &DATES);
        changed |= menu_pill(ui, &mut self.size_filter, &SIZES);
        changed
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

/// Filtros da barra mais a pasta do "Em:" (que corta candidatos no serviço).
pub(super) fn filter_query(scope: Option<&str>, bar: &[&str]) -> Option<String> {
    let scope = scope.map(scope::filter);
    let parts: Vec<&str> = scope.as_deref().into_iter().chain(bar.iter().copied()).filter(|s| !s.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::filter_query;

    #[test]
    fn more_label_names_the_chosen_extra_type_or_falls_back_to_mais() {
        let extra = &super::CHIPS[super::PRIMARY_CHIPS..];
        assert_eq!(super::more_label("", extra), "Mais");
        assert_eq!(super::more_label("doc:", extra), "Mais");
        assert_eq!(super::more_label("pic:", extra), "Imagens");
        assert_eq!(super::more_label("exe:", extra), "Executáveis");
        assert_eq!(super::more_label("doc:", &super::CHIPS), "Documentos");
    }

    #[test]
    fn filter_query_puts_scope_first_and_skips_empty() {
        assert_eq!(filter_query(None, &["", "", ""]), None);
        assert_eq!(filter_query(Some(r"E:\projetos"), &["", "", ""]).as_deref(), Some(r#""E:\projetos\""#));
        assert_eq!(filter_query(Some("C:"), &["doc:", "dm:hoje", ""]).as_deref(), Some(r#""C:\" doc: dm:hoje"#));
        assert_eq!(filter_query(None, &["pic:", "", "size:>1gb"]).as_deref(), Some("pic: size:>1gb"));
    }
}
