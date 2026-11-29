//! A query result parsed once: the host loads it, then every engine call that
//! draws from it shares the parsed rows instead of re-reading them.

use std::collections::HashMap;
use std::sync::Arc;

use ::column_types::CellText;
use column_types::{ColumnTypes, SharedRows};
use serde_json::{json, Map, Value};

use crate::families::table::width::MeasurePayload;
use crate::payload_schema::PayloadSchema;
use crate::Payload;

/// One result's rows, decoded from the wire's cell tags, with its declared types.
#[derive(Debug)]
pub struct LoadedRows {
    pub rows: SharedRows,
    pub schema: ColumnTypes,
    pub cell_text: Arc<CellText>,
    /// By row, the columns whose nested non-finite float was read as `null` (`Dataset::lost`).
    pub lost: Arc<Vec<std::collections::BTreeSet<String>>>,
    /// The limit that cut the result short, when one did (`Dataset::truncation`).
    pub truncation: Option<column_types::Truncation>,
}

impl LoadedRows {
    /// The rows of the wire's text, decoded as every dataset the engine draws from is (`bind::run::dataset_of`).
    pub fn from_json(text: &str) -> Result<Self, String> {
        let dataset = ::bind::run::dataset_from_str(text).map_err(|e| format!("parse rows: {e}"))?;
        Ok(Self { rows: dataset.rows, schema: dataset.schema, cell_text: Arc::new(dataset.cell_text), lost: Arc::new(dataset.lost), truncation: dataset.truncation })
    }
}

fn layout_fields(layout: &str) -> Result<Map<String, Value>, String> {
    let Value::Object(fields) = serde_json::from_str(layout).map_err(|e| format!("parse payload: {e}"))? else {
        return Err("parse payload: a layout is an object".to_string());
    };
    for key in ["rows", "datasets", "schema"] {
        if fields.contains_key(key) {
            return Err(format!("parse payload: the layout carries {key:?}; rows arrive as loaded handles"));
        }
    }
    Ok(fields)
}

impl Payload {
    /// The payload `layout` describes over `rows` and the `datasets` beside them.
    pub fn from_layout(
        layout: &str,
        rows: &LoadedRows,
        datasets: &HashMap<String, Arc<LoadedRows>>,
    ) -> Result<Payload, String> {
        let mut fields = layout_fields(layout)?;
        fields.insert("rows".into(), json!([]));
        fields.insert("schema".into(), json!({"rows": {}, "datasets": {}}));
        let mut payload = Payload::deserialize(Value::Object(fields)).map_err(|e| format!("parse payload: {e}"))?;
        payload.rows = rows.rows.clone();
        payload.cell_text = rows.cell_text.clone();
        payload.datasets = Some(datasets.iter().map(|(name, d)| (name.clone(), d.rows.clone())).collect());
        payload.schema = PayloadSchema {
            rows: rows.schema.clone(),
            datasets: datasets.iter().map(|(name, d)| (name.clone(), d.schema.clone())).collect(),
        };
        Ok(payload)
    }
}

