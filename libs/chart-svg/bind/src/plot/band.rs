//! The band order law: the one order bars, heatmap axes, facets, legends and series read.
//! First appearance, unless an authored sort ranks the categories by an aggregate of a column.

use std::collections::{HashMap, HashSet};

use d3rs::py_float::py_float_sum;
use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value};

use crate::bound::{BandDomain, Key};
use crate::rows::{min_ranked, vega_ascending_sort, ChartSort, SortDir};

/// How a category's rows fold to the one value it ranks by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aggregate {
    Sum,
    Min,
}

impl Aggregate {
    /// `Sum` is a stacked total, which exactly one sort means: a stacked bar sorted by its own
    /// measure. A grouped bar and a wide chart's folded columns rank by the column's smallest value.
    pub fn of_bar(sort_by: &str, measure: Option<&str>, stacked: bool) -> Self {
        if stacked && Some(sort_by) == measure { Self::Sum } else { Self::Min }
    }
}

/// An authored `sort`: the column, its direction and how a category's rows fold.
#[derive(Clone, Copy, Debug)]
pub struct Sort<'a> {
    pub by: &'a str,
    pub descending: bool,
    pub aggregate: Aggregate,
}

/// The distinct non-null `categories` (one decoded key per row of `rows`) in their final order;
/// `text` prints each key.
///
/// Without a sort that is first appearance. With one, the categories are ranked by their aggregate,
/// ties keeping first appearance. The minimum is Vega's `op: min` sort (`rows::min_ranked`): a
/// category with no value ranks first ascending and last descending, and a column that mixes
/// numbers and text ranks as V8's sort leaves it. The sum ranks the categories holding a total and
/// the others follow, whichever the direction.
pub fn band_domain(
    rows: &[Map<String, Value>],
    categories: &[Key],
    sort: Option<Sort>,
    text: impl Fn(&Key) -> String,
) -> Result<BandDomain, Diagnostic> {
    if let Some(sort) = sort {
        check_sort_field(rows, sort.by)?;
    }
    let mut first_seen: Vec<Key> = Vec::new();
    let mut seen: HashSet<Key> = HashSet::new();
    for key in categories.iter().filter(|key| **key != Key::Null) {
        if seen.insert(key.clone()) {
            first_seen.push(key.clone());
        }
    }
    let keys = match sort {
        Some(sort) => ranked(rows, categories, sort, first_seen)?,
        None => first_seen,
    };
    let text = keys.iter().map(text).collect();
    Ok(BandDomain::new(keys, text).expect("distinct keys, one text each"))
}

/// An authored `sort:` names a column every row carries: the first row without it is `ERR-SORT-FIELD-NOT-FOUND`.
pub fn check_sort_field(rows: &[Map<String, Value>], by: &str) -> Result<(), Diagnostic> {
    if let Some(row) = rows.iter().find(|row| !row.contains_key(by)) {
        let mut available: Vec<&str> = row.keys().map(String::as_str).collect();
        available.sort();
        return Err(diag::err_sort_field_not_found(by, Value::from(available)));
    }
    Ok(())
}

/// The domain of a point scale Vega orders with no authored sort, which is how a scatter's category axis
/// is drawn: the distinct `categories` of the drawn rows (`None` is a null one) ascending as JavaScript
/// sorts them (`vega_ascending_sort`, a mixed column in V8's order), a null category a band of its own that
/// Vega prints `null` (`scatter.rs::point_scale_domain`, `category_text`). Vega keys its domain by the printed text, so a
/// null and the text `null` share the band of whichever the rows name first.
pub fn ascending_domain(categories: &[Option<&str>]) -> Result<BandDomain, Diagnostic> {
    let mut seen: HashSet<&str> = HashSet::new();
    let values: Vec<Value> = categories
        .iter()
        .copied()
        .filter(|category| seen.insert(category.unwrap_or("null")))
        .map(|category| category.map_or(Value::Null, |text| Value::String(text.to_string())))
        .collect();
    let sorted = vega_ascending_sort(values).expect("distinct text and null values order");
    let (keys, text) = sorted
        .into_iter()
        .map(|value| match value {
            Value::String(text) => (Key::Text(text.clone()), text),
            _ => (Key::Null, "null".to_string()),
        })
        .unzip();
    Ok(BandDomain::new(keys, text).expect("distinct categories, one text each"))
}

