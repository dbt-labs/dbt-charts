//! A gradient legend: Vega's color bar over a continuous scale, laid and drawn by
//! `GradientAt::with_ends`, `GradientAt::legend`, `VerticalGradient::nodes`,
//! `continuous_gradient_def`, `gradient_length`,
//! `gradient_tick_count`, `gradient_labeled_values` and `gradient_legend_box`.
//!
//! A title over a 16 px bar `gradientLength` long (the plot's height clamped to 64..200), the scale's lowest value at the
//! bottom, each labeled value beside it at its position. The strip sits where a side legend does
//! ([`legend::right_origin`]) and joins the plot's fit by its far edge alone. On the top or bottom edge the bar lies
//! across (an authored `direction: vertical` stands it upright, as `over_ladder` draws it), and so does one a side strip's
//! `direction: horizontal` turns: [`horizontal_gradient_length`] long, the lowest
//! value at the left and the labels in one row under it (an end label flush to its end, every other centered on its
//! value), the box as wide as the labels reach ([`horizontal_reach`]).
//!
//! The labels are the scale's own ticks (its two ends when fewer than three), or `ends` when the chart pins them;
//! a diverging scale labels no pivot. Labels too close to draw thin by an even stride that keeps both ends. Nothing
//! here reads a chart: the bound [`GradientKey`] holds the scale, the ends, the title and the walked style.
//!
//! Not drawn: a column format and authored `values`; a caller refuses them by name.

use bind::context::Context;
use board_model::style::legend::LegendEdge;
use bind::bound::GradientKey;
use bind::formats::ResolvedFormat;
use bind::legend_position::Placement;
use board_model::style::legend::LegendStyleBase;
use bind::color_scale::{unit_position, ContinuousColor};
use bind::legend_numerals::{legend_numerals, LegendNumeral};
use bind::legend::KeyTick;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use measure::{baseline_shift, optical_middle_drop};
use scene::{Attrs, Bounds, Node, Role, Shape};

use super::cartesian::Ink;
use crate::chrome::axis_ladder::column_text;
use crate::chrome::axis_ticks::value_stubs;
use super::label::close;
use super::legend::{ink, inset, reserved_origin, right_origin, Backdrop, OFFSET, TITLE_PADDING};
use crate::contract::legend_label_attrs;
use crate::geom::{Insets, Size};

/// Vega-Lite's `gradientThickness`: the bar's width.
pub const THICKNESS: f64 = 16.0;
/// Vega-Lite's `gradientLength` is the plot's height clamped to these.
pub const LENGTH_MIN: f64 = 64.0;
pub const LENGTH_MAX: f64 = 200.0;
/// How many ticks color the bar between its two ends.
pub const STOP_TICKS: usize = 15;

/// A vertical bar's length beside a plot `plot_height` tall.
pub fn gradient_length(plot_height: f64) -> f64 {
    plot_height.clamp(LENGTH_MIN, LENGTH_MAX)
}

/// `colors` as a bar's stops, evenly spaced from the first at offset 0 to the last at 1.
pub fn even_stops(colors: &[String]) -> Vec<(f64, String)> {
    let span = colors.len().saturating_sub(1).max(1) as f64;
    colors.iter().enumerate().map(|(at, color)| (at as f64 / span, color.clone())).collect()
}

/// Vega-Lite's `gradientHorizontalMinLength`: a horizontal bar off the top and bottom strips, and the floor of one on them.
const HORIZONTAL_MIN_LENGTH: f64 = 100.0;

/// A horizontal bar's length (`defaultGradientLength`): on a reserved top or bottom strip the unit's width clamped to
/// `gradientHorizontal{Min,Max}Length`, else `gradientHorizontalMinLength` alone.
pub fn horizontal_gradient_length(edge: LegendEdge, overlay: bool, plot_width: f64) -> f64 {
    if !overlay && matches!(edge, LegendEdge::Top | LegendEdge::Bottom) {
        plot_width.clamp(HORIZONTAL_MIN_LENGTH, LENGTH_MAX)
    } else {
        HORIZONTAL_MIN_LENGTH
    }
}

/// A bar's length on `side` for a `plot`: an upright bar follows the plot's height (`gradient_length`), one lying across its
/// strip `horizontal_gradient_length`.
fn bar_length(side: LegendEdge, across: bool, plot: Size, overlay: bool) -> f64 {
    if !across {
        return gradient_length(plot.height);
    }
    horizontal_gradient_length(side, overlay, plot.width)
}

/// How far a horizontal bar `length` long and its labels reach: a label centered on a value near the far end runs past it.
pub fn horizontal_reach(values: &[f64], widths: &[f64], (min, max): (f64, f64), length: f64) -> f64 {
    values
        .iter()
        .zip(widths)
        .map(|(&value, &width)| {
            let t = unit_position(value, min, max);
            if t >= 1.0 { length } else if t <= 0.0 { width } else { length * t + width / 2.0 }
        })
        .fold(length, f64::max)
}

