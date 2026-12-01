//! What execute hands render: the datasets, variables, chart errors and ambient inputs of one
//! run. Its wire form (serde, version) comes with the host that sends it.

use board_model::ids::{BoardId, ChartId, QueryId};
use column_types::Dataset;
use diagnostic::{diag, refuse, Diagnostic};
use serde_json::json;
use indexmap::IndexMap;
use std::collections::{BTreeMap, BTreeSet};

/// The project images a board's markdown writes, by the reference it writes, each as the `data:` URI its host
/// read from the project (`image_assets.resolve_image_ref`): the engine reads no files, and a reference
/// the host did not supply is refused by name where it is drawn.
pub type Images = BTreeMap<String, String>;

/// One `glob_boards` row: a board's link path and its own labels (`BoardListing`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardListing {
    pub path: String,
    pub title: String,
    pub notes: String,
    pub tags: Vec<String>,
}

/// One `glob_folders` row: a folder holding at least one board (`FolderListing`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderListing {
    pub path: String,
    pub name: String,
    pub title: String,
}

/// What one board's text listing calls return, keyed by the literal pattern each call writes (`TextListings`).
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextListings {
    pub boards: IndexMap<String, Vec<BoardListing>>,
    pub folders: IndexMap<String, Vec<FolderListing>>,
}

/// The run of a board's queries under one variable state.
#[derive(Debug, Clone)]
pub struct RunResult {
    /// The top-level layout item the host drew alone (a markdown fence): the board holds only it, and its authored path still
    /// names the position it was written at.
    pub focused_item: Option<usize>,
    /// Each executed query's rows and declared column types. A query from an imported
    /// file has its own id, so same-named queries of two files never collide.
    pub datasets: IndexMap<QueryId, Dataset>,
    /// The queries a row or byte limit cut short, with what the host's ledger knows of each: a chart reading one warns
    /// (`WARN-QUERY-RESULT-TRUNCATED`), and one no chart reads (a cache-ref upstream) warns for itself. Run input, not the
    /// dataset's own `truncation`, which only a table's pager reads.
    pub truncations: IndexMap<QueryId, column_types::QueryCut>,
    /// The rows of the queries a colored chart reads under the board's variable defaults, which rank the category colors so
    /// a filter never reshuffles them (`plan_board_category_colors`'s `default_view`). A query it holds none for, or no
    /// default view at all (the render runs under the defaults), ranks from the rows it draws.
    pub default_datasets: IndexMap<QueryId, Dataset>,
    /// The resolved variable values, as `plan` returned them: the board's visible variables and the
    /// hidden ones normalize generates for tabs and details, each at its default unless set, in
    /// declaration order (a toggle link carries every one).
    pub variables: IndexMap<String, board_model::variable_value::VariableValue>,
    /// The variables the caller set a value for, whatever it equals the default to
    /// (`current_overridden_variables`): the board's reset item is enabled by them. Run input,
    /// keyed like `variables`; the cutover's Python seam must supply it.
    pub overridden: BTreeSet<String>,
    /// The daterange variables whose value is a preset, by name, to the preset id (`plan`'s
    /// `variables.presets`): what a daterange control publishes and links by. A name with no
    /// entry holds fixed dates. Run input, keyed like `variables`.
    pub presets: IndexMap<String, String>,
    /// The charts whose query failed, each with its execute error: that chart's card.
    pub chart_errors: IndexMap<ChartId, Diagnostic>,
    /// For each chart, by its public id, that can draw empty, the filters that reach it and hold a value: the variable bar's label and the
    /// text it displays, as the host resolved them. A chart with no entry names none.
    pub empty_filters: IndexMap<String, Vec<(String, String)>>,
    /// For each chart, by its public id, the link production resolved for it at run time (an
    /// authored `link:`, or the one the project's data source synthesizes when the chart authors none,
    /// `automatic_link.py`), as its template. A chart with no entry has none. The engine reads it only
    /// for a chart that authors no `link:` (`links::chart_link`). Run input: the compiled board cannot
    /// know the synthesized one.
    pub automatic_links: IndexMap<String, String>,
    /// For each bar, by its public id, the first and last day (ISO dates) its x column is proven filtered to
    /// (`chart_resolution.chart_x_date_range`: sqlglot's proof over the SQL its `filter_date_range()` rendered into, which the host
    /// runs). It pins the bar's continuous time scale (`bar/time_x.rs::range_domain`); production draws no other chart from it. A
    /// chart with no entry has no proof. Run input: the compiled board cannot know the dates a variable held.
    pub x_date_ranges: IndexMap<String, [String; 2]>,
    /// For each table, by its public id, the drill link of each column that declares a foreign key (`automatic_link.fk_column_links`,
    /// less the identity key `_materialize_table_columns` protects), as its template. The host resolves them from the
    /// query's base table at run time on a `links.auto` board, so the compiled board cannot know them; a column that
    /// authors its own `link:` keeps it. A table with no entry has none.
    pub fk_column_links: IndexMap<String, IndexMap<String, String>>,
    /// The geo sources the host resolved, by the source a chart names: its descriptor and document
    /// text. Empty for a board that draws no map.
    pub geo: IndexMap<String, crate::geo_source::GeoInput>,
    /// The project images the board's own text writes, by reference. A chart's text (a callout's) is
    /// drawn with the images its draw is handed (`engine::host::render_chart_in_cell`); a board draws its
    /// callouts from these. Empty for a board that writes none.
    pub images: Images,
    /// Why the host could not read each project image the board's own text writes that is not in [`images`](Self::images), by
    /// reference (`ERR-IMAGE-REF-UNRESOLVED`'s `reason`): production draws such an image as an error marker where it stood and
    /// reports the error. A reference in neither map is the host's bug.
    pub image_failures: BTreeMap<String, String>,
    /// Why each query that failed did (`str(error)`), by query: a variable whose options come from one is `ERR-VARIABLE-OPTIONS-FAILED`
    /// (`query_option_rows`). A query that failed and feeds a chart is that chart's error in `chart_errors`.
    pub query_errors: IndexMap<QueryId, String>,
    /// What each board's text listing calls return, by the board's id: the host resolves a call against the directory of
    /// the file the text was written in (`text_listings`), so one text in two directories is two lists. A board whose
    /// text calls none has no entry; a call with no row here is the host's bug.
    pub listings: IndexMap<BoardId, TextListings>,
    /// The directory variables the host adds to every template's `variables` beyond the board's own
    /// (`dir_context.py`: `this_dir`, `parent_dir`, `siblings`, `tree`), as production's template
    /// payload holds them (`json_default`: a lazy listing is its Python text). A board variable of the
    /// same name shadows one. Empty for a host that adds none.
    pub builtins: serde_json::Map<String, serde_json::Value>,
    /// Each daterange preset's window today, `[start, end]` ISO dates with an open end `""`, by preset id
    /// (`DaterangePreset.window(clock)`): the date math stays the host's, and a live range's menu lists them so the
    /// runtime does none. Empty for a host that opens no menu.
    pub preset_windows: BTreeMap<String, [String; 2]>,
    pub env: RenderEnv,
}

