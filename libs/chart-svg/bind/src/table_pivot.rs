//! A table's pivot reshape and its header spans: the long-form rows `rows`, `columns` and `values` name become
//! wide rows (one leaf column per column-dimension tuple and measure) with the group-header levels above them, and
//! authored `spanners` become one level of spans over the drawn columns. The reshape yields plain rows and
//! declared types, which the table binds as it binds any query's.

use crate::bound::RowRole;
use crate::rows::{py_scalar_key, tag_at, PyKey};
use crate::table::resolve_row_roles;
use crate::table_dates;
use column_types::{CellRow, CellTag, ColumnType, ColumnTypes};
use d3rs::native::NULL_DISPLAY;
use diagnostic::{codes, diag, Diagnostic};
use pyrepr::{py_repr, py_str};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Not valid in a SQL alias: the only producer of a key carrying it is the leaf-key construction here.
pub const PIVOT_LEAF_SEP: &str = "\u{1e}";

/// One column-dimension group-header span: `(label, first_leaf_idx, n_leaves)`,
/// `first_leaf_idx` 0-indexed into the leaf portion of the final column list.
pub type PivotLevel = (String, usize, usize);

/// One authored spanner: a label over a run of adjacent columns.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Spanner {
    pub label: String,
    pub columns: Vec<String>,
}

/// A pivot reshape's wide rows.
pub struct PivotResult {
    pub rows: Vec<serde_json::Map<String, Value>>,
    /// Final visible column order: row-dim fields, then leaf columns.
    pub col_order: Vec<String>,
    pub n_row_dims: usize,
    /// Group-header rows drawn above the leaf header row. Empty for the single-dim single-measure shape (no group
    /// row needed).
    pub levels: Vec<Vec<PivotLevel>>,
    /// The single measure name, when this pivot has exactly one `values` entry: a measure-keyed `style.columns`
    /// entry fans out to every leaf that has no leaf-keyed entry of its own (`None` for the multi-measure shape,
    /// which already keys leaves by measure name directly).
    pub single_measure: Option<String>,
    /// The effective measures: the authored `values`, else the inferred ones.
    pub values: Vec<String>,
    /// The declared type of each column of `rows`: a row dimension keeps its source's, a leaf holds its measure's cells.
    pub types: ColumnTypes,
    /// What each leaf column is, in `col_order`'s leaf order.
    pub leaves: Vec<LeafKind>,
    /// The column-dimension values of each column tuple as headers print them, in tuple order.
    pub col_labels: Vec<Vec<String>>,
    /// Per row of `rows`, the index in the query rows of the one that filled each leaf column.
    pub leaf_sources: Vec<std::collections::HashMap<String, usize>>,
}

/// How a column dimension's value prints as a header: `Some(text)`, or `None` to keep the value verbatim.
pub type Relabel<'a> = dyn Fn(&str, &str) -> Result<Option<String>, Diagnostic> + 'a;

/// A pivot's column tuples and group-header levels with their dimension values as headers print them.
pub struct Labeled {
    pub tuples: Vec<Vec<String>>,
    pub levels: Vec<Vec<PivotLevel>>,
}

impl PivotResult {
    /// The column tuples' labels and the group-header levels with each column dimension's values printed as a flat column of
    /// that dimension would (`label_column_dimensions`): `label(dimension, text)` is the text a value prints as, `None` to
    /// keep it verbatim. `columns` are the pivot's column dimensions, outermost first, as `col_labels` holds them.
    pub fn labeled(&self, columns: &[String], label: &Relabel<'_>) -> Result<Labeled, Diagnostic> {
        let mut tuples = self.col_labels.clone();
        for (dim, name) in columns.iter().enumerate() {
            for tuple in &mut tuples {
                if let Some(text) = label(name, &tuple[dim])? {
                    tuple[dim] = text;
                }
            }
        }
        let per_tuple = self.values.len().max(1);
        let mut levels = self.levels.clone();
        for (dim, level) in levels.iter_mut().enumerate() {
            for (text, first_leaf, _) in level.iter_mut() {
                text.clone_from(&tuples[*first_leaf / per_tuple][dim]);
            }
        }
        Ok(Labeled { tuples, levels })
    }
}

