//! The one recipe from a `normalize::CompiledBoard` to the engine's inputs: the board, each
//! placement's total family style and the scopes layout reads. The Python host calls it through
//! `_engine.render_board`, and the engine's tests call it too, so what they prove is what the Python host runs.

use bind::context::Context;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use bind::board::ChartStyles;
use board_model::board::{Board, BoardBody};
use board_model::facet::FormatName;
use board_model::query::Query;
use board_model::ids::BoardId;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use layout::board::assemble::StylePatch;
use model_core::Resolved;

use bind::run::{RenderEnv, RunResult};
use column_types::Dataset;
use board_model::ids::ChartId;
use board_model::variable_value::VariableValue;
use indexmap::IndexMap;
use serde_json::{json, Value};

use crate::EngineFacts;

pub const DOCS_SITE: &str = "https://docs.dbtcharts.com";

/// What layout reads of a compiled board, and each placement's total family style, which bind and
/// the slots read.
pub struct Facts {
    pub root: BoardId,
    /// What layout reads: the root scope's cascade with every leaf set.
    pub style: StylePatch,
    /// What each nested board lays out and draws with, by the board's id.
    pub nested: BTreeMap<BoardId, StylePatch>,
    pub styles: ChartStyles,
    /// The body of the root's `<style>`: empty when the caller draws the page's chrome and CSS.
    pub stylesheet: String,
    /// How the page's background and overlays are painted: the board's own, no overlay, until the host sets it.
    pub chrome: crate::Chrome,
    /// The text being edited, when the render is for [`crate::text_edit`].
    pub edited_text: Option<String>,
}

/// The board, its placements' styles, the root's resolved style and each nested board's style by its id.
pub type Prepared = (
    Board,
    ChartStyles,
    Resolved<Style>,
    BTreeMap<BoardId, StylePatch>,
);

/// What the compiled board's cascade decides about each chart, by public chart id, with no data
/// (`bind::board::chart_facts`).
pub fn chart_facts(
    compiled: &normalize::CompiledBoard,
) -> Result<bind::board::FactsReport, Diagnostic> {
    bind::board::chart_facts(&board_of(compiled)?, &crate::chart_styles(compiled)?)
}

/// The total [`Board`] of `compiled`.
pub fn board_of(compiled: &normalize::CompiledBoard) -> Result<Board, Diagnostic> {
    let mut board = compiled.board().map_err(|e| diag::err_internal(format!("{e:?}")))?.clone();
    // A section draws from the container that places it, so the root's `details` changes nothing.
    board.body.details = None;
    Ok(board)
}

/// `board` with each query's `formats:` widened by `derived`, `{plan key: {column: format}}`: the formats the
/// host read off the dbt columns each query selects. A column the query authors keeps its own format. `None`
/// when `derived` names no query, so the caller's board stands.
pub fn widened(board: &Board, derived: &IndexMap<String, IndexMap<String, String>>) -> Result<Option<Board>, String> {
    if derived.is_empty() {
        return Ok(None);
    }
    let mut widened = board.clone();
    for (key, columns) in derived {
        let query = widened.body.queries.get_mut(key).ok_or_else(|| format!("derived_formats: no query {key}"))?;
        let formats = match query {
            Query::Sql(q) => &mut q.base.formats,
            Query::Values(q) => &mut q.base.formats,
            Query::Schema(q) => &mut q.base.formats,
        };
        for (column, format) in columns {
            let name = FormatName::try_from(format.as_str()).map_err(|e| format!("derived_formats: query {key}: column {column}: {e}"))?;
            formats.entry(column.clone()).or_insert(name);
        }
    }
    Ok(Some(widened))
}

/// `compiled`'s board and the style scopes layout reads: everything a render needs of the compile
/// but the run's own variables, which are the caller's (`plan`'s).
pub fn prepare(compiled: &normalize::CompiledBoard) -> Result<Prepared, Diagnostic> {
    let board = board_of(compiled)?;
    // `EngineFacts::style` is asked by body, and the compiled scopes are keyed by position.
    let mut nested = BTreeMap::new();
    for (at, id) in &compiled.structure.layout.board_ids {
        let Some(scope) = compiled.nested.get(at.as_str()) else {
            continue;
        };
        let id = BoardId::try_from(id.clone()).map_err(|e| diag::err_internal(format!("{e:?}")))?;
        nested.insert(id, (*scope.inherited).clone());
    }
    let styles = crate::chart_styles(compiled)?;
    Ok((board, styles, compiled.style.clone(), nested))
}