impl RunResult {
    /// The filters that reach chart `public_id` and hold a value, as `Label: value` joined by ` · `
    /// (`no_results::context_line`); `None` when it names none.
    pub fn empty_filters_line(&self, public_id: &str) -> Option<String> {
        let filters = self.empty_filters.get(public_id).filter(|filters| !filters.is_empty())?;
        let named: Vec<String> = filters.iter().map(|(label, text)| format!("{label}: {text}")).collect();
        Some(named.join(" \u{b7} "))
    }

    /// The result of `query` for the chart `id` reading it; a run without one needs the data
    /// before the chart can bind.
    pub fn dataset(&self, query: &QueryId, id: &ChartId) -> Result<&Dataset, Diagnostic> {
        self.datasets
            .get(query)
            .ok_or_else(|| diag::err_engine_needs_data(query.to_string()).with_sink_param("chart_id", json!(id.as_str())))
    }

    /// The rows a chart reading `query` binds: none for a chart that names no query, as production
    /// hands such a chart empty data (`vega_lite.py` renders it over no rows).
    pub fn rows_of(&self, query: Option<&QueryId>, id: &ChartId) -> Result<&Dataset, Diagnostic> {
        static NO_ROWS: std::sync::LazyLock<Dataset> = std::sync::LazyLock::new(Dataset::default);
        match query {
            None => Ok(&NO_ROWS),
            Some(query) => self.dataset(query, id),
        }
    }

    /// `rows_of`, or under `env.is_placeholder` the rows `placeholder` generates for a chart that has
    /// none (`vega_lite.py::render_chart`: `is_placeholder and not data.rows`).
    pub fn rows_or_placeholder(&self, query: Option<&QueryId>, id: &ChartId, placeholder: &crate::placeholder::Spec) -> Result<std::borrow::Cow<'_, Dataset>, Diagnostic> {
        let dataset = self.rows_of(query, id)?;
        if self.env.is_placeholder && dataset.rows.is_empty() {
            let made = crate::placeholder::generate_placeholder_data(placeholder).map_err(diag::err_internal)?;
            return Ok(std::borrow::Cow::Owned(made));
        }
        Ok(std::borrow::Cow::Borrowed(dataset))
    }
}

