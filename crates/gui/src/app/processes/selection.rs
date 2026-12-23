//! Seleção da aba Processos, guardada por `ProcessKey` e não por índice: a lista
//! muda a cada amostra, a identidade do processo não.

use std::collections::HashSet;

use buscaultra_sys::process::ProcessKey;

/// `order` é a sequência de linhas desenhadas: `None` marca cabeçalho de grupo (não seleciona).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Selection {
    keys: HashSet<ProcessKey>,
    /// Ponta da seleção com Shift.
    anchor: Option<ProcessKey>,
    /// Linha do cursor (teclado e último clique).
    cursor: Option<ProcessKey>,
}

impl Selection {
    pub fn contains(&self, key: ProcessKey) -> bool {
        self.keys.contains(&key)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn cursor(&self) -> Option<ProcessKey> {
        self.cursor
    }

    /// Chaves em ordem estável (PID), para ações e mensagens.
    pub fn sorted(&self) -> Vec<ProcessKey> {
        let mut keys: Vec<ProcessKey> = self.keys.iter().copied().collect();
        keys.sort_unstable();
        keys
    }

    /// Seleciona só `key` e a põe como cursor.
    pub fn only(&mut self, key: ProcessKey) {
        self.keys.clear();
        self.keys.insert(key);
        self.anchor = Some(key);
        self.cursor = Some(key);
    }

    /// Pressionar uma linha. Sem modificador, uma linha já selecionada mantém o grupo
    /// (para o soltar isolar, como no Explorer). Ctrl alterna; Shift estende.
    pub fn press(&mut self, order: &[Option<ProcessKey>], row: usize, ctrl: bool, shift: bool) {
        let Some(key) = order.get(row).copied().flatten() else { return };
        if shift {
            self.extend_to(order, key);
        } else if ctrl {
            if !self.keys.remove(&key) {
                self.keys.insert(key);
            }
            self.anchor = Some(key);
            self.cursor = Some(key);
        } else if !self.keys.contains(&key) {
            self.only(key);
        } else {
            self.cursor = Some(key);
        }
    }

    /// Soltar sem arrasto: sem modificador, isola a linha (quando havia grupo).
    pub fn release(&mut self, order: &[Option<ProcessKey>], row: usize, ctrl: bool, shift: bool) {
        let Some(key) = order.get(row).copied().flatten() else { return };
        if !ctrl && !shift {
            self.only(key);
        }
    }

    /// Move o cursor `delta` linhas (pulando cabeçalhos). `extend` estende a partir da âncora.
    pub fn step(&mut self, order: &[Option<ProcessKey>], delta: isize, extend: bool) {
        let from = self.cursor.and_then(|k| order.iter().position(|o| *o == Some(k)));
        let mut i = from.map_or(if delta > 0 { -1 } else { order.len() as isize }, |i| i as isize);
        let step = delta.signum();
        loop {
            i += step;
            if i < 0 || i >= order.len() as isize {
                return;
            }
            if let Some(key) = order[i as usize] {
                if extend {
                    self.extend_to(order, key);
                } else {
                    self.only(key);
                }
                return;
            }
        }
    }

    /// Seleciona de `anchor` até `key` (inclusive); a âncora fica onde está.
    fn extend_to(&mut self, order: &[Option<ProcessKey>], key: ProcessKey) {
        let anchor = self.anchor.unwrap_or(key);
        let pos = |k: ProcessKey| order.iter().position(|o| *o == Some(k));
        let (Some(a), Some(b)) = (pos(anchor), pos(key)) else {
            self.only(key);
            return;
        };
        let (lo, hi) = (a.min(b), a.max(b));
        self.keys = order[lo..=hi].iter().flatten().copied().collect();
        self.anchor = Some(anchor);
        self.cursor = Some(key);
    }

    /// Descarta chaves de processos que já não existem (ou nunca existiram).
    pub fn retain(&mut self, alive: impl Fn(ProcessKey) -> bool) {
        self.keys.retain(|k| alive(*k));
        if self.anchor.is_some_and(|k| !alive(k)) {
            self.anchor = None;
        }
        if self.cursor.is_some_and(|k| !alive(k)) {
            self.cursor = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(pid: u32) -> ProcessKey {
        ProcessKey { pid, birth: u64::from(pid) * 10 }
    }

    /// Cabeçalho, 1, 2, cabeçalho, 3.
    fn order() -> Vec<Option<ProcessKey>> {
        vec![None, Some(key(1)), Some(key(2)), None, Some(key(3))]
    }

    #[test]
    fn plain_press_selects_only_that_row() {
        let mut s = Selection::default();
        s.press(&order(), 1, false, false);
        s.press(&order(), 2, false, false);
        assert_eq!(s.sorted(), vec![key(2)]);
        assert_eq!(s.cursor(), Some(key(2)));
    }

    #[test]
    fn ctrl_press_toggles_rows() {
        let mut s = Selection::default();
        s.press(&order(), 1, false, false);
        s.press(&order(), 4, true, false);
        assert_eq!(s.sorted(), vec![key(1), key(3)]);
        s.press(&order(), 1, true, false);
        assert_eq!(s.sorted(), vec![key(3)]);
    }

    #[test]
    fn shift_press_selects_range_skipping_headers() {
        let mut s = Selection::default();
        s.press(&order(), 1, false, false);
        s.press(&order(), 4, false, true);
        assert_eq!(s.sorted(), vec![key(1), key(2), key(3)]);
    }

    #[test]
    fn press_on_selected_group_keeps_it_until_release_isolates() {
        let mut s = Selection::default();
        s.press(&order(), 1, false, false);
        s.press(&order(), 4, true, false);
        s.press(&order(), 1, false, false);
        assert_eq!(s.sorted(), vec![key(1), key(3)], "pressionar sem soltar mantém o grupo");
        s.release(&order(), 1, false, false);
        assert_eq!(s.sorted(), vec![key(1)], "soltar sem modificador isola");
    }

    #[test]
    fn header_rows_never_select() {
        let mut s = Selection::default();
        s.press(&order(), 0, false, false);
        s.release(&order(), 3, false, false);
        assert!(s.is_empty());
    }

    #[test]
    fn step_skips_headers_and_extends() {
        let mut s = Selection::default();
        s.press(&order(), 2, false, false);
        s.step(&order(), 1, false);
        assert_eq!(s.cursor(), Some(key(3)), "pula o cabeçalho");
        s.step(&order(), -1, true);
        assert_eq!(s.sorted(), vec![key(2), key(3)]);
    }

    #[test]
    fn retain_drops_dead_processes_and_their_cursor() {
        let mut s = Selection::default();
        s.press(&order(), 1, false, false);
        s.press(&order(), 2, true, false);
        s.retain(|k| k.pid != 2);
        assert_eq!(s.sorted(), vec![key(1)]);
        s.retain(|k| k.pid != 1);
        assert_eq!(s.cursor(), None);
    }
}
