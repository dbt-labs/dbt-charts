//! A bar's value labels: where each sits against its bar, whether it fits, the ink it takes and the
//! text node it prints as. [`value_labels`] paints one of the text layers bind
//! binds over a bar (`bind::bound::BarLabels`): its labels in bind's order, each on its own bar.

use bind::bound::{BarLabels, Href, LabelKind, LabelSite, SpanLabel};
use board_model::primitives::LinkOpen;
use board_model::facet::FontWeightValue;
use board_model::style::marks::BarLabelPosition;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{self, FontBook};
use serde_json::Value;
use scene::{Attrs, Bounds, Node, Role, Shape};

use crate::contract::{aria_attrs, linked_receded, mark_group, value_label_group, ItemRole};
use super::constants::LABEL_FIT_LINE_HEIGHT_MULTIPLIER;
use crate::chrome::font::weight_css;
use crate::geom::{Insets, Size};
use crate::labels_expr::colors::Color;
use crate::pattern::{LabelOn, STACK_EDGE_W};
use crate::plot::annotation::{intersection, rule_gray, DataMark};
use crate::plot::layer_labels::LayerCaptions;
use crate::plot::placement::{Obstacle, EPS};
use crate::plot::torn_outlier::Torn;
use crate::selected::Recede;
use crate::text_ink;
use crate::vega_bounds::Bounds as Ink;

/// `style` with each run of its value labels, caps and cut-bar texts repainted once `axis`, the value axis beside them,
/// draws its ladder along `length` px (`value_axis::run_format`); `None` where no run changes. A ranged bar's change still
/// leads with its sign and any other label prints a bound rather than a bare zero, as bind printed them.
pub fn with_runs(style: &bind::bound::BarStyle, axis: &bind::bound::ValueAxis, length: f64) -> Result<Option<bind::bound::BarStyle>, Diagnostic> {
    let torn = style.torn.as_ref().is_some_and(|torn| torn.run.is_some());
    let off = style.off_chart.as_ref().is_some_and(|off| off.run.is_some());
    if !torn && !off && style.labels.iter().all(|layer| layer.run.is_none()) {
        return Ok(None);
    }
    let locale = bind::formats::locale::active_number_locale();
    let mut style = style.clone();
    for layer in &mut style.labels {
        let Some(run) = &layer.run else { continue };
        let Some(format) = crate::plot::value_axis::run_format(run, axis, length)? else { continue };
        let paint = |value: f64| format.paint_house(&locale, value);
        for site in layer.sites.iter_mut().filter(|site| site.text.is_some()) {
            site.text = Some(match site.span.and_then(|span| span.label().lead()) {
                Some(sign) => format!("{sign}{}", paint(site.value)?),
                None => bind::value_labels::bounded(site.value, paint)?,
            });
        }
    }
    let ends = [style.torn.as_mut().map(|torn| (&torn.run, &mut torn.texts)), style.off_chart.as_mut().map(|off| (&off.run, &mut off.texts))];
    for (run, texts) in ends.into_iter().flatten() {
        let Some(run) = run else { continue };
        let Some(format) = crate::plot::value_axis::run_format(run, axis, length)? else { continue };
        for (value, text) in texts {
            *text = bind::value_labels::bounded(*value, |end| format.paint_house(&locale, end))?;
        }
    }
    Ok(Some(style))
}

/// The gap between a bar's end and a label sitting just past it (or just inside it), and each side
/// of the room a horizontal label needs.
pub const LABEL_FIT_PADDING: f64 = 4.0;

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

/// A label's ground: its [`label_box`] around the middle of its `ink`, kept half a seam inside `mark`.
pub fn ground_node(fill: &str, ink: &Bounds, mark: &Bounds, font_size: f64) -> Node {
    let center = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
    let (w, h) = label_box(ink.x2 - ink.x1, font_size);
    let half = STACK_EDGE_W / 2.0;
    let (x1, x2) = ((center.0 - w / 2.0).max(mark.x1 + half), (center.0 + w / 2.0).min(mark.x2 - half));
    let (y1, y2) = ((center.1 - h / 2.0).max(mark.y1 + half), (center.1 + h / 2.0).min(mark.y2 - half));
    Node::rect(Role::Chrome, (x1, y1, x2 - x1, y2 - y1), Attrs::new().set("fill", fill).set("pointer-events", "none"))
}

