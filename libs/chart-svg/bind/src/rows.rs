//! Reading dataset rows: cell access, Python and JS comparison laws, authored sort, and the
//! wire's cell tags. Nothing here measures text or builds a node.

use std::borrow::Cow;

use column_types::{CellRow, CellStep, CellTag, CellTags, CellText, ColumnType, ColumnTypes};
use serde::Deserialize;
use serde_json::Value;

/// The tag of the cell at `row`, `column`, if the wire tagged it.
pub fn tag_at<'a>(tags: &'a [CellRow], row: usize, column: &str) -> Option<&'a CellTag> {
    tags.get(row)?.get(column)?.own()
}

/// The decimal places `columns` record: the deepest place where any of their `DECIMAL` cells has a nonzero digit. A
/// column's declared scale is only a limit, so a place that is zero in every cell is not one. Zero where the rows carry no
/// decimal text.
pub fn recorded_places(text: &[CellRow], columns: &[&str]) -> u32 {
    let cells = columns.iter().flat_map(|column| (0..text.len()).filter_map(move |row| tag_at(text, row, column)));
    cells
        .filter(|tag| tag.non_finite.is_none() && !tag.text.contains(['e', 'E']))
        .filter_map(|tag| tag.text.split_once('.').map(|(_, places)| places.trim_end_matches('0').len() as u32))
        .max()
        .unwrap_or(0)
}

/// What [`decode_cells`] read off the rows besides their numbers.
#[derive(Debug, Default)]
pub struct Decoded {
    /// The tags of each tagged cell, by row: the cell's own, or those nested in it by their path.
    pub text: CellText,
}

/// The one place the wire's cell markers are read, so every family sees plain
/// numbers. JSON has no `NaN`/`Infinity`/exact Decimal, so the Python seam tags
/// a finite Decimal as `{"decimal": str(value)}` and a non-finite float or
/// Decimal as `{"non_finite": "nan" | "inf" | "-inf", "text": str(value)}`. A
/// Decimal becomes the float it converts to; a non-finite value becomes `null`,
/// the missing value every family already handles. Returns the tags of each
/// tagged cell, a nested one by its path; a malformed marker is an error.
///
/// `schema` says where a marker can stand: a JSON cell holds no Decimal and is left as written, so
/// an object of the user's shaped like a marker stays theirs. A column the schema does not declare,
/// and a position under no declared type, read markers wherever they are.
pub fn decode_cells(rows: &mut [serde_json::Map<String, Value>], schema: &ColumnTypes) -> Result<Decoded, String> {
    let mut decoded = Decoded::default();
    for row in rows.iter_mut() {
        let mut tags = CellRow::new();
        for (column, cell) in row.iter_mut() {
            let mut nested = Vec::new();
            if let Some(tag) = decode_value(cell, (schema.get(column).ok(), false), (&mut nested, &mut Vec::new()))? {
                tags.insert(column.clone(), CellTags::Own(tag));
            } else if !nested.is_empty() {
                tags.insert(column.clone(), CellTags::Nested(nested));
            }
        }
        decoded.text.push(tags);
    }
    Ok(decoded)
}

/// `v` with its markers read: the tag of `v` itself when it is the cell (`path` empty), else each one is pushed to
/// `nested` by its path. `(declared, in_json)`: inside a JSON cell, which holds no Decimal (an object shaped like
/// that marker is the user's) but can hold a non-finite float.
fn decode_value(v: &mut Value, (declared, in_json): (Option<&ColumnType>, bool), (nested, path): (&mut Vec<(Vec<CellStep>, CellTag)>, &mut Vec<CellStep>)) -> Result<Option<CellTag>, String> {
    let in_json = in_json || matches!(declared, Some(ColumnType::Json));
    let markable = in_json || matches!(declared, None | Some(ColumnType::Decimal | ColumnType::Float));
    match v {
        Value::Object(o) => {
            let decimal = (markable && !in_json).then(|| o.get("decimal")).flatten();
            let tag = match (decimal, markable.then(|| o.get("non_finite")).flatten()) {
                (Some(Value::String(text)), None) if o.len() == 1 => {
                    let number = text
                        .parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .ok_or_else(|| format!("cell tagged decimal is not a finite number: {text:?}"))?;
                    Some((CellTag { text: text.clone(), non_finite: None }, Value::Number(number)))
                }
                // An int past 64 bits, which the wire tags anywhere; the marker of one in reach of 64 bits is a user's object.
                _ if (markable || matches!(declared, Some(ColumnType::Integer))) && o.len() == 1 && o.get("int").and_then(Value::as_str).is_some_and(past_64_bits) => {
                    let digits = o.get("int").and_then(Value::as_str).unwrap_or_default().to_string();
                    let number = digits.parse::<f64>().ok().and_then(serde_json::Number::from_f64).ok_or_else(|| format!("cell tagged int is no number: {digits:?}"))?;
                    Some((CellTag { text: digits, non_finite: None }, Value::Number(number)))
                }
                (None, Some(Value::String(kind))) if o.len() <= 2 => {
                    let non_finite = match kind.as_str() {
                        "nan" => f64::NAN,
                        "inf" => f64::INFINITY,
                        "-inf" => f64::NEG_INFINITY,
                        other => return Err(format!("cell tagged non_finite has unknown kind {other:?}")),
                    };
                    let text = o.get("text").and_then(Value::as_str).unwrap_or(kind);
                    Some((CellTag { text: text.to_string(), non_finite: Some(non_finite) }, Value::Null))
                }
                _ => None,
            };
            if let Some((tag, decoded)) = tag {
                *v = decoded;
                if path.is_empty() {
                    return Ok(Some(tag));
                }
                nested.push((path.clone(), tag));
                return Ok(None);
            }
            for (name, child) in o.iter_mut() {
                let field = match declared {
                    Some(ColumnType::Struct(fields)) => fields.iter().find(|(n, _)| n == name).map(|(_, t)| t),
                    _ => None,
                };
                path.push(CellStep::Field(name.clone()));
                decode_value(child, (field, in_json), (&mut *nested, &mut *path))?;
                path.pop();
            }
        }
        Value::Array(items) => {
            let element = match declared {
                Some(ColumnType::List(element)) => Some(&**element),
                _ => None,
            };
            for (at, child) in items.iter_mut().enumerate() {
                path.push(CellStep::Item(at));
                decode_value(child, (element, in_json), (&mut *nested, &mut *path))?;
                path.pop();
            }
        }
        _ => {}
    }
    Ok(None)
}

