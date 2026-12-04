//! Barra superior, barra de ferramentas, caixa de busca e estados vazios.

use super::*;

impl App {
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui) {
        self.tab_bar(ui);
        ui.add_space(theme::space::S2);
        // Da direita para a esquerda: ferramentas, modo e, com o resto, a busca.
        let size = egui::vec2(ui.available_width(), SEARCH_BOX_H);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(Align::Center), |ui| {
            self.tools(ui);
            ui.add_space(theme::space::S1);
            let tab = self.prefs.tab;
            if !has_search_box(tab) {
                self.tab_filter_box(ui, tab);
                return;
            }
            if tab == Tab::Busca {
                self.mode_switch(ui, SEARCH_BOX_H);
            }
            ui.add_space(theme::space::S1);
            ui.allocate_ui(egui::vec2(ui.available_width(), SEARCH_BOX_H), |ui| self.search_box(ui));
        });
    }

    pub(super) fn tool_button(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
        let btn = egui::Button::new(RichText::new(glyph).font(theme::icon_font(15.0)))
            .min_size(egui::vec2(32.0, SEARCH_BOX_H))
            .frame(false);
        ui.add(btn).on_hover_text(tip)
    }

    /// Avisa uma vez de cada versão nova e de cada erro; fecha para o instalador.
    pub(super) fn poll_update(&mut self, ctx: &egui::Context) {
        use crate::update::Phase;
        let st = self.updater.status();
        if let Some(r) = st.available.as_ref().filter(|r| self.update_seen.as_ref() != Some(&r.version)) {
            self.update_seen = Some(r.version.clone());
            self.toast(format!("BuscaUltra {} disponível. Clique em Atualizar.", r.version));
        }
        if let Some(e) = st.error.filter(|e| self.update_error_seen.as_ref() != Some(e)) {
            self.update_error_seen = Some(e.clone());
            self.toast_error(e);
        }
        if st.phase == Phase::Installing && !self.quitting {
            self.save_prefs();
            self.quit(ctx);
        }
    }

    /// Botão Atualizar, pulsando, enquanto há versão nova.
    pub(super) fn update_button(&mut self, ui: &mut egui::Ui) {
        use crate::update::Phase;
        const PULSE_HZ: f64 = 0.8;
        const FRAME_MS: u64 = 40;
        let st = self.updater.status();
        let Some(release) = &st.available else { return };
        let p = theme::palette(ui.ctx());
        let busy = matches!(st.phase, Phase::Downloading | Phase::Installing);
        let label = if busy { "Atualizando…" } else { "Atualizar" };
        let button = egui::Button::new(RichText::new(label).color(p.on_accent).strong())
            .fill(p.accent)
            .corner_radius(14)
            .min_size(egui::vec2(0.0, 30.0));
        let resp = ui.add_enabled(!busy, button).on_hover_text(format!("Instalar a versão {} agora", release.version));
        if busy {
            ui.add(egui::Spinner::new());
        } else {
            // Brilho que respira em volta do botão.
            let t = ((ui.input(|i| i.time) * PULSE_HZ * std::f64::consts::TAU).sin() * 0.5 + 0.5) as f32;
            let glow = p.accent.gamma_multiply(0.15 + 0.45 * (1.0 - t));
            ui.painter().rect_stroke(resp.rect.expand(1.5 + 3.0 * t), 14.0 + 3.0 * t, egui::Stroke::new(2.0, glow), egui::StrokeKind::Outside);
            ui.ctx().request_repaint_after(Duration::from_millis(FRAME_MS));
        }
        if resp.clicked() {
            self.updater.install();
        }
        ui.add_space(theme::space::S2);
    }

    /// Em ordem inversa (o layout é da direita para a esquerda): ⋯ fica na ponta.
    pub(super) fn tools(&mut self, ui: &mut egui::Ui) {
        let more = Self::tool_button(ui, theme::icon::MORE, "Mais");
        let mut pick = None;
        let mut who_file = false;
        egui::Popup::menu(&more).width(240.0).show(|ui| {
            if widgets::menu_item(ui, "Exportar resultados…", "Ctrl+E") {
                pick = Some(false);
            }
            if widgets::menu_item(ui, "Configurações", "Ctrl+,") {
                pick = Some(true);
            }
            if widgets::menu_item(ui, "Quem está usando um arquivo…", "") {
                who_file = true;
            }
        });
        if who_file {
            egui::Popup::close_all(ui.ctx());
            self.pick_file_for_who(ui.ctx());
        }
        if let Some(settings) = pick {
            egui::Popup::close_all(ui.ctx());
            if settings { self.open_settings() } else { self.export() }
        }
        // Rotulado quando há largura; na compacta, só o ícone com a dica.
        let details = widgets::Action {
            id: "detalhes",
            label: "Detalhes",
            icon: theme::icon::PREVIEW,
            variant: widgets::Variant::Ghost,
            enabled: true,
            disabled_reason: None,
            shortcut: Some("Alt+P"),
        };
        if widgets::action_bar(ui, &[details], &[]).is_some() {
            self.toggle_preview(ui.ctx());
        }
        self.help_button(ui);
        let fav = Self::tool_button(ui, theme::icon::STAR, "Favoritos e recentes");
        let mut fav_choice = None;
        egui::Popup::menu(&fav).show(|ui| fav_choice = menu::favorites_menu(ui, self));
        if let Some(c) = fav_choice {
            egui::Popup::close_all(ui.ctx());
            self.apply_favorite_choice(c);
        }
        self.update_button(ui);
    }

    /// Alterna o painel de detalhes do modo que estiver visível: na faixa Compact é `compact_preview`
    /// (só da sessão); nas demais, a preferência salva `prefs.show_preview`.
    pub(super) fn toggle_preview(&mut self, ctx: &egui::Context) {
        if super::layout::janela_compacta(ctx) {
            self.compact_preview = !self.compact_preview;
            return;
        }
        self.prefs.show_preview = !self.prefs.show_preview;
        self.save_prefs();
    }

    pub(super) fn search_box(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let border = if self.search_error.is_some() { p.danger } else { p.line };
        egui::Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, border))
            .corner_radius(10)
            .inner_margin(egui::Margin { left: 12, right: 4, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.set_height(SEARCH_BOX_H);
                // Explícito: o pai é da direita para a esquerda e `horizontal` herdaria isso.
                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(theme::icon::SEARCH).font(theme::icon_font(15.0)).color(p.text3));
                    // Estreita: a dica perde o exemplo (que sairia cortado).
                    let example = ui.available_width() >= EXAMPLE_HINT_W;
                    let hint = match (self.prefs.search_content, example) {
                        (true, true) => "Texto dentro dos arquivos…   ex.: senha ext:txt   ou   TODO C:\\projetos",
                        (true, false) => "Texto dentro dos arquivos…",
                        (false, true) => "Buscar arquivos e pastas…   ex.: relatorio *.pdf dm:hoje",
                        (false, false) => "Buscar arquivos e pastas…",
                    };
                    // Da direita para a esquerda: botões e "limpar" primeiro; o texto fica com o resto.
                    let resp = ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        self.options_button(ui);
                        if !self.query.is_empty() {
                            let clear = egui::Button::new(RichText::new(theme::icon::CLEAR).font(theme::icon_font(11.0))).frame(false);
                            if ui.add(clear).on_hover_text("Limpar (Esc)").clicked() {
                                self.query.clear();
                                self.focus_search = true;
                                self.search(false);
                            }
                        }
                        let edit = egui::TextEdit::singleline(&mut self.query)
                            .id(self.search_id)
                            .hint_text(hint)
                            .frame(egui::Frame::NONE)
                            .font(egui::FontId::proportional(15.0))
                            .desired_width(ui.available_width());
                        ui.add(edit)
                    }).inner;
                    if let Some(e) = &self.search_error {
                        resp.clone().on_hover_text(e);
                    }
                    if self.focus_search {
                        resp.request_focus();
                        self.focus_search = false;
                    }
                    if resp.changed() {
                        self.search_typed();
                    }
                });
            });
    }

    pub(super) fn empty_state(&mut self, ui: &mut egui::Ui) {
        if matches!(self.empty, Empty::Normal) && self.searching {
            return;
        }
        let content = self.prefs.search_content;
        let pick = "Escolher pasta…";
        let (glyph, title, text, button) = match &self.empty {
            Empty::ServiceDown => (
                theme::icon::BOLT,
                "O serviço de indexação não está rodando".to_string(),
                "O BuscaUltra usa um serviço do Windows para ler a MFT e manter o índice em tempo real.\nEle precisa de permissão de administrador uma única vez.".to_string(),
                Some("Instalar serviço"),
            ),
            Empty::Hint(title, text) => {
                let button = (content && self.prefs.scope.is_none()).then_some(pick);
                (if content { theme::icon::DOC } else { theme::icon::SEARCH }, title.clone(), text.clone(), button)
            }
            Empty::Normal => (
                theme::icon::SEARCH,
                "Nada encontrado".to_string(),
                if self.content_partial() {
                    "O índice de conteúdo ainda não terminou. Escolha uma pasta para buscar em tudo agora.".to_string()
                } else {
                    "Tente menos palavras, remova filtros ou use curingas como *.pdf. Pressione F1 para ver a sintaxe.".to_string()
                },
                self.content_partial().then_some(pick),
            ),
        };
        let clicked = empty_view(ui, glyph, &title, &text, button);
        match (clicked, &self.empty) {
            (true, Empty::ServiceDown) => self.install_service(),
            (true, _) => self.pick_scope_folder(),
            _ => {}
        }
    }
}
