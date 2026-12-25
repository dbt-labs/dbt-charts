//! What a host hands one render, as wire documents: [`RunInput`] (the run's facts) and [`PageOptions`] (how the page is painted). Every host
//! builds its [`host::RunFacts`] and [`PageChrome`] through [`RunInput::into_facts`] and [`PageOptions::into_page`]: the PyO3 extension fills the
//! structs from Python objects, the WASM build deserializes them from JSON. The committed schemas are `tests/fixtures/wire/run_input.schema.json`
//! and `page_options.schema.json`.
//!
//! The keys of [`RunInput`] are the keyword arguments of `_engine.RunFacts`. A dataset is the document `_engine.load_rows` accepts,
//! `{"rows": [...], "schema": {column: type}}`.

use std::collections::BTreeMap;

use bind::geo_source::GeoInput;
use bind::links::LinkContext;
use bind::run::{TextListings, decoded_dataset};
use board_model::variable_value::VariableValue;
use column_types::{Dataset, QueryCut, TruncationReason};
use indexmap::IndexMap;
use serde::de::{Deserializer, Error};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::host::{self, Timestamp};

/// The facts of one render, as [`host::RunFacts`] holds them.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    /// The query results, `{plan key: rows document}`.
    #[serde(deserialize_with = "datasets")]
    #[cfg_attr(feature = "schema", schemars(schema_with = "schema::datasets"))]
    pub datasets: IndexMap<String, Dataset>,
    /// The queries a limit cut short, `{plan key: cut}`.
    #[serde(deserialize_with = "truncations")]
    #[cfg_attr(feature = "schema", schemars(with = "IndexMap<String, schema::Cut>"))]
    pub truncations: IndexMap<String, QueryCut>,
    /// `{public chart id: execute error}`: the error's wire object (see [`host::failure`]).
    #[cfg_attr(feature = "schema", schemars(with = "Map<String, Value>"))]
    pub chart_errors: Map<String, Value>,
    /// `{chart id: facts}`: what the host found for the chart's automatic link on a `links.auto` board (`auto_link::LinkFacts`).
    pub link_facts: IndexMap<String, crate::auto_link::LinkFacts>,
    /// `{plan key: {column: [start, end]}}`: the ISO dates each query column is proven filtered to.
    pub x_date_ranges: IndexMap<String, IndexMap<String, [String; 2]>>,
    pub variables: Variables,
    pub clock: Clock,
    /// Where the host serves boards; absent for a host that does not.
    #[cfg_attr(feature = "schema", schemars(with = "Option<schema::Link>"))]
    pub link_context: Option<LinkContext>,
    pub host: Host,
    /// `{reference: data URI}`: the project images a callout or the board's text writes.
    pub images: BTreeMap<String, String>,
    /// `{reference: reason}`: why the host could not read an image the board's text writes.
    pub image_failures: BTreeMap<String, String>,
    /// The host's directory variables a custom chart's template reads, `{name: JSON value}`.
    #[cfg_attr(feature = "schema", schemars(with = "Map<String, Value>"))]
    pub builtins: Map<String, Value>,
    /// `{plan key: {column: format}}`: the formats the host read off the dbt columns each query selects.
    pub derived_formats: IndexMap<String, IndexMap<String, String>>,
    /// Plain-text descriptions proven to pass through each query unchanged, by plan key and output column.
    pub derived_descriptions: IndexMap<String, IndexMap<String, String>>,
    /// The geo sources the board's maps draw, `{source a chart names: descriptor and document}` (`bind::geo_source::GeoInput`; `{}` for a board that draws no map).
    #[serde(deserialize_with = "geo")]
    #[cfg_attr(feature = "schema", schemars(schema_with = "schema::geo"))]
    pub geo: IndexMap<String, GeoInput>,
    pub default_view: DefaultView,
    /// `{public chart id: what the host read for its linked legend}`; `{}` for a board that reads none.
    #[serde(deserialize_with = "linked_legends")]
    #[cfg_attr(feature = "schema", schemars(schema_with = "schema::linked_legends"))]
    pub linked_legends: IndexMap<String, LinkedLegend>,
    #[serde(default)]
    pub focused_item: Option<usize>,
    /// `{plan key: execute error}`, each as a `chart_errors` value is.
    #[serde(default)]
    pub query_errors: Option<Map<String, Value>>,
    /// What each text listing call returns, `{board path: {boards, folders}}` (`bind::run::TextListings`).
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Option<Map<String, Value>>"))]
    pub listings: Option<IndexMap<String, TextListings>>,
}