/// Whether `digits` spell an int no 64-bit integer holds.
fn past_64_bits(digits: &str) -> bool {
    let unsigned = digits.strip_prefix('-').unwrap_or(digits);
    !unsigned.is_empty() && unsigned.bytes().all(|b| b.is_ascii_digit()) && digits.parse::<i64>().is_err() && digits.parse::<u64>().is_err()
}

/// The authored chart-level sort (Python's `ChartSort`) — orders a categorical
/// channel's domain. Shared by bar.rs and scatter.rs, which apply it with
/// their own family's aggregate.
#[derive(Deserialize)]
pub struct ChartSort {
    pub by: String,
    pub order: SortDir,
}

impl From<&board_model::chart::annotation::ChartSort> for ChartSort {
    fn from(sort: &board_model::chart::annotation::ChartSort) -> Self {
        let order = if sort.order == board_model::chart::annotation::SortOrder::Desc { SortDir::Desc } else { SortDir::Asc };
        ChartSort { by: sort.by.clone(), order }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SortDir {
    Asc,
    Desc,
}

/// The per-category aggregate an authored `sort` ranks by — the engine's
/// `EncodingSortField.op` (`x_domain_order(..., op=)`): `Sum` for
/// a stacked bar sorted by its own measure (`bar_sort_op`), `Min` for every
/// other bar sort and every other dimension axis
/// (`dimension_sort_to_vl` pins `op: "min"`).
#[derive(Clone, Copy, PartialEq)]
pub enum SortAggregate {
    Sum,
    Min,
}

/// A `connect:` cell: the order column holds all numbers, or all text (ISO dates sort as text).
enum OrderKey<'a> {
    Number(f64),
    Text(&'a str),
}

/// `connect: <column>` draws the path in that column's ascending order: the row indices in that order. The sort is
/// stable, so rows that tie keep the order the query returned them in.
pub fn connect_order(id: &str, column: &str, rows: &[serde_json::Map<String, Value>]) -> Result<Vec<usize>, String> {
    let mut keys = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        keys.push(match row.get(column) {
            None | Some(Value::Null) => return Err(format!("line {id:?}: connect column {column:?} is empty in row {}", i + 1)),
            Some(Value::String(s)) => OrderKey::Text(s),
            Some(other) => match other.as_f64() {
                Some(n) => OrderKey::Number(n),
                None => return Err(format!("line {id:?}: connect column {column:?} holds {other} in row {}; it takes numbers or text", i + 1)),
            },
        });
    }
    if keys.windows(2).any(|w| matches!((&w[0], &w[1]), (OrderKey::Number(_), OrderKey::Text(_)) | (OrderKey::Text(_), OrderKey::Number(_)))) {
        return Err(format!("line {id:?}: connect column {column:?} mixes numbers and text"));
    }
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| match (&keys[a], &keys[b]) {
        (OrderKey::Number(a), OrderKey::Number(b)) => a.total_cmp(b),
        (OrderKey::Text(a), OrderKey::Text(b)) => a.cmp(b),
        (OrderKey::Number(_), OrderKey::Text(_)) => std::cmp::Ordering::Less,
        (OrderKey::Text(_), OrderKey::Number(_)) => std::cmp::Ordering::Greater,
    });
    Ok(order)
}

/// `rows` reordered by [`connect_order`].
pub fn order_rows(id: &str, column: &str, rows: &mut Vec<serde_json::Map<String, Value>>) -> Result<(), String> {
    let order = connect_order(id, column, rows)?;
    let mut taken: Vec<Option<_>> = std::mem::take(rows).into_iter().map(Some).collect();
    rows.extend(order.into_iter().map(|i| taken[i].take().expect("an order visits each row once")));
    Ok(())
}

/// A narrowed panel's domain for `field`: the bands its own rows hold, in first-appearance order, or ranked by the authored sort
/// over those rows (Vega sorts each panel's scale natively; only a shared domain is pinned).
pub fn narrowed_domain(rows: &[serde_json::Map<String, Value>], field: &str, sort: Option<&ChartSort>) -> Result<Vec<String>, String> {
    let domain = first_appearance(rows, field);
    match sort {
        Some(sort) => {
            let refs: Vec<&serde_json::Map<String, Value>> = rows.iter().collect();
            min_ranked_domain(domain, &refs, |row| row_str(row, field), sort).map_err(|e| format!("heatmap: {e}"))
        }
        None => Ok(domain),
    }
}

