//! Authored YAML text edits across the host boundary: Python values in, edited
//! text out. Conversion only; the line edits are the `yaml` crate's and the
//! migration replay the `migrate` crate's.

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyFloat, PyInt, PyList, PyString};
use serde_json::Value as Json;
use yaml::patch::{self, Refused, Update};

fn refused(r: Refused) -> PyErr {
    PyValueError::new_err(r.0)
}

/// A leaf the setter writes: a string, number or bool, a list of those, or
/// `None` to delete.
fn leaf(obj: &Bound<'_, PyAny>) -> PyResult<Json> {
    if obj.is_none() {
        return Ok(Json::Null);
    }
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(Json::Bool(b.is_true()));
    }
    if obj.cast::<PyInt>().is_ok() {
        let n = match obj.extract::<i64>() {
            Ok(i) => serde_json::Number::from(i),
            Err(_) => serde_json::Number::from(obj.extract::<u64>()?),
        };
        return Ok(Json::Number(n));
    }
    if obj.cast::<PyFloat>().is_ok() {
        let f = obj.extract::<f64>()?;
        return serde_json::Number::from_f64(f)
            .map(Json::Number)
            .ok_or_else(|| PyValueError::new_err("a number JSON cannot hold (`.inf` or `.nan`)"));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Json::String(s.to_str()?.to_string()));
    }
    if let Ok(list) = obj.cast::<PyList>() {
        return list.iter().map(|item| leaf(&item)).collect::<PyResult<Vec<_>>>().map(Json::Array);
    }
    Err(PyTypeError::new_err(format!("cannot write {} as a YAML leaf", obj.get_type().name()?)))
}

/// `set_board_values(text, updates)`: `updates` is `[(path_segments, leaf_or_None)]`
/// in order. A `ValueError` names what the setter refuses.
#[pyfunction]
fn set_board_values(py: Python<'_>, text: &str, updates: Vec<(Vec<String>, Bound<'_, PyAny>)>) -> PyResult<String> {
    let updates = updates
        .into_iter()
        .map(|(path, value)| Ok(Update { path, value: leaf(&value)? }))
        .collect::<PyResult<Vec<_>>>()?;
    py.detach(|| patch::set_values(text, &updates)).map_err(refused)
}

/// `migrate_yaml_text(text, stop_target, file, meta)` -> `("current",)`,
/// `("written", text, changes, notices)` or `(error_kind, message)` with
/// `error_kind` one of `unsupported`, `incomplete`, `conflict`, `migration`
/// (the text cannot be rewritten safely) or `value` (the line writer refused).
/// A text the engine cannot parse is a coded `RenderDiagnosticError`.
#[pyfunction]
fn migrate_yaml_text<'py>(
    py: Python<'py>,
    text: &str,
    stop_target: Option<&str>,
    file: Option<&str>,
    meta: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let outcome = py.detach(|| migrate::rewrite_text(text, stop_target, file, meta));
    let tuple = match outcome {
        Ok(migrate::TextRewrite::Current) => ("current",).into_pyobject(py)?.into_any(),
        Ok(migrate::TextRewrite::Written { text, changes, notices }) => {
            ("written", text, changes, notices).into_pyobject(py)?.into_any()
        }
        Err(migrate::RewriteError::Parse(diagnostics)) => {
            return Err(match diagnostics.first() {
                Some(d) => crate::coded_error(py, d),
                None => PyValueError::new_err("the YAML could not be read"),
            });
        }
        Err(migrate::RewriteError::Plan(e)) => {
            let (kind, message) = match e {
                migrate::TextError::Unsupported(m) => ("unsupported", m),
                migrate::TextError::Incomplete(m) => ("incomplete", m),
                migrate::TextError::Conflict(m) => ("conflict", m),
                migrate::TextError::Migration(m) => ("migration", m),
            };
            (kind, message).into_pyobject(py)?.into_any()
        }
        Err(migrate::RewriteError::Migration(m)) => ("migration", m).into_pyobject(py)?.into_any(),
        Err(migrate::RewriteError::Refused(m)) => ("value", m).into_pyobject(py)?.into_any(),
    };
    Ok(tuple)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(set_board_values, m)?)?;
    m.add_function(wrap_pyfunction!(migrate_yaml_text, m)?)?;
    Ok(())
}