/// One query's `{rows, schema}` from the host's wire: the one place the wire's cell markers
/// (`rows::decode_cells`) are decoded, so every family reads plain numbers, `cell_text` keeps
/// the text the markers carried and `lost` says where one was read as `null`.
pub fn dataset_of(wire: serde_json::Value) -> Result<Dataset, String> {
    decoded(serde_json::from_value(wire).map_err(|e| e.to_string())?)
}

/// [`dataset_of`] over the wire's text.
pub fn dataset_from_str(wire: &str) -> Result<Dataset, String> {
    decoded(serde_json::from_str(wire).map_err(|e| e.to_string())?)
}

fn decoded(mut dataset: Dataset) -> Result<Dataset, String> {
    let decoded = crate::rows::decode_cells(&mut dataset.rows, &dataset.schema)?;
    dataset.cell_text = decoded.text;
    dataset.lost = decoded.lost;
    Ok(dataset)
}

/// The ambient inputs of a render, passed as data: the engine reads no clock or env. What the board states
/// (its locales, language and time zone) is read from the board, never from here.
#[derive(Debug, Clone)]
pub struct RenderEnv {
    pub rendered_at: jiff::Timestamp,
    /// When the data the board draws was as of: the oldest cache hit of its queries (`min(cache_hit_ats)`), which the
    /// root's timestamp prints so a board never reads fresher than its stalest query. `None` when no query hit a
    /// cache: the timestamp then prints `rendered_at` (`render_board_in_scope`).
    pub data_as_of: Option<jiff::Timestamp>,
    /// Where the host serves boards. A board that links needs one: without it that link is an error.
    pub link_context: Option<crate::links::LinkContext>,
    /// The host ships the page runtime (`controls.ships_page_runtime()`): a table pools its rows for it to sort,
    /// filter and page, and embeds no script of its own.
    pub page_runtime: bool,
    /// The host acts on the controls it draws (`controls.controls_are_interactive()`): a select's option list rides on
    /// its group for the runtime that opens it. An export has no runtime to open one, so it carries none.
    pub interactive_controls: bool,
    /// What the board's template output budget has left after Python's compile and execute
    /// (`resolve_max_template_output_bytes`). The engine charges each templated text once, in draw order
    /// (titles, subtitles, markdown, `visible:` conditions, value labels, a failed chart's title), then each
    /// custom chart's SVG ([`charge`](Self::charge)). Production charges once per Python pass, so near the ceiling
    /// the two can disagree about which text crosses it. A host's cell has no budget to cross: it passes
    /// `u64::MAX`, and its charges accumulate unchecked.
    pub template_output_bytes: u64,
    /// The bytes charged so far this render. Clones share it; `render_board` starts it at zero.
    pub template_spent: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// The host asks for placeholders (`render_chart(is_placeholder=True)`): a chart whose rows are
    /// empty binds `placeholder`'s rows, and a pie or spark_bar draws faded under the overlay.
    pub is_placeholder: bool,
}

impl RenderEnv {
    /// Charges `bytes` of template output; false when that crosses the budget.
    pub fn charge(&self, bytes: usize) -> bool {
        let spent = self.template_spent.fetch_add(bytes as u64, std::sync::atomic::Ordering::Relaxed).saturating_add(bytes as u64);
        spent <= self.template_output_bytes
    }

    /// What the budget has left.
    pub fn template_left(&self) -> u64 {
        self.template_output_bytes.saturating_sub(self.template_spent.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Charges `bytes` of rendered output that is charged whatever its source: a value label
    /// (`label_data.py`'s `render_with_budget`, one per label), a `visible:` condition, a failed chart's title.
    pub fn charge_rendered(&self, bytes: usize) -> Result<(), Diagnostic> {
        if !self.charge(bytes) {
            return Err(Diagnostic::refused(refuse!("a templated text past the board's template output budget is not supported")));
        }
        Ok(())
    }

    /// Charges a rendered text (UTF-8, as production measures it) when `source` is a template, as
    /// `resolve_jinja_template` renders only those; a text past the budget is refused by name.
    pub fn charge_text(&self, source: &str, rendered: &str) -> Result<(), Diagnostic> {
        if (source.contains("{{") || source.contains("{%")) && !self.charge(rendered.len()) {
            return Err(Diagnostic::refused(refuse!("a templated text past the board's template output budget is not supported")));
        }
        Ok(())
    }
}
