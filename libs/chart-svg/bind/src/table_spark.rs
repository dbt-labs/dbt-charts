//! A table column's `spark:`: what each cell's miniature chart reads of its value, with the colors and scales resolved
//! (`chart-renderer/src/families/table/layout.rs`, `render_spark_cell` and `check_spark_column_type`; the `bar` auto-max
//! and midline scan of `table/bind.rs`). The marks' geometry is layout's.

use board_model::style::table::{SparkSpec, SparkStyle, SparkType, SparkValuePosition};
use column_types::ColumnType;
use diagnostic::{diag, Diagnostic};
use model_core::Tri;
use serde_json::{Map, Value};

use crate::bound::{Spark, SparkMark, ValueLane};
use crate::rows::coerce_numeric_cell;

/// `spark:` as a block: a bare type is a block of defaults.
struct Config {
    kind: SparkType,
    color: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    last_visible: bool,
    min_max_visible: bool,
    fill_opacity: Option<f64>,
    max: Option<f64>,
    thresholds: Vec<(String, String)>,
    background: Option<String>,
    border_radius: Option<f64>,
    negative_color: bool,
    value_lane: Option<ValueLane>,
}

fn config(spec: &SparkSpec, theme: &SparkStyle) -> Config {
    match spec {
        SparkSpec::Type(kind) => Config { kind: *kind, color: None, width: None, height: None, last_visible: false, min_max_visible: false, fill_opacity: None, max: None, thresholds: Vec::new(), background: None, border_radius: None, negative_color: false, value_lane: None },
        SparkSpec::Block(block) => Config {
            kind: block.r#type.unwrap_or(SparkType::Line),
            color: set(&block.color).map(|color| color.as_str().to_string()),
            width: set(&block.width).copied().map(f64::from),
            height: set(&block.height).copied().map(f64::from),
            last_visible: set(&block.last_visible) == Some(&true),
            min_max_visible: set(&block.min_max_visible) == Some(&true),
            fill_opacity: set(&block.fill_opacity).map(|fraction| fraction.get()),
            max: set(&block.max).copied(),
            thresholds: block.thresholds.iter().filter_map(|(at, color)| color.as_ref().map(|color| (at.clone(), color.clone()))).collect(),
            background: set(&block.background).cloned(),
            border_radius: set(&block.border_radius).copied(),
            negative_color: block.negative_color == Some(true),
            // `SparkConfig::value_lane`: a visible `spark.value`, its own side and gap over the theme's.
            value_lane: set(&block.value).filter(|value| value.visible == Some(true)).map(|value| ValueLane { right: set(&value.position).copied().unwrap_or(theme.value.position) == SparkValuePosition::Right, gap: set(&value.gap).copied().unwrap_or(theme.value.gap) }),
        },
    }
}

/// What a block authors: an unset or null key authors nothing.
fn set<T>(slot: &Tri<T>) -> Option<&T> {
    match slot {
        Tri::Value(value) => Some(value),
        Tri::Unset | Tri::Null => None,
    }
}

/// `signed_fraction`: `value` against `max`, symmetrical about zero when `signed`; the fraction in `[0, 1]` and whether
/// the value landed below zero.
pub fn signed_fraction(value: f64, max: f64, signed: bool) -> (f64, bool) {
    if !signed {
        let clamped = value.max(0.0).min(max);
        return (if max > 0.0 { clamped / max } else { 0.0 }, false);
    }
    let clamped = value.max(-max).min(max);
    (if max > 0.0 { clamped.abs() / max } else { 0.0 }, clamped < 0.0)
}

