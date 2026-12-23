//! Encerrar processo e árvore de descendentes.

use std::collections::{HashMap, HashSet};

use windows::Win32::System::Threading::{PROCESS_TERMINATE, TerminateProcess};

use super::TreeReport;
use super::guard::open_checked;
use super::win::os_error;
use crate::error::SysError;
use crate::process::collect::ProcessCollector;
use crate::process::{Process, ProcessKey};

/// Código de saída usado ao encerrar.
const EXIT_CODE: u32 = 1;

pub fn terminate(key: ProcessKey) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_TERMINATE.0)?;
    unsafe { TerminateProcess(handle.raw(), EXIT_CODE) }
        .map_err(|error| os_error("TerminateProcess", error))
}

/// Encerra os descendentes (mais fundos primeiro) e depois a raiz. Descendente recusado ou
/// já ido vai para `skipped`; a raiz precisa ser válida, e a lista de processos precisa existir
/// (senão nada é encerrado).
pub fn terminate_tree(key: ProcessKey) -> Result<TreeReport, SysError> {
    let root = open_checked(key, PROCESS_TERMINATE.0)?;
    let children = descendants(key)?;
    let mut report = TreeReport::default();
    for child in children {
        match terminate(child) {
            Ok(()) => report.ended.push(child),
            Err(_) => report.skipped.push(child),
        }
    }
    unsafe { TerminateProcess(root.raw(), EXIT_CODE) }
        .map_err(|error| os_error("TerminateProcess", error))?;
    report.ended.push(key);
    Ok(report)
}

/// Descendentes de `root` por PPID, mais fundos primeiro. Filho só conta se nasceu depois do
/// pai (horário de criação), para que um PID reutilizado não entre na árvore.
fn descendants(root: ProcessKey) -> Result<Vec<ProcessKey>, SysError> {
    let procs = ProcessCollector::new().sample()?;
    let children = children_by_parent(&procs, root);
    let mut order = Vec::new();
    post_order(root, &children, &mut HashSet::new(), &mut order);
    order.pop();
    Ok(order)
}

fn children_by_parent(procs: &[Process], root: ProcessKey) -> HashMap<u32, Vec<ProcessKey>> {
    let mut births: HashMap<u32, u64> = procs.iter().map(|p| (p.key.pid, p.key.birth)).collect();
    births.insert(root.pid, root.birth);
    let mut children: HashMap<u32, Vec<ProcessKey>> = HashMap::new();
    for proc in procs {
        let parent = proc.parent_pid;
        let parent_birth = births.get(&parent).copied();
        if parent != proc.key.pid && parent_birth.is_some_and(|birth| proc.key.birth >= birth) {
            children.entry(parent).or_default().push(proc.key);
        }
    }
    children
}

/// Pós-ordem: filhos antes do pai; `seen` evita ciclo por PID repetido.
fn post_order(
    key: ProcessKey,
    children: &HashMap<u32, Vec<ProcessKey>>,
    seen: &mut HashSet<u32>,
    order: &mut Vec<ProcessKey>,
) {
    if !seen.insert(key.pid) {
        return;
    }
    for child in children.get(&key.pid).into_iter().flatten() {
        post_order(*child, children, seen, order);
    }
    order.push(key);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn proc(pid: u32, parent: u32, birth: u64) -> Process {
        Process {
            key: ProcessKey { pid, birth },
            parent_pid: parent,
            name: Arc::from("x.exe"),
            session_id: 1,
            user: None,
            system: false,
            has_window: false,
            cpu_percent: 0.0,
            cpu_time_ms: 0,
            private_bytes: 0,
            working_set_bytes: 0,
            threads: 1,
            handles: 1,
            disk_total_bytes: 0,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        }
    }

    #[test]
    fn orders_descendants_deepest_first_with_root_last() {
        let procs = [proc(10, 1, 100), proc(11, 10, 110), proc(12, 11, 120)];
        let root = ProcessKey { pid: 10, birth: 100 };
        let mut order = Vec::new();
        let children = children_by_parent(&procs, root);
        post_order(root, &children, &mut HashSet::new(), &mut order);
        let pids: Vec<u32> = order.iter().map(|k| k.pid).collect();
        assert_eq!(pids, vec![12, 11, 10]);
    }

    #[test]
    fn ignores_child_born_before_parent_pid_reuse() {
        let procs = [proc(10, 1, 100), proc(11, 10, 50)];
        let root = ProcessKey { pid: 10, birth: 100 };
        let children = children_by_parent(&procs, root);
        assert!(!children.contains_key(&10));
    }

    #[test]
    fn cycle_in_parent_links_does_not_loop() {
        let procs = [proc(10, 11, 100), proc(11, 10, 100)];
        let root = ProcessKey { pid: 10, birth: 100 };
        let mut order = Vec::new();
        let children = children_by_parent(&procs, root);
        post_order(root, &children, &mut HashSet::new(), &mut order);
        assert!(order.len() <= 2);
    }
}

#[cfg(test)]
mod process_tests {
    use super::*;
    use crate::actions::testing::spawn_sleeper;

    #[test]
    fn terminates_own_child_then_reports_not_found() {
        let mut sleeper = spawn_sleeper();
        assert_eq!(terminate(sleeper.key), Ok(()));
        sleeper.wait_exit();
        assert_eq!(terminate(sleeper.key), Err(SysError::NotFound));
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;
    use crate::actions::testing::key_of;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    /// `cmd` + `ping` criados pelo teste. Se o teste falhar antes de encerrar a árvore, o Drop
    /// encerra a árvore (só os filhos deste teste) e o `cmd`.
    struct Tree {
        parent: Child,
        root: Option<ProcessKey>,
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if let Some(root) = self.root {
                let _ = terminate_tree(root);
            }
            let _ = self.parent.kill();
            let _ = self.parent.wait();
        }
    }

    #[test]
    fn tree_ends_grandchild_before_root_and_reports_root_last() {
        let parent = Command::new("cmd")
            .args(["/c", "ping -n 60 127.0.0.1 >nul"])
            .stdout(Stdio::null())
            .spawn()
            .expect("inicia a árvore de teste");
        let mut tree = Tree { parent, root: None };
        std::thread::sleep(Duration::from_millis(500));
        let root = key_of(tree.parent.id());
        tree.root = Some(root);
        std::thread::sleep(Duration::from_millis(500));
        let report = terminate_tree(root).expect("encerra a árvore de teste");
        tree.root = None;
        assert_eq!(report.ended.last(), Some(&root));
        assert!(report.ended.len() >= 2, "{report:?}");
    }
}
