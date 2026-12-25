//! A bar's value labels: where each sits against its bar, whether it fits, the ink it takes and the
//! text node it prints as. [`value_labels`] paints one of the text layers bind
//! binds over a bar (`bind::bound::BarLabels`): its labels in bind's order, each on its own bar.

use std::collections::HashMap;

use bind::context::Context;
use bind::bound::{BarLabels, Href, LabelKind, LabelSite, RowRef, SpanLabel};
use board_model::primitives::LinkOpen;
use board_model::facet::FontWeightValue;
use board_model::style::marks::BarLabelPosition;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{self, FontBook};
use serde_json::Value;
use scene::{Attrs, Bounds, Node, Role, Shape, Transform};

use crate::contract::{aria_attrs, linked_receded, mark_group, value_label_group, ItemRole};
use super::constants::LABEL_FIT_LINE_HEIGHT_MULTIPLIER;
use crate::chrome::font::weight_css;
use crate::geom::{Insets, Size};
use crate::labels_expr::colors::Color;
use crate::pattern::{Dot, LabelOn, Tiling, STACK_EDGE_W};
use crate::plot::annotation::{intersection, rule_gray, DataMark};
use crate::plot::seat::{Own, Seats, CLEAR_PX};
use bind::value_labels::LeftOut;
use crate::plot::placement::{label_budget, path_distance, Obstacle, EPS};
use crate::plot::torn_outlier::Torn;
use crate::selected::Recede;
use crate::text_ink;
use crate::vega_bounds::Bounds as Ink;

/// `style` with each run of its value labels, caps and cut-bar texts repainted once `axis`, the value axis beside them,
/// draws its ladder along `length` px (`value_axis::run_format`); `None` where no run changes. A ranged bar's change still
/// leads with its sign and any other label prints a bound rather than a bare zero, as bind printed them.
pub fn with_runs(context: &Context, style: &bind::bound::BarStyle, axis: &bind::bound::ValueAxis, length: f64, spacing: d3rs::ticks::Spacing) -> Result<Option<bind::bound::BarStyle>, Diagnostic> {
    let torn = style.torn.as_ref().is_some_and(|torn| torn.run.is_some());
    let off = style.off_chart.as_ref().is_some_and(|off| off.run.is_some());
    if !torn && !off && style.labels.iter().all(|layer| layer.run.is_none()) {
        return Ok(None);
    }
    let locale = &context.number_locale;
    let mut style = style.clone();
    for layer in &mut style.labels {
        let Some(run) = &layer.run else { continue };
        let format = crate::plot::value_axis::run_format(run, axis, length, spacing)?;
        let paint = |value: f64| format.paint_label(locale, value);
        for site in layer.sites.iter_mut().filter(|site| site.text.is_some()) {
            site.text = Some(match site.span.and_then(|span| span.label().lead()) {
                Some(sign) => format!("{sign}{}", format.paint_house(locale, site.value)?),
                None => paint(site.value)?,
            });
        }
    }
    let ends = [style.torn.as_mut().map(|torn| (&torn.run, &mut torn.texts)), style.off_chart.as_mut().map(|off| (&off.run, &mut off.texts))];
    for (run, texts) in ends.into_iter().flatten() {
        let Some(run) = run else { continue };
        let format = crate::plot::value_axis::run_format(run, axis, length, spacing)?;
        for (value, text) in texts {
            *text = format.paint_label(locale, *value)?;
        }
    }
    Ok(Some(style))
}

/// The gap between a bar's end and a label just past it, each side of the room a horizontal label needs, and the gap a
/// label keeps from a legend or ribbon.
pub const LABEL_FIT_PADDING: f64 = 4.0;

/// The gap between a bar's end and a label sitting just inside it.
pub const LABEL_END_INSET: f64 = 6.0;

/// `common.rs::VALUE_AXIS_BREATHING_ROOM`: the gap past a gutter measured on its own, and the gap a value
/// label hanging past the plot keeps from the category labels.
pub const BREATHING_ROOM: f64 = 4.0;

/// The axis group's own half-pixel translate, which moves the category labels toward the plot.
const AXIS_CRISPNESS_SHIFT: f64 = 0.5;

/// How far the category labels move off the plot so a value label hanging `overhang` past the plot edge keeps
/// [`BREATHING_ROOM`] from them, when they already sit `base` from that edge (`labels.rs::category_clearance`). The
/// one clearance law of the vertical and horizontal arms.
pub fn category_clearance(overhang: f64, base: f64) -> f64 {
    (overhang + BREATHING_ROOM + AXIS_CRISPNESS_SHIFT - base).max(0.0)
}

/// Where a plain bar's label sits relative to its anchor and which ink it takes.
/// `Out` and `In` carry a pixel direction (`1.0` or `-1.0`) along the measure
/// axis that follows the bar's own direction, so a negative bar's label never
/// lands on the wrong side of it; `Bare` stays at its position's own spot.
#[derive(Clone, Copy)]
pub enum LabelSide {
    /// Just past the anchor, in ink.
    Out(f64),
    /// Just inside the anchor, over the bar, in the canvas color.
    In(f64),
    /// At the position's own spot, with no bar under the text: in ink.
    Bare,
}

impl LabelSide {
    /// The direction the text runs from its anchor.
    pub fn run(self) -> f64 {
        match self {
            LabelSide::Out(dir) => dir,
            LabelSide::In(dir) => -dir,
            LabelSide::Bare => 0.0,
        }
    }
}

/// How a bar's label is set against its bar's end: the face's authored offset, its position, the horizontal table and its size.
pub struct Outside<'a> {
    pub offset: (Option<f64>, Option<f64>),
    pub position: &'a str,
    pub horizontal_offset: Option<(f64, f64, &'a str)>,
    pub font_size: f64,
}

/// The box a label of measured `width` needs inside its bar, as `(width, height)`: its text plus
/// padding on each side, one line tall. A label's ground is this box.
pub fn label_box(width: f64, font_size: f64) -> (f64, f64) {
    (width + 2.0 * LABEL_FIT_PADDING, LABEL_FIT_LINE_HEIGHT_MULTIPLIER * font_size)
}

/// What a label held on a pattern fill takes, as `(ink, ground)`: the ground rectangle's color, and the
/// text color that reads on it. Over a tile cut out of ink the ground is that ink and the text is the
/// more contrasting of the canvas and `neutral`; over a tile of ink on the canvas it is the canvas and
/// `neutral`.
pub fn pattern_ground(on: &LabelOn, neutral: &str, canvas: &str) -> Result<(String, String), Diagnostic> {
    let LabelOn::DarkPattern { ground } = on else { return Ok((neutral.to_string(), canvas.to_string())) };
    let on_ground = |color: &str| dbt_charts_color::wcag_contrast(color, ground).map_err(diag::err_internal);
    let ink = if on_ground(neutral)? > on_ground(canvas)? { neutral } else { canvas };
    Ok((ink.to_string(), ground.clone()))
}

/// A label's ground rectangle: its [`label_box`] around the middle of its `ink`, kept half a seam inside `mark`. Where the mark
/// cuts one side short, the other side is cut to match, so the label stays in the middle of its ground.
fn ground_rect(ink: &Bounds, mark: &Bounds, font_size: f64) -> Bounds {
    let center = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
    let (w, h) = label_box(ink.x2 - ink.x1, font_size);
    let half = STACK_EDGE_W / 2.0;
    let reach_x = (w / 2.0).min(center.0 - (mark.x1 + half)).min(mark.x2 - half - center.0);
    let reach_y = (h / 2.0).min(center.1 - (mark.y1 + half)).min(mark.y2 - half - center.1);
    Bounds { x1: center.0 - reach_x, y1: center.1 - reach_y, x2: center.0 + reach_x, y2: center.1 + reach_y }
}

/// `ground` reaching each edge of `mark` it stands nearer than a label's padding to, so no sliver of a hatch or motif shows
/// between them. A tile of dots needs none: its knockout covers the dots it touches whole.
fn without_slivers(ground: Bounds, mark: &Bounds) -> Bounds {
    let half = STACK_EDGE_W / 2.0;
    let to = |side: f64, edge: f64| if (edge - side).abs() < LABEL_FIT_PADDING { edge } else { side };
    Bounds { x1: to(ground.x1, mark.x1 + half), y1: to(ground.y1, mark.y1 + half), x2: to(ground.x2, mark.x2 - half), y2: to(ground.y2, mark.y2 - half) }
}

fn ground_fill(rect: &Bounds, fill: &str) -> Node {
    Node::rect(Role::Chrome, (rect.x1, rect.y1, rect.x2 - rect.x1, rect.y2 - rect.y1), Attrs::new().set("fill", fill).set("pointer-events", "none"))
}

/// A label's ground: its [`ground_rect`] in `fill`.
pub fn ground_node(fill: &str, ink: &Bounds, mark: &Bounds, font_size: f64) -> Node {
    ground_fill(&ground_rect(ink, mark, font_size), fill)
}

/// The canvas a knockout keeps past a dot it removes, so the dot's antialiased edge goes with it.
const DOT_MARGIN: f64 = 0.5;

/// A mark's tile moved to a new phase: the tile `from` is drawn as `to` (an id [`PatternPlan::phased`] defines) on the mark whose
/// drawn rectangle is `mark`.
pub struct Rephase {
    pub mark: Bounds,
    pub from: String,
    pub shift: (f64, f64),
}

/// A label's knockout on a mark of `tiling`: the [`ground_node`] rectangle and, over dots, the tile phase that centers the label
/// ([`crate::pattern::Lattice::seat`]) with each touched dot covered whole inside the mark. A mark phased for an earlier label
/// (`taken`) keeps its phase.
pub fn knockout_nodes(fill: &str, ink: &Bounds, mark: &Bounds, font_size: f64, tiling: Option<&Tiling>, taken: Option<(f64, f64)>) -> (Vec<Node>, Option<Rephase>) {
    let rect = ground_rect(ink, mark, font_size);
    let Some(tiling) = tiling else { return (vec![ground_fill(&without_slivers(rect, mark), fill)], None) };
    let mut nodes = vec![ground_fill(&rect, fill)];
    let (shift, dots) = tiling.lattice.seat(tiling.origin, &rect, mark, ink, taken);
    nodes.extend(dot_covers(&dots, mark, fill));
    (nodes, Some(Rephase { mark: *mark, from: tiling.id.clone(), shift }))
}

/// A `fill` cover over each of `dots`, whole, kept inside the outline of the `mark` they are drawn in.
pub fn dot_covers<'a>(dots: &'a [Dot], mark: &'a Bounds, fill: &'a str) -> impl Iterator<Item = Node> + 'a {
    let half = STACK_EDGE_W / 2.0;
    dots.iter().map(move |dot| {
        let reach = dot.half() + DOT_MARGIN;
        let x1 = (dot.center.0 - reach).max(mark.x1 + half);
        let y1 = (dot.center.1 - reach).max(mark.y1 + half);
        let x2 = (dot.center.0 + reach).min(mark.x2 - half);
        let y2 = (dot.center.1 + reach).min(mark.y2 - half);
        Node::rect(Role::Chrome, (x1, y1, x2 - x1, y2 - y1), Attrs::new().set("fill", fill).set("pointer-events", "none"))
    })
}

