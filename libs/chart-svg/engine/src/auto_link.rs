//! The links a `links.auto` board gives its charts: which charts take one, which row or mark identity it
//! carries, and its template. The host gathers the warehouse and SQL facts the choice reads (where a
//! query's rows come from, the table's columns and foreign keys, what each base column is called in the
//! output) and hands them over as [`LinkFacts`]; the engine decides. A chart that authors a `link:`
//! takes none of these.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Map, Value};

use bind::column_refs::match_column;
use column_types::Dataset;
use diagnostic::Diagnostic;

/// One relationship the manifest declares: `from_table.from_column` references `to_table.to_column`.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ForeignKey {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
}

/// A base table, as the URL path of its pages names it.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub source: String,
    pub schema: String,
    pub table: String,
}

/// A column of the base table: whether a value of its type round-trips exactly through a URL
/// equality parameter (an integer, an exact decimal, a string or a UUID).
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub name: String,
    pub identity_keyable: bool,
}

/// A table whose query is one row per base row: where it comes from and how its columns come out.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RowGrain {
    pub location: Location,
    pub columns: Vec<Column>,
    /// Each base column the SQL carries to the output, to the name it ends there under.
    pub outputs: IndexMap<String, String>,
    /// Whether a base column the SQL does not list is carried to the output under its own name.
    pub unlisted_kept: bool,
}

/// The single plain table a table's SQL reads, and the foreign keys it declares.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Drill {
    pub location: Location,
    pub foreign_keys: Vec<ForeignKey>,
}

/// The base table a chart's marks are rows of (aggregation allowed), with its columns and foreign keys.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MarkTable {
    pub location: Location,
    pub columns: Vec<String>,
    pub foreign_keys: Vec<ForeignKey>,
}

/// What the host found for one chart on a `links.auto` board. A lookup that failed is `error`, the
/// chart error it raised; only a chart that takes a link reads it.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinkFacts {
    #[serde(default)]
    pub row: Option<RowGrain>,
    #[serde(default)]
    pub drill: Option<Drill>,
    #[serde(default)]
    pub mark: Option<MarkTable>,
    #[serde(default)]
    pub error: Option<Value>,
}

/// What the engine decided for a board's charts.
#[derive(Default)]
pub struct Links {
    pub automatic: IndexMap<String, String>,
    pub fk_columns: IndexMap<String, IndexMap<String, String>>,
    /// A chart whose link could not be settled: its error.
    pub failed: Map<String, Value>,
    /// A chart whose channels name a column ambiguously.
    pub ambiguous: IndexMap<String, Diagnostic>,
}

/// What a chart is to the link pass.
pub struct Chart<'a> {
    pub id: &'a str,
    pub family: &'a str,
    /// Its authored `link:` is none.
    pub unauthored: bool,
    pub rows: Option<&'a Dataset>,
    /// The chart's `x` and `color` as authored.
    pub x: Option<&'a str>,
    pub color: Option<&'a str>,
    /// The channels bound by position, by column count, when the chart names none of its own.
    pub positional: Option<&'a BTreeMap<String, Vec<String>>>,
}

fn columns_of(rows: &Dataset) -> Vec<&str> {
    rows.rows.first().map_or_else(Vec::new, |row| row.keys().map(String::as_str).collect())
}

/// The chart's `x` and `color` bound to the result's columns as the engine binds them: a chart naming
/// none of its channels reads the result's shape, any other names the columns as the result spells them.
fn bound(chart: &Chart, columns: &[&str]) -> Result<(Option<String>, Option<String>), Diagnostic> {
    if let Some(shapes) = chart.positional.filter(|_| chart.x.is_none() && chart.color.is_none() && !columns.is_empty()) {
        let Some(order) = shapes.get(&columns.len().to_string()) else { return Ok((None, None)) };
        let by_channel: BTreeMap<&str, &str> = order.iter().map(String::as_str).zip(columns.iter().copied()).collect();
        return Ok((by_channel.get("x").map(|c| c.to_string()), by_channel.get("color").map(|c| c.to_string())));
    }
    let channel = |reference: Option<&str>| -> Result<Option<String>, Diagnostic> {
        let Some(reference) = reference.filter(|r| !r.is_empty()) else { return Ok(None) };
        Ok(Some(match_column(reference, columns, &format!("chart {:?}", chart.id))?.unwrap_or(reference).to_string()))
    };
    Ok((channel(chart.x)?, channel(chart.color)?))
}