/// Each label of a horizontal bar at `x`, `length` long: its anchor, its x, and whether it shows ([`ends_kept`]
/// over one row, where only the horizontal gaps decide), at `y` with labels `size` tall.
pub fn horizontal_labels(values: &[f64], widths: &[f64], (min, max): (f64, f64), (x, y): (f64, f64), length: f64, size: f64) -> Vec<(&'static str, f64, bool)> {
    let placed: Vec<(&'static str, f64)> = values
        .iter()
        .map(|&value| {
            let t = unit_position(value, min, max);
            let anchor = if t <= 0.0 { "start" } else if t >= 1.0 { "end" } else { "middle" };
            (anchor, x + length * t)
        })
        .collect();
    let ink: Vec<Bounds> = placed
        .iter()
        .zip(widths)
        .map(|(&(anchor, at), &width)| {
            let left = match anchor {
                "start" => at,
                "end" => at - width,
                _ => at - width / 2.0,
            };
            Bounds { x1: left, y1: y, x2: left + width, y2: y + size }
        })
        .collect();
    placed.into_iter().zip(ends_kept(&ink)).map(|((anchor, at), shown)| (anchor, at, shown)).collect()
}

/// Which labels of a bar show: every k-th, at the smallest stride that reaches both ends with none touching, else the two ends.
/// A bar ends on a labeled number, so thinning never drops an end.
fn ends_kept(ink: &[Bounds]) -> Vec<bool> {
    let last = ink.len().saturating_sub(1);
    let every = |stride: usize| (0..ink.len()).map(|at| at % stride == 0).collect::<Vec<_>>();
    let clear = |shown: &Vec<bool>| {
        let kept: Vec<&Bounds> = ink.iter().zip(shown).filter_map(|(bounds, &shown)| shown.then_some(bounds)).collect();
        kept.windows(2).all(|pair| matches!(pair, [a, b] if !close(a, b, 0.0)))
    };
    (1..=last).filter(|&stride| last.is_multiple_of(stride)).map(every).find(clear).unwrap_or_else(|| every(last.max(1)))
}

/// A horizontal box as wide as its labels reach (`reach`) or its title, ceiled only when a title or a label widens it past
/// the bar `length`.
fn horizontal_box(title_width: Option<f64>, reach: f64, length: f64) -> f64 {
    let width = title_width.map_or(reach, |title| title.max(reach));
    if title_width.is_some() || reach > length { width.ceil() } else { width }
}

/// A laid-out gradient legend for one plot height.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientLegend {
    placement: Placement,
    /// The bar lies across its strip: on the top or bottom one, or on a side one by `direction: horizontal`.
    across: bool,
    id: String,
    /// The `<linearGradient>`'s `(offset, color)` stops, the scale's lowest value first.
    stops: Vec<(f64, String)>,
    length: f64,
    range: (f64, f64),
    values: Vec<f64>,
    labels: Vec<String>,
    /// Each label's shaped width, which a horizontal bar's row places by.
    label_widths: Vec<f64>,
    label_ink: Ink,
    /// An upright bar's numbers stand on one decimal mark, ending at one edge; dates and a row's labels read from their start.
    column: bool,
    /// Half a digit's height, which an upright bar's end numbers reach past its ends.
    overhang: f64,
    /// The tick an upright bar's numbers hang from.
    tick: KeyTick,
    /// The bar's gap to its labels (`legend.label.padding`).
    offset: f64,
    title: Option<(Ink, String)>,
    /// The title's shaped width, which a horizontal box is at least as wide as.
    title_width: Option<f64>,
    width: f64,
    /// The space between the box's edge and the bar ([`inset`]), and the box behind it.
    pad: f64,
    backdrop: Backdrop,
}

/// `id` and a digest of the stops it paints. `url(#id)` resolves to the first definition in the document, so two boards whose
/// charts share a key but not a theme must not share an id. The bar's direction is not hashed.
fn named_for(id: &str, stops: &[(f64, String)]) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for (offset, color) in stops {
        digest.update(offset.to_le_bytes());
        digest.update(color.as_bytes());
        digest.update([0]);
    }
    let digest = digest.finalize();
    format!("{id}-{:02x}{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2], digest[3])
}

impl GradientLegend {
    /// `key`'s bar beside a `plot`, its gradient named `id`: along its height on a side strip, across its width on the top or
    /// bottom one.
    pub fn lay_out(context: &Context, key: &GradientKey, id: &str, book: &FontBook, plot: Size) -> Result<Self, Diagnostic> {
        let label_ink = ink(&key.base.label.element.font)?.plain(key.plain);
        let title = key.title.as_deref().map(|text| Ok::<_, Diagnostic>((ink(&key.base.title.element.font)?.plain(key.plain), text.to_string()))).transpose()?;
        let side = key.placement.edge;
        let across = !bind::legend::runs_vertical(&key.base, side);
        let length = bar_length(side, across, plot, key.placement.overlay);
        Self::build(context, (&key.scale, key.ends.as_deref(), key.format.as_ref()), (key.placement, across), (&key.base, &key.tick), id, (label_ink, key.base.label.element.padding), title, book, length)
    }

