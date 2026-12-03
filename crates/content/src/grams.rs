//! Trigramas: 3 bytes do texto normalizado empacotados num `u32` (24 bits).

/// Número de trigramas possíveis (2^24).
const SPACE: usize = 1 << 24;

#[inline]
fn pack(w: &[u8]) -> u32 {
    (w[0] as u32) << 16 | (w[1] as u32) << 8 | w[2] as u32
}

/// Conjunto de trigramas de um documento: bitset de 2 MiB reutilizado entre
/// arquivos (sem HashSet), limpo só nas posições tocadas.
pub struct GramSet {
    bits: Vec<u64>,
    touched: Vec<u32>,
}

impl Default for GramSet {
    fn default() -> Self {
        Self { bits: vec![0; SPACE / 64], touched: Vec::new() }
    }
}

impl GramSet {
    pub fn add(&mut self, folded: &[u8]) {
        for w in folded.windows(3) {
            let g = pack(w);
            let (word, bit) = ((g >> 6) as usize, 1u64 << (g & 63));
            if self.bits[word] & bit == 0 {
                self.bits[word] |= bit;
                self.touched.push(g);
            }
        }
    }

    /// Devolve os trigramas em ordem crescente e esvazia o conjunto.
    pub fn take_sorted(&mut self) -> Vec<u32> {
        let mut out = std::mem::take(&mut self.touched);
        for &g in &out {
            self.bits[(g >> 6) as usize] = 0;
        }
        out.sort_unstable();
        out
    }
}

/// Trigramas distintos de um termo já normalizado (ordem crescente).
pub fn of(folded: &[u8]) -> Vec<u32> {
    let mut v: Vec<u32> = folded.windows(3).map(pack).collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_matches_naive_and_resets() {
        let mut s = GramSet::default();
        s.add(b"abcabcd");
        assert_eq!(s.take_sorted(), of(b"abcabcd"));
        assert_eq!(of(b"abcabcd").len(), 4); // abc bca cab bcd
        s.add(b"xyz");
        assert_eq!(s.take_sorted(), vec![pack(b"xyz")]);
        assert!(of(b"ab").is_empty());
    }
}
