//! A column's authored `type:` (`style.columns.<col>.type`), read off the resolved payload. The cast is
//! `::bind::table_column_type`, the one law the engine's table draws through too.

use ::bind::formats::ResolvedFormat;
use ::bind::table_column_type::{format_kind, spec_kind};
use board_model::style::table::TableColumnType;
use column_types::{CellRow, ColumnTypes};
use diagnostic::Diagnostic;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::bind::board_alias;
use crate::common::is_text_format;

type Row = Map<String, Value>;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub(super) enum CellType {
    Text,
    Number,
    Date,
    Datetime,
}

impl CellType {
    fn model(self) -> TableColumnType {
        match self {
            Self::Text => TableColumnType::Text,
            Self::Number => TableColumnType::Number,
            Self::Date => TableColumnType::Date,
            Self::Datetime => TableColumnType::Datetime,
        }
    }
}

/// Whether `format` writes the kind of value a column of `column_type` holds. An inherited
/// format of another kind says nothing about a typed column, so it does not apply.
pub(super) fn format_fits(column_type: Option<CellType>, format: &ResolvedFormat) -> Result<bool, String> {
    let Some(column_type) = column_type else {
        return Ok(true);
    };
    let spec = board_alias(&format.spec)?.unwrap_or_else(|| format.spec.clone());
    let kind = if is_text_format(&spec) { ::bind::table_column_type::SpecKind::Text } else { spec_kind(&spec) };
    Ok(kind == format_kind(column_type.model()))
}

/// `rows` and `types` with every typed column of `resolved` cast, or `None` when none is typed.
pub(super) fn lower(
    resolved: &Value,
    rows: &[Row],
    types: &ColumnTypes,
    cell_text: &[CellRow],
) -> Result<Option<(Vec<Row>, ColumnTypes)>, Diagnostic> {
    let Some(columns) = resolved.get("columns").and_then(Value::as_object) else {
        return Ok(None);
    };
    let mut typed = Vec::new();
    for (name, column) in columns {
        let Some(declared) = column.get("type").filter(|t| !t.is_null()) else {
            continue;
        };
        let column_type = CellType::deserialize(declared)
            .map_err(|e| Diagnostic::refused(format!("table: column '{name}' type: {e}")))?;
        typed.push((name.as_str(), column_type.model()));
    }
    ::bind::table_column_type::lower(&typed, rows, types, cell_text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use column_types::ColumnType;

    #[test]
    fn text_prints_a_decimal_as_the_source_spelled_it() {
        let resolved = json!({"columns": {"v": {"type": "text"}}});
        let rows: Vec<Row> = serde_json::from_value(json!([{"v": 2.5}, {"v": 7.5}])).unwrap();
        let tags: Vec<CellRow> = vec![
            CellRow::from([("v".to_string(), column_types::CellTag { text: "2.50".into(), non_finite: None })]),
            CellRow::new(),
        ];
        let types = ColumnTypes::default().with("v", ColumnType::Decimal);
        let (lowered, _) = lower(&resolved, &rows, &types, &tags).unwrap().unwrap();
        assert_eq!(lowered[0]["v"], json!("2.50"));
        assert_eq!(lowered[1]["v"], json!("7.5"));
    }

    #[test]
    fn a_type_on_a_column_the_query_does_not_return_refuses_by_name() {
        let resolved = json!({"columns": {"ghost": {"type": "number"}}});
        let rows: Vec<Row> = serde_json::from_value(json!([{"v": 1}])).unwrap();
        let types = ColumnTypes::default().with("v", ColumnType::Integer);
        let err = lower(&resolved, &rows, &types, &[]).unwrap_err().to_string();
        assert!(err.contains("'ghost'") && err.contains("pivoted"), "{err}");
    }
}
