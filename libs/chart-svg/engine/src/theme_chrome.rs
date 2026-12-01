//! A built-in theme's page-level colors and type, by name: what a host paints its own pages and chrome
//! (the dev server's intro and error pages, the nav strip) with, where no board is compiled.

use diagnostic::{diag, Diagnostic};
use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThemeChrome {
    pub background: String,
    pub accent: String,
    pub font_family: String,
    pub font_color: String,
    /// `variables.font.color`.
    pub muted: String,
    pub border_color: String,
    pub border_radius: f64,
    pub tooltip_radius: f64,
    /// The categorical palette's first color.
    pub brand: String,
    /// The single-series palette's first color.
    pub single_series_ink: String,
    pub input_background: String,
    pub input_border_color: String,
    pub input_border_dashed: bool,
}

/// The built-in theme `name`, resolved alone.
pub fn theme_chrome(name: &str) -> Result<ThemeChrome, Diagnostic> {
    let style = normalize::compile::theme_style(name, None).map_err(|e| diag::err_internal(e.to_string()))?;
    let total = &*style.total;
    let variables = &total.variables;
    Ok(ThemeChrome {
        background: total.background.as_str().to_string(),
        accent: total.accent.as_str().to_string(),
        font_family: total.font.family.as_str().to_string(),
        font_color: total.font.color.as_str().to_string(),
        muted: variables.font.color.as_str().to_string(),
        border_color: total.border.color.as_str().to_string(),
        border_radius: total.border.radius,
        tooltip_radius: total.charts.tooltip.border.radius,
        brand: bind::palette_of(total)?.into_iter().next().ok_or_else(|| diag::err_internal("the theme's categorical palette is empty"))?,
        single_series_ink: bind::single_series_ink(total)?,
        input_background: variables.input.background.as_str().to_string(),
        input_border_color: variables.border.color.as_str().to_string(),
        input_border_dashed: variables.border.dash_array.is_some(),
    })
}
