//! `_engine.render_board`: a compiled board drawn over its run's query results, the one entry the
//! equivalence chart-side runs through `engine::host` too.

use crate::compile::CompiledBoard;
use crate::{coded_error, json_to_py, Rows};
use board_model::variable_value::VariableValue;
use column_types::Dataset;
use indexmap::IndexMap;
use engine::host;
use measure::shaped::FontBook;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde_json::{json, Value};

/// The shaped font book of a fonts directory, loaded once by the host and passed to every
/// `render_board`: the engine keeps no process-wide font state of its own.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct ShapedFonts(FontBook);

/// `load_shaped_fonts(fonts_dir)`: reads the served faces of the directory. The GIL is released while loading.
#[pyfunction]
fn load_shaped_fonts(py: Python<'_>, fonts_dir: &str) -> PyResult<ShapedFonts> {
    py.detach(|| FontBook::load_dir(std::path::Path::new(fonts_dir)))
        .map(ShapedFonts)
        .map_err(PyValueError::new_err)
}

/// A drawn board: its SVG, each chart's own `<svg>` (keyed by its wrapper's `data-chart-id`, with `#2` for a second placement; a chart drawn inline has none), the report's diagnostics (`code`, `params`, `chart`), each placed chart's
/// cell (`id`, then `id#2` for a second placement) and the board's sized extent.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct RenderedBoard {
    #[pyo3(get)]
    svg: String,
    charts: Value,
    diagnostics: Value,
    boxes: Value,
    chart_facts: Value,
    text_lines: Value,
    #[pyo3(get)]
    width: f64,
    #[pyo3(get)]
    height: f64,
    /// The documents the request asked for, in its order, each worded with what this render's layout drew.
    #[pyo3(get)]
    documents: Vec<String>,
}

#[pymethods]
impl RenderedBoard {
    #[getter]
    fn charts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.charts)
    }

    #[getter]
    fn diagnostics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.diagnostics)
    }

    /// `{public chart id: [line]}`: finished lines of the plain-text rendering, placed verbatim.
    #[getter]
    fn text_lines<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.text_lines)
    }

    #[getter]
    fn boxes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.boxes)
    }

    /// What each cartesian chart's bind decided, by public chart id: `y_axis`,
    /// `line_mark_connect`, `stacks_series`, `horizontal` and `panel_axes`.
    #[getter]
    fn chart_facts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.chart_facts)
    }
}

/// A Python JSON value (`None`, `bool`, `int`, `float`, `str`, `list`, `tuple`, `dict` of `str` keys) as JSON. Any other value is a `TypeError`.
fn json_of(value: &Bound<'_, PyAny>) -> PyResult<Value> {
    use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
    if value.is_none() {
        Ok(Value::Null)
    } else if let Ok(flag) = value.cast::<PyBool>() {
        Ok(Value::Bool(flag.is_true()))
    } else if value.is_instance_of::<PyInt>() {
        match value.extract::<i64>() {
            Ok(n) => Ok(n.into()),
            Err(_) => Ok(value.extract::<u64>()?.into()),
        }
    } else if let Ok(float) = value.cast::<PyFloat>() {
        serde_json::Number::from_f64(float.value()).map(Value::Number).ok_or_else(|| PyValueError::new_err(format!("{value} is not a JSON number")))
    } else if let Ok(text) = value.cast::<PyString>() {
        Ok(Value::String(text.to_str()?.to_string()))
    } else if let Ok(list) = value.cast::<PyList>() {
        list.iter().map(|item| json_of(&item)).collect::<PyResult<Vec<_>>>().map(Value::Array)
    } else if let Ok(tuple) = value.cast::<PyTuple>() {
        tuple.iter().map(|item| json_of(&item)).collect::<PyResult<Vec<_>>>().map(Value::Array)
    } else if let Ok(dict) = value.cast::<PyDict>() {
        object_of(dict).map(Value::Object)
    } else {
        Err(pyo3::exceptions::PyTypeError::new_err(format!("{value} is not a JSON value")))
    }
}

/// `dict` as a JSON object, in its key order.
fn object_of(dict: &Bound<'_, pyo3::types::PyDict>) -> PyResult<serde_json::Map<String, Value>> {
    dict.iter().map(|(key, value)| Ok((key.extract::<String>()?, json_of(&value)?))).collect()
}