/// [`ascending_domain`] under an authored `sort:` (`scatter.rs::point_scale_domain`): the point scale is built over the
/// UNFILTERED rows, `categories` one per row of `rows`, and ranked by `op: min` of the sort column (`rows::min_ranked`), ties
/// keeping first appearance. A category no row draws still owns its band, and a null category ranks with the rest; a null and
/// the text `null` are one category, named by whichever the rows give first, as in [`ascending_domain`].
pub fn sorted_point_domain(rows: &[Map<String, Value>], categories: &[Option<&str>], sort: Sort) -> Result<BandDomain, Diagnostic> {
    check_sort_field(rows, sort.by)?;
    let mut first_seen: Vec<Key> = Vec::new();
    let mut key_of_text: HashMap<&str, Key> = HashMap::new();
    for category in categories {
        key_of_text.entry(category.unwrap_or("null")).or_insert_with(|| {
            let key = category.map_or(Key::Null, |text| Key::Text(text.to_string()));
            first_seen.push(key.clone());
            key
        });
    }
    let named: Vec<(Key, &Map<String, Value>)> = rows.iter().zip(categories).map(|(row, category)| (key_of_text[category.unwrap_or("null")].clone(), row)).collect();
    let order = if sort.descending { SortDir::Desc } else { SortDir::Asc };
    let keys = min_ranked(first_seen, &named, &ChartSort { by: sort.by.to_string(), order }).map_err(diag::err_internal)?;
    let text = keys.iter().map(|key| match key {
        Key::Text(text) => text.clone(),
        _ => "null".to_string(),
    }).collect();
    Ok(BandDomain::new(keys, text).expect("distinct categories, one text each"))
}

fn ranked(
    rows: &[Map<String, Value>],
    categories: &[Key],
    sort: Sort,
    first_seen: Vec<Key>,
) -> Result<Vec<Key>, Diagnostic> {
    let mut values: HashMap<Key, Vec<&Value>> = HashMap::new();
    for (row, category) in rows.iter().zip(categories).filter(|(_, key)| **key != Key::Null) {
        let Some(value) = row.get(sort.by).filter(|cell| !cell.is_null()) else { continue };
        values.entry(category.clone()).or_default().push(value);
    }
    if sort.aggregate == Aggregate::Sum {
        // The sorted column is the measure, which is a number column by the time a chart
        // reaches this law. A total that overflows stays a float and ranks as Python's `<`
        // ranks it: infinity last, NaN neither before nor after anything.
        let totals: HashMap<&Key, f64> = values
            .iter()
            .filter_map(|(category, cells)| {
                let numbers: Vec<f64> = cells.iter().filter_map(|cell| cell.as_f64()).collect();
                (!numbers.is_empty()).then(|| (category, py_float_sum(&numbers)))
            })
            .collect();
        let (mut ranked, unranked): (Vec<Key>, Vec<Key>) = first_seen.into_iter().partition(|k| totals.contains_key(k));
        ranked.sort_by(|a, b| {
            let order = totals[a].partial_cmp(&totals[b]).unwrap_or(std::cmp::Ordering::Equal);
            if sort.descending { order.reverse() } else { order }
        });
        ranked.extend(unranked);
        return Ok(ranked);
    }
    // The minimum's rank is Vega's `op: min` domain sort, one law with the engine's bar, heatmap and scatter.
    let named: Vec<(Key, &Map<String, Value>)> = rows.iter().zip(categories).filter(|(_, key)| **key != Key::Null).map(|(row, key)| (key.clone(), row)).collect();
    let order = if sort.descending { SortDir::Desc } else { SortDir::Asc };
    min_ranked(first_seen, &named, &ChartSort { by: sort.by.to_string(), order }).map_err(diag::err_internal)
}

