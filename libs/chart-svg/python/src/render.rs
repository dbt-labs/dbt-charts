//! `_engine.render_board`: a compiled board drawn over its run's query results.

use crate::compile::CompiledBoard;
use crate::{coded_error, json_to_py, Rows};
use board_model::variable_value::VariableValue;
use column_types::Dataset;
use indexmap::IndexMap;
use engine::host;
use engine::run_input::{self, PageChrome, PageOptions, RunInput};
use engine::wire_render::{self, Refusal};
use measure::shaped::FontBook;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde_json::Value;

/// The shaped font book of a fonts directory, loaded once by the host and passed to every
/// `render_board`: the engine keeps no process-wide font state of its own.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct ShapedFonts(pub(crate) FontBook);

/// `load_shaped_fonts(fonts_dir)`: reads the served faces of the directory. The GIL is released while loading.
#[pyfunction]
fn load_shaped_fonts(py: Python<'_>, fonts_dir: &str) -> PyResult<ShapedFonts> {
    py.detach(|| FontBook::load_dir(std::path::Path::new(fonts_dir)))
        .map(ShapedFonts)
        .map_err(PyValueError::new_err)
}

/// A drawn board: its SVG, each chart's own `<svg>` (keyed by its wrapper's `data-chart-id`, with `#2` for a second placement; a chart drawn inline has none), the report's diagnostics, finished (`code`, `params`, `chart`, `path`, `related`, `field`, and a warning's `message` and `fix`), each placed chart's
/// cell (`id`, then `id#2` for a second placement) and the board's sized extent.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct RenderedBoard {
    #[pyo3(get)]
    svg: String,
    charts: Value,
    diagnostics: Value,
    boxes: Value,
    horizontal: Value,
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

    /// `{public chart id: bool}`: whether each cartesian chart the engine bound and drew is horizontal.
    #[getter]
    fn horizontal<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.horizontal)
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
        Self(rows.into_iter().map(|(key, rows)| (key, rows.get().0.clone())).collect())
    }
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

/// The distinct values of a linked legend's color field, from the `Rows` `load_rows` parsed.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct LinkedRows(Dataset);

#[pymethods]
impl LinkedRows {
    #[new]
    fn new(rows: &Bound<'_, Rows>) -> Self {
        Self(rows.get().0.clone())
    }
}

/// What the host read for a bar's linked legend: the `Rows` of its color field's distinct values, more than `cap` of them, or why it has none.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub enum LinkedLegend {
    Rows { rows: LinkedRows },
    OverCap { cap: usize },
    /// `refusal` is a `run_input::Refusal` by its wire name.
    Refused { refusal: String, detail: Option<String> },
}

/// When the render ran: `rendered_at` is an RFC 3339 instant.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct Clock(run_input::Clock);

#[pymethods]
impl Clock {
    #[new]
    #[pyo3(signature = (*, rendered_at, data_as_of))]
    fn new(rendered_at: &str, data_as_of: DataAsOf) -> PyResult<Self> {
        let data_as_of = match data_as_of {
            DataAsOf::NoCacheHit {} => None,
            DataAsOf::At { instant } => Some(host::instant("data_as_of", &instant).map_err(PyValueError::new_err)?),
        };
        Ok(Self(run_input::Clock { rendered_at: host::instant("rendered_at", rendered_at).map_err(PyValueError::new_err)?, data_as_of }))
    }
}

/// What the host ships and acts on: whether it ships the page runtime, acts on the controls it draws, the board's template output ceiling and what the host's earlier passes already drew from it.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct Host(run_input::Host);

#[pymethods]
impl Host {
    #[new]
    #[pyo3(signature = (*, page_runtime, interactive_controls, template_output_bytes, template_output_consumed))]
    fn new(page_runtime: bool, interactive_controls: bool, template_output_bytes: u64, template_output_consumed: u64) -> Self {
        Self(run_input::Host { page_runtime, interactive_controls, template_output_bytes, template_output_consumed })
    }
}

/// The values `plan` returned (`{name: tagged value}`, in declaration order), its `variables.presets`, the names the caller set and the
/// names whose value the host dropped as outside their options.
#[pyclass(frozen, from_py_object, module = "dbt_charts._engine")]
#[derive(Clone)]
pub struct RunVariables(run_input::Variables);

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
        Ok(Self(run_input::Variables { values, presets, overridden, dropped }))
    }

    #[getter]
    fn values<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.0.values.iter().map(|(name, value)| (name.clone(), value.to_json())).collect::<serde_json::Map<_, _>>())
    }
}