/// What a pivot leaf column holds: its measure, and whether it is a total column.
pub struct LeafKind {
    pub measure: String,
    /// Some column-dimension value is NULL: a GROUPING SETS total column.
    pub total: bool,
}

/// A moment as `Moment::instant` orders it.
type Instant = (u32, u32, u32, u32, u32, u32, u32);

/// How one pivot dimension's values order: chronological, ascending, or not at all (first-seen).
enum DimOrder {
    Instant(std::collections::HashMap<String, Instant>),
    Number(std::collections::HashMap<String, f64>),
}

/// The leaf
/// columns one source row fills — one per measure when there are several,
/// else the bare column tuple.
pub fn pivot_leaf_keys<S: AsRef<str>>(col_tuple: &[String], values: &[S]) -> Vec<String> {
    let tuple = col_tuple.join(PIVOT_LEAF_SEP);
    if values.len() > 1 {
        values
            .iter()
            .map(|m| format!("{tuple}{PIVOT_LEAF_SEP}{}", m.as_ref()))
            .collect()
    } else {
        vec![tuple]
    }
}

/// Group-header descriptor rows above the leaf header row.
pub fn build_pivot_levels(
    col_tuples: &[Vec<String>],
    n_col_dims: usize,
    n_measures: usize,
) -> Vec<Vec<PivotLevel>> {
    let n_col_tuples = col_tuples.len();
    let leaves_per_tuple = if n_measures > 1 { n_measures } else { 1 };
    let n_group_dim_levels = if n_measures > 1 {
        n_col_dims
    } else {
        n_col_dims - 1
    };

    (0..n_group_dim_levels)
        .map(|dim_idx| {
            let mut level: Vec<PivotLevel> = Vec::new();
            let mut i = 0;
            while i < n_col_tuples {
                let label = col_tuples[i][dim_idx].clone();
                let mut j = i;
                while j < n_col_tuples && col_tuples[j][dim_idx] == label {
                    j += 1;
                }
                level.push((label, i * leaves_per_tuple, (j - i) * leaves_per_tuple));
                i = j;
            }
            level
        })
        .collect()
}

/// The authored spanners as `(label, first_idx, n)`
/// over the visible columns. A spanner whose columns are all hidden is
/// dropped; an unknown or non-adjacent one is an error.
pub fn authored_spanner_level(
    chart_id: &str,
    spanners: &[Spanner],
    queried: &[&str],
    visible: &[&str],
) -> Result<Vec<PivotLevel>, Diagnostic> {
    for spanner in spanners {
        let unknown: Vec<&String> = spanner
            .columns
            .iter()
            .filter(|c| !queried.contains(&c.as_str()))
            .collect();
        if !unknown.is_empty() {
            return Err(Diagnostic::new(
                &codes::ERR_TABLE_SPANNER_UNKNOWN_COLUMN,
                [
                    ("chart_id", json!(chart_id)),
                    ("label", json!(spanner.label)),
                    ("unknown", json!(unknown)),
                    ("columns", json!(queried)),
                ],
            ));
        }
    }
    let mut level = Vec::new();
    for spanner in spanners {
        let mut idxs: Vec<usize> = spanner
            .columns
            .iter()
            .filter_map(|c| visible.iter().position(|v| v == c))
            .collect();
        idxs.sort_unstable();
        let (Some(first), Some(last)) = (idxs.first(), idxs.last()) else {
            continue;
        };
        if last - first + 1 != idxs.len() {
            return Err(Diagnostic::new(
                &codes::ERR_TABLE_SPANNER_NOT_ADJACENT,
                [
                    ("chart_id", json!(chart_id)),
                    ("label", json!(spanner.label)),
                    ("spanner_columns", json!(spanner.columns)),
                    ("visible_columns", json!(visible)),
                ],
            ));
        }
        level.push((spanner.label.clone(), *first, idxs.len()));
    }
    Ok(level)
}

