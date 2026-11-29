//! Which table cells paint in the numeral face (`chart-renderer/src/families/table/bind.rs` held these before the engine
//! shared them): a number, any cell of a column that authors a `format` and a date's text. A boolean cell is the one
//! exception a format makes, and a column's null dash follows its format.

use column_types::ColumnType;
use serde_json::Value;

/// A number, or any cell of a column with an authored `format:` (a null or blank one included).
pub fn is_numeric_cell(has_format: bool, raw: Option<&Value>) -> bool {
    match raw {
        Some(Value::Bool(_)) => false,
        Some(Value::Number(_)) => true,
        _ => has_format,
    }
}

/// A non-blank cell of a declared `date` column: the text the date lane right-aligns and paints in the tabular face. Any other
/// declared kind holds no date text: a `string` column's cell is text, however date-shaped.
pub fn is_date_text(kind: &ColumnType, raw: Option<&Value>) -> bool {
    match (kind, raw) {
        (ColumnType::Date, Some(Value::String(s))) => !s.trim().is_empty(),
        _ => false,
    }
}

/// The cells painted in the tabular numeral stack.
pub fn wants_tabular_font(has_format: bool, kind: &ColumnType, raw: Option<&Value>) -> bool {
    is_numeric_cell(has_format, raw) || is_date_text(kind, raw)
}

/// `ColMeta.is_date` (invariant #11): a non-numeric column of date text is a date lane when it is right-aligned or mixes in a
/// cell the numeral lane would take (an authored format makes every cell one).
pub fn is_date_lane(is_numeric: bool, has_date_like: bool, right_aligned: bool, has_lane_cell: bool) -> bool {
    !is_numeric && has_date_like && (right_aligned || has_lane_cell)
}
