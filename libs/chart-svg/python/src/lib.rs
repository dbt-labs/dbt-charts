//! PyO3 bindings exposing the engine to Python as
//! `dbt_charts._engine`, shipped inside the `dbt-charts` wheel: maturin builds
//! it from `dbt-charts/pyproject.toml` on any `uv sync`, one `cp311-abi3` wheel
//! per platform. Its own Cargo workspace, so `cargo build` in `libs/chart-svg`
//! needs no Python toolchain.

mod board;
mod compile;
mod escape;
mod grammar;
mod markdown;
mod plan;
mod render;
mod sql;
mod text_edit;

use diagnostic::Diagnostic;
use chart_renderer::loaded_rows::LoadedRows;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::path::PathBuf;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pyo3::create_exception!(
    dbt_charts._engine,
    RenderDiagnosticError,
    PyValueError,
    "A render refused with a registered diagnostic; `.code` and `.params` carry it."
);

/// `json.loads` of a serialized value, so `params` arrive as plain Python data.
fn json_to_py<'py>(py: Python<'py>, value: &impl serde::Serialize) -> PyResult<Bound<'py, PyAny>> {
    let text = serde_json::to_string(value).map_err(|e| PyValueError::new_err(e.to_string()))?;
    py.import("json")?.call_method1("loads", (text,))
}

/// The `RenderDiagnosticError` for a refusal, `.code` and `.params` set. A
/// failure to build it is the error raised instead: nothing is swallowed.
fn coded_error(py: Python<'_>, diagnostic: &Diagnostic) -> PyErr {
    let build = || -> PyResult<PyErr> {
        // A re-keyed error reads as its cause does (`str(exc)` is the cause's text); `.params` stay
        // the re-keyed error's, and `.cause_params` are the cause's own, which the message is
        // rendered from.
        let cause = diagnostic.cause();
        let err = RenderDiagnosticError::new_err(cause.unwrap_or(diagnostic).to_string());
        let value = err.value(py);
        value.setattr("code", diagnostic.code)?;
        value.setattr("params", json_to_py(py, &diagnostic.params)?)?;
        value.setattr("cause_params", cause.map(|cause| json_to_py(py, &cause.params)).transpose()?)?;
        Ok(err)
    };
    build().unwrap_or_else(|failure| failure)
}

/// One query result parsed once: its rows, with every cell tag decoded, and
/// its declared column types. Built by `load_rows`, then shared by every
/// engine call that draws from the result.
#[pyclass(frozen, module = "dbt_charts._engine")]
struct Rows(Arc<LoadedRows>);

/// Parse `{"rows": [...], "schema": {column: type}}` into a shared `Rows`.
/// Python's `dumps_rows` writes the JSON. The GIL is released while parsing.
#[pyfunction]
fn load_rows(py: Python<'_>, rows_json: &str) -> PyResult<Rows> {
    let loaded = py.detach(|| LoadedRows::from_json(rows_json).map_err(Diagnostic::from));
    loaded.map(|loaded| Rows(Arc::new(loaded))).map_err(|diagnostic| coded_error(py, &diagnostic))
}

/// The body of a board's `<style>` for its `emoji_mode` (`monochrome`, `system-default` or `disabled`).
#[pyfunction]
fn board_stylesheet(emoji_mode: &str) -> PyResult<String> {
    engine::stylesheet::board_stylesheet(emoji_mode).map_err(PyValueError::new_err)
}

/// PNG of a board SVG at `scale`, text shaped from `fonts_dir` (`chart_renderer::rasterize`).
/// Raises `ValueError` for an SVG or fonts dir the exporter refuses.
#[pyfunction]
fn svg_to_png<'py>(py: Python<'py>, svg: &str, scale: f32, fonts_dir: PathBuf) -> PyResult<Bound<'py, PyBytes>> {
    let png = py.detach(|| chart_renderer::rasterize::svg_to_png(svg, scale, &fonts_dir));
    png.map(|bytes| PyBytes::new(py, &bytes)).map_err(PyValueError::new_err)
}