/// Reorder `base_order` (a categorical domain in first-occurrence row
/// order) by an authored `sort`'s per-category aggregate — the one ranking
/// law bar, line/area, and heatmap all share, parameterized on `agg`
/// (`x_domain_order`'s own `op=` in the engine; bar calls this with
/// `bar_sort_op`'s verdict, line/area/heatmap with `Min`).
///
/// `pin_sorted_domain` bakes the resulting order as an explicit VL
/// `scale.domain` — so an unranked category (no value for the sort field on
/// any row) always TRAILS, on both directions, matching `x_domain_order`'s
/// own `ranked + unranked` return: pinning an explicit domain means Vega
/// just draws the array as given, never consulting its own native
/// sort-comparator placement for what's absent. Ties are stable
/// (`sort_by`), so ties keep first-occurrence order.
///
/// Under `Sum`, a numeric string parses (`row_num` tolerates it, matching
/// the engine's own `coerce_numeric_cell` under `op == "sum"`); any other
/// non-numeric value refuses by name here — a deliberate divergence, since
/// `coerce_numeric_cell` instead reads it as no value (drops that row, the
/// same as an absent one) — the same refusal bar.rs's own `CatOrder::Field`
/// doc comment documents. Under `Min` the sort value is compared as itself:
/// numbers numerically, strings by code point, a value
/// of the other kind passed over; keys of both kinds make Python's sort raise,
/// which `x_domain_order` answers with row order.
pub fn dimension_sort_domain(
    rows: &[serde_json::Map<String, Value>],
    field: &str,
    base_order: Vec<String>,
    sort: Option<&ChartSort>,
    agg: SortAggregate,
    family: &str,
) -> Result<Vec<String>, String> {
    let Some(sort) = sort else {
        return Ok(base_order);
    };
    let mut mins: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    let mut sums: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for row in rows {
        let Some(raw) = row.get(&sort.by).filter(|v| !v.is_null()) else { continue };
        let cat = row_str(row, field);
        match agg {
            SortAggregate::Min => match mins.get_mut(&cat) {
                // A value Python cannot compare against the min is passed over.
                Some(min) => {
                    if raw_x_order(raw, min).is_ok_and(std::cmp::Ordering::is_lt) {
                        *min = raw.clone();
                    }
                }
                None => {
                    mins.insert(cat, raw.clone());
                }
            },
            SortAggregate::Sum => {
                let val = row_num(row, &sort.by).filter(|v| v.is_finite()).ok_or_else(|| {
                    format!(
                        "{family}: sort by {:?} is not supported — Vega's `sum` over \
                         non-numeric values is not ported",
                        sort.by
                    )
                })?;
                *sums.entry(cat).or_insert(0.0) += val;
            }
        }
    }
    let keys: std::collections::HashMap<String, Value> = match agg {
        SortAggregate::Min => mins,
        SortAggregate::Sum => sums
            .into_iter()
            .map(|(cat, total)| {
                let total = serde_json::Number::from_f64(total)
                    .ok_or_else(|| format!("{family}: the sum of {:?} over {cat:?} is not finite", sort.by))?;
                Ok((cat, Value::Number(total)))
            })
            .collect::<Result<_, String>>()?,
    };
    let (mut ranked, unranked): (Vec<String>, Vec<String>) =
        base_order.iter().cloned().partition(|c| keys.contains_key(c));
    // A column of both kinds makes Python's sort raise: `x_domain_order` keeps row order.
    let numeric = ranked.iter().all(|c| matches!(keys[c], Value::Number(_) | Value::Bool(_)));
    let textual = ranked.iter().all(|c| keys[c].is_string());
    if !numeric && !textual {
        return Ok(base_order);
    }
    ranked.sort_by(|a, b| {
        let ord = raw_x_order(&keys[a], &keys[b]).expect("one kind of key is ordered");
        if sort.order == SortDir::Desc { ord.reverse() } else { ord }
    });
    ranked.extend(unranked);
    Ok(ranked)
}

/// How many distinct `field` values `rows` carry under Python's equality, as
/// `len({row[field] ...})` counts the bands of the raw query result.
pub fn distinct_values(rows: &[serde_json::Map<String, Value>], field: &str) -> usize {
    rows.iter()
        .filter(|row| row.contains_key(field))
        .map(|row| py_scalar_key(&row[field]))
        .collect::<std::collections::HashSet<_>>()
        .len()
}

/// `count_horizontal_bar_categories`: the distinct `str()` of
/// the category field over the rows that carry it non-null.
pub fn count_horizontal_bar_categories(rows: &[serde_json::Map<String, Value>], field: &str) -> usize {
    rows.iter()
        .filter(|row| row.get(field).is_some_and(|v| !v.is_null()))
        .map(|row| row_str(row, field))
        .collect::<std::collections::HashSet<_>>()
        .len()
}

/// Numeric value from a row column; text reads as none, however it looks.
pub fn row_num(row: &serde_json::Map<String, Value>, field: &str) -> Option<f64> {
    match row.get(field)? {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// The rows whose `field` holds a number, each with that number. A null or non-numeric measure
/// draws no mark and no label (Vega skips the datum), so every pass over a measure reads rows here.
pub fn valued_rows<'a>(
    rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>,
    field: &str,
) -> Vec<(&'a serde_json::Map<String, Value>, f64)> {
    rows.into_iter().filter_map(|row| row_num(row, field).map(|val| (row, val))).collect()
}

/// Python's comparison of two raw values: numbers (bools included) with numbers,
/// strings with strings, any other pair has no order (`TypeError`).
pub fn raw_x_order(a: &Value, b: &Value) -> Result<std::cmp::Ordering, String> {
    // A bool is an int to Python.
    let number = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    let order = match (a, b) {
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        _ => number(a).zip(number(b)).and_then(|(a, b)| a.partial_cmp(&b)),
    };
    order.ok_or_else(|| format!("x values {a} and {b} have no order"))
}

/// `rows` with each non-null `x_field` replaced by its position on the drawn x axis, so a
/// "last x" read follows the axis (the latest instant on a time axis, the last category on a
/// band one) instead of comparing text ("Before" outranks "After"). A null or absent x stays
/// as it is (the walk-backs skip it); an x the axis does not draw is an error, never a
/// dropped row.
pub fn x_ranked_rows(
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
) -> Result<Vec<serde_json::Map<String, Value>>, String> {
    let rank: std::collections::HashMap<&str, usize> = domain.iter().enumerate().map(|(at, x)| (x.as_str(), at)).collect();
    rows.iter()
        .map(|row| {
            let mut ranked = row.clone();
            if row.get(x_field).is_some_and(|x| !x.is_null()) {
                let x = row_str(row, x_field);
                let at = rank.get(x.as_str()).ok_or_else(|| format!("x value {x:?} is not on the drawn x axis"))?;
                ranked.insert(x_field.to_string(), Value::from(*at));
            }
            Ok(ranked)
        })
        .collect()
}

/// The engine's `last_nonnull_value_per_series`: each
/// series' value at its own greatest x, found by walking the rows in order and
/// replacing the held pair whenever a row's raw x is `>=` the held one (Python's
/// comparison of the raw values, so the later of two equal xs wins and an
/// unsorted string x compares lexicographically; a time axis hands in its
/// instants, not its text). A row with a null series, x or
/// y is skipped; an x pair of different types has no order and is refused.
pub fn last_nonnull_value_per_series(
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    y_field: &str,
    series_field: &str,
) -> Result<std::collections::HashMap<String, f64>, String> {
    let mut latest: std::collections::HashMap<String, (&Value, f64)> = std::collections::HashMap::new();
    for row in rows {
        let (Some(x), Some(y)) = (row.get(x_field).filter(|v| !v.is_null()), row_num(row, y_field)) else {
            continue;
        };
        if row.get(series_field).is_none_or(Value::is_null) {
            continue;
        }
        let series = row_str(row, series_field);
        let replaces = match latest.get(&series) {
            None => true,
            Some((held, _)) => raw_x_order(x, held).map_err(|e| format!("{e} (series {series:?})"))?.is_ge(),
        };
        if replaces {
            latest.insert(series, (x, y));
        }
    }
    Ok(latest.into_iter().map(|(series, (_, y))| (series, y)).collect())
}

/// A column's value at its greatest
/// raw x, the first of equal xs winning. A row with a null x or y is skipped.
pub fn last_nonnull_value(
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    y_field: &str,
) -> Result<Option<f64>, String> {
    let mut latest: Option<(&Value, f64)> = None;
    for row in rows {
        let (Some(x), Some(y)) = (row.get(x_field).filter(|v| !v.is_null()), row_num(row, y_field)) else {
            continue;
        };
        let replaces = match latest {
            None => true,
            Some((held, _)) => raw_x_order(x, held)?.is_gt(),
        };
        if replaces {
            latest = Some((x, y));
        }
    }
    Ok(latest.map(|(_, y)| y))
}

/// Whether a column reads as years: value-only, no
/// column-name signal: every non-null `field` value is an int (a JSON
/// `Value::Number` with no fractional part), a 4-digit string matching
/// `^\d{4}$`, or an integral float (a warehouse NUMERIC/Decimal year comes
/// back as a JSON number that may still carry a `.0`) — each in
/// `[1700, 2100]`. A JSON `Value::Bool` never matches (`Value::Number`
/// can't confuse a bool with a number the way Python's `isinstance(v,
/// int)` can, so there is no separate bool exclusion to port). Empty input
/// (every row's `field` null or absent) is not year-shaped.
///
/// A year-shaped x is rewritten to ISO dates BEFORE its type is classified, so a
/// bare year resolves `temporal` even though it has no
/// date-like STRUCTURAL shape at all — `x_values_are_temporal_candidates`
/// alone does not catch it. This predicate is the missing precondition a
/// categorical-x gate (line/area's authored-sort gate) needs alongside it.
pub fn is_year_shaped(types: &ColumnTypes, rows: &[serde_json::Map<String, Value>], field: &str) -> Result<bool, String> {
    use crate::column_kind::{field_kind_in, Window};
    // Every non-null cell, as `normalize_labeled_temporal` reads `values`: it then rewrites every row.
    Ok(field_kind_in(types, rows, field, Window::All).map_err(|d| d.to_string())?.is_year())
}

/// A color channel's legend/palette domain: the distinct values, sorted the
/// way Vega-Lite's nominal scale sorts an unpinned domain.
pub fn color_domain_of<'a>(
    rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>,
    color_field: &str,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut domain: Vec<String> = rows
        .into_iter()
        .map(|row| row_str(row, color_field))
        .filter(|v| seen.insert(v.clone()))
        .collect();
    domain.sort();
    domain
}

