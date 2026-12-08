//! An axis title's reserve past the label band and its own placement, flat under or over an x axis or
//! rotated beside a y axis.

use scene::{Attrs, Chars, Escape, Node, Role, Run, Transform};

use crate::chrome::axis_style::{AxisTitleStyle, XEdge};
use crate::contract::{axis_title_attrs, LabelKey};
use crate::plot::rail::RailFonts;
use crate::text::line_height;

/// A title's lines past the first, in pixels: Vega draws newline-separated text
/// as `<tspan>`s `lineHeight` apart, and each extra line grows the axis.
pub fn extra_title_lines(text: &str, font_size: f64) -> f64 {
    text.matches('\n').count() as f64 * line_height(font_size)
}

/// Extra margin (px) an axis title band reserves beyond the tick-label band
/// it sits outside of — `0.0` when the title is hidden or has no text.
///
/// Matches the measured constant `title.font.size + title.padding`
/// (golden cases `charts/bar-charts_4` `category_columns_styled`,
/// `charts/area-charts_0` `signup_area`, `guides/getting-started_0`
/// `documents_chart` — all three reserve exactly this band beyond their
/// tick-label row/gutter, confirmed via `vl_convert`-rendered SVG geometry:
/// bottom-axis title baseline sits at `label_baseline + label_font_size +
/// title.padding`, and a rotated side-axis title's near edge sits at
/// `label_edge - (title.padding + 2.0)` — the two font-size terms cancel
/// exactly whenever `title.font.size == label.font.size`, which every
/// measured case does).
pub fn axis_title_band(style: &AxisTitleStyle, text: &str) -> f64 {
    if text.is_empty() || !style.visible.unwrap_or(true) {
        0.0
    } else {
        let size = style.font.size_or(11.0);
        size + style.padding.unwrap_or(10.0) + extra_title_lines(text, size)
    }
}

/// The pixel nudge a rotated (left/right) axis title sits past the tick
/// label's near edge, beyond `title.padding`: the `translate(0, -n)` in the
/// `rotate(...) translate(0,-n)` chain Vega emits after the title's own
/// placement, `n = round(0.21 * fontSize)` (the "bottom" baseline shift, the
/// same term `y_title_extra` reserves in the margin).
pub fn rotated_axis_title_nudge(font_size: f64) -> f64 {
    (0.21 * font_size).round()
}

/// A rotated (left/right) axis title's own additive reserve past the tick
/// label edge — Vega's real `axisTitleLayout`: `title.padding +
/// round(0.21·fontSize) + round(0.8·fontSize)`, rounding each term
/// independently rather than `axis_title_band`'s single `fontSize +
/// padding` sum (the two agree at the theme's default 11px title but
/// diverge at other sizes, since `0.21 + 0.8 != 1.0` before rounding).
/// `0.0` when the title is hidden or has no text. Shared by every arm
/// that reserves room for a rotated y-axis title past the label band, on
/// whichever edge the axis sits: `render_fit`'s ink union, `empty.rs`, and
/// both of `render_legacy`'s margin branches (the left one inside
/// `ceil(label_w + label_pad + y_title_extra)`).
pub fn y_title_extra(title: &AxisTitleStyle, text: &str) -> f64 {
    if axis_title_band(title, text) <= 0.0 {
        return 0.0;
    }
    let fs = title.font.size_or(11.0);
    title.padding.unwrap_or(10.0) + (0.21 * fs).round() + (0.8 * fs).round() + extra_title_lines(text, fs)
}

/// A bottom axis title's additive reserve below the label ink — `axisLayout`
/// (`vega.js:20353-20408`) places the title at `s + padding` (`axisTitleLayout`,
/// `vega.js:20422-20432`, `s` the label bounds' `y2`) and unions its bounds:
/// `title.padding`, then the title's own height, `fontSize` plus the
/// `round(0.79·fs) − round(0.8·fs)` gap between the "top" and "middle" baseline
/// shifts. `0.0` when the title is hidden or has no text. The x-axis twin of
/// `y_title_extra`.
pub fn x_title_extra(title: &AxisTitleStyle, text: &str) -> f64 {
    if axis_title_band(title, text) <= 0.0 {
        return 0.0;
    }
    let fs = title.font.size_or(11.0);
    title.padding.unwrap_or(10.0) + fs + crate::title::dy_quirk(fs) + extra_title_lines(text, fs)
}

/// A horizontal axis title's `<text>` at an already-negotiated `title_y`: the font resolution and
/// the `+0.5` crisp x every axis-group title inherits, shared by the flat-label law and the
/// rotated category axis's own Vega `axisTitleLayout` law. `None` when `axis_title_band` would
/// return `0.0` for this `text`/`style` pair.
pub fn axis_title_at(
    fonts: &impl RailFonts,
    text: &str,
    style: &AxisTitleStyle,
    center_x: f64,
    title_y: f64,
    key: Option<LabelKey>,
) -> Result<Option<Node>, String> {
    if axis_title_band(style, text) == 0.0 {
        return Ok(None);
    }
    // The title lives inside Vega's axis group, which the ticks and
    // gridlines already crisp-shift by +0.5 — the title inherits it too.
    let x = center_x + 0.5;
    axis_title_group(fonts, text, style, (x, title_y), None, x, key).map(Some)
}

