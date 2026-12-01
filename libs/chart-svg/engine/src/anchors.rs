//! Anchors a render's geometry warnings on the authored key each concerns: the `path` (and `field`, where the
//! warning names a column) a host squiggles in the board file. A warning is raised where the engine measures it, with
//! only the params its message reads; this adds the key, from the chart's public id and those params, once per render.
//! Each arm is the path composition of the detector it replaces, `core/render/warnings/<code in snake case>.py` (the
//! `WARN-KPI-ALIGN-OVERFLOW` arm is `kpi_align_overflow.py`'s `path=`), carried over unchanged.
//! The key rides in the sink params too, since the host's geometry sinks keep a warning's params alone.

use diagnostic::{codes, Diagnostic, ModelPath};
use serde_json::Value;

/// Where one warning points: the authored key under `charts.<id>`, and the column it names, if any.
struct Anchor {
    key: Vec<String>,
    field: Option<String>,
}

fn at(key: &[&str]) -> Option<Anchor> {
    Some(Anchor { key: key.iter().map(|s| s.to_string()).collect(), field: None })
}

fn param<'a>(d: &'a Diagnostic, name: &str) -> Option<&'a str> {
    d.params.get(name).and_then(Value::as_str)
}

/// The anchor of `d`, or `None` for a warning that is not anchored here (a chart-level warning keeps `charts.<id>`).
fn anchor_of(d: &Diagnostic, id: &str, x_of: &impl Fn(&str) -> Option<String>) -> Option<Anchor> {
    let code = d.code;
    let column = |name: &str| param(d, name).map(str::to_string);
    let authored = || param(d, "authored_field").map(str::to_string);
    Some(match code {
        c if c == codes::WARN_ANNOTATION_NOTE_MOVED.id => Anchor { key: vec!["annotations".into(), d.params.get("index")?.as_u64()?.to_string()], field: None },
        c if c == codes::WARN_ANNOTATION_RULE_LABELS_NUMBERED.id => return at(&["annotations"]),
        c if c == codes::WARN_AXIS_LABEL_COLLISION.id => Anchor { key: vec!["x".into()], field: column("field") },
        c if c == codes::WARN_AXIS_TITLE_TRUNCATED.id || c == codes::WARN_CHART_TITLE_TRUNCATED.id || c == codes::WARN_CALLOUT_TEXT_TRUNCATED.id || c == codes::WARN_SERIES_LABEL_TRUNCATED.id || c == codes::WARN_RAIL_VALUE_DROPPED.id => Anchor { key: vec![authored()?], field: None },
        c if c == codes::WARN_BAR_BAND_WIDTH_TOO_NARROW.id => Anchor { key: vec!["x".into()], field: x_of(id) },
        c if c == codes::WARN_BAR_GROUPED_SERIES_COINCIDE.id => Anchor { key: vec!["x".into()], field: column("field") },
        c if c == codes::WARN_DIRECT_OVERLAY_COLLIDES.id => return at(&["style", "key", "direct", "position"]),
        c if c == codes::WARN_ENDPOINT_LABEL_GAP_OVERFLOW.id || c == codes::WARN_ENDPOINT_LABEL_RAIL_TIED.id || c == codes::WARN_ENDPOINT_LABEL_RAIL_OVERFLOW.id => return at(&["style", "key", "direct"]),
        c if c == codes::WARN_FACET_PANEL_WIDTH_BELOW_MINIMUM.id => return at(&["multiples"]),
        c if c == codes::WARN_KPI_ALIGN_OVERFLOW.id => return at(&["style", "align"]),
        c if c == codes::WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED.id => return at(&["style", "variant"]),
        c if c == codes::WARN_KPI_LABEL_TRUNCATED.id => return at(&["label"]),
        c if c == codes::WARN_KPI_SUPPORT_TRUNCATED.id => return at(&["support", "label"]),
        c if c == codes::WARN_LAYER_X_DOMAIN_PAINT_ORDER.id => Anchor { key: vec!["x".into()], field: column("x_field") },
        c if c == codes::WARN_LEGEND_OVERLAY_COVERS_MARKS.id => return at(&["style", "key", "legend", "position"]),
        c if c == codes::WARN_LEGEND_POSITION_WIDTH_FALLBACK.id => Anchor { key: vec!["style".into(), "key".into()], field: Some("key".into()) },
        c if c == codes::WARN_OUTLIERS_TORN_UNSUPPORTED.id => return at(&["style", "outliers", "variant"]),
        c if c == codes::WARN_PATTERN_FALLBACK_FLAT.id => return at(&["pattern"]),
        c if c == codes::WARN_PIE_SIZED_MODE_MISSES_GUARD.id => return at(&["height"]),
        c if c == codes::WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS.id => Anchor { key: ["style", "total", "value", "format"].map(String::from).to_vec(), field: Some("format".into()) },
        c if c == codes::WARN_POINT_MAP_NEGATIVE_SIZE_VALUES.id => Anchor { key: vec!["size".into()], field: column("size_field") },
        c if c == codes::WARN_POINT_MAP_OUT_OF_PROJECTION.id => return at(&["projection"]),
        c if c == codes::WARN_SPARK_LABEL_TRUNCATED.id => return at(&["y"]),
        c if c == codes::WARN_SUPPORT_TABLE_CELL_OVERFLOW.id => return at(&["support_table"]),
        c if c == codes::WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT.id
            || c == codes::WARN_TABLE_CONTENT_TALLER_THAN_WIDE.id
            || c == codes::WARN_TABLE_HEADER_EXTRA_WRAP.id
            || c == codes::WARN_TABLE_NUMERIC_ALIGN_LEFT.id =>
        {
            Anchor { key: vec!["style".into(), "columns".into(), column("column")?], field: None }
        }
        c if c == codes::WARN_TABLE_SCROLL_ROWS_CAPPED.id => return at(&["style", "pagination"]),
        c if c == codes::WARN_TITLE_UNIT_MISMATCH.id => return at(&["title"]),
        _ => return None,
    })
}

