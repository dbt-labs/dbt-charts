//! `visibility`: the render-time warnings for colors an author typed that a reader would lose. Only a hex or CSS color
//! written in the board YAML is checked: a palette name, a theme slot, a role or a color the engine derives never warns, and
//! an unknown canvas never warns. A chart's own `style:` is read before its tokens resolve ([`Typed`]), because the resolved
//! style cannot tell a typed `#aaaaaa` from the theme's own. Each warning fires once per chart and the engine never repaints.

use board_model::style::style::Style;
use color::vision::{ciede2000, closest_red_green, lab_seen};
use color::{composite_over, is_chrome_token, is_color_token, parse_css_color, rgb01_to_hex, wcag_contrast, Rgba};
use color::{CONTEXT_MARK_MIN_RATIO, MARK_MIN_RATIO, PRIMARY_TEXT_MIN_RATIO, RED_GREEN_MIN_DELTA_E};
use diagnostic::{diag, Diagnostic};
use model_core::{Leaf, Tri};
use serde_json::Value;

use crate::bound::{self, Cartesian, Family, Mark, Paint, Plane, Shape};
use crate::derived::Placed;

/// What a chart's own `style:` types as colors, by authored key: the hex of each typed series paint, and the title and
/// KPI value ink as written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Typed {
    pub paints: Vec<(String, String)>,
    pub title: Option<String>,
    pub value: Option<String>,
}

/// `color` as the `#rrggbb` a series paints, when it is a color the author typed (not a token, not clear).
pub(crate) fn typed_hex(color: &str) -> Option<String> {
    if is_color_token(color) {
        return None;
    }
    let (r, g, b, a) = parse_css_color(color).ok()?;
    (a > 0.0).then(|| rgb01_to_hex(r, g, b))
}

/// `color` as `typed_color` keeps it for the check: the hex of a typed color, or a `chrome` token as written, which `of` resolves
/// against the scope's palettes. The neutral ramp is the one theme color an author reaches for as a mark, and its light stops lose
/// the reader as a pale hex does; the other palettes are the theme's own curated colors and never warn.
fn typed_color(color: &str) -> Option<String> {
    if is_color_token(color) {
        return is_chrome_token(color).then(|| color.to_string());
    }
    typed_hex(color)
}

fn palette_hexes(choice: &board_model::primitives::PaletteChoice) -> Vec<String> {
    match choice {
        board_model::primitives::PaletteChoice::Colors(colors) | board_model::primitives::PaletteChoice::Grayed(colors, _) => colors.iter().filter_map(|c| typed_color(c.as_str())).collect(),
        board_model::primitives::PaletteChoice::Name(_) => Vec::new(),
    }
}

/// The colors the own style `layer` of a chart of family `slot` types, before the cascade resolves its tokens.
pub fn typed_colors(slot: &str, layer: &<Style as Leaf>::Patch) -> Typed {
    let charts = &layer.charts;
    let mut typed = Typed::default();
    macro_rules! cartesian {
        ($family:ident, $own:ident => $mark:expr, $key:literal) => {{
            let $own = &charts.$family;
            if let Some(model_core::Engine::Value(color)) = $mark {
                typed.paints.extend(typed_color(color.as_str()).map(|hex| (hex, $key.to_string())));
            }
            if let Tri::Value(categorical) = &$own.cartesian.painted.color.categorical {
                for (field, choice) in [("palette", &categorical.palette), ("single_series_palette", &categorical.single_series_palette)] {
                    for hex in choice.iter().flat_map(palette_hexes) {
                        typed.paints.push((hex, format!("color.categorical.{field}")));
                    }
                }
            }
            if let Tri::Value(title) = &$own.cartesian.titled.title {
                typed.title = title.font.color.as_ref().map(|c| c.as_str().to_string());
            }
        }};
    }
    match slot {
        "bar" => cartesian!(bar, own => own.marks.bar.color.as_ref(), "marks.bar.color"),
        "line" => cartesian!(line, own => own.marks.line.stroke.color.as_ref(), "marks.line.stroke.color"),
        "area" => cartesian!(area, own => own.marks.area.color.as_ref(), "marks.area.color"),
        "scatter" => cartesian!(scatter, own => own.marks.point.point.color.as_ref(), "marks.point.color"),
        "kpi" => typed.value = charts.kpi.value.font.color.as_ref().map(|c| c.as_str().to_string()),
        _ => {}
    }
    typed
}

