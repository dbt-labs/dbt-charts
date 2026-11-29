//! An axis's authored `color`, painted into the slots the chart did not author (`_axis_color.py`).

use board_model::rule::Auto;
use board_model::style::axis::AxisYStyle;
use diagnostic::{diag, Diagnostic};
use model_core::{Engine, Patch, Tri};

use crate::bound::AxisStyle;


const NO_INK_UNNAMED: &str = "axes is called by line, bar, area, scatter, histogram and heatmap only, not by ";
const NO_INK_HISTOGRAM: &str = "a histogram chart draws no series color";
const NO_INK_HEATMAP: &str = "a heatmap chart draws no series color";
const NO_INK_FIELD: &str = "the chart colors its marks by a field, so the axis holds several series";
const NO_INK_MEASURES: &str = "several measures share this axis";
const NO_INK_LAYERS: &str = "the layers share this axis, so it holds several series";
const NO_INK_LAYER_FIELD: &str = "the layer colors its marks by a field, so the axis holds several series";

/// What decides the one ink a y axis holds: the series color, or why the axis holds none.
pub type AxisInk = Result<String, &'static str>;

/// `base_axis_ink`: the one ink the base chart's y axis holds, and why there is none if not.
pub fn base_axis_ink(chart_type: &str, colored_by_field: bool, several_measures: bool, layers_share_axis: bool, series_ink: impl FnOnce() -> Result<String, Diagnostic>) -> Result<AxisInk, Diagnostic> {
    if !matches!(chart_type, "line" | "bar" | "area" | "scatter") {
        return Ok(Err(match chart_type {
            "histogram" => NO_INK_HISTOGRAM,
            "heatmap" => NO_INK_HEATMAP,
            other => return Err(diag::err_internal(format!("{NO_INK_UNNAMED}{other}"))),
        }));
    }
    if colored_by_field {
        return Ok(Err(NO_INK_FIELD));
    }
    if several_measures {
        return Ok(Err(NO_INK_MEASURES));
    }
    if layers_share_axis {
        return Ok(Err(NO_INK_LAYERS));
    }
    series_ink().map(Ok)
}

/// What the chart's own `axis_y` authored that a baked `color` leaves alone.
struct Own {
    grid_color: bool,
    grid_opacity: bool,
    labels_color: bool,
    title_color: bool,
}

fn own_of(own: Option<&Patch<AxisYStyle>>) -> Own {
    let Some(own) = own else { return Own { grid_color: false, grid_opacity: false, labels_color: false, title_color: false } };
    Own {
        grid_color: own.grid.color.is_some(),
        grid_opacity: own.grid.opacity.is_some(),
        labels_color: own.labels.label.font.color.is_some(),
        title_color: own.title.font.color.is_some(),
    }
}

/// The axis `color` as the chart's own `axis_y` authors it.
pub fn authored_color<'a>(own: Option<&'a Patch<AxisYStyle>>, scope: &'a board_model::style::style::Style) -> Option<&'a Engine<board_model::facet::Color, Auto>> {
    match own.map(|own| &own.color) {
        Some(Tri::Value(color)) => Some(color),
        Some(Tri::Null) => None,
        Some(Tri::Unset) | None => match scope.charts.axis_y.color.as_ref() {
            Tri::Value(color) => Some(color),
            Tri::Null | Tri::Unset => None,
        },
    }
}

