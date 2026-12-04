//! Ring buffer de tamanho fixo para séries temporais (ex.: 60 s de CPU a 1 Hz).
//! Aloca uma vez, na criação; `push` sobrescreve o valor mais antigo.

/// Série de capacidade fixa. `iter` percorre do mais antigo ao mais recente.
#[derive(Debug, Clone, PartialEq)]
pub struct Series<T: Copy> {
    buf: Vec<T>,
    capacity: usize,
    /// Próxima posição de escrita.
    next: usize,
}

impl<T: Copy> Series<T> {
    /// `capacity` 0 é tratado como 1, para que `push` nunca falhe.
    pub fn new(capacity: usize) -> Self {
        Self { buf: Vec::with_capacity(capacity.max(1)), capacity: capacity.max(1), next: 0 }
    }

    pub fn push(&mut self, value: T) {
        if self.buf.len() < self.capacity {
            self.buf.push(value);
        } else {
            self.buf[self.next] = value;
        }
        self.next = (self.next + 1) % self.capacity;
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Valor mais recente.
    pub fn last(&self) -> Option<T> {
        if self.buf.is_empty() {
            return None;
        }
        let index = (self.next + self.capacity - 1) % self.capacity;
        self.buf.get(index).copied()
    }

    /// Do mais antigo ao mais recente.
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        let start = if self.buf.len() < self.capacity { 0 } else { self.next };
        self.buf[start..].iter().chain(self.buf[..start].iter()).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_insertion_order_before_wrapping() {
        let mut series = Series::new(3);
        series.push(1.0_f32);
        series.push(2.0);
        assert_eq!(series.iter().collect::<Vec<_>>(), [1.0, 2.0]);
        assert_eq!(series.last(), Some(2.0));
    }

    #[test]
    fn overwrites_the_oldest_value_when_full() {
        let mut series = Series::new(3);
        for value in 1..=5 {
            series.push(value);
        }
        assert_eq!(series.len(), 3);
        assert_eq!(series.iter().collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(series.last(), Some(5));
    }

    #[test]
    fn empty_series_has_no_last_value() {
        let series: Series<u8> = Series::new(60);
        assert!(series.is_empty());
        assert_eq!(series.last(), None);
        assert_eq!(series.iter().count(), 0);
    }
}