/// The query results of a run, `{plan key: Dataset}`, from the `Rows` `load_rows` parsed: their rows are shared, not copied.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct Datasets(IndexMap<String, Dataset>);

#[pymethods]
impl Datasets {
    #[new]
    fn new(rows: IndexMap<String, Bound<'_, Rows>>) -> Self {
        Self(rows.into_iter().map(|(key, rows)| (key, dataset_of(&rows.get().0))).collect())
    }
}

fn dataset_of(loaded: &chart_renderer::loaded_rows::LoadedRows) -> Dataset {
    Dataset { truncation: loaded.truncation, rows: loaded.rows.clone(), schema: loaded.schema.clone(), cell_text: loaded.cell_text.as_ref().clone(), lost: loaded.lost.as_ref().clone() }
}

/// A query a row or byte limit cut short: `reason` is `max_rows` or `max_result_bytes`, `kept_row_count` the rows that survived and
/// `upstreams` the `{{ queries.X.cache }}` queries a composed result was built from.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct QueryCut(column_types::QueryCut);

#[pymethods]
impl QueryCut {
    #[new]
    #[pyo3(signature = (*, query_name, reason, kept_row_count, upstreams))]
    fn new(query_name: String, reason: &str, kept_row_count: usize, upstreams: Vec<String>) -> PyResult<Self> {
        let reason = serde_json::from_value(Value::String(reason.to_string())).map_err(|e| PyValueError::new_err(format!("truncation reason: {e}")))?;
        Ok(Self(column_types::QueryCut { query_name, reason, kept_row_count, upstreams }))
    }
}

/// The oldest cache hit among the board's queries, which the root's timestamp prints: `At(instant)` (RFC 3339), or `NoCacheHit`.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub enum DataAsOf {
    NoCacheHit {},
    At { instant: String },
}

/// The host's `{root, current_board_slug, origin}` when it serves boards (`Served`), else `Unserved`.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub enum LinkContext {
    Unserved {},
    Served { root: String, current_board_slug: String, origin: String },
}

/// The rows of the queries a colored chart reads under the board's variable defaults, which rank the category colors:
/// `SameAsRun` when the render runs under them.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub enum DefaultView {
    SameAsRun {},
    Rows { datasets: Datasets },
}

/// When the render ran: `rendered_at` is an RFC 3339 instant.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct Clock {
    rendered_at: host::Timestamp,
    data_as_of: Option<host::Timestamp>,
}

#[pymethods]
impl Clock {
    #[new]
    #[pyo3(signature = (*, rendered_at, data_as_of))]
    fn new(rendered_at: &str, data_as_of: DataAsOf) -> PyResult<Self> {
        let data_as_of = match data_as_of {
            DataAsOf::NoCacheHit {} => None,
            DataAsOf::At { instant } => Some(host::instant("data_as_of", &instant).map_err(PyValueError::new_err)?),
        };
        Ok(Self { rendered_at: host::instant("rendered_at", rendered_at).map_err(PyValueError::new_err)?, data_as_of })
    }
}

/// What the host ships and acts on: whether it ships the page runtime, acts on the controls it draws, the board's template output ceiling and what the host's earlier passes already drew from it.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct Host {
    page_runtime: bool,
    interactive_controls: bool,
    template_output_bytes: u64,
    template_output_consumed: u64,
}

#[pymethods]
impl Host {
    #[new]
    #[pyo3(signature = (*, page_runtime, interactive_controls, template_output_bytes, template_output_consumed))]
    fn new(page_runtime: bool, interactive_controls: bool, template_output_bytes: u64, template_output_consumed: u64) -> Self {
        Self { page_runtime, interactive_controls, template_output_bytes, template_output_consumed }
    }
}

/// The values `plan` returned (`{name: tagged value}`, in declaration order), its `variables.presets`, the names the caller set and the
/// names whose value the host dropped as outside their options.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct RunVariables {
    values: IndexMap<String, VariableValue>,
    presets: IndexMap<String, String>,
    overridden: Vec<String>,
    dropped: Vec<String>,
}

