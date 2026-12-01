//! The result-column type law shared by every stage that reads a column's type off its cells.

use crate::{diag, Diagnostic};

/// `_literal_type`'s error for a column with no non-null cell to type: `ERR-RESULT-COLUMN-TYPE`. `within` is
/// the path below the column the cells were read at (`field.sub `), empty for the column itself.
pub fn holds_no_value(column: &str, within: &str) -> Diagnostic {
    diag::err_result_column_type(column, format!("{within}holds no non-null value to type"))
}
