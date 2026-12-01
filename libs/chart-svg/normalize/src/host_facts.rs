//! The facts the host's checks (`dct validate`) read off a compiled board, as versioned JSON
//! (D-35's shape): every query, the columns each chart's channels name, the charts that bind by
//! position, the authored links and the warnings each chart suppresses. They come from the folded
//! patch, so no run, data or variable values are needed.
//!
//! A query is keyed as Python's registry keys the ones the author wrote (`name`, or
//! `<file>#<name>`); a query normalize hoisted keeps its position key (`@charts.<pos>.query`) and
//! is `authored: false`. A chart is keyed by its public id.

use crate::chart_checks::Patch;
use crate::compile::Structure;
use board_model::board::layout::{LayoutAuthored, LayoutItemAuthored};
use board_model::chart::{ChartAuthored, ChartQuery, LayerQuery};
use board_model::ids::QueryId;
use board_model::query::QueryAuthored;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::{Spell, Tri};
use project::ProjectPath;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The wire version; a reader refuses another.
const VERSION: u32 = 1;

/// A field always on the wire, null when absent.
#[cfg(feature = "schema")]
pub(crate) fn nullable_text(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["string", "null"]})
}

/// The wire document; `dbt_charts.core.compile.host_facts.HostFacts` mirrors it field for field.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostFacts {
    pub version: u32,
    pub queries: IndexMap<String, HostQuery>,
    pub column_refs: IndexMap<String, Vec<ColumnRef>>,
    pub unbound_charts: Vec<UnboundChart>,
    pub links: Vec<(String, String, bool)>,
    pub warnings_ignore: IndexMap<String, Vec<String>>,
    /// `links.auto`: table charts link each row to its table's detail page.
    pub links_auto: bool,
    /// Every format name the board resolves, sorted; empty from [`Structure::host_facts`], which
    /// has no style (`CompiledBoard::host_facts` fills it).
    pub format_names: Vec<String>,
}

/// `(query, channel label, column)`.
pub type ColumnRef = (String, String, String);

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostQuery {
    /// How a diagnostic names the query ([`QueryId::label`]).
    pub label: String,
    /// The name the query keeps in stored and `--json` output (`dct exposures`' `meta`, `dct
    /// impact`): the one Python's registry gave it, so committed files stay stable.
    pub name: String,
    pub authored: bool,
    #[serde(rename = "type")]
    pub kind: QueryKind,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub source: Option<String>,
    #[serde(flatten)]
    pub sql: Option<SqlFields>,
    #[serde(flatten)]
    pub schema: Option<SchemaFields>,
}

/// The relation a `schema` query inspects, as authored; both absent for a listing.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SchemaFields {
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub schema: Option<String>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub table: Option<String>,
}

/// What a SQL query carries beyond the common fields, as authored.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SqlFields {
    pub sql: String,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub setup_sql: Option<String>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub dialect: Option<String>,
    /// The query's own `formats:` (column to format), as authored; empty when it authors none.
    pub formats: IndexMap<String, String>,
}

#[derive(Serialize, Clone, Copy)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum QueryKind {
    Sql,
    Values,
    Schema,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UnboundChart {
    pub chart: String,
    #[serde(rename = "type")]
    pub family: String,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub query: Option<String>,
    /// The columns it names for a side use (a sort, a support table, mark labels), by field.
    pub side_columns: BTreeMap<String, Vec<String>>,
}

/// Python's `_FIELD_CHANNEL_KEYS` minus `geo` and `sort`, in the order its refs are listed.
const CHANNELS: [&str; 13] = [
    "background",
    "color",
    "latitude",
    "longitude",
    "lookup",
    "pattern",
    "shape",
    "size",
    "theta",
    "value",
    "x",
    "y",
    "y_start",
];

