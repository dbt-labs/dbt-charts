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
use bind::temporal::{floor_to_bucket_start, next_bucket, TimeUnit};
use d3rs::calendar::{civil_from_days, days_from_civil};
use board_model::style::font::LetterCase;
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
use super::time_axis::intervals::{crowded, intervals, Frame};
use super::time_cadence::Words;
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
    /// The values an upright bar ticks when its labels are periods centered on their spans: every boundary, in place of a tick
    /// under each label.
    boundaries: Option<Vec<f64>>,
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
        Self::assemble(context, (placement, across), (base, tick), id, stops, range, (values.to_vec(), labels.to_vec()), None, (label_ink, base.label.element.padding), title, book, length)
    }

    fn build(context: &Context, (scale, ends, format): (&ContinuousColor, Option<&[f64]>, Option<&ResolvedFormat>), (placement, across): (Placement, bool), (base, tick): (&LegendStyleBase, &KeyTick), id: &str, ink: (Ink, f64), title: Option<(Ink, String)>, book: &FontBook, length: f64) -> Result<Self, Diagnostic> {
        let intervals = if across || ends.is_some() || !scale.is_dated() { None } else { interval_ladder(context, scale, ink.0.size, length)? };
        let stops = stops(context, scale)?;
        let (stops, range, ladder, boundaries) = match intervals {
            Some(Periods { range, stops: own, boundaries, centers, labels }) => (own.unwrap_or_else(|| widened(stops, (scale.lo, scale.hi), range)), range, (centers, labels), Some(boundaries)),
            None => (stops, (scale.lo, scale.hi), ladder(context, scale, ends, format, length)?, None),
        };
        Self::assemble(context, (placement, across), (base, tick), id, stops, range, ladder, boundaries, ink, title, book, length)
    }

    fn assemble(context: &Context, (placement, across): (Placement, bool), (base, tick): (&LegendStyleBase, &KeyTick), id: &str, stops: Vec<(f64, String)>, range: (f64, f64), (values, labels): (Vec<f64>, Vec<LegendNumeral>), boundaries: Option<Vec<f64>>, (label_ink, offset): (Ink, f64), title: Option<(Ink, String)>, book: &FontBook, length: f64) -> Result<Self, Diagnostic> {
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
        Ok(Self { placement, across, id: named_for(id, &stops), stops, length, range, values, boundaries, labels, label_widths, label_ink, column, overhang, tick: tick.clone(), offset, title, title_width, width, pad: inset(base, placement.overlay), backdrop: Backdrop::of(base, placement.overlay) })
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
        let at = |value: f64| {
            let t = unit_position(value, min, max);
            bar_y + if t.is_nan() { 0.0 } else { self.length * (1.0 - t) }
        };
        let placed: Vec<f64> = self.values.iter().map(|&value| at(value)).collect();
        // Every label shares one column, so only the vertical gaps decide an overlap. A bar of periods labels each one
        // ([`interval_ladder`] checked they fit) and ticks every boundary.
        let ink: Vec<Bounds> = placed.iter().map(|&y| Bounds { x1: label_x, y1: y - size / 2.0, x2: label_x + 1.0, y2: y + size / 2.0 }).collect();
        let kept = if self.boundaries.is_some() { vec![true; placed.len()] } else { ends_kept(&ink) };
        // An end tick sits flush: its stroke stops at the bar's end instead of straddling it.
        let half = self.tick.width / 2.0;
        let ticked: Vec<f64> = match &self.boundaries {
            Some(boundaries) => boundaries.iter().map(|&value| at(value)).collect(),
            None => placed.iter().zip(&kept).filter_map(|(&y, &shown)| shown.then_some(y)).collect(),
        };
        let ticked = ticked.into_iter().map(|y| y.max(bar_y + half).min(bar_y + self.length - half));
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
#[allow(clippy::disallowed_methods, reason = "the color bar's rungs, the legend picker (RJ L7 2026-12-18)")]
pub fn ladder_at(context: &Context, scale: &ContinuousColor, ends: Option<&[f64]>, format: Option<&ResolvedFormat>, count: usize) -> Result<(Vec<f64>, Vec<LegendNumeral>), Diagnostic> {
    let (lo, hi) = (scale.lo, scale.hi);
    if scale.is_dated() {
        if let Some(pinned) = ends {
            let labels = pinned.iter().map(|&day| LegendNumeral::date(context, day, scale.is_aware())).collect::<Result<_, _>>()?;
            return Ok((pinned.to_vec(), labels));
        }
        // A date scale's ticks are the time ladder's, spelled as the date axis spells its own.
        let same = lo == hi || (lo.is_nan() && hi.is_nan());
        let ticks = if same { vec![lo] } else { time_ticks(context, scale, count)? };
        let (values, on_ticks) = match (ticks.len() < 3, same) {
            (false, _) => (ticks, true),
            (true, true) => (ticks, false),
            (true, false) => (vec![lo, hi], false),
        };
        let labels = if on_ticks { LegendNumeral::date_ticks(context, &values, scale.is_aware())? } else { values.iter().map(|&day| LegendNumeral::date(context, day, scale.is_aware())).collect::<Result<_, _>>()? };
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
    let labels = legend_numerals(context, format, &values, true)?;
    Ok((values, labels))
}

/// The bar's stops (`continuous_gradient_def`): a stop at each end and at each of the scale's 15 ticks in its own color; a
/// one-value or empty domain has no ticks to sample, so Vega runs the whole ramp across the bar in 20 even steps.
#[allow(clippy::disallowed_methods, reason = "color sample points along the bar, never labeled")]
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

/// `stops` over `from` restated over the wider `to`, each end's color held across the added length.
fn widened(stops: Vec<(f64, String)>, (lo, hi): (f64, f64), (from, to): (f64, f64)) -> Vec<(f64, String)> {
    let at = |offset: f64| (lo + offset * (hi - lo) - from) / (to - from);
    let (first, last) = (stops.first().map(|stop| stop.1.clone()), stops.last().map(|stop| stop.1.clone()));
    let lead = (from < lo).then(|| first.map(|color| (0.0, color))).flatten();
    let tail = (to > hi).then(|| last.map(|color| (1.0, color))).flatten();
    lead.into_iter().chain(stops.into_iter().map(|(offset, color)| (at(offset), color))).chain(tail).collect()
}

/// A date bar of calendar periods: the range it draws, the boundaries to tick, each period's label and the value it centers on.
struct Periods {
    range: (f64, f64),
    /// The bar's stops where they are not the scale's own.
    stops: Option<Vec<(f64, String)>>,
    boundaries: Vec<f64>,
    centers: Vec<f64>,
    labels: Vec<LegendNumeral>,
}

/// A key over bucketed dates: each period in the data takes an equal slice of the bar, as the band axis gives it a band, so a
/// label stands beside the color its cells carry and no month missing from the data has one. The bar is positioned in slices
/// (`0..n`), its color held flat across the half slice before the first period and after the last. `None` where a slice is
/// shorter than a label.
fn bucketed_periods(context: &Context, scale: &ContinuousColor, (grain, starts): (TimeUnit, &[f64]), size: f64, length: f64) -> Result<Option<Periods>, Diagnostic> {
    let slices = starts.len() as f64;
    if starts.len() < 2 || length / slices < size {
        return Ok(None);
    }
    let dates: Vec<_> = starts.iter().map(|&day| civil_from_days(day as i64)).collect();
    let middle = |at: usize| (at as f64 + 0.5) / slices;
    let colored = starts.iter().enumerate().map(|(at, &day)| (middle(at), scale.fill(day)));
    let stops = std::iter::once((0.0, scale.fill(starts[0]))).chain(colored).chain(std::iter::once((1.0, scale.fill(starts[starts.len() - 1])))).collect();
    Ok(Some(Periods {
        range: (0.0, slices),
        stops: Some(stops),
        boundaries: (0..=starts.len()).map(|at| at as f64).collect(),
        centers: (0..starts.len()).map(|at| at as f64 + 0.5).collect(),
        labels: LegendNumeral::periods(context, &dates, grain)?,
    }))
}

/// An upright date bar whose ladder steps one calendar period at a time and whose every period fits its own label. The bar
/// runs from the start of the period holding its first value to the end of the one holding its last (a band axis over the
/// same months does), so a last value on a boundary still has its period to stand in; the color holds its end value over the
/// added length. `None` where the ladder skips periods or a label would crowd: those bars keep one tick per labeled value
/// ([`LegendNumeral::date_ticks`]).
fn interval_ladder(context: &Context, scale: &ContinuousColor, size: f64, length: f64) -> Result<Option<Periods>, Diagnostic> {
    let (lo, hi) = (scale.lo, scale.hi);
    if lo.is_nan() || hi.is_nan() || lo >= hi {
        return Ok(None);
    }
    if let Some((grain, starts)) = scale.periods() {
        return bucketed_periods(context, scale, (*grain, starts), size, length);
    }
    let ladder = time_ticks(context, scale, ((length / 100.0).floor() as usize * 2).max(2))?;
    let zone = &context.zone;
    let wall = |value: f64| if scale.is_aware() { bind::time_zone::wall_day(zone, value).map_err(diag::err_internal) } else { Ok(value) };
    let instant = |day: f64| if scale.is_aware() { bind::time_zone::instant_day(zone, day).map_err(diag::err_internal) } else { Ok(day) };
    let day_of = |(y, m, d): (i32, u8, u8)| days_from_civil(y, m, d) as f64;
    // An upright label takes its height of the length, and the space between two takes none.
    let measure = |text: &str| Ok(if text.trim().is_empty() { 0.0 } else { size });
    for (period, days) in [(TimeUnit::Year, 365.25), (TimeUnit::YearMonth, 30.4), (TimeUnit::YearMonthDate, 1.0)] {
        // A ladder that steps one period has about one boundary per tick; a wider extent would walk every period for nothing.
        if (hi - lo) / days > ladder.len() as f64 + 1.0 {
            continue;
        }
        let fiscal = context.fiscal_year_start;
        let first = floor_to_bucket_start(civil_from_days(wall(lo)?.floor() as i64), period, fiscal);
        let last = floor_to_bucket_start(civil_from_days(wall(hi)?.floor() as i64), period, fiscal);
        let range = (instant(day_of(first))?, instant(day_of(next_bucket(last, period)))?);
        let frame = Frame { extent: range, words: Words { case: LetterCase::None, format: None }, size: &measure };
        let Some(found) = intervals(&frame, context, period, fiscal, length, scale.is_aware())? else { continue };
        let inside: Vec<f64> = found.ticks.iter().copied().filter(|&tick| tick >= lo && tick <= hi).collect();
        let on_ladder = inside.len() == ladder.len() && inside.iter().zip(&ladder).all(|(a, b)| (a - b).abs() < 1e-6);
        if !on_ladder {
            continue;
        }
        if crowded(&frame, &found.spans, length)? {
            return Ok(None);
        }
        let dates: Vec<_> = found.spans.iter().map(|span| span.date).collect();
        let centers = found.spans.iter().map(|span| (span.lo + span.hi) / 2.0).collect();
        return Ok(Some(Periods { range, stops: None, boundaries: found.ticks, centers, labels: LegendNumeral::periods(context, &dates, period)? }));
    }
    Ok(None)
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
            boundaries: None,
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

    /// A date bar's ticks are labeled as the date axes label theirs, each on one line, the year on the first tick and on each
    /// tick that opens a year.
    #[test]
    fn a_date_bar_labels_its_ticks_as_the_date_axes_do() {
        let texts = |context: &Context, lo: f64, hi: f64, aware: bool| {
            let scale = ContinuousColor::dates(&d3rs::vega_schemes::BLUES, lo, hi, aware);
            ladder_at(context, &scale, None, None, 8).unwrap().1.iter().map(|label| label.as_ref().to_string()).collect::<Vec<_>>()
        };
        let day = |y, m, d| d3rs::calendar::days_from_civil(y, m, d) as f64;
        let utc = &Context::default();
        let over = |context: &Context, from: (i32, u8, u8), to: (i32, u8, u8), aware: bool, shift: f64| texts(context, day(from.0, from.1, from.2) + shift, day(to.0, to.1, to.2) + shift, aware);
        assert_eq!(over(utc, (2005, 4, 1), (2005, 10, 1), false, 0.0), ["Apr 2005", "May", "Jun", "Jul", "Aug", "Sep", "Oct"], "April to October in one year");
        assert_eq!(over(utc, (2024, 10, 1), (2025, 7, 1), false, 0.0), ["Oct 2024", "Nov", "Dec", "Jan 2025", "Feb", "Mar", "Apr", "May", "Jun", "Jul"], "crossing January");
        assert_eq!(over(utc, (2003, 6, 15), (2007, 6, 15), false, 0.0), ["2004", "2005", "2006", "2007"], "a mid-year start over years");
        assert_eq!(over(utc, (2005, 3, 1), (2005, 3, 12), false, 0.0)[..3], ["1 Mar'05", "2", "3"], "days within one month");
        assert_eq!(over(utc, (2005, 3, 6), (2005, 4, 10), false, 0.0), ["6 Mar'05", "13", "20", "27", "3 Apr", "10"], "weeks across a month change");
        let fiscal = &Context { fiscal_year_start: 2, ..Context::default() };
        assert_eq!(over(fiscal, (2005, 2, 1), (2008, 2, 1), false, 0.0), ["Apr FY06", "Jul", "Oct", "Jan", "Apr", "Jul", "Oct", "Jan", "Apr", "Jul", "Oct", "Jan"], "a February fiscal start: the first tick carries the fiscal year");
        assert_eq!(over(fiscal, (2005, 1, 1), (2005, 5, 1), false, 0.0), ["Jan FY05", "Feb FY06", "Mar", "Apr", "May"], "months over a February start");
        assert_eq!(over(fiscal, (2000, 1, 1), (2010, 1, 1), false, 0.0), ["FY00", "FY01", "FY02", "FY03", "FY04", "FY05", "FY06", "FY07", "FY08", "FY09", "FY10"], "years that open in January, over a February start");
        let new_york = &Context::in_zone("America/New_York");
        assert_eq!(over(new_york, (2005, 4, 1), (2005, 10, 1), true, 4.0 / 24.0), ["Apr 2005", "May", "Jun", "Jul", "Aug", "Sep", "Oct"], "a zoned scale's ticks sit on its own midnights");
    }

    /// An upright date bar that labels every period centers each label on its slice and ticks every boundary; one whose ladder
    /// skips periods keeps a tick under each labeled value.
    #[test]
    fn a_date_bar_of_periods_labels_each_between_its_ticks() {
        let context = &Context::default();
        let day = |y, m, d| d3rs::calendar::days_from_civil(y, m, d) as f64;
        let bar = |lo: f64, hi: f64| {
            let scale = ContinuousColor::dates(&d3rs::vega_schemes::BLUES, lo, hi, false);
            legend(context, &scale, None, "d", None, 200.0)
        };
        let months = bar(day(2005, 4, 1), day(2005, 10, 1));
        assert_eq!(months.labels, ["Apr 2005", "May", "Jun", "Jul", "Aug", "Sep", "Oct"], "the last month stands in the length the bar runs on to");
        assert_eq!(months.boundaries.as_ref().map(Vec::len), Some(8));
        assert_eq!(months.range, (day(2005, 4, 1), day(2005, 11, 1)));
        assert_eq!(months.values[0], (day(2005, 4, 1) + day(2005, 5, 1)) / 2.0, "the label stands mid-period");
        let new_york = &Context::in_zone("America/New_York");
        let scale = ContinuousColor::dates(&d3rs::vega_schemes::BLUES, day(2005, 4, 1) + 5.0 / 24.0, day(2005, 10, 1) + 4.0 / 24.0, true);
        let zoned = legend(new_york, &scale, None, "z", None, 200.0);
        assert_eq!(zoned.labels, months.labels, "a zoned scale's periods are its zone's months");
        assert_eq!(zoned.boundaries.as_ref().map(Vec::len), Some(8));
        let part = bar(day(2003, 6, 15), day(2007, 6, 15));
        assert_eq!(part.labels, ["2003", "2004", "2005", "2006", "2007"], "a partial period at either end is run out to its whole");
        assert_eq!(part.range, (day(2003, 1, 1), day(2008, 1, 1)));
        assert_eq!(part.values[0], (day(2003, 1, 1) + day(2004, 1, 1)) / 2.0);
        let thinned = bar(day(2000, 1, 1), day(2024, 1, 1));
        assert!(thinned.boundaries.is_none(), "a ladder that skips years keeps one tick per labeled year");
        assert_eq!(thinned.labels, ["2000", "2005", "2010", "2015", "2020"]);
        assert!(legend(context, &blues((0.0, 1_000_000.0)), None, "n", None, 200.0).boundaries.is_none(), "a number scale has no periods");
    }

    /// A key over bucketed dates gives each period in the data an equal slice, labeled beside the color its cells carry: the
    /// last period has a label, a month missing from the data has none, and a short February is no shorter than the rest.
    #[test]
    fn a_bucketed_date_bar_gives_each_period_in_the_data_a_slice_of_its_own_color() {
        let context = &Context::default();
        let day = |y, m, d| d3rs::calendar::days_from_civil(y, m, d) as f64;
        let bar = |starts: &[(i32, u8, u8)], grain| {
            let days: Vec<f64> = starts.iter().map(|&(y, m, d)| day(y, m, d)).collect();
            let scale = ContinuousColor::dates(&d3rs::vega_schemes::BLUES, days[0], days[days.len() - 1], false).bucketed(grain, days.clone());
            (legend(context, &scale, None, "b", None, 200.0), scale, days)
        };
        let colored = |(bar, scale, days): &(GradientLegend, ContinuousColor, Vec<f64>)| {
            let n = days.len() as f64;
            for (at, &start) in days.iter().enumerate() {
                let center = (at as f64 + 0.5) / n;
                let stop = bar.stops.iter().find(|stop| (stop.0 - center).abs() < 1e-9).unwrap_or_else(|| panic!("no stop at the middle of slice {at}"));
                assert_eq!(stop.1, scale.fill(start), "slice {at} carries its own cells' color");
                assert!((bar.values[at] - (at as f64 + 0.5)).abs() < 1e-9, "label {at} stands at the middle of its slice");
            }
        };
        let months = bar(&[(2005, 4, 1), (2005, 5, 1), (2005, 6, 1), (2005, 7, 1), (2005, 8, 1), (2005, 9, 1), (2005, 10, 1)], TimeUnit::YearMonth);
        assert_eq!(months.0.labels, ["Apr 2005", "May", "Jun", "Jul", "Aug", "Sep", "Oct"]);
        assert_eq!(months.0.boundaries.as_ref().map(Vec::len), Some(8));
        colored(&months);
        let gap = bar(&[(2005, 4, 1), (2005, 5, 1), (2005, 7, 1), (2005, 8, 1)], TimeUnit::YearMonth);
        assert_eq!(gap.0.labels, ["Apr 2005", "May", "Jul", "Aug"], "no label beside a color no cell has");
        colored(&gap);
        let february = bar(&[(2005, 1, 1), (2005, 2, 1), (2005, 3, 1)], TimeUnit::YearMonth);
        colored(&february);
        let years = bar(&[(2000, 1, 1), (2001, 1, 1), (2002, 1, 1), (2003, 1, 1), (2004, 1, 1), (2005, 1, 1)], TimeUnit::Year);
        assert_eq!(years.0.labels, ["2000", "2001", "2002", "2003", "2004", "2005"]);
        colored(&years);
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

    /// A column's declared format prints each labeled value as a value axis ticks it: the symbol once, on the top value, the
    /// zero bare.
    #[test]
    fn a_declared_format_prints_its_symbol_once_on_the_top_value() {
    let context = &Context::default();
        let currency = ResolvedFormat { spec: "$,.0f".into(), raw: Some("currency".into()), ..ResolvedFormat::default() };
        assert_eq!(ladder(context, &blues((0.0, 30.0)), None, Some(&currency), 200.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["0", "10", "20", "$30"]);
        assert_eq!(ladder(context, &blues((10.0, 40.0)), None, Some(&currency), 200.0).unwrap().1.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(), ["10", "20", "30", "$40"]);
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
        assert_eq!((values, labels), (vec![5.0], legend_numerals(context, &number(context), &[5.0], true).unwrap()));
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
