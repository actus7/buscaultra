//! Busca: envia consultas ao serviço, recebe respostas e atualiza a lista e o status.

use super::*;
use buscaultra_core::search::SortField;

/// Divide as colunas da Busca em ordem principal, sentido e desempates. Sem colunas,
/// a ordem padrão é nome crescente.
fn search_sort(keys: &[(SortField, bool)]) -> (SortField, bool, Vec<(SortField, bool)>) {
    let (sort, descending) = keys.first().copied().unwrap_or((SortField::Name, false));
    (sort, descending, keys.iter().skip(1).copied().collect())
}

impl App {
    pub(super) fn params(&self) -> SearchParams {
        let mut options = self.prefs.options.clone();
        let query = if self.prefs.search_content {
            // No modo conteúdo só "Aa" vale: as outras opções se referem ao nome.
            options.whole_word = false;
            options.match_path = false;
            options.regex = false;
            to_content_query(&self.query).query
        } else {
            self.query.clone()
        };
        let (sort, descending, then_by) = search_sort(self.prefs.sort.keys());
        SearchParams {
            query,
            filter_query: filter_query(self.prefs.scope.as_deref(), &[&self.chip, &self.date_filter, &self.size_filter]),
            options,
            sort,
            descending,
            then_by,
            offset: 0,
            count: PAGE,
            snapshot: None,
            cancel_key: None,
            skip_missing: false,
        }
    }

    /// Conteúdo sem pasta nem filtro com o índice incompleto: o serviço pula o
    /// que ainda não foi indexado, então os resultados saem parciais.
    pub(super) fn content_partial(&self) -> bool {
        let ready = self.status.as_ref().and_then(|s| s.content.as_ref()).is_none_or(|c| c.ready);
        let filtered = self.prefs.scope.is_some()
            || !self.chip.is_empty()
            || !self.date_filter.is_empty()
            || !self.size_filter.is_empty()
            || to_content_query(&self.query).has_filter;
        self.prefs.search_content && !ready && !filtered
    }

    /// Digitação: no modo Conteúdo espera uma pausa; por nome busca na hora.
    pub(super) fn search_typed(&mut self) {
        if self.prefs.search_content {
            self.search_at = Some(Instant::now() + CONTENT_DEBOUNCE);
            self.ctx.request_repaint_after(CONTENT_DEBOUNCE);
        } else {
            self.search(false);
        }
    }

    pub(super) fn apply_debounce(&mut self, ctx: &egui::Context) {
        let Some(at) = self.search_at else { return };
        let now = Instant::now();
        if now >= at {
            self.search(false);
        } else {
            ctx.request_repaint_after(at - now);
        }
    }

    /// `keep` = atualização (mesma busca, preserva seleção e rolagem).
    pub(super) fn search(&mut self, keep: bool) {
        self.search_at = None;
        // No modo Espaço o texto só destaca itens no mapa; F5 e mudanças atualizam o mapa.
        if self.space_mode() {
            if keep {
                self.space_refresh();
            }
            return;
        }
        if !keep {
            self.seq += 1;
            self.search_error = None;
            self.index_retries = 0;
            self.list.reset();
        }
        if self.prefs.search_content && to_content_query(&self.query).query.is_empty() {
            self.empty = Empty::Hint(
                "Buscar dentro dos arquivos".into(),
                "Digite o texto que os arquivos devem conter. Funciona com arquivos de texto, como código, TXT, Markdown, JSON, CSV e logs. Para ir mais rápido, escolha uma pasta em \"Em:\".".into(),
            );
            self.count_text = "—".into();
            self.time_text.clear();
            self.searching = false;
            self.results.set(self.params(), None, false);
            return;
        }
        if self.prefs.search_content && !keep {
            self.empty = Empty::Hint(
                "Buscando dentro dos arquivos…".into(),
                "Lendo o conteúdo dos arquivos que passam pelos filtros. Pode levar alguns segundos.".into(),
            );
            self.count_text = "Buscando dentro dos arquivos…".into();
            self.time_text.clear();
            self.results.set(self.params(), None, false);
        }
        self.searching = true;
        self.worker.send(Job::Search { seq: self.seq, keep, params: self.params() });
    }