    fn horizontal(&self) -> bool {
        self.across
    }

    /// A bar over a ladder the family already bound: `colors` paints it, `values` are labeled `labels`
    /// (a heatmap's own ticks, formatted by its tooltip format), under `title` in the walked `base` faces, on `side`
    /// upright or `across` it, beside a `plot`.
    pub fn over_ladder(context: &Context, (colors, range): (&ContinuousColor, (f64, f64)), (values, labels): (&[f64], &[LegendNumeral]), (base, title, tick): (&LegendStyleBase, Option<&str>, &KeyTick), (placement, across): (Placement, bool), id: &str, book: &FontBook, plot: Size) -> Result<Self, Diagnostic> {
        let label_ink = ink(&base.label.element.font)?.plain(true);
        let title = title.map(|text| Ok::<_, Diagnostic>((ink(&base.title.element.font)?.plain(true), text.to_string()))).transpose()?;
        let stops = match colors.baked_stops() {
            Some(colors) => even_stops(colors),
            None => stops(context, colors)?,
        };
        let length = bar_length(placement.edge, across, plot, placement.overlay);
        Self::assemble(context, (placement, across), (base, tick), id, stops, range, (values.to_vec(), labels.to_vec()), (label_ink, base.label.element.padding), title, book, length)
    }

    fn build(context: &Context, (scale, ends, format): (&ContinuousColor, Option<&[f64]>, Option<&ResolvedFormat>), (placement, across): (Placement, bool), (base, tick): (&LegendStyleBase, &KeyTick), id: &str, ink: (Ink, f64), title: Option<(Ink, String)>, book: &FontBook, length: f64) -> Result<Self, Diagnostic> {
        let ladder = ladder(context, scale, ends, format, length)?;
        Self::assemble(context, (placement, across), (base, tick), id, stops(context, scale)?, (scale.lo, scale.hi), ladder, ink, title, book, length)
    }

    fn assemble(context: &Context, (placement, across): (Placement, bool), (base, tick): (&LegendStyleBase, &KeyTick), id: &str, stops: Vec<(f64, String)>, range: (f64, f64), (values, labels): (Vec<f64>, Vec<LegendNumeral>), (label_ink, offset): (Ink, f64), title: Option<(Ink, String)>, book: &FontBook, length: f64) -> Result<Self, Diagnostic> {
        // Every run of the bar is shaped at the face's default weight, a bold title included
        // (`measure_shaped`).
        let advance = |text: &str, ink: &Ink| book.run(text, &Font { weight: Some(400.0), italic: false, ..ink.font() }).map(|run| run.advance).map_err(diag::err_internal);
        let column = !across && !labels.iter().any(LegendNumeral::is_date);
        let label_ink = if across { label_ink } else { label_ink.tabular() };
        let labels = labels
            .iter()
            .map(|label| column_text(context, label.as_ref(), label.pad().filter(|_| column), (label_ink.family(), label_ink.features()), book))
            .collect::<Result<Vec<_>, _>>()?;
        // From a value down to the baseline that optically centers a number on it: half the cap height.
        let overhang = if across { 0.0 } else { baseline_shift("middle", label_ink.size) + optical_middle_drop(book.cap_height_em(label_ink.family()).map_err(diag::err_internal)?, label_ink.size) };
        let label_widths = labels.iter().map(|label| advance(label, &label_ink)).collect::<Result<Vec<_>, _>>()?;
        let widest = label_widths.iter().copied().fold(0.0_f64, f64::max);
        let title_width = title.as_ref().map(|(face, text)| advance(text, face)).transpose()?;
        let width = if across {
            horizontal_box(title_width, horizontal_reach(&values, &label_widths, range, length), length)
        } else {
            title_width.unwrap_or(0.0).max(THICKNESS + offset + widest).ceil()
        };
        Ok(Self { placement, across, id: named_for(id, &stops), stops, length, range, values, labels, label_widths, label_ink, column, overhang, tick: tick.clone(), offset, title, title_width, width, pad: inset(base, placement.overlay), backdrop: Backdrop::of(base, placement.overlay) })
    }

    /// A horizontal bar whose box holds no labels: a date bar's ladder is drawn at paint, by
    /// length, so the box
    /// it slides and fits is the bar's own width (or its title's), not the labels' reach.
    pub fn labels_outside_block(mut self) -> Self {
        if self.across {
            self.width = horizontal_box(self.title_width, self.length, self.length);
        }
        self
    }