/// The rows of the queries a colored chart reads under the board's variable defaults, which rank the category colors:
/// `same_as_run` when the render runs under them.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DefaultView {
    SameAsRun,
    Rows {
        #[serde(deserialize_with = "datasets")]
        #[cfg_attr(feature = "schema", schemars(schema_with = "schema::datasets"))]
        datasets: IndexMap<String, Dataset>,
    },
}

/// A bar's linked legend as the host read it: the distinct values of its color field (`rows`, a rows document), more than `cap` of
/// them, or the reason it was not read.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkedLegend {
    Rows { rows: Dataset },
    OverCap { cap: usize },
    Refused { refusal: Refusal, detail: Option<String> },
}

/// `bind::run::Refusal` on the wire.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    NotSql,
    SemanticLayer,
    ComposesCachedRows,
    SourceUnreadable,
    Unwrappable,
    ReadFailed,
}

impl From<Refusal> for bind::run::Refusal {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::NotSql => Self::NotSql,
            Refusal::SemanticLayer => Self::SemanticLayer,
            Refusal::ComposesCachedRows => Self::ComposesCachedRows,
            Refusal::SourceUnreadable => Self::SourceUnreadable,
            Refusal::Unwrappable => Self::Unwrappable,
            Refusal::ReadFailed => Self::ReadFailed,
        }
    }
}

fn linked_legends<'de, D: Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, LinkedLegend>, D::Error> {
    IndexMap::<String, LinkedLegend>::deserialize(deserializer)?
        .into_iter()
        .map(|(chart, legend)| match legend {
            LinkedLegend::Rows { rows } => decoded_dataset(rows).map(|rows| (chart.clone(), LinkedLegend::Rows { rows })).map_err(|e| D::Error::custom(format!("linked legend {chart}: {e}"))),
            other => Ok((chart, other)),
        })
        .collect()
}

/// The values `plan` returned, its `variables.presets`, the names the caller set and the names whose value the host dropped as outside their options.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Variables {
    /// `{name: tagged value}`, in declaration order, each as `plan` writes it under `variables.render`: `{"kind": "text" | "int" | "float" | "bool" | "date", "value": ...}`, `{"kind": "multiselect", "values": [...]}`, `{"kind": "daterange", ...}`, `{"kind": "empty_daterange"}` or `{"kind": "unset"}`.
    #[serde(deserialize_with = "variable_values")]
    #[cfg_attr(feature = "schema", schemars(with = "IndexMap<String, Value>"))]
    pub values: IndexMap<String, VariableValue>,
    pub presets: IndexMap<String, String>,
    pub overridden: Vec<String>,
    pub dropped: Vec<String>,
}

/// When the render ran: RFC 3339 instants. `data_as_of` is the oldest cache hit among the board's queries, absent when none hit.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Clock {
    #[serde(deserialize_with = "instant")]
    #[cfg_attr(feature = "schema", schemars(with = "schema::Instant"))]
    pub rendered_at: Timestamp,
    #[serde(default, deserialize_with = "optional_instant")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<schema::Instant>"))]
    pub data_as_of: Option<Timestamp>,
}

/// What the host ships and acts on: whether it ships the page runtime, acts on the controls it draws, the board's template output ceiling and what the host's earlier passes already drew from it.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub page_runtime: bool,
    pub interactive_controls: bool,
    pub template_output_bytes: u64,
    pub template_output_consumed: u64,
}

impl RunInput {
    /// The run `host::run_result` and the render read. A link context the engine cannot resolve links against is the host's bug.
    pub fn into_facts(self) -> Result<host::RunFacts, String> {
        let mut facts = host::RunFacts::new(self.clock.rendered_at);
        facts.focused_item = self.focused_item;
        facts.datasets = self.datasets;
        facts.truncations = self.truncations;
        facts.default_datasets = match self.default_view {
            DefaultView::SameAsRun => IndexMap::new(),
            DefaultView::Rows { datasets } => datasets,
        };
        facts.linked_legends = self
            .linked_legends
            .into_iter()
            .map(|(chart, legend)| {
                let legend = match legend {
                    LinkedLegend::Rows { rows } => bind::run::LinkedLegend::Rows(rows),
                    LinkedLegend::OverCap { cap } => bind::run::LinkedLegend::OverCap { cap },
                    LinkedLegend::Refused { refusal, detail } => bind::run::LinkedLegend::Refused { refusal: refusal.into(), detail },
                };
                (chart, legend)
            })
            .collect();
        facts.chart_errors = self.chart_errors;
        facts.link_facts = self.link_facts;
        facts.x_date_ranges = self.x_date_ranges;
        facts.variables = self.variables.values;
        facts.presets = self.variables.presets;
        facts.overridden = self.variables.overridden;
        facts.dropped = self.variables.dropped;
        facts.derived_formats = self.derived_formats;
        facts.derived_descriptions = self.derived_descriptions;
        facts.geo = self.geo;
        facts.images = self.images;
        facts.image_failures = self.image_failures;
        facts.query_errors = self.query_errors.unwrap_or_default();
        facts.listings = self.listings.unwrap_or_default();
        facts.builtins = self.builtins;
        facts.env.data_as_of = self.clock.data_as_of;
        facts.env.link_context = match self.link_context {
            None => None,
            Some(context) => {
                context.check().map_err(|e| format!("link_context: {e}"))?;
                Some(context)
            }
        };
        facts.env.page_runtime = self.host.page_runtime;
        facts.env.interactive_controls = self.host.interactive_controls;
        facts.env.template_output_bytes = self.host.template_output_bytes;
        facts.env.template_consumed = self.host.template_output_consumed;
        Ok(facts)
    }
}