#[pymethods]
impl RunVariables {
    #[new]
    #[pyo3(signature = (*, values, presets, overridden, dropped))]
    fn new(values: &Bound<'_, pyo3::types::PyDict>, presets: IndexMap<String, String>, overridden: Vec<String>, dropped: Vec<String>) -> PyResult<Self> {
        let values = values
            .iter()
            .map(|(name, wire)| {
                let name = name.extract::<String>()?;
                let value = VariableValue::from_json(&json_of(&wire)?).map_err(|e| PyValueError::new_err(format!("variable {name}: {e}")))?;
                Ok((name, value))
            })
            .collect::<PyResult<_>>()?;
        Ok(Self { values, presets, overridden, dropped })
    }

    #[getter]
    fn values<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.values.iter().map(|(name, value)| (name.clone(), value.to_json())).collect::<serde_json::Map<_, _>>())
    }
}

/// What the host measured about one render. `truncations` is `{plan key: QueryCut}`, `chart_errors` is `{chart id: execute error}`, `empty_filters` `{chart id: [(label, text)]}`,
/// `automatic_links` `{chart id: link template}`, `x_date_ranges` `{chart id: (start, end)}` the ISO dates a bar's x is proven filtered to, `images` the project images a callout or the board's text writes, `{reference: data URI}`,
/// `image_failures` why the host could not read each other one the board's text writes, `{reference: reason}` `builtins` the host's
/// directory variables a custom chart's template reads (`{name: JSON value}`), `derived_formats` `{plan key: {column: format}}` the formats the host
/// read off the dbt columns each query selects, `preset_windows` each daterange preset's `(start, end)` today, and `geo` the geo sources the board's maps
/// draw as JSON text, `{source a chart names: GeoInput}` ([`bind::geo_source::geo_inputs`]; `{}` for a board that draws no map). A `PreparedBoard` draws each chart
/// with its own `empty_filters` and `automatic_link`.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct RunFacts {
    facts: host::RunFacts,
    #[pyo3(get)]
    variables: Py<RunVariables>,
}

#[pymethods]
impl RunFacts {
    #[new]
    #[pyo3(signature = (*, datasets, truncations, chart_errors, empty_filters, automatic_links, x_date_ranges, fk_column_links, variables, clock, link_context, host, images, image_failures, builtins, derived_formats, preset_windows, geo, default_view, focused_item=None, query_errors=None, listings=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        datasets: Datasets,
        truncations: IndexMap<String, QueryCut>,
        chart_errors: &Bound<'_, pyo3::types::PyDict>,
        empty_filters: IndexMap<String, Vec<(String, String)>>,
        automatic_links: IndexMap<String, String>,
        x_date_ranges: IndexMap<String, [String; 2]>,
        fk_column_links: IndexMap<String, IndexMap<String, String>>,
        variables: Py<RunVariables>,
        clock: Clock,
        link_context: LinkContext,
        host: Host,
        images: std::collections::BTreeMap<String, String>,
        image_failures: std::collections::BTreeMap<String, String>,
        builtins: &Bound<'_, pyo3::types::PyDict>,
        derived_formats: IndexMap<String, IndexMap<String, String>>,
        preset_windows: std::collections::BTreeMap<String, [String; 2]>,
        geo: &str,
        default_view: DefaultView,
        focused_item: Option<usize>,
        query_errors: Option<IndexMap<String, String>>,
        listings: Option<&Bound<'_, pyo3::types::PyDict>>,
    ) -> PyResult<Self> {
        let run_variables = variables.get();
        let mut facts = host::RunFacts::new(clock.rendered_at);
        facts.focused_item = focused_item;
        facts.datasets = datasets.0;
        facts.truncations = truncations.into_iter().map(|(key, cut)| (key, cut.0)).collect();
        facts.default_datasets = match default_view {
            DefaultView::SameAsRun {} => IndexMap::new(),
            DefaultView::Rows { datasets } => datasets.0,
        };
        facts.chart_errors = object_of(chart_errors)?;
        facts.empty_filters = empty_filters;
        facts.automatic_links = automatic_links;
        facts.x_date_ranges = x_date_ranges;
        facts.fk_column_links = fk_column_links;
        facts.variables = run_variables.values.clone();
        facts.presets = run_variables.presets.clone();
        facts.overridden = run_variables.overridden.clone();
        facts.dropped = run_variables.dropped.clone();
        facts.derived_formats = derived_formats;
        facts.preset_windows = preset_windows;
        facts.geo = bind::geo_source::geo_inputs(geo).map_err(PyValueError::new_err)?;
        facts.images = images;
        facts.image_failures = image_failures;
        facts.query_errors = query_errors.unwrap_or_default();
        facts.listings = listings
            .map(object_of)
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .map(|(board, rows)| {
                let rows = serde_json::from_value(rows).map_err(|e| PyValueError::new_err(format!("listings {board}: {e}")))?;
                Ok((board, rows))
            })
            .collect::<PyResult<_>>()?;
        facts.builtins = object_of(builtins)?;
        facts.env.data_as_of = clock.data_as_of;
        facts.env.link_context = match link_context {
            LinkContext::Unserved {} => None,
            LinkContext::Served { root, current_board_slug, origin } => {
                let context = bind::links::LinkContext { root, current_board_slug, origin };
                context.check().map_err(|e| PyValueError::new_err(format!("link_context: {e}")))?;
                Some(context)
            }
        };
        facts.env.page_runtime = host.page_runtime;
        facts.env.interactive_controls = host.interactive_controls;
        facts.env.template_output_bytes = host.template_output_bytes;
        facts.env.template_consumed = host.template_output_consumed;
        Ok(Self { facts, variables })
    }
}

