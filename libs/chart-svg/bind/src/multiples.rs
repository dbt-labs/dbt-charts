//! Small multiples (`chart.multiples` / facet), the data plane: the authored partition config and the
//! replay of resolve's baked `panel_axes` against a payload's flat rows (`canonical_key`, `partition()` itself is not modeled: every payload already
//! carries `panel_axes` baked by resolve.

use serde::Deserialize;
use serde_json::{Map, Value};

/// `chart.multiples` — the authored partition config (`MultiplesConfig`,
/// as it lands in a resolved chart's own `multiples` field: `rows`/`columns`
/// field names plus scale sharing).
#[derive(Deserialize, Clone)]
pub struct MultiplesConfig {
    pub rows: Option<String>,
    pub columns: Option<String>,
    #[serde(default = "default_scale")]
    pub scale: String,
}

fn default_scale() -> String {
    "shared".into()
}

/// One baked small-multiples partition dimension — `resolved.panel_axes`
/// entries (`PartitionAxis`). `values` are already the
/// CANONICAL string form (`canonical_key`'s own output, baked once at
/// resolve) — panel render order, not display text.
#[derive(Deserialize, Clone)]
pub struct PartitionAxis {
    pub field: String,
    pub values: Vec<String>,
}

/// One small-multiples panel: its partition key (original values, one per
/// axis) plus the rows belonging to it. Mirrors `Panel`,
/// minus `indices` — no caller here needs the original query-row order back
/// (`all_rows()`'s re-interleave has no analog: a facet renderer always
/// walks panels, never flattens them back to one wire array).
#[derive(Debug)]
pub struct Panel {
    pub key: Vec<Value>,
    pub rows: Vec<Map<String, Value>>,
}

/// Canonical string form of one partition value — `canonical_key`,
/// which is `pydantic_core.to_json(value).decode()`: standard JSON scalar
/// encoding (a bare number for an int/float, a quoted string for a string,
/// `null`/`true`/`false` verbatim). `serde_json::to_string` on the same
/// `serde_json::Value` produces byte-identical output for every scalar this
/// renderer's payloads carry (string/int/float/bool/null) — both are
/// standard JSON encoders over the same value space, so there is no
/// independent formatting decision to drift. `to_string` only fails on a
/// value containing non-finite floats (NaN/Infinity), which JSON cannot
/// represent at all — unreachable here since the payload itself was
/// JSON-decoded from the engine's own serialization.
pub fn canonical_key(value: &Value) -> String {
    serde_json::to_string(value).expect("JSON value must itself be re-serializable")
}

/// One facet dimension's header values in baked axis order: every
/// `axis.values` entry some panel carries, as that panel's original value.
/// A value no panel holds (the row-truncated render path) has no header.
pub fn axis_header_values<'a>(axis: &PartitionAxis, axis_idx: usize, panels: &'a [Panel]) -> Vec<&'a Value> {
    axis.values
        .iter()
        .filter_map(|canon| panels.iter().map(|p| &p.key[axis_idx]).find(|key| canonical_key(key) == *canon))
        .collect()
}

/// How many grid cells hold no data in a `rows_n x cols_n` facet whose
/// `panel_count` panels are populated. Vega's facet `cross`
/// aggregate emits those cells with undefined sort indices, which sort
/// before every populated cell: they take the first grid slots and the
/// populated panels, in row-major order, fill the rest.
pub fn empty_leading_cells(panel_count: usize, rows_n: usize, cols_n: usize) -> Result<usize, String> {
    (rows_n * cols_n)
        .checked_sub(panel_count)
        .ok_or_else(|| format!("multiples: {panel_count} panels do not fit a {rows_n} x {cols_n} grid"))
}

/// The one copy of the proper-subset test: true when at least one panel holds a proper
/// subset of a field's values across the whole chart. `per_panel` is each panel's set of the field's values. A field
/// with at most one distinct value overall has no narrower state, and panels holding no value for it do not count.
pub fn some_panel_narrower(per_panel: impl IntoIterator<Item = std::collections::HashSet<String>>) -> bool {
    let per_panel: Vec<_> = per_panel.into_iter().filter(|values| !values.is_empty()).collect();
    let domain_len = per_panel.iter().flatten().collect::<std::collections::HashSet<_>>().len();
    domain_len > 1 && per_panel.iter().any(|values| values.len() < domain_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_key_matches_json_scalar_encoding() {
        assert_eq!(canonical_key(&Value::from(2019)), "2019");
        assert_eq!(canonical_key(&Value::from("2019")), "\"2019\"");
        assert_eq!(canonical_key(&Value::Null), "null");
        assert_eq!(canonical_key(&Value::from(true)), "true");
    }

    #[test]
    fn empty_cells_come_first_and_headers_follow_the_baked_axis_order() {
        let axes = [PartitionAxis { field: "c".into(), values: vec!["\"x\"".into(), "\"y\"".into()] }];
        let panels = [Panel { key: vec![Value::from("y")], rows: vec![] }, Panel { key: vec![Value::from("x")], rows: vec![] }];
        assert_eq!(empty_leading_cells(panels.len(), 2, 2), Ok(2));
        assert_eq!(empty_leading_cells(3, 2, 2), Ok(1));
        assert!(empty_leading_cells(5, 2, 2).is_err());
        let headers = axis_header_values(&axes[0], 0, &panels);
        assert_eq!(headers, [&Value::from("x"), &Value::from("y")], "baked order, not first appearance");
        assert!(axis_header_values(&axes[0], 0, &panels[1..]).len() == 1, "a value with no panel has no header");
    }
}
