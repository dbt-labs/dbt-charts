//! The facts the host's checks (`dct validate`) read off a compiled board, as versioned JSON
//! (D-35's shape): every query, the columns each chart's channels name, the charts that bind by
//! position, the authored links and the warnings each chart suppresses. They come from the folded
//! patch, so no run, data or variable values are needed.
//!
//! A query is keyed as Python's registry keys the ones the author wrote (`name`, or
//! `<file>#<name>`); a query normalize hoisted keeps its position key (`@charts.<pos>.query`) and
//! is `authored: false`. A chart is keyed by its public id.
//!
//! The render shell reads the rest of what it needs of the board here too: the root's resolved
//! `regional`, every variable of the tree, each placed chart's
//! authored facts and each board the layout nests.

use crate::chart_checks::Patch;
use crate::compile::Structure;
use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::board::value::VisiblePatch;
use board_model::board::BoardBodyPatch;
use board_model::chart::{ChartPatch, ChartQuery, LayerQuery};
use board_model::ids::{ItemId, QueryId};
use board_model::query::QueryPatch;
use board_model::regional::TimeLocaleChoice;
use diagnostic::{diag, Diagnostic};
use display_text::language::language_of_time_locale;
use indexmap::IndexMap;
use model_core::{Spell, Tri};
use project::ProjectPath;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};

/// The wire version; a reader refuses another.
const VERSION: u32 = 2;

/// A field always on the wire, null when absent.
#[cfg(feature = "schema")]
pub(crate) fn nullable_text(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["string", "null"]})
}

/// The wire document; `dbt_charts.core.engine.host_facts.HostFacts` mirrors it field for field.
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
    /// The root board's resolved `regional:`; empty from [`Structure::host_facts`], which has no
    /// style (`CompiledBoard::host_facts` fills it).
    pub regional: HostRegional,
    /// Every variable of the board tree, a board's declared ones in order and then the tab and
    /// details variables its layout generates, boards breadth first from the root.
    pub variables: Vec<HostVariable>,
    /// Each chart the layout places, by public id, in layout order; a chart placed twice is
    /// listed once.
    pub charts: IndexMap<String, HostChart>,
    /// Every board the layout nests, breadth first, the root first.
    pub boards: Vec<HostBoard>,
    /// The geo source each map chart names, by public chart id: the registry key or URL as the chart
    /// writes it. A chart that draws no map is absent.
    pub geo_sources: IndexMap<String, String>,
}

/// The root board's `regional:` as the host reads it.
#[derive(Serialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostRegional {
    /// The number locale as the engine's `NumberLocale` reads it: a d3 `formatLocale` definition
    /// and the words its magnitudes print, as JSON text.
    pub format_locale: String,
    /// The d3 `timeFormatLocale` definition of the time locale, as JSON text.
    pub time_locale: String,
    /// The language the board's generated words print in.
    pub language: String,
    /// The first weekday of the time locale, 0 = Sunday.
    pub week_start: u32,
    /// The IANA zone of the board's clock.
    pub zone: String,
}

/// One variable of the board tree, as declared (the compiled `input`, never `auto`).
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostVariable {
    pub name: String,
    pub input: String,
    /// The authored `label:`.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub label: Option<String>,
    /// What the variable bar shows: the label, else the name humanized; empty from
    /// [`Structure::host_facts`], which has no style (`CompiledBoard::host_facts` fills it).
    pub display_label: String,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub notes: Option<String>,
    pub required: bool,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub placeholder: Option<String>,
    /// The stored name of the query the options come from; `None` for static or no options.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub options_query: Option<String>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub options_column: Option<String>,
    /// The static option values; empty when it declares none.
    pub static_options: Vec<Value>,
    /// A daterange's own preset menu, in order; `None` where it takes the board's.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::document::nullable_of::<Vec<String>>")
    )]
    pub presets: Option<Vec<String>>,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::document::any_value")
    )]
    pub default: Option<Value>,
}