/// What the engine derives from one compile and every call on that compile shares: the total board
/// and the placements' styles, each built on its first use and then handed out as the same value.
/// Pair it with the one [`normalize::CompiledBoard`] it is asked about.
#[derive(Default)]
pub struct Derived {
    board: OnceLock<Result<Arc<Board>, Diagnostic>>,
    styles: OnceLock<Result<Arc<ChartStyles>, Diagnostic>>,
}

impl Derived {
    pub fn board(&self, compiled: &normalize::CompiledBoard) -> Result<Arc<Board>, Diagnostic> {
        self.board.get_or_init(|| board_of(compiled).map(Arc::new)).clone()
    }

    pub fn styles(&self, compiled: &normalize::CompiledBoard) -> Result<Arc<ChartStyles>, Diagnostic> {
        self.styles.get_or_init(|| crate::chart_styles(compiled).map(Arc::new)).clone()
    }

    /// The host facts: normalize's, with what only the engine reads: the number locale (`bind`'s
    /// `NumberLocale` as its wire JSON) and each chart's positional channel shapes.
    pub fn host_facts(&self, compiled: &normalize::CompiledBoard) -> Result<normalize::host_facts::HostFacts, Diagnostic> {
        let board = self.board(compiled)?;
        let number = bind::context::number_locale(board.regional.as_ref())?;
        let format_locale = serde_json::to_string(&number).map_err(|e| diag::err_internal(e.to_string()))?;
        let mut facts = compiled.host_facts(format_locale)?;
        positional(&mut facts, compiled, &board);
        Ok(facts)
    }
}

/// Each chart's positional channel shapes, which only the engine's board knows.
fn positional(facts: &mut normalize::host_facts::HostFacts, compiled: &normalize::CompiledBoard, board: &Board) {
    let public: BTreeMap<&str, &str> = compiled.structure.index.public_ids.iter().map(|(id, public)| (id.as_ref(), public.as_str())).collect();
    for (key, chart) in &board.body.charts {
        let shown = public.get(key.as_str()).copied().unwrap_or(key.as_str());
        if let Some(placed) = facts.charts.get_mut(shown) {
            placed.positional_channels = bind::positional::positional_channels(chart);
        }
    }
}

impl Facts {
    pub fn of(
        board: &Board,
        styles: ChartStyles,
        resolved: &Resolved<Style>,
        nested: BTreeMap<BoardId, StylePatch>,
        stylesheet: String,
    ) -> Self {
        Facts {
            root: board.body.id.clone(),
            style: (*resolved.inherited).clone(),
            nested,
            styles,
            stylesheet,
            chrome: crate::Chrome::own(),
            edited_text: None,
        }
    }
}

impl EngineFacts for Facts {
    fn style(&self, body: &BoardBody) -> Result<&StylePatch, Diagnostic> {
        if body.id == self.root {
            return Ok(&self.style);
        }
        self.nested.get(&body.id).ok_or_else(|| {
            diag::err_internal(format!(
                "no resolved style for the nested board {}",
                body.id
            ))
        })
    }
    fn pane_style(&self, pane: &BoardId) -> Result<&StylePatch, Diagnostic> {
        self.nested
            .get(pane)
            .ok_or_else(|| diag::err_internal(format!("no resolved style for the tab {pane}")))
    }
    fn docs_site(&self) -> &str {
        DOCS_SITE
    }
    fn stylesheet(&self) -> &str {
        &self.stylesheet
    }
    fn edited_text(&self) -> Option<&str> {
        self.edited_text.as_deref()
    }
    fn chrome(&self) -> &crate::Chrome {
        &self.chrome
    }
}

