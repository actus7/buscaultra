//! Largura e posição das colunas: cada uma recebe seu mínimo em pixels, o que sobra
//! se divide pelos pesos; redimensionamento; e o que cabe na largura (`fit_columns`).

use std::collections::HashMap;

use super::*;

/// Larguras em pixels. Cada coluna recebe pelo menos o seu mínimo (`mins`); o espaço que
/// sobra se divide pelos pesos (`ws`). Se nem os mínimos cabem, encolhem juntos, para que
/// a soma nunca passe de `width`.
pub(super) fn px_widths(ws: &[f32], mins: &[f32], width: f32) -> Vec<f32> {
    let min_sum: f32 = mins.iter().sum();
    let scale = if min_sum > width && min_sum > 0.0 { width / min_sum } else { 1.0 };
    let extra = (width - min_sum * scale).max(0.0);
    let w_sum: f32 = ws.iter().sum();
    let share = |w: f32| if w_sum > 0.0 { extra * w / w_sum } else { extra / ws.len() as f32 };
    ws.iter().zip(mins).map(|(&w, &m)| m * scale + share(w)).collect()
}

/// Bordas x a partir das larguras em pixels, começando em `left`.
pub(super) fn edges(px: &[f32], left: f32) -> Vec<f32> {
    let mut x = left;
    let mut out = vec![x];
    for w in px {
        x += w;
        out.push(x);
    }
    out
}

fn weights(cfg: &TableConfig<'_>, widths: &HashMap<String, f32>) -> Vec<f32> {
    cfg.cols.iter().map(|c| width_of(widths, cfg.id, c)).collect()
}

fn mins(cfg: &TableConfig<'_>) -> Vec<f32> {
    cfg.cols.iter().map(|c| c.min_w).collect()
}

pub(super) fn column_edges(cfg: &TableConfig<'_>, widths: &HashMap<String, f32>, left: f32, width: f32) -> Vec<f32> {
    edges(&px_widths(&weights(cfg, widths), &mins(cfg), width), left)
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

/// Passa `dx` pixels da coluna `k` para a `k + 1`, sem mudar a soma dos pesos nem passar do mínimo.
/// O `dx` em pixels vira peso pela parte que sobra depois dos mínimos.
pub(super) fn resize(cfg: &TableConfig<'_>, k: usize, dx: f32, xs: &[f32], widths: &mut HashMap<String, f32>) {
    let ws = weights(cfg, widths);
    let sum: f32 = ws.iter().sum();
    let extra = (xs[xs.len() - 1] - xs[0]) - mins(cfg).iter().sum::<f32>();
    if extra <= 0.0 {
        return;
    }
    let (a, b) = (ws[k], ws[k + 1]);
    // `max().min()` e não `clamp`: com a + b < 2 * MIN_COL, `clamp` entraria em pânico.
    let na = (a + dx * sum / extra).max(MIN_COL).min(a + b - MIN_COL);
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

/// Só as colunas que cabem na tabela de largura `avail_w` (com a barra de rolagem), na ordem
/// original. Uma coluna escondida não aparece pela metade: ou tem o seu mínimo, ou sai.
pub fn fit_columns(cols: Vec<Column>, avail_w: f32) -> Vec<Column> {
    let specs: Vec<(f32, u8)> = cols.iter().map(|c| (c.min_w, c.prio)).collect();
    let keep = visible_columns(&specs, avail_w - SCROLLBAR_W);
    cols.into_iter()
        .enumerate()
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, col)| col)
        .collect()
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

    fn spec(key: &'static str, min_w: f32, prio: u8) -> Column {
        Column { key, title: key, default: 1.0, numeric: false, min_w, prio }
    }

    #[test]
    fn every_column_keeps_its_minimum_and_the_rest_is_shared_by_weight() {
        let px = px_widths(&[1.0, 1.0, 1.0], &[100.0, 50.0, 50.0], 300.0);
        let expected = [100.0 + 100.0 / 3.0, 50.0 + 100.0 / 3.0, 50.0 + 100.0 / 3.0];
        for (p, e) in px.iter().zip(expected) {
            assert!((p - e).abs() < 0.01, "{p} != {e}");
        }
    }

    #[test]
    fn minimums_shrink_together_when_even_they_do_not_fit() {
        assert_eq!(px_widths(&[1.0, 1.0], &[100.0, 100.0], 100.0), [50.0, 50.0]);
    }

    #[test]
    fn fit_drops_low_priority_columns_and_never_clips_the_kept_ones() {
        // Nome (prioridade máxima) e Status (2) cabem em 300; Conta (0) some.
        let cols = vec![spec("nome", 200.0, 9), spec("conta", 110.0, 0), spec("status", 80.0, 2)];
        let kept = fit_columns(cols, 300.0 + SCROLLBAR_W);
        let keys: Vec<&str> = kept.iter().map(|c| c.key).collect();
        assert_eq!(keys, ["nome", "status"]);
        let mins: Vec<f32> = kept.iter().map(|c| c.min_w).collect();
        let px = px_widths(&[1.0, 1.0], &mins, 300.0);
        for (p, m) in px.iter().zip(&mins) {
            assert!(p >= m, "coluna cortada: {p} < {m}");
        }
    }

    #[test]
    fn name_grows_with_the_leftover_space_when_it_has_the_largest_weight() {
        let px = px_widths(&[34.0, 8.0], &[200.0, 60.0], 600.0);
        assert!(px[0] > px[1] * 3.0, "nome com mais peso fica com mais sobra: {px:?}");
        assert!((px.iter().sum::<f32>() - 600.0).abs() < 0.01);
    }
}
