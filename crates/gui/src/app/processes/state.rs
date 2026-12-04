//! Estado da aba Processos: consulta, linhas em cache e fatos sob demanda.
//! Reconstrói as linhas só quando chega snapshot novo ou a consulta muda.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use buscaultra_sys::process::{facts, Process, ProcessFacts, ProcessKey};
use buscaultra_sys::snapshot::{Roster, Snapshot};
use buscaultra_view::process_model::{self, Grouping, Query, Row, Sort, Totals};
use eframe::egui;

use super::commands::{self, Reply, Verb};
use super::selection::Selection;
use crate::table::TableState;

/// Pedido de confirmação aberto (encerrar).
pub struct Confirm {
    pub verb: Verb,
    pub keys: Vec<ProcessKey>,
}

/// Fatos de um processo. `None` = a consulta falhou (não tenta de novo até o processo sumir).
type FactsReply = (ProcessKey, Option<ProcessFacts>);

pub struct ProcessesState {
    pub table: TableState,
    pub filter: String,
    pub grouping: Grouping,
    pub sort: Sort,
    pub collapsed: HashSet<ProcessKey>,
    pub selection: Selection,
    pub confirm: Option<Confirm>,
    /// Nome de imagem a selecionar na próxima vez que houver processos (vindo da Busca).
    pub focus_name: Option<String>,
    pub rows: Vec<Row>,
    /// Chave de cada linha (`None` no cabeçalho de grupo), paralela a `rows`.
    pub order: Vec<Option<ProcessKey>>,
    pub procs: Arc<[Process]>,
    pub totals: Totals,
    pub facts: HashMap<ProcessKey, Option<ProcessFacts>>,
    /// Caminhos já conhecidos (só dos processos consultados): o filtro casa com eles.
    pub paths: HashMap<ProcessKey, String>,
    pending_facts: HashSet<ProcessKey>,
    snapshot: Option<Arc<Snapshot>>,
    dirty: bool,
    facts_tx: Sender<FactsReply>,
    facts_rx: Receiver<FactsReply>,
    reply_tx: Sender<Reply>,
    reply_rx: Receiver<Reply>,
}

impl Default for ProcessesState {
    fn default() -> Self {
        let (facts_tx, facts_rx) = mpsc::channel();
        let (reply_tx, reply_rx) = mpsc::channel();
        Self {
            table: TableState::default(),
            filter: String::new(),
            grouping: Grouping::default(),
            sort: Sort::default(),
            collapsed: HashSet::new(),
            selection: Selection::default(),
            confirm: None,
            focus_name: None,
            rows: Vec::new(),
            order: Vec::new(),
            procs: Arc::from(Vec::new()),
            totals: Totals::default(),
            facts: HashMap::new(),
            paths: HashMap::new(),
            pending_facts: HashSet::new(),
            snapshot: None,
            dirty: true,
            facts_tx,
            facts_rx,
            reply_tx,
            reply_rx,
        }
    }
}

impl ProcessesState {
    /// Marca as linhas como desatualizadas (consulta, agrupamento, ordenação, árvore).
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Reconstrói as linhas se `snap` for outro ou a consulta mudou. Barato no resto dos quadros.
    pub fn refresh(&mut self, snap: &Arc<Snapshot>) {
        let Roster::Ready(procs) = &snap.roster else { return };
        let same = self.snapshot.as_ref().is_some_and(|s| Arc::ptr_eq(s, snap));
        if same && !self.dirty {
            return;
        }
        self.snapshot = Some(Arc::clone(snap));
        self.dirty = false;
        self.procs = Arc::clone(procs);
        self.prune_to_live();
        let query = Query { grouping: self.grouping, sort: self.sort, filter: &self.filter, collapsed: &self.collapsed, paths: &self.paths };
        let rows = process_model::build(&self.procs, &query);
        self.totals = process_model::totals(&self.procs);
        self.order = rows
            .iter()
            .map(|r| match r {
                Row::Process { index, .. } => self.procs.get(*index).map(|p| p.key),
                Row::Header { .. } => None,
            })
            .collect();
        self.rows = rows;
        self.apply_focus_name();
    }