    /// The box `(width, height)`: `ceil(max(title, bar + offset + widest label))` wide, the bar under a title band of
    /// `titleFontSize + titlePadding`.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = if self.horizontal() { (self.width, self.band() + THICKNESS + self.offset + self.label_ink.size) } else { (self.width, self.band() + self.length + 2.0 * self.overhang) };
        (width + 2.0 * self.pad, height + 2.0 * self.pad)
    }

    fn band(&self) -> f64 {
        self.title.as_ref().map_or(0.0, |(face, _)| face.size + TITLE_PADDING)
    }

    /// The group's top-left in plot-local coordinates: the strip's (`legend_origin`), a left one ending `OFFSET` short of the
    /// plot's near edge.
    pub fn origin(&self, plot: Size, axis: Insets) -> (f64, f64) {
        self.origin_of_stack(plot, axis, self.size(), 0.0)
    }

    /// [`Self::origin`] where the bar shares its top or bottom strip with other legends: the strip stands off the plot by the whole
    /// stack's `stack` height (`legend_origin` is given the stack's box).
    pub fn origin_of_stack(&self, plot: Size, axis: Insets, stack: (f64, f64), marks_top: f64) -> (f64, f64) {
        match self.placement.edge {
            LegendEdge::Left => ((-axis.left.max(0.0)).floor() - OFFSET - stack.0, 0.0),
            LegendEdge::Right => (right_origin(plot, axis), 0.0),
            LegendEdge::Top => reserved_origin(LegendEdge::Top, (0.0, 0.0), (-marks_top, 0.0), stack),
            LegendEdge::Bottom => reserved_origin(LegendEdge::Bottom, (0.0, 0.0), (0.0, plot.height + axis.bottom.max(0.0)), stack),
        }
    }

    /// The strip it sits on.
    pub fn side(&self) -> LegendEdge {
        self.placement.edge
    }

    /// Where the bar stands: its edge, its align along it and whether it floats.
    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// The legend's nodes with the group's top-left at `at`: the gradient def, the title, the bar and the labels.
    pub fn nodes(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        let (x, y) = (at.0 + self.pad, at.1 + self.pad);
        let (from, to) = if self.horizontal() { ((0.0, 0.0), (1.0, 0.0)) } else { ((0.0, 1.0), (0.0, 0.0)) };
        let gradient = Node::new(Role::Chrome, Attrs::new().set("id", self.id.as_str()), Shape::LinearGradient { from, to, stops: self.stops.clone() });
        let mut nodes = Vec::new();
        if self.backdrop.paints(canvas) {
            nodes.push(self.backdrop.node(self.size(), at));
        }
        nodes.push(Node::new(Role::Chrome, Attrs::new(), Shape::Defs(vec![gradient])));
        if let (Some((face, text)), Some(width)) = (&self.title, self.title_width) {
            let at = (x, y + baseline_shift("top", face.size));
            nodes.push(Node::text(Role::Label, at, face.attrs(Some("start")), text.as_str(), crate::text::line_ink(at, width, face.size, "start")));
        }
        let bar_y = y + self.band();
        if self.horizontal() {
            nodes.push(Node::rect(Role::Legend, (x, bar_y, self.length, THICKNESS), Attrs::new().set("fill", format!("url(#{})", self.id))));
            let size = self.label_ink.size;
            let label_y = bar_y + THICKNESS + self.offset + baseline_shift("top", size);
            let labels = horizontal_labels(&self.values, &self.label_widths, self.range, (x, label_y), self.length, size)
                .into_iter()
                .zip(self.labels.iter().zip(&self.label_widths))
                .map(|((anchor, at, shown), (text, width))| Node::text(Role::Label, (at, label_y), self.label_ink.attrs(Some(anchor)).set_if(!shown, "opacity", "0"), text.as_str(), crate::text::line_ink((at, label_y), *width, size, anchor)))
                .collect();
            nodes.push(Node::group(Role::Legend, legend_label_attrs(None, false), labels));
            return nodes;
        }
        let bar_y = bar_y + self.overhang;
        nodes.push(Node::rect(Role::Legend, (x, bar_y, THICKNESS, self.length), Attrs::new().set("fill", format!("url(#{})", self.id))));
        let (label_x, size) = (x + THICKNESS + self.offset, self.label_ink.size);
        let (min, max) = self.range;
        // Each label stands optically centered on its value, the end ones reaching past the bar.
        let placed: Vec<f64> = self
            .values
            .iter()
            .map(|&value| {
                let t = unit_position(value, min, max);
                bar_y + if t.is_nan() { 0.0 } else { self.length * (1.0 - t) }
            })
            .collect();
        // Every label shares one column, so only the vertical gaps decide an overlap.
        let ink: Vec<Bounds> = placed.iter().map(|&y| Bounds { x1: label_x, y1: y - size / 2.0, x2: label_x + 1.0, y2: y + size / 2.0 }).collect();
        let kept = ends_kept(&ink);
        // An end tick sits flush: its stroke stops at the bar's end instead of straddling it.
        let half = self.tick.width / 2.0;
        let ticked = placed.iter().zip(&kept).filter_map(|(&y, &shown)| shown.then_some(y.max(bar_y + half).min(bar_y + self.length - half)));
        nodes.extend(value_stubs((&self.tick.color, self.tick.width), ticked, x + THICKNESS, 1.0, self.tick.length, &[]));
        let widest = self.label_widths.iter().copied().fold(0.0_f64, f64::max);
        let (anchor, anchor_x) = if self.column { ("end", label_x + widest) } else { ("start", label_x) };
        let labels = self
            .labels
            .iter()
            .zip(&self.label_widths)
            .zip(placed.iter().zip(kept))
            .map(|((text, width), (&y, shown))| {
                let at = (anchor_x, y + self.overhang);
                Node::text(Role::Label, at, self.label_ink.attrs(Some(anchor)).set_if(!shown, "opacity", "0"), text.as_str(), crate::text::line_ink(at, *width, size, anchor))
            })
            .collect();
        nodes.push(Node::group(Role::Legend, legend_label_attrs(None, false), labels));
        nodes
    }
}