/// A title's text runs: one line as characters, a wrapped title's lines as `<tspan>`s, those after the first
/// stepping `lineHeight` from `line_x`, and the whole title as a hover `<title>` where the wrap `cut` it.
pub fn title_runs(text: &str, size: f64, line_x: f64, cut: Option<&str>) -> Vec<Run> {
    let lines: Vec<&str> = text.split('\n').collect();
    let full = cut.map(|full| Run::Title(Chars::new(full, Escape::Attr)));
    full.into_iter().chain(lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let chars = vec![Run::Chars(Chars::new(*line, Escape::Attr))];
            match i {
                0 if lines.len() == 1 => Run::Chars(Chars::new(*line, Escape::Attr)),
                0 => Run::Tspan { x: None, y: None, dx: None, dy: None, attrs: Attrs::new(), runs: chars },
                _ => Run::Tspan { x: Some(line_x), y: None, dx: None, dy: Some(line_height(size)), attrs: Attrs::new(), runs: chars },
            }
        }))
        .collect()
}

/// The title group around `text` anchored at `at`, rotated by `turn` degrees about it when given; a
/// wrapped title's lines after the first step `lineHeight` from `line_x`.
fn axis_title_group(
    fonts: &impl RailFonts,
    text: &str,
    style: &AxisTitleStyle,
    at: (f64, f64),
    turn: Option<f64>,
    line_x: f64,
    key: Option<LabelKey>,
) -> Result<Node, String> {
    let f = &style.font;
    let size = f.size_or(11.0);
    let attrs = Attrs::new()
        .set("text-anchor", "middle")
        .vega("font-family", f.family_or("sans-serif"))
        .num("font-size", size).quick_some("font-style", f.style.as_deref())
        .set("font-weight", f.weight_str())
        .set("fill", f.color.as_deref().unwrap_or("#8A8C8F"));
    let runs = title_runs(text, size, line_x, None);
    let mut title = crate::text::node(fonts, Role::Axis, at, attrs, runs)?;
    if let Some(deg) = turn {
        title = title.with_transform(Transform::Rotate { deg, about: Some(at) });
    }
    Ok(Node::group(Role::Axis, axis_title_attrs(key.map(LabelKey::kind)), vec![title]))
}

/// [`emit_axis_title_bottom`] as a node.
pub fn axis_title_bottom(
    fonts: &impl RailFonts,
    text: &str,
    style: &AxisTitleStyle,
    center_x: f64,
    label_baseline_y: f64,
    label_font_size: f64,
    key: Option<LabelKey>,
) -> Result<Option<Node>, String> {
    let padding = style.padding.unwrap_or(10.0);
    axis_title_at(fonts, text, style, center_x, label_baseline_y + label_font_size + padding, key)
}

/// [`axis_title_flat`] as a node.
pub fn axis_title_flat(
    fonts: &impl RailFonts,
    text: &str,
    style: &AxisTitleStyle,
    center_x: f64,
    label_baseline_y: f64,
    label_font_size: f64,
    key: Option<LabelKey>,
    edge: XEdge,
) -> Result<Option<Node>, String> {
    match edge {
        XEdge::Bottom => axis_title_bottom(fonts, text, style, center_x, label_baseline_y, label_font_size, key),
        XEdge::Top => axis_title_at(
            fonts,
            text,
            style,
            center_x,
            label_baseline_y - label_font_size - style.padding.unwrap_or(10.0),
            key,
        ),
    }
}

/// A rotated (vertical) axis title for a left- or right-side axis,
/// centered on the plot's extent in that direction.
///
/// `label_edge_x` is the tick label band's outer edge (away from the plot) —
/// for a left axis, its leftmost pixel; for a right axis, its rightmost.
/// `sign` is `-1.0` for a left-side axis (rotate -90°, title sits further
/// left) and `1.0` for a right-side axis (rotate 90°, title sits further
/// right). No-op when `axis_title_band` would return `0.0`.
pub fn axis_title_rotated(
    fonts: &impl RailFonts,
    text: &str,
    style: &AxisTitleStyle,
    label_edge_x: f64,
    center_y: f64,
    sign: f64,
    key: Option<LabelKey>,
) -> Result<Option<Node>, String> {
    if axis_title_band(style, text) == 0.0 {
        return Ok(None);
    }
    let size = style.font.size_or(11.0);
    let padding = style.padding.unwrap_or(10.0);
    let angle = if sign < 0.0 { -90.0 } else { 90.0 };
    // Extra lines grow the title away from the plot; the last line keeps the
    // single-line baseline.
    let extra_lines = (text.split('\n').count() - 1) as f64 * line_height(size);
    let title_x = label_edge_x + sign * (padding + rotated_axis_title_nudge(size) + extra_lines);
    // The title lives inside Vega's axis group, which already crisp-shifts
    // by +0.5 in both coordinates — the title's y (its position ALONG the
    // axis) inherits it too, same as the bottom title's x above.
    let y = center_y + 0.5;
    axis_title_group(fonts, text, style, (title_x, y), Some(angle), title_x, key).map(Some)
}
