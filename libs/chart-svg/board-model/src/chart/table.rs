//! A flat table, or a pivot cross-tab.

use super::SharedChartFields;
use crate::facet::Channel;
use crate::style::table::TableChartStyle;
use model_core::{Cx, FromNode, Leaf, Merge, Node, ReadScalar, TypeExpr};
use model_derive::Model;

crate::style::axis::non_empty_list!(
    /// The columns a spanner covers: at least one.
    SpannerColumns,
    String
);

/// One spanner: a label drawn over a run of adjacent columns.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct TableSpanner {
    /// Group label for the listed columns.
    pub label: String,
    /// Query columns the spanner covers. Must be adjacent in the query's column order and unique; a column may sit in at most one spanner.
    pub columns: SpannerColumns,
}

/// Table chart.
#[derive(Debug, Clone, PartialEq, Model)]
#[allow(clippy::duplicated_attributes)]
#[model(
    constraint(forbids(
        rows,
        columns,
        values,
        when(set(spanners)),
        nonempty(rows, columns, values),
        message = "'spanners' cannot be combined with the pivot channels rows/columns/values: a pivot already draws its own spanners from its column dimensions."
    )),
    constraint(forbids(
        rows,
        columns,
        values,
        when(set(row_level)),
        nonempty(rows, columns, values),
        message = "'row_level' cannot be combined with the pivot channels rows/columns/values: a pivot nests its own row dimensions."
    )),
    constraint(unique(
        rows,
        columns,
        values,
        message = "Field {dup!r} appears on {pair}. A field may appear on at most one of rows/columns/values."
    )),
    constraint(unique(
        "spanners[*].columns",
        message = "Column {dup!r} is in {pair}; a column may sit in at most one spanner."
    ))
)]
pub struct TableChart {
    #[flatten]
    pub shared: SharedChartFields,
    /// Appearance overrides for this chart alone.
    #[model(filled, nullable, role = patch)]
    pub style: TableChartStyle,
    /// Fields whose distinct values form the row dimension of a pivot cross-tab. Each string is a column name from the query result. Omit for flat (non-pivot) tables.
    #[model(absent = "a flat table")]
    pub rows: Option<Vec<Channel>>,
    /// Fields whose distinct values become column headers in a pivot cross-tab. Multiple fields create a nested multi-dimension pivot (outer → inner). Omit for flat tables.
    #[model(absent = "a flat table")]
    pub columns: Option<Vec<Channel>>,
    /// Measure fields that fill pivot cells. Each string is a column name from the query result. When omitted, all query columns not claimed by rows or columns are used.
    #[model(absent = "every column not claimed by rows or columns")]
    pub values: Option<Vec<Channel>>,
    /// Query column whose value marks each row's role: `total`, `summary`, or anything else for a plain body row. The column is never drawn. Totals and summaries pin to the bottom, stay out of row numbers and the page count, and take `style.row.roles`.
    #[model(absent = "every row is a body row")]
    pub row_role: Option<String>,
    /// Query column holding each row's indent level: a non-negative integer, 0 for a top-level row; the first row is 0 and each row is at most one deeper than the row before. The first column's text shifts one `style.row.level.indent` step per level, a level-0 row's in `style.row.level.top_weight`, and the column is never drawn. Not combinable with the pivot rows/columns/values channels.
    #[model(absent = "no row is indented")]
    pub row_level: Option<String>,
    /// Labels drawn in an extra header row above runs of adjacent columns of a flat table. Not combinable with the pivot rows/columns/values channels.
    #[model(absent = "no spanners")]
    pub spanners: Option<Vec<TableSpanner>>,
}