/// The room a label needs inside its bar along the measure axis: its [`label_box`] on that axis.
pub fn label_need(horizontal: bool, width: f64, font_size: f64) -> f64 {
    let (box_w, box_h) = label_box(width, font_size);
    if horizontal { box_w } else { box_h }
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
        "above" | "bottom" => (4.0, "left"),
        "top" => (-4.0, "right"),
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
        "above" if stacked => "top",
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
    // A vertical `top`/`bottom` label sits `LABEL_FIT_PADDING` in from its end, so it needs that room too.
    let need = if !horizontal && matches!(position, "top" | "bottom") { need + LABEL_FIT_PADDING } else { need };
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
            ("above", _, true) | ("bottom", _, true) | ("top", true, false) => (4.0, "start"),
            ("above", _, false) | ("bottom", _, false) | ("top", true, true) => (-4.0, "end"),
            _ => (0.0, "middle"),
        };
        return LabelSpot { x: extent + dx.unwrap_or(default_dx), y: center + dy.unwrap_or(0.0), baseline: "middle", anchor };
    }
    let (baseline, default_dy) = match (position, from_zero, rises) {
        ("above", _, true) | ("bottom", _, true) | ("top", true, false) => ("bottom", -4.0),
        ("above", _, false) | ("bottom", _, false) | ("top", true, true) => ("top", 4.0),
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
        let off = dir * LABEL_FIT_PADDING;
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
        "above" | "bottom" => ("bottom", -4.0),
        "top" => ("top", 4.0),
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

/// Of the canvas color and `ink`, the one that contrasts more with the color painted at `at`; the canvas on a tie. Main's
/// c399d3f5b5: a label over a mark reads against it.
pub fn knockout_ink(canvas: &str, ink: &str, under: &[DataMark], at: (f64, f64)) -> Result<String, Diagnostic> {
    let ground = ground_at(canvas, under, at)?;
    let on_ground = |color: &str| dbt_charts_color::wcag_contrast(color, &ground).map_err(diag::err_internal);
    Ok(if on_ground(ink)? > on_ground(canvas)? { ink } else { canvas }.to_string())
}

/// A floating legend wins over a value label it covers. On a vertical bar the label drops down its column to just under
/// the legend, and on a horizontal one, whose row the legend cannot be cleared along, it goes; either is left out where
/// it cannot clear the legend above `floor` or where no ink it can take reads against what lies under it. The legend never
/// moves. `nodes` are the chart's drawn nodes, the labels among them in the legend's own coordinates, and `under` the
/// marks they are read against, standing `frame` off the labels' own origin.
pub fn clear_of_floating_legend(nodes: &mut [Node], legend: Bounds, horizontal: bool, floor: f64, canvas: &str, (under, frame): (&[DataMark], (f64, f64))) -> Result<(), Diagnostic> {
    for node in nodes {
        match &mut node.shape {
            Shape::Group(children) | Shape::Link(children) => {
                let labels = node.attrs.get("data-dbt-value-label").is_some();
                for child in children.iter_mut() {
                    if labels {
                        clear_label(child, legend, horizontal, floor, canvas, (under, frame))?;
                    } else {
                        clear_of_floating_legend(std::slice::from_mut(child), legend, horizontal, floor, canvas, (under, frame))?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn clear_label(node: &mut Node, legend: Bounds, horizontal: bool, floor: f64, canvas: &str, (under, frame): (&[DataMark], (f64, f64))) -> Result<(), Diagnostic> {
    if let Shape::Link(children) = &mut node.shape {
        return children.iter_mut().try_for_each(|child| clear_label(child, legend, horizontal, floor, canvas, (under, frame)));
    }
    let Shape::Text { at, bounds: Some(ink), runs } = &mut node.shape else { return Ok(()) };
    if runs.is_empty() || ink.x1 >= legend.x2 || ink.x2 <= legend.x1 || ink.y1 >= legend.y2 || ink.y2 <= legend.y1 {
        return Ok(());
    }
    let drop = legend.y2 + LABEL_FIT_PADDING - ink.y1;
    if horizontal || ink.y2 + drop > floor {
        node.shape = Shape::Text { at: *at, bounds: None, runs: Vec::new() };
        return Ok(());
    }
    at.1 += drop;
    *ink = Bounds { x1: ink.x1, y1: ink.y1 + drop, x2: ink.x2, y2: ink.y2 + drop };
    let center = ((ink.x1 + ink.x2) / 2.0 - frame.0, (ink.y1 + ink.y2) / 2.0 - frame.1);
    let current = node.attrs.get("fill").expect("a value label carries its fill").to_string();
    let fill = knockout_ink(canvas, &current, under, center)?;
    let ground = ground_at(canvas, under, center)?;
    if dbt_charts_color::wcag_contrast(&fill, &ground).map_err(diag::err_internal)? < LEGIBLE_CONTRAST {
        node.shape = Shape::Text { at: *at, bounds: None, runs: Vec::new() };
    } else {
        node.attrs = std::mem::take(&mut node.attrs).without(&["fill"]).set("fill", &fill);
    }
    Ok(())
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
    let label = match text {
        Some(text) => Node::text(Role::Label, at, attrs, text),
        None => Node::empty_text(Role::Label, at, attrs),
    };
    Ok(match ink {
        Some(ink) => label.with_text_bounds(ink),
        None => label,
    })
}

/// `WARN-VALUE-LABELS-CROWD-WIDTH`'s detection over one painted label set: each ink with the painted width of the
/// bar it is drawn over (`None` for a label not over a vertical bar). The worst `(label_width, room)`: a label wider
/// than its bar, or two labels whose inks overlap, against half the distance between their centers.
pub fn crowded_worst(labels: impl IntoIterator<Item = (Bounds, Option<f64>)>) -> Option<(f64, f64)> {
    let mut labels: Vec<_> = labels.into_iter().filter(|(ink, _)| ink.x2 > ink.x1).collect();
    let mut worst: Option<(f64, f64)> = None;
    let mut offend = |width: f64, room: f64| {
        if width > room && worst.is_none_or(|(w, r)| width - room > w - r) {
            worst = Some((width, room));
        }
    };
    for (ink, bar_width) in &labels {
        if let Some(bar_width) = bar_width {
            offend(ink.x2 - ink.x1, *bar_width);
        }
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
    if tightest.is_finite() {
        offend(widest, tightest);
    }
    worst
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
    /// The bar's drawn `(base, tip)` along the measure axis, in pixels clamped to the plot: where a layer's label the bar's
    /// label meets can stack past its tip. `None` where the label has no bar end to move to.
    pub ends: Option<(f64, f64)>,
    /// A stack's segment below its outermost one: it has no outside, so its label keeps its place.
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
            Some(text) => book.raw_advance(text, &shaped::Font { family: &layer.family, size: layer.size, weight: None, italic: false, features: &layer.features }).map_err(diag::err_internal)?,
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
        let inner_segment = layer.stacked && layer.kind != LabelKind::Total && !label.outermost;
        let (extent, side, blank, ends) = match (label.text.is_none() || muted.is_some(), layer.kind, label.segment) {
            (true, _, _) => (anchor, None, true, None),
            (_, LabelKind::Total, _) => (anchor, None, false, None),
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
            // An inner segment has no outside to flip to: it blanks where it is drawn shorter than the room its label needs,
            // keeps its place otherwise and takes only its side. The outermost segment flips past its tip as a plain bar does.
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
                let (extent, side) = plain_label_place(position, label.value, anchor, at, range, need, label.value, horizontal);
                (extent, side, false, Some((at(0.0).clamp(lo, hi), at(label.value).clamp(lo, hi))))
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

/// `layer` and its `sites` as they paint: where its labels do not fit their columns (one wider than its vertical bar, or two
/// overlapping) and it names the ones to keep (`kept`), only those, past their bars' ends; then, from the last rank up, a
/// label that overlaps another kept one drops, the later of two first. The first rank always stays.
pub fn thinned<'l, 'a>(layer: &'l BarLabels, horizontal: bool, sites: Vec<Site<'a>>, at: &dyn Fn(f64) -> f64, size: Size, torn: Option<&Torn>, book: &FontBook) -> Result<(std::borrow::Cow<'l, BarLabels>, Vec<Site<'a>>), Diagnostic> {
    let Some(ranked) = &layer.kept else { return Ok((std::borrow::Cow::Borrowed(layer), sites)) };
    let placed = place(layer, horizontal, &sites, at, size, torn, book)?;
    if crowded_worst(placed.iter().filter_map(|label| label.ink.map(|ink| (ink, (!horizontal).then_some(label.site.bar_width))))).is_none() {
        return Ok((std::borrow::Cow::Borrowed(layer), sites));
    }
    let above = BarLabels { position: BarLabelPosition::Above, ..layer.clone() };
    let rank = |site: &Site| ranked.iter().find(|(row, _)| *row == site.label.row).map(|&(_, rank)| rank);
    let sites: Vec<Site<'a>> = sites.into_iter().filter(|site| rank(site).is_some()).collect();
    let inks: Vec<Option<Bounds>> = place(&above, horizontal, &sites, at, size, torn, book)?.iter().map(|label| label.ink.filter(|ink| ink.x2 > ink.x1)).collect();
    let ranks: Vec<usize> = sites.iter().map(|site| rank(site).unwrap_or(0)).collect();
    let overlap = |a: &Bounds, b: &Bounds| a.x1 < b.x2 && b.x1 < a.x2 && a.y1 < b.y2 && b.y1 < a.y2;
    let mut kept = vec![true; sites.len()];
    for last in (1..=ranks.iter().copied().max().unwrap_or(0)).rev() {
        for i in (0..sites.len()).rev().filter(|&i| ranks[i] == last) {
            let Some(ink) = &inks[i] else { continue };
            if (0..sites.len()).any(|j| j != i && kept[j] && inks[j].as_ref().is_some_and(|other| overlap(ink, other))) {
                kept[i] = false;
            }
        }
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

/// Where a label that sits on a layer line or a gridline at text contrast (`lines`) can go instead, with its ink, whether it
/// is then over the bar, and whether it crossed the bar end it anchors at. First the far side of that bar end: inside the bar when the
/// label is outside and fits wholly in a bar of `bars`, outside when it is inside and clear of
/// every bar. Then outside just past the bar's other end (`ends`, `extent`'s end first), clear of
/// every bar. A label that `follow`s a crossing in its layer takes only the far side of its bar end,
/// whether or not a line meets it. `None` keeps the label where it is.
pub fn other_side_of_the_bar_end(face: &Outside, spot: &LabelSpot, over_bar: bool, center: f64, (extent, ends): (f64, Option<(f64, f64)>), ink: Ink, (lines, follow): (&[Obstacle], bool), bars: &[Ink]) -> Option<(LabelSpot, Ink, bool, bool)> {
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
    let far_end = ends.and_then(|(base, tip)| {
        let (near, far) = if (base - extent).abs() <= (tip - extent).abs() { (base, tip) } else { (tip, base) };
        (far != near).then(|| (far, LabelSide::Out((far - near).signum())))
    });
    let across = (extent, if over_bar { LabelSide::Out(-run) } else { LabelSide::In(run) }, !over_bar, true);
    let candidates = std::iter::once(across).chain(far_end.filter(|_| !follow).map(|(far, side)| (far, side, false, false)));
    for (anchor, side, over, crossed) in candidates {
        let swapped = label_spot(face.offset, face.position, face.horizontal_offset, center, anchor, None, Some(side));
        let at = text_ink::text_ink(swapped.x, swapped.y, ink.x2 - ink.x1, face.font_size, swapped.align(), swapped.baseline);
        let settles = if over {
            bars.iter().any(|b| b.x1 <= at.x1 && b.y1 <= at.y1 && at.x2 <= b.x2 && at.y2 <= b.y2)
        } else {
            !bars.iter().any(|b| intersection(&at, b) > 0.0)
        };
        if settles && !blocked(&at) {
            return Some((swapped, at, over, crossed));
        }
    }
    None
}

/// One text layer's labels [`place`] places, as mark layer `layer`'s group: the value labels' stamped
/// `value_label_group` (bare text marks where none is described), a stack total's plain text group. Only the authored labels raise the
/// crowd warning.
pub fn value_labels(labels: &BarLabels, horizontal: bool, sites: &[Site], at: &dyn Fn(f64) -> f64, size: Size, torn: Option<&Torn>, layer: usize, (canvas, under, strikes): (&str, &[DataMark], &[Obstacle]), captions: &mut LayerCaptions, book: &FontBook, (chart_id, link_open): (&str, LinkOpen)) -> Result<(Vec<Node>, Option<Diagnostic>, bool), Diagnostic> {
    let placed = place(labels, horizontal, sites, at, size, torn, book)?;
    let printed = placed.iter().any(|label| !label.blank);
    let position = resolved_position(position_name(labels.position), labels.stacked);
    let weight = weight_css(labels.weight.as_ref().map(weight_value).transpose()?.as_ref());
    let family = &labels.family;
    let neutral_outside = labels.neutral.as_str();
    let mut nodes = Vec::with_capacity(placed.len());
    let mut inks = Vec::with_capacity(placed.len());
    let lines: Vec<Obstacle> = under.iter().filter(|m| matches!(m, DataMark::Line { .. })).flat_map(Obstacle::of_mark).chain(strikes.iter().cloned()).collect();
    let bars: Vec<Ink> = under.iter().filter(|m| matches!(m, DataMark::Tinted(inner, ..) if matches!(**inner, DataMark::Box(_)))).flat_map(DataMark::boxes).collect();
    let outside = Outside { offset: (labels.dx, labels.dy), position, horizontal_offset: offset_table(horizontal, position, (labels.dx, labels.dy))?, font_size: labels.size };
    // A label on a layer's line or a heavy gridline takes the other side of its bar's end; an inner segment has no other side.
    // Once one label crosses its bar end, the layer's others follow where they fit: one side reads as one layer.
    let optical = measure::optical_middle_drop(book.cap_height_em(family)?, labels.size);
    let swaps = |label: &Placed, follow: bool| match (label.ink, label.site.label.span, label.blank, label.inner_segment) {
        (Some(at), None, false, false) => {
            let over_bar = inside_bar(position) && !matches!(label.side, Some(LabelSide::Out(_)));
            other_side_of_the_bar_end(&outside, &label.spot, over_bar, label.site.center, (label.extent, label.ends), at.into(), (&lines, follow), &bars)
        }
        _ => None,
    };
    let own: Vec<_> = placed.iter().map(|label| swaps(label, false)).collect();
    let follow = own.iter().any(|swap| swap.as_ref().is_some_and(|&(.., across)| across));
    let follows: Vec<_> = placed.iter().zip(&own).map(|(label, own)| own.is_none().then(|| swaps(label, true).filter(|_| follow)).flatten()).collect();
    for (Placed { site, spot, side, ink, blank, extent: _, ends, inner_segment }, swap) in placed.into_iter().zip(own.into_iter().zip(follows).map(|(own, follows)| own.or(follows))) {
        let authored = site.patch.and_then(|patch| patch.label_color.as_deref()).or(labels.color.as_deref());
        let painted = LabelFace { family, features: &labels.features, size: labels.size, weight: site.patch.and_then(|patch| patch.label_weight.as_deref()).unwrap_or(&weight), slant: labels.slant.map(|slant| slant.as_str()) };
        let mut over_bar = inside_bar(position) && !matches!(side, Some(LabelSide::Out(_)));
        let (mut spot, mut ink) = (spot, ink);
        if let Some((swapped, swapped_ink, now_over_bar, _)) = swap {
            (spot, ink, over_bar) = (swapped, Some(swapped_ink.into()), now_over_bar);
        }
        // A label that meets a layer's label stacks with it outside its bar's tip, in the outside ink.
        if let (Some(at), Some(ends), None, false) = (ink, ends, site.label.span, blank) {
            if let Some((stacked_spot, stacked_ink)) = captions.stack(&outside, site.center, ends, inner_segment, at.into()) {
                (spot, ink, over_bar) = (stacked_spot, Some(stacked_ink.into()), false);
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
                label_fill(authored, over_bar, side, canvas, series_ink.as_deref(), neutral_outside)
            }
        };
        if let Some((ink, rect)) = held {
            let ground = pattern_ground(on, neutral_outside, canvas)?.1;
            nodes.push(linked_receded(site.href, link_open, site.recede, &["fill", "stroke"], ground_node(&ground, &ink, &rect, labels.size)));
        }
        // A horizontal bar passes no width: its text runs along the bar and flips out when it does not fit.
        if let Some(ink) = ink {
            inks.push((ink, over_bar.then_some(site.bar_width).filter(|_| !horizontal)));
        }
        if labels.dy.is_none() && spot.baseline == "middle" {
            spot.y += optical;
        }
        let text = site.label.text.as_deref().filter(|_| !blank);
        let node = label_node(&spot, (0.0, 0.0), &painted, fill, site.aria, labels.kind != LabelKind::Total, text, ink).map_err(diag::err_internal)?;
        nodes.push(linked_receded(site.href, link_open, site.recede, &["fill", "stroke"], node));
    }
    let crowded = (labels.kind == LabelKind::Values).then(|| crowded_worst(inks)).flatten().map(|(label_width, slot_width)| {
        diag::warn_value_labels_crowd_width(chart_id, label_width, slot_width).with_sink_param("layer", serde_json::Value::Null)
    });
    let name = format!("layer_{layer}_marks");
    let group = match labels.kind {
        LabelKind::Total => mark_group("text", &name, nodes),
        LabelKind::Values | LabelKind::Zero if sites.iter().all(|site| site.aria.is_none()) => return Ok((nodes, crowded, printed)),
        LabelKind::Values | LabelKind::Zero => value_label_group(&name, nodes),
    };
    Ok((vec![group.map_err(diag::err_internal)?], crowded, printed))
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
    use crate::plot::annotation::DataMark;

    /// Over a dark mark the canvas reads better than the ink; off every mark the ink does.
    #[test]
    fn a_label_reads_against_the_mark_under_it() {
        let dark = [DataMark::Tinted(Box::new(DataMark::rect(0.0, 0.0, 10.0, 10.0)), "#10204a".into(), 1.0)];
        assert_eq!(knockout_ink("#ffffff", "#222222", &dark, (5.0, 5.0)).unwrap(), "#ffffff");
        assert_eq!(knockout_ink("#ffffff", "#222222", &dark, (50.0, 5.0)).unwrap(), "#222222");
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
        let label = Node::text(Role::Label, (50.0, y), Attrs::new().set("fill", fill), "154k").with_text_bounds(Bounds { x1: 40.0, y1: y - 9.0, x2: 60.0, y2: y + 3.0 });
        vec![Node::group(Role::Chrome, Attrs::new().set("data-dbt-value-label", "true"), vec![label])]
    }

    fn only(nodes: &[Node]) -> &Node {
        let Shape::Group(children) = &nodes[0].shape else { panic!("a group") };
        &children[0]
    }

    fn run(nodes: &mut [Node], horizontal: bool, floor: f64) {
        clear_of_floating_legend(nodes, LEGEND, horizontal, floor, CANVAS, (&[], (0.0, 0.0))).unwrap();
    }

    #[test]
    fn a_covered_label_drops_to_just_under_the_legend_in_its_own_ink() {
        let mut nodes = labeled(INK, 15.0);
        run(&mut nodes, false, 200.0);
        let Shape::Text { at, bounds, .. } = &only(&nodes).shape else { panic!("text") };
        let ink = bounds.expect("still measured");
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