/// The execute error `error` (`code`, `fields`, a host's `hint`, and `query_name` when a query failed): the
/// registered code and its fields, over the `query_name` and, for the error card of a chart, the `chart_id` the
/// host stamps on it. An error with no `query_name` is a chart-local failure (an unknown font or color token),
/// which has no query to name.
pub fn failure(error: &Value, chart: Option<&str>) -> Result<Diagnostic, String> {
    let id = error["code"]
        .as_str()
        .ok_or("an execute error has no code")?;
    let code =
        diagnostic::codes::lookup(id).ok_or_else(|| format!("{id} is not a registered code"))?;
    let fields = error["fields"]
        .as_object()
        .ok_or_else(|| format!("{id}: the error's fields are not an object"))?;
    let template = code.params.iter().map(|k| {
        fields
            .get(*k)
            .map(|v| (*k, v.clone()))
            .ok_or_else(|| format!("{id}: no field {k}"))
    });
    let diagnostic = Diagnostic::new(code, template.collect::<Result<Vec<_>, _>>()?);
    // `query_name` and `chart_id` are stamped below; any other field the code does not register is
    // refused, because a diagnostic's param names are `'static`.
    if let Some(extra) = fields.keys().find(|k| {
        !code.params.contains(&k.as_str()) && !matches!(k.as_str(), "query_name" | "chart_id")
    }) {
        return Err(format!(
            "{id}: the error carries the field {extra}, which the code does not register"
        ));
    }
    let diagnostic = match error.get("operation") {
        None => diagnostic,
        Some(Value::String(name)) => {
            let operation = diagnostic::Operation::parse(name).ok_or_else(|| format!("{id}: {name} is not an operation"))?;
            if code.params != ["detail"] {
                return Err(format!("{id}: an operation's text leads its detail, and the code has other fields"));
            }
            diagnostic.during(operation)
        }
        Some(other) => return Err(format!("{id}: operation is not a string: {other}")),
    };
    // A note the host appended past the code's words is the card's hint, set before a sink param generates one.
    let diagnostic = match error.get("hint") {
        None => diagnostic,
        Some(Value::String(hint)) => diagnostic.with_hint(hint.as_str()),
        Some(other) => return Err(format!("{id}: hint is not a string: {other}")),
    };
    let diagnostic = match chart {
        Some(chart) => diagnostic.with_sink_param("chart_id", json!(chart)),
        None => diagnostic,
    };
    match error.get("query_name") {
        None => Ok(diagnostic),
        Some(Value::String(query_name)) => Ok(diagnostic.with_sink_param("query_name", json!(query_name))),
        Some(other) => Err(format!("{id}: query_name is not a string: {other}")),
    }
}

/// The board's charts by the public id the host names them by; an inline chart's id is its position.
fn by_public(compiled: &normalize::CompiledBoard) -> BTreeMap<String, ChartId> {
    compiled.structure.index.public_ids.iter().map(|(id, public)| (public.clone(), id.clone())).collect()
}

/// `errors` (`{chart id: execute error}`) by the board's own chart ids, each decoded by [`failure`].
fn decoded_errors(by_public: &BTreeMap<String, ChartId>, errors: &serde_json::Map<String, Value>) -> Result<IndexMap<ChartId, Diagnostic>, String> {
    errors
        .iter()
        .map(|(chart, error)| {
            let id = by_public.get(chart).ok_or_else(|| format!("chart_errors: the board has no chart {chart}"))?;
            Ok((id.clone(), failure(error, Some(chart))?))
        })
        .collect()
}

pub use jiff::Timestamp;

/// `text` (RFC 3339) as the instant `name` names, or the host's bug.
pub fn instant(name: &str, text: &str) -> Result<Timestamp, String> {
    text.parse().map_err(|e| format!("{name}: {e}"))
}

