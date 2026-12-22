//! A render's diagnostics as the host publishes them. Each warning is worded from its code's templates, a chart's
//! warning with no finer anchor sits on the chart (`charts.<id>`), and the findings that span columns or placements
//! are folded into the one the author reads: a table's cut cells are one warning with a related location per column, a
//! callout's cut field and a pie's starved mode speak once. The host relays the result and decides nothing.

use std::collections::{BTreeMap, BTreeSet};

use diagnostic::{codes, diag, Diagnostic, ModelPath};
use pyrepr::py_repr;
use serde_json::Value;

/// One diagnostic with the message and fix the host shows. An error carries neither: the host words a chart's error itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub diagnostic: Diagnostic,
    pub message: Option<String>,
    pub fix: Option<String>,
}

fn text<'a>(d: &'a Diagnostic, name: &str) -> Option<&'a str> {
    d.params.get(name).and_then(Value::as_str)
}

fn chart_path(public: &str) -> ModelPath {
    ModelPath(vec!["charts".to_string(), public.to_string()])
}

/// The columns of one table whose cells were cut, with the count each lost, in the order they were raised.
struct Cut {
    at: usize,
    columns: Vec<(String, u64)>,
}

/// `diagnostics` with each table's `WARN-TABLE-TEXT-TRUNCATED` records folded into one (counts summed per column), a callout's
/// `WARN-CALLOUT-TEXT-TRUNCATED` kept once per chart and field and a pie's `WARN-PIE-SIZED-MODE-MISSES-GUARD` once per chart (the first of each).
fn fold(diagnostics: &[Diagnostic], public: &impl Fn(&str) -> Option<String>) -> Result<Vec<Diagnostic>, Diagnostic> {
    let named = |raised: &str| public(raised).ok_or_else(|| diag::err_internal(format!("no public id for the chart {raised}")));
    let mut folded: Vec<Diagnostic> = Vec::new();
    let mut cuts: BTreeMap<String, Cut> = BTreeMap::new();
    let mut callouts: BTreeSet<(String, String)> = BTreeSet::new();
    let mut pies: BTreeSet<String> = BTreeSet::new();
    for d in diagnostics {
        let chart = text(d, "chart_id").map(str::to_string);
        match (d.code, chart) {
            (code, Some(chart)) if code == codes::WARN_TABLE_TEXT_TRUNCATED.id => {
                let counted = d.params.get("columns").and_then(Value::as_array).ok_or_else(|| diag::err_internal("a cut table warning carries no per-column counts"))?;
                let cut = cuts.entry(chart).or_insert_with(|| {
                    folded.push(d.clone());
                    Cut { at: folded.len() - 1, columns: Vec::new() }
                });
                for entry in counted {
                    let (Some(column), Some(count)) = (entry.get(0).and_then(Value::as_str), entry.get(1).and_then(Value::as_u64)) else {
                        return Err(diag::err_internal("a cut table warning holds a malformed column count"));
                    };
                    match cut.columns.iter_mut().find(|(seen, _)| seen == column) {
                        Some((_, total)) => *total += count,
                        None => cut.columns.push((column.to_string(), count)),
                    }
                }
            }
            (code, Some(chart)) if code == codes::WARN_CALLOUT_TEXT_TRUNCATED.id => {
                let field = text(d, "authored_field").ok_or_else(|| diag::err_internal("a cut callout warning names no field"))?.to_string();
                if callouts.insert((chart, field)) {
                    folded.push(d.clone());
                }
            }
            (code, Some(chart)) if code == codes::WARN_PIE_SIZED_MODE_MISSES_GUARD.id => {
                if pies.insert(chart) {
                    folded.push(d.clone());
                }
            }
            (code, None) if code == codes::WARN_TABLE_TEXT_TRUNCATED.id || code == codes::WARN_CALLOUT_TEXT_TRUNCATED.id || code == codes::WARN_PIE_SIZED_MODE_MISSES_GUARD.id => {
                return Err(diag::err_internal(format!("{code} names no chart")));
            }
            _ => folded.push(d.clone()),
        }
    }
    for (chart, cut) in cuts {
        let public = named(&chart)?;
        let names: Vec<&str> = cut.columns.iter().map(|(column, _)| column.as_str()).collect();
        let total: u64 = cut.columns.iter().map(|(_, count)| count).sum();
        let mut one = diag::warn_table_text_truncated(public.as_str(), names.join(", "), total).at_path(chart_path(&public));
        for (column, count) in &cut.columns {
            let at = ModelPath(["charts", public.as_str(), "style", "columns", column.as_str()].map(String::from).to_vec());
            one = one.relating_path(at, format!("{column}: {count} value(s) cut"));
        }
        folded[cut.at] = one;
    }
    Ok(folded)
}

/// What a table that could not fit its width adds to the message when a word it cannot break holds a column up.
fn overflow_cause(d: &Diagnostic) -> Result<String, Diagnostic> {
    let Some(cause) = d.params.get("cause").filter(|cause| !cause.is_null()) else {
        return Ok(String::new());
    };
    let column = cause.get("column").ok_or_else(|| diag::err_internal("a table overflow cause names no column"))?;
    let width = cause.get("word_width").and_then(Value::as_f64).ok_or_else(|| diag::err_internal("a table overflow cause carries no word width"))?;
    let word = match cause.get("header_word").and_then(Value::as_str) {
        Some(word) => format!("the word {} in its header", py_repr(&Value::String(word.to_string()))),
        None => "a word in its cells".to_string(),
    };
    Ok(format!(" The {} column cannot go below {width:.0}px: {word} cannot be broken.", py_repr(column)))
}