/// `SparkConfig.thresholds` as the threshold color walk walks it: ascending by numeric key. The keys validate as
/// pydantic's `dict[int | float, str]` reads a string, which is Python's `float()` of it (surrounding space, an `_`
/// between digits, `inf`); two keys that read as one number collapse to the first's place and the last's color.
fn parse_thresholds(thresholds: &[(String, String)]) -> Result<Vec<(f64, String)>, Diagnostic> {
    let mut parsed: Vec<(f64, String)> = Vec::with_capacity(thresholds.len());
    for (key, color) in thresholds {
        let at = d3rs::py_str::py_float(key).ok_or_else(|| diag::err_internal(format!("the spark threshold key {key:?} reads as no number")))?;
        match parsed.iter_mut().find(|(seen, _)| *seen == at) {
            Some(entry) => entry.1 = color.clone(),
            None => parsed.push((at, color.clone())),
        }
    }
    parsed.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(parsed)
}

/// `check_spark_column_type`: a `columns`, `line` or `area` spark needs a column declared as an array of numbers (a
/// `line` or `area` also reads a lone number as a one-point series).
fn check_column_type(column: &str, spark: SparkType, declared: &ColumnType) -> Result<(), Diagnostic> {
    let number = |kind: &ColumnType| matches!(kind, ColumnType::Integer | ColumnType::Float | ColumnType::Decimal | ColumnType::Json);
    let holds = match declared {
        ColumnType::Json => true,
        ColumnType::List(element) => number(element),
        lone => matches!(spark, SparkType::Line | SparkType::Area) && number(lone),
    };
    if !matches!(spark, SparkType::Columns | SparkType::Line | SparkType::Area) || holds {
        return Ok(());
    }
    Err(diag::err_table_spark_column_type(spark.as_str(), column, declared.to_string()))
}

