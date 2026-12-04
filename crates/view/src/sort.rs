//! Ordenação por várias colunas, comum a todas as tabelas.
//!
//! Clicar numa coluna percorre Padrão → Crescente → Decrescente → Padrão. Cada coluna
//! ordenada entra no fim da lista: a primeira manda e as seguintes só desempatam.

use std::cmp::Ordering;

/// Colunas ordenadas, em ordem de prioridade, com o sentido de cada uma (`true` = decrescente).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortSpec<K> {
    keys: Vec<(K, bool)>,
}

impl<K> Default for SortSpec<K> {
    fn default() -> Self {
        Self { keys: Vec::new() }
    }
}

impl<K: Copy + PartialEq> SortSpec<K> {
    /// Ordenação inicial com uma coluna.
    pub fn by(key: K, descending: bool) -> Self {
        Self { keys: vec![(key, descending)] }
    }

    /// Avança o estado da coluna: sem ordem → crescente → decrescente → sem ordem.
    pub fn cycle(&mut self, key: K) {
        match self.keys.iter().position(|(k, _)| *k == key) {
            None => self.keys.push((key, false)),
            Some(i) if !self.keys[i].1 => self.keys[i].1 = true,
            Some(i) => {
                self.keys.remove(i);
            }
        }
    }

    /// Tira a coluna da ordenação (as seguintes sobem uma posição).
    pub fn remove(&mut self, key: K) {
        self.keys.retain(|(k, _)| *k != key);
    }

    /// Posição (0 = principal) e sentido da coluna, se ela estiver ordenada.
    pub fn get(&self, key: K) -> Option<(usize, bool)> {
        self.keys.iter().position(|(k, _)| *k == key).map(|i| (i, self.keys[i].1))
    }

    pub fn keys(&self) -> &[(K, bool)] {
        &self.keys
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Compara `a` e `b` coluna a coluna; `cmp` dá a ordem crescente de uma coluna.
    pub fn compare<T: ?Sized>(&self, a: &T, b: &T, cmp: impl Fn(K, &T, &T) -> Ordering) -> Ordering {
        self.keys
            .iter()
            .map(|&(k, desc)| if desc { cmp(k, b, a) } else { cmp(k, a, b) })
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    /// Troca o tipo da chave (ex.: enum → nome da coluna para o cabeçalho).
    pub fn map<J>(&self, f: impl Fn(K) -> J) -> SortSpec<J> {
        SortSpec { keys: self.keys.iter().map(|&(k, d)| (f(k), d)).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_goes_default_ascending_descending_default() {
        let mut s = SortSpec::default();
        s.cycle("nome");
        assert_eq!(s.get("nome"), Some((0, false)));
        s.cycle("nome");
        assert_eq!(s.get("nome"), Some((0, true)));
        s.cycle("nome");
        assert_eq!(s.get("nome"), None);
    }

    #[test]
    fn later_columns_only_break_ties() {
        let mut s = SortSpec::default();
        s.cycle(0usize); // nome crescente
        s.cycle(1usize);
        s.cycle(1usize); // memória decrescente
        let rows = [("b", 10), ("a", 5), ("a", 50)];
        let mut sorted = rows.to_vec();
        sorted.sort_by(|x, y| s.compare(x, y, |k, a, b| if k == 0 { a.0.cmp(b.0) } else { a.1.cmp(&b.1) }));
        assert_eq!(sorted, [("a", 50), ("a", 5), ("b", 10)]);
    }

    #[test]
    fn removing_the_primary_promotes_the_next() {
        let mut s = SortSpec::by("a", true);
        s.cycle("b");
        s.cycle("a"); // decrescente → sem ordem
        assert_eq!(s.get("b"), Some((0, false)));
        assert_eq!(s.keys().len(), 1);
    }
}
