//! The board grammar across the host boundary: its JSON Schema and the facts hosts read off it,
//! as JSON text, and its Markdown reference. The model is `normalize::grammar`'s.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

fn json(value: &impl serde::Serialize) -> PyResult<String> {
    serde_json::to_string(value).map_err(|e| PyValueError::new_err(e.to_string()))
}

#[pyfunction]
fn board_json_schema() -> PyResult<String> {
    let schema = normalize::grammar::board_json_schema()
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    json(&schema)
}

#[pyfunction]
fn board_design_schema() -> PyResult<String> {
    let schema = normalize::grammar::board_design_schema()
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    json(&schema)
}

#[pyfunction]
fn board_grammar() -> PyResult<String> {
    let grammar =
        normalize::grammar::grammar().map_err(|e| PyValueError::new_err(e.to_string()))?;
    json(&grammar)
}

#[pyfunction]
fn board_reference() -> PyResult<String> {
    normalize::reference::board_reference().map_err(|e| PyValueError::new_err(e.to_string()))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(board_json_schema, m)?)?;
    m.add_function(wrap_pyfunction!(board_design_schema, m)?)?;
    m.add_function(wrap_pyfunction!(board_grammar, m)?)?;
    m.add_function(wrap_pyfunction!(board_reference, m)?)?;
    Ok(())
}