fn rgba_hex(color: Rgba) -> String {
    rgb01_to_hex(color.0, color.1, color.2)
}

fn over(top: Rgba, canvas: Rgba) -> String {
    let (r, g, b, _) = composite_over(top, (canvas.0, canvas.1, canvas.2, 1.0));
    rgb01_to_hex(r, g, b)
}

/// `WARN-LOW-TEXT-CONTRAST` for the `ink` a chart typed for `element`, held to the primary-text floor on `canvas`.
fn text(placed: &Placed, element: &str, key: &str, ink: &str, canvas: Rgba) -> Option<Diagnostic> {
    let top = parse_css_color(ink).ok().filter(|top| top.3 > 0.0)?;
    let (ink_hex, background) = (over(top, canvas), rgba_hex(canvas));
    let ratio = wcag_contrast(&ink_hex, &background).ok()?;
    if ratio >= PRIMARY_TEXT_MIN_RATIO {
        return None;
    }
    let id = placed.public_id;
    let key = format!("charts.{id}.style.{key}");
    let warning = diag::warn_low_text_contrast(format!("Chart '{id}': {element}"), ink_hex, background, ratio, PRIMARY_TEXT_MIN_RATIO, "headline", key.as_str());
    Some(warning.with_sink_param("chart_id", Value::from(id)).at_path(diagnostic::ModelPath(key.split('.').map(String::from).collect())))
}

/// What one series paints as `#rrggbb` over `canvas`, and whether the author typed it (and under which key).
fn typed_paint<'a>(paint: &Paint, canvas: Rgba, typed: &'a [(String, String)]) -> (String, Option<&'a str>) {
    let rgba = paint.rgba();
    let key = typed.iter().find(|(hex, _)| *hex == rgba_hex(rgba)).map(|(_, key)| key.as_str());
    (over(rgba, canvas), key)
}

fn subject(plane: &Plane) -> (&'static str, &'static str, &'static str) {
    match plane.layers().first().map(|layer| &layer.mark) {
        Some(Mark::Lines(_)) => ("the line", "is", "it"),
        Some(Mark::Areas(_)) => ("the area", "is", "it"),
        Some(Mark::Points { .. } | Mark::Dots(_)) => ("the points", "are", "them"),
        _ => ("the bars", "are", "them"),
    }
}

fn mark_contrast(placed: &Placed, plane: &Plane, canvas: Rgba, typed: &[(String, String)]) -> Option<Diagnostic> {
    let background = rgba_hex(canvas);
    let series = plane.series();
    let painted: Vec<(String, Option<&str>, f64)> = series
        .iter()
        .map(|s| {
            let (hex, key) = typed_paint(&s.paint, canvas, typed);
            let ratio = wcag_contrast(&hex, &background).ok()?;
            Some((hex, key, ratio))
        })
        .collect::<Option<_>>()?;
    let strongest = painted.iter().map(|(_, _, ratio)| *ratio).fold(f64::MIN, f64::max);
    let many = series.len() > 1;
    let (worst, floor) = painted
        .iter()
        .enumerate()
        .filter_map(|(at, (_, key, ratio))| {
            let floor = if !many || *ratio == strongest { MARK_MIN_RATIO } else { CONTEXT_MARK_MIN_RATIO };
            (key.is_some() && *ratio < floor).then_some((at, floor))
        })
        .min_by(|a, b| painted[a.0].2.total_cmp(&painted[b.0].2))?;
    let (hex, key, ratio) = &painted[worst];
    let (noun, verb, pronoun) = subject(plane);
    let name = if many { format!("series '{}'", series[worst].display) } else { noun.to_string() };
    let (verb, pronoun) = if many { ("is", "it") } else { (verb, pronoun) };
    Some(diag::warn_low_mark_contrast(placed.public_id, name, verb, hex.as_str(), background, *ratio, pronoun, key.as_deref()?, floor))
}