/// Per family, the channels it binds by position and the fields that also name a column
/// (Python's `CHANNELS` and `PINNED_FIELDS`); a chart naming none of them is unbound.
fn positional(family: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    const SERIES: &[&str] = &["layers", "multiples", "tooltip"];
    Some(match family {
        "bar" => (
            &["x", "y", "color", "pattern"],
            &["y_start", "layers", "multiples", "tooltip"],
        ),
        "line" => (
            &["x", "y", "color"],
            &["connect", "layers", "multiples", "tooltip"],
        ),
        "area" => (&["x", "y", "color", "pattern"], SERIES),
        "scatter" => (&["x", "y", "color", "size", "shape"], SERIES),
        "heatmap" => (&["x", "y", "color", "pattern"], &["multiples"]),
        "pie" | "donut" => (&["theta", "color", "pattern"], &["tooltip"]),
        "kpi" => (&["value"], &[]),
        "histogram" => (&["x"], &[]),
        _ => return None,
    })
}

fn strings(v: Option<&Value>) -> Vec<String> {
    let items = v
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    items
        .iter()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

fn text(v: &Value) -> Option<&str> {
    v.as_str()
}

/// Per family, the fields that name a column for a side use (Python's `SIDE_FIELDS`).
fn side_fields(family: &str) -> &'static [&'static str] {
    match family {
        "bar" | "line" | "area" => &["sort", "support_table", "labels"],
        "scatter" => &["sort", "labels"],
        "heatmap" => &["sort"],
        _ => &[],
    }
}

/// The columns an unbound chart names for a side use, by field (Python's `_side_columns`): the
/// sort's `by`, a support table's row sources, and each mark's label `field`.
fn side_columns(family: &str, chart: &Value) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for field in side_fields(family) {
        let columns: Vec<String> = match *field {
            "sort" => chart
                .get("sort")
                .and_then(|s| s.get("by"))
                .and_then(text)
                .map(String::from)
                .into_iter()
                .collect(),
            "support_table" => {
                let entries = match chart.get("support_table") {
                    Some(Value::Array(entries)) => Some(entries),
                    Some(block) => block.get("entries").and_then(Value::as_array),
                    None => None,
                };
                entries
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| match entry {
                        Value::String(source) => Some(source.as_str()),
                        _ => entry
                            .get("per_series")
                            .and_then(text)
                            .or_else(|| entry.get("source").and_then(text)),
                    })
                    .map(String::from)
                    .collect()
            }
            _ => chart
                .get("style")
                .and_then(|style| style.get("marks"))
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|marks| marks.values())
                .filter_map(|mark| mark.get("labels")?.get("field").and_then(text))
                .filter(|field| !field.is_empty())
                .map(String::from)
                .collect(),
        };
        if !columns.is_empty() {
            out.insert((*field).to_string(), columns);
        }
    }
    out
}

/// An empty name or list names nothing, like an absent key (Python's `_is_named`).
fn named(v: Option<&Value>) -> bool {
    !matches!(v, None | Some(Value::Null)) && v != Some(&json!("")) && v != Some(&json!([]))
}

/// `(query, label, column)` for each channel of `source` (a chart or a layer), labels led by `prefix`.
fn channel_refs(source: &Value, prefix: &str, query: &str, out: &mut Vec<ColumnRef>) {
    for field in CHANNELS {
        match source.get(field) {
            Some(Value::String(column)) => {
                out.push((query.into(), format!("{prefix}{field}"), column.clone()))
            }
            Some(Value::Array(items)) => {
                out.extend(items.iter().enumerate().filter_map(|(i, item)| {
                    text(item).map(|column| {
                        (query.into(), format!("{prefix}{field}[{i}]"), column.into())
                    })
                }))
            }
            _ => {}
        }
    }
}

