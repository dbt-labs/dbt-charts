//! A map's join: each feature's key text, and the numeric-key contract a lookup column must keep.
//!
//! Ported from `chart-renderer/src/families/geo/geoshape.rs` (`join_keys`, `check_lookup_key`) and
//! production's `utils.is_integer_key_value`; that copy goes at the routing cutover.

use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value};

use crate::geo_source::{Decoded, GeoInput};
use crate::links::js_string;

/// A member of a datum as Vega's field accessor reads it: an object's key or a list's index.
fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Array(items) => items.get(key.parse::<usize>().ok()?),
        other => other.get(key),
    }
}

/// Each feature's join key text, read by the dotted `path` from the datum Vega holds: a GeoJSON item as the document spells
/// it, a TopoJSON feature as `topojson.feature` builds it.
pub fn join_keys(source: &GeoInput, decoded: &Decoded, path: &str) -> Result<Vec<String>, Diagnostic> {
    let first = path.split('.').next();
    if matches!(first, Some("id" | "properties")) {
        let rest = path.split_once('.').map(|(_, rest)| rest);
        return decoded
            .features
            .iter()
            .map(|feature| {
                let root = if first == Some("id") { feature.id.as_ref() } else { Some(&feature.properties) };
                let value = rest.map_or(root, |rest| rest.split('.').try_fold(root, |value, key| Some(member(value?, key))).flatten());
                js_string(value)
            })
            .collect();
    }
    let walk = |root: &Value| js_string(path.split('.').try_fold(Some(root), |value, key| Some(member(value?, key))).flatten());
    if source.format_type == "json" {
        return decoded.items.iter().map(walk).collect();
    }
    decoded
        .features
        .iter()
        .map(|feature| walk(&serde_json::to_value(feature).map_err(|e| diag::err_internal(e.to_string()))?))
        .collect()
}

/// `normalize_data_types` (`families/geo/js_cell.rs`): a mapping cell is Python's `str(value)`; a list keeps its elements.
pub fn normalized(row: &Map<String, Value>) -> Map<String, Value> {
    row.iter().map(|(key, cell)| (key.clone(), if cell.is_object() { Value::String(python_repr(cell)) } else { cell.clone() })).collect()
}

/// Python's `repr` of a JSON value, a mapping or list nested as Python prints it.
fn python_repr(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("[{}]", items.iter().map(python_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(map) => format!("{{{}}}", map.iter().map(|(key, value)| format!("{}: {}", diagnostic::py_str_repr(key), python_repr(value))).collect::<Vec<_>>().join(", ")),
        scalar => diagnostic::py_repr(scalar),
    }
}

/// JavaScript's `String(cell)` (`families/geo/js_cell.rs`): a list joins its elements with commas, a null element empty.
pub fn js_cell_string(cell: &Value) -> Result<String, Diagnostic> {
    let element = |item: &Value| if item.is_null() { Ok(String::new()) } else { js_cell_string(item) };
    Ok(match cell {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => d3rs::js_math::js_number_string(n.as_f64().ok_or_else(|| diag::err_internal(format!("cell {n}: not an f64")))?),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(element).collect::<Result<Vec<_>, _>>()?.join(","),
        Value::Object(_) => "[object Object]".into(),
    })
}

/// JavaScript's `+cell` (`families/geo/js_cell.rs`); a missing cell is `undefined`, which is `NaN`.
pub fn js_number(cell: Option<&Value>) -> Result<f64, Diagnostic> {
    Ok(match cell {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().ok_or_else(|| diag::err_internal(format!("cell {n}: not an f64")))?,
        Some(other) => crate::rows::js_string_to_number(&js_cell_string(other)?).unwrap_or(f64::NAN),
    })
}

/// `+value` as Vega-Lite's quantitative filter reads it (`isValid(x) && isFinite(+x)`).
pub fn finite_number(cell: Option<&Value>) -> Result<Option<f64>, Diagnostic> {
    match cell {
        None | Some(Value::Null) => Ok(None),
        cell => Ok(Some(js_number(cell)?).filter(|n| n.is_finite())),
    }
}

/// The text Vega-Lite's description gives a cell: a list's elements joined with a space, any other cell as `String(cell)`.
pub fn description(cell: &Value) -> Result<String, Diagnostic> {
    match cell {
        Value::Array(items) => Ok(items.iter().map(|item| if item.is_null() { Ok(String::new()) } else { js_cell_string(item) }).collect::<Result<Vec<_>, _>>()?.join(" ")),
        other => js_cell_string(other),
    }
}

/// Python's `str(value)` of a JSON cell.
fn python_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) if n.is_f64() => diagnostic::py_repr(value),
        other => other.to_string(),
    }
}

/// `utils.is_integer_key_value`.
fn is_integer_key(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0 && f.is_finite()),
        Value::String(s) => {
            let stripped = s.trim();
            !stripped.is_empty() && (stripped.chars().all(|c| c.is_ascii_digit()) || stripped.parse::<f64>().is_ok_and(|f| f.is_finite() && f.fract() == 0.0))
        }
        _ => false,
    }
}

/// `validate_map_lookup_key_contract`: a numeric-keyed source needs a lookup column with at least one integer-like value.
pub fn check_lookup_key(chart_id: &str, source: &GeoInput, lookup: &str, rows: &[Map<String, Value>]) -> Result<(), Diagnostic> {
    if source.key_format != "numeric" {
        return Ok(());
    }
    let mut samples: Vec<String> = Vec::new();
    for value in rows.iter().filter_map(|row| row.get(lookup)).filter(|v| !v.is_null()) {
        let text = python_str(value);
        if !samples.contains(&text) {
            samples.push(text);
        }
        if samples.len() == 5 {
            break;
        }
    }
    if samples.is_empty() || rows.iter().filter_map(|row| row.get(lookup)).any(is_integer_key) {
        return Ok(());
    }
    let name = [source.source_name.as_str(), source.url.as_str()].into_iter().find(|s| !s.is_empty()).unwrap_or("custom");
    Err(diag::err_map_lookup_key_mismatch(chart_id, lookup, name, source.join_key.as_str(), "numeric", source.key_examples.clone(), samples))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Twin of chart-renderer's `a_quantitative_value_is_valid_when_plus_x_is_finite`.
    #[test]
    fn a_quantitative_value_is_valid_when_plus_x_is_finite() {
        let number = |v: Value| finite_number(Some(&v)).unwrap();
        assert_eq!(number(json!(2.5)), Some(2.5));
        assert_eq!(number(json!("12")), Some(12.0));
        assert_eq!(number(json!("")), Some(0.0));
        assert_eq!(number(json!(true)), Some(1.0));
        assert_eq!(number(json!("abc")), None);
        assert_eq!(number(json!(null)), None);
        assert_eq!(finite_number(None).unwrap(), None);
        assert_eq!(number(json!([5])), Some(5.0));
        assert_eq!(number(json!([1, 2])), None);
    }

    #[test]
    fn an_integer_key_is_a_whole_number_in_any_spelling() {
        for yes in [json!(6), json!(6.0), json!("6"), json!(" 06 "), json!("6.0"), json!("1e3")] {
            assert!(is_integer_key(&yes), "{yes}");
        }
        for no in [json!(6.5), json!("CA"), json!(""), json!(" "), json!("nan"), json!("inf"), json!(true), json!(null)] {
            assert!(!is_integer_key(&no), "{no}");
        }
    }
}