    /// Esquece o que é de processos que já saíram (selection, fatos, caminhos, árvore).
    fn prune_to_live(&mut self) {
        let alive: HashSet<ProcessKey> = self.procs.iter().map(|p| p.key).collect();
        self.selection.retain(|k| alive.contains(&k));
        self.facts.retain(|k, _| alive.contains(k));
        self.paths.retain(|k, _| alive.contains(k));
        self.collapsed.retain(|k| alive.contains(k));
    }

    /// Seleciona o primeiro processo com o nome pedido. Espera enquanto a lista estiver vazia.
    fn apply_focus_name(&mut self) {
        if self.procs.is_empty() {
            return;
        }
        let Some(name) = self.focus_name.take() else { return };
        let hit = self.rows.iter().find_map(|r| match r {
            Row::Process { index, .. } => self.procs.get(*index).filter(|p| p.name.eq_ignore_ascii_case(&name)).map(|p| p.key),
            Row::Header { .. } => None,
        });
        if let Some(key) = hit {
            self.selection.only(key);
            if let Some(row) = self.order.iter().position(|k| *k == Some(key)) {
                self.table.ensure_visible(row);
            }
        }
    }

    /// Fatos do processo, se já chegaram. `Some(None)` = consulta falhou.
    pub fn facts_of(&self, key: ProcessKey) -> Option<&Option<ProcessFacts>> {
        self.facts.get(&key)
    }

    /// Pede os fatos de `key` numa thread (só se ainda não há e não está em curso).
    pub fn request_facts(&mut self, ctx: &egui::Context, key: ProcessKey) {
        if self.facts.contains_key(&key) || !self.pending_facts.insert(key) {
            return;
        }
        let (tx, ctx) = (self.facts_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let reply = facts::facts(key).ok();
            let _ = tx.send((key, reply));
            ctx.request_repaint();
        });
    }

    /// Recebe os fatos que chegaram. Com filtro ativo, marca as linhas para reconstruir (caminhos novos).
    pub fn drain_facts(&mut self) {
        while let Ok((key, reply)) = self.facts_rx.try_recv() {
            self.pending_facts.remove(&key);
            if let Some(path) = reply.as_ref().and_then(|f| f.image_path.clone()) {
                self.paths.insert(key, path);
                self.dirty |= !self.filter.is_empty();
            }
            self.facts.insert(key, reply);
        }
    }

    /// Respostas de ações que terminaram desde o último quadro.
    pub fn drain_replies(&self) -> Vec<Reply> {
        self.reply_rx.try_iter().collect()
    }

    /// Após uma ação, prioridade e eficiência dessas chaves podem ter mudado: descarta os fatos
    /// para que a próxima consulta os busque de novo (sem mostrar valor antigo).
    pub fn forget_facts(&mut self, keys: &[ProcessKey]) {
        for key in keys {
            self.facts.remove(key);
            self.pending_facts.remove(key);
        }
    }

    /// Ação sobre a seleção: pede confirmação quando for encerrar (sem Shift, ou processo de sistema).
    pub fn request(&mut self, ctx: &egui::Context, verb: Verb, shift: bool) {
        if self.selection.is_empty() {
            return;
        }
        let keys = self.selection.sorted();
        let system = self.procs.iter().any(|p| p.system && keys.contains(&p.key));
        if verb.needs_confirm(shift, system) {
            self.confirm = Some(Confirm { verb, keys });
        } else {
            self.run(ctx, verb, keys);
        }
    }

    /// Dispara a ação já sem perguntar (a thread confere PID e horário de cada processo).
    pub fn run(&mut self, ctx: &egui::Context, verb: Verb, keys: Vec<ProcessKey>) {
        commands::spawn(ctx, &self.reply_tx, verb, keys);
    }

    /// Chave do processo, quando exatamente um está selecionado.
    pub fn single_key(&self) -> Option<ProcessKey> {
        (self.selection.len() == 1).then(|| self.selection.cursor()).flatten()
    }
}
