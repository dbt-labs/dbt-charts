//! A font file's text measurement for Python readers: `measure::fonts::FontMeasurer`.

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;

/// Text widths and vertical metrics of one font face, at a variable font's `weight` when given.
#[pyclass(frozen, module = "dbt_charts._engine")]
struct FontMeasurer(measure::fonts::FontMeasurer);

#[pymethods]
impl FontMeasurer {
    /// Raises `RuntimeError` for a font file that is missing or does not parse, and `ValueError` for a
    /// `weight` on a font with no `wght` axis.
    #[new]
    #[pyo3(signature = (font_path, font_number=0, weight=None))]
    fn new(py: Python<'_>, font_path: &str, font_number: u32, weight: Option<f32>) -> PyResult<Self> {
        let data = std::fs::read(font_path).map_err(|e| PyRuntimeError::new_err(format!("font {font_path:?} did not load: {e}")))?;
        let measurer = py
            .detach(|| measure::fonts::FontMeasurer::try_from_bytes(font_path, data, font_number, weight))
            .map_err(PyValueError::new_err)?;
        if !measurer.is_available() {
            return Err(PyRuntimeError::new_err(format!("font {font_path:?} did not load")));
        }
        Ok(FontMeasurer(measurer))
    }

    /// The width in pixels of `text` at `font_size` with the OpenType `features` on; a feature that is
    /// not a four-letter tag, or whose lookup is not a single substitution, raises `ValueError`.
    #[pyo3(signature = (text, font_size, features=Vec::new()))]
    fn measure(&self, text: &str, font_size: f64, features: Vec<String>) -> PyResult<f64> {
        self.0.measure_featured(text, font_size, &features).map_err(PyValueError::new_err)
    }

    /// Whether the character `ch` maps to a real glyph; the empty string has none.
    fn has_glyph(&self, ch: &str) -> PyResult<bool> {
        let mut chars = ch.chars();
        match (chars.next(), chars.next()) {
            (None, _) => Ok(false),
            (Some(c), None) => Ok(self.0.has_glyph(c)),
            _ => Err(PyValueError::new_err(format!("has_glyph takes one character, got {ch:?}"))),
        }
    }

    #[getter]
    fn supports_weight(&self) -> bool {
        self.0.supports_weight()
    }

    #[getter]
    fn ascent_em(&self) -> f64 {
        self.0.ascent_em()
    }

    #[getter]
    fn descent_em(&self) -> f64 {
        self.0.descent_em()
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<FontMeasurer>()
}