impl RunFacts {
    /// This run's facts for one render: the template budget it has spent starts at zero.
    fn facts(&self) -> host::RunFacts {
        let mut facts = self.facts.clone();
        facts.env.template_spent = Default::default();
        facts
    }
}

/// What paints the page's background rectangle: the board's own (`Own`), none (`Transparent`), or a fill the host names (`Override`: a color, or a paint server such as `url(#id)`).
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub enum PageBackground {
    Own {},
    Transparent {},
    Override { fill: String },
}

/// How one render is painted. `emoji_mode` is the board's (`monochrome`, `system-default` or `disabled`), which the engine writes the board's `<style>` from (the `@font-face` block a host serves, and the board's rules).
/// `grid` draws the 100-pixel grid pattern as the page's background and `margins` the vertical guides at the page padding, and `spacing` a see-through box over every margin, padding and gap, titled with its setting.
/// `font_files` (served file name to its bytes) makes the render standalone: the `@font-face` block carries the bytes of the faces the board paints; `None` names the files a host serves.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct Chrome {
    stylesheet: String,
    emoji_monochrome: bool,
    font_files: Option<std::collections::BTreeMap<String, Vec<u8>>>,
    background: engine::Background,
    grid: bool,
    margins: bool,
    spacing: bool,
}

#[pymethods]
impl Chrome {
    #[new]
    #[pyo3(signature = (*, emoji_mode, background, grid, margins, spacing, font_files))]
    fn new(emoji_mode: &str, background: PageBackground, grid: bool, margins: bool, spacing: bool, font_files: Option<std::collections::BTreeMap<String, Vec<u8>>>) -> PyResult<Self> {
        let stylesheet = engine::stylesheet::board_stylesheet(emoji_mode).map_err(pyo3::exceptions::PyValueError::new_err)?;
        let emoji_monochrome = engine::stylesheet::emoji_monochrome(emoji_mode).map_err(pyo3::exceptions::PyValueError::new_err)?;
        let background = match background {
            PageBackground::Own {} => engine::Background::Own,
            PageBackground::Transparent {} => engine::Background::Transparent,
            PageBackground::Override { fill } => engine::Background::Override(fill),
        };
        Ok(Self { stylesheet, emoji_monochrome, font_files, background, grid, margins, spacing })
    }
}

/// One board render: the compiled board, the run's facts and how it is painted.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct BoardRequest {
    board: Py<CompiledBoard>,
    #[pyo3(get)]
    run: Py<RunFacts>,
    chrome: Py<Chrome>,
    formats: Vec<Format>,
}