/// PDF of a board SVG with selectable text, shaped from `fonts_dir`. Raises like `svg_to_png`.
#[pyfunction]
fn svg_to_pdf<'py>(py: Python<'py>, svg: &str, fonts_dir: PathBuf) -> PyResult<Bound<'py, PyBytes>> {
    let pdf = py.detach(|| chart_renderer::rasterize::svg_to_pdf(svg, &fonts_dir));
    pdf.map(|bytes| PyBytes::new(py, &bytes)).map_err(PyValueError::new_err)
}

/// A dashed border's pattern stretched so a closed outline `length` px long holds whole periods
/// (an open stroke, `closed` false, starts and ends on ink): the engine's `layout::dash` law.
#[pyfunction]
fn fit_dash(dashes: Vec<f64>, length: f64, closed: bool) -> Vec<f64> {
    layout::dash::fit_list(&dashes, length, closed)
}

/// [`fit_dash`] over an authored `stroke-dasharray` string, printed as the engine prints it.
#[pyfunction]
fn fit_dash_pattern(pattern: &str, length: f64, closed: bool) -> String {
    layout::dash::fit_pattern(pattern, length, closed)
}

/// The outline length of a `w` by `h` rect with corner radius `rx`, as SVG draws it.
#[pyfunction]
fn rect_perimeter(w: f64, h: f64, rx: f64) -> f64 {
    layout::dash::rect_perimeter(w, h, rx)
}

/// Parse a custom chart template in the engine that renders it; the error
/// message names the line. Compile runs this so a template the engine cannot
/// parse fails at compile, not at render.
#[pyfunction]
fn check_template(source: &str) -> PyResult<()> {
    custom::template::check_template(source).map_err(PyValueError::new_err)
}

/// How many geo documents this process has decoded rather than served from the
/// engine's content-addressed geometry cache.
#[pyfunction]
fn geometry_decodes() -> usize {
    bind::geo_source::geometry_decodes()
}

#[pyfunction]
fn languages() -> Vec<&'static str> {
    display_text::language::LANGUAGES.to_vec()
}

/// The language a d3 time locale name implies (`de-DE` -> `de`); `None` (a
/// custom definition) or a locale with no catalog is `en`.
#[pyfunction]
fn language_for_time_locale(name: Option<&str>) -> &'static str {
    display_text::language::language_of_time_locale(name)
}

/// The d3-format locale names the engine vendors, sorted.
#[pyfunction]
fn number_locales() -> Vec<&'static str> {
    display_text::locale::NUMBER_LOCALES.to_vec()
}

/// The d3-time-format locale names the engine vendors, sorted.
#[pyfunction]
fn time_locales() -> Vec<&'static str> {
    display_text::locale::TIME_LOCALES.to_vec()
}

/// d3's number locale definition `tag` names, as JSON text; an unknown tag
/// raises `ValueError`.
#[pyfunction]
fn number_locale(tag: &str) -> PyResult<&'static str> {
    display_text::locale::number_locale(tag).map_err(PyValueError::new_err)
}

/// d3's time locale definition `tag` names, as JSON text; an unknown tag
/// raises `ValueError`.
#[pyfunction]
fn time_locale(tag: &str) -> PyResult<&'static str> {
    display_text::locale::time_locale(tag).map_err(PyValueError::new_err)
}

/// Number locale `tag`'s magnitude words, `(analytic, narrative)`: thousand,
/// million, billion, trillion each; an unknown tag raises `ValueError`.
#[pyfunction]
fn magnitude_words(tag: &str) -> PyResult<([String; 4], [String; 4])> {
    let words = display_text::locale::magnitude_words(tag).map_err(PyValueError::new_err)?;
    Ok((words.analytic.clone(), words.narrative.clone()))
}

/// The index (0 Sunday) of the first weekday CLDR gives time locale `tag`'s
/// region; an unknown tag raises `ValueError`.
#[pyfunction]
fn week_start(tag: &str) -> PyResult<usize> {
    display_text::locale::week_start(tag).map_err(PyValueError::new_err)
}