/// The values a bar `length` long labels and their text: `ends` when the chart pins them (a repeat, `NaN` included, is one
/// entry), else the scale's ticks, its two ends when there are fewer than three (one when they coincide). Each prints at the
/// precision the tick step implies ([`legend_numerals`]).
fn ladder(context: &Context, scale: &ContinuousColor, ends: Option<&[f64]>, format: Option<&ResolvedFormat>, length: f64) -> Result<(Vec<f64>, Vec<LegendNumeral>), Diagnostic> {
    ladder_at(context, scale, ends, format, ((length / 100.0).floor() as usize * 2).max(2))
}

/// The labeled values of a bar (or of a symbol legend standing for it) aiming at `count` ticks: the `ends` pinned, else
/// the scale's own ladder.
pub fn ladder_at(context: &Context, scale: &ContinuousColor, ends: Option<&[f64]>, format: Option<&ResolvedFormat>, count: usize) -> Result<(Vec<f64>, Vec<LegendNumeral>), Diagnostic> {
    let (lo, hi) = (scale.lo, scale.hi);
    if scale.is_dated() {
        if let Some(pinned) = ends {
            let labels = pinned.iter().map(|&day| LegendNumeral::date(context, day, scale.is_aware())).collect::<Result<_, _>>()?;
            return Ok((pinned.to_vec(), labels));
        }
        // A date scale's ticks are the time ladder's, labeled `%b %d, %Y` on the scale's own clock.
        let same = lo == hi || (lo.is_nan() && hi.is_nan());
        let ticks = if same { vec![lo] } else { time_ticks(context, scale, count)? };
        let values = match (ticks.len() < 3, same) {
            (false, _) | (true, true) => ticks,
            (true, false) => vec![lo, hi],
        };
        let labels = values.iter().map(|&day| LegendNumeral::date(context, day, scale.is_aware())).collect::<Result<_, _>>()?;
        return Ok((values, labels));
    }
    let rungs = scale.rungs();
    let ladder = if rungs.is_empty() { d3rs::ticks::legend_ticks(lo, hi, count, None) } else { rungs };
    let values = match ends {
        Some(pinned) => {
            let mut values: Vec<f64> = Vec::new();
            for &value in pinned {
                if !values.iter().any(|&seen| seen == value || (seen.is_nan() && value.is_nan())) {
                    values.push(value);
                }
            }
            values
        }
        None => {
            match (ladder.len() < 3, lo == hi || (lo.is_nan() && hi.is_nan())) {
                (false, _) => ladder,
                (true, true) => vec![lo],
                (true, false) => vec![lo, hi],
            }
        }
    };
    let format = format.ok_or_else(|| diag::err_internal("a number scale's key holds its column's format"))?;
    let labels = legend_numerals(context, format, &values)?;
    Ok((values, labels))
}

/// The bar's stops (`continuous_gradient_def`): a stop at each end and at each of the scale's 15 ticks in its own color; a
/// one-value or empty domain has no ticks to sample, so Vega runs the whole ramp across the bar in 20 even steps.
fn stops(context: &Context, scale: &ContinuousColor) -> Result<Vec<(f64, String)>, Diagnostic> {
    let (lo, hi) = (scale.lo, scale.hi);
    if lo == hi || lo.is_nan() || hi.is_nan() {
        return Ok((0..=20).map(|step| (f64::from(step) / 20.0, scale.fill_at(f64::from(step) / 20.0))).collect());
    }
    let ticks = if scale.is_dated() { time_ticks(context, scale, STOP_TICKS)? } else { d3rs::ticks::d3_ticks(lo, hi, STOP_TICKS) };
    let lead = ticks.first().is_none_or(|&t| t != lo).then_some(lo);
    let tail = ticks.last().is_none_or(|&t| t != hi).then_some(hi);
    Ok(lead.into_iter().chain(ticks.iter().copied()).chain(tail).map(|value| ((value - lo) / (hi - lo), scale.fill(value))).collect())
}

/// The time ladder's ticks over a date scale, in days, on the zone its instants read.
fn time_ticks(context: &Context, scale: &ContinuousColor, count: usize) -> Result<Vec<f64>, Diagnostic> {
    let zone = crate::time_ladder::ladder_zone(context, scale.is_aware());
    crate::time_ladder::zone_instants(context, scale.lo, scale.hi, count, zone.as_ref()).map_err(diag::err_internal)
}

