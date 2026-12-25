//! The axis title's wrap (`measure::fit` is the one law that fits text to a width and a line limit).

use crate::plot::bars::CHROME_PX;

/// An axis title wraps to at most two lines inside its budget, `extent`
/// less the chrome its `panels` share. `measure` is the shaped width at the weight the title paints. A word wider
/// than the budget is ellipsized first: a split word is wrong output in a title. Returns the lines and whether authored
/// text was cut (such a word, or a third line).
pub fn wrap_axis_title(text: &str, extent: f64, panels: f64, measure: &dyn Fn(&str) -> Result<f64, String>) -> Result<(Vec<String>, bool), String> {
    let budget = (extent - CHROME_PX / panels).trunc().max(1.0);
    let authored: Vec<&str> = text.split_whitespace().collect();
    let words = authored.iter().map(|w| measure::fit::truncate(w, budget, measure)).collect::<Result<Vec<_>, _>>()?;
    let fitted = measure::fit::fit_lines(&words.join(" "), budget, measure, Some(2))?;
    if fitted.lines.is_empty() {
        return Ok((vec![text.to_string()], false));
    }
    Ok((fitted.lines, fitted.cut || words != authored))
}