/// `bake_axis_color`: `style`'s grid, labels and title painted with the axis `color`, except where the chart authored the slot.
/// `theme_grid` is the grid color the axis would draw, the contrast the baked opacity matches against `canvas`.
pub fn bake_axis_color(style: &mut AxisStyle, own: Option<&Patch<AxisYStyle>>, ink: &AxisInk, (canvas, theme_grid): (&str, &str), chart_id: &str, (scope, board_ink): (&board_model::style::style::Style, Option<&str>)) -> Result<(), Diagnostic> {
    let Some(color) = authored_color(own, scope) else { return Ok(()) };
    let color = match color {
        Engine::Value(color) => crate::derived::resolve_color_token(scope, color.as_str(), &format!("charts.{chart_id}.style.axis_y.color"), true)?,
        Engine::Rule(_) => match ink {
            Ok(ink) => ink.clone(),
            Err(reason) => return Err(diag::err_axis_color_auto_no_ink(format!("charts.{chart_id}.style.axis_y.color"), *reason)),
        },
    };
    let readable = readable(&color, canvas, board_ink)?;
    let own = own_of(own);
    if !own.grid_color {
        if let Some(grid) = style.grid.as_mut() {
            grid.color = color.clone();
            if !own.grid_opacity {
                grid.opacity = grid_opacity(&color, canvas, theme_grid)?;
            }
        }
    }
    if !own.labels_color {
        if let Some(labels) = style.labels.as_mut() {
            labels.face.color = readable.clone();
        }
    }
    if !own.title_color {
        if let Some(title) = style.title.as_mut() {
            title.face.color = readable;
        }
    }
    Ok(())
}

/// `ensure_readable_ink(color, canvas)`.
pub fn readable(color: &str, canvas: &str, board_ink: Option<&str>) -> Result<String, Diagnostic> {
    let rgba = color::parse_css_color(color).map_err(diag::err_internal)?;
    let hex = color::rgb01_to_hex(rgba.0, rgba.1, rgba.2);
    let ink = color::ensure_readable_ink(&hex, canvas, 4.5, board_ink).map_err(diag::err_internal)?;
    // A color that is already readable keeps the spelling it was written in.
    Ok(if ink == hex { color.to_string() } else { ink })
}

/// `_grid_opacity`: the opacity that lands `color` at the theme grid's canvas contrast.
pub fn grid_opacity(color: &str, canvas: &str, theme_grid: &str) -> Result<f64, Diagnostic> {
    let target = color::wcag_contrast(theme_grid, canvas).map_err(diag::err_internal)?;
    color::opacity_for_contrast(color, canvas, target).map_err(diag::err_internal)
}

/// What a layer's `axis_y` paints: a grid color with its opacity where the layer authors either or a `color` supplies them,
/// and the tick labels' text color where `color` is set.
pub struct LayerPaint {
    pub grid: Option<(String, Option<f64>)>,
    pub text: Option<String>,
}

/// `layer_axis_color`: a layer axis's grid with its `color` baked, and the readable text color. `ink` is the layer's
/// own (`None` for a layer that colors its marks by a field or by a gradient).
pub fn layer_axis_color(color: Option<&Engine<board_model::facet::Color, Auto>>, grid: Option<(Option<&str>, Option<f64>)>, ink: Option<&str>, (canvas, theme_grid): (&str, &str), field_path: &str, board_ink: Option<&str>) -> Result<LayerPaint, Diagnostic> {
    let (own_color, own_opacity) = grid.unwrap_or((None, None));
    let Some(color) = color else {
        return Ok(LayerPaint { grid: own_color.map(|own| (own.to_string(), own_opacity)), text: None });
    };
    let color = match color {
        Engine::Value(color) => color.as_str().to_string(),
        Engine::Rule(_) => ink.map(str::to_string).ok_or_else(|| {
            diag::err_axis_color_auto_no_ink(format!("{field_path}.axis_y.color"), NO_INK_LAYER_FIELD)
        })?,
    };
    let text = readable(&color, canvas, board_ink)?;
    let grid = match own_color {
        Some(own) => (own.to_string(), own_opacity),
        None => {
            let opacity = match own_opacity {
                Some(opacity) => opacity,
                None => grid_opacity(&color, canvas, theme_grid)?,
            };
            (color, Some(opacity))
        }
    };
    Ok(LayerPaint { grid: Some(grid), text: Some(text) })
}
