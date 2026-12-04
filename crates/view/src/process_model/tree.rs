//! Árvore por PPID: filhos sob o pai, recolhíveis. O pai só vale se nasceu antes do filho
//! (PID reutilizado não vira pai). Ciclos não travam: cada processo sai uma vez.

use std::collections::{HashMap, HashSet};

use buscaultra_sys::process::{Process, ProcessKey};

use super::order::sort_indices;
use super::{Query, Row};

/// Pai de cada processo, pelo índice em `procs`.
fn parent_links(procs: &[Process]) -> Vec<Option<usize>> {
    let by_pid: HashMap<u32, usize> = procs
        .iter()
        .enumerate()
        .map(|(i, p)| (p.key.pid, i))
        .collect();
    procs
        .iter()
        .enumerate()
        .map(|(i, child)| {
            if child.parent_pid == 0 {
                return None;
            }
            let parent = *by_pid.get(&child.parent_pid)?;
            let valid = parent != i && procs[parent].key.birth <= child.key.birth;
            valid.then_some(parent)
        })
        .collect()
}

/// Quem casa com o filtro mais os ancestrais de cada casamento (para a árvore não ter buracos).
fn with_ancestors(parents: &[Option<usize>], matched: &[bool]) -> Vec<bool> {
    let mut show = matched.to_vec();
    for (i, &hit) in matched.iter().enumerate() {
        if !hit {
            continue;
        }
        let mut cur = parents[i];
        while let Some(p) = cur {
            if show[p] {
                break;
            }
            show[p] = true;
            cur = parents[p];
        }
    }
    show
}

struct Walk<'a> {
    procs: &'a [Process],
    children: &'a [Vec<usize>],
    show: &'a [bool],
    collapsed: &'a HashSet<ProcessKey>,
    searching: bool,
    seen: Vec<bool>,
    out: Vec<Row>,
}

impl Walk<'_> {
    fn visit(&mut self, list: &[usize], depth: u8) {
        let children = self.children;
        for &i in list {
            if !self.show[i] || self.seen[i] {
                continue;
            }
            self.seen[i] = true;
            let kids = &children[i];
            let has_children = kids.iter().any(|&c| self.show[c]);
            let expanded =
                has_children && (self.searching || !self.collapsed.contains(&self.procs[i].key));
            self.out.push(Row::Process {
                index: i,
                depth,
                has_children,
                expanded,
            });
            if expanded {
                self.visit(kids, depth.saturating_add(1));
            }
        }
    }
}

pub(super) fn rows(
    procs: &[Process],
    matched: &[bool],
    query: &Query<'_>,
    searching: bool,
) -> Vec<Row> {
    let parents = parent_links(procs);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); procs.len()];
    let mut roots = Vec::new();
    for (i, parent) in parents.iter().enumerate() {
        match parent {
            Some(p) => children[*p].push(i),
            None => roots.push(i),
        }
    }
    for list in &mut children {
        sort_indices(procs, list, query.sort);
    }
    sort_indices(procs, &mut roots, query.sort);
    let show = if searching {
        with_ancestors(&parents, matched)
    } else {
        vec![true; procs.len()]
    };
    let mut walk = Walk {
        procs,
        children: &children,
        show: &show,
        collapsed: query.collapsed,
        searching,
        seen: vec![false; procs.len()],
        out: Vec::new(),
    };
    walk.visit(&roots, 0);
    // Ciclo sem raiz: o que nenhuma raiz alcança entra como raiz, em ordem de índice.
    let reached = reachable(&children, &roots);
    for i in (0..procs.len()).filter(|&i| show[i] && !reached[i]) {
        walk.visit(&[i], 0);
    }
    walk.out
}

/// Quem é alcançável a partir das raízes, sem olhar recolhimento.
fn reachable(children: &[Vec<usize>], roots: &[usize]) -> Vec<bool> {
    let mut seen = vec![false; children.len()];
    let mut stack = roots.to_vec();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        stack.extend(children[i].iter().copied().filter(|&c| !seen[c]));
    }
    seen
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::build;
    use super::super::fixtures::process;
    use super::super::{Grouping, Sort, SortKey};
    use super::*;

    fn query<'a>(
        collapsed: &'a HashSet<ProcessKey>,
        paths: &'a HashMap<ProcessKey, String>,
        filter: &'a str,
    ) -> Query<'a> {
        Query {
            grouping: Grouping::Tree,
            sort: Sort {
                key: SortKey::Pid,
                descending: false,
            },
            filter,
            collapsed,
            paths,
        }
    }

    fn depths(rows: &[Row]) -> Vec<(usize, u8)> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Process { index, depth, .. } => Some((*index, *depth)),
                Row::Header { .. } => None,
            })
            .collect()
    }

    #[test]
    fn children_nest_under_parent() {
        let procs = [
            process(1, 0, "root"),
            process(2, 1, "child"),
            process(3, 2, "grand"),
        ];
        let (c, p) = (HashSet::new(), HashMap::new());
        let rows = build(&procs, &query(&c, &p, ""));
        assert_eq!(depths(&rows), vec![(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn reused_pid_is_not_a_parent() {
        let mut child = process(5, 9, "child");
        child.key.birth = 1;
        let mut parent = process(9, 0, "newer");
        parent.key.birth = 100;
        let procs = [parent, child];
        let (c, p) = (HashSet::new(), HashMap::new());
        let rows = build(&procs, &query(&c, &p, ""));
        // Raízes em ordem de PID: o 5 antes do 9.
        assert_eq!(depths(&rows), vec![(1, 0), (0, 0)]);
    }

    #[test]
    fn collapsed_parent_hides_children() {
        let procs = [process(1, 0, "root"), process(2, 1, "child")];
        let collapsed = HashSet::from([procs[0].key]);
        let p = HashMap::new();
        let rows = build(&procs, &query(&collapsed, &p, ""));
        assert_eq!(depths(&rows), vec![(0, 0)]);
        assert!(matches!(
            rows[0],
            Row::Process {
                has_children: true,
                expanded: false,
                ..
            }
        ));
    }

    #[test]
    fn filter_keeps_ancestors_of_matches() {
        let procs = [
            process(1, 0, "root"),
            process(2, 1, "mid"),
            process(3, 2, "target.exe"),
        ];
        let (c, p) = (HashSet::new(), HashMap::new());
        let rows = build(&procs, &query(&c, &p, "target"));
        assert_eq!(depths(&rows), vec![(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn cycle_does_not_hang_and_every_process_appears_once() {
        let mut a = process(1, 2, "a");
        let mut b = process(2, 1, "b");
        a.key.birth = 5;
        b.key.birth = 5;
        let procs = [a, b];
        let (c, p) = (HashSet::new(), HashMap::new());
        let rows = build(&procs, &query(&c, &p, ""));
        let mut seen: Vec<usize> = depths(&rows).into_iter().map(|(i, _)| i).collect();
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1]);
    }
}
