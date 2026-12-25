//! A heatmap: a grid of cells over a nominal x and y, each filled by its row's color (a number on a gradient, or a
//! category's palette slot), with the legend on the strip the walked `legend.position` names (any edge, started or centered
//! along it): a numeric or date color's bar (`GradientLegend::over_ladder`, upright or lying across the strip), or a
//! category's filled squares (`SideLegend::squares`), the strip joined to the plot's fit and slid by `plot::key::Key`, the one
//! reading the geo maps share. The axes, the title
//! block, the plot's fit and the bar are the cartesian frame's own pieces (`plot::cartesian`,
//! `plot::negotiate`, `plot::gradient_legend`) over a zero-padding band scale in each direction, which
//! is the cell grid.
//!
//! Two readings are not
//! ported: the fit is Vega's three padding passes, where this one is the fixed point the other plots
//! settle on (quirk class Q2a), and an axis group lists its tick marks ahead of its labels.
//!
//! A heatmap bound into panels (`multiples:`) draws through [`super::heatmap_facet`].
//!
//! A heatmap has no height of its own: [`Height::Natural`] is the chart's content height at its width
//! under the card and chart padding (`Sizing::content_height`, `get_chart_content_height`), which is
//! the height the board's slot gives a plot. `Fill(h)` stretches the plot with the x label tilt
//! frozen, and `min_height` is the title band, the padding and the gutters around a plot of the least
//! height it may draw at: one pixel per row.
//!
//! Refused by name: an alignment or a band constraint (a heatmap honors neither),
//! an axis with a domain line, an upright color bar above the plot, a legend no smaller than its plot under
//! `align: center`, and a legend the side strip does not model. An axis's `ticks.offset` is the x axis's alone.

use bind::context::Context;
use crate::board::cut_marker::CutMarker;
use board_model::style::legend::LegendEdge;
use bind::bound::{CellLabelFace, LabelText, Frame, GradientKey, HeatCell, HeatColoring, Heatmap, Panels, Side as Edge, Tooltip};
use board_model::rule::Auto;
use board_model::style::marks::RectMarkStyle;
use board_model::style::style::Style;
use d3rs::scale::Band;
use diagnostic::{diag, Diagnostic};
use crate::pattern::LabelOn;
use crate::plot::bar_labels::{ground_node, pattern_ground};
use measure::shaped::FontBook;
use model_core::Engine;
use scene::{Attrs, Extent, Node, Role, Shape};

use crate::dash::{parse, svg_value};
use crate::contract::{aria_attrs, axis_description, ghost_layer, ghost_rule, link, mark_group, GhostRule, GhostRun, ItemRole};
use crate::family::{Constraints, Family, Height, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::placed_scope;
use crate::pattern::{Paint as PatternPaint, PatternPlan, OUTLINE_W};
use board_model::palette::PatternKind;
use crate::plot::band_axis::Thin;
use crate::plot::cartesian::{AuthoredAngle, axis_group, x_baseline, y_baseline, axis_items, band_axis, date_labels_y, Bands, discrete_description, heading_block, databox_rect, marks_background, parts, Env, Heading, Parts, Planned};
use crate::plot::gradient_legend::GradientLegend;
use crate::plot::strip_key::{Face as StripFace, StripKey};
use crate::plot::key::Key;
use crate::plot::cartesian::canvas_hex;
use crate::plot::legend::{entry_flow, wrap_columns, SideLegend, Unfit};
use crate::plot::negotiate::{body, negotiate, rounded, Fit};
use crate::plot::rules::Rules;
use crate::plot::value_axis::{GutterRule, Placement, Side};
use super::heatmap_facet;

/// `SYMBOL_LEGEND_TICK_COUNT`: the rungs a symbol legend standing for a bar aims at.
pub(crate) const SYMBOL_LEGEND_TICK_COUNT: usize = 5;

/// The half pixel on which a crisp one-pixel stroke stands.
const CRISP: f64 = 0.5;

/// What a heatmap decides at its natural height, frozen for the fill: the angle its x labels turn to,
/// which follows the card's width alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decisions {
    pub x_angle: f64,
}

/// A bound heatmap with what its card draws it in.
pub struct HeatmapCard<'a> {
    pub context: &'a Context,
    pub id: &'a str,
    /// Which placement of the chart this is (`knockout::placed_scope`).
    pub placement: usize,
    pub heat: &'a Heatmap,
    pub title: Option<&'a str>,
    pub subtitle: Option<&'a str>,
    pub frame: &'a Frame,
    /// The board scope's total style, whose chart title slot picks the title's width-tier face.
    pub placed: &'a Style,
    /// The board's `style.frame.card_padding`, which adds to the chart's own padding on every side.
    pub card_padding: f64,
    /// The card width whose tier picks the title's face: the chart's first placement's under an equal style.
    pub title_width: f64,
    /// A cut chart's marker, the last row of its title block.
    pub cut: Option<&'a CutMarker>,
}

/// An axis tick from `from` to `to` (`heatmap.rs::tick_line`).
pub fn tick_line(role: Role, from: (f64, f64), to: (f64, f64), color: &str, width: f64) -> Node {
    Node::line(role, from, to, Attrs::new().set("stroke", color).num("stroke-width", width))
}

/// What a cell's rect paints: its fill, the stroke attributes, its opacity and the description a hover reads.
pub struct RectPaint<'a> {
    pub fill: &'a str,
    pub stroke: &'a Attrs,
    pub opacity: f64,
    pub aria: Option<&'a str>,
}

/// The rect of cell number `datum` at `(x, y, width, height)` (`heatmap.rs::cell_nodes`).
pub fn cell_rect(datum: usize, at: (f64, f64, f64, f64), paint: &RectPaint) -> Result<Node, String> {
    Ok(Node::rect(
        Role::Mark { layer: 0, series: None, datum: Some(datum) },
        at,
        Attrs::new().set("fill", paint.fill).extend(paint.stroke.clone()).num("opacity", paint.opacity).extend(aria_attrs(paint.aria, ItemRole::RectMark)?),
    ))
}

/// A described cell is its own `marks` group, an undescribed one stands bare.
pub fn described(mark: Node, aria: Option<&str>) -> Result<Node, String> {
    match aria {
        Some(_) => mark_group("rect", "marks", vec![mark]),
        None => Ok(mark),
    }
}

/// The stroke that paints on a cell, as its color and width: none without both, a positive width, a color
/// that is no `none`, or a mark that is not fully transparent (`heatmap.rs::RectMark::painted_stroke`).
pub fn painted_stroke(color: Option<&str>, width: Option<f64>, opacity: Option<f64>) -> Option<(&str, f64)> {
    let (color, width) = (color?, width?);
    (width > 0.0 && color != "none" && opacity != Some(0.0)).then_some((color, width))
}