/// support_table per_series row order for a non-stacked line/non-stacked
/// area: ascending by each series' own
/// y value at the chart's LAST x (ties broken alphabetically), so
/// series_order[0] sits at the visual bottom of the chart, matching how the
/// strip reads top-to-bottom against the chart's own top-to-bottom line
/// order. "Last x" is the greatest `x_field` value of the rows it is handed, which
/// callers rank by axis position (`x_ranked_rows`).
pub fn last_y_ascending_order(
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    y_field: &str,
    color_field: &str,
    distinct: &[String],
) -> Result<Vec<String>, String> {
    // The engine compares raw values with `max`, skipping nulls.
    let mut last_x: Option<&Value> = None;
    for x in rows.iter().filter_map(|r| r.get(x_field)).filter(|v| !v.is_null()) {
        if last_x.map_or(Ok(true), |held| raw_x_order(x, held).map(|o| o.is_gt()))? {
            last_x = Some(x);
        }
    }
    let is_last_x = |r: &serde_json::Map<String, Value>| match (last_x, r.get(x_field)) {
        (Some(last), Some(x)) if !x.is_null() => raw_x_order(x, last).is_ok_and(|o| o.is_eq()),
        _ => false,
    };
    let mut last_y: std::collections::HashMap<String, f64> = distinct.iter().map(|s| (s.clone(), 0.0)).collect();
    for row in rows.iter().filter(|r| is_last_x(r)) {
        let s = row_str(row, color_field);
        if s.is_empty() {
            continue;
        }
        if let Some(y) = row_num(row, y_field) {
            last_y.insert(s, y);
        }
    }
    let mut out = distinct.to_vec();
    out.sort_by(|a, b| last_y[a].partial_cmp(&last_y[b]).unwrap().then_with(|| a.cmp(b)));
    Ok(out)
}


#[cfg(test)]
mod is_year_shaped_tests {
    use super::*;
    use column_types::ColumnType;

    fn declared(kind: ColumnType) -> ColumnTypes {
        ColumnTypes::default().with("year", kind.clone()).with("code", kind)
    }

    fn year_shaped(kind: ColumnType, rows: &[serde_json::Map<String, Value>], field: &str) -> bool {
        is_year_shaped(&declared(kind), rows, field).expect("declared")
    }

    fn rows(field: &str, values: &[Value]) -> Vec<serde_json::Map<String, Value>> {
        values
            .iter()
            .map(|v| {
                let mut m = serde_json::Map::new();
                m.insert(field.to_string(), v.clone());
                m
            })
            .collect()
    }

    /// `[1700, 2100]` is inclusive at both ends (`is_year_shaped`'s
    /// own `YEAR_MIN <= y <= YEAR_MAX`), string or number alike.
    #[test]
    fn the_1700_2100_range_is_inclusive_at_both_ends() {
        let r = rows("year", &[Value::String("1700".into()), Value::String("2100".into())]);
        assert!(year_shaped(ColumnType::String, &r, "year"));
        let r = rows("year", &[serde_json::json!(1700), serde_json::json!(2100)]);
        assert!(year_shaped(ColumnType::Integer, &r, "year"));
    }

    /// One value just outside either bound fails the WHOLE domain, string or
    /// number alike — the gate is a per-value AND, not a range over the
    /// domain's extremes.
    #[test]
    fn a_value_one_outside_either_bound_fails_the_whole_domain() {
        let r = rows("year", &[Value::String("1699".into()), Value::String("2000".into())]);
        assert!(!year_shaped(ColumnType::String, &r, "year"));
        let r = rows("year", &[Value::String("2000".into()), Value::String("2101".into())]);
        assert!(!year_shaped(ColumnType::String, &r, "year"));
        let r = rows("year", &[serde_json::json!(1699), serde_json::json!(2000)]);
        assert!(!year_shaped(ColumnType::Integer, &r, "year"));
    }

