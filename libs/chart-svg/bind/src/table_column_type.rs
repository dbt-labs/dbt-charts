//! A column's authored `type:` (`style.columns.<col>.type`): `text`, `number`, `date` or `datetime`, whatever the query declares
//! (`chart-renderer`'s `column_type` was this file's source; it imports it back). It is presentation only: the column's cells are
//! rewritten once, before any lane is chosen, so the lanes read a typed column as they read a query that declared it.
//!
//! A non-blank cell that does not cast is `ERR-TABLE-CELL-CAST`, never printed as written. A declared boolean, json, list or
//! struct column takes no type.

use board_model::style::table::TableColumnType;
use column_types::{CellRow, ColumnType, ColumnTypes};
use diagnostic::{diag, py_str, Diagnostic};
use serde_json::{Map, Number, Value};

use crate::rows::coerce_numeric_cell;
use crate::table_dates::parse_iso;
use crate::time_zone::all_aware;

type Row = Map<String, Value>;

/// The kind of value a `format:` spec writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpecKind {
    Text,
    Number,
    Time,
}

/// What a spec writes, the board's alias for a name already resolved: a text name (`email`, `url`), a time spec, else a number's.
pub fn spec_kind(spec: &str) -> SpecKind {
    if d3rs::format_spec::TEXT_NAMES.contains(&spec) {
        SpecKind::Text
    } else if d3rs::format::predefined_time_spec(spec).is_some() || d3rs::format_spec::is_time_format(spec) {
        SpecKind::Time
    } else {
        SpecKind::Number
    }
}

/// The kind of format a column of `column_type` takes.
pub fn format_kind(column_type: TableColumnType) -> SpecKind {
    match column_type {
        TableColumnType::Text => SpecKind::Text,
        TableColumnType::Number => SpecKind::Number,
        TableColumnType::Date | TableColumnType::Datetime => SpecKind::Time,
    }
}

fn expected(column_type: TableColumnType) -> &'static str {
    match column_type {
        TableColumnType::Text => "text",
        TableColumnType::Number => "a number",
        TableColumnType::Date => "an ISO date (YYYY-MM-DD)",
        TableColumnType::Datetime => "an ISO date or timestamp",
    }
}

/// `rows` and `types` with every column of `typed` cast, or `None` when none is typed.
pub fn lower(typed: &[(&str, TableColumnType)], rows: &[Row], types: &ColumnTypes, cell_text: &[CellRow]) -> Result<Option<(Vec<Row>, ColumnTypes)>, Diagnostic> {
    if typed.is_empty() {
        return Ok(None);
    }
    for (name, column_type) in typed {
        if !types.0.contains_key(*name) && !rows.is_empty() {
            return Err(diag::err_table_shape_invalid(format!(
                "column '{name}' sets `type: {}`, but the query returns no such column; a pivoted column takes no type, so type the measure it fans out from",
                column_type.as_str()
            )));
        }
    }
    let mut rows = rows.to_vec();
    let mut types = types.clone();
    for (name, column_type) in typed {
        let Ok(declared) = types.get(name).cloned() else {
            continue;
        };
        if matches!(declared, ColumnType::Boolean | ColumnType::Json | ColumnType::List(_) | ColumnType::Struct(_)) {
            return Err(Diagnostic::refused(format!("table: column '{name}' is declared {declared}, which takes no `type: {}`", column_type.as_str())));
        }
        let cast = cast_column(&mut rows, cell_text, name, *column_type, declared)?;
        types = types.with(*name, cast);
    }
    Ok(Some((rows, types)))
}

/// Cast column `name` of `rows` in place; the kind its cells are now.
fn cast_column(rows: &mut [Row], cell_text: &[CellRow], name: &str, column_type: TableColumnType, declared: ColumnType) -> Result<ColumnType, Diagnostic> {
    if column_type == TableColumnType::Number && declared.is_number() {
        return Ok(declared);
    }
    let mut all_whole = true;
    let mut stamps: Vec<String> = Vec::new();
    for (at, row) in rows.iter_mut().enumerate() {
        let Some(cell) = row.get_mut(name) else { continue };
        let blank = match cell {
            Value::Null => true,
            Value::String(text) => text.trim().is_empty(),
            _ => false,
        };
        if blank {
            *cell = Value::Null;
            continue;
        }
        let original = cell.clone();
        let fail = || diag::err_table_cell_cast(name, column_type.as_str(), original.clone(), expected(column_type));
        match column_type {
            TableColumnType::Text => {
                // A tagged cell (a decimal) prints the spelling the source wrote.
                let tag = cell_text.get(at).and_then(|tags| tags.get(name));
                if let Some(tag) = tag {
                    *cell = Value::String(tag.text.clone());
                } else if !cell.is_string() {
                    *cell = Value::String(py_str(cell));
                }
            }
            TableColumnType::Number => {
                let number = coerce_numeric_cell(Some(cell)).ok_or_else(fail)?;
                all_whole &= number.fract() == 0.0 && number.abs() < 9e15;
                if cell.is_string() {
                    *cell = if number.fract() == 0.0 && number.abs() < 9e15 {
                        Value::from(number as i64)
                    } else {
                        Number::from_f64(number).map(Value::Number).ok_or_else(fail)?
                    };
                }
            }
            TableColumnType::Date | TableColumnType::Datetime => {
                let Value::String(text) = &*cell else {
                    return Err(fail());
                };
                let text = text.trim();
                // A date column keeps every spelling a string column's date lane read (`03/15/2024`, `Mar 15`, `Q1 2024`) as
                // written; an ISO-shaped day must be a real one (`2024-13-40` is refused).
                let iso_day = text.len() == 10 && text.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
                let reads = match column_type {
                    TableColumnType::Datetime => matches!(parse_iso(text), Ok(Some(_))),
                    _ if iso_day => matches!(parse_iso(text), Ok(Some(_))),
                    _ => column_types::is_date_like(text),
                };
                if !reads {
                    return Err(fail());
                }
                stamps.push(text.to_string());
                *cell = Value::String(text.to_string());
            }
        }
    }
    Ok(match column_type {
        TableColumnType::Text => ColumnType::String,
        TableColumnType::Number if all_whole => ColumnType::Integer,
        TableColumnType::Number => ColumnType::Float,
        TableColumnType::Date => ColumnType::Date,
        TableColumnType::Datetime if all_aware(stamps.iter().map(String::as_str)) => ColumnType::DatetimeTz,
        TableColumnType::Datetime => ColumnType::Datetime,
    })
}