    pub(super) fn on_search(&mut self, seq: u64, keep: bool, params: SearchParams, result: Result<SearchResponse, String>) {
        if seq != self.seq {
            return;
        }
        self.searching = false;
        match result {
            Ok(res) => {
                self.last_generation = res.generation;
                self.last_elapsed_ms = res.elapsed_ms;
                self.last_refresh = Instant::now();
                self.count_text = format!("{} {}", format::count(res.total), if res.total == 1 { "objeto" } else { "objetos" });
                self.time_text = if res.elapsed_ms < 1.0 { "<1 ms".into() } else { format!("{} ms", res.elapsed_ms.round()) };
                self.search_error = None;
                self.index_retries = 0;
                self.empty = Empty::Normal;
                self.results.set(params, Some(res), keep);
                if !keep {
                    let query = self.query.clone();
                    self.prefs.push_history(&query);
                }
            }
            // Substituída por uma busca mais nova, que já está a caminho.
            Err(e) if e == crate::service::SEARCH_CANCELLED => {}
            Err(e) if e == UNAVAILABLE => {
                self.empty = Empty::ServiceDown;
                self.results.set(params, None, false);
            }
            Err(e) if e == "search_index_changed" && self.index_retries < INDEX_RETRIES => {
                // O índice mudou no meio da busca (indexação em paralelo): tenta de novo.
                self.index_retries += 1;
                self.searching = true;
                self.refresh_at = Some(Instant::now() + INDEX_RETRY);
                self.ctx.request_repaint_after(INDEX_RETRY);
            }
            Err(e) if e == "search_index_changed" => {
                let msg = "O índice mudou durante a busca. Tente novamente.";
                self.empty = Empty::Hint("Índice em atualização".into(), msg.into());
                self.count_text = msg.into();
                self.time_text.clear();
                self.results.set(params, None, false);
            }
            Err(e) => {
                self.empty = Empty::Hint("Consulta inválida".into(), e.clone());
                self.count_text = e.clone();
                self.time_text.clear();
                self.search_error = Some(e);
                self.results.set(params, None, false);
            }
        }
    }

    pub(super) fn on_status(&mut self, result: Result<StatusResponse, String>) {
        match result {
            Ok(s) => {
                let was_down = matches!(self.empty, Empty::ServiceDown);
                let min_gap = REFRESH_MIN.max(Duration::from_secs_f64(self.last_elapsed_ms * 6.0 / 1000.0));
                let changed = s.generation != self.last_generation;
                let generation = s.generation;
                self.status = Some(s);
                self.space_live(generation);
                if was_down {
                    self.search(false);
                } else if changed
                    && self.visible
                    && self.prefs.tab == Tab::Busca
                    && !self.searching
                    && !self.prefs.search_content
                    && self.dialog.is_none()
                    && self.last_refresh.elapsed() > min_gap
                {
                    self.search(true);
                }
            }
            Err(e) if e == UNAVAILABLE => {
                self.status = None;
                if !matches!(self.empty, Empty::ServiceDown) {
                    self.empty = Empty::ServiceDown;
                    self.results.set(self.params(), None, false);
                }
            }
            Err(_) => {}
        }
    }

    pub(super) fn install_service(&mut self) {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .map(|exe| exe.with_file_name(buscaultra_sys::actions::SERVICE_IMAGE))
            .and_then(|svc| {
                if svc.exists() {
                    shell::run_elevated(&svc.to_string_lossy(), "install")
                } else {
                    Err("buscaultra-service.exe não encontrado ao lado do aplicativo".into())
                }
            });
        if let Err(e) = result {
            self.count_text = e;
        }
        self.worker.request_status();
    }
}