/// How far a painted stroke grows the cells' bounds: Vega's `boundStroke` expands them by the full stroke
/// width on every side (`heatmap.rs::RectMark::stroke_reach`).
pub fn stroke_reach(color: Option<&str>, width: Option<f64>, opacity: Option<f64>) -> f64 {
    painted_stroke(color, width, opacity).map_or(0.0, |(_, width)| width)
}

/// The cell stroke attributes Vega writes for a painted stroke: its color and width, then the cap and join
/// when styled, then the authored `dasharray` as Vega prints it (`RectMark::stroke_attrs`). A cell's stroke grows
/// the cells' bounds by `width` on every side.
pub fn stroke_attrs(color: &str, width: f64, (cap, join): (Option<&str>, Option<&str>), dasharray: Option<&str>) -> Result<Attrs, String> {
    let mut attrs = Attrs::new().set("stroke", color).set("stroke-width", width.to_string());
    if let Some(cap) = cap {
        attrs = attrs.set("stroke-linecap", cap);
    }
    if let Some(join) = join {
        attrs = attrs.set("stroke-linejoin", join);
    }
    if let Some(raw) = dasharray {
        attrs = attrs.set("stroke-dasharray", svg_value(&parse("heatmap", raw, false)?, false));
    }
    Ok(attrs)
}

/// An `auto` leaf is no value: a stroke leaf the theme leaves to the engine paints nothing.
fn value<T>(leaf: &Engine<T, Auto>) -> Option<&T> {
    match leaf {
        Engine::Value(leaf) => Some(leaf),
        Engine::Rule(_) => None,
    }
}

/// How a cell's rect draws: its opacity and stroke, and how far the stroke grows the cells' bounds.
pub(crate) struct CellMarks {
    opacity: f64,
    stroke: Attrs,
    /// The theme's stroke color and width as set, painted or not: a conditional rule that sets one keeps the other.
    stroke_color: Option<String>,
    stroke_width: Option<f64>,
    pub(crate) reach: f64,
}

impl CellMarks {
    pub(crate) fn of(rect: &RectMarkStyle) -> Result<Self, Diagnostic> {
        let opacity = match &rect.opacity {
            Engine::Value(opacity) => Some(opacity.get()),
            Engine::Rule(Auto::Auto) => None,
        };
        let style = rect.stroke.as_ref();
        let color = style.and_then(|stroke| value(&stroke.color)).map(|color| color.as_str());
        let width = style.and_then(|stroke| value(&stroke.width)).map(|width| width.get());
        let reach = stroke_reach(color, width, opacity);
        let raw = (color.map(str::to_string), width);
        let (Some(stroke), Some((color, width))) = (style, painted_stroke(color, width, opacity)) else {
            return Ok(Self { opacity: opacity.unwrap_or(1.0), stroke: Attrs::new(), stroke_color: raw.0, stroke_width: raw.1, reach });
        };
        let cap = stroke.cap.as_ref().and_then(value).map(|cap| cap.as_str());
        let join = stroke.join.as_ref().and_then(value).map(|join| join.as_str());
        Ok(Self { opacity: opacity.unwrap_or(1.0), stroke: stroke_attrs(color, width, (cap, join), stroke.dasharray.as_ref().map(|dash| dash.as_str()))?, stroke_color: raw.0, stroke_width: raw.1, reach })
    }
}

/// The paint of `value` on a pattern ramp over `[min, max]`: its step, inked in the end of the gradient the value leans to. A textured
/// diverging ramp steps by distance from its hinge, and a value at the hinge is plain canvas.
fn ramp_paint(plan: &PatternPlan, heat: &Heatmap, (min, max, colors): (f64, f64, &bind::color_scale::ContinuousColor), value: f64) -> Result<PatternPaint, Diagnostic> {
    let diverging = plan.spec().is_some_and(|spec| spec.scale == PatternKind::Diverging);
    let hinge = heat.texture.as_ref().map_or(0.0, |texture| texture.hinge);
    let end = if diverging && value < hinge { min } else { max };
    let hue = colors.fill(end);
    match &heat.texture {
        Some(texture) => match bind::color_scale::diverging_step(value, texture.hinge, (min, max), texture.shared_arm) {
            Some(step) => Ok(plan.step(step, &hue)?),
            None => Ok(PatternPaint::Color(texture.canvas.clone())),
        },
        None => Ok(plan.step(plan.step_of(value, min, max)?, &hue)?),
    }
}

/// The plan of a heatmap's pattern channel and each cell's paint under it: a ramp's step, a category's motif of its slot, any other cell its
/// plain fill. The tiles are defined in this order: the legend's entries first, then the cells.
pub(crate) fn paints(heat: &Heatmap, chart_id: &str) -> Result<(PatternPlan, Vec<PatternPaint>), Diagnostic> {
    let plan = match &heat.pattern {
        Some(pattern) => PatternPlan::new(chart_id, Some(pattern.resolved.clone()), &pattern.canvas)?,
        None => PatternPlan::default(),
    };
    // `tints`: every step and slot draws the flat tint the pattern library gives a mark too small for its tile.
    let plan = if heat.tints && heat.texture.is_none() { plan.tinted() } else { plan };
    match (&heat.coloring, plan.is_active()) {
        (HeatColoring::Categories { fills, domain }, true) => {
            for (rung, (&slot, hue)) in heat.slots.iter().zip(fills).enumerate() {
                plan.category(domain.get(rung).map(String::as_str), slot, rung, fills.len(), hue)?;
            }
        }
        (HeatColoring::Gradient { min, max, ticks, colors }, true) => {
            for &tick in ticks {
                ramp_paint(&plan, heat, (*min, *max, colors), tick)?;
            }
        }
        _ => {}
    }
    let paints = heat
        .cells
        .iter()
        .map(|cell| match (&heat.coloring, plan.is_active(), cell.slot, cell.value) {
            (HeatColoring::Gradient { min, max, colors, .. }, true, _, Some(value)) => ramp_paint(&plan, heat, (*min, *max, colors), value),
            (HeatColoring::Categories { fills, domain }, true, Some(slot), _) => {
                let value = heat.slots.iter().position(|&at| at == slot).and_then(|at| domain.get(at)).map(String::as_str);
                Ok(plan.category(value, slot, slot, fills.len(), cell.fill.as_deref().unwrap_or("none"))?)
            }
            _ => Ok(PatternPaint::Color(cell.fill.clone().unwrap_or_else(|| "none".to_string()))),
        })
        // A matched rule's color paints the cell whatever its scale or pattern; the legend keeps the scale's.
        .zip(&heat.cells)
        .map(|(paint, cell)| Ok(cell.patch.color.clone().map_or(paint?, PatternPaint::Color)))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    Ok((plan, paints))
}

