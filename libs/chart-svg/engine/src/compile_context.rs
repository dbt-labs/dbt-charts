//! Every host argument of a compile besides the files and the board's path, as one wire document: [`CompileContext`]. A host that holds the
//! project's answers rather than the project (the browser) compiles over a [`normalize::RecordedFiles`] and the recorded SQL analyses in
//! [`CompileContext::sql`]; a request the record does not hold is the refusal `ERR-SQL-NOT-RECORDED`. The committed schema is
//! `tests/fixtures/wire/compile_context.schema.json`.
//!
//! The keys are the keyword arguments of `_engine.compile` (`boards_root`, `today`, ...). A source's declaration is the object the project
//! holds, where `_engine.compile` takes its JSON text.

use std::collections::BTreeMap;

use board_model::board::HtmlPolicy;
use board_model::cache::{CacheLayer, CacheTtl};
use board_model::sql_wire::Replay;
use indexmap::IndexMap;
use normalize::{CompiledBoard, HostInputs, ProjectFiles, SourceRegistry, SourceZone};
use project::ProjectPath;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CompileContext {
    /// Where a plain board name in `extends:` is looked up (`"."` is the project root).
    pub boards_root: String,
    /// `YYYY-MM-DD`: the day the compile dates its migrations and presets on.
    pub today: String,
    /// The built-in theme a board uses when neither it nor a `meta.yml` names one.
    pub default_theme: String,
    /// The tier the host pins in its environment; absent when it pins none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<HtmlPolicyName>"))]
    pub html_policy_ceiling: Option<String>,
    /// The project's declared sources, `{name: declaration}`.
    pub sources: IndexMap<String, Value>,
    /// The dbt profile's source, which a query naming none runs on.
    pub implicit_source: Option<String>,
    /// The project's `cache:` block, the root of every query's cache cascade.
    pub cache_root: Cache,
    /// The `cache:` layer each declared source authors, by source name.
    pub source_caches: BTreeMap<String, Cache>,
    /// The sources the host parsed and whose type has a dialect, `{name: zone}`.
    pub zones: BTreeMap<String, Zone>,
    /// The SQL analyses the host recorded for this compile.
    pub sql: Vec<SqlExchange>,
    /// The user named the board file directly, not by walking a directory.
    pub named: bool,
    pub markdown_metadata_table: bool,
    /// What the host renders alone, if not the whole board; absent for the whole board.
    #[serde(default)]
    pub focus: Option<Focus>,
}

/// A `cache:` layer as the host sends it, each part absent when the scope does not author it. The host validated the ttl.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Cache {
    pub enabled: Option<bool>,
    /// `forever` or a duration as written.
    pub ttl: Option<String>,
    pub prefetch: Option<bool>,
}

impl Cache {
    pub fn layer(&self) -> CacheLayer {
        CacheLayer {
            enabled: self.enabled,
            ttl: self.ttl.as_ref().map(|ttl| match ttl.as_str() {
                "forever" => CacheTtl::Forever,
                duration => CacheTtl::Duration(duration.to_string()),
            }),
            prefetch: self.prefetch,
            ..CacheLayer::default()
        }
    }
}

/// A source's type and its authored time zone.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub adapter_type: String,
    pub authored: Option<String>,
}

/// One SQL request the compile asked its host and the outcome the host answered, in the wire forms of `board_model::sql_wire::{request, outcome}`.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SqlExchange {
    pub request: SqlRequest,
    /// `{"kind": "analyzed", "analysis": {...}}` or `{"kind": "parse_error", "message": ..., "position": {...}}`.
    #[cfg_attr(feature = "schema", schemars(with = "Value"))]
    pub outcome: Value,
}

/// One SQL query as the host asked about it: exactly the authored text, Jinja intact.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SqlRequest {
    pub sql: String,
    pub setup_sql: Option<String>,
    pub source: Option<String>,
    pub dialect: Option<String>,
}

/// The part of a board a host renders alone: one chart, or one top-level layout item (a markdown fence).
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Focus {
    Chart { name: String },
    Item { index: usize },
}

#[cfg(feature = "schema")]
#[derive(schemars::JsonSchema)]
#[allow(dead_code)]
enum HtmlPolicyName {
    #[serde(rename = "none")]
    Escaped,
    #[serde(rename = "safe_subset")]
    SafeSubset,
    #[serde(rename = "trusted_raw")]
    TrustedRaw,
}

impl CompileContext {
    /// The day the compile runs on.
    pub fn today(&self) -> Result<migrate::Date, String> {
        migrate::parse_date(&self.today).ok_or_else(|| "today must be YYYY-MM-DD".to_string())
    }

    /// The board at `path`, compiled over `files` with the analyses this context recorded. The outer error is a context the engine cannot read.
    pub fn compile(&self, files: &dyn ProjectFiles, path: &ProjectPath) -> Result<Result<CompiledBoard, Box<normalize::compile::Refusal>>, String> {
        let exchanges = self
            .sql
            .iter()
            .map(|exchange| {
                let request = &exchange.request;
                (json!({"sql": request.sql, "setup_sql": request.setup_sql, "source": request.source, "dialect": request.dialect}), exchange.outcome.clone())
            })
            .collect::<Vec<_>>();
        let sql = Replay::from_wire(&exchanges)?;
        let sources = SourceRegistry::declared(self.sources.clone())
            .with_implicit(self.implicit_source.clone())
            .with_zones(self.zones.iter().map(|(name, zone)| (name.clone(), SourceZone::new(zone.adapter_type.clone(), zone.authored.as_deref()))));
        let cache_root = self.cache_root.layer();
        let source_caches: BTreeMap<String, CacheLayer> = self.source_caches.iter().map(|(name, cache)| (name.clone(), cache.layer())).collect();
        let host = HostInputs {
            boards_root: &self.boards_root,
            today: self.today()?,
            default_theme: &self.default_theme,
            html_policy_ceiling: self.html_policy_ceiling.as_deref().map(HtmlPolicy::try_from).transpose()?,
            sql: &sql,
            sources: &sources,
            cache_root: &cache_root,
            source_caches: &source_caches,
            named: self.named,
            markdown_metadata_table: self.markdown_metadata_table,
            focus: self.focus.as_ref().map(|focus| match focus {
                Focus::Chart { name } => normalize::Focus::Chart(name),
                Focus::Item { index } => normalize::Focus::Item(*index),
            }),
            expression_values: None,
        };
        Ok(normalize::compile_or_refuse(files, path, &host))
    }
}