/// The room a label needs inside its bar along the measure axis: its [`label_box`] on that axis.
pub fn label_need(horizontal: bool, width: f64, font_size: f64) -> f64 {
    let (box_w, box_h) = label_box(width, font_size);
    if horizontal { box_w } else { box_h }
}

/// Whether a label of `width` fits across a bar `thickness` wide: a column holds its width, a horizontal bar its line. One that
/// does not has no room inside, however long the bar.
fn fits_across(horizontal: bool, width: f64, font_size: f64, thickness: f64) -> bool {
    let (box_w, box_h) = label_box(width, font_size);
    (if horizontal { box_h } else { box_w }) <= thickness
}

/// A funnel's `middle` stage label (`funnel_place`) stays on its bar where the bar's drawn `length` holds the label's `width`
/// and its `thickness` holds a line of `font_size`; otherwise it sits just past the bar's far end.
pub fn funnel_label_fits(length: f64, thickness: f64, width: f64, font_size: f64) -> bool {
    length >= label_need(true, width, font_size) && thickness >= LABEL_FIT_LINE_HEIGHT_MULTIPLIER * font_size
}

/// `horizontal_mark_label_offset`: a horizontal bar label's `(dx, dy, align)` for `position`
/// (`BAR_POS_MAP_HORIZONTAL`), an authored `dx`/`dy` over the position's own default and `align` the
/// `text_ink` alignment; `None` for a name that is no position.
pub fn horizontal_offset(position: &str, (dx, dy): (Option<f64>, Option<f64>)) -> Option<(f64, f64, &'static str)> {
    let (default_dx, align) = match position {
        "above" => (LABEL_FIT_PADDING, "left"),
        "bottom" => (LABEL_END_INSET, "left"),
        "top" => (-LABEL_END_INSET, "right"),
        "middle" | "middle_aligned" => (0.0, "center"),
        _ => return None,
    };
    Some((dx.unwrap_or(default_dx), dy.unwrap_or(0.0), align))
}

/// The measure value a non-stacked label anchors at: the bar end for `above`/`top`, half of it for `middle`,
/// the baseline for `bottom`, and half the layer's `mean` for `middle_aligned`.
pub fn anchor_value(position: &str, value: f64, mean: f64) -> f64 {
    match position {
        "middle" => value / 2.0,
        "bottom" => 0.0,
        "middle_aligned" => mean / 2.0,
        _ => value,
    }
}

/// The position resolved (`label_position`): a stacked `above` folds to `top`, so the label
/// sits inside its own segment, not past the whole stack.
pub fn resolved_position(position: &str, stacked: bool) -> &str {
    match position {
        // A stack's end belongs to its total: a segment's value centers in its segment.
        "above" | "top" if stacked => "middle",
        position => position,
    }
}

/// The measure value a stacked segment's label anchors at (`segment_sites`): `middle` at the midpoint of its
/// `(start, end)`, any other position as a plain bar's label anchors at the segment's end.
pub fn segment_anchor(position: &str, (start, end): (f64, f64), mean: f64) -> f64 {
    match position {
        "middle" => (start + end) / 2.0,
        "bottom" => start,
        _ => anchor_value(position, end, mean),
    }
}

/// A plain bar's painted length along the measure axis, in pixels: the zero
/// baseline (clamped to the plot) to the value's end (clamped likewise).
pub fn painted_extent(px: &dyn Fn(f64) -> f64, (start, end): (f64, f64), value: f64) -> f64 {
    let (lo, hi) = (start.min(end), start.max(end));
    (px(value).clamp(lo, hi) - px(0.0).clamp(lo, hi)).abs()
}

/// The one law of a plain bar's value label: where its measure-axis anchor
/// sits (`at` is the position's own spot, in pixels) and which side of it the
/// text runs. A `top`/`middle`/`bottom` label that does not fit its painted
/// extent flips past the bar's own far end, in ink; a negative bar's `top`,
/// `bottom` and `above` labels follow the bar's direction. `middle_aligned`
/// floats free of its bar and keeps its spot, in ink wherever its bar does not
/// reach under the text.
pub fn plain_label_place(
    position: &str,
    value: f64,
    at: f64,
    px: &dyn Fn(f64) -> f64,
    range: (f64, f64),
    need: f64,
    tip: f64,
    horizontal: bool,
) -> (f64, Option<LabelSide>) {
    let upward = (px(1.0) - px(0.0)).signum();
    let bar_dir = if value < 0.0 { -upward } else { upward };
    // A horizontal scale reads left to right; a reversed one runs a positive bar leftward, so
    // that bar takes a negative bar's labels and a negative bar a positive one's.
    let negative = (value < 0.0) != (horizontal && upward < 0.0);
    // A vertical `top`/`bottom` label sits `LABEL_END_INSET` in from its end, so it needs that room too.
    let need = if !horizontal && matches!(position, "top" | "bottom") { need + LABEL_END_INSET } else { need };
    match position {
        "top" | "middle" | "bottom" if painted_extent(px, range, value) < need => {
            let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
            (px(tip).clamp(lo, hi), Some(LabelSide::Out(bar_dir)))
        }
        "top" if negative => (at, Some(LabelSide::In(bar_dir))),
        "bottom" if negative => (at, Some(LabelSide::In(-bar_dir))),
        "above" if negative => (at, Some(LabelSide::Out(bar_dir))),
        "middle_aligned" => {
            let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
            let (a, b) = (px(0.0).clamp(lo, hi), px(value).clamp(lo, hi));
            let covered = a.min(b) <= at - need / 2.0 && at + need / 2.0 <= a.max(b);
            (at, (!covered).then_some(LabelSide::Bare))
        }
        _ => (at, None),
    }
}

/// Where a value label's text mark sits, plot-local: the mark's `(x, y)`
/// before Vega's baseline shift, its baseline, and the SVG `text-anchor`.
#[derive(Clone, Copy)]
pub struct LabelSpot {
    pub x: f64,
    pub y: f64,
    pub baseline: &'static str,
    pub anchor: &'static str,
}

impl LabelSpot {
    /// `text_ink`'s alignment for this anchor.
    pub fn align(&self) -> &'static str {
        match self.anchor {
            "start" => "left",
            "end" => "right",
            _ => "center",
        }
    }
}

/// A span label's spot: which way the
/// bar runs picks the side of the anchor the text sits on, `above` past the tip,
/// `top` just inside it (centered on a change row), `bottom` inside the start, and
/// `middle` on the midpoint. An authored `dx`/`dy` replaces the table's offset.
pub fn span_spot((dx, dy): (Option<f64>, Option<f64>), position: &str, horizontal: bool, center: f64, extent: f64, span: SpanLabel) -> LabelSpot {
    let (rises, from_zero) = (span.rises(), matches!(span, SpanLabel::FromZero { .. }));
    if horizontal {
        let (default_dx, anchor) = match (position, from_zero, rises) {
            ("above", _, true) => (LABEL_FIT_PADDING, "start"),
            ("above", _, false) => (-LABEL_FIT_PADDING, "end"),
            ("bottom", _, true) | ("top", true, false) => (LABEL_END_INSET, "start"),
            ("bottom", _, false) | ("top", true, true) => (-LABEL_END_INSET, "end"),
            _ => (0.0, "middle"),
        };
        return LabelSpot { x: extent + dx.unwrap_or(default_dx), y: center + dy.unwrap_or(0.0), baseline: "middle", anchor };
    }
    let (baseline, default_dy) = match (position, from_zero, rises) {
        ("above", _, true) => ("bottom", -LABEL_FIT_PADDING),
        ("above", _, false) => ("top", LABEL_FIT_PADDING),
        ("bottom", _, true) | ("top", true, false) => ("bottom", -LABEL_END_INSET),
        ("bottom", _, false) | ("top", true, true) => ("top", LABEL_END_INSET),
        _ => ("middle", 0.0),
    };
    LabelSpot { x: center + dx.unwrap_or(0.0), y: extent + dy.unwrap_or(default_dy), baseline, anchor: "middle" }
}

/// The position's offset table applied to a point's `(center, extent)`, under the authored
/// `(dx, dy)`. `horizontal_offset` is `horizontal_mark_label_offset`'s answer on a horizontal bar,
/// `None` on a vertical one.
pub fn label_spot(
    (dx, dy): (Option<f64>, Option<f64>),
    position: &str,
    horizontal_offset: Option<(f64, f64, &str)>,
    center: f64,
    extent: f64,
    span: Option<SpanLabel>,
    side: Option<LabelSide>,
) -> LabelSpot {
    if let Some(side @ (LabelSide::Out(_) | LabelSide::In(_))) = side {
        let dir = side.run();
        let off = dir * if matches!(side, LabelSide::Out(_)) { LABEL_FIT_PADDING } else { LABEL_END_INSET };
        return if horizontal_offset.is_some() {
            LabelSpot { x: extent + dx.unwrap_or(off), y: center + dy.unwrap_or(0.0), baseline: "middle", anchor: if dir > 0.0 { "start" } else { "end" } }
        } else {
            LabelSpot { x: center + dx.unwrap_or(0.0), y: extent + dy.unwrap_or(off), baseline: if dir < 0.0 { "bottom" } else { "top" }, anchor: "middle" }
        };
    }
    if let Some(span) = span {
        return span_spot((dx, dy), position, horizontal_offset.is_some(), center, extent, span);
    }
    if let Some((default_dx, default_dy, align)) = horizontal_offset {
        let anchor = match align {
            "left" => "start",
            "right" => "end",
            _ => "middle",
        };
        return LabelSpot { x: extent + default_dx, y: center + default_dy, baseline: "middle", anchor };
    }
    // Vertical arm's own measure-axis default: labels sit above/below the column's own extent, never
    // side-offset. `BAR_POS_MAP_VERTICAL`: above and bottom → baseline bottom, dy −4; top → baseline
    // top, dy 4; middle and middle_aligned → baseline middle, no default dy (the point is already
    // positioned at its own pixel). A ranged bar's `top` label reads its row:
    // from zero it keeps the tip, inside a rise and past a fall; a change centers.
    let (baseline, map_measure_off) = match position {
        "above" => ("bottom", -LABEL_FIT_PADDING),
        "bottom" => ("bottom", -LABEL_END_INSET),
        "top" => ("top", LABEL_END_INSET),
        _ => ("middle", 0.0),
    };
    LabelSpot { x: center + dx.unwrap_or(0.0), y: extent + dy.unwrap_or(map_measure_off), baseline, anchor: "middle" }
}

/// The inside-bar gate: a label painted OVER the bar's own ink
/// (top/middle/bottom/middle_aligned) defaults to the chart canvas color for legibility, unlike
/// "above" (painted on the plot's own background).
pub fn inside_bar(position: &str) -> bool {
    matches!(position, "top" | "middle" | "bottom" | "middle_aligned")
}

