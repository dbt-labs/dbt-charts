//! `WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH` (`render/warnings/layered_chart_shared_y_axis_scale_mismatch.py`): a layered chart whose
//! y series share one axis and one of them reaches a sliver of it. The one law, fed by the engine's bind for a chart it draws and by
//! chart-renderer's payload for a chart it draws.

use diagnostic::Diagnostic;
use serde_json::{Map, Value};

use crate::rows::coerce_numeric_cell;

type Rows = [Map<String, Value>];

/// The chart's own y column and rows. `y` is none for a list `y:`, which is no single series.
pub struct Base<'a, Q> {
    pub y: Option<&'a str>,
    pub query: Option<Q>,
    pub rows: &'a Rows,
}

/// One layer as the law reads it. `query` is the query it reads: its own, else the chart's.
pub struct Layer<'a, Q> {
    pub y: Option<&'a str>,
    pub query: Option<Q>,
    /// The layer pins its own y axis (`axis_y.position`).
    pub pinned: bool,
}

fn path(chart_id: &str, layer: Option<usize>) -> Vec<String> {
    let mut path = vec!["charts".to_string(), chart_id.to_string()];
    match layer {
        None => path.push("y".into()),
        Some(index) => path.extend(["layers".to_string(), index.to_string(), "y".to_string()]),
    }
    path
}

/// The drawn y axis's rendered `(lo, hi)` over an extent, or `None` where it has none.
pub type Domain<'d> = Option<&'d dyn Fn((f64, f64)) -> Option<(f64, f64)>>;

/// The warning for a chart `chart_id` with `layers`, or `None`. A series is a column of one query, so two layers on different queries
/// that both select `value` are two. `layer_rows` is the result of a query other than the chart's, none where it did not run. `domain` is
/// the drawn y axis's rendered `(lo, hi)` over the extent of every compared series (an authored domain wins); `None` where the axis is no
/// value scale or a log one, which has no linear reach to compare.
pub fn detect<'a, Q: PartialEq + Copy>(chart_id: &str, base: &Base<'a, Q>, layers: &[Layer<'a, Q>], layer_rows: impl Fn(Q) -> Option<&'a Rows>, domain: Domain<'_>) -> Option<Diagnostic> {
    // One pinned layer makes every layer independent of the base: no shared scale, nothing to crush.
    if layers.iter().any(|layer| layer.pinned) {
        return None;
    }
    let authored = base.y.map(|y| (base.query, y, None)).into_iter().chain(layers.iter().enumerate().filter_map(|(index, layer)| layer.y.map(|y| (layer.query, y, Some(index)))));
    let mut seen: Vec<(Option<Q>, &str)> = Vec::new();
    let mut extents: Vec<(Option<usize>, &str, f64, f64)> = Vec::new();
    for (query, column, layer) in authored {
        if seen.contains(&(query, column)) {
            continue;
        }
        seen.push((query, column));
        let rows = if query == base.query {
            base.rows
        } else {
            // The layer's own query did not run: nothing to judge.
            let Some(rows) = query.and_then(&layer_rows) else { continue };
            rows
        };
        let values: Vec<f64> = rows.iter().filter_map(|row| coerce_numeric_cell(row.get(column))).collect();
        if !values.is_empty() {
            extents.push((layer, column, values.iter().copied().fold(f64::INFINITY, f64::min), values.iter().copied().fold(f64::NEG_INFINITY, f64::max)));
        }
    }
    let series: Vec<crate::layer_axis::YSeries> = extents.into_iter().map(|(layer, column, lo, hi)| crate::layer_axis::YSeries { path: path(chart_id, layer), col: column.to_string(), lo, hi }).collect();
    crate::layer_axis::crushed_series(chart_id, &series, domain?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(cells: &[(&str, f64, f64)]) -> Vec<Map<String, Value>> {
        cells.iter().map(|(x, a, b)| json!({"x": x, "a": a, "b": b}).as_object().unwrap().clone()).collect()
    }

    fn base<'a>(rows: &'a Rows) -> Base<'a, &'static str> {
        Base { y: Some("a"), query: Some("q"), rows }
    }

    fn layer(y: &'static str, query: &'static str, pinned: bool) -> Layer<'static, &'static str> {
        Layer { y: Some(y), query: Some(query), pinned }
    }

    fn zero_anchored(extent: (f64, f64)) -> Option<(f64, f64)> {
        Some((extent.0.min(0.0), extent.1))
    }

    fn none<'a>(_: &str) -> Option<&'a Rows> {
        None
    }

    #[test]
    fn a_series_under_six_percent_of_the_shared_axis_is_crushed_and_named_on_both_ends() {
        let data = rows(&[("a", 100.0, 4.0), ("b", 90.0, 2.0)]);
        let found = detect("c", &base(&data), &[layer("b", "q", false)], none, Some(&zero_anchored)).expect("crushed");
        assert_eq!(found.params["col_a"], json!("a"));
        assert_eq!(found.params["col_b"], json!("b"));
        assert_eq!(found.params["path_a"], json!("charts.c.y"));
        assert_eq!(found.params["path_b"], json!("charts.c.layers.0.y"));
        let data = rows(&[("a", 100.0, 8.0), ("b", 90.0, 4.0)]);
        assert!(detect("c", &base(&data), &[layer("b", "q", false)], none, Some(&zero_anchored)).is_none());
    }

    #[test]
    fn one_pinned_layer_leaves_nothing_shared_to_crush() {
        let data = rows(&[("a", 100.0, 1.0), ("b", 90.0, 1.0)]);
        let layers = [layer("b", "q", false), layer("b", "q", true)];
        assert!(detect("c", &base(&data), &layers, none, Some(&zero_anchored)).is_none());
    }

    #[test]
    fn a_series_is_a_query_and_a_column_and_a_query_that_did_not_run_adds_none() {
        let data = rows(&[("a", 100.0, 1.0)]);
        let other: Vec<Map<String, Value>> = vec![json!({"a": 0.5}).as_object().unwrap().clone()];
        let own = |query: &str| (query == "other").then_some(other.as_slice());
        let on_other = [Layer { y: Some("a"), query: Some("other"), pinned: false }];
        assert!(detect("c", &base(&data), &on_other, own, Some(&zero_anchored)).is_some(), "'a' of two queries is two series");
        assert!(detect("c", &base(&data), &on_other, none, Some(&zero_anchored)).is_none(), "the layer's query gave no rows");
        let same = [layer("a", "q", false)];
        assert!(detect("c", &base(&data), &same, none, Some(&zero_anchored)).is_none(), "one column of one query is one series");
    }

    #[test]
    fn an_axis_with_no_linear_domain_abstains() {
        let data = rows(&[("a", 100.0, 1.0), ("b", 90.0, 1.0)]);
        let layers = [layer("b", "q", false)];
        assert!(detect("c", &base(&data), &layers, none, None).is_none());
        assert!(detect("c", &base(&data), &layers, none, Some(&|_| None)).is_none());
    }
}