    /// A non-year 4-digit number outside `[1700, 2100]` — e.g. a product
    /// code or a quantity — never counts as year-shaped, string or number.
    #[test]
    fn a_non_year_4_digit_number_is_not_year_shaped() {
        let r = rows("code", &[Value::String("1234".into()), Value::String("5678".into())]);
        assert!(!year_shaped(ColumnType::String, &r, "code"));
        let r = rows("code", &[serde_json::json!(1234), serde_json::json!(5678)]);
        assert!(!year_shaped(ColumnType::Integer, &r, "code"));
    }

    /// A declared float is a measure, not a year; a declared decimal is one.
    #[test]
    fn a_declared_float_is_never_year_shaped() {
        let r = rows("year", &[serde_json::json!(2020.0), serde_json::json!(2021.0)]);
        assert!(!year_shaped(ColumnType::Float, &r, "year"));
        assert!(year_shaped(ColumnType::Decimal, &r, "year"));
    }
}

/// Display string from a row column. This is the engine's Vega-drawn
/// convention (axis tick labels, strip cell text — anywhere the raw datum
/// reaches Vega, which stringifies with JS `toString`), not Python's
/// `str()`: a bool renders JSON-native `"true"`/`"false"`. The one place
/// the engine instead builds a label host-side with Python `str()` — wide
/// series naming — uses `wide_dimension_str` below, not this function; do
/// not special-case `Value::Bool` here, or every one of `row_str`'s other
/// ~29 call sites across bar/heatmap/line/pie/scatter/support_table_strip
/// would silently disagree with what Vega actually draws.
pub fn row_str(row: &serde_json::Map<String, Value>, field: &str) -> String {
    cell_str(row.get(field))
}

/// Distinct values of `field` in first-appearance order: Vega-Lite's domain for a nominal scale pinned
/// `sort: null`.
pub fn first_appearance<'a>(rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>, field: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    rows.into_iter().map(|row| row_str(row, field)).filter(|v| seen.insert(v.clone())).collect()
}

/// How Vega prints a null category.
pub const NULL_CATEGORY: &str = "null";

/// A nominal color's domain as Vega builds it: values sorted by UTF-16 code unit, a null keyed by its text
/// `null` with whichever came first (a real null ranks before every value, the text sorts in place), and
/// whether that first was the real null.
pub fn category_domain(rows: &[serde_json::Map<String, Value>], field: &str) -> (Vec<String>, bool) {
    let mut null_is_js = None;
    let mut seen = std::collections::HashSet::new();
    let mut domain: Vec<String> = Vec::new();
    for row in rows {
        let null_cell = row.get(field).is_none_or(Value::is_null);
        let name = if null_cell { NULL_CATEGORY.to_string() } else { row_str(row, field) };
        if name == NULL_CATEGORY {
            null_is_js.get_or_insert(null_cell);
        } else if seen.insert(name.clone()) {
            domain.push(name);
        }
    }
    if null_is_js == Some(false) {
        domain.push(NULL_CATEGORY.to_string());
    }
    domain.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    if null_is_js == Some(true) {
        domain.insert(0, NULL_CATEGORY.to_string());
    }
    (domain, null_is_js == Some(true))
}

/// Python's `str(value)` of a JSON cell: a string as it is, `True`/`False`, `repr` of a float, an integer's digits.
pub fn python_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) if n.is_f64() => pyrepr::py_repr(value),
        other => other.to_string(),
    }
}

/// `row_str` of one cell.
pub fn cell_str(cell: Option<&Value>) -> String {
    row_cell_str(cell).into_owned()
}

/// `row_str` without copying a string cell.
pub fn row_str_ref<'a>(row: &'a serde_json::Map<String, Value>, field: &str) -> Cow<'a, str> {
    row_cell_str(row.get(field))
}

fn row_cell_str(cell: Option<&Value>) -> Cow<'_, str> {
    match cell {
        Some(Value::String(s)) => Cow::Borrowed(s),
        Some(Value::Null) | None => Cow::Borrowed(""),
        Some(other) => Cow::Owned(other.to_string()),
    }
}

/// JS `Number(string)` (ECMA-262 StringToNumber): `None` where it is `NaN`.
/// Blank is 0; `0x`/`0o`/`0b` prefixes read an unsigned integer; `Infinity`
/// is the only named value; decimals take no digit separators and no
/// trailing garbage.
pub fn js_string_to_number(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if t.is_empty() {
        return Some(0.0);
    }
    let radix = match t.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        let digits = &t[2..];
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return None;
        }
        return Some(digits.chars().fold(0.0, |acc, c| acc * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))));
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'-' => (-1.0, &t[1..]),
        b'+' => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return Some(sign * f64::INFINITY);
    }
    let (mantissa, exponent) = body.split_once(['e', 'E']).map_or((body, None), |(m, e)| (m, Some(e)));
    let (int, frac) = mantissa.split_once('.').map_or((mantissa, None), |(i, f)| (i, Some(f)));
    let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = all_digits(int) && frac.is_none_or(all_digits) && !(int.is_empty() && frac.is_none_or(str::is_empty));
    let exponent_ok = exponent.is_none_or(|e| {
        let digits = e.strip_prefix(['+', '-']).unwrap_or(e);
        !digits.is_empty() && all_digits(digits)
    });
    if !mantissa_ok || !exponent_ok {
        return None;
    }
    body.parse::<f64>().ok().map(|v| sign * v)
}

/// JS `Number(v)` of a JSON scalar; `None` where it is `NaN`.
pub fn js_to_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => js_string_to_number(s),
        _ => None,
    }
}

/// JS `a < b` on two non-null JSON scalars: two strings compare by UTF-16
/// code unit, anything else as numbers (a numeric string coerces, a
/// non-numeric one is `NaN` and compares false both ways).
pub fn js_less(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.encode_utf16().lt(y.encode_utf16()),
        _ => matches!((js_to_number(a), js_to_number(b)), (Some(x), Some(y)) if x < y),
    }
}