/// The stepped strip key of a ramp-patterned numeric color: each step's paint, the scale's two ends as bind spelled them (`legend_numerals`),
/// and what the values count after the last (`heatmap/layout.rs::strip_key`). A strip wider than its card is refused.
fn strip_key(heat: &Heatmap, plan: &PatternPlan, title: Option<&str>, width: f64, book: &FontBook) -> Result<Option<StripKey>, Diagnostic> {
    let Some(ends) = &heat.strip_ends else { return Ok(None) };
    let (steps, ink) = plan.spec().and_then(|spec| Some((spec.steps?, spec.color.as_deref()?))).ok_or_else(|| diag::err_internal("a strip key steps a pattern ramp that carries its step count and ink"))?;
    let fills = (0..steps).map(|step| Ok(if heat.texture.is_some() { plan.step(step, ink)?.swatch("none", 0.0).fill } else { plan.step(step, ink)?.color().to_string() })).collect::<Result<Vec<_>, Diagnostic>>()?;
    let font = &heat.legend.style.base.label.element.font;
    let weight = crate::families::failed::Weight::of(&font.weight).attr();
    let axis = measure::fonts::css_weight_axis(&weight).map_err(diag::err_internal)?;
    let features: Vec<String> = font.features.iter().map(|feature| feature.as_str().to_string()).collect();
    let face = StripFace { family: font.family.as_ref(), size: font.size, weight: &weight, color: font.color.as_ref(), features: &features };
    let advance = |text: &str| book.run(text, &measure::shaped::Font { family: face.family, size: face.size, weight: axis, italic: false, features: face.features }).map(|run| run.advance);
    let strip = StripKey::new(&fills, ends.clone(), title.unwrap_or(""), &face, &advance).map_err(diag::err_internal)?;
    Ok(Some(strip.fits(width).map_err(Diagnostic::refused)?))
}

/// The cells on a plot of `plot`: a rect per cell on the band grid, each described by its hover text. A mirrored y
/// axis adds a ghost layer after them, an invisible rule per cell from its center back to the plot's origin, stroked in
/// its fill and described as the cell is (`heatmap.rs::cell_nodes`). A linked cell's rect and rule stand in its link. A rect
/// whose own value prints in its cell carries `data-dbt-printed`.
pub(crate) fn cell_nodes<'c>(context: &Context, heat: &Heatmap, bands: (&[String], &[String]), cells: impl Iterator<Item = (&'c HeatCell, &'c PatternPaint)>, plot: Size, marks: &CellMarks, mirrored: bool, (canvas, book): (&str, &FontBook)) -> Result<Vec<Node>, Diagnostic> {
    // A panel that narrows its bands stands each cell on its band's place among the panel's own.
    let place = |own: &[String], shared: &[String], at: usize| -> Result<usize, Diagnostic> {
        own.iter().position(|band| *band == shared[at]).ok_or_else(|| diag::err_internal("a panel's cell stands outside the bands its panel holds"))
    };
    let x = Band::new(bands.0.len(), [0.0, plot.width], 0.0, 0.0, 0.5, false);
    let y = Band::new(bands.1.len(), [0.0, plot.height], 0.0, 0.0, 0.5, false);
    let mut nodes = Vec::new();
    let mut rules = Vec::new();
    let mut labels = Vec::new();
    let mut described_label = false;
    let gap = heat.cell_gap(x.bandwidth.min(y.bandwidth));
    for (datum, (cell, cell_paint)) in cells.enumerate() {
        let aria = cell.tooltip.as_ref().map(Tooltip::text).or_else(|| cell.native_aria.clone());
        let (cx, cy) = (x.position(place(bands.0, &heat.x.domain, cell.x)?), y.position(place(bands.1, &heat.y.domain, cell.y)?));
        let mark = cell_paint.for_mark(x.bandwidth.min(y.bandwidth), "none", 0.0);
        // A patterned cell outlines in its ink in place of the theme's cell stroke.
        let outline = mark.ink.as_ref().map(|_| Attrs::new().set("stroke", mark.stroke.as_str()).num("stroke-width", OUTLINE_W));
        // A matched rule's stroke leaf sets its half of the theme's and keeps the other; a color with no width is no stroke.
        let ruled = match (&cell.patch.stroke, cell.patch.stroke_width, &outline) {
            (None, None, _) | (_, _, Some(_)) => None,
            (color, width, None) => match (color.as_ref().or(marks.stroke_color.as_ref()), width.or(marks.stroke_width)) {
                (Some(color), Some(width)) => Some(Attrs::new().set("stroke", color.as_str()).set("stroke-width", width.to_string())),
                _ => return Err(diag::err_conditional_rule_invalid("heatmap", "a stroke needs both `stroke.color` and `stroke.width`, and the theme sets no cell stroke to take the other from")),
            },
        };
        let stroke = outline.as_ref().or(ruled.as_ref()).unwrap_or(&marks.stroke);
        let paint = RectPaint { fill: mark.fill.as_str(), stroke, opacity: cell.patch.opacity.unwrap_or(marks.opacity), aria: aria.as_deref() };
        let linked = |node: Node| match &cell.href {
            Some(href) => link(Attrs::new().set("href", href.as_str()), heat.link_open, vec![node]),
            None => node,
        };
        let mut rect = cell_rect(datum, (cx + gap / 2.0, cy + gap / 2.0, x.bandwidth - gap, y.bandwidth - gap), &paint).map_err(diag::err_internal)?;
        // The plot stands at a fractional offset in its card, so only the renderer knows where a device pixel falls: each edge
        // rounds there on its own, a whole-pixel gap stays whole with no soft rim, and cells a gapped grid steps down to touching
        // meet with no soft seam.
        if heat.gap > 0.0 {
            rect.attrs = rect.attrs.quick("shape-rendering", "crispEdges");
        }
        if let (Some(face), Some(label)) = (&heat.labels, &cell.label) {
            let (ink, ground) = cell_label_ink(label.ink.as_deref(), &face.neutral, canvas, cell_paint.color(), &mark.label_on, label.names_series)?;
            let text = match &label.text {
                LabelText::Text(text) => text.clone(),
                LabelText::Day { day, aware } => legend_date_label(context, *day, *aware).map_err(diag::err_internal)?,
            };
            if let Some(text) = value_label((cx, cy, x.bandwidth, y.bandwidth), face, (&text, label.weight.as_deref(), &ink), aria.as_deref(), book).map_err(diag::err_internal)? {
                described_label |= aria.is_some();
                labels.extend(cell_label_ground(ground.as_deref(), &text, (cx, cy, x.bandwidth, y.bandwidth), face.size));
                labels.push(linked(text));
                // The x-ray shows whenever the pointer is on its card, so its value counts as printed too.
                if label.states_value {
                    rect.attrs = rect.attrs.quick("data-dbt-printed", "");
                }
            }
        }
        nodes.push(described(linked(rect), aria.as_deref()).map_err(diag::err_internal)?);
        if mirrored {
            let rule = GhostRule { aria: aria.as_deref(), x: cx + x.bandwidth / 2.0, y: cy + y.bandwidth / 2.0, stroke: cell_paint.color() };
            rules.push(linked(ghost_rule(&rule, GhostRun::ToOrigin).map_err(diag::err_internal)?));
        }
    }
    let labels = value_label_layer(labels, described_label).map_err(diag::err_internal)?;
    match heat.labels_xray {
        Some(on_hover) => nodes.push(crate::plot::xray::values(labels, on_hover)),
        None => nodes.extend(labels),
    }
    if !rules.is_empty() {
        nodes.push(ghost_layer(rules).map_err(diag::err_internal)?);
    }
    Ok(nodes)
}