/// Message `id` in `lang`: `n` picks a plural form and fills `{n}`, `args`
/// fill the other placeholders. An unknown language or id, a missing or unused
/// arg, or a plural message with no `n` raises `ValueError`.
#[pyfunction]
#[pyo3(signature = (lang, id, n=None, args=None))]
fn message(
    lang: &str,
    id: &str,
    n: Option<u64>,
    args: Option<HashMap<String, String>>,
) -> PyResult<String> {
    let args = args.unwrap_or_default();
    let pairs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    display_text::language::message(lang, id, n, &pairs).map_err(PyValueError::new_err)
}

/// A Vega expression over the numeric expression `x` evaluating to the CLDR
/// plural category `lang` gives that (possibly fractional) count.
#[pyfunction]
fn plural_expr(lang: &str, x: &str) -> PyResult<String> {
    display_text::language::plural_expr(lang, x).map_err(PyValueError::new_err)
}

/// The forms of plural message `id` in `lang`, by CLDR category, in category
/// order so the specs built from them are stable across processes.
#[pyfunction]
fn message_forms(lang: &str, id: &str) -> PyResult<BTreeMap<String, String>> {
    display_text::language::forms(lang, id)
        .cloned()
        .map_err(PyValueError::new_err)
}

/// Letter-case `text` per `case` in `lang`'s title rules (`title` follows the
/// catalog's `case.title_style`).
#[pyfunction]
fn apply_case(lang: &str, text: &str, case: &str) -> PyResult<String> {
    display_text::case::apply_case_in(lang, text, case).map_err(PyValueError::new_err)
}

/// The words ahead of the warehouse's text on the error card of a query that failed in host step `name`
/// (`file_source`); an unknown step raises `ValueError`.
#[pyfunction]
fn operation_lead(name: &str) -> PyResult<&'static str> {
    diagnostic::Operation::parse(name)
        .map(diagnostic::Operation::lead)
        .ok_or_else(|| PyValueError::new_err(format!("{name} is not an operation")))
}

#[pymodule]
fn _engine(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Rows>()?;
    m.add_function(wrap_pyfunction!(load_rows, m)?)?;
    m.add_function(wrap_pyfunction!(operation_lead, m)?)?;
    m.add_function(wrap_pyfunction!(board_stylesheet, m)?)?;
    m.add_function(wrap_pyfunction!(svg_to_png, m)?)?;
    m.add_function(wrap_pyfunction!(svg_to_pdf, m)?)?;
    m.add_function(wrap_pyfunction!(geometry_decodes, m)?)?;
    m.add_function(wrap_pyfunction!(check_template, m)?)?;
    m.add_function(wrap_pyfunction!(fit_dash, m)?)?;
    m.add_function(wrap_pyfunction!(fit_dash_pattern, m)?)?;
    m.add_function(wrap_pyfunction!(rect_perimeter, m)?)?;
    m.add_function(wrap_pyfunction!(languages, m)?)?;
    m.add_function(wrap_pyfunction!(language_for_time_locale, m)?)?;
    m.add_function(wrap_pyfunction!(number_locales, m)?)?;
    m.add_function(wrap_pyfunction!(time_locales, m)?)?;
    m.add_function(wrap_pyfunction!(number_locale, m)?)?;
    m.add_function(wrap_pyfunction!(time_locale, m)?)?;
    m.add_function(wrap_pyfunction!(magnitude_words, m)?)?;
    m.add_function(wrap_pyfunction!(week_start, m)?)?;
    m.add_function(wrap_pyfunction!(message, m)?)?;
    m.add_function(wrap_pyfunction!(plural_expr, m)?)?;
    m.add_function(wrap_pyfunction!(message_forms, m)?)?;
    m.add_function(wrap_pyfunction!(apply_case, m)?)?;
    board::register(m)?;
    text_edit::register(m)?;
    markdown::register(m)?;
    compile::register(m)?;
    grammar::register(m)?;
    plan::register(m)?;
    render::register(m)?;
    m.add("RenderDiagnosticError", m.py().get_type::<RenderDiagnosticError>())?;
    Ok(())
}