#[pymethods]
impl BoardRequest {
    #[new]
    #[pyo3(signature = (board, *, run, chrome, formats = Vec::new()))]
    fn new(board: Py<CompiledBoard>, run: Py<RunFacts>, chrome: Py<Chrome>, formats: Vec<Format>) -> Self {
        Self { board, run, chrome, formats }
    }
}

type PreparedRun = (host::Prepared, bind::run::RunResult);

/// The board, its style scopes and the run `render_board` and `bind_diagnostics` both read.
fn prepared_run(py: Python<'_>, request: &BoardRequest) -> PyResult<PreparedRun> {
    let board = request.board.bind(py);
    let compiled = &board.get().0;
    let prepared = py.detach(|| host::prepare(compiled)).map_err(|d| coded_error(py, &d))?;
    let facts = request.run.get().facts();
    let board = host::widened(&prepared.0, &facts.derived_formats).map_err(PyValueError::new_err)?.unwrap_or(prepared.0);
    let run = host::run_result(compiled, &board, facts).map_err(PyValueError::new_err)?;
    Ok(((board, prepared.1, prepared.2, prepared.3), run))
}

/// `render_board(request, fonts)`: draws `request`'s board over its run; see [`RunFacts`] and [`Chrome`] for the facts. A refusal raises `RenderDiagnosticError`. The GIL is released
/// while rendering.
#[pyfunction]
fn render_board(py: Python<'_>, request: &Bound<'_, BoardRequest>, fonts: &Bound<'_, ShapedFonts>) -> PyResult<RenderedBoard> {
    let request = request.get();
    let chrome = request.chrome.get();
    let book = &fonts.get().0;
    let ((board, styles, resolved, nested), run_result) = prepared_run(py, request)?;
    let public_ids: std::collections::BTreeMap<String, String> = styles.public_ids.iter().map(|(id, public)| (id.as_str().to_string(), public.clone())).collect();
    let publics: std::collections::BTreeSet<&String> = public_ids.values().collect();
    // A layout warning names its chart by internal id, a bind one by public id; neither may name a chart the board does not have.
    let public = |id: &str| -> PyResult<String> {
        match public_ids.get(id) {
            Some(public) => Ok(public.clone()),
            None if publics.contains(&id.to_string()) => Ok(id.to_string()),
            None => Err(PyValueError::new_err(format!("no public id for the chart {id}"))),
        }
    };
    let rendered = py
        .detach(|| {
            host::check_presets(&board, &run_result)?;
            let mut facts = host::Facts::of(&board, styles, &resolved, nested, chrome.stylesheet.clone());
            facts.chrome = engine::Chrome { background: chrome.background.clone(), grid: chrome.grid, margins: chrome.margins, spacing: chrome.spacing };
            let styles = std::mem::take(&mut facts.styles);
            let mut rendered = engine::render_board(&board, &styles, &run_result, book, &mut facts)?;
            if let Some(files) = &chrome.font_files {
                rendered.svg = engine::embed::embed_fonts(&rendered.svg, chrome.emoji_monochrome, files)?;
            }
            Ok(rendered)
        })
        .map_err(|d| coded_error(py, &d))?;
    let diagnostics = rendered
        .report
        .diagnostics
        .iter()
        .map(|d| Ok(wire(d, d.params.get("chart_id").and_then(Value::as_str).map(public).transpose()?)))
        .collect::<PyResult<Vec<_>>>()?;
    let mut placed = std::collections::BTreeMap::<String, usize>::new();
    let mut boxes = serde_json::Map::new();
    for (_, chart, r) in &rendered.report.boxes {
        let id = public(chart.as_str())?;
        let n = placed.entry(id.clone()).or_default();
        *n += 1;
        let key = if *n == 1 { id } else { format!("{id}#{n}") };
        boxes.insert(
            key,
            json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height}),
        );
    }
    let mut chart_facts = serde_json::Map::new();
    for (chart, export) in &rendered.report.chart_exports {
        let y_axis = export.y_axis.as_ref().map(|y| json!({"continuous_scale": y.continuous_scale, "authored_domain": y.authored_domain, "domain_min": y.domain_min, "domain_max": y.domain_max, "stacked_domain_max": y.stacked_domain_max, "zero_anchored": y.zero_anchored, "pinned_floor": y.pinned_floor}));
        chart_facts.insert(public(chart.as_str())?, json!({"y_axis": y_axis, "line_mark_connect": export.line_mark_connect, "stacks_series": export.stacks_series, "horizontal": export.horizontal, "panel_axes": export.panel_axes.iter().map(|axis| json!({"field": axis.field, "values": axis.values})).collect::<Vec<_>>()}));
    }
    let (compiled_board, run_facts) = (request.board.bind(py), request.run.get());
    let compiled = &compiled_board.get().0;
    let documents = request.formats.iter().map(|format| py.detach(|| document(compiled, run_facts.facts(), format, Some(&rendered))).map_err(|d| coded_error(py, &d))).collect::<PyResult<Vec<_>>>()?;
    Ok(RenderedBoard {
        chart_facts: Value::Object(chart_facts),
        documents,
        charts: Value::Object(rendered.charts.into_iter().map(|(key, svg)| (key, Value::String(svg))).collect()),
        svg: rendered.svg,
        diagnostics: Value::Array(diagnostics),
        boxes: Value::Object(boxes),
        text_lines: {
            let mut lines = serde_json::Map::new();
            for (chart, line) in &rendered.report.text_lines {
                let held = lines.entry(public(chart)?).or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(held) = held {
                    held.push(Value::String(line.clone()));
                }
            }
            Value::Object(lines)
        },
        width: rendered.report.width,
        height: rendered.report.height,
    })
}

