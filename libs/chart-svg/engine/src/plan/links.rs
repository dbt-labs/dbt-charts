//! The link planner: which charts offer an automatic link, which tables fetch foreign-key links, and
//! the identity keys a table's row-detail link is built on. Each function ports one of production's,
//! named by its symbol; the SQL spine analysis that finds a query's base table is not here, so the
//! host passes each query's [`Loc`].
//!
//! The schema production reads (`execute/link_schema.py::LinkProbe`) is behind [`LinkSchemaReader`]:
//! the host implements it, the engine reads no warehouse, manifest, env or disk.

use bind::rows::tag_at;
use board_model::board::Board;
use board_model::chart::{Chart, ChartQuery};
use board_model::ids::{ChartId, QueryId};
use column_types::Dataset;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use serde_json::{Map, Value};

/// `link_schema.Loc`: `(source, schema, table)` of the base table a link query reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loc {
    pub source: String,
    pub schema: String,
    pub table: String,
}

/// One row of `columns_of`, as the schema query returns it (`name`, `actual_type`, and whatever else
/// the envelope holds).
pub type ColumnRow = Map<String, Value>;

/// One outbound foreign key in `fetch_fk_edges`' canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FkEdge {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
}

/// `link_schema.LinkSchemaReader`. An error is the schema query's own, and fails the plan.
pub trait LinkSchemaReader {
    /// The sqlglot dialect `source` runs on; `None` when the dbt fallback picks the connection.
    fn dialect_of(&self, source: &str) -> Result<Option<String>, Diagnostic>;
    /// Column rows of the table at `loc`, names mapped by `result_column_name`.
    fn columns_of(&self, loc: &Loc) -> Result<Vec<ColumnRow>, Diagnostic>;
    /// Outbound foreign keys of `source`'s bare table name `table`.
    fn fk_edges_of(&self, source: &str, table: &str) -> Result<Vec<FkEdge>, Diagnostic>;
}

/// One identity-key column of `plan_link_keys`: `encode` is true when its value needs percent-encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkKey {
    pub name: String,
    pub encode: bool,
}

/// A column row that carries both `name` and `actual_type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMeta {
    pub name: String,
    pub actual_type: String,
}

/// What the planner decided for one chart.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartLinks {
    /// `should_synthesize_automatic_link`.
    pub synthesize: bool,
    /// `automatic_link_excludes_x`, whether or not the chart is gated in.
    pub excludes_x: bool,
    /// `should_fetch_table_fk_links`.
    pub fetch_fk: bool,
    /// `plan_link_keys` over the table's base table; empty for any other chart, or a table with no [`Loc`].
    pub keys: Vec<LinkKey>,
    /// The base table's outbound foreign keys, for a table that fetches them and has a [`Loc`].
    pub fk_edges: Vec<FkEdge>,
}

/// The planner's answer: each planned chart by its board key, and the dialect of each source read.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedLinks {
    pub charts: IndexMap<String, ChartLinks>,
    pub dialects: IndexMap<String, Option<String>>,
}

/// `getattr(normalized, "x", None)` and `getattr(normalized, "color", None)`: the families that
/// carry the channel (a custom chart's channels are template slots, which production's normalized
/// model does not expose as `x` or `color`).
fn x_and_color(chart: &Chart) -> (Option<&str>, Option<&str>) {
    match chart {
        Chart::Scatter(c) => (c.cartesian.x.as_ref().map(|x| x.as_str()), c.cartesian.color.as_ref().map(|c| c.as_str())),
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => (c.cartesian.x.as_ref().map(|x| x.as_str()), c.cartesian.color.as_ref().map(|c| c.as_str())),
        Chart::Line(c) => (c.cartesian.x.as_ref().map(|x| x.as_str()), c.cartesian.color.as_ref().map(|c| c.as_str())),
        Chart::Area(c) => (c.cartesian.x.as_ref().map(|x| x.as_str()), c.cartesian.color.as_ref().map(|c| c.as_str())),
        Chart::Heatmap(c) => (c.cartesian.x.as_ref().map(|x| x.as_str()), c.cartesian.color.as_ref().map(|c| c.as_str())),
        Chart::Pie(c) | Chart::Donut(c) => (None, c.radial.color.as_ref().map(|c| c.as_str())),
        Chart::SparkBar(c) => (c.x.as_ref().map(|x| x.as_str()), None),
        Chart::Geoshape(c) | Chart::Map(c) => (None, c.geo.color.as_ref().map(|c| c.as_str())),
        Chart::PointMap(c) | Chart::BubbleMap(c) => (None, c.geo.color.as_ref().map(|c| c.as_str())),
        Chart::Table(_) | Chart::Kpi(_) | Chart::Callout(_) | Chart::Custom(_) => (None, None),
    }
}