/// Vega's `ascending` comparator on two JSON scalars with JS `<`/`>`
/// coercion: numbers compare numerically (a numeric string coerces), strings
/// lexicographically, and a number against a non-numeric string is "equal".
fn js_ascending(a: &Value, b: &Value) -> i32 {
    match (a, b) {
        // `ascending` ranks a null before any other value.
        (Value::Null, Value::Null) => 0,
        (Value::Null, _) => -1,
        (_, Value::Null) => 1,
        _ if js_less(a, b) => -1,
        _ if js_less(b, a) => 1,
        _ => 0,
    }
}

/// An ordinal scale's `domain` (first-appearance order) sorted the way Vega
/// compiles `sort: {op: "min", field: sort.by, order}`: each category's key is
/// the JS `min` of the sort field over the `rows` it names (nulls skipped, the
/// first value kept unless a later one is less), and a category with no value
/// ranks below every other, first ascending and last descending.
pub fn min_ranked_domain(
    domain: Vec<String>,
    rows: &[&serde_json::Map<String, Value>],
    category_of: impl Fn(&serde_json::Map<String, Value>) -> String,
    sort: &ChartSort,
) -> Result<Vec<String>, String> {
    let named: Vec<(String, &serde_json::Map<String, Value>)> = rows.iter().map(|row| (category_of(row), *row)).collect();
    min_ranked(domain, &named, sort)
}

/// [`min_ranked_domain`] over categories of any kind, each row named by its category.
pub fn min_ranked<T: Clone + PartialEq>(
    domain: Vec<T>,
    rows: &[(T, &serde_json::Map<String, Value>)],
    sort: &ChartSort,
) -> Result<Vec<T>, String> {
    let keyed: Vec<(T, Value)> = domain
        .into_iter()
        .map(|category| {
            let key = rows
                .iter()
                .filter(|(of, _)| *of == category)
                .filter_map(|(_, row)| row.get(&sort.by).filter(|v| !v.is_null()))
                .fold(None::<&Value>, |min, v| min.filter(|m| !js_less(v, m)).or(Some(v)));
            (category, key.cloned().unwrap_or(Value::Null))
        })
        .collect();
    js_rank(&keyed, sort.order)
}

/// `items` ordered by their `key` the way Vega sorts a domain by an
/// aggregate: `Array.prototype.sort` with `ascending` (a null key first) or
/// its reverse. A key column of one type is a total order, so any stable
/// sort agrees; a mix of numbers and strings makes the comparator
/// non-transitive and the order is whatever V8's insertion sort produces.
pub fn js_rank<T: Clone>(items: &[(T, Value)], order: SortDir) -> Result<Vec<T>, String> {
    let sign = if order == SortDir::Desc { -1 } else { 1 };
    let cmp = |a: &(T, Value), b: &(T, Value)| sign * js_ascending(&a.1, &b.1);
    let numeric = items.iter().all(|(_, k)| matches!(k, Value::Null | Value::Number(_) | Value::Bool(_)));
    let textual = items.iter().all(|(_, k)| k.is_null() || k.is_string());
    let mut ranked: Vec<usize> = (0..items.len()).collect();
    if numeric || textual {
        ranked.sort_by(|&a, &b| cmp(&items[a], &items[b]).cmp(&0));
    } else {
        d3rs::js_sort::js_sort(&mut ranked, |a, b| f64::from(cmp(&items[a], &items[b])))?;
    }
    Ok(ranked.into_iter().map(|i| items[i].0.clone()).collect())
}

/// The order Vega's ordinal-scale `sort: true` produces for a domain of JSON
/// scalars: JavaScript `Array.prototype.sort` with `ascending`. A column that
/// mixes numbers and strings makes the comparator non-transitive, so the result
/// is whatever V8's insertion sort gives ([`js_rank`]).
pub fn vega_ascending_sort(values: Vec<Value>) -> Result<Vec<Value>, String> {
    let items: Vec<(Value, Value)> = values.into_iter().map(|v| (v.clone(), v)).collect();
    js_rank(&items, SortDir::Asc)
}

#[cfg(test)]
mod vega_ascending_tests {
    use super::*;
    use serde_json::json;

    fn sorted(v: Value) -> Vec<String> {
        let values = v.as_array().unwrap().clone();
        vega_ascending_sort(values).unwrap().iter().map(|x| x.to_string().trim_matches('"').to_string()).collect()
    }

    #[test]
    fn a_mixed_domain_sorts_as_v8_runs_it() {
        assert_eq!(sorted(json!([3, "b", 1, "a"])), ["3", "b", "1", "a"]);
        assert_eq!(sorted(json!([10, 2, "a", "B"])), ["2", "10", "B", "a"]);
        assert_eq!(sorted(json!(["d", "c", 2, 1, "a"])), ["c", "d", "1", "2", "a"]);
    }

    #[test]
    fn a_pure_domain_sorts_ascending() {
        assert_eq!(sorted(json!(["b", "a", "C"])), ["C", "a", "b"]);
    }
}

#[cfg(test)]
mod min_ranked_domain_tests {
    use super::*;
    use serde_json::json;

    fn rows(cells: &[(&str, Value)]) -> Vec<serde_json::Map<String, Value>> {
        cells
            .iter()
            .map(|(cat, by)| json!({"cat": cat, "by": by}).as_object().unwrap().clone())
            .collect()
    }

    fn ranked(cells: &[(&str, Value)], order: SortDir) -> Vec<String> {
        let rows = rows(cells);
        let refs: Vec<_> = rows.iter().collect();
        let domain = ["a", "b", "c", "d"].map(String::from).to_vec();
        let sort = ChartSort { by: "by".into(), order };
        min_ranked_domain(domain, &refs, |row| row_str(row, "cat"), &sort).unwrap()
    }

    /// JS `<` compares two strings by code unit, so a text sort key ranks
    /// lexicographically and its `min` is the first in that order.
    #[test]
    fn a_text_sort_key_ranks_by_its_lexicographic_min() {
        let cells = [("a", json!("z")), ("a", json!("m")), ("b", json!("b")), ("c", json!("a")), ("d", json!("B"))];
        assert_eq!(ranked(&cells, SortDir::Asc), ["d", "c", "b", "a"]);
        assert_eq!(ranked(&cells, SortDir::Desc), ["a", "b", "c", "d"]);
    }

