//! Modelo da aba Processos: agrupamento Apps / Segundo plano / Windows, árvore por PPID,
//! agrupamento por usuário, filtro, ordenação e totais. Pura, sem janela.

use std::collections::{HashMap, HashSet};

use buscaultra_sys::process::{Process, ProcessKey};

pub mod collation;
pub mod columns_io;
mod display;
mod filter;
mod groups;
mod order;
mod tree;

pub use display::{friendly_name, heat};

/// Alternância de visão da aba.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grouping {
    #[default]
    Apps,
    Tree,
    List,
    Users,
}

impl Grouping {
    /// Nome estável para preferências e `--proc-view`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Apps => "apps",
            Self::Tree => "arvore",
            Self::List => "lista",
            Self::Users => "usuarios",
        }
    }

    /// Visão pelo nome de `key`; `None` se desconhecido.
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Apps, Self::Tree, Self::List, Self::Users].into_iter().find(|g| g.key() == key)
    }
}

/// Colunas ordenáveis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Pid,
    Cpu,
    Memory,
    User,
    Threads,
    Handles,
    Disk,
    Net,
    Gpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

/// Entrada de `build`. `paths` vem do cache de fatos da UI (busca por caminho).
pub struct Query<'a> {
    pub grouping: Grouping,
    pub sort: Sort,
    /// Texto digitado; casa com nome, PID ou usuário (e caminho, se houver em `paths`).
    pub filter: &'a str,
    /// Árvore: quem está recolhido. Por padrão tudo aberto.
    pub collapsed: &'a HashSet<ProcessKey>,
    pub paths: &'a HashMap<ProcessKey, String>,
}

/// Linha achatada, pronta para a tabela. `index` aponta para o slice `procs` passado a `build`.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Header {
        title: String,
        count: usize,
        cpu_percent: f32,
        memory_bytes: u64,
    },
    Process {
        index: usize,
        depth: u8,
        has_children: bool,
        expanded: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Totals {
    pub processes: usize,
    pub threads: u64,
    pub handles: u64,
    pub cpu_percent: f32,
    pub private_bytes: u64,
    /// Maior conjunto de trabalho entre os processos: escala do calor da coluna Memória.
    pub peak_working_set: u64,
}

/// Linhas achatadas para a visão escolhida.
pub fn build(procs: &[Process], query: &Query<'_>) -> Vec<Row> {
    let needle = filter::needle(query.filter);
    let shown = filter::mask(procs, &needle, query.paths);
    match query.grouping {
        Grouping::Apps => groups::apps(procs, &shown, query.sort),
        Grouping::Users => groups::users(procs, &shown, query.sort),
        Grouping::List => groups::list(procs, &shown, query.sort),
        Grouping::Tree => tree::rows(procs, &shown, query, !needle.is_empty()),
    }
}

/// Totais do sistema para a barra de status da aba (sem filtro).
pub fn totals(procs: &[Process]) -> Totals {
    Totals {
        processes: procs.len(),
        threads: procs.iter().map(|p| u64::from(p.threads)).sum(),
        handles: procs.iter().map(|p| u64::from(p.handles)).sum(),
        // ponytail: PID 0 (inatividade) marca o ocioso; somá-lo daria ~99% sempre.
        cpu_percent: procs.iter().filter(|p| p.key.pid != 0).map(|p| p.cpu_percent).sum::<f32>().min(100.0),
        private_bytes: procs.iter().map(|p| p.private_bytes).sum(),
        peak_working_set: procs.iter().map(|p| p.working_set_bytes).max().unwrap_or(0),
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use std::sync::Arc;

    use buscaultra_sys::process::{Process, ProcessKey};

    /// Processo sem janela e sem usuário. O nascimento é o próprio PID (pai sempre nasce antes).
    pub fn process(pid: u32, parent: u32, name: &str) -> Process {
        Process {
            key: ProcessKey {
                pid,
                birth: u64::from(pid),
            },
            parent_pid: parent,
            name: Arc::from(name),
            session_id: 1,
            user: None,
            system: false,
            has_window: false,
            cpu_percent: 0.0,
            cpu_time_ms: 0,
            private_bytes: 0,
            working_set_bytes: 0,
            threads: 1,
            handles: 10,
            disk_total_bytes: 0,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::process;
    use super::*;

    #[test]
    fn totals_sum_and_cap_cpu_at_full_machine() {
        let mut a = process(1, 0, "a");
        a.cpu_percent = 70.0;
        a.private_bytes = 100;
        let mut b = process(2, 0, "b");
        b.cpu_percent = 70.0;
        b.private_bytes = 50;
        let t = totals(&[a, b]);
        assert_eq!(t.processes, 2);
        assert_eq!(t.threads, 2);
        assert_eq!(t.handles, 20);
        assert_eq!(t.cpu_percent, 100.0);
        assert_eq!(t.private_bytes, 150);
    }

    #[test]
    fn grouping_keys_round_trip_and_reject_unknown_names() {
        for grouping in [Grouping::Apps, Grouping::Tree, Grouping::List, Grouping::Users] {
            assert_eq!(Grouping::from_key(grouping.key()), Some(grouping));
        }
        assert_eq!(Grouping::from_key("arvore"), Some(Grouping::Tree));
        assert_eq!(Grouping::from_key("nada"), None);
    }

    #[test]
    fn apps_grouping_puts_headers_in_category_order() {
        let mut win = process(4, 0, "explorer.exe");
        win.has_window = true;
        let mut sys = process(8, 0, "svchost.exe");
        sys.system = true;
        let bg = process(12, 0, "helper.exe");
        let procs = [bg, sys, win];
        let (c, p) = (HashSet::new(), HashMap::new());
        let q = Query {
            grouping: Grouping::Apps,
            sort: Sort::default(),
            filter: "",
            collapsed: &c,
            paths: &p,
        };
        let titles: Vec<String> = build(&procs, &q)
            .into_iter()
            .filter_map(|r| match r {
                Row::Header { title, .. } => Some(title),
                Row::Process { .. } => None,
            })
            .collect();
        assert_eq!(
            titles,
            [
                "Aplicativos",
                "Processos em segundo plano",
                "Processos do Windows"
            ]
        );
    }
}