/// `isinstance(cell, float)` over the wire (`rows_wire.encode_cells`): a JSON number written with a
/// fraction or exponent, or a non-finite float (tagged with `str(float)`). An int, a bool, a tagged
/// Decimal (finite, or non-finite with its own spelling), text and null are not floats.
fn is_float_cell(data: &Dataset, row: usize, column: &str) -> bool {
    match tag_at(&data.cell_text, row, column) {
        Some(tag) => tag.non_finite.is_some() && matches!(tag.text.as_str(), "nan" | "inf" | "-inf"),
        None => data.rows[row].get(column).and_then(Value::as_number).is_some_and(serde_json::Number::is_f64),
    }
}

/// `_links.automatic_link_excludes_x`: whether x is a measure rather than an automatic-link identity,
/// by the first ten rows all holding a float there.
pub fn automatic_link_excludes_x(chart: &Chart, data: &Dataset) -> bool {
    let Some(x) = x_and_color(chart).0 else { return false };
    !data.rows.is_empty() && (0..data.rows.len().min(10)).all(|row| is_float_cell(data, row, x))
}

/// `_links.should_synthesize_automatic_link`: whether to gather a root-link candidate.
pub fn should_synthesize_automatic_link(chart: &Chart, data: &Dataset, automatic_link_enabled: bool) -> bool {
    let Some(base) = chart.base() else { return false };
    if !automatic_link_enabled || base.query.is_none() || base.link.is_some() {
        return false;
    }
    if matches!(chart, Chart::Table(_)) {
        return true;
    }
    let (x, color) = x_and_color(chart);
    color.is_some_and(|color| !color.is_empty()) || x.is_some_and(|x| !x.is_empty() && !automatic_link_excludes_x(chart, data))
}

/// `_links.should_fetch_table_fk_links`: whether to gather a table's foreign-key link candidates.
pub fn should_fetch_table_fk_links(chart: &Chart, automatic_link_enabled: bool) -> bool {
    automatic_link_enabled && matches!(chart, Chart::Table(table) if table.shared.base.query.is_some())
}

/// `link_keys._extract_base_type`.
fn extract_base_type(db_type: &str) -> String {
    let mut base = db_type.to_uppercase();
    // `re.sub(r"\([^)]*\)", "", ...)`: each `(` to the next `)`; an unclosed `(` stays.
    while let Some(open) = base.find('(') {
        let Some(close) = base[open..].find(')') else { break };
        base.replace_range(open..=open + close, "");
    }
    let mut base = base.trim().to_string();
    for modifier in ["NOT NULL", "NULL", "PRIMARY KEY", "UNIQUE", "DEFAULT", "ARRAY"] {
        base = base.replace(modifier, "").trim().to_string();
    }
    base.split_whitespace().next().unwrap_or("").to_string()
}

/// `link_keys.is_complex_db_type`.
fn is_complex_db_type(db_type: &str) -> bool {
    let upper = db_type.to_uppercase();
    ["ARRAY<", "STRUCT<", "RECORD<", "MAP<"].iter().any(|prefix| upper.starts_with(prefix))
        || matches!(extract_base_type(db_type).as_str(), "ARRAY" | "STRUCT" | "RECORD" | "GEOGRAPHY" | "GEOMETRY" | "BYTES" | "JSON" | "VARIANT" | "OBJECT" | "MAP")
}

/// `link_keys._fixed_point_scale(db_type) == 0`: the first `(p, s)` in the type, or no scale at all.
fn fixed_point_scale_is_zero(db_type: &str) -> bool {
    for (open, _) in db_type.match_indices('(') {
        let rest = db_type[open + 1..].trim_start();
        let precision = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let Some(rest) = rest[precision..].trim_start().strip_prefix(',').filter(|_| precision > 0) else { continue };
        let rest = rest.trim_start();
        let scale = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if scale > 0 && rest[scale..].trim_start().starts_with(')') {
            return rest[..scale].bytes().all(|digit| digit == b'0');
        }
    }
    true
}

fn is_string_type(base: &str) -> bool {
    matches!(base, "VARCHAR" | "CHAR" | "TEXT" | "STRING" | "CLOB" | "NVARCHAR" | "NCHAR" | "NTEXT" | "BPCHAR")
}

/// `link_keys.is_identity_keyable`: whether a value round-trips exactly through a URL equality parameter.
fn is_identity_keyable(db_type: &str) -> bool {
    if is_complex_db_type(db_type) {
        return false;
    }
    let base = extract_base_type(db_type);
    match base.as_str() {
        "NUMBER" | "DECIMAL" | "NUMERIC" => fixed_point_scale_is_zero(db_type),
        "UUID" => true,
        "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TINYINT" | "MEDIUMINT" | "INT2" | "INT4" | "INT8" | "INT16" | "INT32" | "INT64" | "HUGEINT" | "UINTEGER" | "UBIGINT" | "USMALLINT" | "UTINYINT" | "SERIAL" | "BIGSERIAL" | "SMALLSERIAL" => true,
        _ => is_string_type(&base),
    }
}