/// A field always on the wire: a URL, `false` or null.
#[cfg(feature = "schema")]
fn link_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["string", "boolean", "null"]})
}

/// One placed chart, as authored.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostChart {
    #[serde(rename = "type")]
    pub family: String,
    /// The stored name of its own query; `None` for a chart with no query of its own.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub query: Option<String>,
    /// The authored `link:` (a block reads as its URL); null when none is authored.
    #[cfg_attr(feature = "schema", schemars(schema_with = "link_schema"))]
    pub link: Value,
    /// The project-relative directory of the file the chart was written in; `None` for a board
    /// with no project location.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub base_dir: Option<String>,
    /// Where the chart stands for diagnostics.
    pub source_path: String,
    /// Whether a layer has a query of its own or an `x` other than the chart's.
    pub foreign_layers: bool,
    /// The column counts the chart's family binds by position, each with its channels in column
    /// order; empty for another family, and from `Structure::host_facts`, which has no `bind`.
    pub positional_channels: BTreeMap<String, Vec<String>>,
}

/// One board of the layout tree.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostBoard {
    pub id: String,
    /// The project-relative directory of the file the board was written in; `None` for a board
    /// with no project location.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub base_dir: Option<String>,
    /// As authored; empty when none.
    pub title: String,
    /// As authored; empty when none.
    pub text: String,
    /// The variable holding the board's collapsed state, where the item placing it carries `details:`.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_text"))]
    pub details_variable: Option<String>,
    /// Whether the item placing the board, or one above it, is authored `visible: false`.
    pub hidden: bool,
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
const CHANNELS: [&str; 14] = [
    "background",
    "color",
    "group",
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
            &["y_start", "group", "layers", "multiples", "tooltip"],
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

/// The geo source a geoshape or point map draws from, as the chart writes it: a geoshape's `geo`
/// block or name over its `geo_source`, a point map's `geo_source`.
fn geo_source(family: &str, chart: &Value) -> Option<String> {
    let named = |v: Option<&Value>| v.and_then(text).filter(|s| !s.is_empty()).map(String::from);
    match family {
        "geoshape" | "map" => match chart.get("geo") {
            Some(Value::Object(block)) if block.contains_key("source") => named(block.get("source")),
            Some(Value::String(_)) => named(chart.get("geo_source")).or_else(|| named(chart.get("geo"))),
            _ => named(chart.get("geo_source")),
        },
        "point_map" | "bubble_map" => named(chart.get("geo_source")),
        _ => None,
    }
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

/// The columns an unbound chart names for a side use, by field: the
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

/// An empty name or list names nothing, like an absent key.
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

/// Every nested board's and tab's own `style:` links and its title's and text's cards, a board's nested ones before its own, in
/// layout order; each path starts at `style`, `title` or `text` whatever the depth.
fn nested_links(layout: &LayoutPatch, out: &mut Vec<Slot>) {
    fn scope(body: &BoardBodyPatch, out: &mut Vec<Slot>) {
        if let Some(inner) = &body.layout {
            nested_links(inner, out);
        }
        body_links(body, out);
    }
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => {
            for item in items {
                if let LayoutItemPatch::Board(b) = item {
                    scope(&b.body, out);
                }
            }
        }
        LayoutPatch::Grid(g) => {
            for item in g
                .items
                .iter()
                .flatten()
                .filter_map(|cell| cell.item.as_ref())
            {
                if let LayoutItemPatch::Board(b) = item {
                    scope(&b.body, out);
                }
            }
        }
        LayoutPatch::Tabs(t) => {
            for tab in t.values() {
                scope(&tab.body, out);
            }
        }
    }
}

/// A board's own `style:` links, then each board its title and text draw a card of. A card's path a template builds names no
/// board until it is filled.
fn body_links(body: &BoardBodyPatch, out: &mut Vec<Slot>) {
    if let Tri::Value(style) = &body.style {
        links(&style.spell(), "style", "", "", false, out);
    }
    let mut cards = |field: &str, markdown: &str| {
        let blocks = mdparse::parse(markdown);
        let boards = mdparse::types::image_urls(&blocks).into_iter().filter(|url| mdparse::types::is_board_path(url) && !url.contains('{'));
        out.extend(boards.map(|url| (field.to_string(), url.to_string(), true)));
    };
    if let Tri::Value(title) = &body.title {
        cards("title", &format!("# {}", title.as_str()));
    }
    if let Tri::Value(text) = &body.text {
        cards("text", text.as_str());
    }
}

/// `(field_path, url, exempt_from_anchoring)`.
pub(crate) type Slot = (String, String, bool);

/// Every authored link slot of the board, in Python's order: nested boards'
/// and tabs' styles and cards, the root's, then each chart (`public` names it as users see it). One
/// list serves the host's link-target check and compile's scheme check.
pub(crate) fn link_slots(patch: &Patch, public: &dyn Fn(&str) -> String) -> Vec<Slot> {
    let body = &patch.body;
    let mut out = Vec::new();
    if let Some(layout) = &body.layout {
        nested_links(layout, &mut out);
    }
    body_links(body, &mut out);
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

/// A string value as authored; absent when it is missing or empty.
fn text_of(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(String::from)
}

fn authored_text(spelled: &Value, key: &str) -> Option<String> {
    text_of(spelled.get(key))
}

/// A chart's authored `link:`: a URL, `false`, or null; a `{url}` block reads as its URL.
fn authored_link(chart: &Value) -> Value {
    match chart.get("link") {
        Some(Value::Object(block)) => block
            .get("url")
            .filter(|url| url.is_string())
            .cloned()
            .unwrap_or(Value::Null),
        Some(link @ (Value::String(_) | Value::Bool(_))) => link.clone(),
        _ => Value::Null,
    }
}

/// The board's own `regional:` resolved as Python's `Regional` carries it; `format_locale` is
/// what only the engine can read (`engine::host::Derived::host_facts` supplies it).
pub(crate) fn regional(patch: &Patch, format_locale: String) -> Result<HostRegional, Diagnostic> {
    let regional = match &patch.regional {
        Tri::Value(regional) => Some(regional),
        _ => None,
    };
    let stated = match regional.map(|r| &r.locale) {
        Some(Tri::Value(locale)) => match &locale.time {
            Tri::Value(choice) => Some(choice),
            _ => None,
        },
        _ => None,
    };
    let (time_locale, week_start, tag) = match stated {
        Some(TimeLocaleChoice::Definition(definition)) => {
            let (wire, week_start) = definition.d3_wire().map_err(diag::err_internal)?;
            (wire.to_string(), week_start as u32, None)
        }
        named => {
            let tag = match named {
                Some(TimeLocaleChoice::Name(name)) => name.as_str(),
                _ => "en-US",
            };
            (
                display_text::locale::time_locale(tag).map_err(diag::err_internal)?.to_string(),
                display_text::locale::week_start(tag).map_err(diag::err_internal)? as u32,
                Some(tag),
            )
        }
    };
    let language = match regional.map(|r| &r.language) {
        Some(Tri::Value(language)) => language.as_str(),
        _ => language_of_time_locale(tag),
    };
    Ok(HostRegional {
        format_locale,
        time_locale,
        language: language.to_string(),
        week_start,
        zone: regional
            .and_then(|r| r.time_zone.as_ref())
            .map_or("UTC", |zone| zone.as_str())
            .to_string(),
    })
}

/// What a layout slot holds.
enum Placed<'a> {
    Chart,
    /// A nested board or tab pane, and whether its item is authored `visible: false`.
    Board(&'a BoardBodyPatch, bool),
}

fn never_drawn(visible: &Tri<VisiblePatch>) -> bool {
    matches!(visible, Tri::Value(VisiblePatch::Flag(false)))
}

/// The boards and charts `layout` places directly, each at its position, in layout order.
fn placed<'a>(layout: &'a LayoutPatch, pos: &ItemId) -> Vec<(ItemId, Placed<'a>)> {
    fn slot(at: ItemId, item: &LayoutItemPatch) -> Option<(ItemId, Placed<'_>)> {
        match item {
            LayoutItemPatch::Chart(_) => Some((at, Placed::Chart)),
            LayoutItemPatch::Board(nested) => {
                Some((at, Placed::Board(&nested.body, never_drawn(&nested.visible))))
            }
            LayoutItemPatch::InlineChart(_) => None,
        }
    }
    match layout {
        LayoutPatch::Rows(items) => {
            let base = pos.key("rows");
            items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| slot(base.index(i), item))
                .collect()
        }
        LayoutPatch::Cols(items) => {
            let base = pos.key("cols");
            items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| slot(base.index(i), item))
                .collect()
        }
        LayoutPatch::Grid(g) => {
            let base = pos.key("grid").key("items");
            g.items
                .iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, cell)| slot(base.index(i).key("item"), cell.item.as_ref()?))
                .collect()
        }
        LayoutPatch::Tabs(tabs) => {
            let base = pos.key("tabs");
            tabs.values()
                .enumerate()
                .map(|(i, tab)| {
                    (base.index(i), Placed::Board(&tab.body, never_drawn(&tab.visible)))
                })
                .collect()
        }
    }
}