/// A typo'd `columns`/`values`/`rows`
/// field or an empty measure set, raised before any reshape. With `values` omitted the measures are
/// `infer_pivot_measure_names`'s: every field `rows`, `columns` and the role
/// column leave unclaimed. Reshaping with them is refused by the caller.
pub fn validate_pivot_fields(
    data: &[serde_json::Map<String, Value>],
    rows: &[String],
    columns: &[String],
    values: Option<&[String]>,
    row_role: Option<&str>,
) -> Result<(Vec<String>, Vec<String>), Diagnostic> {
    let first = data.first().ok_or_else(|| diag::err_internal("a pivot needs rows to reshape"))?;
    if values.is_none() && rows.is_empty() {
        return Err(Diagnostic::new(
            &codes::ERR_TABLE_PIVOT_DIMENSIONS_AMBIGUOUS,
            [],
        ));
    }
    let observed: BTreeSet<&String> = first.keys().collect();
    let not_found = |field_path: &str, field: &str| {
        Diagnostic::new(
            &codes::ERR_TABLE_PIVOT_FIELD_NOT_FOUND,
            [
                ("channel", json!(field_path)),
                ("field", json!(field)),
                ("observed", json!(observed)),
            ],
        )
    };
    if let Some(field) = columns.iter().find(|c| !first.contains_key(*c)) {
        return Err(not_found("pivot.column", field));
    }
    // `infer_pivot_measure_names`: explicit, else every query column that
    // `rows`, `columns` and the role marker do not claim.
    let claimed =
        |k: &String| rows.contains(k) || columns.contains(k) || Some(k.as_str()) == row_role;
    let effective_values: Vec<String> = match values {
        Some(v) => v.to_vec(),
        None => first.keys().filter(|k| !claimed(k)).cloned().collect(),
    };
    if let Some(field) = effective_values.iter().find(|v| !first.contains_key(*v)) {
        return Err(not_found("pivot.value", field));
    }
    if effective_values.is_empty() {
        return Err(Diagnostic::new(
            &codes::ERR_TABLE_PIVOT_NO_MEASURES,
            [("observed", json!(observed))],
        ));
    }
    let effective_rows: Vec<String> = if rows.is_empty() {
        first
            .keys()
            .filter(|k| {
                !columns.contains(k)
                    && !effective_values.contains(k)
                    && Some(k.as_str()) != row_role
            })
            .cloned()
            .collect()
    } else {
        if let Some(field) = rows.iter().find(|r| !first.contains_key(*r)) {
            return Err(not_found("pivot.row", field));
        }
        rows.to_vec()
    };
    Ok((effective_rows, effective_values))
}

/// A pivot dimension whose every non-null value is a declared date or
/// timestamp sorts chronologically, one whose every non-null value is a
/// number sorts ascending, any other keeps query order (the author's lever for
/// business-ordered categories and a trailing "Total"). Nulls sort last in a
/// sorted dimension; an unsorted dimension beside a sorted one is keyed by
/// first appearance so outer groups stay contiguous.
pub fn order_col_tuples(
    col_tuples: Vec<Vec<String>>,
    columns: &[String],
    types: &ColumnTypes,
    data: &[serde_json::Map<String, Value>],
    tags: &[CellRow],
) -> Result<Vec<Vec<String>>, Diagnostic> {
    let instant_of = |v: &Value, declared: &ColumnType| -> Option<Instant> {
        let Value::String(s) = v else { return None };
        if *declared != ColumnType::String {
            return Some(table_dates::parse_temporal(s, declared).ok()??.instant());
        }
        // A string column keeps today's shape rules: ISO text, then a labeled bucket.
        if let Ok(Some(moment)) = table_dates::parse_iso(s) {
            return Some(moment.instant());
        }
        let (y, m, d) = crate::temporal::parse_bucket_string(s)?;
        Some((u32::try_from(y).ok()?, m, d, 0, 0, 0, 0))
    };
    let dim_orders = columns
        .iter()
        .map(|col| {
            let declared = types.get(col)?;
            let mut non_null: Vec<(String, Value)> = Vec::new();
            for (i, row) in data.iter().enumerate() {
                let tag = tag_at(tags, i, col);
                let value = dim_value(row.get(col).unwrap_or(&Value::Null), tag);
                let text = dim_str(&value, tag);
                if !value.is_null() && !non_null.iter().any(|(t, _)| *t == text) {
                    non_null.push((text, value));
                }
            }
            if non_null.is_empty() {
                return Ok(None);
            }
            let instants: Vec<_> = non_null
                .iter()
                .filter_map(|(t, v)| instant_of(v, declared).map(|i| (t.clone(), i)))
                .collect();
            if instants.len() == non_null.len() {
                return Ok(Some(DimOrder::Instant(instants.into_iter().collect())));
            }
            let numbers: Vec<_> = non_null
                .iter()
                .filter_map(|(t, v)| match v {
                    Value::Number(n) => n.as_f64().filter(|f| !f.is_nan()).map(|f| (t.clone(), f)),
                    _ => None,
                })
                .collect();
            Ok((numbers.len() == non_null.len())
                .then(|| DimOrder::Number(numbers.into_iter().collect())))
        })
        .collect::<Result<Vec<Option<DimOrder>>, Diagnostic>>()?;
    if dim_orders.iter().all(Option::is_none) {
        return Ok(col_tuples);
    }
    let first_seen: Vec<std::collections::HashMap<String, usize>> = (0..columns.len())
        .map(|dim| {
            let mut seen = std::collections::HashMap::new();
            for tuple in &col_tuples {
                let next = seen.len();
                seen.entry(tuple[dim].clone()).or_insert(next);
            }
            seen
        })
        .collect();
    let compare = |a: &Vec<String>, b: &Vec<String>| -> std::cmp::Ordering {
        for (dim, order) in dim_orders.iter().enumerate() {
            let (x, y) = (a[dim].as_str(), b[dim].as_str());
            let ordering = match order {
                Some(DimOrder::Instant(keys)) => match (keys.get(x), keys.get(y)) {
                    (Some(p), Some(q)) => p.cmp(q),
                    (p, q) => p.is_none().cmp(&q.is_none()),
                },
                Some(DimOrder::Number(keys)) => match (keys.get(x), keys.get(y)) {
                    (Some(p), Some(q)) => p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal),
                    (p, q) => p.is_none().cmp(&q.is_none()),
                },
                None => first_seen[dim][x].cmp(&first_seen[dim][y]),
            };
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
        }
        std::cmp::Ordering::Equal
    };
    let mut ordered = col_tuples;
    ordered.sort_by(compare);
    Ok(ordered)
}