#[cfg(test)]
mod tests {
    use bind::bound::Face;
    use board_model::facet::{FontWeightValue, SchemeName};
    use board_model::primitives::ScalePalette;
    use print::print;

    use super::*;

    fn book() -> FontBook {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dbt-charts/src/dbt_charts/core/render/fonts");
        FontBook::load_dir(&dir).expect("served faces")
    }

    fn face(family: &str, size: f64, color: &str) -> Ink {
        Ink::of(&Face { family: family.into(), features: Vec::new(), size, weight: FontWeightValue::Number(400.0), color: color.into(), italic: false }).unwrap()
    }

    /// The board's `number` format, which a column declaring none keys in.
    fn number(context: &Context) -> ResolvedFormat {
        bind::formats::column_format(bind::formats::Kind::Number, bind::formats::Tiers::default(), bind::formats::Formats::new(&context.number_locale, None), None, None, &[]).unwrap()
    }

    fn tick() -> KeyTick {
        KeyTick { color: "#999999".into(), width: 1.5, length: 4.0 }
    }

    fn base() -> LegendStyleBase {
        board_model::fixtures::resolved_style("clarity").unwrap().charts.key.legend.base.clone()
    }

    fn legend(context: &Context, scale: &ContinuousColor, ends: Option<&[f64]>, id: &str, title: Option<&str>, plot_height: f64) -> GradientLegend {
        let title = title.map(|text| (face("'Inter Variable', Inter, sans-serif", 12.0, "#313233"), text.to_string()));
        GradientLegend::build(context, (scale, ends, Some(&number(context))), (Placement::RIGHT, false), (&base(), &tick()), id, (face("'Q', \"R\"", 11.0, "#626366"), 8.0), title, &book(), plot_height.clamp(LENGTH_MIN, LENGTH_MAX)).unwrap()
    }