/// How one render paints the page beyond what the board authors. `background` is `"own"` or the board's own background color for the board's
/// own page rectangle, `null` for none, else a fill the host names (a color, or a paint server such as `url(#id)`). `grid` draws the
/// 100-pixel grid pattern as the page's background, `margins` the vertical guides at the page padding, and `spacing` a see-through box over every
/// margin, padding and gap, titled with its setting. The board's emoji mode and own background are read off the compiled board.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PageOptions {
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "crate::plan::nullable_text"))]
    pub background: Option<String>,
    pub grid: bool,
    pub margins: bool,
    pub spacing: bool,
}

/// [`PageOptions`], resolved against a board: what a render reads of how its page is painted.
#[derive(Debug, Clone)]
pub struct PageChrome {
    pub stylesheet: String,
    pub emoji_monochrome: bool,
    pub font_files: Option<BTreeMap<String, Vec<u8>>>,
    pub chrome: crate::Chrome,
}

impl PageOptions {
    /// The page of `compiled` as these options paint it. `font_files` (served file name to its bytes) makes the render standalone: the
    /// `@font-face` block carries the bytes of the faces the board paints; `None` names the files a host serves.
    pub fn into_page(self, compiled: &normalize::CompiledBoard, font_files: Option<BTreeMap<String, Vec<u8>>>) -> Result<PageChrome, String> {
        let style = &compiled.style.total;
        let own = style.background.as_str();
        let emoji_mode = style.font.emoji.as_str();
        let background = match self.background {
            None => crate::Background::Transparent,
            Some(fill) if fill == "own" || (fill == own && own != "transparent") => crate::Background::Own,
            Some(fill) => crate::Background::Override(fill),
        };
        Ok(PageChrome {
            stylesheet: crate::stylesheet::board_stylesheet(emoji_mode)?,
            emoji_monochrome: crate::stylesheet::emoji_monochrome(emoji_mode)?,
            font_files,
            chrome: crate::Chrome { background, grid: self.grid, margins: self.margins, spacing: self.spacing },
        })
    }
}

fn datasets<'de, D: Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, Dataset>, D::Error> {
    IndexMap::<String, Dataset>::deserialize(deserializer)?
        .into_iter()
        .map(|(key, dataset)| decoded_dataset(dataset).map(|dataset| (key.clone(), dataset)).map_err(|e| D::Error::custom(format!("dataset {key}: {e}"))))
        .collect()
}

/// A query a row or byte limit cut short: `reason` is `max_rows` or `max_result_bytes`, `kept_row_count` the rows that survived and
/// `upstreams` the `{{ queries.X.cache }}` queries a composed result was built from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cut {
    query_name: String,
    reason: TruncationReason,
    kept_row_count: usize,
    upstreams: Vec<String>,
}

fn truncations<'de, D: Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, QueryCut>, D::Error> {
    Ok(IndexMap::<String, Cut>::deserialize(deserializer)?
        .into_iter()
        .map(|(key, cut)| (key, QueryCut { query_name: cut.query_name, reason: cut.reason, kept_row_count: cut.kept_row_count, upstreams: cut.upstreams }))
        .collect())
}

fn variable_values<'de, D: Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, VariableValue>, D::Error> {
    IndexMap::<String, Value>::deserialize(deserializer)?
        .into_iter()
        .map(|(name, wire)| VariableValue::from_json(&wire).map(|value| (name.clone(), value)).map_err(|e| D::Error::custom(format!("variable {name}: {e}"))))
        .collect()
}

fn geo<'de, D: Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, GeoInput>, D::Error> {
    Map::<String, Value>::deserialize(deserializer)?
        .into_iter()
        .map(|(source, entry)| bind::geo_source::geo_input_of(source, entry).map_err(D::Error::custom))
        .collect()
}