#[cfg(test)]
mod tests {
    use crate::context::Context;
    use super::*;
    use crate::decode::decode;
    use column_types::{ColumnType, ColumnTypes, Dataset};
    use serde_json::json;
    use std::collections::HashMap;

    fn rows(v: Value) -> Vec<Map<String, Value>> {
        v.as_array().unwrap().iter().map(|r| r.as_object().unwrap().clone()).collect()
    }

    fn keys_of(context: &Context, rows: &[Map<String, Value>], declared: &ColumnType) -> Vec<Key> {
        let schema = ColumnTypes(HashMap::from([("c".to_string(), declared.clone())]));
        let dataset = Dataset { truncation: None, rows: rows.to_vec().into(), schema, cell_text: Vec::new() };
        decode(context, &dataset).unwrap().keys("c").unwrap().to_vec()
    }

    fn domain(context: &Context, rows: &[Map<String, Value>], declared: &ColumnType, sort: Option<Sort>) -> Result<BandDomain, Diagnostic> {
        band_domain(rows, &keys_of(context, rows, declared), sort, |k| format!("{k:?}"))
    }

    fn order(context: &Context, rows: &[Map<String, Value>], sort: Option<Sort>) -> Result<Vec<String>, Diagnostic> {
        domain(context, rows, &ColumnType::String, sort).map(|d| {
            d.keys().iter().map(|k| match k { Key::Text(s) => s.clone(), other => format!("{other:?}") }).collect()
        })
    }

    const MIN_DESC: Sort = Sort { by: "v", descending: true, aggregate: Aggregate::Min };

    #[test]
    fn without_a_sort_the_order_is_first_appearance_and_a_null_category_has_no_band() {
    let context = &Context::default();
        let r = rows(json!([{"c": "b"}, {"c": null}, {"c": "a"}, {"c": "b"}, {}]));
        assert_eq!(order(context, &r, None).unwrap(), ["b", "a"]);
    }

    #[test]
    fn a_sort_ranks_by_the_aggregate_and_ties_keep_appearance() {
    let context = &Context::default();
        let r = rows(json!([
            {"c": "a", "v": 2}, {"c": "x", "v": null}, {"c": "b", "v": 5},
            {"c": "b", "v": 1}, {"c": "d", "v": 2}
        ]));
        // min: b=1, a=2, d=2 (tie keeps a before d); x has no value, which Vega's `ascending`
        // ranks below every value: first ascending, last descending (`rows::min_ranked`).
        assert_eq!(order(context, &r, Some(Sort { descending: false, ..MIN_DESC })).unwrap(), ["x", "b", "a", "d"]);
        assert_eq!(order(context, &r, Some(MIN_DESC)).unwrap(), ["a", "d", "b", "x"]);
        // sum: b=6, a=2, d=2; a category with no total trails.
        let sum = Sort { aggregate: Aggregate::Sum, ..MIN_DESC };
        assert_eq!(order(context, &r, Some(sum)).unwrap(), ["b", "a", "d", "x"]);
    }

    #[test]
    fn a_decimal_column_holds_two_and_two_point_zero_in_two_bands() {
    let context = &Context::default();
        let r = rows(json!([{"c": 2}, {"c": 2.0}, {"c": 3}]));
        assert_eq!(domain(context, &r, &ColumnType::Decimal, None).unwrap().keys().len(), 3);
    }

    #[test]
    fn timestamps_naming_one_instant_in_two_texts_are_two_bands() {
    let context = &Context::default();
        let r = rows(json!([{"c": "2024-03-01T02:00:00Z"}, {"c": "2024-02-29T21:00:00-05:00"}]));
        assert_eq!(domain(context, &r, &ColumnType::DatetimeTz, None).unwrap().keys().len(), 2);
    }

