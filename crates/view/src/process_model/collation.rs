//! Ordenação "natural" de nomes: trechos de dígitos comparados pelo valor (`pid 2` < `pid 10`),
//! o resto sem diferenciar maiúsculas. Empate total (ex.: `A` e `a`) fica para o chamador.

use std::cmp::Ordering;

/// Separa o primeiro trecho (só dígitos ou só não-dígitos) do resto. `s` não pode estar vazio.
fn split_run(s: &str) -> (&str, &str) {
    let digits = s.starts_with(|c: char| c.is_ascii_digit());
    let end = s
        .find(|c: char| c.is_ascii_digit() != digits)
        .unwrap_or(s.len());
    s.split_at(end)
}

fn is_digits(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit())
}

fn cmp_run(a: &str, b: &str) -> Ordering {
    if is_digits(a) && is_digits(b) {
        let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
        a.len().cmp(&b.len()).then_with(|| a.cmp(b))
    } else {
        a.chars()
            .flat_map(char::to_lowercase)
            .cmp(b.chars().flat_map(char::to_lowercase))
    }
}

/// Compara dois nomes em ordem natural, sem diferenciar maiúsculas.
pub fn natural_cmp(mut a: &str, mut b: &str) -> Ordering {
    loop {
        match (a.is_empty(), b.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }
        let (run_a, rest_a) = split_run(a);
        let (run_b, rest_b) = split_run(b);
        match cmp_run(run_a, run_b) {
            Ordering::Equal => {
                a = rest_a;
                b = rest_b;
            }
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_compare_by_value() {
        assert_eq!(natural_cmp("pid 2", "pid 10"), Ordering::Less);
        assert_eq!(natural_cmp("pid 10", "pid 2"), Ordering::Greater);
    }

    #[test]
    fn text_ignores_case() {
        assert_eq!(natural_cmp("Explorer.exe", "explorer.exe"), Ordering::Equal);
        assert_eq!(natural_cmp("alpha", "BETA"), Ordering::Less);
    }

    #[test]
    fn leading_zeros_do_not_change_value() {
        assert_eq!(natural_cmp("file01", "file1"), Ordering::Equal);
    }

    #[test]
    fn shorter_prefix_comes_first() {
        assert_eq!(natural_cmp("a", "a1"), Ordering::Less);
        assert_eq!(natural_cmp("", "a"), Ordering::Less);
        assert_eq!(natural_cmp("", ""), Ordering::Equal);
    }
}