impl MeasurePayload {
    /// The measure `layout` describes over `rows`.
    pub fn from_layout(layout: &str, rows: &LoadedRows) -> Result<MeasurePayload, String> {
        let mut fields = layout_fields(layout)?;
        fields.insert("rows".into(), json!([]));
        fields.insert("schema".into(), json!({}));
        let mut payload = MeasurePayload::deserialize(Value::Object(fields)).map_err(|e| format!("parse payload: {e}"))?;
        payload.rows = rows.rows.clone();
        payload.cell_text = rows.cell_text.clone();
        payload.schema = rows.schema.clone();
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(text: &str) -> Arc<LoadedRows> {
        Arc::new(LoadedRows::from_json(text).expect("rows load"))
    }

    #[test]
    fn loading_decodes_each_cell_tag_once() {
        let rows = loaded(r#"{"rows": [{"v": {"decimal": "1.50"}}, {"v": {"non_finite": "nan", "text": "NaN"}}], "schema": {"v": {"kind": "decimal"}}}"#);
        assert_eq!(rows.rows[0]["v"], serde_json::json!(1.5));
        assert_eq!(rows.rows[1]["v"], Value::Null);
        assert_eq!(rows.cell_text[0]["v"].text, "1.50");
        assert_eq!(rows.cell_text[1]["v"].text, "NaN");
    }

    #[test]
    fn a_payload_over_a_handle_shares_its_rows() {
        let rows = loaded(r#"{"rows": [{"a": 1}], "schema": {"a": {"kind": "integer"}}}"#);
        let layout = r#"{"resolved": {"id": "c", "chart_type": "table"}, "width": 10.0, "height": 10.0}"#;
        let datasets = HashMap::from([("q".to_string(), rows.clone())]);
        let payload = Payload::from_layout(layout, &rows, &datasets).expect("layout parses");
        assert!(payload.rows.ptr_eq(&rows.rows));
        assert!(Arc::ptr_eq(&payload.cell_text, &rows.cell_text));
        assert!(payload.datasets.as_ref().unwrap()["q"].ptr_eq(&rows.rows));
        assert_eq!(payload.schema.datasets["q"], rows.schema);
    }

    #[test]
    fn a_layout_that_carries_rows_is_refused() {
        let rows = loaded(r#"{"rows": [], "schema": {}}"#);
        let layout = r#"{"resolved": {}, "rows": [], "width": 1.0, "height": 1.0}"#;
        let err = Payload::from_layout(layout, &rows, &HashMap::new()).err().expect("refused");
        assert!(err.contains("carries \"rows\""), "{err}");
    }
}

#[cfg(test)]
mod nested_non_finite_tests {
    use super::*;
    use column_types::Dataset;
    use indexmap::IndexMap;

    /// The wire of one row with a non-finite float nested in a struct, a list and a JSON value.
    const WIRE: &str = r#"{
        "rows": [{"sfn": {"x": {"non_finite": "nan", "text": "nan"}, "y": 1.5}, "lfn": [1.0, {"non_finite": "inf", "text": "inf"}], "jn": {"a": {"non_finite": "nan", "text": "nan"}}, "lf": [1.0, null]}],
        "schema": {
            "sfn": {"kind": "struct", "fields": [["x", {"kind": "float"}], ["y", {"kind": "float"}]]},
            "lfn": {"kind": "list", "element": {"kind": "float"}},
            "jn": {"kind": "json"},
            "lf": {"kind": "list", "element": {"kind": "float"}}
        }
    }"#;

    /// What `PreparedBoard::new` hands the engine for a loaded result (`python/src/render.rs`).
    fn prepared(loaded: &LoadedRows) -> Dataset {
        Dataset { truncation: loaded.truncation, rows: loaded.rows.clone(), schema: loaded.schema.clone(), cell_text: loaded.cell_text.as_ref().clone(), lost: loaded.lost.as_ref().clone() }
    }

    #[test]
    fn rows_loaded_for_a_kpi_or_callout_keep_where_a_nested_non_finite_float_was_read_as_null() {
        let loaded = LoadedRows::from_json(WIRE).unwrap();
        assert_eq!(loaded.lost[0].iter().map(String::as_str).collect::<Vec<_>>(), ["jn", "lfn", "sfn"], "a plain null in `lf` is data");
        let queries = IndexMap::from([("m".to_string(), prepared(&loaded))]);
        let render = |text: &str| ::bind::display_text::render_text(text, &IndexMap::new(), &queries, &IndexMap::new());
        for refused in ["{{ queries.m.one.sfn.x }}", "{{ queries.m.one.lfn | length }}", "{{ queries.m.one.jn.a }}"] {
            let why = render(refused).unwrap_err().to_string();
            assert!(why.contains("a non-finite float nested in a"), "{refused}: {why}");
        }
        assert_eq!(render("{{ queries.m.one.lf }}").unwrap(), "[1.0, None]");
    }
}