/// A label keeps this much clear of its cell's edge, or it is omitted.
const LABEL_CELL_PADDING: f64 = 2.0;

/// `color` as `#rrggbb`.
pub fn hex(color: &str) -> Result<String, String> {
    let (r, g, b, _) = dbt_charts_color::parse_css_color(color)?;
    Ok(dbt_charts_color::rgb01_to_hex(r, g, b))
}

/// A cell label's ink: the `authored` one (a rule's or the labels' own font color), else whichever of the canvas color and
/// the board's `neutral` text ink reads better on the cell's `fill` (the canvas where it paints none), deepened only where
/// neither clears the floor.
pub fn label_ink(authored: Option<&str>, neutral: &str, canvas: &str, fill: &str) -> Result<String, String> {
    if let Some(ink) = authored {
        return Ok(ink.to_string());
    }
    let ground = if fill == "none" { canvas } else { fill };
    let contrast = |ink: &str| dbt_charts_color::wcag_contrast(&hex(ink)?, &hex(ground)?);
    let pick = if contrast(canvas)? >= contrast(neutral)? { canvas } else { neutral };
    dbt_charts_color::readable_ink_on_fill(pick, ground, dbt_charts_color::label_ink_min_contrast())
}

/// A cell label's `(ink, ground)`: over a tile the ground is the rectangle the bar value labels' law picks (`pattern_ground`) and the
/// ink the `authored` one, else what that law picks, except that a label `names_series` on a light tile is the tile's ink as it
/// reads on the canvas; elsewhere there is no ground and the ink reads on the cell's `fill`.
pub fn cell_label_ink(authored: Option<&str>, neutral: &str, canvas: &str, fill: &str, on: &LabelOn, names_series: bool) -> Result<(String, Option<String>), Diagnostic> {
    if !matches!(on, LabelOn::DarkPattern { .. } | LabelOn::LightPattern { .. }) {
        return Ok((label_ink(authored, neutral, canvas, fill).map_err(diag::err_internal)?, None));
    }
    let neutral = label_ink(authored, neutral, canvas, canvas).map_err(diag::err_internal)?;
    let (ink, ground) = pattern_ground(on, &neutral, canvas)?;
    let ink = match (authored, on) {
        (Some(authored), _) => authored.to_string(),
        (None, LabelOn::LightPattern { ink }) if names_series => crate::plot::series_names::band_ink(ink, canvas, 1.0, canvas).map_err(diag::err_internal)?,
        (None, _) => ink,
    };
    Ok((ink, Some(ground)))
}

/// The `ground` rectangle behind a cell's label `text`, kept inside the `cell` (`x, y, width, height`).
pub fn cell_label_ground(ground: Option<&str>, text: &Node, cell: (f64, f64, f64, f64), font_size: f64) -> Option<Node> {
    let fill = ground?;
    let Shape::Text { bounds: ink, .. } = &text.shape else { panic!("a cell label is a text") };
    let (x, y, w, h) = cell;
    Some(ground_node(fill, ink, &scene::Bounds { x1: x, y1: y, x2: x + w, y2: y + h }, font_size))
}

/// Vega's date legend label, `%b %d, %Y`: the date on the board zone's wall clock for an `aware` scale; a `NaN` date prints as d3
/// formats an invalid one.
pub fn legend_date_label(context: &Context, day: f64, aware: bool) -> Result<String, String> {
    use crate::time_labels::vl_default_format;
    use bind::temporal::TimeUnit;
    use d3rs::calendar::civil_from_days;
    if day.is_nan() {
        return Ok("NaN, 0NaN".to_string());
    }
    let day = if aware { bind::time_zone::wall_day(&context.zone, day)? } else { day };
    let (y, m, d) = civil_from_days(day.floor() as i64);
    vl_default_format(context, y, m, d, TimeUnit::YearMonthDate)
}

/// A cell's value label centered in `cell` (`x, y, width, height`), or `None` where it does not fit: the font never shrinks and
/// the text never overflows, so a shifted box that leaves less than [`LABEL_CELL_PADDING`] of the cell on a side is omitted
/// (`heatmap.rs::value_labels`). `aria` is the cell's description, which its label repeats.
pub fn value_label(cell: (f64, f64, f64, f64), face: &CellLabelFace, label: (&str, Option<&str>, &str), aria: Option<&str>, fonts: &impl crate::plot::rail::RailFonts) -> Result<Option<Node>, String> {
    let (cell_x, cell_y, cell_w, cell_h) = cell;
    let (text, rule_weight, ink) = label;
    let weight = rule_weight.unwrap_or(&face.weight);
    let width = fonts.painted(text, &face.family, face.size, weight)?;
    // The shifted box must stay inside the cell, so an offset narrows the room on both sides.
    if width + 2.0 * (LABEL_CELL_PADDING + face.dx.abs()) > cell_w || face.size + 2.0 * (LABEL_CELL_PADDING + face.dy.abs()) > cell_h {
        return Ok(None);
    }
    let x = cell_x + cell_w / 2.0 + face.dx;
    let middle = cell_y + cell_h / 2.0 + face.dy;
    let attrs = Attrs::new()
        .set("text-anchor", "middle")
        .vega("font-family", face.family.as_str())
        .num("font-size", face.size)
        .set("font-weight", weight)
        .set_if(face.slant.is_some(), "font-style", face.slant.clone().unwrap_or_default())
        .set("fill", ink)
        .extend(aria_attrs(aria, ItemRole::TextMark)?);
    let at = (x, middle + measure::baseline_shift("middle", face.size));
    Ok(Some(Node::text(Role::Label, at, attrs, text, crate::text_ink::text_ink(x, middle, width, face.size, "center", "middle").into())))
}

/// The labels of a heatmap's cells as the nodes they draw in: their own `layer_1_marks` group where any cell is described,
/// else bare.
pub fn value_label_layer(labels: Vec<Node>, described: bool) -> Result<Vec<Node>, String> {
    match (described, labels.is_empty()) {
        (_, true) => Ok(Vec::new()),
        (true, false) => Ok(vec![crate::contract::value_label_group("layer_1_marks", labels)?]),
        (false, false) => Ok(labels),
    }
}

