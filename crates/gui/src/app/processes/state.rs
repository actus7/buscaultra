//! Estado da aba Processos: consulta, linhas em cache, fatos sob demanda (nome, caminho, ícone)
//! e regras. Reconstrói as linhas só quando chega snapshot novo ou a consulta muda.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use buscaultra_sys::process::{facts, Process, ProcessFacts, ProcessKey};
use buscaultra_sys::rules::{self as sys_rules, Rule};
use buscaultra_sys::snapshot::{Roster, Snapshot};
use buscaultra_view::process_model::{self, friendly_name, Grouping, Query, Row, SortKey, Totals};
use buscaultra_view::sort::SortSpec;
use eframe::egui;

use super::commands::{self, Reply, Verb};
use super::header::{self, Io};
use super::net_data::NetFeed;
use super::rules::{self, RuleForm};
use super::selection::Selection;
use crate::table::TableState;

/// Intervalo entre conferências de `rules.json`.
const RULES_CHECK: Duration = Duration::from_secs(2);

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
    /// Colunas ordenadas, em ordem de prioridade (vazio = pelo nome).
    pub sort: SortSpec<SortKey>,
    /// Painel de detalhes aberto pelo usuário numa janela baixa (ele abre recolhido ali).
    pub details_open: bool,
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
    /// Disco e rede somados sobre o roster (cartões do cabeçalho).
    pub(super) io: Io,
    pub facts: HashMap<ProcessKey, Option<ProcessFacts>>,
    /// Caminhos já conhecidos (só dos processos consultados): o filtro casa com eles.
    pub paths: HashMap<ProcessKey, String>,
    /// Nome amigável (FileDescription) dos processos já consultados. Sem entrada = nome do exe.
    pub labels: HashMap<ProcessKey, String>,
    /// Caminhos que chegaram desde a última vez que a interface pediu os ícones.
    fresh_paths: Vec<String>,
    pending_facts: HashSet<ProcessKey>,
    /// Fila da thread que consulta os fatos (criada na primeira consulta).
    facts_jobs: Option<Sender<ProcessKey>>,
    rules: Vec<Rule>,
    rules_path: Option<PathBuf>,
    /// Versão de `rules.json` já carregada e quando ela foi conferida (o MCP também grava lá).
    rules_seen: Option<SystemTime>,
    rules_checked: Instant,
    /// Regras mudaram e a amostragem ainda não recebeu a lista nova.
    rules_dirty: bool,
    /// Janela de regras aberta, e o formulário dela.
    pub rules_open: bool,
    pub rule_form: RuleForm,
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
            sort: SortSpec::default(),
            details_open: false,
            collapsed: HashSet::new(),
            selection: Selection::default(),
            confirm: None,
            focus_name: None,
            rows: Vec::new(),
            order: Vec::new(),
            procs: Arc::from(Vec::new()),
            totals: Totals::default(),
            io: Io::default(),
            facts: HashMap::new(),
            paths: HashMap::new(),
            labels: HashMap::new(),
            fresh_paths: Vec::new(),
            pending_facts: HashSet::new(),
            facts_jobs: None,
            rules: sys_rules::load(),
            rules_path: sys_rules::default_path(),
            rules_seen: sys_rules::default_path().and_then(|path| modified(&path)),
            rules_checked: Instant::now(),
            rules_dirty: true,
            rules_open: false,
            rule_form: RuleForm::default(),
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

    /// Troca o agrupamento (só marca as linhas se mudou).
    pub fn set_grouping(&mut self, grouping: Grouping) {
        if self.grouping != grouping {
            self.grouping = grouping;
            self.invalidate();
        }
    }

    /// Reconstrói as linhas se `snap` for outro ou a consulta mudou. Barato no resto dos quadros.
    pub fn refresh(&mut self, snap: &Arc<Snapshot>, net: &NetFeed) {
        let Roster::Ready(procs) = &snap.roster else { return };
        let same = self.snapshot.as_ref().is_some_and(|s| Arc::ptr_eq(s, snap));
        if same && !self.dirty {
            return;
        }
        self.snapshot = Some(Arc::clone(snap));
        self.dirty = false;
        self.procs = net.apply(procs);
        self.prune_to_live();
        let query = Query { grouping: self.grouping, sort: self.sort.clone(), filter: &self.filter, collapsed: &self.collapsed, paths: &self.paths };
        let rows = process_model::build(&self.procs, &query);
        self.totals = process_model::totals(&self.procs);
        self.io = header::io_totals(&self.procs);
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

    /// Esquece o que é de processos que já saíram (seleção, fatos, caminhos, nomes, árvore).
    fn prune_to_live(&mut self) {
        let alive: HashSet<ProcessKey> = self.procs.iter().map(|p| p.key).collect();
        self.selection.retain(|k| alive.contains(&k));
        self.facts.retain(|k, _| alive.contains(k));
        self.paths.retain(|k, _| alive.contains(k));
        self.labels.retain(|k, _| alive.contains(k));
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

    /// Nome do processo para o título do painel: o amigável, se já consultado; senão o do executável.
    pub fn display_name(&self, key: ProcessKey) -> Option<&str> {
        self.labels
            .get(&key)
            .map(String::as_str)
            .or_else(|| self.procs.iter().find(|p| p.key == key).map(|p| &*p.name))
    }

    /// Fatos do processo, se já chegaram. `Some(None)` = consulta falhou.
    pub fn facts_of(&self, key: ProcessKey) -> Option<&Option<ProcessFacts>> {
        self.facts.get(&key)
    }

    /// Pede os fatos de `key` à thread de consulta (só se ainda não há e não está em curso).
    pub fn request_facts(&mut self, ctx: &egui::Context, key: ProcessKey) {
        if self.facts.contains_key(&key) || !self.pending_facts.insert(key) {
            return;
        }
        if self.facts_jobs.is_none() {
            self.facts_jobs = Some(spawn_facts_worker(ctx.clone(), self.facts_tx.clone()));
        }
        if let Some(jobs) = &self.facts_jobs {
            let _ = jobs.send(key);
        }
    }

    /// Pede fatos das linhas visíveis (nome amigável e ícone dependem deles).
    // ponytail: uma thread consulta em fila; com centenas de linhas visíveis, a fila leva um instante.
    pub fn request_visible(&mut self, ctx: &egui::Context, range: Range<usize>) {
        for index in range {
            if let Some(Some(key)) = self.order.get(index).copied() {
                self.request_facts(ctx, key);
            }
        }
    }

    /// Recebe os fatos que chegaram. Com filtro ativo, marca as linhas para reconstruir (caminhos novos).
    pub fn drain_facts(&mut self) {
        while let Ok((key, reply)) = self.facts_rx.try_recv() {
            self.pending_facts.remove(&key);
            if let Some(facts) = reply.as_ref() {
                self.learn(key, facts);
            }
            self.facts.insert(key, reply);
        }
    }

    /// Guarda nome amigável e caminho (para o filtro e o ícone) de um processo consultado.
    fn learn(&mut self, key: ProcessKey, facts: &ProcessFacts) {
        if let Some(name) = self.procs.iter().find(|p| p.key == key).map(|p| p.name.to_string()) {
            self.labels.insert(key, friendly_name(facts.description.as_deref(), &name));
        }
        if let Some(path) = &facts.image_path {
            if self.paths.insert(key, path.clone()).is_none() {
                self.fresh_paths.push(path.clone());
            }
            self.dirty |= !self.filter.is_empty();
        }
    }

    /// Caminhos que chegaram desde a última chamada (para pedir os ícones).
    pub fn take_fresh_paths(&mut self) -> Vec<String> {
        std::mem::take(&mut self.fresh_paths)
    }

    /// Respostas de ações que terminaram desde o último quadro.
    pub fn drain_replies(&self) -> Vec<Reply> {
        self.reply_rx.try_iter().collect()
    }

    /// Canal para tarefas de fora das ações de processo (ex.: reiniciar o Explorer) avisarem o aviso.
    pub fn reply_sender(&self) -> Sender<Reply> {
        self.reply_tx.clone()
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
        self.request_for(ctx, verb, shift, keys);
    }

    /// Como `request`, para processos dados (ex.: a linha sob o menu de contexto).
    pub fn request_for(&mut self, ctx: &egui::Context, verb: Verb, shift: bool, keys: Vec<ProcessKey>) {
        if keys.is_empty() {
            return;
        }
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

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Há alguma regra? Com regras, a amostragem segue coletando em segundo plano.
    pub fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }

    /// Lista nova para a amostragem, se mudou desde a última entrega (uma vez por mudança).
    pub fn take_rules_update(&mut self) -> Option<Arc<[Rule]>> {
        if self.rules_checked.elapsed() >= RULES_CHECK {
            self.rules_checked = Instant::now();
            self.reload_rules();
        }
        std::mem::take(&mut self.rules_dirty).then(|| Arc::from(self.rules.as_slice()))
    }

    /// Lê `rules.json` de novo se outro programa (o MCP) o gravou.
    fn reload_rules(&mut self) {
        let Some(path) = &self.rules_path else { return };
        let now = modified(path);
        if now.is_some() && now != self.rules_seen {
            self.rules = sys_rules::load_from(path);
            self.rules_seen = now;
            self.rules_dirty = true;
        }
    }

    /// Edita as regras, grava em `rules.json` e avisa a amostragem. Erro de gravação volta como texto.
    pub fn change_rules(&mut self, edit: impl FnOnce(&mut Vec<Rule>)) -> Result<(), String> {
        self.reload_rules();
        edit(&mut self.rules);
        self.rules_dirty = true;
        match &self.rules_path {
            Some(path) => {
                rules::save_to(path, &self.rules)?;
                self.rules_seen = modified(path);
                Ok(())
            }
            None => Err("APPDATA não definido: a regra vale só até fechar o programa".into()),
        }
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Thread que consulta os fatos em ordem, uma chave por vez, e avisa a interface.
fn spawn_facts_worker(ctx: egui::Context, done: Sender<FactsReply>) -> Sender<ProcessKey> {
    let (jobs, queue) = mpsc::channel::<ProcessKey>();
    std::thread::spawn(move || {
        for key in queue {
            let reply = facts::facts(key).ok();
            if done.send((key, reply)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    jobs
}