fn column_refs(
    family: &str,
    chart: &Value,
    own: Option<&str>,
    layers: &[Option<String>],
) -> Vec<ColumnRef> {
    let mut out = Vec::new();
    if let Some(own) = own {
        channel_refs(chart, "", own, &mut out);
        if let Some(Value::Array(columns)) = chart.get("columns").filter(|_| family == "table") {
            out.extend(columns.iter().enumerate().filter_map(|(i, c)| {
                text(c).map(|column| (own.into(), format!("columns[{i}]"), column.into()))
            }));
        }
        if matches!(
            family,
            "bar" | "histogram" | "line" | "area" | "scatter" | "pie" | "donut"
        ) {
            if let Some(Value::Array(entries)) = chart.get("tooltip") {
                out.extend(entries.iter().enumerate().filter_map(|(i, e)| {
                    let column = text(e).or_else(|| e.get("column").and_then(text))?;
                    Some((own.into(), format!("tooltip[{i}]"), column.into()))
                }));
            }
        }
    }
    if matches!(family, "bar" | "histogram" | "line" | "area" | "scatter") {
        if let Some(Value::Array(items)) = chart.get("layers") {
            for (i, layer) in items.iter().enumerate() {
                let query = layers.get(i).and_then(Option::as_deref).or(own);
                if let Some(query) = query {
                    channel_refs(layer, &format!("layers[{i}]."), query, &mut out);
                }
            }
        }
    }
    out
}

/// The authored link slots below `node`: a table column's `link` and `header_link`, the footer's
/// `link`, and the chart's own (`parent == "@chart"`), each a URL or a `{url}` block. Yields
/// `(field_path, url, exempt_from_anchoring)`; a column's link and a table chart's own resolve
/// per row at render and are re-checked there.
fn links(node: &Value, path: &str, parent: &str, grand: &str, table: bool, out: &mut Vec<Slot>) {
    let Value::Object(map) = node else { return };
    for (key, value) in map {
        let at = format!("{path}.{key}");
        let in_column = grand == "columns" && matches!(key.as_str(), "link" | "header_link");
        let slot = in_column || (key == "link" && matches!(parent, "footer" | "@chart"));
        let exempt = in_column || (parent == "@chart" && table);
        match (slot, value) {
            (true, Value::String(url)) => out.push((at, url.clone(), exempt)),
            (true, Value::Object(block)) => {
                if let Some(url) = block.get("url").and_then(text) {
                    // Python normalizes a chart's link to its URL, so the path stays `.link`.
                    let at = if parent == "@chart" {
                        at
                    } else {
                        format!("{at}.url")
                    };
                    out.push((at, url.to_string(), exempt));
                }
            }
            _ => links(value, &at, key, parent, table, out),
        }
    }
}

/// Every nested board's and tab's own `style:` links, a board's nested ones before its own, in
/// layout order; each path starts at `style` whatever the depth, as Python's walk names them.
fn nested_links(layout: &LayoutAuthored, out: &mut Vec<Slot>) {
    fn scope(style: &Tri<Box<impl Spell>>, inner: Option<&LayoutAuthored>, out: &mut Vec<Slot>) {
        if let Some(inner) = inner {
            nested_links(inner, out);
        }
        if let Tri::Value(style) = style {
            links(&style.spell(), "style", "", "", false, out);
        }
    }
    match layout {
        LayoutAuthored::Rows(items) | LayoutAuthored::Cols(items) => {
            for item in items {
                if let LayoutItemAuthored::Board(b) = item {
                    scope(&b.body.style, b.body.layout.as_ref(), out);
                }
            }
        }
        LayoutAuthored::Grid(g) => {
            for item in g
                .items
                .iter()
                .flatten()
                .filter_map(|cell| cell.item.as_ref())
            {
                if let LayoutItemAuthored::Board(b) = item {
                    scope(&b.body.style, b.body.layout.as_ref(), out);
                }
            }
        }
        LayoutAuthored::Tabs(t) => {
            for tab in t.values() {
                scope(&tab.body.style, tab.body.layout.as_ref(), out);
            }
        }
    }
}