/// The document a render hands the host beside its picture, and the cap on the rows it embeds per query (head and tail kept, the
/// record of what was dropped beside them). `Json` is the board as its layout nests it; `Yaml` carries the same tree for the host to write
/// as board YAML; `Data` is the flat, name-keyed one; `Text` is the nested one with what a text or terminal host prints beside each chart.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub enum Format {
    Json { max_rows_per_query: usize },
    Yaml { max_rows_per_query: usize },
    Data { max_rows_per_query: usize },
    Text { max_rows_per_query: usize },
}

/// `render_documents(board, run, format)`: the board as the document `format` names, over its run, with no drawing, so a board the engine
/// cannot draw still has it. A host writes the text out (the `Yaml` tree it first reads as YAML).
#[pyfunction]
fn render_documents(py: Python<'_>, board: &Bound<'_, CompiledBoard>, run: &Bound<'_, RunFacts>, format: Format) -> PyResult<String> {
    let compiled = &board.get().0;
    let facts = run.get().facts();
    py.detach(|| document(compiled, facts, &format, None)).map_err(|d| coded_error(py, &d))
}

/// The document `format` names over what a layout drew (`None` for a board that was not drawn). Only a text document reads
/// the painted nodes back, so a picture render never depends on that read.
fn document(compiled: &normalize::CompiledBoard, facts: engine::host::RunFacts, format: &Format, rendered: Option<&engine::Rendered>) -> Result<String, diagnostic::Diagnostic> {
    match *format {
        Format::Json { max_rows_per_query } | Format::Yaml { max_rows_per_query } => engine::documents::board(compiled, facts, max_rows_per_query),
        Format::Data { max_rows_per_query } => engine::documents::data(compiled, facts, max_rows_per_query),
        Format::Text { max_rows_per_query } => match rendered {
            Some(rendered) => engine::documents::text(compiled, facts, max_rows_per_query, &rendered.y_rungs, &engine::drawn::records(&rendered.nodes, &rendered.notes)?),
            None => engine::documents::text(compiled, facts, max_rows_per_query, &Default::default(), &Default::default()),
        },
    }
}

/// One chart drawn in a cell: its own `<svg>`, that `<svg>`'s height and the chart's diagnostics
/// (`code`, `params`, `chart`).
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct RenderedCell {
    #[pyo3(get)]
    svg: String,
    #[pyo3(get)]
    height: f64,
    diagnostics: Value,
}

#[pymethods]
impl RenderedCell {
    #[getter]
    fn diagnostics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.diagnostics)
    }
}

/// `PreparedBoard(board, run, fonts)`: one render's board and run, prepared once for every chart the host draws in a cell.
/// `run` is the whole-board render's [`RunFacts`]; a `PreparedBoard` reads only the fields [`RunFacts`] lists, as each draw carries the rest.
/// A refusal of the board raises `RenderDiagnosticError`; a wire text that is not `render_board`'s, a
/// `ValueError`. The GIL is released while preparing.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct PreparedBoard {
    board: std::sync::Mutex<host::CellBoard>,
    fonts: Py<ShapedFonts>,
}