    #[test]
    fn a_column_of_numbers_and_text_ranks_as_v8_sorts_it() {
    let context = &Context::default();
        let r = rows(json!([{"c": "a", "v": 2}, {"c": "b", "v": "z"}]));
        assert_eq!(order(context, &r, Some(MIN_DESC)).unwrap(), ["a", "b"]);
    }

    #[test]
    fn a_stacked_total_ranks_by_the_sum_where_the_minimum_ranks_otherwise() {
    let context = &Context::default();
        // The engine render of this data (bar, color, style.stack: zero, sort by the measure
        // `v` desc) draws a, b, c; without the stack, b, a, c.
        let r = rows(json!([
            {"c": "a", "v": 5}, {"c": "a", "v": 7}, {"c": "b", "v": 9}, {"c": "c", "v": 1}
        ]));
        let sum = Sort { aggregate: Aggregate::Sum, ..MIN_DESC };
        assert_eq!(order(context, &r, Some(sum)).unwrap(), ["a", "b", "c"]);
        assert_eq!(order(context, &r, Some(MIN_DESC)).unwrap(), ["b", "a", "c"]);
        // A total that overflows to infinity ranks as Python ranks inf: above every finite total.
        let huge = rows(json!([{"c": "a", "v": 1e308}, {"c": "a", "v": 1e308}, {"c": "b", "v": 5}]));
        assert_eq!(order(context, &huge, Some(sum)).unwrap(), ["a", "b"]);
    }

    /// Vega keys a point scale's domain by the printed text: a null and the text `null` stand on one band, named by the one the rows
    /// give first, which sorts where its own value does (a null first, the text `null` after `d`).
    #[test]
    fn a_null_and_the_text_null_share_one_point_band() {
        let order = |categories: &[Option<&str>]| ascending_domain(categories).unwrap().keys().to_vec();
        assert_eq!(order(&[Some("a"), None, Some("null"), Some("d")]), [Key::Null, Key::Text("a".into()), Key::Text("d".into())]);
        assert_eq!(order(&[Some("a"), Some("null"), None, Some("d")]), [Key::Text("a".into()), Key::Text("d".into()), Key::Text("null".into())]);
        let rows = rows(json!([{"s": "b"}, {"s": "a"}, {"s": "a"}, {"s": "b"}]));
        let sort = Sort { by: "s", descending: false, aggregate: Aggregate::Min };
        let sorted = sorted_point_domain(&rows, &[None, Some("null"), Some("East"), Some("West")], sort).unwrap();
        assert_eq!(sorted.keys(), [Key::Null, Key::Text("East".into()), Key::Text("West".into())]);
    }

    #[test]
    fn a_sort_column_missing_from_any_row_refuses_but_a_null_is_present() {
    let context = &Context::default();
        let ok = rows(json!([{"c": "a", "v": null}]));
        assert!(order(context, &ok, Some(MIN_DESC)).is_ok());
        let bad = rows(json!([{"c": "a", "v": 1}, {"c": "b", "w": 1}]));
        let err = order(context, &bad, Some(MIN_DESC)).unwrap_err();
        assert_eq!(err.registered().unwrap().id, "ERR-SORT-FIELD-NOT-FOUND");
        assert_eq!(err.message().unwrap(), "sort.by column 'v' not found in the query result. Available columns: c, w.");
    }

    #[test]
    fn the_aggregate_is_a_sum_only_for_a_stacked_bar_sorted_by_its_own_measure() {
        assert_eq!(Aggregate::of_bar("v", Some("v"), true), Aggregate::Sum);
        assert_eq!(Aggregate::of_bar("v", Some("v"), false), Aggregate::Min);
        assert_eq!(Aggregate::of_bar("v", None, true), Aggregate::Min);
    }
}
