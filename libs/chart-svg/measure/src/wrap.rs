//! Breaking plain text into lines that fit a width.

use crate::fit::fit_lines;

/// `fit_lines(...).lines or [text]` against `measure`, and whether the line cap cut the text.
pub fn wrap_plain(measure: &dyn Fn(&str) -> Result<f64, String>, text: &str, width: f64, max_lines: usize) -> Result<(Vec<String>, bool), String> {
    let fitted = fit_lines(text, width, measure, Some(max_lines))?;
    Ok(if fitted.lines.is_empty() { (vec![text.to_string()], false) } else { (fitted.lines, fitted.cut) })
}