    /// A bar with the values and labels it is given, which a scale would not give it.
    fn bar(id: &str, title: Option<&str>, range: (f64, f64), values: &[f64], labels: &[&str], length: f64) -> GradientLegend {
        GradientLegend {
            placement: Placement::RIGHT,
            across: false,
            id: id.to_string(),
            stops: Vec::new(),
            length,
            range,
            values: values.to_vec(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            label_widths: vec![0.0; labels.len()],
            label_ink: face("'Q', \"R\"", 11.0, "#626366"),
            column: true,
            overhang: 4.0,
            tick: tick(),
            offset: 8.0,
            title: title.map(|text| (face("'Inter Variable', Inter, sans-serif", 12.0, "#313233"), text.to_string())),
            title_width: title.map(|text| text.len() as f64 * 6.0),
            width: 0.0,
            pad: 0.0,
            backdrop: Backdrop::of(&base(), false),
        }
    }

    /// Oracle: the pinned gradient legend markup over the same scales and styles, its bars in the vertical
    /// orientation: a titled blues bar with characters that need escaping, a one-value domain, two labels too close to
    /// draw (`parity`) and a `NaN` label, which Vega draws at the bar's origin. The golden is
    /// recorded, each text also
    /// carrying the `font-style` the walked style spells.
    #[test]
    fn gradient_legend_markup_is_pinned() {
    let context = &Context::default();
        let scale = |extent: (f64, f64)| {
            let target = bind::color_scale::ScaleTarget { palette: ScalePalette::Name(SchemeName::try_from("blues".to_string()).unwrap()), min: None, max: None, nice: Some(false), hinge: None, arm_mode: "asymmetric".to_string() };
            ContinuousColor::gradient(&target, Some(extent), extent, true).unwrap()
        };
        let (blues, flat) = (scale((2.5, 20.0)), scale((5.0, 5.0)));
        let mut svg = String::new();
        svg.push_str(&print(&legend(context, &blues, None, "g<'1", Some("Ti<&'\"tle"), 200.0).nodes((5.0, 7.5), "#ffffff")));
        svg.push('\n');
        svg.push_str(&print(&legend(context, &flat, None, "flat", Some("T"), 200.0).nodes((1.0, 2.0), "#ffffff")));
        svg.push('\n');
        svg.push_str(&print(&bar("vg", Some("VG"), (0.0, 10.0), &[0.0, 2.5, 10.0, f64::NAN], &["a", "b", "c", "NaN"], 90.0).nodes((6.0, 8.0), "#ffffff")[1..]));
        svg.push('\n');
        svg.push_str(&print(&bar("vh", None, (0.0, 10.0), &[4.9, 5.0, 5.1, 5.2], &["a", "b", "c", "d"], 20.0).nodes((0.0, 0.0), "#ffffff")[1..]));
        svg.push('\n');
        assert_eq!(svg, include_str!("gradient_legend_golden.svg"));
    }

    fn blues(extent: (f64, f64)) -> ContinuousColor {
        let target = bind::color_scale::ScaleTarget { palette: ScalePalette::Name(SchemeName::try_from("blues".to_string()).unwrap()), min: None, max: None, nice: Some(false), hinge: None, arm_mode: "asymmetric".to_string() };
        ContinuousColor::gradient(&target, Some(extent), extent, true).unwrap()
    }

    /// RJ 2026-12-21: a smooth color scale ends on a round number, and the bar labels the ladder that set those ends.
    #[test]
    fn a_niced_bar_labels_the_ladder_that_set_its_ends() {
        let context = &Context::default();
        let target = bind::color_scale::ScaleTarget { palette: ScalePalette::Name(SchemeName::try_from("blues".to_string()).unwrap()), min: None, max: None, nice: None, hinge: None, arm_mode: "asymmetric".to_string() };
        let scale = ContinuousColor::gradient(&target, Some((44.0, 1022.0)), (44.0, 1022.0), true).unwrap();
        assert_eq!((scale.lo, scale.hi), (0.0, 1200.0));
        for length in [200.0, 90.0] {
            assert_eq!(ladder(context, &scale, None, Some(&number(context)), length).unwrap().0, vec![0.0, 200.0, 400.0, 600.0, 800.0, 1000.0, 1200.0]);
        }
    }

    /// A small-decimal ladder stops at the bar's end: no rung of float noise past it.
    #[test]
    fn a_niced_ladder_never_overshoots_its_end() {
        let target = bind::color_scale::ScaleTarget { palette: ScalePalette::Name(SchemeName::try_from("blues".to_string()).unwrap()), min: None, max: None, nice: None, hinge: None, arm_mode: "asymmetric".to_string() };
        for extent in [(0.012, 0.068), (0.012, 0.058), (-0.148, -0.132)] {
            let scale = ContinuousColor::gradient(&target, Some(extent), extent, true).unwrap();
            let rungs = scale.rungs();
            assert_eq!((rungs.first(), rungs.last()), (Some(&scale.lo), Some(&scale.hi)), "{extent:?}: {rungs:?}");
        }
    }

    /// Crowded labels thin by an even stride that keeps both ends, down to the ends alone.
    #[test]
    fn thinned_labels_keep_both_ends() {
        let row = |count: usize| (0..count).map(|i| Bounds { x1: 10.0 * i as f64, y1: 0.0, x2: 10.0 * i as f64 + 15.0, y2: 10.0 }).collect::<Vec<_>>();
        assert_eq!(ends_kept(&row(5)), [true, false, true, false, true]);
        assert_eq!(ends_kept(&row(6)), [true, false, false, false, false, true]);
        assert_eq!(ends_kept(&row(1)), [true]);
    }

    /// `gradientLength` is the plot's height clamped to 64..200 (`gradient_length`).
    #[test]
    fn a_bar_is_as_long_as_its_plot_is_tall_between_64_and_200() {
    let context = &Context::default();
        let scale = blues((0.0, 30.0));
        let length = |plot_height| {
            let laid = legend(context, &scale, None, "g", None, plot_height);
            laid.size().1 - 2.0 * laid.overhang
        };
        assert_eq!((length(30.0), length(150.0), length(900.0)), (64.0, 150.0, 200.0));
    }

    /// A column's declared format prints each labeled value as a value axis ticks it: the symbol on
    /// every value, the zero bare.
    #[test]
    fn a_declared_format_prints_every_label() {
    let context = &Context::default();
        let currency = ResolvedFormat { spec: "$,.0f".into(), raw: Some("currency".into()), ..ResolvedFormat::default() };
        assert_eq!(ladder(context, &blues((0.0, 30.0)), None, Some(&currency), 200.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["0", "$10", "$20", "$30"]);
        assert_eq!(ladder(context, &blues((10.0, 40.0)), None, Some(&currency), 200.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["$10", "$20", "$30", "$40"]);
    }

    /// A bar of `length` px labels `floor(length / 100) * 2` ticks, at least two (`gradient_tick_count`); fewer than three
    /// ticks give the scale's two ends instead (`gradient_labeled_values`).
    #[test]
    fn the_labels_are_the_scales_ticks_or_its_ends_when_the_bar_is_too_short_for_three() {
    let context = &Context::default();
        let scale = blues((0.0, 30.0));
        assert_eq!(ladder(context, &scale, None, Some(&number(context)), 200.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["0", "10", "20", "30"]);
        assert_eq!(ladder(context, &scale, None, Some(&number(context)), 150.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["0", "30"]);
        let (values, labels) = ladder(context, &blues((5.0, 5.0)), None, Some(&number(context)), 200.0).unwrap();
        assert_eq!((values, labels), (vec![5.0], legend_numerals(context, &number(context), &[5.0]).unwrap()));
    }

    /// The ends a chart pins replace the ticks, labeled as an axis would tick them (1.5 keeps its decimal); a repeat is one
    /// entry, `NaN` included (the empty domain of a scale no mark fed).
    #[test]
    fn pinned_ends_replace_the_ticks_and_a_repeat_is_one_entry() {
    let context = &Context::default();
        let scale = blues((1.5, 9.0));
        let (values, labels) = ladder(context, &scale, Some(&[1.5, 9.0]), Some(&number(context)), 200.0).unwrap();
        assert_eq!(values, [1.5, 9.0]);
        assert_eq!(labels.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["1.5", "9"]);
        assert_eq!(ladder(context, &scale, Some(&[4.0, 4.0]), Some(&number(context)), 200.0).unwrap().0, vec![4.0]);
        assert_eq!(ladder(context, &scale, Some(&[f64::NAN, f64::NAN]), Some(&number(context)), 200.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["NaN"]);
    }

    /// The bar's stops: each end and each of the scale's 15 ticks, in the scale's own color, the lowest value first; a
    /// one-value domain runs the whole ramp across the bar in 20 even steps (`continuous_gradient_def`).
    #[test]
    fn the_gradient_samples_the_scales_ticks_between_its_ends() {
    let context = &Context::default();
        let scale = blues((2.5, 20.0));
        let stops = super::stops(context, &scale).unwrap();
        assert_eq!(stops.len(), 19);
        assert_eq!(stops[0], (0.0, scale.fill(2.5)));
        assert_eq!(stops[1], ((3.0 - 2.5) / 17.5, scale.fill(3.0)));
        assert_eq!(stops[18], (1.0, scale.fill(20.0)));
        let flat = super::stops(context, &blues((5.0, 5.0))).unwrap();
        assert_eq!((flat.len(), flat[10].0), (21, 0.5));
    }

    /// The box is `ceil(max(title, bar + offset + widest label))` wide under a title band of `titleFontSize + titlePadding`
    /// (`gradient_legend_box`), and sits `OFFSET` past the plot's ceiled edge.
    #[test]
    fn the_box_is_as_wide_as_its_title_or_its_labels_and_sits_past_the_plot() {
    let context = &Context::default();
        let scale = blues((0.0, 30.0));
        let widest = book().run("30", &Font { weight: Some(400.0), italic: false, ..face("'Q', \"R\"", 11.0, "#626366").tabular().font() }).unwrap().advance;
        let bare = legend(context, &scale, None, "g", None, 200.0);
        let reached = 2.0 * bare.overhang;
        assert_eq!(bare.size(), ((16.0 + 8.0 + widest).ceil(), 200.0 + reached));
        let titled = legend(context, &scale, None, "g", Some("A title much wider than the bar and its labels"), 200.0);
        assert!(titled.size().0 > 100.0);
        assert_eq!(titled.size().1, 200.0 + 12.0 + 5.0 + reached);
        assert_eq!(titled.origin(Size { width: 400.5, height: 200.0 }, Insets::ZERO), (419.0, 0.0));
    }

    /// RJ 2026-12-22: a color bar's numbers stand on one decimal mark, ticked, the end ones centered on the bar's ends.
    #[test]
    fn a_bars_end_numbers_center_on_its_ends_and_its_numbers_end_in_one_column() {
        let context = &Context::default();
        let laid = legend(context, &blues((0.0, 1.5)), None, "g", None, 200.0);
        let svg = print(&laid.nodes((0.0, 0.0), "#ffffff"));
        let each = |pattern: &str| regex::Regex::new(pattern).unwrap().captures_iter(&svg).map(|c| c[1].to_string()).collect::<Vec<_>>();
        let number = |text: &str| text.parse::<f64>().unwrap();
        let top = number(&each(r#"<rect[^>]* y="([^"]+)""#)[0]);
        let drop = baseline_shift("middle", 11.0) + optical_middle_drop(book().cap_height_em("'Q', \"R\"").unwrap(), 11.0);
        let baselines: Vec<f64> = each(r#"<text x="[^"]+" y="([^"]+)""#).iter().map(|y| number(y)).collect();
        let first = baselines.iter().copied().fold(f64::MAX, f64::min);
        let last = baselines.iter().copied().fold(f64::MIN, f64::max);
        assert!((first - drop - top).abs() < 0.05 && (last - drop - (top + 200.0)).abs() < 0.05, "{svg}");
        assert!((top - drop).abs() < 0.05, "the box holds the top number's upper half: {svg}");
        assert!(each(r#"<text [^>]*text-anchor="([a-z]+)""#).iter().all(|anchor| anchor == "end"), "{svg}");
        assert_eq!(svg.matches("<line ").count(), baselines.len(), "one tick per label: {svg}");
        // RJ 2026-12-23: the end ticks sit flush, their outer edges on the bar's ends; the ticks between stand on their values.
        let ticks: Vec<f64> = each(r#"<line [^>]*y1="([^"]+)""#).iter().map(|y| number(y)).collect();
        let half = tick().width / 2.0;
        let (highest, lowest) = (ticks.iter().copied().fold(f64::MAX, f64::min), ticks.iter().copied().fold(f64::MIN, f64::max));
        assert!((highest - half - top).abs() < 0.01 && (lowest + half - (top + 200.0)).abs() < 0.01, "{svg}");
        assert!(ticks.iter().any(|y| (y - (top + 200.0 * (1.0 - 0.5 / 1.5))).abs() < 0.01), "{svg}");
        assert_eq!(laid.size().1, 200.0 + 2.0 * laid.overhang);
    }
}