/// The edges both of `a` and `b` reach past the plot.
fn union(a: Insets, b: Insets) -> Insets {
    Insets { top: a.top.max(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom), left: a.left.max(b.left) }
}


/// The tick marks of the x axis, one at each band's center on the whole pixel it floors to
/// (`layout.rs`: "a tick snaps to a whole pixel first"), from the plot's floor `start` to `offset` and one
/// tick's length past the axis's edge `edge`.
pub(crate) fn x_tick_nodes(planned: &Planned, ticks: &bind::bound::Ticks, (start, edge): (f64, f64)) -> Vec<Node> {
    let end = if planned.above { -planned.offset - ticks.length + CRISP } else { edge + planned.offset + CRISP + ticks.length };
    planned.tick_xs().map(|x| tick_line(Role::Axis, (x + CRISP, start), (x + CRISP, end), ticks.line.color.as_str(), ticks.line.width)).collect()
}

/// The tick marks of a y axis, one at each band's center on the whole pixel it floors to, beside the plot's
/// left or right edge.
fn y_tick_nodes(planned: &Planned, ticks: &bind::bound::Ticks, (left_edge, plot): (bool, Size)) -> Vec<Node> {
    planned
        .placement
        .rungs
        .iter()
        .filter(|rung| planned.prints_blank || !rung.text.is_empty())
        .map(|rung| {
            let at = planned.tick_at(rung.y) + CRISP;
            let (from, to) = if left_edge { (CRISP - ticks.length, CRISP) } else { (plot.width + CRISP, plot.width + CRISP + ticks.length) };
            tick_line(Role::Axis, (from, at), (to, at), ticks.line.color.as_str(), ticks.line.width)
        })
        .collect()
}

/// A band axis as planned: its placement over `text`, labels turned to `angle`, described over `channel`.
pub(crate) fn band_planned(placement: Placement, parts: &Parts, (channel, exact_x): (&str, bool), (text, skipped): (&[String], bool), (angle, label_inks): (f64, &[Option<String>])) -> Planned {
    Planned {
        grid: None,
        labels_above: false,
        above_snaps: true,
        above_lifts: false,
        ticks: None,
        offset: parts.offset,
        angle,
        labels: parts.labels.clone(),
        label_inks: label_inks.to_vec(),
        names: None,
        rows_down: false,
        title: parts.title.clone(),
        title_cut: parts.title_cut.clone(),
        placement,
        caption: axis_description(channel, parts.title_text.as_deref().map(crate::chrome::axis_caption::caption_title).as_deref(), "discrete", &discrete_description(text.len(), text)),
        mirror_caption: None,
        drops_overlapped: false,
        paints_every_label: false,
        exact_x,
        floor_ticks: true,
        prints_blank: !skipped,
        expr_lines: parts.expr.is_some(),
        unpainted: false,
        hidden: false,
        boundaries: None,
        parity: false,
        above: false,
        silent: false,
        ends_at_rest: false,
    }
}

impl Family for HeatmapCard<'_> {
    type Decisions = Decisions;

    /// The y title is cut, and warned, at the height the card is drawn at (`render_heatmap` wraps it in the slot's height).
    fn settled(natural: Vec<Diagnostic>, drawn: Vec<Diagnostic>) -> Vec<Diagnostic> {
        let y_title = |warning: &Diagnostic| warning.code == "WARN-AXIS-TITLE-TRUNCATED" && warning.params.get("authored_field").is_some_and(|field| field == "y_label");
        natural.into_iter().filter(|warning| !y_title(warning)).chain(drawn.into_iter().filter(y_title)).collect()
    }

    fn layout(&self, c: &Constraints<Decisions>, book: &FontBook) -> Result<Layout<Decisions>, Diagnostic> {
        // A label expression that throws leaves the grid no marks, as it does a bar.
        let heat = self.heat;
        let mut laid = if heat.panels == Panels::Single && crate::plot::label_view::reads(&heat.axes) { crate::plot::label_view::replay(None, || self.laid_out(c, book)) } else { self.laid_out(c, book) }.map_err(|failure| {
            crate::labels_expr::recode(failure, || crate::labels_expr::throw_diagnostic("heatmap", || crate::labels_expr::painted_no_marks(c.width, self.id.into(), self.heat.rows)))
        })?;
        laid.diagnostics.extend(crate::plot::legend::width_fallback_of(&bind::bound::AuthoredLegend { visible: self.heat.key_visible, ..self.heat.legend.clone() }, false, c.width, self.id));
        Ok(laid)
    }
}