#[pymethods]
impl PreparedBoard {
    #[new]
    #[pyo3(signature = (board, run, fonts))]
    fn new(py: Python<'_>, board: &Bound<'_, CompiledBoard>, run: &Bound<'_, RunFacts>, fonts: Py<ShapedFonts>) -> PyResult<Self> {
        let (compiled, derived) = (&board.get().0, &board.get().1);
        let facts = run.get().facts();
        // `Ok` is the engine's diagnostic, `Err` a wire text that is the host's bug.
        let prepared = py.detach(|| -> Result<host::CellBoard, Result<diagnostic::Diagnostic, String>> {
            let (board, styles) = (derived.board(compiled).map_err(Ok)?, derived.styles(compiled).map_err(Ok)?);
            let board = host::widened(&board, &facts.derived_formats).map_err(Err)?.map_or(board, std::sync::Arc::new);
            let board = host::CellBoard::new(compiled, board, styles, facts).map_err(Err)?;
            board.check_presets().map_err(Ok)?;
            Ok(board)
        });
        let board = prepared.map_err(|e| match e {
            Ok(d) => coded_error(py, &d),
            Err(text) => PyValueError::new_err(text),
        })?;
        Ok(Self { board: std::sync::Mutex::new(board), fonts })
    }

    /// `draw(placement, empty_filters, automatic_link, width, height, inset, title_shift, images)`: the chart placed as
    /// `placement` (`id`, then `id#2`, as `RenderedBoard.boxes` is keyed) drawn in the host's cell, as
    /// `render_native` takes it: `width` and `height` inside the padding `inset` (left, right, top,
    /// bottom) the slot was shrunk by, `height` `None` for the chart's own, under the cols-row
    /// `title_shift` (`title_dy`, `body_dy`). `empty_filters` are the `(label, text)`
    /// filters the chart names when it has nothing to show, `automatic_link` the link the host synthesized for it, and `images` the `data:` URI of each project
    /// image its text writes, by that reference. A refusal raises `RenderDiagnosticError`;
    /// no other part of the board is laid out. The GIL is released while drawing.
    #[pyo3(signature = (placement, empty_filters, automatic_link, width, height, inset, title_shift, images))]
    fn draw(
        &self,
        py: Python<'_>,
        placement: &str,
        empty_filters: Vec<(String, String)>,
        automatic_link: Option<String>,
        width: f64,
        height: Option<f64>,
        inset: (f64, f64, f64, f64),
        title_shift: (f64, f64),
        images: bind::run::Images,
    ) -> PyResult<RenderedCell> {
        let book = &self.fonts.get().0;
        let (title_dy, body_dy) = title_shift;
        let cell = host::Cell { width, height, inset, title_shift: host::TitleShift { title_dy, body_dy } };
        let drawn = py.detach(|| {
            let mut board = self.board.lock().map_err(|_| "a draw of this board panicked".to_string())?;
            board.draw(book, placement, empty_filters, automatic_link, cell, &images)
        });
        let drawn = drawn.map_err(PyValueError::new_err)?.map_err(|d| coded_error(py, &d))?;
        let diagnostics = drawn
            .diagnostics
            .iter()
            .map(|d| wire(d, d.params.get("chart_id").and_then(Value::as_str).map(str::to_string)))
            .collect();
        Ok(RenderedCell { svg: drawn.svg, height: drawn.height, diagnostics: Value::Array(diagnostics) })
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<RenderedBoard>()?;
    m.add_class::<Datasets>()?;
    m.add_class::<DataAsOf>()?;
    m.add_class::<Format>()?;
    m.add_class::<LinkContext>()?;
    m.add_class::<DefaultView>()?;
    m.add_class::<Clock>()?;
    m.add_class::<Host>()?;
    m.add_class::<RunVariables>()?;
    m.add_class::<QueryCut>()?;
    m.add_class::<RunFacts>()?;
    m.add_class::<PageBackground>()?;
    m.add_class::<Chrome>()?;
    m.add_class::<BoardRequest>()?;
    m.add_class::<RenderedCell>()?;
    m.add_class::<PreparedBoard>()?;
    m.add_class::<ShapedFonts>()?;
    m.add_function(wrap_pyfunction!(load_shaped_fonts, m)?)?;
    m.add_function(wrap_pyfunction!(bind_diagnostics, m)?)?;
    m.add_function(wrap_pyfunction!(render_board, m)?)?;
    m.add_function(wrap_pyfunction!(render_documents, m)?)
}

/// A finished diagnostic as the host reads it: `code`, `params`, `chart`, and where it sits (`path`, `related`) and the column it is
/// about (`field`) when it says.
fn wire(d: &diagnostic::Diagnostic, chart: Option<String>) -> Value {
    json!({
        "code": d.code,
        "params": d.params,
        "chart": chart,
        "path": d.path.as_ref().map(ToString::to_string),
        "related": d.related.iter().map(|r| json!({"path": r.path.as_ref().map(ToString::to_string), "message": r.message})).collect::<Vec<_>>(),
        "field": d.field(),
    })
}

/// `bind_diagnostics(request, fonts)`: the finished diagnostics (`code`, `params`, `chart`, `path`, `related`, `field`) the engine's bind and layout raise over `render_board`'s run, for a board
/// whose draw the host does not take from the engine. The board is laid out as `render_board` lays it out, a chart the engine refuses isolated as there,
/// and nothing is painted for the host. A board the engine cannot prepare or lay out at all raises `RenderDiagnosticError`.
#[pyfunction]
pub fn bind_diagnostics<'py>(py: Python<'py>, request: &Bound<'py, BoardRequest>, fonts: &Bound<'_, ShapedFonts>) -> PyResult<Bound<'py, PyAny>> {
    let request = request.get();
    let chrome = request.chrome.get();
    let book = &fonts.get().0;
    let ((board, styles, resolved, nested), run) = prepared_run(py, request)?;
    let public_ids: std::collections::BTreeMap<String, String> = styles.public_ids.iter().map(|(id, public)| (id.as_str().to_string(), public.clone())).collect();
    let publics: std::collections::BTreeSet<&String> = public_ids.values().collect();
    let public = |id: &str| -> PyResult<String> {
        match public_ids.get(id) {
            Some(public) => Ok(public.clone()),
            None if publics.contains(&id.to_string()) => Ok(id.to_string()),
            None => Err(PyValueError::new_err(format!("no public id for the chart {id}"))),
        }
    };
    // The host draws every chart with chart-renderer here, so `bind::owner::speaker` says which diagnostics the bind leaves to its payload feed.
    let families: std::collections::BTreeMap<String, &'static str> = styles.public_ids.iter().filter_map(|(id, public)| Some((public.clone(), bind::board::family(board.body.charts.get(id.as_str())?)))).collect();
    let rendered = py
        .detach(|| {
            host::check_presets(&board, &run)?;
            let mut facts = host::Facts::of(&board, styles, &resolved, nested, chrome.stylesheet.clone());
            let styles = std::mem::take(&mut facts.styles);
            engine::render_board(&board, &styles, &run, book, &mut facts)
        })
        .map_err(|d| coded_error(py, &d))?;
    // chart-renderer's feed never runs for a chart that failed before it drew, so the bind speaks for that chart.
    let failed: std::collections::BTreeSet<&str> = rendered.report.diagnostics.iter().filter(|d| d.code.starts_with("ERR-")).filter_map(|d| d.params.get("chart_id").and_then(Value::as_str)).collect();
    let wired = rendered
        .report
        .diagnostics
        .iter()
        .filter(|d| {
            let chart = d.params.get("chart_id").and_then(Value::as_str);
            bind::owner::speaker(&d.code, chart.and_then(|chart| families.get(chart)).copied().unwrap_or_default(), !chart.is_some_and(|chart| failed.contains(chart))) == bind::owner::Speaker::Bind
        })
        .map(|d| Ok(wire(d, d.params.get("chart_id").and_then(Value::as_str).map(public).transpose()?)))
        .collect::<PyResult<Vec<_>>>()?;
    json_to_py(py, &Value::Array(wired))
}