/// What the host measured about one render, typed: `datasets` is `{plan key: Dataset}` (the keys of the plan's
/// `queries`, which name `compiled`'s queries in `board`), `default_datasets` the same for the queries a colored chart reads
/// under the board's variable defaults, which rank the category colors (empty when the render runs under them), `truncations` `{plan key: cut}` the queries a limit cut short, `chart_errors`
/// `{chart id: execute error}` (see [`failure`]), `link_facts` what the host found for each chart's automatic link on a `links.auto` board
/// ([`crate::auto_link::LinkFacts`]; the engine decides, `RunResult::automatic_links`), `x_date_ranges` the date range each query column is proven filtered to
/// (`RunResult::x_date_ranges`), `variables` the values `plan` returned, `presets` `plan`'s
/// `variables.presets` and `overridden` the names the caller set, `derived_formats` `{plan key: {column: format}}` the formats the
/// host read off the dbt columns each query selects (see [`widened`]), `preset_windows` each daterange preset's `[start, end]` today, `geo` the
/// geo sources the board's maps draw, by the source a chart names ([`bind::geo_source::geo_inputs`]), and
/// the rest as [`RenderEnv`] and [`RunResult`] hold them.
#[derive(Clone)]
pub struct RunFacts {
    pub focused_item: Option<usize>,
    pub datasets: IndexMap<String, Dataset>,
    pub truncations: IndexMap<String, column_types::QueryCut>,
    pub default_datasets: IndexMap<String, Dataset>,
    pub linked_legends: IndexMap<String, bind::run::LinkedLegend>,
    pub chart_errors: serde_json::Map<String, Value>,
    pub link_facts: IndexMap<String, crate::auto_link::LinkFacts>,
    pub x_date_ranges: IndexMap<String, IndexMap<String, [String; 2]>>,
    pub variables: IndexMap<String, VariableValue>,
    pub presets: IndexMap<String, String>,
    pub overridden: Vec<String>,
    pub derived_formats: IndexMap<String, IndexMap<String, String>>,
    /// Plain-text descriptions proven to pass through each query unchanged, by plan key and output column.
    pub derived_descriptions: IndexMap<String, IndexMap<String, String>>,
    pub geo: IndexMap<String, bind::geo_source::GeoInput>,
    pub images: bind::run::Images,
    pub image_failures: BTreeMap<String, String>,
    pub query_errors: serde_json::Map<String, Value>,
    pub listings: IndexMap<String, bind::run::TextListings>,
    pub builtins: serde_json::Map<String, Value>,
    pub env: RenderEnv,
}

impl RunFacts {
    /// A run that rendered at `rendered_at` and holds nothing else: no data, no variables and no host facilities, with an unlimited
    /// template output budget.
    pub fn new(rendered_at: jiff::Timestamp) -> Self {
        Self {
            focused_item: None,
            datasets: IndexMap::new(),
            truncations: IndexMap::new(),
            default_datasets: IndexMap::new(),
            linked_legends: IndexMap::new(),
            chart_errors: serde_json::Map::new(),
            link_facts: IndexMap::new(),
            x_date_ranges: IndexMap::new(),
            variables: IndexMap::new(),
            presets: IndexMap::new(),
            overridden: Vec::new(),
            derived_formats: IndexMap::new(),
            derived_descriptions: IndexMap::new(),
            geo: IndexMap::new(),
            images: BTreeMap::new(),
            image_failures: BTreeMap::new(),
            query_errors: serde_json::Map::new(),
            listings: IndexMap::new(),
            builtins: serde_json::Map::new(),
            env: RenderEnv {
                rendered_at,
                data_as_of: None,
                link_context: None,
                page_runtime: false,
                interactive_controls: false,
                template_output_bytes: u64::MAX,
                template_consumed: 0, template_spent: Default::default(), template_ledger: Default::default(),
                // A board's render draws each chart over its own query's rows, and never asks for
                // placeholders.
                is_placeholder: false,
            },
        }
    }
}