fn instant<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
    let text = String::deserialize(deserializer)?;
    host::instant("clock", &text).map_err(D::Error::custom)
}

fn optional_instant<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Timestamp>, D::Error> {
    Option::<String>::deserialize(deserializer)?.map(|text| host::instant("clock", &text).map_err(D::Error::custom)).transpose()
}

/// The schemas of the fields whose Rust type is not the wire's.
#[cfg(feature = "schema")]
mod schema {
    use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
    use std::borrow::Cow;

    macro_rules! text_schema {
        ($name:ident, $title:literal, $($extra:tt)*) => {
            pub struct $name;
            impl JsonSchema for $name {
                fn schema_name() -> Cow<'static, str> {
                    $title.into()
                }
                fn json_schema(_: &mut SchemaGenerator) -> Schema {
                    json_schema!({ "type": "string", $($extra)* })
                }
            }
        };
    }

    text_schema!(Instant, "Instant", "format": "date-time");

    /// One query a limit cut short.
    #[derive(JsonSchema)]
    #[allow(dead_code)]
    pub struct Cut {
        query_name: String,
        reason: Reason,
        kept_row_count: usize,
        upstreams: Vec<String>,
    }

    #[derive(JsonSchema)]
    #[serde(rename_all = "snake_case")]
    #[allow(dead_code)]
    pub enum Reason {
        MaxRows,
        MaxResultBytes,
    }

    /// Where the host serves boards.
    #[derive(JsonSchema)]
    #[allow(dead_code)]
    pub struct Link {
        root: String,
        current_board_slug: String,
        origin: String,
        #[serde(default)]
        thumbnail_origin: String,
    }

    pub fn linked_legends(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "description": "`{public chart id: legend}`: each legend is `{\"kind\": \"rows\", \"rows\": <rows document, as `datasets` values>}`, `{\"kind\": \"over_cap\", \"cap\": n}` or `{\"kind\": \"refused\", \"refusal\": why, \"detail\": text}`.",
            "additionalProperties": {
                "oneOf": [
                    { "type": "object", "required": ["kind", "rows"], "properties": { "kind": { "const": "rows" }, "rows": { "type": "object", "required": ["rows", "schema"] } } },
                    { "type": "object", "required": ["kind", "cap"], "properties": { "kind": { "const": "over_cap" }, "cap": { "type": "integer" } } },
                    { "type": "object", "required": ["kind", "refusal"], "properties": { "kind": { "const": "refused" }, "refusal": { "enum": ["not_sql", "semantic_layer", "composes_cached_rows", "source_unreadable", "unwrappable", "read_failed"] }, "detail": { "type": ["string", "null"] } } }
                ]
            }
        })
    }

    pub fn datasets(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "description": "Each value is the rows document `_engine.load_rows` accepts: `rows` (one object per row, a cell the wire tags for a non-JSON value as `bind::rows::decode_cells` reads it), `schema` (`{column: declared type}`) and, when a limit cut the result short, `truncation` (`{\"reason\": \"max_rows\" | \"max_result_bytes\"}`).",
            "additionalProperties": {
                "type": "object",
                "required": ["rows", "schema"],
                "properties": {
                    "rows": { "type": "array", "items": { "type": "object" } },
                    "schema": {
                        "type": "object",
                        "description": "`{column: ColumnType.model_dump()}`: `kind`, `element` (a list's element type, else null) and `fields` (a struct's `[name, type]` pairs, else null).",
                        "additionalProperties": {
                            "type": "object",
                            "required": ["kind", "element", "fields"],
                            "properties": {
                                "kind": { "enum": ["string", "integer", "float", "decimal", "boolean", "date", "datetime", "datetime_tz", "time", "bytes", "json", "list", "struct"] },
                                "element": {},
                                "fields": {}
                            }
                        }
                    },
                    "truncation": { "type": "object", "required": ["reason"], "properties": { "reason": { "enum": ["max_rows", "max_result_bytes"] } } }
                }
            }
        })
    }

    pub fn geo(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "additionalProperties": {
                "type": "object",
                "required": ["url", "format_type", "join_key", "key_format", "key_examples", "source_name", "document"],
                "properties": {
                    "url": { "type": "string" },
                    "format_type": { "enum": ["topojson", "geojson", "json"] },
                    "feature": { "type": "string" },
                    "property": { "type": "string" },
                    "join_key": { "type": "string" },
                    "key_format": { "type": "string" },
                    "key_examples": { "type": "array", "items": { "type": "string" } },
                    "source_name": { "type": "string" },
                    "projection": {},
                    "document": { "type": "string" }
                },
                "additionalProperties": false
            }
        })
    }
}
