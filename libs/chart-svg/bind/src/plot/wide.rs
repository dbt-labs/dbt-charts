//! The wide y fold's series: `y: [a, b]` draws one series per measure, or per (dimension value,
//! measure) with a `color:` dimension. The rows themselves are `crate::wide::fold_wide`'s, the one fold
//! chart-renderer's bar and scatter import too; this names the series they fall into and raises production's
//! errors over the authored list.

use std::collections::HashMap;

use diagnostic::{diag, py_str_repr, Diagnostic};
use serde_json::{Map, Value};

use crate::wide::{wide_series_display, WIDE_SERIES_SEPARATOR};

/// A wide chart's authored `y:` list and what crosses it.
pub struct WideY<'a> {
    pub chart: &'a str,
    pub measures: &'a [String],
    pub field_labels: &'a HashMap<String, String>,
    /// The `color:` column the measures cross with.
    pub dimension: Option<&'a str>,
}

/// One folded series.
#[derive(Debug, Clone, PartialEq)]
pub struct WideSeries {
    /// `measure`, or `<dimension value><WIDE_SERIES_SEPARATOR><measure>`: the series identity.
    pub key: String,
    /// The key with the measure's label in place of its name.
    pub display: String,
}

#[derive(Debug, PartialEq)]
pub struct WideFold {
    /// Sorted by key. A measure with no non-null cell still owns its series.
    pub series: Vec<WideSeries>,
    /// `WARN-WIDE-MEASURE-LABEL-COLLISION`, one per label two derived labels shared.
    pub diagnostics: Vec<Diagnostic>,
}

impl WideY<'_> {
    /// What production raises of the authored list alone, whatever the rows (`validate_wide_measure_labels` then the
    /// separator check of `resolve_wide_measure_channels`): the labels, or the first of the two errors.
    pub fn check(&self) -> Result<display_text::WideLabels, Diagnostic> {
        let labels = display_text::wide_measure_labels(self.measures, self.field_labels).map_err(Diagnostic::refused)?;
        let mut shared: Vec<(&str, Vec<&str>)> = Vec::new();
        for measure in self.measures {
            let label = labels.labels[measure].as_str();
            match shared.iter_mut().find(|(l, _)| *l == label) {
                Some((_, group)) if !group.contains(&measure.as_str()) => group.push(measure),
                Some(_) => {}
                None => shared.push((label, vec![measure])),
            }
        }
        if let Some((label, group)) = shared.iter().find(|(_, group)| group.len() > 1) {
            return Err(diag::err_field_labels_wide_collision(quoted(group), *label).with_sink_param("chart_id", self.chart.into()));
        }
        if self.dimension.is_some() {
            if let Some(measure) = self.measures.iter().find(|m| m.contains(WIDE_SERIES_SEPARATOR)) {
                return Err(diag::err_wide_measure_name_contains_separator(measure.as_str(), WIDE_SERIES_SEPARATOR));
            }
        }
        Ok(labels)
    }

    /// `WARN-WIDE-MEASURE-LABEL-COLLISION`, one per label two derived labels shared.
    pub fn warnings(&self, labels: &display_text::WideLabels) -> Vec<Diagnostic> {
        labels.collisions.iter().map(|(label, group)| diag::warn_wide_measure_label_collision(self.chart, quoted(group), label.as_str())).collect()
    }
}

/// `ERR-MULTI-Y-COLOR-CONFLICT`: a `color:` a `style.color.gradient` turns into a ramp names no series to cross a
/// list `y:` with (`resolve_wide_measure_channels`). `chart_type` is the family's own name.
pub fn refuse_gradient_color(chart: &str, chart_type: &str, color: Option<&str>, gradient: bool) -> Result<(), Diagnostic> {
    match color {
        Some(color) if gradient => Err(diag::err_multi_y_color_conflict(chart, chart_type, color)),
        _ => Ok(()),
    }
}

/// The series `rows` fall into over `y`'s measures, each a column `column_kind` accepts as a measure.
pub fn fold_wide(
    y: &WideY,
    rows: &[Map<String, Value>],
) -> Result<WideFold, Diagnostic> {
    let labels = y.check()?;
    let series = crate::wide::wide_series_names(y.measures, y.dimension, rows)
        .into_iter()
        .map(|key| WideSeries { display: wide_series_display(&key, &labels.labels), key })
        .collect();
    Ok(WideFold { series, diagnostics: y.warnings(&labels) })
}

/// Python's `", ".join(map(repr, names))`.
fn quoted<S: AsRef<str>>(names: &[S]) -> String {
    names.iter().map(|n| py_str_repr(n.as_ref())).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(value: Value) -> Vec<Map<String, Value>> {
        value.as_array().unwrap().iter().map(|r| r.as_object().unwrap().clone()).collect()
    }

    fn fold(measures: &[&str], labels: &[(&str, &str)], dimension: Option<&str>, data: Value) -> Result<WideFold, Diagnostic> {
        let measures: Vec<String> = measures.iter().map(|m| m.to_string()).collect();
        let field_labels = labels.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let y = WideY { chart: "c", measures: &measures, field_labels: &field_labels, dimension };
        fold_wide(&y, &rows(data))
    }

    fn keys(fold: &WideFold) -> Vec<(&str, &str)> {
        fold.series.iter().map(|s| (s.key.as_str(), s.display.as_str())).collect()
    }

    #[test]
    fn measures_fold_to_series_in_y_order() {
        let data = json!([{"revenue": 3, "profit": null}, {"revenue": 4, "profit": 1}, {"revenue": true}]);
        let out = fold(&["revenue", "profit"], &[], None, data).unwrap();
        assert_eq!(keys(&out), [("revenue", "Revenue"), ("profit", "Profit")]);
        assert!(out.diagnostics.is_empty());
    }

    #[test]
    fn a_dimension_crosses_its_first_seen_values_and_a_null_dimension_row_draws_nothing() {
        let data = json!([{"cat": "Tools", "a": 1}, {"cat": null, "a": 2}, {"cat": "Electronics", "a": 3}]);
        let out = fold(&["a"], &[("a", "Units")], Some("cat"), data).unwrap();
        assert_eq!(keys(&out), [("Electronics - a", "Electronics - Units"), ("Tools - a", "Tools - Units")]);
        let separator = fold(&["a - b"], &[], Some("cat"), json!([])).unwrap_err();
        assert_eq!(separator, diag::err_wide_measure_name_contains_separator("a - b", WIDE_SERIES_SEPARATOR));
    }

    #[test]
    fn a_derived_label_collision_warns_and_an_authored_one_is_refused() {
        let out = fold(&["all", "fix-linked"], &[("all", "Fix linked")], None, json!([])).unwrap();
        assert_eq!(keys(&out), [("all", "Fix linked"), ("fix-linked", "fix-linked")]);
        assert_eq!(out.diagnostics, [diag::warn_wide_measure_label_collision("c", "'all', 'fix-linked'", "Fix linked")]);
        let refused = fold(&["a", "b"], &[("a", "Same"), ("b", "Same")], None, json!([])).unwrap_err();
        assert_eq!(refused, diag::err_field_labels_wide_collision("'a', 'b'", "Same").with_sink_param("chart_id", "c".into()));
    }
}