/// Anchors every warning this module knows on its authored key, leaving one that already names a path as it is, and
/// writes the path under the public id the board file uses (a warning raised in layout names a nested inline chart by its
/// position, `@rows[0].rows[0]`, which its params keep). `x_of` is a chart's authored `x` column by public id, which the bar band warning names;
/// `public_of` is a chart's public id by the id its warning was raised with.
pub fn anchor_warnings(diagnostics: &mut [Diagnostic], x_of: impl Fn(&str) -> Option<String>, public_of: impl Fn(&str) -> Option<String>) {
    for d in diagnostics.iter_mut().filter(|d| d.path.is_none()) {
        let Some(raised) = param(d, "chart_id").map(str::to_string) else { continue };
        let id = public_of(&raised).unwrap_or(raised);
        let Some(anchor) = anchor_of(d, &id, &x_of) else { continue };
        let mut segments = vec!["charts".to_string(), id];
        segments.extend(anchor.key);
        let path = ModelPath(segments);
        let mut anchored = d.clone().with_sink_param("path", path.to_string().into()).at_path(path);
        if let Some(field) = anchor.field {
            anchored = anchored.with_sink_param("field", field.clone().into()).with_field(field);
        }
        *d = anchored;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every anchored code, with the params its warning carries, lands on the key its detector wrote.
    #[test]
    fn every_anchored_code_lands_on_its_detectors_key() {
        let cases: Vec<(&diagnostic::Code, Value, &str, Option<&str>)> = vec![
            (&codes::WARN_ANNOTATION_NOTE_MOVED, json!({"index": 2}), "annotations.2", None),
            (&codes::WARN_ANNOTATION_RULE_LABELS_NUMBERED, json!({}), "annotations", None),
            (&codes::WARN_AXIS_LABEL_COLLISION, json!({"field": "seg"}), "x", Some("seg")),
            (&codes::WARN_AXIS_TITLE_TRUNCATED, json!({"authored_field": "x_label"}), "x_label", None),
            (&codes::WARN_CHART_TITLE_TRUNCATED, json!({"authored_field": "subtitle"}), "subtitle", None),
            (&codes::WARN_CALLOUT_TEXT_TRUNCATED, json!({"authored_field": "message"}), "message", None),
            (&codes::WARN_SERIES_LABEL_TRUNCATED, json!({"authored_field": "color"}), "color", None),
            (&codes::WARN_RAIL_VALUE_DROPPED, json!({"authored_field": "color"}), "color", None),
            (&codes::WARN_BAR_BAND_WIDTH_TOO_NARROW, json!({}), "x", Some("day")),
            (&codes::WARN_BAR_GROUPED_SERIES_COINCIDE, json!({"field": "k"}), "x", Some("k")),
            (&codes::WARN_DIRECT_OVERLAY_COLLIDES, json!({}), "style.key.direct.position", None),
            (&codes::WARN_ENDPOINT_LABEL_GAP_OVERFLOW, json!({}), "style.key.direct", None),
            (&codes::WARN_ENDPOINT_LABEL_RAIL_TIED, json!({}), "style.key.direct", None),
            (&codes::WARN_ENDPOINT_LABEL_RAIL_OVERFLOW, json!({}), "style.key.direct", None),
            (&codes::WARN_FACET_PANEL_WIDTH_BELOW_MINIMUM, json!({}), "multiples", None),
            (&codes::WARN_KPI_ALIGN_OVERFLOW, json!({}), "style.align", None),
            (&codes::WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED, json!({}), "style.variant", None),
            (&codes::WARN_KPI_LABEL_TRUNCATED, json!({}), "label", None),
            (&codes::WARN_KPI_SUPPORT_TRUNCATED, json!({}), "support.label", None),
            (&codes::WARN_LAYER_X_DOMAIN_PAINT_ORDER, json!({"x_field": "month"}), "x", Some("month")),
            (&codes::WARN_LEGEND_OVERLAY_COVERS_MARKS, json!({}), "style.key.legend.position", None),
            (&codes::WARN_LEGEND_POSITION_WIDTH_FALLBACK, json!({}), "style.key", Some("key")),
            (&codes::WARN_OUTLIERS_TORN_UNSUPPORTED, json!({}), "style.outliers.variant", None),
            (&codes::WARN_PATTERN_FALLBACK_FLAT, json!({}), "pattern", None),
            (&codes::WARN_PIE_SIZED_MODE_MISSES_GUARD, json!({}), "height", None),
            (&codes::WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS, json!({}), "style.total.value.format", Some("format")),
            (&codes::WARN_POINT_MAP_NEGATIVE_SIZE_VALUES, json!({"size_field": "profit"}), "size", Some("profit")),
            (&codes::WARN_POINT_MAP_OUT_OF_PROJECTION, json!({}), "projection", None),
            (&codes::WARN_SPARK_LABEL_TRUNCATED, json!({}), "y", None),
            (&codes::WARN_SUPPORT_TABLE_CELL_OVERFLOW, json!({}), "support_table", None),
            (&codes::WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT, json!({"column": "n"}), "style.columns.n", None),
            (&codes::WARN_TABLE_CONTENT_TALLER_THAN_WIDE, json!({"column": "n"}), "style.columns.n", None),
            (&codes::WARN_TABLE_HEADER_EXTRA_WRAP, json!({"column": "n"}), "style.columns.n", None),
            (&codes::WARN_TABLE_NUMERIC_ALIGN_LEFT, json!({"column": "n"}), "style.columns.n", None),
            (&codes::WARN_TABLE_SCROLL_ROWS_CAPPED, json!({}), "style.pagination", None),
            (&codes::WARN_TITLE_UNIT_MISMATCH, json!({}), "title", None),
        ];
        for (code, params, key, field) in cases {
            let mut params = params;
            params["chart_id"] = json!("c");
            let pairs: Vec<(&'static str, Value)> = code.params.iter().map(|name| (*name, params.get(*name).cloned().unwrap_or_else(|| json!("x")))).collect();
            let mut found = vec![Diagnostic::new(code, pairs)];
            anchor_warnings(&mut found, |_| Some("day".to_string()), |_| None);
            let [d] = found.as_slice() else { unreachable!() };
            assert_eq!(d.path.as_ref().map(ToString::to_string), Some(format!("charts.c.{key}")), "{}", code.id);
            assert_eq!(d.field(), field, "{}", code.id);
        }
    }
}