/// `link_keys.is_string_key`: whether an identity-key value needs URL percent-encoding.
fn is_string_key(db_type: &str) -> bool {
    if is_complex_db_type(db_type) {
        return false;
    }
    let base = extract_base_type(db_type);
    is_string_type(&base) || base == "UUID"
}

/// `link_keys.is_valid_column_identifier`: `^[A-Za-z_][A-Za-z0-9_]*$`, where Python's `$` also
/// accepts one trailing newline.
fn is_valid_column_identifier(name: &str) -> bool {
    let name = name.strip_suffix('\n').unwrap_or(name);
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `link_keys.plan_link_keys`: the minimal row-identity key for an index-to-detail link: the column
/// named `id` if keyable, else every keyable `*_id` column.
pub fn plan_link_keys(rows: &[ColumnMeta]) -> Vec<LinkKey> {
    let candidates: Vec<&ColumnMeta> = rows
        .iter()
        .filter(|row| is_valid_column_identifier(&row.name) && is_identity_keyable(&row.actual_type) && (row.name == "id" || row.name.ends_with("_id")))
        .collect();
    let exact: Vec<&ColumnMeta> = candidates.iter().copied().filter(|row| row.name == "id").collect();
    let chosen = if exact.is_empty() { candidates } else { exact };
    chosen.into_iter().map(|row| LinkKey { name: row.name.clone(), encode: is_string_key(&row.actual_type) }).collect()
}

/// `automatic_link.fetch_column_rows_for_link`, after the `Loc` lookup: the rows that carry both
/// `name` and `actual_type`, which must be text.
pub fn fetch_column_rows_for_link(rows: Vec<ColumnRow>) -> Result<Vec<ColumnMeta>, Diagnostic> {
    let text = |row: &ColumnRow, key: &str| match row.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        other => Err(diag::err_internal(format!("a column row's {key} is not text: {other:?}"))),
    };
    rows.iter()
        .filter(|row| row.contains_key("name") && row.contains_key("actual_type"))
        .map(|row| Ok(ColumnMeta { name: text(row, "name")?, actual_type: text(row, "actual_type")? }))
        .collect()
}

/// Plans the links of every chart of `board` that did not fail: `failed` charts show their error
/// card and read no link. `datasets` holds each executed query's result; a chart that reads a query
/// with none is an error. `locs` is the base table of each query that has one (production's
/// `_loc_for_query`); a table over a query with none plans no keys and no foreign keys.
pub fn plan_links(
    board: &Board,
    datasets: &IndexMap<QueryId, Dataset>,
    failed: &IndexMap<ChartId, Diagnostic>,
    locs: &IndexMap<QueryId, Loc>,
    reader: &dyn LinkSchemaReader,
) -> Result<PlannedLinks, Diagnostic> {
    static NO_ROWS: std::sync::LazyLock<Dataset> = std::sync::LazyLock::new(Dataset::default);
    let enabled = board.links.as_ref().is_some_and(|links| links.auto);
    let mut planned = PlannedLinks { charts: IndexMap::new(), dialects: IndexMap::new() };
    for (key, chart) in &board.body.charts {
        if failed.keys().any(|id| id.as_str() == key) {
            continue;
        }
        let query = match chart.base().and_then(|base| base.query.as_ref()) {
            None => None,
            Some(ChartQuery::Hoisted(id)) => Some(id),
            Some(_) => return Err(diag::err_internal(format!("chart {key}: its query was not hoisted by normalize"))),
        };
        let data = match query {
            None => &*NO_ROWS,
            Some(id) => datasets.get(id).ok_or_else(|| diag::err_engine_needs_data(id.to_string()))?,
        };
        let synthesize = should_synthesize_automatic_link(chart, data, enabled);
        let fetch_fk = should_fetch_table_fk_links(chart, enabled);
        let mut links = ChartLinks { synthesize, excludes_x: automatic_link_excludes_x(chart, data), fetch_fk, keys: Vec::new(), fk_edges: Vec::new() };
        if let (Chart::Table(_), true, Some(loc)) = (chart, synthesize || fetch_fk, query.and_then(|id| locs.get(id))) {
            links.keys = plan_link_keys(&fetch_column_rows_for_link(reader.columns_of(loc)?)?);
            if fetch_fk {
                links.fk_edges = reader.fk_edges_of(&loc.source, &loc.table)?;
            }
            if !planned.dialects.contains_key(&loc.source) {
                planned.dialects.insert(loc.source.clone(), reader.dialect_of(&loc.source)?);
            }
        }
        planned.charts.insert(key.clone(), links);
    }
    Ok(planned)
}
