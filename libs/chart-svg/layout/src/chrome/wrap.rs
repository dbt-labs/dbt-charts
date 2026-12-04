//! The axis title's wrap (`measure::fit` is the one law that fits text to a width and a line limit). Moved from
//! chart-renderer (D-45); it imports it back.

use crate::plot::bars::CHROME_PX;

/// An axis title wraps to at most two lines inside its budget, `extent`
/// less the chrome its `panels` share. `measure` is the width at the weight the title paints, raw advances. A word wider
/// than the budget is ellipsized first: a split word is wrong output in a title. Returns the lines and whether authored
/// text was cut (such a word, or a third line).
pub fn wrap_axis_title(text: &str, extent: f64, panels: f64, measure: &dyn Fn(&str) -> Result<f64, String>) -> Result<(Vec<String>, bool), String> {
    let budget = (extent - CHROME_PX / panels).trunc().max(1.0);
    let authored: Vec<&str> = text.split_whitespace().collect();
    let words = authored.iter().map(|w| measure::fonts::truncate_by(w, budget, true, measure)).collect::<Result<Vec<_>, _>>()?;
    let fitted = measure::fit::fit_lines(&words.join(" "), budget, measure, Some(2))?;
    if fitted.lines.is_empty() {
        return Ok((vec![text.to_string()], false));
    }
    Ok((fitted.lines, fitted.cut || words != authored))
}

/// `WARN-AXIS-TITLE-TRUNCATED` for an axis title the wrap cut.
pub fn axis_title_truncated(chart_id: &str, authored_field: &str, text: &str) -> diagnostic::Diagnostic {
    diagnostic::Diagnostic::new(
        &diagnostic::codes::WARN_AXIS_TITLE_TRUNCATED,
        [("authored_field", serde_json::json!(authored_field)), ("authored_text", serde_json::json!(text)), ("chart_id", serde_json::json!(chart_id))],
    )
}