/// Whether a measure rather than a category or time sits on `x`: its column is declared float and its first ten values are all
/// numbers (a decimal or an integer wider than 64 bits reads as a number too, but its column is not float).
fn measure(rows: &Dataset, x: &str) -> bool {
    matches!(rows.schema.get(x), Ok(column_types::ColumnType::Float))
        && !rows.rows.is_empty()
        && rows.rows.iter().take(10).all(|row| matches!(row.get(x), Some(Value::Number(_))))
}

fn identity_keys(columns: &[Column]) -> Vec<&str> {
    let valid = |name: &str| {
        let mut chars = name.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let candidates: Vec<&str> = columns.iter().filter(|c| valid(&c.name) && c.identity_keyable && (c.name == "id" || c.name.ends_with("_id"))).map(|c| c.name.as_str()).collect();
    if candidates.contains(&"id") {
        vec!["id"]
    } else {
        candidates
    }
}

fn path(location: &Location, table: &str) -> String {
    format!("/data/{}/{}/{}", location.source, location.schema, table)
}

/// A table's own-row detail link: its identity key columns, each as the output carries it.
/// Nothing when no key is found, one cannot be traced to the output, or two collapse onto one name.
fn row_detail(row: &RowGrain) -> Option<String> {
    let keys = identity_keys(&row.columns);
    let mut params: IndexMap<String, &str> = IndexMap::new();
    for key in &keys {
        let output = match row.outputs.get(*key) {
            Some(output) => output.as_str(),
            None if row.unlisted_kept => key,
            None => return None,
        };
        params.insert(output.to_string(), key);
    }
    if keys.is_empty() || params.len() != keys.len() {
        return None;
    }
    let query = params.iter().map(|(channel, column)| format!("{column}={{{{ {channel} | urlencode }}}}")).collect::<Vec<_>>().join("&");
    Some(format!("{}/detail/?{query}", path(&row.location, &row.location.table)))
}

/// A mark's link: its dimension channels (`x`, `color`) as the table's columns. One dimension that is a
/// foreign key links to the entity it references; otherwise the table's page filtered by every dimension.
fn mark_link(mark: &MarkTable, dimensions: Vec<(&'static str, String)>) -> Option<String> {
    let dimensions: Vec<(&str, &str)> = dimensions.iter().filter(|(_, column)| mark.columns.contains(column)).map(|(channel, column)| (*channel, column.as_str())).collect();
    if let [(channel, column)] = dimensions.as_slice() {
        if let Some(edge) = mark.foreign_keys.iter().find(|edge| edge.from_column == *column) {
            return Some(format!("{}/detail/?{}={{{{ {channel} }}}}", path(&mark.location, &edge.to_table), edge.to_column));
        }
    }
    if dimensions.is_empty() {
        return None;
    }
    let query = dimensions.iter().map(|(channel, column)| format!("{column}={{{{ {channel} }}}}")).collect::<Vec<_>>().join("&");
    Some(format!("{}/?{query}", path(&mark.location, &mark.location.table)))
}

/// The drill link of each column the table's own foreign keys cover, but the one column that identifies
/// its rows.
fn drills(drill: &Drill, row: Option<&RowGrain>) -> IndexMap<String, String> {
    let protected = row.map(|row| identity_keys(&row.columns)).filter(|keys| keys.len() == 1).unwrap_or_default();
    drill
        .foreign_keys
        .iter()
        .filter(|edge| edge.from_table == drill.location.table && !protected.contains(&edge.from_column.as_str()))
        .map(|edge| (edge.from_column.clone(), format!("{}/detail/?{}={{{{ {} | urlencode }}}}", path(&drill.location, &edge.to_table), edge.to_column, edge.from_column)))
        .collect()
}

fn failed(links: &mut Links, chart: &str, error: &Value) {
    links.failed.insert(chart.to_string(), error.clone());
}

/// The links of every chart in `charts` over the facts the host gathered, when the board sets `links.auto`. A chart whose rows are not
/// read (its query failed, or it has none) takes none.
pub fn decide(auto: bool, charts: &[Chart], facts: &IndexMap<String, LinkFacts>) -> Links {
    let mut links = Links::default();
    if !auto {
        return links;
    }
    for chart in charts.iter().filter(|c| c.family != "callout") {
        let Some(rows) = chart.rows else { continue };
        let Some(found) = facts.get(chart.id) else { continue };
        if chart.family == "table" {
            if let Some(error) = &found.error {
                failed(&mut links, chart.id, error);
                continue;
            }
            if chart.unauthored {
                if let Some(link) = found.row.as_ref().and_then(row_detail) {
                    links.automatic.insert(chart.id.to_string(), link);
                }
            }
            if let Some(drill) = &found.drill {
                let found = drills(drill, found.row.as_ref());
                if !found.is_empty() {
                    links.fk_columns.insert(chart.id.to_string(), found);
                }
            }
            continue;
        }
        if !chart.unauthored {
            continue;
        }
        let columns = columns_of(rows);
        let (x, color) = match bound(chart, &columns) {
            Ok(channels) => channels,
            Err(error) => {
                links.ambiguous.insert(chart.id.to_string(), error);
                continue;
            }
        };
        let exclude_x = x.as_deref().is_some_and(|x| measure(rows, x));
        if color.is_none() && (x.is_none() || exclude_x) {
            continue;
        }
        if let Some(error) = &found.error {
            failed(&mut links, chart.id, error);
            continue;
        }
        let mut dimensions = Vec::new();
        if let Some(x) = x.filter(|_| !exclude_x) {
            dimensions.push(("x", x));
        }
        if let Some(color) = color {
            dimensions.push(("color", color));
        }
        if let Some(link) = found.mark.as_ref().and_then(|mark| mark_link(mark, dimensions)) {
            links.automatic.insert(chart.id.to_string(), link);
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn location() -> Location {
        Location { source: "wh".into(), schema: "main".into(), table: "orders".into() }
    }

    fn column(name: &str, keyable: bool) -> Column {
        Column { name: name.into(), identity_keyable: keyable }
    }

    fn row(columns: Vec<Column>, outputs: &[(&str, &str)], unlisted_kept: bool) -> RowGrain {
        RowGrain { location: location(), columns, outputs: outputs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), unlisted_kept }
    }

    #[test]
    fn a_table_row_links_to_its_detail_page_by_the_id_it_outputs() {
        let aliased = row(vec![column("id", true), column("owner_id", true)], &[("id", "ticket_id")], false);
        assert_eq!(row_detail(&aliased).as_deref(), Some("/data/wh/main/orders/detail/?id={{ ticket_id | urlencode }}"));
    }

    #[test]
    fn a_composite_key_is_all_or_nothing() {
        let both = row(vec![column("a_id", true), column("b_id", true)], &[], true);
        assert_eq!(row_detail(&both).as_deref(), Some("/data/wh/main/orders/detail/?a_id={{ a_id | urlencode }}&b_id={{ b_id | urlencode }}"));
        let dropped = row(vec![column("a_id", true), column("b_id", true)], &[("a_id", "a_id")], false);
        assert_eq!(row_detail(&dropped), None);
        let collapsed = row(vec![column("a_id", true), column("b_id", true)], &[("a_id", "k"), ("b_id", "k")], false);
        assert_eq!(row_detail(&collapsed), None);
    }

    #[test]
    fn a_column_a_url_cannot_carry_is_no_key() {
        let fractional = row(vec![column("id", false), column("ratio", true)], &[], true);
        assert_eq!(row_detail(&fractional), None);
    }

    #[test]
    fn a_mark_keyed_by_a_foreign_key_links_to_the_referenced_entity() {
        let mark = MarkTable {
            location: location(),
            columns: vec!["owner_id".into(), "plan".into()],
            foreign_keys: vec![ForeignKey { from_table: "orders".into(), from_column: "owner_id".into(), to_table: "users".into(), to_column: "id".into() }],
        };
        assert_eq!(mark_link(&mark, vec![("x", "owner_id".into())]).as_deref(), Some("/data/wh/main/users/detail/?id={{ x }}"));
        assert_eq!(mark_link(&mark, vec![("x", "owner_id".into()), ("color", "plan".into())]).as_deref(), Some("/data/wh/main/orders/?owner_id={{ x }}&plan={{ color }}"));
        assert_eq!(mark_link(&mark, vec![("x", "unknown".into())]), None);
    }

    #[test]
    fn the_one_column_that_identifies_a_row_takes_no_drill() {
        let drill = Drill {
            location: location(),
            foreign_keys: vec![
                ForeignKey { from_table: "orders".into(), from_column: "owner_id".into(), to_table: "users".into(), to_column: "id".into() },
                ForeignKey { from_table: "other".into(), from_column: "x_id".into(), to_table: "users".into(), to_column: "id".into() },
            ],
        };
        let by_owner = row(vec![column("owner_id", true)], &[], true);
        assert!(drills(&drill, Some(&by_owner)).is_empty());
        let by_id = row(vec![column("id", true), column("owner_id", true)], &[], true);
        assert_eq!(drills(&drill, Some(&by_id)).get("owner_id").map(String::as_str), Some("/data/wh/main/users/detail/?id={{ owner_id | urlencode }}"));
    }

    fn dataset(rows: serde_json::Value, schema: serde_json::Value) -> Dataset {
        bind::run::dataset_of(serde_json::json!({"rows": rows, "schema": schema})).unwrap()
    }

    fn kind(kind: &str) -> serde_json::Value {
        serde_json::json!({"kind": kind, "element": null, "fields": null})
    }

    fn mark_facts() -> LinkFacts {
        LinkFacts {
            mark: Some(MarkTable { location: location(), columns: vec!["plan".into(), "year".into()], foreign_keys: vec![] }),
            ..LinkFacts::default()
        }
    }

    fn decided(chart: &Chart, facts: LinkFacts, auto: bool) -> Links {
        decide(auto, std::slice::from_ref(chart), &IndexMap::from([(chart.id.to_string(), facts)]))
    }

    fn plan_rows() -> Dataset {
        dataset(json!([{"plan": "a", "year": 2024.0}, {"plan": "b", "year": 2025.0}]), json!({"plan": kind("string"), "year": kind("float")}))
    }

    fn bar<'a>(rows: &'a Dataset, x: Option<&'a str>, color: Option<&'a str>) -> Chart<'a> {
        Chart { id: "c", family: "bar", unauthored: true, rows: Some(rows), x, color, positional: None }
    }

    #[test]
    fn a_float_measure_on_x_is_no_identity_but_a_decimal_is() {
        let floats = plan_rows();
        assert!(decided(&bar(&floats, Some("year"), None), mark_facts(), true).automatic.is_empty());
        let keyed = decided(&bar(&floats, Some("year"), Some("plan")), mark_facts(), true);
        assert_eq!(keyed.automatic["c"], "/data/wh/main/orders/?plan={{ color }}");
        let decimals = dataset(json!([{"plan": "a", "year": {"decimal": "2024"}}]), json!({"plan": kind("string"), "year": kind("decimal")}));
        let linked = decided(&bar(&decimals, Some("year"), None), mark_facts(), true);
        assert_eq!(linked.automatic["c"], "/data/wh/main/orders/?year={{ x }}");
    }

    #[test]
    fn a_chart_that_authors_a_link_or_sits_on_a_board_without_links_auto_takes_none() {
        let rows = plan_rows();
        let mut authored = bar(&rows, None, Some("plan"));
        authored.unauthored = false;
        assert!(decided(&authored, mark_facts(), true).automatic.is_empty());
        assert!(decided(&bar(&rows, None, Some("plan")), mark_facts(), false).automatic.is_empty());
    }

    #[test]
    fn a_failed_lookup_fails_only_a_chart_that_would_take_a_link() {
        let rows = plan_rows();
        let error = json!({"code": "ERR-INTERNAL", "fields": {"message": "warehouse down"}});
        let failing = || LinkFacts { error: Some(error.clone()), ..LinkFacts::default() };
        let eligible = decided(&bar(&rows, None, Some("plan")), failing(), true);
        assert_eq!(eligible.failed["c"], error);
        let measure_only = decided(&bar(&rows, Some("year"), None), failing(), true);
        assert!(measure_only.failed.is_empty());
        let nameless = decided(&bar(&rows, None, None), failing(), true);
        assert!(nameless.failed.is_empty());
    }

    #[test]
    fn a_chart_naming_none_of_its_channels_binds_them_by_the_columns_it_has() {
        let rows = plan_rows();
        let shapes = BTreeMap::from([("2".to_string(), vec!["x".to_string(), "color".to_string()])]);
        let mut unbound = bar(&rows, None, None);
        unbound.positional = Some(&shapes);
        let linked = decided(&unbound, LinkFacts { mark: Some(MarkTable { location: location(), columns: vec!["plan".into(), "year".into()], foreign_keys: vec![] }), ..LinkFacts::default() }, true);
        assert_eq!(linked.automatic["c"], "/data/wh/main/orders/?plan={{ x }}&year={{ color }}");
    }

    #[test]
    fn two_columns_one_channel_names_are_that_charts_error_and_a_callout_takes_none() {
        let rows = dataset(json!([{"Plan": "a", "plan": "b"}]), json!({"Plan": kind("string"), "plan": kind("string")}));
        let ambiguous = decided(&Chart { x: Some("PLAN"), ..bar(&rows, None, None) }, mark_facts(), true);
        assert!(ambiguous.ambiguous.contains_key("c"));
        let plan = plan_rows();
        let callout = Chart { family: "callout", ..bar(&plan, None, Some("plan")) };
        assert!(decided(&callout, mark_facts(), true).automatic.is_empty());
    }
}