/// `(field_path, url, exempt_from_anchoring)`.
pub(crate) type Slot = (String, String, bool);

/// Every authored link slot of the board, in Python's order (`validate/links.py`): nested boards'
/// and tabs' styles, the root's style, then each chart (`public` names it as users see it). One
/// list serves the host's link-target check and compile's scheme check.
pub(crate) fn link_slots(patch: &Patch, public: &dyn Fn(&str) -> String) -> Vec<Slot> {
    let body = &patch.body;
    let mut out = Vec::new();
    if let Some(layout) = &body.layout {
        nested_links(layout, &mut out);
    }
    if let Tri::Value(style) = &body.style {
        links(&style.spell(), "style", "", "", false, &mut out);
    }
    for (name, chart) in &body.charts {
        let Some(chart) = chart else { continue };
        links(
            &chart.spell(),
            &format!("charts.{}", public(name)),
            "@chart",
            "",
            chart.family() == "table",
            &mut out,
        );
    }
    out
}

/// A query's stored name (see [`HostQuery::name`]): a hoisted chart or layer query by its chart's
/// public id, a hoisted variable query by its variable, one from another file as the chart wrote
/// its reference (`<file>#<name>`; by its path from this board's directory when an import
/// brought it in), and an authored one as it is keyed.
fn stored_name(
    key: &str,
    hoisted: &BTreeMap<String, String>,
    refs: &BTreeMap<String, String>,
    board: &ProjectPath,
) -> String {
    if let Some(name) = hoisted.get(key).or_else(|| refs.get(key)) {
        return name.clone();
    }
    if let Some(var) = key.strip_prefix("@variables.") {
        if let Some(var) = var.strip_suffix(".options.query") {
            return format!("_var_options_{var}");
        }
        if let Some(var) = var.strip_suffix(".query") {
            return format!("_var_query_{var}");
        }
    }
    match key.split_once('#') {
        Some((file, name)) => format!("{}#{name}", relative_to(board, file)),
        None => key.to_string(),
    }
}

/// *file* as a path from the directory of *board* (both project-relative).
fn relative_to(board: &ProjectPath, file: &str) -> String {
    let mut dir: Vec<&str> = board.as_str().split('/').collect();
    dir.pop();
    let target: Vec<&str> = file.split('/').collect();
    let shared = dir.iter().zip(&target).take_while(|(a, b)| a == b).count();
    let ups = dir.len() - shared;
    let mut parts = vec![".."; ups];
    parts.extend(target.iter().skip(shared));
    parts.join("/")
}

impl Structure {
    /// The host facts; serialized, the wire JSON the Python reader parses.
    pub fn host_facts(&self) -> Result<HostFacts, Diagnostic> {
        self.facts_and_chart_queries().map(|(facts, _)| facts)
    }

