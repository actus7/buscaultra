use super::*;

fn col(key: &'static str, default: f32) -> Column {
    Column { key, title: key, default, numeric: false, min_w: 0.0, prio: 0 }
}

#[test]
fn edges_split_width_proportionally_to_weights() {
    assert_eq!(edges(&px_widths(&[1.0, 3.0], &[0.0, 0.0], 100.0), 10.0), [10.0, 35.0, 110.0]);
}

#[test]
fn resize_moves_width_between_neighbours_and_keeps_minimum() {
    let cols = [col("a", 50.0), col("b", 50.0)];
    let cfg = TableConfig { id: "t", cols: &cols, sort: &buscaultra_view::sort::SortSpec::default(), row_h: 25.0 };
    let mut widths = HashMap::new();
    resize(&cfg, 0, 1000.0, &[0.0, 50.0, 100.0], &mut widths);
    assert_eq!(widths["t.a"], 95.0, "a para no mínimo de b");
    assert_eq!(widths["t.b"], 5.0);
}

#[test]
fn invalid_saved_widths_fall_back_to_default() {
    let cols = [col("a", 50.0)];
    let mut widths = HashMap::new();
    for bad in [f32::NAN, f32::INFINITY, 0.0, -3.0] {
        widths.insert("t.a".to_string(), bad);
        assert_eq!(width_of(&widths, "t", &cols[0]), 50.0, "valor {bad}");
    }
}

#[test]
fn resize_does_nothing_when_table_has_no_width() {
    let cols = [col("a", 50.0), col("b", 50.0)];
    let cfg = TableConfig { id: "t", cols: &cols, sort: &buscaultra_view::sort::SortSpec::default(), row_h: 25.0 };
    let mut widths = HashMap::new();
    resize(&cfg, 0, 10.0, &[0.0, 0.0, 0.0], &mut widths);
    assert!(widths.is_empty());
}

#[test]
fn resize_keeps_pair_sum_for_small_drag() {
    let cols = [col("a", 50.0), col("b", 50.0)];
    let cfg = TableConfig { id: "t", cols: &cols, sort: &buscaultra_view::sort::SortSpec::default(), row_h: 25.0 };
    let mut widths = HashMap::new();
    resize(&cfg, 0, 10.0, &[0.0, 50.0, 100.0], &mut widths);
    assert_eq!(widths["t.a"], 60.0);
    assert_eq!(widths["t.b"], 40.0);
}

#[test]
fn ensure_visible_scrolls_only_as_much_as_needed() {
    let mut s = TableState { page_rows: 10, ..Default::default() };
    s.ensure_visible(25);
    assert_eq!(s.top, 16.0);
    s.ensure_visible(3);
    assert_eq!(s.top, 3.0);
    s.ensure_visible(5);
    assert_eq!(s.top, 3.0, "já visível: não rola");
}

#[test]
fn right_click_on_unselected_row_targets_only_that_row() {
    assert_eq!(input::rows_for_click(4, &[]), [4]);
    assert_eq!(input::rows_for_click(4, &[1, 2]), [4], "fora da seleção: só a linha clicada");
}

#[test]
fn right_click_on_selected_row_targets_the_whole_selection() {
    assert_eq!(input::rows_for_click(2, &[1, 2, 7]), [1, 2, 7]);
    assert_eq!(input::rows_for_click(7, &[7]), [7], "uma linha selecionada");
}