/// Each chart whose channel names a column its query's rows lack, by the board's own chart id: the host fails that chart alone, as an
/// error card (`ERR-CHART-COLUMN-NOT-IN-RESULT`). A column is named as the rows spell it, so a case-only difference matches, and a
/// reference two columns fold alike to is the chart's own bind error. Rows with no columns (zero rows) pass: the zero-row warning owns
/// them. A table, a KPI and a custom chart name a missing column themselves, and a chart whose rows are absent (its query failed) is
/// its query error's.
fn missing_columns(compiled: &normalize::CompiledBoard, datasets: &IndexMap<String, Dataset>) -> Result<IndexMap<ChartId, Diagnostic>, String> {
    let facts = compiled.structure.host_facts().map_err(|e| format!("{e:?}"))?;
    let by_public = by_public(compiled);
    let columns = |query: &str| {
        datasets.get(query).map(|dataset| {
            let mut found: Vec<&str> = dataset.rows.iter().flat_map(|row| row.keys().map(String::as_str)).collect();
            found.sort_unstable();
            found.dedup();
            found
        })
    };
    let mut missing = IndexMap::new();
    for (public, refs) in &facts.column_refs {
        let Some(_) = facts.charts.get(public).filter(|chart| chart.query.is_some() && !matches!(chart.family.as_str(), "custom" | "kpi" | "table")) else { continue };
        let Some(read) = refs.iter().map(|(query, channel, column)| Some((query, channel, column, columns(query)?))).collect::<Option<Vec<_>>>() else { continue };
        for (query, channel, column, available) in read {
            match bind::column_refs::match_column(column, &available, "") {
                Ok(None) if !available.is_empty() => {
                    let id = by_public.get(public).ok_or_else(|| format!("column_refs: the board has no chart {public}"))?;
                    let error = diag::err_chart_column_not_in_result(public.as_str(), channel.as_str(), column.as_str(), query.as_str(), available);
                    missing.insert(id.clone(), error.with_sink_param("chart_id", json!(public)));
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    Ok(missing)
}

/// `facts` as the run `compiled`'s board draws over. A dataset or chart error naming nothing of the board is the host's bug.
pub fn run_result(compiled: &normalize::CompiledBoard, board: &Board, mut facts: RunFacts) -> Result<RunResult, String> {
    let queries = |what: &str, datasets: IndexMap<String, Dataset>| -> Result<IndexMap<_, _>, String> {
        datasets
            .into_iter()
            .map(|(id, dataset)| {
                if !board.body.queries.contains_key(&id) {
                    return Err(format!("{what} {id}: the board has no query with that plan key"));
                }
                let query = normalize::sql::query_id(&id, &compiled.structure.file).map_err(|e| format!("{what} {id}: {e:?}"))?;
                Ok((query, dataset))
            })
            .collect()
    };
    // A chart whose own style does not fold (an unknown font or color token) fails before its query runs: resolve
    // raises it ahead of any execute error.
    let mut chart_errors = missing_columns(compiled, &facts.datasets)?;
    chart_errors.extend(decoded_errors(&by_public(compiled), &facts.chart_errors)?);
    chart_errors.extend(compiled.chart_failures.clone());
    let link_facts = std::mem::take(&mut facts.link_facts);
    let mut run = RunResult {
        focused_item: facts.focused_item,
        datasets: queries("dataset", facts.datasets)?,
        truncations: facts
            .truncations
            .into_iter()
            .map(|(key, cut)| {
                if !board.body.queries.contains_key(&key) {
                    return Err(format!("truncation {key}: the board has no query with that plan key"));
                }
                Ok((normalize::sql::query_id(&key, &compiled.structure.file).map_err(|e| format!("truncation {key}: {e:?}"))?, cut))
            })
            .collect::<Result<_, String>>()?,
        default_datasets: queries("default dataset", facts.default_datasets)?,
        derived_descriptions: facts.derived_descriptions.into_iter().map(|(key, columns)| {
            if !board.body.queries.contains_key(&key) {
                return Err(format!("column descriptions {key}: the board has no query with that plan key"));
            }
            Ok((normalize::sql::query_id(&key, &compiled.structure.file).map_err(|e| format!("column descriptions {key}: {e:?}"))?, columns))
        }).collect::<Result<_, String>>()?,
        linked_legends: facts.linked_legends,
        variables: facts.variables,
        presets: facts.presets,
        overridden: facts.overridden.into_iter().collect::<BTreeSet<_>>(),
        chart_errors,
        empty_filters: IndexMap::new(),
        automatic_links: IndexMap::new(),
        x_date_ranges: facts
            .x_date_ranges
            .into_iter()
            .map(|(key, columns)| {
                if !board.body.queries.contains_key(&key) {
                    return Err(format!("x date range {key}: the board has no query with that plan key"));
                }
                Ok((normalize::sql::query_id(&key, &compiled.structure.file).map_err(|e| format!("x date range {key}: {e:?}"))?, columns))
            })
            .collect::<Result<_, String>>()?,
        fk_column_links: IndexMap::new(),
        geo: facts.geo,
        images: facts.images,
        image_failures: facts.image_failures,
        query_errors: facts
            .query_errors
            .into_iter()
            .map(|(key, error)| {
                if !board.body.queries.contains_key(&key) {
                    return Err(format!("query error {key}: the board has no query with that plan key"));
                }
                Ok((normalize::sql::query_id(&key, &compiled.structure.file).map_err(|e| format!("query error {key}: {e:?}"))?, failure(&error, None)?))
            })
            .collect::<Result<_, String>>()?,
        listings: facts
            .listings
            .into_iter()
            .map(|(board, listings)| {
                if !compiled.structure.layout.board_ids.values().any(|id| *id == board) {
                    return Err(format!("listings {board}: the board has no board with that id"));
                }
                Ok((board_model::ids::BoardId::try_from(board.clone()).map_err(|e| format!("listings {board}: {e}"))?, listings))
            })
            .collect::<Result<_, String>>()?,
        builtins: facts.builtins,
        preset_windows: BTreeMap::new(),
        env: facts.env,
    };
    // The filters' words are the board's language and time locale's.
    let scope = crate::scope::of(board.regional.as_ref()).map_err(|e| format!("empty filters: {e:?}"))?;
    let context = Context::of(board.regional.as_ref()).map_err(|e| format!("empty filters: {e:?}"))?;
    let mut host = compiled.host_facts(String::new()).map_err(|e| format!("run facts: {e:?}"))?;
    positional(&mut host, compiled, board);
    let document = compiled.document().map_err(|e| format!("run facts: {e:?}"))?;
    run.empty_filters = scope.within(|| empty_filters(&context, compiled, board, &host, &document, &run))?;
    run.preset_windows = preset_windows(board, &host, &document, &run)?;
    let links = auto_links(compiled, &host, &document, &run, &link_facts)?;
    run.automatic_links = links.automatic;
    run.fk_column_links = links.fk_columns;
    let by_public = by_public(compiled);
    run.chart_errors.extend(decoded_errors(&by_public, &links.failed)?);
    for (chart, error) in links.ambiguous {
        run.chart_errors.insert(by_public.get(&chart).cloned().ok_or_else(|| format!("auto links: the board has no chart {chart}"))?, error);
    }
    Ok(run)
}

/// Each daterange preset a live menu lists, or a range holds, with the window it resolves to today (`[start, end]` ISO dates, an
/// open end `""`): the date math a runtime does not do. Empty for a host that opens no menu.
fn preset_windows(board: &Board, host: &normalize::host_facts::HostFacts, document: &normalize::document::Document, run: &RunResult) -> Result<BTreeMap<String, [String; 2]>, String> {
    if !run.env.interactive_controls {
        return Ok(BTreeMap::new());
    }
    let clock = crate::plan::clock(board, run.env.rendered_at.as_second()).map_err(|e| format!("preset windows: {e:?}"))?;
    let mut names: BTreeSet<&str> = run.presets.values().map(String::as_str).collect();
    for variable in &host.variables {
        names.extend(variable.presets.as_ref().unwrap_or(&document.variable_presets).iter().map(String::as_str));
    }
    let (year, month, day) = clock.today;
    let today = jiff::civil::Date::new(year as i16, month as i8, day as i8).map_err(|e| format!("preset windows: {e}"))?;
    names
        .into_iter()
        .map(|name| {
            let preset = board_model::preset::parse(name).ok_or_else(|| format!("preset windows: {name} is outside the preset grammar"))?;
            let (start, end) = normalize::daterange::window(preset, today, i64::from(clock.fiscal_start_month), i64::from(clock.week_start)).map_err(|e| format!("preset windows: {name}: {e}"))?;
            Ok((name.to_string(), [start, end].map(|end| end.map_or_else(String::new, |d| d.to_string()))))
        })
        .collect()
}

/// The automatic links and foreign-key drills of the board's charts over `link_facts`, which the host gathered for a
/// `links.auto` board ([`crate::auto_link::decide`]).
fn auto_links(compiled: &normalize::CompiledBoard, host: &normalize::host_facts::HostFacts, document: &normalize::document::Document, run: &RunResult, link_facts: &IndexMap<String, crate::auto_link::LinkFacts>) -> Result<crate::auto_link::Links, String> {
    let by_public = by_public(compiled);
    let key_of = |name: &str| host.queries.iter().find(|(_, query)| query.name == name).map(|(key, _)| key.as_str());
    let encoding = |id: &str, channel: &str| document.charts.iter().find(|chart| chart.id == id).and_then(|chart| chart.encoding.get(channel)).and_then(Value::as_str);
    let mut charts = Vec::new();
    for (id, chart) in &host.charts {
        let rows = match chart.query.as_deref().and_then(key_of) {
            Some(key) => {
                let query = normalize::sql::query_id(key, &compiled.structure.file).map_err(|e| format!("auto links: query {key}: {e:?}"))?;
                run.datasets.get(&query)
            }
            None => None,
        };
        let failed = by_public.get(id).is_some_and(|chart| run.chart_errors.contains_key(chart));
        let unbound = host.unbound_charts.iter().any(|u| u.chart == *id);
        charts.push(crate::auto_link::Chart {
            id,
            family: &chart.family,
            unauthored: chart.link.is_null(),
            rows: rows.filter(|_| !failed),
            x: encoding(id, "x"),
            color: encoding(id, "color"),
            positional: unbound.then_some(&chart.positional_channels),
        });
    }
    Ok(crate::auto_link::decide(host.links_auto, &charts, link_facts))
}

/// For each chart, by its public id, the filters that reach it and hold a value: each variable its query or text reads that is not
/// at its default, as the variable bar's label and the text it displays (`bind::variables::filter_text`), in declaration order.
fn empty_filters(context: &Context, compiled: &normalize::CompiledBoard, board: &Board, host: &normalize::host_facts::HostFacts, document: &normalize::document::Document, run: &RunResult) -> Result<IndexMap<String, Vec<(String, String)>>, String> {
    let variables: BTreeMap<&str, &board_model::variable::Variable> = board.body.declared_variables().into_iter().collect();
    let depended: BTreeSet<&str> = document.charts.iter().flat_map(|chart| chart.variable_dependencies.iter().map(String::as_str)).collect();
    let queries = crate::styles::root_queries(compiled).map_err(|e| format!("empty filters: {e:?}"))?;
    let mut held: Vec<(&str, String, String)> = Vec::new();
    for variable in &host.variables {
        let Some(declaration) = variables.get(variable.name.as_str()).filter(|_| depended.contains(variable.name.as_str())) else { continue };
        if let Some(text) = bind::variables::filter_text(context, &variable.name, declaration, compiled.structure.index.input_auto_detected.contains(&variable.name), run, &queries).map_err(|e| format!("empty filters: variable {}: {e:?}", variable.name))? {
            held.push((variable.name.as_str(), variable.display_label.clone(), text));
        }
    }
    let mut filters = IndexMap::new();
    for chart in &document.charts {
        let reached: Vec<(String, String)> = held
            .iter()
            .filter(|(name, _, _)| chart.variable_dependencies.iter().any(|dependency| dependency == name))
            .map(|(_, label, text)| (label.clone(), text.clone()))
            .collect();
        if !reached.is_empty() {
            filters.insert(chart.id.clone(), reached);
        }
    }
    Ok(filters)
}

/// `run.presets` against the board's declarations: a name that is not a declared daterange, or an
/// id outside the preset grammar, is the host's bug (`ERR-INTERNAL`).
pub fn check_presets(board: &Board, run: &RunResult) -> Result<(), Diagnostic> {
    normalize::values::check_presets(board.body.declared_variables(), &run.presets).map_err(diag::err_internal)
}

/// Each drawn chart's own `<svg>`, printed: the one nested in the chart's `data-chart-id` wrapper,
/// keyed as `Report.boxes` is (`id`, then `id#2` for a second placement). A chart the board draws
/// inline, with no nested `<svg>` (a table, a kpi, an error card), has no entry.
pub fn chart_svgs(nodes: &[scene::Node]) -> Vec<(String, String)> {
    fn nested_svg(node: &scene::Node) -> Option<&scene::Node> {
        if matches!(node.shape, scene::Shape::Svg { .. }) {
            return Some(node);
        }
        node.children().iter().find_map(nested_svg)
    }
    fn visit(node: &scene::Node, placed: &mut BTreeMap<String, usize>, out: &mut Vec<(String, String)>) {
        if let Some(id) = node.attrs.get("data-chart-id") {
            let n = placed.entry(id.to_string()).or_default();
            *n += 1;
            if let Some(svg) = nested_svg(node) {
                out.push((if *n == 1 { id.to_string() } else { format!("{id}#{n}") }, print::print(std::slice::from_ref(svg))));
            }
            return;
        }
        node.children().iter().for_each(|child| visit(child, placed, out));
    }
    let (mut placed, mut out) = (BTreeMap::new(), Vec::new());
    nodes.iter().for_each(|node| visit(node, &mut placed, &mut out));
    out
}