fn lookalike(placed: &Placed, plane: &Plane, canvas: Rgba, typed: &[(String, String)]) -> Option<Diagnostic> {
    let naming = plane.naming();
    let told_apart = naming.rail.is_some()
        || naming.asked_endpoints
        || !plane.line_palette().is_empty()
        || plane.pattern().is_some()
        || plane.frame().is_some_and(|frame| !frame.symbols.is_empty())
        || plane.layers().iter().any(|layer| matches!(layer.mark, Mark::Points { shape: Shape::Channel(_), .. }));
    if told_apart {
        return None;
    }
    let series = plane.series();
    series.windows(2).find_map(|pair| {
        let [first, second] = pair else { return None };
        let (first_hex, first_key) = typed_paint(&first.paint, canvas, typed);
        let (second_hex, second_key) = typed_paint(&second.paint, canvas, typed);
        first_key?;
        second_key?;
        let (first_rgb, second_rgb) = (rgba_hex(first.paint.rgba()), rgba_hex(second.paint.rgba()));
        // Two series a typical reader cannot tell apart either were painted alike on purpose and told apart some other way.
        let typical = ciede2000(lab_seen(&first_rgb, None).ok()?, lab_seen(&second_rgb, None).ok()?);
        let (reader, difference) = closest_red_green(&first_rgb, &second_rgb).ok()?;
        (typical >= RED_GREEN_MIN_DELTA_E && difference < RED_GREEN_MIN_DELTA_E).then(|| diag::warn_color_blind_lookalike(placed.public_id, first.display.as_str(), first_hex, second.display.as_str(), second_hex, reader.reader(), difference, RED_GREEN_MIN_DELTA_E))
    })
}

/// The visibility warnings of the chart `placed` drew as `chart`. `pins` are the board's typed category colors, by hex.
pub(crate) fn of(placed: &Placed, at: &board_model::ids::ItemId, chart: &bound::Chart, pins: &[(String, String)]) -> Vec<Diagnostic> {
    let own = placed.styles.own_typed.get(at).cloned().unwrap_or_default();
    let mut found = Vec::new();
    if let (Some(frame), Some(ink), Some(_)) = (&chart.frame, &own.title, &chart.title) {
        found.extend(text(placed, "the title", "title.font.color", ink, frame.canvas));
    }
    match &chart.family {
        Ok(Family::Cartesian(Cartesian::Plane(plane))) => {
            let Some(frame) = &chart.frame else { return found };
            let scope = format!("charts.{}.style", placed.public_id);
            let hex_of = |color: String| if is_color_token(&color) { crate::derived::resolve_color_token(placed.style, &color, &scope).ok().and_then(|hex| typed_hex(&hex)) } else { Some(color) };
            let mut typed: Vec<(String, String)> = own.paints.into_iter().filter_map(|(color, key)| Some((hex_of(color)?, format!("charts.{}.style.{key}", placed.public_id)))).collect();
            typed.extend(board_palettes(placed).into_iter().filter_map(|(color, key)| Some((hex_of(color)?, key))));
            typed.extend(pins.iter().cloned());
            found.extend(mark_contrast(placed, plane, frame.canvas, &typed));
            found.extend(lookalike(placed, plane, frame.canvas, &typed));
        }
        Ok(Family::Kpi(_)) => {
            if let (Some(ink), Tri::Unset | Tri::Null, Ok(canvas)) = (&own.value, &placed.own.charts.kpi.background, placed.canvas(&Tri::Unset, placed.style)) {
                if let Ok(canvas) = parse_css_color(&canvas) {
                    found.extend(text(placed, "the value", "value.font.color", ink, canvas));
                }
            }
        }
        _ => {}
    }
    found
}

/// The typed colors of the board scope's `charts.color.categorical` palette lists.
fn board_palettes(placed: &Placed) -> Vec<(String, String)> {
    let raw = placed.scope.raw();
    let Tri::Value(board) = &raw.charts.color.categorical else { return Vec::new() };
    [("palette", &board.palette), ("single_series_palette", &board.single_series_palette)]
        .into_iter()
        .flat_map(|(field, choice)| choice.iter().flat_map(palette_hexes).map(move |hex| (hex, format!("style.charts.color.categorical.{field}"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_typed_color_has_a_hex() {
        assert_eq!(typed_hex("#EEE").as_deref(), Some("#eeeeee"));
        assert_eq!(typed_hex("rgb(255, 0, 0)").as_deref(), Some("#ff0000"));
        assert_eq!(typed_hex("category.blue"), None);
        assert_eq!(typed_hex("category[1]"), None);
        assert_eq!(typed_hex("transparent"), None);
    }
}