/// A pivot dimension value's label: the wire's `str()` text for a tagged cell (a
/// Decimal prints `2.50`, not `2.5`), the null display for NULL, else Python's
/// `str()` of the cell.
pub fn dim_str(cell: &Value, tag: Option<&CellTag>) -> String {
    match (tag, cell) {
        (Some(tag), _) => tag.text.clone(),
        (None, Value::Null) => NULL_DISPLAY.to_string(),
        (None, cell) => py_str(cell),
    }
}

/// A pivot dimension value as a key and a sort input: a tagged non-finite value
/// is its text, which leaves the dimension unsortable; anything else is the cell.
pub fn dim_value(cell: &Value, tag: Option<&CellTag>) -> Value {
    match tag {
        Some(tag) if tag.non_finite.is_some() => Value::String(tag.text.clone()),
        _ => cell.clone(),
    }
}

/// A list or object cell is unhashable: the engine's row-key lookup raises
/// `TypeError`, so it is refused by name.
pub fn py_key(column: &str, cell: &Value) -> Result<PyKey, Diagnostic> {
    if matches!(cell, Value::Array(_) | Value::Object(_)) {
        return Err(diag::err_table_shape_invalid(format!("pivot row dimension '{column}' holds a list or object cell, which cannot key a pivoted row")));
    }
    Ok(py_scalar_key(cell))
}

