//! A separator line's resolved style, as the payload spells it.

use serde::Deserialize;

/// A separator line's resolved style — `DividerStyle`
/// (`compile/models/primitives.py`): whether it draws, its color and width, and
/// an optional dash pattern in pixels ("6 3"; unset is solid). Every slot is
/// complete in every theme, so nothing here has a default: a payload missing a
/// key refuses by name rather than drawing a guessed line.
#[derive(Deserialize, Clone, Debug)]
pub struct Divider {
    pub visible: bool,
    pub color: String,
    pub width: f64,
    #[serde(deserialize_with = "de_dasharray")]
    pub dasharray: Option<String>,
}

/// A divider that also reserves `gap` pixels between its line and the content
/// it separates (`style.footer.divider`, `style.charts.support_table.divider`).
#[derive(Deserialize, Clone, Debug)]
pub struct GappedDivider {
    #[serde(flatten)]
    pub line: Divider,
    pub gap: f64,
}

/// Production compiles a divider's dash pattern to space-joined numbers
/// (`DividerStyle._dasharray_is_numbers`); anything else is a stale payload.
fn de_dasharray<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let dasharray: Option<String> = Option::deserialize(d)?;
    if let Some(pattern) = &dasharray {
        if pattern.is_empty() || pattern.split(' ').any(|part| part.parse::<f64>().is_err()) {
            return Err(serde::de::Error::custom(format!(
                "divider dasharray must be space-joined numbers such as \"6 3\", got {pattern:?}"
            )));
        }
    }
    Ok(dasharray)
}

impl Divider {
    /// ` stroke-dasharray="…"` for a line production draws itself
    /// (`svg_utils.divider_dash_attr`): the compiled pattern fitted to the
    /// line's `length`, `""` when solid.
    pub fn dash_attr(&self, length: f64) -> String {
        match &self.dasharray {
            None => String::new(),
            Some(dasharray) => format!(" stroke-dasharray=\"{}\"", crate::dash::fit_pattern(dasharray, length, false)),
        }
    }

    /// `6,3` for a line Vega serializes (a Vega-Lite `rule` mark's `strokeDash`,
    /// joined by commas) fitted to the line's `length`, `None` when solid.
    pub fn vega_dash(&self, length: f64) -> Option<String> {
        let dasharray = self.dasharray.as_ref()?;
        let parts: Vec<String> = dasharray
            .split(' ')
            .map(|part| part.parse::<f64>().expect("validated in de_dasharray").to_string())
            .collect();
        Some(crate::dash::fit_pattern(&parts.join(","), length, false))
    }
}