/// The value of a spelled `options.static` entry: the entry, or a labeled one's `value`. Hosts check and send values, so a
/// label never reaches them.
pub(crate) fn option_value(entry: &Value) -> Value {
    entry.get("value").unwrap_or(entry).clone()
}

/// A variable the layout generates: with no label, notes or options query.
fn generated_variable(name: &str, input: &str, default: Value, options: Vec<Value>) -> HostVariable {
    HostVariable {
        name: name.to_string(),
        input: input.to_string(),
        label: None,
        display_label: String::new(),
        notes: None,
        required: false,
        placeholder: None,
        options_query: None,
        options_column: None,
        static_options: options,
        presets: None,
        default: Some(default),
    }
}

/// What [`Structure::tree_facts`] reads off the layout tree: its boards, its variables, and the keys of the charts it places.
type TreeFacts = (Vec<HostBoard>, Vec<HostVariable>, Vec<String>);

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
        let mut geo_sources = IndexMap::new();
        let mut stored: BTreeMap<String, String> = BTreeMap::new();
        let mut chart_queries = BTreeMap::new();
        let mut declared_charts: BTreeMap<String, HostChart> = BTreeMap::new();
        for (name, chart) in &body.charts {
            let Some(chart) = chart else { continue };
            let public = public_ids
                .get(name.as_str())
                .copied()
                .unwrap_or(name.as_str());
            let spelled = chart.spell();
            let family = chart.family();
            let mut owned: ChartPatch = chart.clone();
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
            let own_x = spelled.get("x");
            let foreign_layers = layers.iter().any(Option::is_some)
                || spelled
                    .get("layers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|layer| {
                        layer
                            .get("x")
                            .is_some_and(|x| !x.is_null() && Some(x) != own_x)
                    });
            declared_charts.insert(
                public.to_string(),
                HostChart {
                    family: family.to_string(),
                    query: chart_queries.get(public).cloned(),
                    link: authored_link(&spelled),
                    base_dir: self.chart_dir(name),
                    source_path: format!("charts.{public}"),
                    foreign_layers,
                    positional_channels: BTreeMap::new(),
                },
            );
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
            if let Some(source) = geo_source(family, &spelled) {
                geo_sources.insert(public.to_string(), source);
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
                QueryPatch::Sql(_) => QueryKind::Sql,
                QueryPatch::Values(_) => QueryKind::Values,
                QueryPatch::Schema(_) => QueryKind::Schema,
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
        let (boards, variables, placed_names) = self.tree_facts(&stored)?;
        let charts: IndexMap<String, HostChart> = placed_names
            .iter()
            .filter_map(|name| {
                let public = public_ids.get(name.as_str()).copied().unwrap_or(name.as_str());
                declared_charts
                    .remove(public)
                    .map(|chart| (public.to_string(), chart))
            })
            .collect();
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
            regional: HostRegional::default(),
            variables,
            charts,
            boards,
            geo_sources,
        };
        Ok((facts, chart_queries))
    }

    /// The project-relative directory of the file the board at `pos` was written in: the one a
    /// placed board file was read from (for it and every board written inline below it), else the
    /// root's. `None` for a board with no project location.
    fn dir_at(&self, pos: &str) -> Option<String> {
        self.source.file.as_ref()?;
        let nearest = self
            .index
            .board_dirs
            .iter()
            .filter(|(placed, _)| {
                pos.strip_prefix(placed.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
            .max_by_key(|(placed, _)| placed.as_str().len());
        Some(match nearest {
            Some((_, dir)) => dir.clone(),
            None => crate::external::dir_of(&self.file).to_string(),
        })
    }

    /// The directory of the file the chart under `key` was written in.
    fn chart_dir(&self, key: &str) -> Option<String> {
        self.source.file.as_ref()?;
        if let Some(dir) = self.index.chart_dirs.get(key) {
            return Some(dir.clone());
        }
        // A chart written in place is keyed by its position, one declared in a nested board by its name.
        let at = self.index.chart_boards.get(key).map_or(key, ItemId::as_str);
        self.dir_at(at)
    }

    /// The boards (breadth first), the variables of all of them, and the charts the layout places
    /// by their key (depth first, in layout order).
    fn tree_facts(&self, stored: &BTreeMap<String, String>) -> Result<TreeFacts, Diagnostic> {
        let body = &self.patch.body;
        let (mut boards, mut variables, mut order) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(layout) = &body.layout {
            self.placed_charts(layout, &ItemId::root(), &mut order)?;
        }
        let mut queue = VecDeque::from([(ItemId::root(), body.layout.as_ref(), body.spell(), false)]);
        while let Some((pos, layout, spelled, hidden)) = queue.pop_front() {
            let children = layout.map(|l| placed(l, &pos)).unwrap_or_default();
            let id = self
                .layout
                .board_ids
                .get(&pos)
                .ok_or_else(|| diag::err_internal(format!("the board at {pos} has no board id")))?;
            boards.push(HostBoard {
                id: id.clone(),
                base_dir: self.dir_at(pos.as_str()),
                title: authored_text(&spelled, "title").unwrap_or_default(),
                text: authored_text(&spelled, "text").unwrap_or_default(),
                details_variable: self
                    .layout
                    .details
                    .get(&pos)
                    .map(|details| details.variable.clone()),
                hidden,
            });
            let tabs = self.layout.tabs.get(&pos);
            let details: Vec<_> = children
                .iter()
                .filter_map(|(at, _)| self.layout.details.get(at))
                .collect();
            let generated: Vec<&str> = tabs
                .map(|t| t.variable.as_str())
                .into_iter()
                .chain(details.iter().map(|d| d.variable.as_str()))
                .collect();
            let declared = spelled.get("variables").and_then(Value::as_object);
            for (name, var) in declared
                .into_iter()
                .flatten()
                .filter(|(name, _)| !generated.contains(&name.as_str()))
            {
                variables.push(self.host_variable(name, var, stored)?);
            }
            if let Some(tabs) = tabs {
                variables.push(generated_variable(
                    &tabs.variable,
                    "select",
                    tabs.slugs.first().map_or(Value::Null, |slug| Value::from(slug.as_str())),
                    tabs.slugs.iter().map(|slug| Value::from(slug.as_str())).collect(),
                ));
            }
            variables.extend(details.iter().map(|d| {
                generated_variable(&d.variable, "checkbox", Value::from(d.expanded), Vec::new())
            }));
            for (at, child) in children {
                if let Placed::Board(nested, never) = child {
                    queue.push_back((at, nested.layout.as_ref(), nested.spell(), hidden || never));
                }
            }
        }
        Ok((boards, variables, order))
    }

    /// The keys of the charts `layout` places, depth first.
    fn placed_charts(
        &self,
        layout: &LayoutPatch,
        pos: &ItemId,
        out: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        for (at, item) in placed(layout, pos) {
            match item {
                Placed::Chart => out.push(
                    self.layout
                        .charts
                        .get(&at)
                        .ok_or_else(|| {
                            diag::err_internal(format!("the item at {at} places no chart of this board"))
                        })?
                        .clone(),
                ),
                Placed::Board(nested, _) => {
                    if let Some(inner) = &nested.layout {
                        self.placed_charts(inner, &at, out)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// One declared variable, from its spelled declaration. `required` takes the
    /// model's fill (`false`), which the build runs after normalize.
    fn host_variable(
        &self,
        name: &str,
        var: &Value,
        stored: &BTreeMap<String, String>,
    ) -> Result<HostVariable, Diagnostic> {
        let input = var
            .get("input")
            .and_then(Value::as_str)
            .ok_or_else(|| diag::err_internal(format!("the variable {name} has no input")))?;
        let options = var.get("options");
        let static_options: Vec<Value> = options
            .and_then(|o| o.get("static"))
            .and_then(Value::as_array)
            .map(|entries| entries.iter().map(option_value).collect())
            .unwrap_or_default();
        // Static options win, then `options.query`, then the variable's own `query`.
        let query = match static_options.is_empty() {
            false => None,
            true => text_of(options.and_then(|o| o.get("query")))
                .or_else(|| text_of(var.get("query"))),
        };
        Ok(HostVariable {
            name: name.to_string(),
            input: input.to_string(),
            label: authored_text(var, "label"),
            display_label: String::new(),
            notes: authored_text(var, "notes"),
            required: var.get("required").and_then(Value::as_bool).unwrap_or(false),
            placeholder: authored_text(var, "placeholder"),
            options_query: query.map(|query| {
                let key = query.strip_prefix("queries.").unwrap_or(&query);
                stored_name(key, stored, &self.index.query_refs, &self.file)
            }),
            options_column: text_of(options.and_then(|o| o.get("column"))),
            static_options,
            presets: var.get("presets").and_then(Value::as_array).map(|presets| {
                presets
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            }),
            default: var.get("default").cloned().filter(|d| !d.is_null()),
        })
    }
}

/// `Structure::host_facts` refuses a query key that names no query id, rather than labeling it by
/// the raw key. The hoist parses every key, so no board reaches this; the structure is built by
/// hand, with a key `query_id` rejects.
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use crate::fixtures::host_inputs;
    use crate::{compile_structure, MemoryFiles};
    use project::ProjectPath;

    #[test]
    fn a_query_key_that_is_no_query_id_is_an_internal_error_naming_the_key() {
        let path = ProjectPath::try_from("b.yaml").unwrap();
        let mut files = MemoryFiles::default();
        files.insert(
            path.clone(),
            "source: db\nqueries:\n  sales:\n    sql: select 1 as a\nrows:\n  - type: bar\n    query: sales\n    x: a\n    y: a\n"
                .to_string(),
        );
        let mut structure = compile_structure(&files, &path, &host_inputs()).unwrap();
        let query = structure.patch.body.queries["sales"].clone();
        structure
            .patch
            .body
            .queries
            .insert("#sales".to_string(), query);

        let err = structure.host_facts().err().expect("a bad key is refused");
        assert_eq!(err.code, "ERR-INTERNAL");
        assert!(
            err.params["message"].as_str().unwrap().contains("#sales"),
            "{err:?}"
        );
    }
}