/// What the host measured about one render. `truncations` is `{plan key: QueryCut}`, `chart_errors` is `{chart id: execute error}`, `query_errors` `{plan key: execute error}`,
/// `link_facts` `{chart id: LinkFacts}` what the host found for each chart's automatic link (the engine decides it), `x_date_ranges` `{plan key: {column: (start, end)}}` the ISO dates each query column is proven filtered to, `images` the project images a callout or the board's text writes, `{reference: data URI}`,
/// `image_failures` why the host could not read each other one the board's text writes, `{reference: reason}` `builtins` the host's
/// directory variables a custom chart's template reads (`{name: JSON value}`), `derived_formats` `{plan key: {column: format}}` the formats the host
/// read off the dbt columns each query selects, and `geo` the geo sources the board's maps
/// draw as JSON text, `{source a chart names: GeoInput}` ([`bind::geo_source::geo_inputs`]; `{}` for a board that draws no map). A `PreparedBoard` draws each chart over it.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct RunFacts {
    facts: host::RunFacts,
    #[pyo3(get)]
    variables: Py<RunVariables>,
}

#[pymethods]
impl RunFacts {
    #[new]
    #[pyo3(signature = (*, datasets, truncations, chart_errors, link_facts, x_date_ranges, variables, clock, link_context, host, images, image_failures, builtins, derived_formats, geo, default_view, focused_item=None, query_errors=None, listings=None, linked_legends))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        datasets: Datasets,
        truncations: IndexMap<String, QueryCut>,
        chart_errors: &Bound<'_, pyo3::types::PyDict>,
        link_facts: &Bound<'_, pyo3::types::PyDict>,
        x_date_ranges: IndexMap<String, IndexMap<String, [String; 2]>>,
        variables: Py<RunVariables>,
        clock: Clock,
        link_context: LinkContext,
        host: Host,
        images: std::collections::BTreeMap<String, String>,
        image_failures: std::collections::BTreeMap<String, String>,
        builtins: &Bound<'_, pyo3::types::PyDict>,
        derived_formats: IndexMap<String, IndexMap<String, String>>,
        geo: &str,
        default_view: DefaultView,
        focused_item: Option<usize>,
        query_errors: Option<&Bound<'_, pyo3::types::PyDict>>,
        listings: Option<&Bound<'_, pyo3::types::PyDict>>,
        linked_legends: IndexMap<String, LinkedLegend>,
    ) -> PyResult<Self> {
        let input = RunInput {
            datasets: datasets.0,
            truncations: truncations.into_iter().map(|(key, cut)| (key, cut.0)).collect(),
            chart_errors: object_of(chart_errors)?,
            link_facts: serde_json::from_value(Value::Object(object_of(link_facts)?)).map_err(|e| PyValueError::new_err(format!("link_facts: {e}")))?,
            x_date_ranges,
            variables: variables.get().0.clone(),
            clock: clock.0,
            link_context: match link_context {
                LinkContext::Unserved {} => None,
                LinkContext::Served { root, current_board_slug, origin } => Some(bind::links::LinkContext { root, current_board_slug, origin }),
            },
            host: host.0,
            images,
            image_failures,
            builtins: object_of(builtins)?,
            derived_formats,
            geo: bind::geo_source::geo_inputs(geo).map_err(PyValueError::new_err)?,
            default_view: match default_view {
                DefaultView::SameAsRun {} => run_input::DefaultView::SameAsRun,
                DefaultView::Rows { datasets } => run_input::DefaultView::Rows { datasets: datasets.0 },
            },
            focused_item,
            query_errors: query_errors.map(object_of).transpose()?,
            linked_legends: linked_legends
                .into_iter()
                .map(|(chart, legend)| {
                    let legend = match legend {
                        LinkedLegend::Rows { rows } => run_input::LinkedLegend::Rows { rows: rows.0 },
                        LinkedLegend::OverCap { cap } => run_input::LinkedLegend::OverCap { cap },
                        LinkedLegend::Refused { refusal, detail } => run_input::LinkedLegend::Refused {
                            refusal: serde_json::from_value(Value::String(refusal)).map_err(|e| PyValueError::new_err(format!("linked legend {chart}: {e}")))?,
                            detail,
                        },
                    };
                    Ok((chart, legend))
                })
                .collect::<PyResult<_>>()?,
            listings: listings
                .map(object_of)
                .transpose()?
                .map(|boards| {
                    boards
                        .into_iter()
                        .map(|(board, rows)| {
                            let rows = serde_json::from_value(rows).map_err(|e| PyValueError::new_err(format!("listings {board}: {e}")))?;
                            Ok((board, rows))
                        })
                        .collect::<PyResult<_>>()
                })
                .transpose()?,
        };
        let facts = input.into_facts().map_err(PyValueError::new_err)?;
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

/// How one render is painted: `background` is `"own"` or the board's own background color for the board's page rectangle, `None` for none, else a
/// fill the host names (a color, or a paint server such as `url(#id)`); `grid` draws the 100-pixel grid pattern as the page's background and `margins`
/// the vertical guides at the page padding, and `spacing` a see-through box over every margin, padding and gap, titled with its setting. The engine reads the
/// board's emoji mode and own background off `board`, and writes the board's `<style>` from them. `font_files` (served file name to its bytes) makes the render
/// standalone: the `@font-face` block carries the bytes of the faces the board paints; `None` names the files a host serves.
#[pyclass(frozen, module = "dbt_charts._engine")]
pub struct Chrome(PageChrome);

#[pymethods]
impl Chrome {
    #[new]
    #[pyo3(signature = (board, *, background, grid, margins, spacing, font_files))]
    fn new(board: &Bound<'_, CompiledBoard>, background: Option<String>, grid: bool, margins: bool, spacing: bool, font_files: Option<std::collections::BTreeMap<String, Vec<u8>>>) -> PyResult<Self> {
        PageOptions { background, grid, margins, spacing }.into_page(&board.get().0, font_files).map(Self).map_err(PyValueError::new_err)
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

/// A refusal as the Python exception: the engine's diagnostic is a `RenderDiagnosticError`, a fact the host got wrong a `ValueError`.
fn refused(py: Python<'_>, refusal: Refusal) -> PyErr {
    match refusal {
        Refusal::Diagnostic(d) => coded_error(py, &d),
        Refusal::Host(text) => PyValueError::new_err(text),
    }
}

/// `render_board(request, fonts)`: draws `request`'s board over its run; see [`RunFacts`] and [`Chrome`] for the facts. A refusal raises `RenderDiagnosticError`. The GIL is released
/// while rendering.
#[pyfunction]
fn render_board(py: Python<'_>, request: &Bound<'_, BoardRequest>, fonts: &Bound<'_, ShapedFonts>) -> PyResult<RenderedBoard> {
    let request = request.get();
    let chrome = &request.chrome.get().0;
    let book = &fonts.get().0;
    let (compiled_board, run_facts) = (request.board.bind(py), request.run.get());
    let compiled = &compiled_board.get().0;
    let facts = run_facts.facts();
    let (rendered, report) = py.detach(|| wire_render::render_wire(compiled, facts, chrome, book)).map_err(|r| refused(py, r))?;
    let documents = request.formats.iter().map(|format| py.detach(|| document(compiled, run_facts.facts(), format, Some(&rendered))).map_err(|d| coded_error(py, &d))).collect::<PyResult<Vec<_>>>()?;
    Ok(RenderedBoard {
        horizontal: Value::Object(report.horizontal),
        documents,
        charts: Value::Object(rendered.charts.into_iter().map(|(key, svg)| (key, Value::String(svg))).collect()),
        svg: rendered.svg,
        diagnostics: Value::Array(report.diagnostics),
        boxes: Value::Object(report.boxes),
        text_lines: Value::Object(report.text_lines),
        width: report.width,
        height: report.height,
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

    /// `draw(placement, width, height, inset, title_shift, images)`: the chart placed as
    /// `placement` (`id`, then `id#2`, as `RenderedBoard.boxes` is keyed) drawn in the host's cell, as
    /// `render_native` takes it: `width` and `height` inside the padding `inset` (left, right, top,
    /// bottom) the slot was shrunk by, `height` `None` for the chart's own, under the cols-row
    /// `title_shift` (`title_dy`, `body_dy`), and `images` the `data:` URI of each project
    /// image its text writes, by that reference. A refusal raises `RenderDiagnosticError`;
    /// no other part of the board is laid out. The GIL is released while drawing.
    #[pyo3(signature = (placement, width, height, inset, title_shift, images))]
    fn draw(
        &self,
        py: Python<'_>,
        placement: &str,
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
            board.draw(book, placement, cell, &images)
        });
        let drawn = drawn.map_err(PyValueError::new_err)?.map_err(|d| coded_error(py, &d))?;
        let diagnostics = drawn
            .diagnostics
            .iter()
            .map(|d| wire_render::wire_diagnostic(d, d.params.get("chart_id").and_then(Value::as_str).map(str::to_string)))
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
    m.add_class::<LinkedRows>()?;
    m.add_class::<LinkedLegend>()?;
    m.add_class::<Clock>()?;
    m.add_class::<Host>()?;
    m.add_class::<RunVariables>()?;
    m.add_class::<QueryCut>()?;
    m.add_class::<RunFacts>()?;
    m.add_class::<Chrome>()?;
    m.add_class::<BoardRequest>()?;
    m.add_class::<RenderedCell>()?;
    m.add_class::<PreparedBoard>()?;
    m.add_class::<ShapedFonts>()?;
    m.add_function(wrap_pyfunction!(load_shaped_fonts, m)?)?;
    m.add_function(wrap_pyfunction!(render_board, m)?)?;
    m.add_function(wrap_pyfunction!(render_documents, m)?)
}