    /// A category with no sort value ranks below every other: first ascending,
    /// last descending, ties keeping first-appearance order.
    #[test]
    fn a_category_with_no_value_leads_ascending_and_trails_descending() {
        let cells = [("a", json!(2)), ("b", Value::Null), ("c", json!(1)), ("c", json!(1)), ("d", json!(2))];
        assert_eq!(ranked(&cells, SortDir::Asc), ["b", "c", "a", "d"]);
        assert_eq!(ranked(&cells, SortDir::Desc), ["a", "d", "c", "b"]);
    }

    /// Numbers and bools coerce to numbers, a number against a non-numeric
    /// string compares false both ways, so the first value stays the `min`.
    #[test]
    fn a_value_js_cannot_order_against_the_min_leaves_it_in_place() {
        assert!(js_less(&json!(1), &json!("10")));
        assert!(js_less(&json!(false), &json!(true)));
        assert!(!js_less(&json!(1), &json!("x")) && !js_less(&json!("x"), &json!(1)));
        let cells = [("a", json!(5)), ("a", json!("x")), ("b", json!(7))];
        assert_eq!(ranked(&cells, SortDir::Asc), ["c", "d", "a", "b"]);
    }
}

#[cfg(test)]
mod row_str_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_rank_by_their_position_on_the_drawn_axis_and_an_off_axis_x_raises() {
        let rows = |xs: &[Value]| -> Vec<serde_json::Map<String, Value>> {
            xs.iter().enumerate().map(|(i, x)| json!({"x": x, "s": "a", "y": 10 * (i + 1)}).as_object().unwrap().clone()).collect()
        };
        let domain = ["Before".to_string(), "After".to_string()];
        let ranked = x_ranked_rows(&rows(&[json!("After"), json!("Before"), Value::Null]), "x", &domain).unwrap();
        assert_eq!(ranked.iter().map(|r| r["x"].clone()).collect::<Vec<_>>(), vec![json!(1), json!(0), Value::Null]);
        // "Before" > "After" as strings, but "After" is last on the axis.
        let last = last_nonnull_value_per_series(&ranked, "x", "y", "s").unwrap();
        assert_eq!(last["a"], 10.0, "the row on \"After\"");
        let err = x_ranked_rows(&rows(&[json!("During")]), "x", &domain).unwrap_err();
        assert!(err.contains("\"During\"") && err.contains("not on the drawn x axis"), "{err}");
    }

    #[test]
    fn row_str_renders_a_bool_json_native_not_pythons_str() {
        let row = json!({"active": true, "inactive": false}).as_object().unwrap().clone();
        assert_eq!(row_str(&row, "active"), "true");
        assert_eq!(row_str(&row, "inactive"), "false");
    }
}

/// A cell's Python equality class: `1`, `1.0` and `True` are one key, an
/// integral double equals the int it names, and `None` is its own key. A list
/// or object cell (unhashable in Python) keys by its JSON text.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum PyKey {
    None,
    Int(i128),
    Float(u64),
    Str(String),
}

pub fn py_scalar_key(cell: &Value) -> PyKey {
    match cell {
        Value::Null => PyKey::None,
        Value::Bool(b) => PyKey::Int(i128::from(*b)),
        Value::String(s) => PyKey::Str(s.clone()),
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().expect("an f64 number");
            // Every JSON int fits in i128, so an integral double past it
            // equals no int.
            if x.fract() == 0.0 && x.abs() < 2f64.powi(127) {
                PyKey::Int(x as i128)
            } else {
                PyKey::Float(x.to_bits())
            }
        }
        Value::Number(n) => PyKey::Int(n.as_i64().map_or_else(|| i128::from(n.as_u64().expect("a u64")), i128::from)),
        Value::Array(_) | Value::Object(_) => PyKey::Str(cell.to_string()),
    }
}

#[cfg(test)]
mod distinct_values_tests {
    use super::*;
    use serde_json::json;

    fn rows(values: Vec<Value>) -> Vec<serde_json::Map<String, Value>> {
        values.into_iter().map(|v| json!({"x": v}).as_object().unwrap().clone()).collect()
    }

    /// `1`, `1.0` and `True` are one Python key; `"1"`, `None` and `""` are three more.
    #[test]
    fn distinct_values_follow_pythons_equality() {
        let cells = rows(vec![json!(1), json!(1.0), json!(true), json!("1"), json!(null), json!("")]);
        assert_eq!(distinct_values(&cells, "x"), 4);
    }
}

#[cfg(test)]
mod cell_tests {
    use super::*;

    #[test]
    fn the_seam_decodes_decimal_and_non_finite_cells_and_keeps_their_text() {
        let mut rows = vec![serde_json::json!({
            "d": {"decimal": "2.50"},
            "n": {"non_finite": "nan", "text": "NaN"},
            "f": 1.5,
            "spark": [1, {"non_finite": "inf", "text": "inf"}, {"decimal": "3"}],
        })
        .as_object()
        .unwrap()
        .clone()];
        let text = decode_cells(&mut rows, &ColumnTypes::default()).unwrap().text;
        assert_eq!(
            Value::Object(rows[0].clone()),
            serde_json::json!({"d": 2.5, "n": null, "f": 1.5, "spark": [1, null, 3.0]})
        );
        assert_eq!(text[0]["d"], CellTags::Own(CellTag { text: "2.50".into(), non_finite: None }));
        assert_eq!(text[0].len(), 3);
        let nan = text[0]["n"].own().unwrap();
        assert!(nan.non_finite.unwrap().is_nan() && nan.text == "NaN");
        assert_eq!(text[0]["spark"].at(&[CellStep::Item(2)]), Some(&CellTag { text: "3".into(), non_finite: None }));
        assert_eq!(text[0]["spark"].at(&[CellStep::Item(1)]).map(|tag| tag.text.as_str()), Some("inf"));
        assert_eq!(rows[0]["d"], serde_json::json!(2.5));
        let mut bad = vec![serde_json::json!({"d": {"decimal": "not a number"}}).as_object().unwrap().clone()];
        assert!(decode_cells(&mut bad, &ColumnTypes::default()).is_err());
        let mut unknown = vec![serde_json::json!({"n": {"non_finite": "huge"}}).as_object().unwrap().clone()];
        assert!(decode_cells(&mut unknown, &ColumnTypes::default()).is_err());
    }