/// Each of `diagnostics` finished. `public` is a chart's public id by the id its warning was raised with; a warning names its chart by
/// the public id in its params and message from here on.
pub fn finish(diagnostics: &[Diagnostic], public: impl Fn(&str) -> Option<String>) -> Result<Vec<Finished>, Diagnostic> {
    fold(diagnostics, &public)?
        .into_iter()
        .map(|mut d| {
            if !d.code.starts_with("WARN-") {
                return Ok(Finished { diagnostic: d, message: None, fix: None });
            }
            if let Some(raised) = text(&d, "chart_id").map(str::to_string) {
                let id = public(&raised).ok_or_else(|| diag::err_internal(format!("no public id for the chart {raised}")))?;
                if d.path.is_none() {
                    d = d.at_path(chart_path(&id));
                }
                d.params.insert("chart_id", Value::String(id));
            } else if d.path.is_none() {
                let anchored = match text(&d, "path") {
                    Some(raw) => Some(ModelPath::parse(raw).ok_or_else(|| diag::err_internal(format!("{}: the path {raw:?} is not a model path", d.code)))?),
                    None => None,
                };
                if let Some(path) = anchored {
                    d = d.at_path(path);
                }
            }
            let named = |e: diagnostic::MessageError| diag::err_internal(format!("{}: {e}", d.code));
            let mut message = d.message().map_err(named)?;
            if d.code == codes::WARN_TABLE_COLUMNS_OVERFLOW.id {
                message.push_str(&overflow_cause(&d)?);
            }
            let fix = d.fix_text().map_err(named)?;
            Ok(Finished { diagnostic: d, message: Some(message), fix })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn same(id: &str) -> Option<String> {
        Some(id.to_string())
    }

    #[test]
    fn a_tables_cut_columns_are_one_warning_with_each_column_related() {
        let counted = |chart: &str, columns: serde_json::Value| {
            let names: Vec<&str> = columns.as_array().unwrap().iter().map(|entry| entry[0].as_str().unwrap()).collect();
            let total: u64 = columns.as_array().unwrap().iter().map(|entry| entry[1].as_u64().unwrap()).sum();
            diag::warn_table_text_truncated(chart, names.join(", "), total).with_sink_param("columns", columns)
        };
        let cut = [
            counted("t", json!([["name", 2]])),
            counted("u", json!([["city", 1]])),
            counted("t", json!([["city", 3], ["name", 4]])),
        ];
        let done = finish(&cut, same).unwrap();
        let [t, u] = done.as_slice() else { panic!("one warning per table: {done:?}") };
        assert_eq!(t.message.as_deref(), Some("Chart 't': truncated text in column(s) name, city: 9 value(s) were cut with an ellipsis."));
        assert_eq!(t.diagnostic.path.as_ref().map(ToString::to_string).as_deref(), Some("charts.t"));
        let related: Vec<(String, &str)> = t.diagnostic.related.iter().map(|r| (r.path.as_ref().unwrap().to_string(), r.message.as_str())).collect();
        assert_eq!(related, [("charts.t.style.columns.name".to_string(), "name: 6 value(s) cut"), ("charts.t.style.columns.city".to_string(), "city: 3 value(s) cut")]);
        assert_eq!(u.diagnostic.related.len(), 1);
    }

    #[test]
    fn a_callout_field_and_a_pies_mode_speak_once_per_chart() {
        let found = [
            diag::warn_callout_text_truncated("c", "title", "A long title"),
            diag::warn_callout_text_truncated("c", "title", "A long title"),
            diag::warn_callout_text_truncated("c", "message", "Words"),
            diag::warn_pie_sized_mode_misses_guard("p", "hybrid", 0.5, 0.7),
            diag::warn_pie_sized_mode_misses_guard("p", "direct", 0.4, 0.7),
        ];
        let done = finish(&found, same).unwrap();
        let codes: Vec<&str> = done.iter().map(|f| f.diagnostic.code).collect();
        assert_eq!(codes, ["WARN-CALLOUT-TEXT-TRUNCATED", "WARN-CALLOUT-TEXT-TRUNCATED", "WARN-PIE-SIZED-MODE-MISSES-GUARD"]);
        assert_eq!(done[2].diagnostic.params.get("mode"), Some(&json!("hybrid")));
    }

    #[test]
    fn a_chart_warning_with_no_finer_anchor_sits_on_the_chart_under_its_public_id() {
        let found = [diag::warn_table_columns_overflow("@rows[0]", 900.0, 600.0, "'City', 'State'")];
        let done = finish(&found, |raised| (raised == "@rows[0]").then(|| "t".to_string())).unwrap();
        assert_eq!(done[0].diagnostic.path.as_ref().map(ToString::to_string).as_deref(), Some("charts.t"));
        assert_eq!(done[0].message.as_deref(), Some("Table 't' needs 900px but has only 600px, so these columns do not fit: 'City', 'State'."));
        assert!(done[0].fix.is_some());
    }

    #[test]
    fn an_overflow_names_the_word_that_holds_its_column_up() {
        let cause = json!({"column": "city", "word_width": 120.4, "header_word": "Population"});
        let found = [diag::warn_table_columns_overflow("t", 900.0, 600.0, "'City', 'State'").with_sink_param("cause", cause)];
        let done = finish(&found, same).unwrap();
        assert!(done[0].message.as_deref().unwrap().ends_with(" The 'city' column cannot go below 120px: the word 'Population' in its header cannot be broken."));
    }
}