/// The ink of a label: the authored one, else the canvas color where it is painted over its bar,
/// else the bar's series color where the text mark inherits it, else the neutral ink kept readable
/// on the canvas (`neutral_outside`).
pub fn label_fill<'a>(authored: Option<&'a str>, inside: bool, side: Option<LabelSide>, canvas: &'a str, series_fill: Option<&'a str>, neutral_outside: &'a str) -> &'a str {
    authored.unwrap_or(if inside && !matches!(side, Some(LabelSide::Out(_) | LabelSide::Bare)) { canvas } else { series_fill.unwrap_or(neutral_outside) })
}

/// The color painted at `at`: the topmost mark of `under` there, else the canvas.
pub fn ground_at(canvas: &str, under: &[DataMark], at: (f64, f64)) -> Result<String, Diagnostic> {
    let Some(parsed) = Color::parse(canvas) else { return Err(diag::err_internal(format!("bar: canvas `{canvas}` is not a color"))) };
    let ground = rule_gray::color_under(under, parsed, at, 0.0)?.unwrap_or(parsed);
    let [r, g, b] = ground.c.map(|v| v.round().clamp(0.0, 255.0) as u8);
    Ok(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// Of the canvas color and `ink`, the one that contrasts more with the color painted at `at` ([`ink_over`]).
pub fn knockout_ink(canvas: &str, ink: &str, under: &[DataMark], at: (f64, f64)) -> Result<String, Diagnostic> {
    ink_over(canvas, ink, &ground_at(canvas, under, at)?)
}

/// Of the canvas color and `ink`, the one that contrasts more with `ground`; the canvas on a tie. A label over a mark
/// reads against it.
pub fn ink_over(canvas: &str, ink: &str, ground: &str) -> Result<String, Diagnostic> {
    let on_ground = |color: &str| dbt_charts_color::wcag_contrast(color, ground).map_err(diag::err_internal);
    Ok(if on_ground(ink)? > on_ground(canvas)? { ink } else { canvas }.to_string())
}

/// A floating legend wins over a value label it covers and never moves. A vertical bar's label drops to just under it, a
/// horizontal bar's goes; one that cannot clear it above `floor`, reads in no ink there, or whose pattern ground cannot drop
/// with it inside the bar (on dots, by whole tiles) is left out with its ground. `nodes` are the chart's, the labels among
/// them in the legend's coordinates; `under` the marks they read against, `frame` off the labels' origin, filled from `defs`.
pub fn clear_of_floating_legend(nodes: &mut [Node], legend: Bounds, horizontal: bool, floor: f64, canvas: &str, (under, frame, defs): (&[DataMark], (f64, f64), &[Node])) -> Result<(), Diagnostic> {
    for node in nodes {
        match &mut node.shape {
            Shape::Group(children) | Shape::Link(children) => {
                if node.attrs.get("data-dbt-value-label").is_none() {
                    clear_of_floating_legend(children, legend, horizontal, floor, canvas, (under, frame, defs))?;
                    continue;
                }
                // Each label follows the grounds drawn just before it.
                let (mut start, mut gone) = (0, Vec::new());
                for at in 0..children.len() {
                    if ground_of(&children[at]).is_some() {
                        continue;
                    }
                    let (grounds, label) = children[start..=at].split_at_mut(at - start);
                    if !clear_label(&mut label[0], grounds, legend, horizontal, floor, canvas, (under, frame, defs))? {
                        gone.extend(start..at);
                    }
                    start = at + 1;
                }
                for at in gone.into_iter().rev() {
                    children.remove(at);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Leaves a label's node standing with no text.
fn blank_text(node: &mut Node) {
    match &mut node.shape {
        Shape::Link(children) | Shape::Group(children) => children.iter_mut().for_each(blank_text),
        Shape::Text { at, .. } => node.shape = Shape::Text { at: *at, bounds: Bounds::empty_at(*at), runs: Vec::new() },
        _ => {}
    }
}

/// A label's ground rectangle ([`ground_fill`]), through the link that may wrap it, as `(x, y, w, h)` to move.
fn ground_of(node: &Node) -> Option<(f64, f64, f64, f64)> {
    match &node.shape {
        Shape::Link(children) if children.len() == 1 => ground_of(&children[0]),
        Shape::Rect { x, y, w, h, .. } if node.attrs.get("pointer-events") == Some("none") => Some((*x, *y, *w, *h)),
        _ => None,
    }
}

fn drop_ground(node: &mut Node, drop: f64) {
    match &mut node.shape {
        Shape::Link(children) => children.iter_mut().for_each(|child| drop_ground(child, drop)),
        Shape::Rect { y, .. } => *y += drop,
        _ => {}
    }
}

/// The bar a ground at `(x, y, w, h)` stands in and its fill, the ground standing `frame` off the marks' origin.
fn bar_under<'a>(under: &'a [DataMark], (x, y, w, h): (f64, f64, f64, f64), frame: (f64, f64)) -> Option<(Ink, &'a str)> {
    let (cx, cy) = (x + w / 2.0 - frame.0, y + h / 2.0 - frame.1);
    let bar = |mark: &'a DataMark| match mark {
        DataMark::Box(b) => Some((*b, "")),
        DataMark::Tinted(inner, fill, _) => match inner.as_ref() {
            DataMark::Box(b) => Some((*b, fill.as_str())),
            _ => None,
        },
        _ => None,
    };
    under.iter().rev().filter_map(bar).find(|(b, _)| b.x1 <= cx && cx <= b.x2 && b.y1 <= cy && cy <= b.y2)
}

/// The height a tile `fill` names among `defs` repeats by, where it repeats straight down.
fn tile_height(defs: &[Node], fill: &str) -> Option<f64> {
    let id = fill.strip_prefix("url(#")?.strip_suffix(')')?;
    defs.iter().find_map(|node| match node.shape {
        Shape::Pattern { h, transform: None | Some(Transform::Translate { .. }), .. } if node.attrs.get("id") == Some(id) => Some(h),
        _ => tile_height(node.children(), fill),
    })
}

/// Clears one label of the legend, moving `grounds` (the label's knockout) with it; false where the label is left out, its
/// grounds with it.
fn clear_label(node: &mut Node, grounds: &mut [Node], legend: Bounds, horizontal: bool, floor: f64, canvas: &str, (under, frame, defs): (&[DataMark], (f64, f64), &[Node])) -> Result<bool, Diagnostic> {
    if let Shape::Link(children) = &mut node.shape {
        let mut kept = true;
        for child in children.iter_mut() {
            kept &= clear_label(child, grounds, legend, horizontal, floor, canvas, (under, frame, defs))?;
        }
        return Ok(kept);
    }
    let Shape::Text { at, bounds: ink, runs } = &mut node.shape else { return Ok(true) };
    if runs.is_empty() || ink.x1 >= legend.x2 || ink.x2 <= legend.x1 || ink.y1 >= legend.y2 || ink.y2 <= legend.y1 {
        return Ok(true);
    }
    let mut drop = legend.y2 + LABEL_FIT_PADDING - ink.y1;
    // The ground's own bar, and the drop that keeps its dot covers on dots: the tile repeats by its height.
    let bar = grounds.first().and_then(ground_of).and_then(|ground| bar_under(under, ground, frame));
    if grounds.len() > 1 {
        match bar.and_then(|(_, fill)| tile_height(defs, fill)) {
            Some(tile) => drop = (drop / tile).ceil() * tile,
            None => drop = f64::INFINITY,
        }
    }
    if horizontal || ink.y2 + drop > floor {
        blank_text(node);
        return Ok(false);
    }
    at.1 += drop;
    *ink = Bounds { x1: ink.x1, y1: ink.y1 + drop, x2: ink.x2, y2: ink.y2 + drop };
    if !grounds.is_empty() {
        // A cover clipped at the bar's top stood on a dot cut by the bar's edge, which is whole once dropped.
        let top = bar.map(|(b, _)| b.y1 + frame.1 + STACK_EDGE_W / 2.0);
        let follows = bar.zip(top).is_some_and(|((b, _), top)| {
            grounds.iter().filter_map(ground_of).all(|(_, y, _, h)| y + h + drop <= b.y2 + frame.1 && (grounds.len() == 1 || y > top + 1e-6))
        });
        if !follows {
            blank_text(node);
            return Ok(false);
        }
        grounds.iter_mut().for_each(|ground| drop_ground(ground, drop));
        return Ok(true);
    }
    let center = ((ink.x1 + ink.x2) / 2.0 - frame.0, (ink.y1 + ink.y2) / 2.0 - frame.1);
    let current = node.attrs.get("fill").expect("a value label carries its fill").to_string();
    let fill = knockout_ink(canvas, &current, under, center)?;
    let ground = ground_at(canvas, under, center)?;
    if dbt_charts_color::wcag_contrast(&fill, &ground).map_err(diag::err_internal)? < LEGIBLE_CONTRAST {
        blank_text(node);
        return Ok(false);
    }
    node.attrs = std::mem::take(&mut node.attrs).without(&["fill"]).set("fill", &fill);
    Ok(true)
}

/// The least contrast a label that moved onto a new ground keeps with it, or it is left out.
const LEGIBLE_CONTRAST: f64 = 3.0;

/// A value label's face: the text mark's own family and size, the weight it paints at and the slant.
pub struct LabelFace<'a> {
    pub family: &'a str,
    pub features: &'a [String],
    pub size: f64,
    pub weight: &'a str,
    pub slant: Option<&'a str>,
}

/// One value label's text mark: `spot` is plot-local and `origin` the plot's own, `text` is `None` for a
/// blank mark that still stands for its datum, and `ink` is the label's measured box, already in the
/// frame `origin` places the mark in. A stack's total belongs to its column, not to the segment whose
/// description it borrows: `stamp_series` false leaves the series off it.
pub fn label_node(spot: &LabelSpot, origin: (f64, f64), face: &LabelFace, fill: &str, aria: Option<&str>, stamp_series: bool, text: Option<&str>, ink: Option<Bounds>) -> Result<Node, String> {
    let owner = crate::contract::owner_attrs(aria);
    let owner = if stamp_series { owner } else { owner.without(&[crate::contract::SERIES_KEY]) };
    let at = (origin.0 + spot.x, origin.1 + spot.y + measure::baseline_shift(spot.baseline, face.size));
    let attrs = Attrs::new()
        .set("text-anchor", spot.anchor)
        .vega("font-family", face.family)
        .font_features(face.features)
        .num("font-size", face.size)
        .set("font-weight", face.weight)
        .set_if(face.slant.is_some(), "font-style", face.slant.unwrap_or_default())
        .set("fill", fill)
        .extend(aria_attrs(aria, ItemRole::TextMark)?)
        .extend(owner);
    match (text, ink) {
        (Some(text), Some(ink)) => Ok(Node::text(Role::Label, at, attrs, text, ink)),
        (Some(_), None) => Err("a drawn value label carries its measured box".to_string()),
        (None, _) => Ok(Node::empty_text(Role::Label, at, attrs)),
    }
}

/// Where series `slot`'s sub-band starts in the band beginning at `band_x`: `slot` steps in when the band is split
/// among series, the band's own start otherwise.
pub fn sub_band_start(band_x: f64, step: f64, slot: usize, split: bool) -> f64 {
    band_x + if split { slot as f64 * step } else { 0.0 }
}

/// `marks.bar.max_size` caps a band's bar thickness (`cap_band_bar_size`): `min(size, max_size)`. The authored ceiling
/// also turns the band-fraction shorthand into an explicit size, which Vega-Lite centers on its band.
pub fn capped_thickness(size: f64, max_size: Option<f64>) -> f64 {
    max_size.map_or(size, |max| size.min(max))
}

/// A band bar's thickness: an authored `size` is the width outright, else `natural` capped by `max_size` (`band_thickness`).
pub fn band_thickness(natural: f64, size: Option<f64>, max_size: Option<f64>) -> f64 {
    size.unwrap_or_else(|| capped_thickness(natural, max_size))
}

/// A grouped bar's column in a sub-band `step` wide: its thickness, `steps` sub-bands (an authored `size` outright, else capped by
/// `max_size`), and the distance of its leading edge from the sub-band's. Every column centers on its sub-band, overlapped or
/// gapped, so a group centers on its band and each value label on its column.
pub fn grouped_column(step: f64, steps: f64, (size, max_size): (Option<f64>, Option<f64>)) -> (f64, f64) {
    let width = band_thickness(steps * step, size, max_size);
    (width, (step - width) / 2.0)
}

/// Where a value label centers: `anchor` in from its sub-band's start (`BandColumns::label_center`), the sub-band's
/// middle on a category axis, which an overlap or a gap moves apart from its column's.
pub fn label_center(band_x: f64, step: f64, slot: usize, split: bool, anchor: f64) -> f64 {
    sub_band_start(band_x, step, slot, split) + anchor
}

/// One label on its bar: where it centers, the bar's drawn width, the label bind decided and the bar's description.
pub struct Site<'a> {
    pub center: f64,
    /// The drawn width of the bar the label names.
    pub bar_width: f64,
    pub label: &'a LabelSite,
    pub aria: Option<&'a str>,
    /// The bar's series color where the label's text mark inherits it (a `color:` bar's own labels), which an outside
    /// label takes (`LabelDecor.fill`).
    pub series_fill: Option<&'a str>,
    /// The bar's link, which wraps its label too (`labels.rs`, `label_sites`).
    pub href: Option<&'a Href>,
    /// How far the bar's selection recedes it: its label recedes with it.
    pub recede: Option<Recede>,
    /// What the bar's matched `style.conditional` rules set: the label's ink and weight over the text mark's.
    pub patch: Option<&'a bind::mark_conditional::MarkPatch>,
    /// What a label over the bar's fill takes.
    pub on: &'a LabelOn,
    /// The bar's drawn rectangle, plot-local: the mark a pattern label's ground stays inside.
    pub rect: Option<Bounds>,
    /// The bar's tile where it is a tile of dots: what its label's knockout removes whole.
    pub tiling: Option<&'a Tiling>,
    /// The bar's series as a left-out warning names it (`line_labels::series_names`).
    pub series: Option<&'a str>,
}

/// One value label placed on its plot: its site, where its mark sits and which side of its anchor it runs, its
/// measured ink (plot-local; `None` in a genuine-zero layer that prints nothing, which bounds nothing) and whether it
/// prints blank.
pub struct Placed<'a> {
    pub site: &'a Site<'a>,
    pub spot: LabelSpot,
    pub side: Option<LabelSide>,
    pub ink: Option<Bounds>,
    pub blank: bool,
    /// The measure-axis pixel the label's spot was placed at.
    pub extent: f64,
    /// The bar's drawn `(base, tip)` along the measure axis, in pixels clamped to the plot: the bar a label slides inside and steps
    /// past. `None` where the label has no bar end to move from.
    pub ends: Option<(f64, f64)>,
    /// A stack's drawn segment: past the stack's end is its total's seat, so its label keeps its place.
    pub inner_segment: bool,
}

/// The position names the laws read.
fn position_name(position: BarLabelPosition) -> &'static str {
    match position {
        BarLabelPosition::Above => "above",
        BarLabelPosition::Top => "top",
        BarLabelPosition::Middle => "middle",
        BarLabelPosition::Bottom => "bottom",
        BarLabelPosition::MiddleAligned => "middle_aligned",
    }
}

/// `INVISIBLE_BAR_PX`: a bar painted shorter than this many drawn units draws no visible mark, so its genuine-zero
/// label prints. 1.5 is where a bar edge's anti-aliasing stops reading as a mark at the board's natural width. A
/// heuristic parameter, not a theme value.
pub const INVISIBLE_BAR_PX: f64 = 1.5;

/// `MIN_PLOT_SHARE`: the least of its cell a plot spans along the measure axis, which the genuine-zero pre-test
/// assumes before the plot is fitted. A heuristic parameter.
pub const MIN_PLOT_SHARE: f64 = 0.25;

/// The genuine-zero label's one law: a bar painted at least [`INVISIBLE_BAR_PX`] long draws a visible mark, so its
/// label stays blank.
pub fn zero_label_blank(px: &dyn Fn(f64) -> f64, range: (f64, f64), value: f64) -> bool {
    painted_extent(px, range, value) >= INVISIBLE_BAR_PX
}

/// One genuine-zero label on a vertical bar: `(extent, side, blank)`. `anchored` is the value the label hangs on (the label's own anchor
/// of `value`); its pixel, clamped to the plot, is where it stands.
pub fn zero_label_at(position: &str, (value, anchored): (f64, f64), px: &dyn Fn(f64) -> f64, plot_h: f64, font_size: f64) -> (f64, Option<LabelSide>, bool) {
    let at = px(anchored).clamp(0.0, plot_h);
    let (extent, side) = plain_label_place(position, value, at, px, (plot_h, 0.0), label_need(false, 0.0, font_size), value, false);
    (extent, side, zero_label_blank(px, (plot_h, 0.0), value))
}

/// Whether a genuine-zero layer draws at all (`bind.rs::zero_label`): some bar is painted under [`INVISIBLE_BAR_PX`]
/// on a plot spanning [`MIN_PLOT_SHARE`] of the cell, `px` mapping a value onto the cell's whole `range`.
pub fn zero_layer_drawn(values: impl IntoIterator<Item = f64>, px: &dyn Fn(f64) -> f64, range: (f64, f64)) -> bool {
    values.into_iter().any(|value| painted_extent(px, range, value) * MIN_PLOT_SHARE < INVISIBLE_BAR_PX)
}

/// One layer's labels (`LabelLayer::place`), placed on a plot of `size` in the order bind gives them. `at` maps a
/// value to its pixel, along the plot's height on a vertical bar and its width on a horizontal one.
///
/// A blank label keeps its spot and prints nothing. A stack total sits above its pile and never moves; a stacked
/// segment's label reads its own segment ([`segment_anchor`]); a genuine-zero label is blank on a
/// bar long enough to see ([`zero_label_blank`]); any other follows [`plain_label_place`].
pub fn place<'a>(layer: &BarLabels, horizontal: bool, sites: &'a [Site<'a>], at: &dyn Fn(f64) -> f64, size: Size, torn: Option<&Torn>, book: &FontBook) -> Result<Vec<Placed<'a>>, Diagnostic> {
    let position = resolved_position(position_name(layer.position), layer.stacked);
    let offset = offset_table(horizontal, position, (layer.dx, layer.dy))?;
    let range = if horizontal { (0.0, size.width) } else { (size.height, 0.0) };
    let mut placed = Vec::with_capacity(sites.len());
    let inside = matches!(position, "top" | "middle" | "bottom");
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    for site in sites {
        let label = site.label;
        // `LabelLayer::new` measures on the authored family, as `FontBook::measure` resolves it.
        let width = match &label.text {
            Some(text) => book.run(text, &shaped::Font { family: &layer.family, size: layer.size, weight: None, italic: false, features: &layer.features }).map(|run| run.advance).map_err(diag::err_internal)?,
            None => 0.0,
        };
        let need = label_need(horizontal, width, layer.size);
        let anchored = match (label.span, label.segment) {
            (Some(read), _) => read.label().anchor(position, read.start, read.end),
            (None, Some(segment)) => segment_anchor(position, segment, label.mean),
            (None, None) if layer.kind == LabelKind::Total => label.value,
            (None, None) => label.anchor.unwrap_or_else(|| anchor_value(position, label.value, label.mean)),
        };
        // An end above the tear prints on its cap, so its plain label prints nothing and rests at the break.
        let muted = torn.filter(|torn| torn.mutes(anchored));
        let anchor = at(muted.map_or(anchored, |torn| torn.break_value));
        // Past a stack's end is its total's seat: a segment's value never goes there, an empty one's included wherever its column
        // draws another segment.
        let drawn = |site: &Site| site.label.segment.is_some_and(|(base, tip)| base != tip);
        let inner_segment = layer.stacked && layer.kind != LabelKind::Total && label.segment.is_some() && sites.iter().any(|other| other.center == site.center && drawn(other));
        let (extent, side, blank, ends) = match (label.text.is_none() || muted.is_some(), layer.kind, label.segment) {
            (true, _, _) => (anchor, None, true, None),
            // A total below zero hangs past its stack's end, as one above zero stands past it.
            (_, LabelKind::Total, _) => (anchor, (label.value < 0.0).then(|| LabelSide::Out((anchor - at(0.0)).signum())), false, None),
            // A ranged label is measured from its span's own start (`LabelLayer::place`): a change row's `top` label is centered on its
            // span, so it needs no end padding, and a span too short for its text flips past its end (`Out`), which is all the side it keeps.
            _ if label.span.is_some() => {
                let read = label.span.expect("guarded by the arm");
                let spanned = match (position, read.label()) {
                    ("top", SpanLabel::Change { .. }) => "middle",
                    (position, _) => position,
                };
                let from_base = |v: f64| at(read.start + v);
                let (extent, side) = plain_label_place(spanned, read.end - read.start, anchor, &from_base, range, need, read.end - read.start, horizontal);
                (extent, side.filter(|side| matches!(side, LabelSide::Out(_))), false, Some((at(read.start).clamp(lo, hi), at(read.end).clamp(lo, hi))))
            }
            // A funnel's stage label centers on its bar, or sits just past the bar's far end where the bar's drawn length or
            // thickness cannot hold it (`funnel_place`).
            (_, _, Some(segment)) if layer.funnel && position == "middle" => {
                let (a, b) = (at(segment.0), at(segment.1));
                let fits = funnel_label_fits((a - b).abs(), site.bar_width, width, layer.size);
                if fits { (anchor, None, false, None) } else { (a.max(b), Some(LabelSide::Out(1.0)), false, None) }
            }
            // A drawn segment has no outside to flip to: it blanks where it is drawn shorter than the room its label needs, and keeps its
            // place otherwise, taking only its side.
            (_, _, Some((base, tip))) => {
                if inner_segment && !inside {
                    (anchor, None, false, None)
                } else if inner_segment && (at(tip) - at(base)).abs() < need {
                    (anchor, None, true, None)
                } else {
                    let from_base = |v: f64| at(base + v);
                    let need = if inner_segment { 0.0 } else { need };
                    let (extent, side) = plain_label_place(position, tip - base, anchor, &from_base, range, need, tip - base, horizontal);
                    (extent, side, false, Some((at(base).clamp(lo, hi), at(tip).clamp(lo, hi))))
                }
            }
            (_, LabelKind::Zero, _) if zero_label_blank(at, range, label.value) => (anchor, None, true, None),
            _ => {
                let need = if fits_across(horizontal, width, layer.size, site.bar_width) { need } else { f64::INFINITY };
                let (extent, side) = plain_label_place(position, label.value, anchor, at, range, need, label.value, horizontal);
                // A centered bar is not drawn from zero, so its label has no end to move from.
                let ends = label.anchor.is_none().then(|| (at(0.0).clamp(lo, hi), at(label.value).clamp(lo, hi)));
                (extent, side, layer.inside_only && matches!(side, Some(LabelSide::Out(_))), ends)
            }
        };
        let spot = label_spot((layer.dx, layer.dy), position, offset, site.center, extent, label.span.map(|read| read.label()), side);
        // A blank mark keeps a zero-width box one line tall, which the fit still bounds.
        let width = if blank { 0.0 } else { width };
        let left = spot.x + text_ink::left(width, spot.align());
        let top = spot.y + text_ink::rise(layer.size, spot.baseline);
        let ink = Bounds { x1: left, y1: top, x2: left + width, y2: top + layer.size };
        placed.push(Placed { site, spot, side, ink: (!label.off_chart).then_some(ink), blank, extent, ends, inner_segment });
    }
    // A genuine-zero layer whose every label is blank at this size moves nothing.
    if layer.kind == LabelKind::Zero && placed.iter().all(|label| label.blank) {
        for label in &mut placed {
            label.ink = None;
        }
    }
    Ok(placed)
}

/// Whether a painted label set crowds: each ink with the painted width of the bar it is drawn over (`None` for a label not over a
/// vertical bar) crowds when it is wider than its bar, or when two inks overlap wider than half the distance between their centers.
fn crowded(labels: impl IntoIterator<Item = (Bounds, Option<f64>)>) -> bool {
    let mut labels: Vec<_> = labels.into_iter().filter(|(ink, _)| ink.x2 > ink.x1).collect();
    if labels.iter().any(|(ink, bar_width)| bar_width.is_some_and(|bar_width| ink.x2 - ink.x1 > bar_width)) {
        return true;
    }
    labels.sort_by(|a, b| a.0.x1.total_cmp(&b.0.x1));
    let (mut widest, mut tightest) = (0.0_f64, f64::INFINITY);
    for (i, (a, _)) in labels.iter().enumerate() {
        for (b, _) in labels[i + 1..].iter().take_while(|(b, _)| b.x1 < a.x2) {
            if a.y1.max(b.y1) < a.y2.min(b.y2) {
                widest = widest.max(a.x2 - a.x1).max(b.x2 - b.x1);
                tightest = tightest.min(((a.x1 + a.x2) - (b.x1 + b.x2)).abs() / 2.0);
            }
        }
    }
    tightest.is_finite() && widest > tightest
}

/// Whether `layer`'s labels over `sites` crowd as they paint ([`crowded`]): only a layer that names the ones to keep thins.
pub fn crowds(layer: &BarLabels, horizontal: bool, sites: &[Site<'_>], at: &dyn Fn(f64) -> f64, size: Size, torn: Option<&Torn>, book: &FontBook) -> Result<bool, Diagnostic> {
    if layer.kept.is_none() {
        return Ok(false);
    }
    let placed = place(layer, horizontal, sites, at, size, torn, book)?;
    Ok(crowded(placed.iter().filter_map(|label| label.ink.map(|ink| (ink, (!horizontal).then_some(label.site.bar_width))))))
}

/// The plot width each bar label past a series' first two takes in its budget at rest (`label_budget`).
const LABEL_WIDTH: f64 = 100.0;

/// `ranked` less the turns past each series' budget over a plot `width` wide: the series' anchors among `sites` take
/// theirs first.
fn within_budget(ranked: &[(RowRef, usize, Option<usize>)], sites: &[Site], width: f64) -> Vec<(RowRef, usize)> {
    let budget = label_budget(width, LABEL_WIDTH);
    let entry = |site: &Site| ranked.iter().find(|(row, ..)| *row == site.label.row);
    let mut anchors: HashMap<Option<&str>, usize> = HashMap::new();
    for site in sites.iter().filter(|site| entry(site).is_some_and(|(.., turn)| turn.is_none())) {
        *anchors.entry(site.series).or_default() += 1;
    }
    sites
        .iter()
        .filter_map(|site| {
            let &(row, rank, turn) = entry(site)?;
            let room = budget.saturating_sub(anchors.get(&site.series).copied().unwrap_or(0));
            turn.is_none_or(|place| place < room).then_some((row, rank))
        })
        .collect()
}

/// `layer` and its `sites` as they paint. An ordered axis at rest on a page (`anchors_only`) keeps only the `kept` ones, where
/// they stand. Where the labels crowd (`crowds`: here, or in any panel read beside this one) and `kept` names the ones to keep,
/// only those stand, past their bars' ends: from the last rank up, a label that overlaps another kept one drops, the later of two
/// first, and the first rank always stays. A stack's totals keep the rest too, left to right, each that overlaps no total already kept.
pub fn thinned<'l, 'a>(layer: &'l BarLabels, horizontal: bool, sites: Vec<Site<'a>>, at: &dyn Fn(f64) -> f64, size: Size, torn: Option<&Torn>, book: &FontBook, crowds: bool) -> Result<(std::borrow::Cow<'l, BarLabels>, Vec<Site<'a>>), Diagnostic> {
    let Some(kept) = &layer.kept else { return Ok((std::borrow::Cow::Borrowed(layer), sites)) };
    let ranked = within_budget(kept, &sites, size.width);
    if !crowds {
        let sites = if layer.anchors_only { sites.into_iter().filter(|site| ranked.iter().any(|(row, _)| *row == site.label.row)).collect() } else { sites };
        return Ok((std::borrow::Cow::Borrowed(layer), sites));
    }
    let above = BarLabels { position: BarLabelPosition::Above, ..layer.clone() };
    let rest = (layer.kind == LabelKind::Total && !layer.anchors_only).then(|| ranked.iter().map(|&(_, rank)| rank + 1).max().unwrap_or(0));
    let rank = |site: &Site| ranked.iter().find(|(row, _)| *row == site.label.row).map(|&(_, rank)| rank).or(rest);
    let sites: Vec<Site<'a>> = sites.into_iter().filter(|site| rank(site).is_some()).collect();
    let inks: Vec<Option<Bounds>> = place(&above, horizontal, &sites, at, size, torn, book)?.iter().map(|label| label.ink.filter(|ink| ink.x2 > ink.x1)).collect();
    let ranks: Vec<usize> = sites.iter().map(|site| rank(site).unwrap_or(0)).collect();
    let overlap = |a: &Bounds, b: &Bounds| a.x1 < b.x2 && b.x1 < a.x2 && a.y1 < b.y2 && b.y1 < a.y2;
    let mut kept: Vec<bool> = ranks.iter().map(|rank| Some(*rank) != rest).collect();
    let named = ranks.iter().copied().filter(|rank| Some(*rank) != rest).max().unwrap_or(0);
    for last in (1..=named).rev() {
        for i in (0..sites.len()).rev().filter(|&i| ranks[i] == last) {
            let Some(ink) = &inks[i] else { continue };
            if (0..sites.len()).any(|j| j != i && kept[j] && inks[j].as_ref().is_some_and(|other| overlap(ink, other))) {
                kept[i] = false;
            }
        }
    }
    let mut order: Vec<usize> = (0..sites.len()).filter(|&i| Some(ranks[i]) == rest).collect();
    order.sort_by(|&a, &b| sites[a].center.total_cmp(&sites[b].center));
    for i in order {
        kept[i] = inks[i].as_ref().is_none_or(|ink| !(0..sites.len()).any(|j| kept[j] && inks[j].as_ref().is_some_and(|other| overlap(ink, other))));
    }
    let sites = sites.into_iter().zip(kept).filter_map(|(site, kept)| kept.then_some(site)).collect();
    Ok((std::borrow::Cow::Owned(above), sites))
}

/// How far the labels' `inks` reach past each edge of a plot of `size`: every label's ink is unioned into the
/// autosize fit (`label_ink_at`), so the plot's margin grows on each edge a label crosses. On the category axis's edge
/// the reach is also the hang the category labels clear ([`category_clearance`]).
pub fn label_reach<'a>(inks: impl IntoIterator<Item = &'a Bounds>, size: Size) -> Insets {
    let mut reach = Insets::ZERO;
    for ink in inks {
        reach.top = reach.top.max(-ink.y1);
        reach.right = reach.right.max(ink.x2 - size.width);
        reach.bottom = reach.bottom.max(ink.y2 - size.height);
        reach.left = reach.left.max(-ink.x1);
    }
    reach
}

/// A horizontal bar's offset table for `position`; a vertical bar has none.
fn offset_table(horizontal: bool, position: &str, authored: (Option<f64>, Option<f64>)) -> Result<Option<(f64, f64, &'static str)>, Diagnostic> {
    match horizontal {
        true => Ok(Some(horizontal_offset(position, authored).ok_or_else(|| diag::err_internal(format!("a bar label at position {position:?}")))?)),
        false => Ok(None),
    }
}

/// Where a label that sits on a layer line or a gridline at text contrast (`lines`) can go instead, with its ink and whether it
/// is then over the bar: the far side of the bar end it anchors at, inside the bar when the label is outside and fits wholly in a
/// bar of `bars`, outside when it is inside and clear of every bar. A label that `follow`s a crossing in its layer takes that side
/// whether or not a line meets it. `None` keeps the label where it is.
pub fn other_side_of_the_bar_end(face: &Outside, spot: &LabelSpot, over_bar: bool, center: f64, extent: f64, ink: Ink, (lines, follow): (&[Obstacle], bool), bars: &[Ink]) -> Option<(LabelSpot, Ink, bool)> {
    let blocked = |b: &Ink| lines.iter().any(|o| o.slack(b) < -EPS);
    if !follow && !blocked(&ink) {
        return None;
    }
    // The way the text runs from its anchor; a centered label has no side to leave.
    let run = match (face.horizontal_offset.is_some(), spot.anchor, spot.baseline) {
        (true, "start", _) | (false, _, "top") => 1.0,
        (true, "end", _) | (false, _, "bottom") => -1.0,
        _ => return None,
    };
    let side = if over_bar { LabelSide::Out(-run) } else { LabelSide::In(run) };
    let swapped = label_spot(face.offset, face.position, face.horizontal_offset, center, extent, None, Some(side));
    let at = text_ink::text_ink(swapped.x, swapped.y, ink.x2 - ink.x1, face.font_size, swapped.align(), swapped.baseline);
    let settles = if over_bar {
        !bars.iter().any(|b| intersection(&at, b) > 0.0)
    } else {
        bars.iter().any(|b| b.x1 <= at.x1 && b.y1 <= at.y1 && at.x2 <= b.x2 && at.y2 <= b.y2)
    };
    (settles && !blocked(&at)).then_some((swapped, at, !over_bar))
}

/// The seats a placed bar label tries in order, each as `(spot, ink, over its bar, side)`: its home (`home`), then inside its own bar
/// (`own`, `(base, tip)` along the measure axis), sliding from just inside the end toward the base, then just past the end.
/// `None` where the label has no bar end to move from (a total, a ranged span or an inner segment keeps its home alone).
fn seat_in_order<'a>(face: &'a Outside<'a>, center: f64, (base, tip): (f64, f64), own: Ink, width: f64, horizontal: bool) -> impl Iterator<Item = (LabelSpot, Ink, bool, LabelSide)> + 'a {
    let dir = (tip - base).signum();
    let ink_of = move |spot: &LabelSpot| text_ink::text_ink(spot.x, spot.y, width, face.font_size, spot.align(), spot.baseline);
    let inside = label_spot(face.offset, face.position, face.horizontal_offset, center, tip, None, Some(LabelSide::In(dir)));
    let reach = (tip - base).abs().floor() as usize;
    let slid = (0..=reach).map(move |step| {
        let d = -dir * step as f64;
        let spot = if horizontal { LabelSpot { x: inside.x + d, ..inside } } else { LabelSpot { y: inside.y + d, ..inside } };
        let ink = ink_of(&spot);
        (spot, ink, true, LabelSide::In(dir))
    });
    let slid = slid.take_while(move |(_, ink, ..)| own.x1 <= ink.x1 && own.y1 <= ink.y1 && ink.x2 <= own.x2 && ink.y2 <= own.y2);
    let past = label_spot(face.offset, face.position, face.horizontal_offset, center, tip, None, Some(LabelSide::Out(dir)));
    let past_ink = ink_of(&past);
    slid.chain(std::iter::once((past, past_ink, false, LabelSide::Out(dir))))
}

/// The first clear seat near a label whose seat past its bar's end (`start`) has none, as an offset from it: a label over the
/// outermost bar of the plot first shifts outward, keeping its bar's center under it, as far as the canvas free past the plot's
/// edge ([`Seats::free`]); then a bar in a group rises along the measure axis (`dir`, the bar's growth) until it clears the
/// group's farthest end, never past another category's bars unless it is a column's total below zero (`hung`). Neither move sweeps it across a placed label.
fn nearby(start: Ink, anchor: (f64, f64), own: Ink, horizontal: bool, dir: f64, hung: bool, size: Size, seats: &Seats) -> Option<(f64, f64)> {
    let moved = |(dx, dy): (f64, f64)| Ink::new(start.x1 + dx, start.y1 + dy, start.x2 + dx, start.y2 + dy);
    let swept = |b: &Ink| Ink::new(b.x1.min(start.x1), b.y1.min(start.y1), b.x2.max(start.x2), b.y2.max(start.y2));
    let (before, after) = seats.free;
    let across = |b: &Ink| if horizontal { (b.y1, b.y2, anchor.1, size.height) } else { (b.x1, b.x2, anchor.0, size.width) };
    let (start_lo, start_hi, ..) = across(&start);
    let shifted_fits = |b: &Ink| {
        let (lo, hi, center, length) = across(b);
        lo >= start_lo.min(-before) && hi <= start_hi.max(length + after) && lo <= center && center <= hi
    };
    let step = |(along, across): (f64, f64)| if horizontal { (along, across) } else { (across, along) };
    let shifts = seats.outward(&own, horizontal).into_iter().flat_map(|side| (1..).map(move |px| step((0.0, side * px as f64))));
    let shifts = shifts.take_while(move |&d| shifted_fits(&moved(d)));
    // The label's edge toward its bar, read along the measure axis, rises no farther than just past the group's end.
    let near = |b: &Ink| match (horizontal, dir > 0.0) {
        (true, true) => b.x1,
        (true, false) => b.x2,
        (false, true) => b.y1,
        (false, false) => b.y2,
    };
    // An outermost bar's label, which shifts outward, may also rise just past the bars it overhangs; any other never rises past
    // another category.
    let outermost = seats.outward(&own, horizontal).is_some();
    // A total below zero wider than its column steps past a deeper column beside it, one within its clearance included.
    let reach = if hung { start.expand(CLEAR_PX) } else { start };
    let group = seats.group_end(&own, horizontal, dir).or_else(|| seats.overhung_end(&reach, horizontal, dir).filter(|_| outermost || hung));
    let rises = group.into_iter().flat_map(|end| (1..).map(move |px| (end, step((dir * px as f64, 0.0)))));
    let rises = rises.take_while(move |&(end, d)| (near(&moved(d)) - end) * dir <= CLEAR_PX).map(|(_, d)| d);
    // Each move stops where it would sweep across a placed label; that stops neither the other move nor the seats after it.
    let unswept = |&d: &(f64, f64)| !seats.meets_label(&swept(&moved(d)));
    shifts
        .take_while(unswept)
        .chain(rises.take_while(unswept))
        .find(|&d| seats.clear(&moved(d), anchor, Some(&Own::Bar { bar: own, horizontal })))
}

/// The bar a label names, plot-local: `thickness` across at `center`, `(base, tip)` along the measure axis.
fn bar_box(center: f64, thickness: f64, (base, tip): (f64, f64), horizontal: bool) -> Ink {
    let (across, along) = ((center - thickness / 2.0, center + thickness / 2.0), (base.min(tip), base.max(tip)));
    if horizontal { Ink::new(along.0, across.0, along.1, across.1) } else { Ink::new(across.0, along.0, across.1, along.1) }
}

/// One text layer's labels [`place`] places, as mark layer `layer`'s group: the value labels' stamped
/// `value_label_group` (bare text marks where none is described), a stack total's plain text group. Each label takes the first
/// clear seat (`Seats::clear`) of its home, a slide inside its own bar and the spot just past its bar's end, and holds it
/// against every later label; a label with none is left out. Returns the nodes, each series' left-out count among the values,
/// and the rows whose labels printed.
pub fn value_labels(labels: &BarLabels, horizontal: bool, sites: &[Site], at: &dyn Fn(f64) -> f64, size: Size, torn: Option<&Torn>, layer: usize, (canvas, under, strikes): (&str, &[DataMark], &[Obstacle]), seats: &mut Seats, rephased: &mut Vec<Rephase>, book: &FontBook, link_open: LinkOpen) -> Result<(Vec<Node>, Vec<LeftOut>, Vec<RowRef>), Diagnostic> {
    let placed = place(labels, horizontal, sites, at, size, torn, book)?;
    let mut printed: Vec<RowRef> = Vec::new();
    let position = resolved_position(position_name(labels.position), labels.stacked);
    let weight = weight_css(labels.weight.as_ref().map(weight_value).transpose()?.as_ref());
    let family = &labels.family;
    let neutral_outside = labels.neutral.as_str();
    let mut nodes = Vec::with_capacity(placed.len());
    let mut left_out: Vec<LeftOut> = Vec::new();
    let layer_lines: Vec<Obstacle> = under.iter().filter(|m| matches!(m, DataMark::Line { .. })).flat_map(Obstacle::of_mark).collect();
    let lines: Vec<Obstacle> = layer_lines.iter().cloned().chain(strikes.iter().cloned()).collect();
    let bars: Vec<Ink> = under.iter().filter(|m| matches!(m, DataMark::Tinted(inner, ..) if matches!(**inner, DataMark::Box(_)))).flat_map(DataMark::boxes).collect();
    let outside = Outside { offset: (labels.dx, labels.dy), position, horizontal_offset: offset_table(horizontal, position, (labels.dx, labels.dy))?, font_size: labels.size };
    // A label on a layer's line or a heavy gridline takes the other side of its bar's end; an inner segment has no other side.
    // Once one label crosses its bar end, the layer's others follow where they fit: one side reads as one layer.
    let optical = measure::optical_middle_drop(book.cap_height_em(family)?, labels.size);
    // A stack's total stays past the stack's end: the other side is a segment's.
    let swaps = |label: &Placed, follow: bool| match (label.ink, label.site.label.span, label.blank, label.inner_segment) {
        (Some(at), None, false, false) if labels.kind != LabelKind::Total => {
            let over_bar = inside_bar(position) && !matches!(label.side, Some(LabelSide::Out(_)));
            other_side_of_the_bar_end(&outside, &label.spot, over_bar, label.site.center, label.extent, at.into(), (&lines, follow), &bars)
        }
        _ => None,
    };
    let own: Vec<_> = placed.iter().map(|label| swaps(label, false)).collect();
    let follow = own.iter().any(Option::is_some);
    let follows: Vec<_> = placed.iter().zip(&own).map(|(label, own)| own.is_none().then(|| swaps(label, true).filter(|_| follow)).flatten()).collect();
    // Labels take their seats anchors first (`anchors_first`); their nodes keep the drawing order, as does the warning's series list.
    let order = crate::plot::seat::anchors_first(&placed.iter().map(|label| (label.site.series, label.site.label.value)).collect::<Vec<_>>());
    if matches!(labels.kind, LabelKind::Values) {
        for label in &placed {
            if !left_out.iter().any(|(name, ..)| name.as_deref() == label.site.series) {
                left_out.push((label.site.series.map(str::to_string), 0, 0));
            }
        }
    }
    let mut drawn: Vec<Vec<Node>> = vec![Vec::new(); placed.len()];
    // A column's up and down sums: the label of one without the other would read as the column's total.
    let pairs: Vec<(usize, usize)> = (0..placed.len())
        .filter(|_| labels.kind == LabelKind::Total)
        .flat_map(|i| (i + 1..placed.len()).map(move |j| (i, j)))
        .filter(|&(i, j)| placed[i].site.center == placed[j].site.center && placed[i].site.label.value * placed[j].site.label.value < 0.0)
        .collect();
    let mut left_blank = vec![false; placed.len()];
    let rows: Vec<_> = placed.iter().map(|label| label.site.label.row).collect();
    let mut items: Vec<Option<_>> = placed.into_iter().zip(own.into_iter().zip(follows).map(|(own, follows)| own.or(follows))).map(Some).collect();
    for index in order {
        let Some((Placed { site, spot, mut side, ink, mut blank, extent, ends, inner_segment }, swap)) = items[index].take() else { continue };
        let nodes = &mut drawn[index];
        let authored = site.patch.and_then(|patch| patch.label_color.as_deref()).or(labels.color.as_deref());
        let painted = LabelFace { family, features: &labels.features, size: labels.size, weight: site.patch.and_then(|patch| patch.label_weight.as_deref()).unwrap_or(&weight), slant: labels.slant.map(|slant| slant.as_str()) };
        let mut over_bar = inside_bar(position) && !matches!(side, Some(LabelSide::Out(_)));
        let (mut spot, mut ink) = (spot, ink);
        if let Some((swapped, swapped_ink, now_over_bar)) = swap {
            (spot, ink, over_bar) = (swapped, Some(swapped_ink.into()), now_over_bar);
        }
        if let (Some(home), false) = (ink, blank) {
            let home: Ink = home.into();
            let tip = ends.map_or(extent, |(_, tip)| tip);
            // A stacked segment's value centers in its segment and names the segment's middle, not its end.
            let along = match ends {
                Some((base, tip)) if labels.stacked => (base + tip) / 2.0,
                _ => tip,
            };
            let anchor = if horizontal { (along, site.center) } else { (site.center, along) };
            // A stack total's own mark is its whole stack.
            let own_ends = ends.or_else(|| (labels.kind == LabelKind::Total).then(|| (at(0.0), extent)));
            let own_bar = own_ends.map(|ends| bar_box(site.center, site.bar_width, ends, horizontal));
            // A stacked segment's value never leaves its segment: the stack's end is its total's.
            let movable = ends.filter(|_| site.label.span.is_none() && !inner_segment && !labels.stacked && !labels.inside_only && labels.kind != LabelKind::Total);
            // A total whose end a labeled line crosses only repeats the line's value: it is left out, and not told.
            let restates = labels.kind == LabelKind::Total && labels.restated && layer_lines.iter().any(|o| o.stroke.is_some_and(|([a, z], half)| path_distance(&[a, z], anchor) <= labels.size + half));
            if restates {
                blank = true;
            } else {
                let own_mark = own_bar.map(|bar| Own::Bar { bar, horizontal });
                // At its authored position a value names the spot that position sits at (a `bottom` value its bar's base, a
                // `middle` one the middle); a value moved to another seat names its bar's end.
                let home_anchor = match swap {
                    None if matches!(position, "bottom" | "middle") && !labels.stacked && labels.kind != LabelKind::Total => if horizontal { (extent, site.center) } else { (site.center, extent) },
                    _ => anchor,
                };
                // In a group a value too wide for its column keeps only its seat past its own end, and only in open canvas: a neighbor
                // of the group standing within a label's height of it would claim it. Anywhere else it would read as another bar's, so
                // it is left out. Only bars standing edge to edge are neighbors: one nested in or overlapping another (a layer's inside its
                // parent's) is not.
                let group: Vec<Ink> = own_bar.map_or_else(Vec::new, |own| seats.neighbors(&own, horizontal).into_iter().copied().collect());
                let wide = movable.is_some() && !group.is_empty() && !fits_across(horizontal, home.x2 - home.x1, labels.size, site.bar_width);
                let open = || {
                    let reach = Ink::new(home.x1 - labels.size, home.y1 - labels.size, home.x2 + labels.size, home.y2 + labels.size);
                    !group.iter().any(|b| b.x1 < reach.x2 && reach.x1 < b.x2 && b.y1 < reach.y2 && reach.y1 < b.y2)
                };
                let mut seated = (seats.clear(&home, home_anchor, own_mark.as_ref()) && (!wide || open())).then_some((spot, home, over_bar, side));
                if let (None, Some(ends), Some(own_bar), false) = (&seated, movable, own_bar, wide) {
                    // A slide never steps past another label to reach its seat.
                    let swept = |b: &Ink| Ink::new(b.x1.min(home.x1), b.y1.min(home.y1), b.x2.max(home.x2), b.y2.max(home.y2));
                    let (slides, past): (Vec<_>, Vec<_>) = seat_in_order(&outside, site.center, ends, own_bar, home.x2 - home.x1, horizontal).partition(|(_, _, over, _)| *over);
                    seated = slides
                        .into_iter()
                        .take_while(|(_, b, ..)| !seats.meets_label(&swept(b)))
                        .chain(past)
                        .find(|(_, b, ..)| seats.clear(b, anchor, own_mark.as_ref()))
                        .map(|(spot, b, over, side)| (spot, b, over, Some(side)));
                }
                // Past its bar's end a label with no seat tries the nearby ones before it is left out.
                if let (None, Some(own_bar), None, false, false, false) = (&seated, own_bar, site.label.span, inner_segment, wide, labels.inside_only) {
                    let dir = own_ends.map_or(0.0, |(base, tip)| (tip - base).signum());
                    let past = movable.map(|_| {
                        let past = label_spot(outside.offset, outside.position, outside.horizontal_offset, site.center, tip, None, Some(LabelSide::Out(dir)));
                        let ink = text_ink::text_ink(past.x, past.y, home.x2 - home.x1, outside.font_size, past.align(), past.baseline);
                        (past, ink, Some(LabelSide::Out(dir)))
                    });
                    let start = past.or((!over_bar).then_some((spot, home, side)));
                    if let Some((start_spot, start_ink, start_side)) = start.filter(|_| dir != 0.0) {
                        seated = nearby(start_ink, anchor, own_bar, horizontal, dir, labels.kind == LabelKind::Total && !horizontal && site.label.value < 0.0, size, seats).map(|(dx, dy)| {
                            (LabelSpot { x: start_spot.x + dx, y: start_spot.y + dy, ..start_spot }, Ink::new(start_ink.x1 + dx, start_ink.y1 + dy, start_ink.x2 + dx, start_ink.y2 + dy), false, start_side)
                        });
                    }
                }
                match seated {
                    Some((seat_spot, seat_ink, seat_over, seat_side)) => {
                        (spot, ink, over_bar, side) = (seat_spot, Some(seat_ink.into()), seat_over, seat_side);
                        seats.hold(seat_ink);
                    }
                    None => blank = true,
                }
                if matches!(labels.kind, LabelKind::Values | LabelKind::Total) {
                    // A stack's total is no one series' value.
                    let series = site.series.filter(|_| labels.kind == LabelKind::Values);
                    let at = left_out.iter().position(|(name, ..)| name.as_deref() == series).unwrap_or_else(|| {
                        left_out.push((series.map(str::to_string), 0, 0));
                        left_out.len() - 1
                    });
                    left_out[at].1 += usize::from(blank);
                    left_out[at].2 += 1;
                }
            }
        }
        let inside = over_bar && !blank && !matches!(side, Some(LabelSide::Bare));
        let pattern = |on: &LabelOn| matches!(on, LabelOn::DarkPattern { .. } | LabelOn::LightPattern { .. });
        // A pattern's label keeps its ground only where its ink's center is on the bar.
        let held = match (ink, site.rect) {
            (Some(ink), Some(rect)) if inside && pattern(site.on) => {
                let (cx, cy) = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
                (rect.x1 <= cx && cx <= rect.x2 && rect.y1 <= cy && cy <= rect.y2).then_some((ink, rect))
            }
            _ => None,
        };
        let on = if inside && (held.is_some() || !pattern(site.on)) { site.on } else { &LabelOn::Color };
        let (knocked, series_ink);
        let fill = match (authored, ink) {
            (None, _) if inside && pattern(on) => {
                knocked = pattern_ground(on, neutral_outside, canvas)?.0;
                knocked.as_str()
            }
            (None, Some(ink)) if inside => {
                knocked = knockout_ink(canvas, neutral_outside, under, ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0))?;
                knocked.as_str()
            }
            _ => {
                // A label outside its bar takes its series' dark companion, readable on the canvas.
                series_ink = site.series_fill.map(|fill| dbt_charts_color::label_ink(fill, canvas, labels.board_ink.as_deref()).map_err(diag::err_internal)).transpose()?;
                label_fill(authored, over_bar, side, canvas, series_ink.as_deref(), &labels.rest)
            }
        };
        if let Some((ink, rect)) = held {
            let ground = pattern_ground(on, neutral_outside, canvas)?.1;
            let taken = rephased.iter().find(|done| done.mark == rect).map(|done| done.shift);
            let (grounds, rephase) = knockout_nodes(&ground, &ink, &rect, labels.size, site.tiling, taken);
            nodes.extend(grounds.into_iter().map(|ground| linked_receded(site.href, link_open, site.recede, &["fill", "stroke"], ground)));
            rephased.extend(rephase.filter(|_| taken.is_none()));
        }
        if labels.dy.is_none() && spot.baseline == "middle" {
            spot.y += optical;
        }
        left_blank[index] = blank;
        let text = site.label.text.as_deref().filter(|_| !blank);
        printed.extend(text.map(|_| site.label.row));
        let node = label_node(&spot, (0.0, 0.0), &painted, fill, site.aria, labels.kind != LabelKind::Total, text, ink.filter(|_| !blank)).map_err(diag::err_internal)?;
        nodes.push(linked_receded(site.href, link_open, site.recede, &["fill", "stroke"], node));
    }
    for (i, j) in pairs {
        if left_blank[i] != left_blank[j] {
            let survivor = if left_blank[i] { j } else { i };
            drawn[survivor].iter_mut().for_each(blank_text);
            // Its sum is left out too: not printed, and told with the other.
            printed.retain(|row| *row != rows[survivor]);
            left_out.iter_mut().filter(|(name, ..)| name.is_none()).for_each(|(_, out, _)| *out += 1);
        }
    }
    nodes.extend(drawn.into_iter().flatten());
    left_out.retain(|(_, out, _)| *out > 0);
    let name = format!("layer_{layer}_marks");
    let group = match labels.kind {
        LabelKind::Total => mark_group("text", &name, nodes),
        LabelKind::Values | LabelKind::Zero if sites.iter().all(|site| site.aria.is_none()) => return Ok((nodes, left_out, printed)),
        LabelKind::Values | LabelKind::Zero => value_label_group(&name, nodes),
    };
    Ok((vec![group.map_err(diag::err_internal)?], left_out, printed))
}
/// The authored weight as the JSON value `weight_css` reads: a number or a name.
pub fn weight_value(weight: &FontWeightValue) -> Result<Value, Diagnostic> {
    match weight {
        FontWeightValue::Name(name) => Ok(Value::String(name.clone())),
        FontWeightValue::Number(n) => serde_json::Number::from_f64(*n).map(Value::Number).ok_or_else(|| diag::err_internal("a non-finite font weight")),
    }
}

#[cfg(test)]
mod knockout_tests {
    use super::knockout_ink;
    use scene::Bounds;
    use crate::plot::annotation::DataMark;

    /// Over a dark mark the canvas reads better than the ink; off every mark the ink does.
    #[test]
    fn a_label_reads_against_the_mark_under_it() {
        let dark = [DataMark::Tinted(Box::new(DataMark::rect(0.0, 0.0, 10.0, 10.0)), "#10204a".into(), 1.0)];
        assert_eq!(knockout_ink("#ffffff", "#222222", &dark, (5.0, 5.0)).unwrap(), "#ffffff");
        assert_eq!(knockout_ink("#ffffff", "#222222", &dark, (50.0, 5.0)).unwrap(), "#222222");
    }

    /// On a hatch, a ground leaves either no pattern or at least the label's padding of it to each edge of its mark: a
    /// narrower gap is a sliver, which the ground takes.
    #[test]
    fn a_ground_leaves_no_sliver_of_pattern_to_its_marks_edge() {
        let half = super::STACK_EDGE_W / 2.0;
        let ground = |ink: &Bounds, mark: &Bounds| super::knockout_nodes("#fff", ink, mark, 11.0, None, None).0[0].bounds().unwrap();
        let mark = Bounds { x1: 0.0, y1: 0.0, x2: 100.0, y2: 17.0 };
        let one = ground(&Bounds { x1: 40.0, y1: 4.0, x2: 60.0, y2: 13.0 }, &mark);
        assert_eq!((one.y1, one.y2), (half, 17.0 - half), "{one:?}");
        assert!(one.x1 - half >= super::LABEL_FIT_PADDING && 100.0 - half - one.x2 >= super::LABEL_FIT_PADDING, "{one:?}");
    }
}


#[cfg(test)]
mod clear_of_floating_legend_tests {
    use super::*;

    const CANVAS: &str = "#ffffff";
    const INK: &str = "#313233";
    const LEGEND: Bounds = Bounds { x1: 0.0, y1: 0.0, x2: 100.0, y2: 20.0 };

    /// One label at `(50, 30)` whose ink is 12 tall, over nothing, in a group stamped as value labels.
    fn labeled(fill: &str, y: f64) -> Vec<Node> {
        let label = Node::text(Role::Label, (50.0, y), Attrs::new().set("fill", fill), "154k", Bounds { x1: 40.0, y1: y - 9.0, x2: 60.0, y2: y + 3.0 });
        vec![Node::group(Role::Chrome, Attrs::new().set("data-dbt-value-label", "true"), vec![label])]
    }

    fn only(nodes: &[Node]) -> &Node {
        let Shape::Group(children) = &nodes[0].shape else { panic!("a group") };
        &children[0]
    }

    fn run(nodes: &mut [Node], horizontal: bool, floor: f64) {
        clear_of_floating_legend(nodes, LEGEND, horizontal, floor, CANVAS, (&[], (0.0, 0.0), &[])).unwrap();
    }

    #[test]
    fn a_covered_label_drops_to_just_under_the_legend_in_its_own_ink() {
        let mut nodes = labeled(INK, 15.0);
        run(&mut nodes, false, 200.0);
        let Shape::Text { at, bounds, .. } = &only(&nodes).shape else { panic!("text") };
        let ink = bounds;
        assert_eq!(ink.y1, LEGEND.y2 + LABEL_FIT_PADDING);
        assert_eq!(at.1, 15.0 + ink.y1 - 6.0, "the anchor moves with its ink");
        assert_eq!(only(&nodes).attrs.get("fill"), Some(INK));
    }

    #[test]
    fn a_label_the_legend_does_not_cover_stays() {
        let mut nodes = labeled(INK, 60.0);
        run(&mut nodes, false, 200.0);
        let Shape::Text { at, .. } = &only(&nodes).shape else { panic!("text") };
        assert_eq!(*at, (50.0, 60.0));
    }

    #[test]
    fn a_label_that_cannot_clear_the_legend_above_the_floor_is_left_out() {
        let mut nodes = labeled(INK, 15.0);
        run(&mut nodes, false, 30.0);
        assert!(only(&nodes).text_content().unwrap().is_empty());
    }

    #[test]
    fn a_horizontal_label_cannot_leave_its_row_so_it_is_left_out() {
        let mut nodes = labeled(INK, 15.0);
        run(&mut nodes, true, 200.0);
        assert!(only(&nodes).text_content().unwrap().is_empty());
    }

    #[test]
    fn a_label_no_ink_reads_against_on_its_new_ground_is_left_out() {
        let mut nodes = labeled(CANVAS, 15.0);
        run(&mut nodes, false, 200.0);
        assert!(only(&nodes).text_content().unwrap().is_empty(), "white on a white ground");
    }
}

#[cfg(test)]
mod pattern_knockout_tests {
    use super::*;
    use crate::pattern::{Dot, DotShape, Lattice};

    /// The one-ink ladder's brick of dots: a dot at each corner and one in the middle of a `tile` px square.
    fn brick(tile: f64, r: f64) -> Tiling {
        let dots = [(0.0, 0.0), (tile / 2.0, tile / 2.0)].map(|center| Dot { center, shape: DotShape::Circle(r) }).to_vec();
        Tiling { id: "t".into(), lattice: Lattice { tile: (tile, tile), dots }, origin: (0.0, 0.0) }
    }

    /// Every dot of `tiling`, shifted by `shift`, whose extent meets `mark`.
    fn dots_on(tiling: &Tiling, shift: (f64, f64), mark: &Bounds) -> Vec<Dot> {
        let origin = (tiling.origin.0 + shift.0, tiling.origin.1 + shift.1);
        tiling.lattice.touched(origin, mark, &[crate::pattern::Clearance::Box(*mark)])
    }

    /// The gaps between the label's ink and the nearest dot left standing (or the mark's edge) on each side: left, right,
    /// top, bottom. A dot stands beside the label when it overlaps the label's rows (left and right) or columns (top and
    /// bottom).
    fn gaps(ink: &Bounds, mark: &Bounds, standing: &[Dot]) -> [f64; 4] {
        let rows = |dot: &Dot| dot.center.1 + dot.half() > ink.y1 && dot.center.1 - dot.half() < ink.y2;
        let cols = |dot: &Dot| dot.center.0 + dot.half() > ink.x1 && dot.center.0 - dot.half() < ink.x2;
        let left = standing.iter().filter(|d| rows(d) && d.center.0 < ink.x1).map(|d| d.center.0 + d.half()).fold(mark.x1, f64::max);
        let right = standing.iter().filter(|d| rows(d) && d.center.0 > ink.x2).map(|d| d.center.0 - d.half()).fold(mark.x2, f64::min);
        let top = standing.iter().filter(|d| cols(d) && d.center.1 < ink.y1).map(|d| d.center.1 + d.half()).fold(mark.y1, f64::max);
        let bottom = standing.iter().filter(|d| cols(d) && d.center.1 > ink.y2).map(|d| d.center.1 - d.half()).fold(mark.y2, f64::min);
        [ink.x1 - left, right - ink.x2, ink.y1 - top, bottom - ink.y2]
    }

    /// A horizontal bar's numeric label ("55", "40": 13 px of ink, 8 tall) at fractional spots near a bar's end, on the coarse
    /// and the fine brick: every dot the knockout touches is removed whole, the rest stand clear of it, no cover reaches past the
    /// bar, and the label sits in the middle of the opening it sees, to within a pixel each way.
    #[test]
    fn a_numeric_label_on_a_horizontal_bar_of_dots_is_centered_in_a_knockout_of_whole_dots() {
        let mark = Bounds { x1: 0.0, y1: 20.33, x2: 266.0, y2: 38.0 };
        for (name, tiling) in [("coarse", brick(12.0, 2.832)), ("fine", brick(8.0, 1.316)), ("coarse at 75%", brick(9.0, 2.124))] {
            for step in 0..424 {
                let (x, y) = if step < 24 { (250.0 + f64::from(step) * 0.37, 28.765 + f64::from(step % 5) * 0.21) } else { (250.0 + f64::from(step % 40) * 0.13, 28.665 + f64::from(step / 40) * 0.1) };
                let ink = Bounds { x1: x - 6.5, y1: y - 4.0, x2: x + 6.5, y2: y + 4.0 };
                let (nodes, rephase) = knockout_nodes("#fff", &ink, &mark, 11.0, Some(&tiling), None);
                let shift = rephase.expect("a tile of dots rephases its mark").shift;
                assert_eq!((shift.0.fract(), shift.1.fract()), (0.0, 0.0), "{name}: the tile moves by whole pixels, so its dots draw as the bar's other dots do");
                let rect = nodes[0].bounds().unwrap();
                let half = STACK_EDGE_W / 2.0;
                let inner = Bounds { x1: mark.x1 + half, y1: mark.y1 + half, x2: mark.x2 - half, y2: mark.y2 - half };
                let covers: Vec<Bounds> = nodes[1..].iter().map(|node| node.bounds().unwrap()).collect();
                for cover in &covers {
                    assert!(cover.x1 >= inner.x1 - 1e-9 && cover.x2 <= inner.x2 + 1e-9 && cover.y1 >= inner.y1 - 1e-9 && cover.y2 <= inner.y2 + 1e-9, "{name} at {x:.2}: a cover {cover:?} reaches past the mark");
                }
                let all = dots_on(&tiling, shift, &mark);
                let is_removed = |dot: &Dot| {
                    let h = dot.half();
                    let seen = Bounds { x1: (dot.center.0 - h).max(inner.x1), y1: (dot.center.1 - h).max(inner.y1), x2: (dot.center.0 + h).min(inner.x2), y2: (dot.center.1 + h).min(inner.y2) };
                    covers.iter().any(|c| c.x1 <= seen.x1 && c.y1 <= seen.y1 && c.x2 >= seen.x2 && c.y2 >= seen.y2)
                };
                let standing: Vec<Dot> = all.iter().copied().filter(|dot| !is_removed(dot)).collect();
                for dot in &standing {
                    let near = |lo: f64, hi: f64, c: f64| (lo - c).max(c - hi).max(0.0);
                    let apart = near(rect.x1, rect.x2, dot.center.0).hypot(near(rect.y1, rect.y2, dot.center.1));
                    assert!(apart > dot.half(), "{name} at {x:.2}: a dot at {:?} is partly under the knockout", dot.center);
                }
                let [left, right, top, bottom] = gaps(&ink, &mark, &standing);
                assert!((left - right).abs() <= 1.0, "{name} at {x:.2}: {left:.2} px of opening left of the label, {right:.2} right");
                assert!((top - bottom).abs() <= 1.0, "{name} at {x:.2}: {top:.2} px of opening above the label, {bottom:.2} below");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A down sum wider than its column, 2 px beside a column that runs 2.5 px deeper: it steps down past it, where any other
    /// label is left out.
    #[test]
    fn a_down_sum_steps_past_a_deeper_column_within_its_clearance() {
        let own = Ink::new(279.8, 179.8, 309.5, 231.6);
        let deeper = Ink::new(245.1, 190.3, 274.9, 234.0);
        // A column on each side, so this one is not the outermost and never shifts across.
        let beyond = Ink::new(314.5, 179.8, 344.2, 225.0);
        let marks = [own, deeper, beyond].map(DataMark::Box);
        let mut seats = Seats::of(&marks, &[]);
        // Each column draws a 2 px outline.
        seats.outline(&[(own, 1.0), (deeper, 1.0)]);
        let home = Ink::new(276.8, 235.6, 312.5, 246.6);
        let anchor = (294.7, 231.6);
        let size = Size { width: 416.0, height: 292.0 };
        assert!(!seats.clear(&home, anchor, Some(&Own::Bar { bar: own, horizontal: false })));
        let step = |hung| nearby(home, anchor, own, false, 1.0, hung, size, &seats);
        assert!(step(true).is_some_and(|(dx, dy)| dx == 0.0 && dy <= CLEAR_PX), "{:?}", step(true));
        assert_eq!(step(false), None);
    }
}