    #[test]
    fn an_int_past_64_bits_reads_as_its_float_and_keeps_its_digits_even_in_json() {
        let schema = ColumnTypes::default().with("n", ColumnType::Integer).with("doc", ColumnType::Json);
        let mut rows = vec![serde_json::json!({"n": {"int": "100000000000000000000"}, "doc": {"a": {"int": "-10000000000000000000"}, "b": {"int": "5"}}}).as_object().unwrap().clone()];
        let text = decode_cells(&mut rows, &schema).unwrap().text;
        assert_eq!(rows[0]["n"], serde_json::json!(1e20));
        assert_eq!(text[0]["n"], CellTags::Own(CellTag { text: "100000000000000000000".into(), non_finite: None }));
        assert_eq!(text[0]["doc"].at(&[CellStep::Field("a".into())]).map(|tag| tag.text.as_str()), Some("-10000000000000000000"));
        assert_eq!(rows[0]["doc"]["b"], serde_json::json!({"int": "5"}), "an int the wire reads exactly is never tagged: the object is the user's");
        let named = ColumnTypes::default().with("s", ColumnType::Struct(vec![("int".to_string(), ColumnType::String)]));
        let mut rows = vec![serde_json::json!({"s": {"int": "100000000000000000000"}}).as_object().unwrap().clone()];
        decode_cells(&mut rows, &named).unwrap();
        assert_eq!(rows[0]["s"], serde_json::json!({"int": "100000000000000000000"}), "a struct whose field is named `int` is the user's");
    }

    #[test]
    fn a_json_cell_keeps_a_decimal_shaped_object_and_reads_a_non_finite_float_as_null() {
        let schema = ColumnTypes::default().with("doc", ColumnType::Json).with("amount", ColumnType::Decimal).with("top", ColumnType::Json);
        let mut rows = vec![serde_json::json!({
            "doc": {"decimal": "1.5", "nested": {"non_finite": "nan", "text": "nan"}},
            "amount": {"decimal": "2.50"},
            "top": {"non_finite": "inf", "text": "inf"},
        })
        .as_object()
        .unwrap()
        .clone()];
        let decoded = decode_cells(&mut rows, &schema).unwrap();
        assert_eq!(rows[0]["doc"], serde_json::json!({"decimal": "1.5", "nested": null}));
        assert_eq!(rows[0]["top"], Value::Null);
        assert_eq!(rows[0]["amount"], serde_json::json!(2.5));
        assert_eq!(decoded.text[0].keys().collect::<Vec<_>>(), ["amount", "doc", "top"]);
        assert_eq!(decoded.text[0]["doc"].at(&[CellStep::Field("nested".into())]).map(|tag| tag.text.as_str()), Some("nan"));
        let mut plain = vec![serde_json::json!({"doc": {"decimal": "1.5", "n": [1, null]}}).as_object().unwrap().clone()];
        let decoded = decode_cells(&mut plain, &schema).unwrap();
        assert!(decoded.text[0].is_empty());
    }

    #[test]
    fn a_nested_marker_is_read_only_where_the_schema_lets_one_stand() {
        let struct_of_text = ColumnType::List(Box::new(ColumnType::Struct(vec![("non_finite".to_string(), ColumnType::String)])));
        let schema = ColumnTypes::default().with("floats", ColumnType::List(Box::new(ColumnType::Float))).with("texts", struct_of_text);
        let mut rows = vec![serde_json::json!({"floats": [1.0, {"non_finite": "inf"}], "texts": [{"non_finite": "nan"}]}).as_object().unwrap().clone()];
        let decoded = decode_cells(&mut rows, &schema).unwrap();
        assert_eq!(rows[0]["floats"], serde_json::json!([1.0, null]));
        assert_eq!(rows[0]["texts"], serde_json::json!([{"non_finite": "nan"}]), "a string field is the user's");
        assert_eq!(decoded.text[0].keys().collect::<Vec<_>>(), ["floats"]);
    }
}

/// `coerce_numeric_cell` (`core/utils.py`): a number, or a string Python's `float()` reads, as a finite
/// `f64`; a bool, a non-numeric string, a non-finite value or a null is no number.
pub fn coerce_numeric_cell(cell: Option<&Value>) -> Option<f64> {
    let value = match cell? {
        Value::Number(n) => n.as_f64()?,
        Value::String(text) => d3rs::py_str::py_float(text)?,
        _ => return None,
    };
    value.is_finite().then_some(value)
}
#[cfg(test)]
mod last_y_order_tests {
    use super::*;

    /// `last_y_ascending_order`'s "last x" compares raw values like Python's
    /// `max`: a quantitative x of 1/9/12 ends at 12, not at the lexical "9", so
    /// the series sort by their value at 12.
    #[test]
    fn support_table_per_series_orders_a_quantitative_x_by_the_numeric_last_value() {
        let row = |x: f64, series: &str, y: f64| {
            serde_json::json!({"week": x, "series": series, "signups": y}).as_object().unwrap().clone()
        };
        let rows = vec![
            row(1.0, "A", 100.0), row(9.0, "A", 60.0), row(12.0, "A", 160.0),
            row(1.0, "B", 40.0), row(9.0, "B", 150.0), row(12.0, "B", 130.0),
        ];
        let distinct = vec!["A".to_string(), "B".to_string()];
        assert_eq!(last_y_ascending_order(&rows, "week", "signups", "series", &distinct).unwrap(), ["B", "A"]);
        // A null x is skipped, not a switch to a text max; a mix of numbers and text refuses.
        let mut with_null = rows.clone();
        with_null.push(serde_json::json!({"week": null, "series": "A", "signups": 1.0}).as_object().unwrap().clone());
        assert_eq!(last_y_ascending_order(&with_null, "week", "signups", "series", &distinct).unwrap(), ["B", "A"]);
        // 12 and 12.0 are the same last x.
        let mut mixed_repr = rows.clone();
        mixed_repr.push(serde_json::json!({"week": 12, "series": "B", "signups": 500.0}).as_object().unwrap().clone());
        assert_eq!(last_y_ascending_order(&mixed_repr, "week", "signups", "series", &distinct).unwrap(), ["A", "B"]);
        let mut mixed = rows;
        mixed.push(serde_json::json!({"week": "next", "series": "A", "signups": 1.0}).as_object().unwrap().clone());
        assert!(last_y_ascending_order(&mixed, "week", "signups", "series", &distinct).unwrap_err().contains("no order"));
    }
}