/// The marks of column `name`, one per row. A cell the mark cannot draw is the engine's renderer error (`render_spark_cell`),
/// raised here with its message. `negative` is the theme's negative tone.
///
/// Returns the column's marks and, by row, the error the engine raises as it paints that cell: `check_spark_column_type`
/// on a cell with something to draw, else the mark's own. A `thresholds` key that reads as no number is the `Err`: compile rejects it.
pub fn bind_spark(name: &str, spec: &SparkSpec, declared: &ColumnType, rows: &[Map<String, Value>], theme: &SparkStyle, (negative, seed): (&str, &str)) -> Result<(Spark, Vec<Option<Diagnostic>>), Diagnostic> {
    let config = config(spec, theme);
    let cells: Vec<Option<&Value>> = rows.iter().map(|row| row.get(name).filter(|cell| !cell.is_null())).collect();
    let type_error = check_column_type(name, config.kind, declared).err();
    // A spark color the theme leaves unset is the first single-series ink.
    let line_color = || -> String { config.color.clone().or_else(|| theme.color.as_ref().map(|color| color.as_str().to_string())).unwrap_or_else(|| seed.to_string()) };
    let bar_theme = || theme.bar.color.as_ref().map_or_else(|| seed.to_string(), |color| color.as_str().to_string());
    let marks = match config.kind {
        SparkType::Bar | SparkType::BarNormalize | SparkType::Column => {
            let values: Vec<Option<f64>> = cells.iter().map(|cell| coerce_numeric_cell(*cell)).collect();
            let normalize = config.kind == SparkType::BarNormalize;
            let narrow = config.kind == SparkType::Column;
            // `bind_table`'s scan: the column's detail values pick its midline, and a `bar` without a `max` its scale.
            let detail: Vec<f64> = values.iter().flatten().copied().collect();
            let signed = !normalize && detail.iter().any(|value| *value < 0.0);
            let column_max = (config.kind == SparkType::Bar && config.max.is_none()).then(|| detail.iter().map(|value| value.abs()).reduce(f64::max)).flatten();
            let max = config.max.or(column_max).unwrap_or(theme.bar.default_max);
            let radius = config.border_radius.unwrap_or(theme.bar.border.radius);
            let background = config.background.clone().unwrap_or_else(|| theme.bar.background.as_str().to_string());
            // An authored `color` outranks the buckets; a malformed key only fails a column that has a bar to color.
            let thresholds = if config.color.is_none() && !detail.is_empty() { parse_thresholds(&config.thresholds)? } else { Vec::new() };
            let default = bar_theme();
            values
                .into_iter()
                .map(|value| {
                    let Some(value) = value else { return Ok(None) };
                    // `signed_fraction`: a negative value of a signed column takes the tone when `negative_color` is on.
                    let is_negative = signed_fraction(value, max, signed).1;
                    let color = match (&config.color, is_negative && config.negative_color) {
                        (_, true) => negative.to_string(),
                        (Some(color), false) => color.clone(),
                        (None, false) => {
                            let reached = value.max(0.0).min(max);
                            thresholds.iter().rfind(|(at, _)| reached >= *at).map_or_else(|| default.clone(), |(_, color)| color.clone())
                        }
                    };
                    Ok(Some(if narrow { SparkMark::Column { value, max, color, radius, signed } } else { SparkMark::Bar { value, max, color, background: background.clone(), radius, normalize, signed } }))
                })
                .collect::<Vec<Result<Option<SparkMark>, Diagnostic>>>()
        }
        SparkType::Columns => cells
            .iter()
            .map(|cell| {
                let Some(cell) = cell else { return Ok(None) };
                let Value::Array(items) = cell else {
                    return Err(diag::err_table_spark_cell_not_numbers(config.kind.as_str(), name, "a value that is not an array"));
                };
                if items.is_empty() {
                    return Ok(Some(SparkMark::Empty));
                }
                let values = items.iter().map(|item| if item.is_null() { Ok(f64::NAN) } else { item.as_f64().ok_or_else(|| diag::err_table_spark_cell_not_numbers(config.kind.as_str(), name, "an element that is not a number")) }).collect::<Result<Vec<_>, _>>()?;
                Ok(Some(SparkMark::Columns { values, color: line_color(), negative: config.negative_color.then(|| negative.to_string()) }))
            })
            .collect::<Vec<Result<Option<SparkMark>, Diagnostic>>>(),
        SparkType::Line | SparkType::Area => cells
            .iter()
            .map(|cell| {
                let Some(cell) = cell else { return Ok(None) };
                // `spark_series`: a list is itself, any other value a one-point series; a missing element is skipped.
                let items = match cell {
                    Value::Array(items) => items.as_slice(),
                    single => std::slice::from_ref(*single),
                };
                let values = items.iter().filter(|item| !item.is_null()).map(|item| item.as_f64().ok_or_else(|| diag::err_table_spark_cell_not_numbers(config.kind.as_str(), name, "an element that is not a number"))).collect::<Result<Vec<_>, _>>()?;
                let color = line_color();
                Ok(Some(match values.as_slice() {
                    [] => SparkMark::Empty,
                    [_] => SparkMark::Single { color },
                    _ if config.kind == SparkType::Area => {
                        let fill_opacity = config.fill_opacity.unwrap_or(theme.area.fill_opacity);
                        SparkMark::Area { values, color, fill_opacity, last_visible: config.last_visible }
                    }
                    _ => SparkMark::Line { values, color, last_visible: config.last_visible, min_max_visible: config.min_max_visible },
                }))
            })
            .collect::<Vec<Result<Option<SparkMark>, Diagnostic>>>(),
    };
    let (mut drawn, mut flaws) = (Vec::with_capacity(marks.len()), Vec::with_capacity(marks.len()));
    for (cell, mark) in cells.iter().zip(marks) {
        let paints = cell.is_some_and(|cell| cell.as_array().is_none_or(|items| !items.is_empty()));
        match (type_error.as_ref().filter(|_| paints), mark) {
            (Some(error), _) => (drawn.push(None), flaws.push(Some(error.clone()))),
            (None, Ok(mark)) => (drawn.push(mark), flaws.push(None)),
            (None, Err(error)) => (drawn.push(None), flaws.push(Some(error))),
        };
    }
    Ok((Spark { width: config.width, height: config.height, column: config.kind == SparkType::Column, bar: matches!(config.kind, SparkType::Bar | SparkType::BarNormalize), value_lane: config.value_lane, marks: drawn }, flaws))
}
