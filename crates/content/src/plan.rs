//! Consulta de trigramas: árvore E/OU avaliada contra uma fonte de postings.
//!
//! Toda simplificação aqui só pode *aumentar* o conjunto de candidatos (nunca
//! perder um documento): a confirmação lendo o arquivo elimina o excesso.

use std::io;

use roaring::RoaringBitmap;

use crate::{grams, text};

/// Abaixo disso, ler os candidatos sai mais barato que cruzar mais postings.
const ENOUGH: u64 = 32;
/// No máximo tantos trigramas por E.
const MAX_GRAMS: usize = 8;
/// Pula um trigrama cuja lista é tão maior que os candidatos atuais que
/// desserializá-la custaria mais do que confirmar os candidatos.
const SKIP_RATIO: u64 = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum GramQuery {
    /// Sem restrição (todo documento é candidato).
    All,
    Gram(u32),
    And(Vec<GramQuery>),
    Or(Vec<GramQuery>),
}

impl GramQuery {
    /// Documentos que contêm `term` (com ou sem acento/maiúsculas).
    pub fn literal(term: &str) -> GramQuery {
        let g = grams::of(&text::fold(term));
        match g.len() {
            0 => GramQuery::All,
            1 => GramQuery::Gram(g[0]),
            _ => GramQuery::And(g.into_iter().map(GramQuery::Gram).collect()),
        }
    }

    /// Todos os termos (E).
    pub fn all_of(terms: &[&str]) -> GramQuery {
        let parts: Vec<_> = terms.iter().map(|t| GramQuery::literal(t)).filter(|q| *q != GramQuery::All).collect();
        match parts.len() {
            0 => GramQuery::All,
            1 => parts.into_iter().next().unwrap(),
            _ => GramQuery::And(parts.into_iter().flat_map(|q| match q { GramQuery::And(v) => v, q => vec![q] }).collect()),
        }
    }
}

/// Onde a consulta é avaliada (um segmento ou o delta em memória). Ids locais.
pub trait Postings {
    fn card(&self, gram: u32) -> u32;
    fn posting(&self, gram: u32) -> io::Result<RoaringBitmap>;
}

/// Candidatos locais; `None` = sem restrição.
pub fn eval(q: &GramQuery, src: &dyn Postings) -> io::Result<Option<RoaringBitmap>> {
    match q {
        GramQuery::All => Ok(None),
        GramQuery::Gram(g) => src.posting(*g).map(Some),
        GramQuery::Or(v) => {
            let mut acc = RoaringBitmap::new();
            for c in v {
                match eval(c, src)? {
                    Some(b) => acc |= b,
                    None => return Ok(None),
                }
            }
            Ok(Some(acc))
        }
        GramQuery::And(v) => {
            // Mais raros primeiro: o conjunto encolhe rápido e os grandes podem ser pulados.
            let mut parts: Vec<(u64, &GramQuery)> = v.iter().map(|c| (estimate(c, src), c)).collect();
            parts.sort_by_key(|p| p.0);
            let mut acc: Option<RoaringBitmap> = None;
            let mut used = 0;
            for (est, c) in parts {
                if let Some(a) = &acc {
                    if a.len() <= ENOUGH || used >= MAX_GRAMS {
                        break;
                    }
                    if est > a.len().saturating_mul(SKIP_RATIO) {
                        continue;
                    }
                }
                if est == 0 {
                    return Ok(Some(RoaringBitmap::new()));
                }
                if let Some(b) = eval(c, src)? {
                    used += 1;
                    acc = Some(match acc {
                        Some(a) => a & b,
                        None => b,
                    });
                }
            }
            Ok(acc)
        }
    }
}

/// Estimativa de candidatos (limite superior), sem ler postings.
fn estimate(q: &GramQuery, src: &dyn Postings) -> u64 {
    match q {
        GramQuery::All => u64::MAX,
        GramQuery::Gram(g) => src.card(*g) as u64,
        GramQuery::And(v) => v.iter().map(|c| estimate(c, src)).min().unwrap_or(u64::MAX),
        GramQuery::Or(v) => v.iter().map(|c| estimate(c, src)).fold(0u64, |a, b| a.saturating_add(b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Mem(HashMap<u32, RoaringBitmap>);
    impl Postings for Mem {
        fn card(&self, g: u32) -> u32 {
            self.0.get(&g).map_or(0, |b| b.len() as u32)
        }
        fn posting(&self, g: u32) -> io::Result<RoaringBitmap> {
            Ok(self.0.get(&g).cloned().unwrap_or_default())
        }
    }

    fn index(docs: &[&str]) -> Mem {
        let mut m: HashMap<u32, RoaringBitmap> = HashMap::new();
        for (i, d) in docs.iter().enumerate() {
            for g in grams::of(&text::fold(d)) {
                m.entry(g).or_default().insert(i as u32);
            }
        }
        Mem(m)
    }

    #[test]
    fn literal_candidates_are_a_superset() {
        let docs = ["fn main() { println!(\"Olá\") }", "a FUNÇÃO principal", "funcao sem acento", "nada aqui"];
        let src = index(&docs);
        let hits = |t: &str| eval(&GramQuery::literal(t), &src).unwrap();
        assert_eq!(hits("função").unwrap(), RoaringBitmap::from_iter([1u32, 2]));
        assert_eq!(hits("PRINTLN").unwrap(), RoaringBitmap::from_iter([0u32]));
        assert_eq!(hits("zzz").unwrap(), RoaringBitmap::new());
        assert_eq!(hits("ab"), None);
        let both = eval(&GramQuery::all_of(&["função", "acento"]), &src).unwrap().unwrap();
        assert_eq!(both, RoaringBitmap::from_iter([2u32]));
        let either = GramQuery::Or(vec![GramQuery::literal("olá"), GramQuery::literal("nada")]);
        assert_eq!(eval(&either, &src).unwrap().unwrap(), RoaringBitmap::from_iter([0u32, 3]));
    }

    #[test]
    fn never_misses_a_document_randomized() {
        // Gerador simples e determinístico (sem dependência de crate de aleatórios).
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let alphabet: Vec<char> = "abcdeéçãoõ XYZ_".chars().collect();
        let docs: Vec<String> = (0..300)
            .map(|_| (0..(next() % 200) as usize).map(|_| alphabet[(next() % alphabet.len() as u64) as usize]).collect())
            .collect();
        let refs: Vec<&str> = docs.iter().map(String::as_str).collect();
        let src = index(&refs);
        for _ in 0..500 {
            let d = &docs[(next() % docs.len() as u64) as usize];
            let chars: Vec<char> = d.chars().collect();
            if chars.len() < 4 {
                continue;
            }
            let start = (next() % (chars.len() as u64 - 3)) as usize;
            let len = 3 + (next() % 6) as usize;
            let term: String = chars[start..(start + len).min(chars.len())].iter().collect();
            let folded = text::fold(&term);
            let cand = eval(&GramQuery::literal(&term), &src).unwrap();
            for (i, doc) in docs.iter().enumerate() {
                let hay = text::fold(doc);
                if hay.windows(folded.len()).any(|w| w == folded.as_slice()) {
                    assert!(cand.as_ref().is_none_or(|c| c.contains(i as u32)), "perdeu doc {i} para {term:?}");
                }
            }
        }
    }
}
