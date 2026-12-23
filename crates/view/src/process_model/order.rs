//! Ordem dos processos: as colunas escolhidas (a primeira manda, as seguintes desempatam),
//! depois PID e horário de criação. Sem colunas, a ordem é pelo nome.

use std::cmp::Ordering;

use buscaultra_sys::process::Process;

use super::collation::natural_cmp;
use super::SortKey;
use crate::sort::SortSpec;

pub(super) fn compare(a: &Process, b: &Process, sort: &SortSpec<SortKey>) -> Ordering {
    let primary = if sort.is_empty() {
        natural_cmp(&a.name, &b.name)
    } else {
        sort.compare(a, b, column_cmp)
    };
    primary
        .then_with(|| a.key.pid.cmp(&b.key.pid))
        .then_with(|| a.key.birth.cmp(&b.key.birth))
}

/// Ordem crescente de uma coluna (o `SortSpec` inverte quando a coluna está decrescente).
fn column_cmp(key: SortKey, a: &Process, b: &Process) -> Ordering {
    match key {
        SortKey::Name => natural_cmp(&a.name, &b.name),
        SortKey::Pid => a.key.pid.cmp(&b.key.pid),
        SortKey::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
        SortKey::Memory => a.private_bytes.cmp(&b.private_bytes),
        SortKey::User => natural_cmp(a.user.as_deref().unwrap_or(""), b.user.as_deref().unwrap_or("")),
        SortKey::Threads => a.threads.cmp(&b.threads),
        SortKey::Handles => a.handles.cmp(&b.handles),
        SortKey::Disk => a.disk_bytes_per_sec.cmp(&b.disk_bytes_per_sec),
        SortKey::Net => a.net_bytes_per_sec.cmp(&b.net_bytes_per_sec),
        SortKey::Gpu => a.gpu_percent.unwrap_or(0.0).total_cmp(&b.gpu_percent.unwrap_or(0.0)),
    }
}

/// Ordena índices de `procs` pela consulta (desempate sempre crescente por PID).
pub(super) fn sort_indices(procs: &[Process], indices: &mut [usize], sort: &SortSpec<SortKey>) {
    indices.sort_by(|&x, &y| compare(&procs[x], &procs[y], sort));
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::process;
    use super::*;

    #[test]
    fn pid_sorts_numerically_not_as_text() {
        let procs = [process(10, 0, "a"), process(2, 0, "a")];
        let mut idx = vec![0, 1];
        sort_indices(&procs, &mut idx, &SortSpec::by(SortKey::Pid, false));
        assert_eq!(idx, vec![1, 0]);
    }

    #[test]
    fn name_sorts_naturally_and_descending_reverses_only_the_key() {
        let procs = [
            process(30, 0, "svc10.exe"),
            process(20, 0, "svc2.exe"),
            process(10, 0, "svc2.exe"),
        ];
        let mut asc = vec![0, 1, 2];
        sort_indices(&procs, &mut asc, &SortSpec::by(SortKey::Name, false));
        assert_eq!(asc, vec![2, 1, 0]);
        let mut desc = vec![0, 1, 2];
        sort_indices(&procs, &mut desc, &SortSpec::by(SortKey::Name, true));
        assert_eq!(desc, vec![0, 2, 1]);
    }

    #[test]
    fn ties_break_by_pid_even_when_descending() {
        let mut a = process(8, 0, "x");
        let mut b = process(4, 0, "x");
        a.cpu_percent = 5.0;
        b.cpu_percent = 5.0;
        assert_eq!(compare(&b, &a, &SortSpec::by(SortKey::Cpu, true)), Ordering::Less);
    }

    #[test]
    fn second_column_only_breaks_ties_of_the_first() {
        let mut big = process(30, 0, "a.exe");
        big.private_bytes = 900;
        let mut small = process(20, 0, "a.exe");
        small.private_bytes = 100;
        let other = process(10, 0, "b.exe");
        let procs = [small, big, other];
        let mut sort = SortSpec::default();
        sort.cycle(SortKey::Name);
        sort.cycle(SortKey::Memory);
        sort.cycle(SortKey::Memory); // memória decrescente
        let mut idx = vec![0, 1, 2];
        sort_indices(&procs, &mut idx, &sort);
        assert_eq!(idx, vec![1, 0, 2], "nome manda; memória só ordena dentro de a.exe");
    }

    #[test]
    fn empty_spec_sorts_by_name() {
        let procs = [process(1, 0, "zeta.exe"), process(2, 0, "alfa.exe")];
        let mut idx = vec![0, 1];
        sort_indices(&procs, &mut idx, &SortSpec::default());
        assert_eq!(idx, vec![1, 0]);
    }
}