impl HeatmapCard<'_> {
    /// Whether this faceted card's box is sized at its natural estimate, taller than the chart draws.
    pub fn boxed_at_natural_estimate(&self, width: f64) -> bool {
        self.heat.panels != Panels::Single && heatmap_facet::stands_upright_on_top(self.heat, width)
    }

    fn laid_out(&self, c: &Constraints<Decisions>, book: &FontBook) -> Result<Layout<Decisions>, Diagnostic> {
        let context = self.context;
        c.align.refuse_unhonored("a heatmap")?;
        let shift = c.band.unwrap_or_default();
        let heat = self.heat;
        let width = c.width;
        let placement = crate::plot::legend::tiny_top(heat.placement, width);
        let env = Env { book, context, rule: GutterRule::BAR_FIT, card_padding: self.card_padding, x_inset: None, x_spill: Default::default(), chart_id: self.id, placement: self.placement, legend: crate::plot::legend::Strip::Decide, strip_hidden: false, band: shift, railless: false, right_reserve: 0.0, legend_standoff: 0.0 };
        if heat.panels != Panels::Single {
            return heatmap_facet::draw_boxed(self, c, &env, book, placement);
        }
        let [y_style] = heat.axes.y.as_slice() else {
            return Err(diag::err_internal("a heatmap binds its one y axis"));
        };
        crate::plot::label_view::register_grid(&heat.x.domain, &heat.y.domain)?;
        let x_style = bind::bound::AxisStyle { labels: heat.axes.x.labels.clone().or_else(|| heat.axes.x.hidden_labels.clone()), ..heat.axes.x.clone() };
        let (mut x_parts, mut y_parts) = (parts(&x_style, true, heat.x.title.as_deref(), AuthoredAngle::Tilts)?, parts(y_style, true, heat.y.title.as_deref(), AuthoredAngle::Turns)?);
        x_parts.labels_unpainted = heat.axes.x.labels.is_none();
        // The x title wraps in the card's width and may overhang a narrower plot, as a facet's wraps in its panel's.
        if let (Some(text), Some(face)) = (heat.x.title.as_deref(), &x_parts.title) {
            x_parts.title_text = Some(heatmap_facet::wrapped_title(text, face, (width, 1.0), "x_label", &env)?);
            x_parts.wraps_title = true;
        } else if let Some(warning) = crate::plot::cartesian::hidden_title_warning(&heat.axes.x, "x_label", (width, 1.0), &env)? {
            diagnostic::warn(warning);
        }
        // A date x axis's labels are the ISO starts the band axis labels by the calendar ladder.
        let x_text = match heat.x_grain {
            Some(_) => heat.x.domain.clone(),
            None => x_parts.band_texts(context, "x", &heat.x.domain)?,
        };
        let x_frozen = c.frozen.map(|frozen| frozen.x_angle);
        let x_side = if x_parts.edge == Edge::Top { Side::Top } else { Side::Bottom };
        let mut x_axis = band_axis(Bands::Grid { text: &x_text, grain: heat.x_grain, fiscal: heat.x_fiscal, frozen: x_frozen, format: heat.x_format.as_deref(), within: None, pad_over: None }, &x_style, &x_parts, x_side, (width, width), false, &env)?;
        x_axis.geometry.at_start = heat.label_divides;
        // A tilted axis on the divides that parity thins lies level if level keeps at least as many labels.
        if heat.label_divides && x_frozen.is_none() && x_axis.axis.parity() && x_axis.axis.angle() != 0.0 {
            let mut level = band_axis(Bands::Grid { text: &x_text, grain: heat.x_grain, fiscal: heat.x_fiscal, frozen: Some(0.0), format: heat.x_format.as_deref(), within: None, pad_over: None }, &x_style, &x_parts, x_side, (width, width), false, &env)?;
            level.geometry.at_start = true;
            let shown = |plan: &crate::plot::band_axis::BandPlan<'_>| plan.axis.place(&plan.geometry, width).labels.iter().filter(|label| label.visible).count();
            if shown(&level) >= shown(&x_axis) {
                x_axis = level;
            }
        }
        let y_side = match y_parts.edge {
            Edge::Left => Side::Left,
            Edge::Right => Side::RightAway,
            Edge::Top | Edge::Bottom => return Err(diag::err_internal("a y axis stands on the left or right edge")),
        };
        // A `cols` row's title shift: the top padding grows by `body_dy` and the title rises back by `lift`.
        let ((pad_left, pad_right, pad_top, pad_bottom), lift) = shift.padded((self.frame.padding.left, self.frame.padding.right, self.frame.padding.top, self.frame.padding.bottom));
        let padding = Insets { top: pad_top + self.card_padding, right: pad_right + self.card_padding, bottom: pad_bottom + self.card_padding, left: pad_left + self.card_padding };
        // A date y's ladder reads the height the chart is drawn at (`cell.height`), which the labels' own gutter does
        // not move: laid out at the natural height, then again at the height that came out when it speaks otherwise.
        let natural = self.frame.sizing.content_height(width)? + padding.top + padding.bottom;
        // The y title wraps in the card's height and is cut there, as the x title wraps in its width (`wrap_title`).
        let mut y_title_warnings = Vec::new();
        if let (Some(text), Some(face)) = (heat.y.title.as_deref(), &y_parts.title) {
            let (wrapped, warned) = diagnostic::collect(|| heatmap_facet::wrapped_title(text, face, (match c.height { Height::Fill(filled) => filled, Height::Natural => natural }, 1.0), "y_label", &env));
            y_parts.title_text = Some(wrapped?);
            y_title_warnings = warned;
        } else {
            let extent = match c.height { Height::Fill(filled) => filled, Height::Natural => natural };
            y_title_warnings.extend(crate::plot::cartesian::hidden_title_warning(y_style, "y_label", (extent, 1.0), &env)?);
        }
        let y_text_at = |height: f64| match heat.y_grain {
            Some(grain) => date_labels_y(context, &heat.y.domain, (grain, heat.y_format.as_deref()), &x_style, y_style, &y_parts, height).map(|(texts, greedy)| (texts, greedy.map(Thin::Greedy))),
            None => y_parts.band_texts(context, "y", &heat.y.domain).map(|texts| (texts, Some(Thin::Parity))),
        };
        let attempt = |(y_text, greedy): &(Vec<String>, Option<Thin>)| -> Result<Result<Layout<Decisions>, (Vec<String>, Option<Thin>)>, Diagnostic> {
        let own_side = y_style.labels.as_ref().is_some_and(|labels| y_parts.labels_own_side(&labels.align, heat.y_grain.is_some()));
        let mut y_axis = band_axis(Bands::Grid { text: y_text, grain: None, fiscal: None, frozen: None, format: None, within: None, pad_over: None }, y_style, &y_parts, y_side, (width, width), own_side, &env)?;
        // A verbatim mirror repeats the y labels on the far edge, with no title (`mirror_axis.py` nulls it).
        let ghost_side = if y_side == Side::Left { Side::RightAway } else { Side::Left };
        let mut ghost_parts = y_style.mirror.then(|| parts(y_style, true, None, AuthoredAngle::Turns)).transpose()?;
        // The ghost hangs away from its edge, at the measured gutter the primary's own-side labels bake, and both edges anchor at it.
        if let (Some(ghost), true) = (ghost_parts.as_mut(), own_side) {
            ghost.padding = y_parts.own_side_padding(y_text, book)?;
        }
        y_axis.thin = *greedy;
        let mut ghost_axis = ghost_parts.as_ref().map(|ghost| band_axis(Bands::Grid { text: y_text, grain: None, fiscal: None, frozen: None, format: None, within: None, pad_over: None }, y_style, ghost, ghost_side, (width, width), false, &env)).transpose()?;
        if let Some(ghost) = ghost_axis.as_mut() {
            ghost.thin = *greedy;
            ghost.own_side = own_side;
        }
        // A y title longer than the plot hangs past its ends, which the fit counts (the ink union) and the least height does not.
        let y_title_reach = y_axis.title_reach()?;
        let y_gutter = |size: Size, titled: bool| -> Result<Insets, Diagnostic> {
            let primary = y_axis.place(size)?.gutter;
            let mut gutter = match &ghost_axis {
                Some(ghost) => union(primary, ghost.place(size)?.gutter),
                None => primary,
            };
            if titled {
                let over = (y_title_reach / 2.0 - size.height / 2.0).max(0.0);
                gutter = Insets { top: gutter.top.max(over), bottom: gutter.bottom.max(over), ..gutter };
            }
            Ok(gutter)
        };

        let heading = (self.title.is_some() || self.subtitle.is_some() || self.cut.is_some()).then_some(Heading { chart_id: self.id, style: self.placed, title: &self.frame.title, tier: self.title_width, cut: self.cut });
        let block = heading_block((self.title, self.subtitle), heading.as_ref(), width, (padding.left, padding.top - lift), padding.right, book)?;
        let band = block.as_ref().map(|(title, _)| &title.band);
        let marks = CellMarks::of(&heat.rect)?;
        let gradient_id = format!("heat_grad-{}", placed_scope(self.id, self.placement));
        // A strip key stands in the legend's place.
        let drawn = heat.legend.visible && heat.strip_ends.is_none();
        // A category legend's box is the same at any plot height; a color bar runs along the plot.
        // A mirror's ghost rules stroke the cells' colors, which turns a numeric color's bar into a symbol legend too: a
        // disc per rung of its ladder (`heatmap/layout.rs`: `ladder_symbols`).
        let side = placement.edge;
        let (plan, paints) = paints(heat, self.id)?;
        // A card of the tiny width tier runs its legend across its top strip whatever direction was authored (`tiny_top_legend`).
        let vertical = bind::legend::runs_vertical(&heat.legend.style.base, side) && !(crate::tier::WidthTier::of(width) == crate::tier::WidthTier::Tiny && !placement.overlay);
        // The strip names its values with the legend's title where the legend would show it.
        let legend_title = heat.legend_title.as_deref().filter(|_| !bind::legend::hides_title(&heat.legend.style.base, side, vertical));
        let strip = strip_key(heat, &plan, legend_title, width - padding.left - padding.right, book)?;
        let strip_h = strip.as_ref().map_or(0.0, |strip| strip.height);
        let ramp = plan.spec().is_some_and(|spec| spec.scale != PatternKind::Categorical);
        // The wrap runs over the categories' texts and never a numeric color's ladder.
        let flow = |domain: &[String]| entry_flow(&heat.legend.style.base, vertical, || wrap_columns(&heat.legend.style.base, domain, width, book));
        let symbols = match &heat.coloring {
            _ if !drawn => None,
            HeatColoring::Categories { domain, fills } => {
                let entries = heat.legend_order.iter().map(|&at| Ok((domain[at].clone(), plan.category(Some(&domain[at]), heat.slots[at], at, domain.len(), &fills[at])?.swatch("none", 0.0).fill))).collect::<Result<Vec<(String, String)>, Diagnostic>>()?;
                Some(SideLegend::squares(placement, flow(&heat.wrap_entries)?, &entries, legend_title, &heat.legend.style.base, book).map_err(Unfit::side)?)
            }
            HeatColoring::Gradient { min, max, ticks, colors } if y_style.mirror || ramp => {
                let entries = heat
                    .gradient_labels
                    .iter()
                    .zip(ticks)
                    .map(|(label, &tick)| {
                        // A pattern ramp stands for the gradient: a stepped swatch per rung.
                        let fill = match ramp {
                            true => ramp_paint(&plan, heat, (*min, *max, colors), tick)?.swatch("none", 0.0).fill,
                            false => colors.fill(tick),
                        };
                        Ok((label.clone(), fill))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                // A pattern ramp's rungs are filled squares, a mirror's ladder discs (`ramp_legend`).
                let rungs = if ramp { SideLegend::squares } else { SideLegend::discs };
                Some(rungs(placement, flow(&[])?, &entries, legend_title, &heat.legend.style.base, book).map_err(Unfit::side)?)
            }
            // A mirror's ghost rules stroke the cells' colors, so a date bar is a disc per rung of its ladder as well.
            HeatColoring::Dates { scale, ends } if y_style.mirror => {
                let (days, labels) = crate::plot::gradient_legend::ladder_at(context, scale, ends.as_deref(), None, SYMBOL_LEGEND_TICK_COUNT)?;
                let entries: Vec<_> = labels.into_iter().zip(days).map(|(label, day)| (label, scale.fill(day))).collect();
                Some(SideLegend::discs(placement, flow(&[])?, &entries, legend_title, &heat.legend.style.base, book).map_err(Unfit::side)?)
            }
            HeatColoring::Gradient { .. } | HeatColoring::Dates { .. } => None,
        };
        let legend = |plot: Size| -> Result<Option<Key>, Diagnostic> {
            match (&symbols, &heat.coloring) {
                (Some(symbols), _) => Ok(Some(Key::Symbols(symbols.clone()))),
                (None, HeatColoring::Gradient { min, max, ticks, colors }) if drawn => {
                    let bar = GradientLegend::over_ladder(context, (colors, (*min, *max)), (ticks, &heat.gradient_labels), (&heat.legend.style.base, legend_title, &heat.legend.tick), (placement, !vertical), &gradient_id, book, plot)?;
                    Ok(Some(Key::Bar(bar)))
                }
                (None, HeatColoring::Dates { scale, ends }) if drawn => {
                    let key = GradientKey { scale: scale.clone(), ends: ends.clone(), title: legend_title.map(str::to_string), base: heat.legend.style.base.clone(), plain: true, placement, format: None, tick: heat.legend.tick.clone() };
                    Ok(Some(Key::Bar(GradientLegend::lay_out(context, &key, &gradient_id, book, plot)?.labels_outside_block())))
                }
                (None, _) => Ok(None),
            }
        };

        // How far the axes' ink, the cells' stroke and the color bar reach past each edge of a plot of `size`.
        // What a strip stands past: the y axes' ink at its sides and the x axis's under the plot, not the cells' stroke
        // (`legend_origin`'s bounds are the axes').
        let strip_axis = |x: Insets, y: Insets| Insets { top: x.top, bottom: x.bottom, ..y };
        let reach = |size: Size, titled: bool| -> Result<Insets, Diagnostic> {
            let (x, y) = (x_axis.place(size)?.gutter, y_gutter(size, titled)?);
            let axes = Insets {
                top: x.top.max(y.top).max(marks.reach).max(strip_h),
                right: x.right.max(y.right).max(marks.reach),
                bottom: x.bottom.max(y.bottom).max(marks.reach),
                left: x.left.max(y.left).max(marks.reach),
            };
            Ok(match legend(size)? {
                Some(legend) => legend.widen(axes, size, strip_axis(x, y)),
                None => axes,
            })
        };
        // A y title longer than the plot hangs past it, a gutter that grows as the plot shrinks: the three fit passes
        // start from the view's whole height, the title band joining each pass's top margin before it rounds up.
        let fit_at = |height: f64| -> Result<Fit, Diagnostic> {
            let area = body(Rect { x: 0.0, y: 0.0, width, height }, padding, band, Insets::ZERO);
            let settled = negotiate(area, |size| reach(size, true))?;
            if y_title_reach <= settled.plot.height {
                return Ok(settled);
            }
            let band_height = band.map_or(0.0, |band| band.height());
            let whole = body(Rect { x: 0.0, y: 0.0, width, height }, padding, None, Insets::ZERO);
            rounded(whole, |size| reach(size, true).map(|gutter| Insets { top: gutter.top + band_height, ..gutter }))
        };

        let first = fit_at(natural)?;
        let floor = heat.y.domain.len() as f64;
        let around = reach(Size { width: first.plot.width, height: floor }, false)?;
        let min_height = padding.top + padding.bottom + band.map_or(0.0, |band| band.height()) + around.top.max(0.0) + floor + around.bottom.max(0.0);
        let natural = natural.max(min_height);
        let height = c.height.resolve(self.id, natural, min_height)?;
        if heat.y_grain.is_some() {
            let at_height = y_text_at(height)?;
            if at_height != (y_text.clone(), *greedy) {
                return Ok(Err(at_height));
            }
        }
        let Fit { plot, .. } = fit_at(height)?;
        let at = plot.size();

        let mut x_planned = band_planned(x_axis.place(at)?, &x_parts, ("X", true), (&heat.x.domain, x_axis.blanks), (x_axis.axis.angle().rem_euclid(360.0), &heat.x_label_fills));
        x_planned.boundaries = x_axis.boundary_xs(at.width);
        x_planned.parity = x_axis.axis.parity();
        x_planned.above = x_side == Side::Top;
        x_planned.unpainted = x_parts.labels_unpainted;
        let mut y_planned = band_planned(y_axis.place(at)?, &y_parts, ("Y", false), (&heat.y.domain, y_text.iter().any(String::is_empty)), (y_axis.axis.angle().rem_euclid(360.0), &[]));
        y_planned.parity = greedy.is_some();
        let touching = heat.gap > 0.0 && heat.cell_gap((at.width / heat.x.domain.len() as f64).min(at.height / heat.y.domain.len() as f64)) == 0.0;
        let drawn_ticks = |parts: &Parts| parts.ticks.clone().or_else(|| touching.then(|| parts.tick_look.clone()));
        let x_ticks = drawn_ticks(&x_parts).map(|ticks| x_tick_nodes(&x_planned, &ticks, if x_planned.above { (0.0, 0.0) } else { (at.height, at.height) })).unwrap_or_default();
        let y_ticks = drawn_ticks(&y_parts).map(|ticks| y_tick_nodes(&y_planned, &ticks, (y_parts.edge == Edge::Left, at))).unwrap_or_default();
        let ghost = match (&ghost_axis, &ghost_parts) {
            (Some(axis), Some(parts)) => {
                let mut planned = band_planned(axis.place(at)?, parts, ("Y", false), (&heat.y.domain, false), (axis.axis.angle().rem_euclid(360.0), &[]));
                planned.parity = greedy.is_some();
                let ticks = parts.ticks.as_ref().map(|ticks| y_tick_nodes(&planned, ticks, (ghost_side == Side::Left, at))).unwrap_or_default();
                Some(axis_group(book, &planned, ("y-axis", (y_baseline(if ghost_side == Side::Left { Edge::Left } else { Edge::Right }, at.width, 0.0)?, 0.0)), None, (at.height, at.height), false, &Rules::none(), ticks, true)?)
            }
            _ => None,
        };
        let rules = Rules::none();

        let mut inner = cell_nodes(context, heat, (&heat.x.domain, &heat.y.domain), heat.cells.iter().zip(&paints), at, &marks, ghost.is_some(), (&canvas_hex(self.frame), book))?;
        // A grained date axis's title is a mark of the chart after the axis group (`heatmap/layout.rs`); a category axis keeps it inside.
        let mut x_items = axis_items(book, &x_planned, None, (at.height, at.height), false, &rules, x_ticks, true)?;
        let x_title = (heat.x_grain.is_some() && x_planned.placement.title.is_some() && x_planned.title.is_some()).then(|| x_items.pop()).flatten();
        let x_group = [Some(crate::contract::axis_frame("x-axis", &x_planned.caption, (CRISP, x_baseline(at.height, x_planned.offset, x_planned.above)), x_items)), x_title].into_iter().flatten();
        let y_group = axis_group(book, &y_planned, ("y-axis", (y_baseline(y_parts.edge, at.width, 0.0)?, 0.0)), None, (at.height, at.height), false, &rules, y_ticks, true)?;
        // A mirrored y axis lists its primary ahead of the x axis and the ghost after it.
        match ghost {
            Some(ghost) => {
                inner.push(y_group);
                inner.extend(x_group);
                inner.push(ghost);
            }
            None => {
                inner.extend(x_group);
                inner.push(y_group);
            }
        }
        // A title stands directly above a legend on the top strip (`title_layout`: the fit's top bound less the
        // title's band), which is the card's top only while the fit has settled; an upright bar reaches higher than its
        // plot's own pass, and the title steps down to it.
        let mut title_drop = 0.0;
        if let Some(legend) = legend(at)? {
            let axis = strip_axis(x_axis.place(at)?.gutter, y_gutter(at, false)?);
            let origin = legend.placed(self.id, at, axis)?;
            if let (Some(band), true) = (band, side == LegendEdge::Top && !placement.overlay) {
                title_drop = plot.y + origin.1 - band.height() - padding.top;
            }
            inner.extend(legend.nodes(origin, &canvas_hex(self.frame)));
        }
        // The strip hangs over the plot's top edge, at the card's left padding.
        if let Some(strip) = &strip {
            inner.extend(strip.nodes((padding.left - plot.x, -strip_h)));
        }
        let mut children = vec![Node::rect(Role::Chrome, (0.0, 0.0, width, height), Attrs::new().set("fill", marks_background(self.frame)))];
        children.extend(plan.finish(true)?);
        if let (Some((title, _)), Some(heading)) = (&block, &heading) {
            let at = (padding.left, padding.top - lift + title_drop);
            title.record_offset(at, width - padding.left - padding.right);
            children.extend(title.nodes(at, heading.title));
        }
        if let Some(fill) = &self.frame.plot_fill {
            children.push(databox_rect(fill, plot.width, plot.height).translate(plot.x, plot.y));
        }
        children.push(Node::group(Role::Chrome, Attrs::new(), inner).translate(plot.x, plot.y));
        let root = Node::new(Role::Chrome, Attrs::new(), Shape::Svg { extent: Extent { width, height }, children });

        let insets = Insets { top: plot.y, right: width - plot.x - plot.width, bottom: height - plot.y - plot.height, left: plot.x };
        let mut diagnostics = match (&block, &c.frozen) {
            (Some((title, _)), None) => title.diagnostics.clone(),
            _ => Vec::new(),
        };
        diagnostics.extend(y_title_warnings.iter().cloned());
        Ok(Ok(Layout {
            nodes: crate::contract::tick_stubs_under_marks(vec![root]),
            data_box: plot,
            insets,
            min_height,
            title: block.as_ref().map(|(title, _)| title.metrics),
            decisions: Decisions { x_angle: x_axis.axis.angle() },
            diagnostics,
            wheel: None,
        }))
        };
        let mut y_labels = y_text_at(natural)?;
        // The ladder is a function of the height alone, so the second pass settles; a third would be a bug.
        for _ in 0..3 {
            match attempt(&y_labels)? {
                Ok(layout) => return Ok(layout),
                Err(at_height) => y_labels = at_height,
            }
        }
        Err(diag::err_internal("a date y axis's labels settle at the height they are drawn at"))
    }
}