    /// The host facts, and the stored name of each chart's own query by the chart's public id.
    pub(crate) fn facts_and_chart_queries(
        &self,
    ) -> Result<(HostFacts, BTreeMap<String, String>), Diagnostic> {
        let body = &self.patch.body;
        let key_of = |id: &QueryId| {
            let printed = id.to_string();
            match body.queries.contains_key(&printed) {
                true => printed,
                false => id.name().as_str().to_string(),
            }
        };

        let public_ids: BTreeMap<&str, &str> = self
            .index
            .public_ids
            .iter()
            .map(|(id, public)| (id.as_ref(), public.as_str()))
            .collect();
        let (mut refs, mut unbound, mut ignored) = (IndexMap::new(), Vec::new(), IndexMap::new());
        let mut stored: BTreeMap<String, String> = BTreeMap::new();
        let mut chart_queries = BTreeMap::new();
        for (name, chart) in &body.charts {
            let Some(chart) = chart else { continue };
            let public = public_ids
                .get(name.as_str())
                .copied()
                .unwrap_or(name.as_str());
            let spelled = chart.spell();
            let family = chart.family();
            let mut owned: ChartAuthored = chart.clone();
            let own = owned.query_mut().and_then(|q| match q {
                Tri::Value(ChartQuery::Hoisted(id)) => Some(key_of(id)),
                _ => None,
            });
            let layers: Vec<Option<String>> = owned
                .layer_queries_mut()
                .into_iter()
                .map(|q| match q {
                    Tri::Value(LayerQuery::Hoisted(id)) => Some(key_of(id)),
                    _ => None,
                })
                .collect();
            if let Some(own) = own.as_ref().filter(|k| k.starts_with('@')) {
                stored.insert(own.clone(), format!("_inline_query_{public}"));
            }
            for (i, layer) in layers.iter().enumerate() {
                if let Some(layer) = layer.as_ref().filter(|k| k.starts_with('@')) {
                    stored.insert(layer.clone(), format!("_inline_query_layer_{public}_{i}"));
                }
            }
            if let Some(own) = &own {
                let name = stored_name(own, &stored, &self.index.query_refs, &self.file);
                chart_queries.insert(public.to_string(), name);
            }
            let found = column_refs(family, &spelled, own.as_deref(), &layers);
            if !found.is_empty() {
                refs.insert(public.to_string(), found);
            }
            if let Some((channels, pinned)) = positional(family) {
                if !channels
                    .iter()
                    .chain(pinned)
                    .any(|f| named(spelled.get(*f)))
                {
                    unbound.push(UnboundChart {
                        chart: public.to_string(),
                        family: family.to_string(),
                        query: own,
                        side_columns: side_columns(family, &spelled),
                    });
                }
            }
            if let Some(codes) = spelled.get("warnings_ignore").filter(|c| named(Some(c))) {
                ignored.insert(public.to_string(), strings(Some(codes)));
            }
        }
        let mut queries = IndexMap::new();
        for (key, query) in &body.queries {
            let Some(query) = query else { continue };
            let spelled = query.spell();
            let kind = match query {
                QueryAuthored::Sql(_) => QueryKind::Sql,
                QueryAuthored::Values(_) => QueryKind::Values,
                QueryAuthored::Schema(_) => QueryKind::Schema,
            };
            let text = |name: &str| spelled.get(name).and_then(Value::as_str).map(String::from);
            let label = crate::sql::query_id(key, &self.file)
                .map(|id| id.label(&self.file))
                .map_err(|e| {
                    diag::err_internal(format!("query key {key:?} is no query id: {e:?}"))
                })?;
            queries.insert(
                key.clone(),
                HostQuery {
                    label,
                    name: stored_name(key, &stored, &self.index.query_refs, &self.file),
                    authored: !key.starts_with('@'),
                    kind,
                    source: text("source"),
                    sql: matches!(kind, QueryKind::Sql).then(|| SqlFields {
                        sql: text("sql").unwrap_or_default(),
                        setup_sql: text("setup_sql"),
                        dialect: text("dialect"),
                        formats: spelled
                            .get("formats")
                            .and_then(Value::as_object)
                            .into_iter()
                            .flatten()
                            .filter_map(|(col, fmt)| Some((col.clone(), fmt.as_str()?.to_string())))
                            .collect(),
                    }),
                    schema: matches!(kind, QueryKind::Schema).then(|| SchemaFields {
                        schema: text("schema"),
                        table: text("table"),
                    }),
                },
            );
        }
        let facts = HostFacts {
            version: VERSION,
            queries,
            column_refs: refs,
            unbound_charts: unbound,
            links: link_slots(&self.patch, &|name| {
                public_ids.get(name).copied().unwrap_or(name).to_string()
            }),
            warnings_ignore: ignored,
            links_auto: matches!(&self.patch.links, Tri::Value(links) if links.auto == Some(true)),
            format_names: Vec::new(),
        };
        Ok((facts, chart_queries))
    }
}