/// Reshape long-form rows into a wide pivot matrix.
/// `pivot_table_data`: leaf columns in each dimension's canonical order
/// (`order_col_tuples`).
pub fn pivot_table_data(
    data: &[serde_json::Map<String, Value>],
    types: &ColumnTypes,
    tags: &[CellRow],
    row_dims: &[String],
    columns: &[String],
    values: &[String],
    row_role: Option<&str>,
) -> Result<PivotResult, Diagnostic> {
    if data.is_empty() {
        return Err(diag::err_internal("a pivot has no rows to reshape"));
    }
    let role_of = |row: &serde_json::Map<String, Value>| -> &'static str {
        match resolve_row_roles(std::slice::from_ref(row), row_role)[0] {
            RowRole::Value => "value",
            RowRole::Summary => "summary",
            RowRole::Total => "total",
        }
    };
    let row_repr = |entry: &serde_json::Map<String, Value>| {
        row_dims
            .iter()
            .map(|k| format!("{k}={}", py_repr(entry.get(k).unwrap_or(&Value::Null))))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let n_measures = values.len();

    // A NULL label is the null display, so a literal string of that text in the
    // same pivot dimension would merge into the NULL column: refuse it.
    for c in columns {
        let (mut has_null, mut has_literal) = (false, false);
        for row in data {
            match row.get(c) {
                None | Some(Value::Null) => has_null = true,
                Some(Value::String(s)) if s == NULL_DISPLAY => has_literal = true,
                _ => {}
            }
        }
        if has_null && has_literal {
            return Err(Diagnostic::refused(format!("table: pivot column '{c}' holds both NULL and the text '{NULL_DISPLAY}', which would share one header")));
        }
    }

    // Distinct col-tuples in first-seen order, then canonically ordered.
    let mut col_tuples: Vec<Vec<String>> = Vec::new();
    let mut seen: std::collections::HashSet<Vec<String>> = std::collections::HashSet::new();
    let mut total_tuples: std::collections::HashSet<Vec<String>> = std::collections::HashSet::new();
    for (i, row) in data.iter().enumerate() {
        let tuple: Vec<String> = columns
            .iter()
            .map(|c| dim_str(row.get(c).unwrap_or(&Value::Null), tag_at(tags, i, c)))
            .collect();
        if columns.iter().any(|c| row.get(c).is_none_or(Value::is_null)) {
            total_tuples.insert(tuple.clone());
        }
        if seen.insert(tuple.clone()) {
            col_tuples.push(tuple);
        }
    }

    let col_tuples = order_col_tuples(col_tuples, columns, types, data, tags)?;
    let leaf_cols: Vec<String> = col_tuples
        .iter()
        .flat_map(|ct| pivot_leaf_keys(ct, values))
        .collect();

    let mut row_order: Vec<Vec<PyKey>> = Vec::new();
    let mut row_map: std::collections::HashMap<Vec<PyKey>, serde_json::Map<String, Value>> =
        std::collections::HashMap::new();
    let mut filled: std::collections::HashMap<Vec<PyKey>, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    let mut sources: std::collections::HashMap<Vec<PyKey>, std::collections::HashMap<String, usize>> =
        std::collections::HashMap::new();
    for (i, row) in data.iter().enumerate() {
        let row_key = row_dims
            .iter()
            .map(|k| {
                py_key(
                    k,
                    &dim_value(row.get(k).unwrap_or(&Value::Null), tag_at(tags, i, k)),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !row_map.contains_key(&row_key) {
            let mut m = serde_json::Map::new();
            for k in row_dims {
                m.insert(
                    k.clone(),
                    dim_value(row.get(k).unwrap_or(&Value::Null), tag_at(tags, i, k)),
                );
            }
            if let Some(role) = row_role {
                m.insert(
                    role.to_string(),
                    row.get(role).cloned().unwrap_or(Value::Null),
                );
            }
            for leaf in &leaf_cols {
                m.insert(leaf.clone(), Value::Null);
            }
            row_order.push(row_key.clone());
            row_map.insert(row_key.clone(), m);
        } else if row_role.is_some() {
            let stored_role = role_of(&row_map[&row_key]);
            let this_role = role_of(row);
            if this_role != stored_role {
                return Err(Diagnostic::new(
                    &codes::ERR_TABLE_PIVOT_ROW_ROLE_CONFLICT,
                    [
                        ("row", json!(row_repr(&row_map[&row_key]))),
                        ("stored_role", json!(stored_role)),
                        ("this_role", json!(this_role)),
                    ],
                ));
            }
        }
        let col_tuple: Vec<String> = columns
            .iter()
            .map(|c| dim_str(row.get(c).unwrap_or(&Value::Null), tag_at(tags, i, c)))
            .collect();
        let entry = row_map.get_mut(&row_key).expect("row_key just inserted");
        let row_sources = sources.entry(row_key.clone()).or_default();
        let row_filled = filled.entry(row_key).or_default();
        // A single measure fills one leaf per row; `zip` pairs it with `values[0]`.
        for (leaf, m) in pivot_leaf_keys(&col_tuple, values).into_iter().zip(values) {
            if !row_filled.insert(leaf.clone()) {
                let tuple_repr = match col_tuple.as_slice() {
                    [one] => format!("({},)", py_repr(&json!(one))),
                    many => format!(
                        "({})",
                        many.iter()
                            .map(|c| py_repr(&json!(c)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                };
                return Err(Diagnostic::new(
                    &codes::ERR_TABLE_PIVOT_DUPLICATE_CELL,
                    [
                        ("row", json!(row_repr(entry))),
                        ("pivot_column", json!(tuple_repr)),
                        ("measure", json!(m)),
                    ],
                ));
            }
            row_sources.insert(leaf.clone(), i);
            entry.insert(leaf, row.get(m).cloned().unwrap_or(Value::Null));
        }
    }
    let leaf_sources = row_order.iter().map(|key| sources.remove(key).expect("row key was inserted above")).collect();
    let wide_rows: Vec<_> = row_order
        .into_iter()
        .map(|k| row_map.remove(&k).expect("row key was inserted above"))
        .collect();

    let single_dim = columns.len() == 1;
    let levels = if single_dim && n_measures == 1 {
        Vec::new()
    } else {
        build_pivot_levels(&col_tuples, columns.len(), n_measures)
    };

    let mut pivoted_types = ColumnTypes::default();
    for dim in row_dims.iter().chain(row_role.map(|role| role.to_string()).as_ref()) {
        pivoted_types = pivoted_types.with(dim, types.get(dim)?.clone());
    }
    for col_tuple in &col_tuples {
        for (leaf, measure) in pivot_leaf_keys(col_tuple, values).into_iter().zip(values) {
            pivoted_types = pivoted_types.with(leaf, types.get(measure)?.clone());
        }
    }
    let leaves = col_tuples
        .iter()
        .flat_map(|col_tuple| {
            values.iter().map(|measure| LeafKind {
                measure: measure.clone(),
                total: total_tuples.contains(col_tuple),
            })
        })
        .collect();
    let mut col_order = row_dims.to_vec();
    col_order.extend(leaf_cols);

    Ok(PivotResult {
        types: pivoted_types,
        rows: wide_rows,
        n_row_dims: row_dims.len(),
        col_order,
        levels,
        single_measure: if n_measures == 1 {
            Some(values[0].clone())
        } else {
            None
        },
        values: values.to_vec(),
        leaves,
        col_labels: col_tuples,
        leaf_sources,
    })
}


/// The pivot channels a table authors, as column names.
pub struct PivotFields<'a> {
    pub rows: &'a [String],
    pub columns: &'a [String],
    pub values: Option<&'a [String]>,
}

/// Reshapes the query's long rows into the wide ones a pivot table lays out; `None` for a flat table. An empty result
/// has nothing to reshape: the header shows the resolved columns, as a flat table does.
pub fn pivot_for(
    fields: &PivotFields<'_>,
    row_role: Option<&str>,
    chart_link: bool,
    query_rows: &[serde_json::Map<String, Value>],
    types: &ColumnTypes,
    cell_text: &[CellRow],
) -> Result<Option<PivotResult>, Diagnostic> {
    if fields.columns.is_empty() || query_rows.is_empty() {
        return Ok(None);
    }
    let (row_dims, values) = validate_pivot_fields(query_rows, fields.rows, fields.columns, fields.values, row_role)?;
    // The row-detail template names BASE columns; a pivot reshapes the rows into leaf columns, so no row could resolve it.
    if chart_link {
        return Err(diag::err_table_shape_invalid("a pivot table takes no chart-root link, since its rows no longer carry the columns the link names"));
    }
    pivot_table_data(query_rows, types, cell_text, &row_dims, fields.columns, &values, row_role).map(Some)
}

/// The codes of the errors the engine raises on a table's pivot or spanners, each reported on its own chart.
pub fn is_pivot_error(code: &str) -> bool {
    [
        codes::ERR_TABLE_PIVOT_DIMENSIONS_AMBIGUOUS.id,
        codes::ERR_TABLE_PIVOT_FIELD_NOT_FOUND.id,
        codes::ERR_TABLE_PIVOT_NO_MEASURES.id,
        codes::ERR_TABLE_PIVOT_ROW_ROLE_CONFLICT.id,
        codes::ERR_TABLE_PIVOT_DUPLICATE_CELL.id,
        codes::ERR_TABLE_SPANNER_UNKNOWN_COLUMN.id,
        codes::ERR_TABLE_SPANNER_NOT_ADJACENT.id,
    ]
    .contains(&code)
}
