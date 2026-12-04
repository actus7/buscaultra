//! Largura e posição das colunas: proporções, redimensionamento e o que cabe na
//! largura disponível (`visible_columns`).

use std::collections::HashMap;

use super::*;

/// Bordas x a partir das larguras (proporcionais, ocupam `width`).
pub(super) fn edges(ws: &[f32], left: f32, width: f32) -> Vec<f32> {
    let sum: f32 = ws.iter().sum();
    let mut x = left;
    let mut out = vec![x];
    for w in ws {
        x += width * w / sum;
        out.push(x);
    }
    out
}

pub(super) fn column_edges(cfg: &TableConfig<'_>, widths: &HashMap<String, f32>, left: f32, width: f32) -> Vec<f32> {
    let ws: Vec<f32> = cfg.cols.iter().map(|c| width_of(widths, cfg.id, c)).collect();
    edges(&ws, left, width)
}

pub(super) fn width_key(id: &str, col: &Column) -> String {
    format!("{id}.{}", col.key)
}

/// Largura salva, se for válida (finita e não menor que o mínimo); senão, a padrão.
/// Prefs editado à mão não pode produzir NaN nem divisão por zero.
pub(super) fn width_of(widths: &HashMap<String, f32>, id: &str, col: &Column) -> f32 {
    widths
        .get(&width_key(id, col))
        .copied()
        .filter(|w| w.is_finite() && *w >= MIN_COL)
        .unwrap_or(col.default)
}


/// Passa `dx` pixels da coluna `k` para a `k + 1`, sem tirar a soma nem passar do mínimo.
pub(super) fn resize(cfg: &TableConfig<'_>, k: usize, dx: f32, xs: &[f32], widths: &mut HashMap<String, f32>) {
    let ws: Vec<f32> = cfg.cols.iter().map(|c| width_of(widths, cfg.id, c)).collect();
    let sum: f32 = ws.iter().sum();
    let total_px = xs[xs.len() - 1] - xs[0];
    let (a, b) = (ws[k], ws[k + 1]);
    if total_px <= 0.0 {
        return;
    }
    // `max().min()` e não `clamp`: com a + b < 2 * MIN_COL, `clamp` entraria em pânico.
    let na = (a + dx / total_px * sum).max(MIN_COL).min(a + b - MIN_COL);
    widths.insert(width_key(cfg.id, &cfg.cols[k]), na);
    widths.insert(width_key(cfg.id, &cfg.cols[k + 1]), a + b - na);
}


/// Colunas que cabem em `avail_w`, em ordem original. `specs` é `(largura mínima, prioridade)`:
/// a prioridade maior entra primeiro, e a coluna de prioridade 0 é a primeira a sumir.
pub fn visible_columns(specs: &[(f32, u8)], avail_w: f32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..specs.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(specs[i].1));
    let mut used = 0.0;
    let mut keep = Vec::new();
    for i in order {
        let min_w = specs[i].0;
        if used + min_w <= avail_w {
            used += min_w;
            keep.push(i);
        }
    }
    keep.sort_unstable();
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Processos: Nome e CPU (prioridade 2), Disco e Rede (0).
    const SPECS: [(f32, u8); 4] = [(160.0, 2), (80.0, 2), (80.0, 0), (80.0, 0)];

    #[test]
    fn narrow_width_keeps_only_top_priority_columns() {
        assert_eq!(visible_columns(&SPECS, 250.0), [0, 1]);
        assert_eq!(visible_columns(&SPECS, 400.0), [0, 1, 2, 3], "colunas de prioridade baixa voltam quando cabem");
    }

    #[test]
    fn full_width_keeps_every_column_in_original_order() {
        assert_eq!(visible_columns(&SPECS, 1180.0), [0, 1, 2, 3]);
    }

    #[test]
    fn nothing_fits_when_even_the_first_column_is_too_wide() {
        assert!(visible_columns(&SPECS, 10.0).is_empty());
    }
}
