//! A cartesian plot's value axis: which rungs it draws at a plot size, their
//! text, where the labels sit, and the gutter their ink takes past the plot.
//! One law serves both orientations: a left or right axis rungs over the plot's
//! height, a bottom or top one over its width.
//!
//! Bind owns the domain's final bounds; the rungs of a `BySize` ladder are
//! chosen here, because they follow the axis's pixel length.

use bind::context::Context;
use bind::formats::locale::NumberLocale;
use bind::formats::ResolvedFormat;
use bind::bound::{AxisLabeling, BoundsReason, Extent, GutterEstimate, Ladder, PinReason, Rung, ValueDomain, ValueScale};
use d3rs::scale::Continuous;
use d3rs::ticks::{nice_tick_values, vega_ticks, spacing_ticks, Spacing, HORIZONTAL, VERTICAL};
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use crate::chrome::axis_ladder::column_text;
use scene::Bounds;

use crate::labels_expr::speak_tick;
use crate::chrome::axis_title::extra_title_lines;
use crate::text_ink;
use crate::geom::{EdgePad, Insets, Size};
use crate::plot::label::{
    close, drawn_labels, flush_align, log_grid_visible, parity_advance, tilted_anchor, tilted_y_anchor, vega_baseline, vega_line, vega_space,
    vega_turn, Align, Baseline,
};
use crate::plot::time_cadence::LABEL_GAP_SPACES_NUMERIC;

/// Which edge of the plot the axis labels hang from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    /// A right axis whose labels end at the widest label's far edge plus
    /// [`RIGHT_GUTTER_PAD`]: the plain `position: right`.
    Right,
    /// A right axis whose labels start `padding` past the tick: a base axis
    /// re-pinned onto the right, or one with an authored `labels.expr`.
    RightAway,
    /// A horizontal axis whose labels hang below the plot.
    Bottom,
    /// A horizontal axis whose labels stand above the plot.
    Top,
}

/// The room a right-aligned right axis leaves past its widest label
/// (`VALUE_AXIS_BREATHING_ROOM`).
pub(crate) const RIGHT_GUTTER_PAD: f64 = 4.0;

/// What an axis with no rung drawn reserves for its side gutter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyAxis {
    /// Its tick and padding.
    Reserve,
    /// Nothing.
    Zero,
}

/// The width a label counts for in the side gutter. Its ink and the parity rule
/// always read the width capped at the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelWidth {
    Clamped,
    Unclamped,
}

/// What a right axis with away-aligned labels (anchored `padding` past the tick)
/// reserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwayReach {
    /// Tick, padding and the widest label.
    Padded,
    /// Tick and the cover-ladder estimate (see [`ValueAxis::place`]).
    Estimated,
}

/// What an away right axis over a baked ladder reserves: it measures its drawn rungs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BakedAway {
    /// Tick, padding and the widest label.
    Padded,
    /// Tick, the widest label and the breathing room.
    Plain,
}

/// The gutter law a family and fit path state; the paths disagree. A
/// right axis always counts its widest label clamped at the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GutterRule {
    pub empty_axis: EmptyAxis,
    /// The left axis's gutter width.
    pub left_width: LabelWidth,
    pub away_by_size: AwayReach,
    pub away_baked: BakedAway,
}

impl GutterRule {
    /// The line family's fit: `line/layout.rs:3296-3300` reserves nothing for an
    /// empty axis, `:3015` and `:3300` clamp, `:3291` swaps in `away_gutter`
    /// (padding plus the widest label) for every away axis.
    pub const LINE_FIT: GutterRule = GutterRule {
        empty_axis: EmptyAxis::Zero,
        left_width: LabelWidth::Clamped,
        away_by_size: AwayReach::Padded,
        away_baked: BakedAway::Padded,
    };
    /// The line family's rail concat: the left axis is unclamped (`:4275`, an empty
    /// axis reserves its tick and padding); a right axis reads `y_gutter` (`:4485`),
    /// the estimate for an unbaked ladder (`:2963`), else `gutter_of` the drawn rungs.
    pub const LINE_RAIL_CONCAT: GutterRule = GutterRule {
        empty_axis: EmptyAxis::Reserve,
        left_width: LabelWidth::Unclamped,
        away_by_size: AwayReach::Estimated,
        away_baked: BakedAway::Plain,
    };
    /// The bar family's fit: `ax_off_y + val_tick_size + val_gutter` always
    /// (`bar/vertical.rs:2930-2973`), `val_gutter` clamped (`:1548-1550`), the
    /// estimate for an unbaked right axis (`:1595`), else for an away axis
    /// `base_label_pad + max_w.min(limit)` (`:1550`).
    pub const BAR_FIT: GutterRule = GutterRule {
        empty_axis: EmptyAxis::Reserve,
        left_width: LabelWidth::Clamped,
        away_by_size: AwayReach::Estimated,
        away_baked: BakedAway::Padded,
    };
    /// The bar family's rail concat: the left axis reads the unclamped `max_val_w`
    /// (`bar/vertical.rs:2624`); a right axis reads `val_gutter` (`:2388`), as in Fit.
    pub const BAR_RAIL_CONCAT: GutterRule = GutterRule {
        empty_axis: EmptyAxis::Reserve,
        left_width: LabelWidth::Unclamped,
        away_by_size: AwayReach::Estimated,
        away_baked: BakedAway::Padded,
    };
}

/// The log tick candidates: `k * step^n` for `k` in `1..int(base)` (just `1` for a fractional base)
/// over every exponent
/// from `floor(log_step(lo))` to `ceil(log_step(hi))`, `step` being the base or, below 1, its reciprocal. The exponents use
/// `ln(x) / ln(step)` as `math.log(x, step)` does, which differs from `log10` in the last ulp at exact powers.
fn log_candidates(base: f64, lo: f64, hi: f64) -> Vec<f64> {
    let step = if base < 1.0 { 1.0 / base } else { base };
    let multipliers = if base % 1.0 == 0.0 { 1..base as i32 } else { 1..2 };
    let exponent = |value: f64| value.ln() / step.ln();
    (exponent(lo).floor() as i32..=exponent(hi).ceil() as i32)
        .flat_map(|n| multipliers.clone().map(move |k| f64::from(k) * step.powf(f64::from(n))))
        .collect()
}

/// The target tick counts the cover-ladder estimate tries.
const ESTIMATE_COUNTS: [usize; 7] = [3, 4, 5, 6, 8, 10, 12];

/// The ghost axis `axis_y.mirror` draws on the plot's other edge, at the primary's rungs and
/// under its parity mask.
///
/// Pinned on a line chart and a vertical bar (`mirror: true` and a ghost `format`,
/// both on a left and a right axis, `LINE_FIT` and `BAR_FIT`), and on a histogram's count axis
/// (`mirror: true` on the left; the right axis is refused). The caller must not pass a mirror
/// for anything else, and must refuse, because layout cannot see it:
/// - a chart that is not a line, a vertical bar or a histogram (area, scatter, heatmap, a
///   horizontal bar's category axis), or a facet panel (the facet composer paints that ghost);
/// - a mirror beside an endpoint-label rail or any `*_RAIL_CONCAT` rule;
/// - an axis offset (`ax_off_y`), which is added to both edges;
/// - a [`Mirror::Relabel`] ghost with a `format` on a ruled axis (rejected upstream);
/// - a dual-axis layer pinned to a side (rejected upstream).
#[derive(Debug, Clone, Copy)]
pub enum Mirror<'a> {
    /// The primary's own labels.
    Repeat,
    /// A ghost relabeled by its own `format` and the `expr` it speaks through (`mirror: { format, expr }`).
    Relabel { format: Option<&'a ResolvedFormat>, expr: Option<&'a str> },
    /// [`Self::Relabel`] for an axis that itself stands on the mirror's edge: it wears the relabeling and the ghost on the
    /// other edge repeats the plain labels (a facet panel whose left axis is the primary: its in-cell axis is the mirror).
    Swapped { format: Option<&'a ResolvedFormat>, expr: Option<&'a str> },
}

/// A value axis's labels as resolved: the face, the number format and locale
/// that print a `BySize` rung, the least gap Vega's parity rule leaves between
/// labels (`labelSeparation`), the width a label's box is capped at, the tick
/// length and the label padding. `rule`, `estimate_extent` and `mirror` are read
/// by a left or right axis only; `title` by a bottom or top axis only.
///
/// A bottom or top axis draws its labels flat, as every
/// continuous x axis is drawn: it takes no tilt verdict, so the caller refuses an authored
/// `labels.angle`, which is ignored there.
#[derive(Clone, Copy)]
pub struct ValueLabels<'a> {
    pub font: Font<'a>,
    pub format: &'a ResolvedFormat,
    /// How the ladder drawn at render time is labeled, which bind decided with the axis's own tiers.
    pub labeling: &'a AxisLabeling,
    pub locale: &'a NumberLocale,
    pub side: Side,
    pub min_gap: f64,
    /// `axis.labels.flush` read as a threshold: an end label within this many pixels of a range
    /// end anchors on it; `None` centers every label.
    pub flush: Option<f64>,
    pub limit: f64,
    pub tick: f64,
    pub padding: f64,
    pub rule: GutterRule,
    /// The raw value extent of the axis's field (min, max of its rows): what
    /// the cover estimate is sized from, never the shared-scale union
    /// (stack totals, annotations, layers). Its max also picks the end an anchored
    /// affix dresses on a house SI axis: the first tick when it is not above 0.
    pub estimate_extent: Extent,
    /// A stacked area's own estimate, which replaces the domain's and the format's.
    pub estimate: Option<&'a GutterEstimate>,
    /// The mirror axis on the other edge, if the chart asks for one; see [`Mirror`] for what
    /// the caller must refuse before stating one.
    pub mirror: Option<Mirror<'a>>,
    pub expr: Option<LabelExpr<'a>>,
    /// `labels.font.case`, which the painted and measured text wears after any `expr` (Vega's `upper`/`lower` over `labelExpr`).
    pub case: board_model::style::font::LetterCase,
    /// A left axis authored `labels.align: right` with a mirror: the ghost copies the align, and its labels end a gutter
    /// measured over them past the plot (`mirror_axis.py`).
    pub ghost_aligned: bool,
    pub title: Option<AxisTitle<'a>>,
}

/// An authored `labels.expr` over a value axis's rungs.
#[derive(Debug, Clone, Copy)]
pub struct LabelExpr<'a> {
    pub src: &'a str,
    /// The scale the axis stands for in the expression's view: `"x"` along the bottom, `"y"` beside the plot.
    pub scale: &'static str,
    /// The authored format's d3 spec: `datum.label` is its digits alone, without the affix.
    pub spec: Option<&'a str>,
}

/// An axis title as resolved: one line of text, its face and its padding from the labels.
#[derive(Debug, Clone, Copy)]
pub struct AxisTitle<'a> {
    pub text: &'a str,
    pub font: Font<'a>,
    pub padding: f64,
    /// The text was wrapped in the card's budget, so it may overhang a narrower plot and run to more than one line.
    pub wraps: bool,
    /// A left or right axis's title stands flat above its labels (`title.angle: 0`) where it would turn beside them.
    pub flat: bool,
}

/// A rung's label as placed: its anchor in plot coordinates (the plot's top
/// left at the origin), how the text sits on it, whether the parity rule
/// keeps it, its ink, and the room reserved for it
/// ([`vega_space`]), which the gutter reads. Hidden rungs still draw their
/// tick and gridline.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRung {
    pub value: f64,
    pub text: String,
    pub x: f64,
    /// How far a centered numeral's text slides off its tick so its digits stand under it (`text_ink::numeral_shift`), held to the
    /// room the fit left; the tick, the gridline, the `x` and the boxes the fit read stay on the anchor.
    pub dx: f64,
    /// The room left before the label's digits, so an anchored prefix stands left of the column's widest (`text_ink::prefix_gaps`).
    pub gap: f64,
    pub y: f64,
    pub align: Align,
    pub baseline: Baseline,
    pub visible: bool,
    pub ink: Bounds,
    pub space: Bounds,
    /// The label's measured width before `labels.max_width` clips its box.
    pub width: f64,
}

impl PlacedRung {
    /// The baseline the label is drawn on: a middle label on the plot's bottom edge rises onto it where the axis
    /// rises its bottom label (`YEdges::baseline`).
    pub fn drawn_baseline(&self, rises: bool, plot_height: f64) -> Baseline {
        risen_baseline(self.baseline, self.y, rises, plot_height)
    }
}

/// `baseline` of a label at `y`, risen onto the plot's bottom edge where the axis rises its bottom label.
pub(crate) fn risen_baseline(baseline: Baseline, y: f64, rises: bool, plot_height: f64) -> Baseline {
    if rises && baseline == Baseline::Middle && (y - plot_height).abs() <= 0.5 { Baseline::Bottom } else { baseline }
}

/// An axis title as placed: centered on its anchor in plot coordinates, the
/// edge `baseline` names on it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTitle {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub baseline: Baseline,
    /// The quarter turn a left or right axis's title takes about its anchor, in degrees.
    pub turn: Option<f64>,
    pub ink: Bounds,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub rungs: Vec<PlacedRung>,
    pub gutter: Insets,
    pub title: Option<PlacedTitle>,
    /// The mirror axis's labels, when the chart asks for one and the primary shows any.
    pub ghost: Option<Ghost>,
    /// A bottom or top axis's mirror: its labels on the opposite edge, one per label the primary shows.
    pub mirror: Vec<PlacedRung>,
}

impl Placement {
    /// How far a title standing flat over the plot reaches above it: a top legend stands over it, never on it.
    pub fn flat_title_top(&self) -> f64 {
        self.title.as_ref().filter(|title| title.turn.is_none()).map_or(0.0, |title| -title.ink.y1)
    }
}

/// A mirror axis as placed: its labels stand `align`ed on `x` in plot coordinates, on `baseline`, which a
/// turned label's Vega-Lite anchor sets for the ghost's own edge (`ghost_anchor_at`, `histogram/layout.rs`).
#[derive(Debug, Clone, PartialEq)]
pub struct Ghost {
    pub x: f64,
    pub align: Align,
    pub baseline: Baseline,
    pub labels: Vec<GhostLabel>,
}

/// The x a mirror ghost's labels anchor at, in plot coordinates, when the primary stands on the right
/// (`val_on_right`) or the left: `offset` (tick plus label gap) off the plot's far edge. Labels above their
/// gridlines (`above`) are anchored on the gutter's outer edge, `ghost_width` (the widest ghost label) beyond it.
pub fn ghost_x(val_on_right: bool, above: bool, plot_width: f64, offset: f64, ghost_width: f64) -> f64 {
    let reach = if above { offset + ghost_width } else { offset };
    if val_on_right { -reach } else { plot_width + reach }
}

/// One ghost label: the text, the y of the primary rung it repeats, and how far it slides off the ghost's x so a left-aligned
/// ghost stands on its decimal marks (`text_ink::decimal_shifts`).
#[derive(Debug, Clone, PartialEq)]
pub struct GhostLabel {
    pub value: f64,
    pub y: f64,
    pub text: String,
    pub dx: f64,
    /// [`PlacedRung::gap`].
    pub gap: f64,
}

impl Placement {
    /// The placement of a right axis standing `off` px farther from the plot (`value_axis_dx`):
    /// every label and its boxes, and the title, move out with it. The gutter stays what the fit
    /// reserved, which the plot box and a side legend are placed by.
    pub fn stood_off(mut self, off: f64) -> Self {
        let shift = |bounds: &mut Bounds| {
            bounds.x1 += off;
            bounds.x2 += off;
        };
        for rung in &mut self.rungs {
            rung.x += off;
            shift(&mut rung.ink);
            shift(&mut rung.space);
        }
        if let Some(title) = &mut self.title {
            title.x += off;
            shift(&mut title.ink);
        }
        self
    }
}

/// A value axis over one domain: it holds the face's ascent and descent, and
/// decides rungs and placement per plot size.
#[derive(Clone)]
pub struct ValueAxis<'a> {
    domain: &'a ValueDomain,
    labels: ValueLabels<'a>,
    book: &'a FontBook,
    ascent: f64,
    descent: f64,
    /// Whether a label whose tick is on the plot's bottom edge stands on it (`YEdges::baseline`),
    /// which the overlap rule judges it by.
    rises_bottom_label: bool,
    /// Whether every label stands on its gridline (`labels.position: above_gridline`: Vega's `bottom` baseline) rather than centered on it.
    above: bool,
    /// Whether a left axis's above-gridline labels start at the gutter's outer edge, authored `labels.align: left`.
    start_outer: bool,
    /// Whether the overlap rule reads that risen label at its risen height. A plot with no endpoint rail (the line family's
    /// `Shape::Fit`) judges every label as drawn; a rail's concat places every label on the one middle baseline, the bottom one
    /// included (`line/layout.rs`: `y_mask_at`).
    parity_reads_rise: bool,
    /// Whether a bottom axis judges the parity rule by the labels' shaped advances, as a horizontal bar's does
    /// (`horizontal.rs`: `measure_shaped`); every other axis judges by the upright default weight ([`parity_advance`]).
    shaped_parity: bool,
    /// A histogram's bin edges: every label shows where each clears its neighbors by a day number's gap
    /// ([`LABEL_GAP_SPACES_NUMERIC`]), and the overlap rule thins them only where they do not.
    bin_edges: bool,
    /// The pixels a horizontal axis's range keeps off each plot edge: a line's continuous x seats its
    /// ends there rather than padding its domain, as a scatter's does.
    inset: EdgePad,
    /// `labels.visible: false`: the ticks and grid stay, no label is drawn and none reserves a gutter or a label padding.
    hidden: bool,
    /// The angle a left or right axis's labels turn to about their anchors, in degrees (0 draws them flat).
    angle: f64,
    /// A line chart's torn baseline, which pads the range on its torn side, or a ranged bar's, whose torn edge goes unlabeled.
    tear: Option<crate::plot::tear::LineTear>,
    /// The length a data-sized ladder's rungs are chosen at while the plot is still being fitted:
    /// the fit measures a ladder
    /// chosen once at the card's height and re-chooses it at the fitted plot's (`line/layout.rs`: `rungs_at`), where the drawn axis
    /// chooses it at the plot it draws.
    rung_length: Option<f64>,
}

/// Vega-Lite's default `tickCount` for a quantitative axis with no authored
/// count: `ceil(length / 40)`.
pub(crate) fn default_tick_count(length: f64) -> usize {
    (length / 40.0).ceil() as usize
}

/// The values `domain`'s ladder ticks over an axis whose domain spans `span` px (the gridlines the spacing law picks sit
/// that far apart), before Vega's `validTicks` drops those outside its
/// bounds: the ladder a ruler is decided over. `None` for a ladder of dates, or none.
#[allow(clippy::disallowed_methods, reason = "the value axis's pick among the steps bind baked")]
pub fn ladder_ticks(domain: &ValueDomain, span: f64, spacing: Spacing) -> Option<Vec<f64>> {
    let (start, stop) = direction(domain);
    let values = |rungs: &[Rung]| rungs.iter().map(|rung| rung.value).collect();
    match &domain.ladder {
        Ladder::Authored(rungs) | Ladder::Log { rungs, .. } => Some(values(rungs)),
        Ladder::Fixed(fixed) => Some(values(fixed.at_length(span, (start.min(stop), start.max(stop)), spacing).rungs())),
        Ladder::BySize { min_step, count: None } => Some(spacing_ticks(start, stop, *min_step, span, spacing)),
        Ladder::Counted(None) => Some(spacing_ticks(start, stop, None, span, spacing)),
        Ladder::BySize { min_step, count: Some(count) } => Some(vega_ticks(start, stop, *count, *min_step)),
        Ladder::Counted(Some(count)) => Some(vega_ticks(start, stop, *count, None)),
        Ladder::Dates { .. } | Ladder::None => None,
    }
}

/// Which value axis of a plot a [`AxisRecord`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisRole {
    X,
    Y,
    /// The layer axis at this place among the plot's own-scale layers.
    Layer(usize),
}

/// What a render decided of one value axis: its scale's ends, the step and rungs it ticks, and the rule behind each
/// ([`bind::plot::domain::decided`]). Nothing reads it to draw; a test holds it to the scale law.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisRecord {
    pub role: AxisRole,
    pub length: f64,
    pub low: f64,
    pub high: f64,
    /// The ladder's spacing; `None` for a log axis, or a ladder of fewer than two rungs.
    pub step: Option<f64>,
    /// The rungs placed inside the scale.
    pub rungs: Vec<f64>,
    pub decided: bind::plot::domain::Decided,
}

impl ValueAxis<'_> {
    /// How this axis picks its step: a horizontal axis (labels on the bottom or top) aims for 120 px and the step whose lines reach furthest, a vertical one for 80 px.
    fn spacing(&self) -> Spacing {
        if matches!(self.labels.side, Side::Bottom | Side::Top) { HORIZONTAL } else { VERTICAL }
    }

    /// The record of this axis laid along `length` px with `placed` rungs.
    pub fn record(&self, role: AxisRole, length: f64, placed: &Placement) -> AxisRecord {
        let domain = self.domain;
        let length = self.rung_length.unwrap_or(length);
        let step = match domain.ladder {
            Ladder::Log { .. } | Ladder::Dates { .. } => None,
            _ => ladder_ticks(domain, self.domain_span(length), self.spacing()).and_then(|ticks| ticks.windows(2).map(|pair| (pair[1] - pair[0]).abs()).reduce(f64::min)),
        };
        AxisRecord { role, length, low: domain.bounds.extent.lo(), high: domain.bounds.extent.hi(), step, rungs: placed.rungs.iter().map(|rung| rung.value).collect(), decided: bind::plot::domain::decided(domain) }
    }
}

/// The format a run of value labels beside `axis` prints in once the axis draws its ladder along `length` px
/// (`run_label_format`): a ladder that takes no ruler leaves each label its own letter, at the places they share.
pub fn run_format(run: &bind::bound::LabelRun, axis: &bind::bound::ValueAxis, length: f64, spacing: Spacing) -> Result<bind::formats::ResolvedFormat, Diagnostic> {
    let ruler = match ladder_ticks(&axis.domain, length, spacing) {
        Some(ticks) => bind::families::cartesian::ruler_exponent(&axis.format, &axis.labeling, &ticks)?,
        None => None,
    };
    match ruler {
        Some(exponent) => run.format.si_run(&run.values, exponent),
        None => run.format.suffixed_run(&run.values),
    }
}

/// The domain's ends in scale order: a reversed authored domain starts at its high end.
pub(crate) fn direction(domain: &ValueDomain) -> (f64, f64) {
    let bounds = domain.bounds.extent;
    match domain.authored {
        Some(authored) if authored.reversed => (bounds.hi(), bounds.lo()),
        _ => (bounds.lo(), bounds.hi()),
    }
}

/// How far along the axis `value` sits, 0 at the domain's start and 1 at its end, on d3's scale of the
/// domain's type (`scaleLinear`, `scaleLog`, `scalePow`, `scaleSqrt`, `scaleSymlog`): the one law every
/// mark and rung of a value axis is positioned by. d3's scale puts a flat domain at the middle of the range.
pub(crate) fn fraction(domain: &ValueDomain, value: f64) -> f64 {
    unit_scale(domain).scale(value)
}

/// Where `value` lands between `from` (the domain's start) and `to` (its end), as d3-interpolate's number
/// interpolator `a * (1 - t) + b * t`, exact at both ends: the one value-to-pixel mapping. A y axis runs
/// `pixel(domain, value, height, 0.0)`, the domain's start at the bottom.
pub(crate) fn pixel(domain: &ValueDomain, value: f64, from: f64, to: f64) -> f64 {
    let t = fraction(domain, value);
    from * (1.0 - t) + to * t
}

/// The domain's d3 scale onto `[0, 1]`, whose `transformed` is the space a pixel gap spans evenly.
pub(crate) fn unit_scale(domain: &ValueDomain) -> Continuous {
    let (start, stop) = direction(domain);
    Continuous::new(domain.scale.transform(), [start, stop], [0.0, 1.0])
}

impl<'a> ValueAxis<'a> {
    pub fn new(
        domain: &'a ValueDomain,
        labels: ValueLabels<'a>,
        book: &'a FontBook,
    ) -> Result<Self, Diagnostic> {
        let run = book.run("0", &labels.font).map_err(diag::err_internal)?;
        Ok(Self {
            domain,
            labels,
            book,
            ascent: run.ascent,
            descent: run.descent,
            rises_bottom_label: false,
            hidden: false,
            above: false,
            start_outer: false,
            parity_reads_rise: true,
            shaped_parity: false,
            bin_edges: false,
            inset: EdgePad::default(),
            angle: 0.0,
            tear: None,
            rung_length: None,
        })
    }

    /// The axis whose range gives way to a line chart's torn baseline.
    pub fn torn(self, tear: Option<crate::plot::tear::LineTear>) -> Self {
        Self { tear, ..self }
    }

    /// The axis whose range keeps `inset` px off each plot edge.
    pub fn inset(self, inset: EdgePad) -> Self {
        Self { inset, ..self }
    }

    /// The axis whose left or right labels turn `angle` degrees about their anchors, as Vega-Lite anchors a
    /// label of that angle (a histogram's count axis). The gutter reaches the widest turned ink.
    pub fn tilted(self, angle: f64) -> Self {
        Self { angle, ..self }
    }

    /// The axis whose labels are hidden (`scatter/layout.rs`: `y_labels_hidden`): every width and the padding are 0, the gutter is the tick alone.
    pub fn labels_hidden(self, hidden: bool) -> Self {
        Self { hidden, ..self }
    }

    /// The axis whose labels stand on their gridlines, the baseline `bottom` lifts clear of the rule.
    pub fn labels_above(self, above: bool, start_outer: bool) -> Self {
        Self { above, start_outer: above && start_outer, ..self }
    }

    /// The axis whose bottom-edge label stands on the edge (`rises`) rather than centered on its tick.
    pub fn rising_bottom_label(self, rises: bool, parity_reads_rise: bool) -> Self {
        Self { rises_bottom_label: rises, parity_reads_rise, ..self }
    }

    /// The axis whose bottom-edge parity rule reads each label's shaped advance (a horizontal bar's value axis).
    pub fn shaped_parity(self, shaped: bool) -> Self {
        Self { shaped_parity: shaped, ..self }
    }

    /// The axis over a histogram's bin edges.
    pub fn bin_edges(self, bin_edges: bool) -> Self {
        Self { bin_edges, ..self }
    }

    /// The texts of the fixed ladder's rungs inside the domain's `gutter` bounds, which size the gutter in place of
    /// the drawn rungs; `None` where the domain states none.
    fn gutter_rungs(&self, context: &Context) -> Result<Option<Vec<String>>, Diagnostic> {
        let Some(gutter) = &self.domain.gutter else { return Ok(None) };
        let (lo, hi) = (gutter.bounds.lo(), gutter.bounds.hi());
        let slack = (hi - lo) * 1e-9;
        let rungs = match (&gutter.rungs, &self.domain.ladder) {
            (Some(rungs), _) => rungs.as_slice(),
            (None, Ladder::Fixed(fixed)) => fixed.rungs(),
            (None, _) => return Err(diag::err_internal("a gutter's own bounds read a fixed ladder")),
        };
        rungs.iter().filter(|r| lo - slack <= r.value && r.value <= hi + slack).map(|r| self.cased(&self.spelled(context, r)?)).collect::<Result<_, _>>().map(Some)
    }

    /// A rung's text in its column ([`column_text`]), measured in the labels' face.
    fn spelled(&self, context: &Context, rung: &Rung) -> Result<String, Diagnostic> {
        column_text(context, &rung.text, rung.pad.as_ref(), (self.labels.font.family, self.labels.font.features), self.book)
    }

    /// The rungs of a stack's fixed ladder that lie past its flush-pinned top or its tallest total, which are not drawn. An authored
    /// `labels.expr` speaks the whole ladder, as `bar/axes.rs::format_tick_labels` measures it.
    fn rungs_beyond(&self, context: &Context) -> Result<Vec<(f64, String)>, Diagnostic> {
        let bounds = self.domain.bounds.extent;
        let (lo, hi) = (bounds.lo(), bounds.hi());
        let slack = (hi - lo) * 1e-9;
        let undrawn: Vec<(f64, String)> = match &self.domain.ladder {
            Ladder::Fixed(fixed) => fixed.undrawn().iter().map(|r| Ok((r.value, self.cased(&self.spelled(context, r)?)?))).collect::<Result<_, Diagnostic>>()?,
            _ => Vec::new(),
        };
        let flush = self.domain.max.as_ref().is_some_and(|pin| pin.reason == PinReason::FlushTop);
        // An area pile's domain stops at its tallest total, its baked ladder reaching a rung past
        // it. A bar stack is gauged the same: its gutter is sized over the baked ladder before
        // `stacked_domain_max` drops a rung (`bar/vertical.rs`, `drawn_gutter_labels`). A left axis
        // is the exception: its labels are sized by Vega's own ink of the rungs drawn, never the
        // baked ladder (`bar/vertical.rs`, `gutter_of`: only a right axis measures
        // `drawn_gutter_labels`). An authored ladder is baked whole as the axis's `tick_values`,
        // which the gutter measures, rungs outside the domain included, once one rung draws; an
        // axis with none reserves the empty axis's.
        let ladder = match &self.domain.ladder {
            Ladder::Fixed(fixed) if (flush || self.domain.bounds.reason == BoundsReason::Stacked) && self.labels.side != Side::Left => fixed.baked(),
            Ladder::Authored(rungs) if rungs.iter().any(|r| lo - slack <= r.value && r.value <= hi + slack) => rungs.as_slice(),
            _ if !undrawn.is_empty() => &[],
            _ => return Ok(Vec::new()),
        };
        let ladder: Vec<(f64, String)> = ladder.iter().map(|r| Ok((r.value, self.spelled(context, r)?))).collect::<Result<_, Diagnostic>>()?;
        let spoken = self.speak(context, ladder)?;
        let mut beyond: Vec<(f64, String)> = spoken.into_iter().filter(|(value, _)| *value < lo - slack || *value > hi + slack).collect();
        beyond.extend(undrawn);
        Ok(beyond)
    }

    /// The texts of `rungs` under the authored `labels.expr`, each at its index among them
    ///; as they are with none.
    fn speak(&self, context: &Context, rungs: Vec<(f64, String)>) -> Result<Vec<(f64, String)>, Diagnostic> {
        let count = rungs.len();
        rungs
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                let spoken = match self.labels.expr {
                    Some(LabelExpr { src, scale, spec }) => speak_tick(context, scale, src, spec, value, label, index, count).map_err(Diagnostic::refused)?,
                    None => label,
                };
                Ok((value, self.cased(&spoken)?))
            })
            .collect()
    }

    /// `text` under the axis's `labels.font.case`.
    fn cased(&self, text: &str) -> Result<String, Diagnostic> {
        crate::chrome::axis_labels::label_case(Some(self.labels.case.as_str()), text).map_err(diag::err_internal)
    }

    /// The axis whose right-edge labels start past the padding as Vega's default places them (`away`)
    /// rather than ending at the gutter's far edge.
    pub fn right_labels_away(self, away: bool) -> Self {
        match self.labels.side {
            Side::Right if away => Self { labels: ValueLabels { side: Side::RightAway, ..self.labels }, ..self },
            _ => self,
        }
    }

    /// The rungs drawn on an axis `length` px long, in domain order, each with
    /// its text. Authored and fixed ladders carry theirs; a `BySize` ladder takes
    /// d3's ticks at Vega's count (`ceil(length / 40)`, capped by the ladder's
    /// `min_step`) over the domain's bounds, and prints each through the format.
    /// Whether the ladder is chosen by the plot's size, so that fitting the plot can move it.
    pub fn sized_by_plot(&self) -> bool {
        matches!(self.domain.ladder, Ladder::BySize { .. })
    }

    /// This axis with its rungs chosen as for a plot of `length`, wherever it is placed.
    pub fn pinned_at(&self, length: f64) -> Self {
        Self { rung_length: Some(length), ..self.clone() }
    }

    /// The authored rungs a layer-niced axis keeps (`BoundsReason::LayerNiced`).
    fn layer_kept(&self) -> Option<&[Rung]> {
        match (&self.domain.ladder, self.domain.bounds.reason) {
            (Ladder::Authored(rungs), BoundsReason::LayerNiced) => Some(rungs),
            _ => None,
        }
    }

    /// The rungs the fit measures: [`Self::rungs`], and under a layer-niced authored ladder the
    /// rungs below the zero floor
    /// too, which Vega never draws but which take part in label parity and add their ink to the fit (`bar/vertical.rs`, `label_ink`
    /// over `tick_values`). Their labels speak through `labels.expr` among the whole ladder, as `format_tick_labels` speaks it.
    fn fitted_rungs(&self, context: &Context, length: f64) -> Result<Vec<(f64, String)>, Diagnostic> {
        let Some(kept) = self.layer_kept() else { return self.rungs(context, length) };
        let bounds = self.domain.bounds.extent;
        let slack = (bounds.hi() - bounds.lo()) * 1e-9;
        let spelled = kept.iter().filter(|rung| rung.value <= bounds.hi() + slack).map(|rung| Ok((rung.value, self.spelled(context, rung)?))).collect::<Result<Vec<_>, Diagnostic>>()?;
        self.speak(context, spelled)
    }

    /// The px the domain spans along an axis `length` px long: a torn line's range keeps its paper off the torn side, and an
    /// inset range keeps its pads off both.
    fn domain_span(&self, length: f64) -> f64 {
        self.inset.span(crate::plot::tear::span(self.tear.as_ref(), length))
    }

    /// Rungs outside the bounds are not drawn (Vega's `validTicks`). An authored `labels.expr` then
    /// speaks each rung's text.
    pub fn rungs(&self, context: &Context, length: f64) -> Result<Vec<(f64, String)>, Diagnostic> {
        let length = self.rung_length.unwrap_or(length);
        let bounds = self.domain.bounds.extent;
        let (lo, hi) = (bounds.lo(), bounds.hi());
        if self.layer_kept().is_some() {
            let slack = (hi - lo) * 1e-9;
            return Ok(self.fitted_rungs(context, length)?.into_iter().filter(|(value, _)| lo - slack <= *value).collect());
        }
        let slack = (hi - lo) * 1e-9;
        let inside = |rungs: &[Rung]| -> Result<Vec<(f64, String)>, Diagnostic> {
            rungs.iter().filter(|r| lo - slack <= r.value && r.value <= hi + slack).map(|r| Ok((r.value, self.spelled(context, r)?))).collect()
        };
        let ValueLabels { format, locale, labeling, .. } = self.labels;
        let span = self.domain_span(length);
        let ticks = || ladder_ticks(self.domain, span, self.spacing()).expect("a numeric ladder ticks");
        let rungs = match &self.domain.ladder {
            Ladder::Authored(rungs) => inside(rungs),
            Ladder::Fixed(fixed) => inside(fixed.at_length(span, (lo, hi), self.spacing()).rungs()),
            Ladder::Log { rungs, cadence } => inside(rungs).map(|rungs| match self.domain.scale {
                ValueScale::Log { base } if *cadence => {
                    let values: Vec<f64> = rungs.iter().map(|rung| rung.0).collect();
                    let per_power = self.inset.span(length) / (hi / lo).log(base);
                    rungs.into_iter().zip(log_grid_visible(base, &values, per_power)).filter_map(|(rung, drawn)| drawn.then_some(rung)).collect()
                }
                _ => rungs,
            }),
            Ladder::BySize { .. } => inside(&format.label_unbaked(context, locale, ticks(), labeling)?),
            Ladder::Counted(_) => inside(&format.counted_rungs(locale, ticks(), labeling)?),
            Ladder::Dates { count } => crate::time_ladder::zone_instants(context, lo, hi, count.unwrap_or_else(|| default_tick_count(length)), None)
                .map_err(diag::err_internal)?
                .into_iter()
                .map(|tick| Ok((tick, crate::time_labels::date_tick_label(context, tick.floor() as i64).map_err(diag::err_internal)?)))
                .collect::<Result<Vec<_>, Diagnostic>>(),
            Ladder::None => Err(diag::err_internal(
                "a value axis with no data-chosen ladder (log, independent panels) is not laid out here",
            )),
        }?;
        self.speak(context, rungs)
    }

    /// The widest label that could plausibly be drawn on an unbaked axis, plus the
    /// breathing room (`common::estimated_tick_label_gutter`): the zero-extended
    /// extent (the authored domain's when set), its ends and `nice_tick_values`
    /// at every estimate count, painted through the format and capped at `limit`.
    #[allow(clippy::disallowed_methods, reason = "candidate widths for the gutter estimate, never drawn")]
    fn estimated_gutter(&self) -> Result<f64, Diagnostic> {
        let (lo, hi) = match (self.labels.estimate, self.domain.authored) {
            (Some(estimate), _) => (estimate.rows.lo(), estimate.rows.hi()),
            (None, Some(authored)) => (authored.extent.lo(), authored.extent.hi()),
            (None, None) => (
                self.labels.estimate_extent.lo(),
                self.labels.estimate_extent.hi(),
            ),
        };
        let log_base = self.labels.estimate.and_then(|estimate| estimate.log_base);
        let (lo, hi) = if log_base.is_some() { (lo, hi) } else { (lo.min(0.0), hi.max(0.0)) };
        let mut candidates = vec![lo, hi];
        for count in ESTIMATE_COUNTS {
            candidates.extend(nice_tick_values(lo, hi, count, None));
        }
        // The picker never steps finer than an axis's `min_step`, so a rung between its units is never drawn.
        if let Ladder::BySize { min_step: Some(unit), .. } = self.domain.ladder {
            candidates.retain(|value| ((value / unit).round() * unit - value).abs() <= unit * 1e-9);
        }
        if let Some(base) = log_base {
            candidates.retain(|value| *value > 0.0);
            candidates.extend(log_candidates(base, lo, hi));
        }
        let mut widest = 0.0_f64;
        for value in candidates {
            let text = self.paint(value)?;
            // The cover estimate is measured at the default instance of the painted face (`estimated_tick_label_gutter`).
            let font = self.labels.font;
            let painted = Font { family: font.family, size: font.size, weight: None, italic: false, features: &[] };
            let advance = self.book.run(&text, &painted).map(|run| run.advance).map_err(diag::err_internal)?;
            widest = widest.max(advance);
        }
        Ok(widest.min(self.labels.limit) + RIGHT_GUTTER_PAD)
    }

    /// A gutter estimate candidate's text, printed by the one unbaked-rung law.
    fn paint(&self, value: f64) -> Result<String, Diagnostic> {
        let ValueLabels { format, locale, estimate, .. } = self.labels;
        let format = estimate.and_then(|estimate| estimate.format.as_ref()).unwrap_or(format);
        format.paint_unbaked_rung(locale, value, None)
    }

    /// The texts of a mirror's own `format` over the rungs, where it has one.
    fn spell_relabel(&self, context: &Context, own: Option<&ResolvedFormat>, texts: &[(f64, String, f64, f64)]) -> Result<Option<Vec<String>>, Diagnostic> {
        let rungs: Vec<f64> = texts.iter().map(|(value, ..)| *value).collect();
        own.map(|format| bind::families::cartesian::relabel_text(context, self.domain, self.labels.labeling, format, &rungs, &rungs)).transpose()
    }

    /// Rung `index`'s label under a mirror's relabeling: its own `format`'s text (`spelled`), then the `expr` it speaks through, which reads the label at the tick's place among all the rungs.
    fn relabeled(&self, context: &Context, index: usize, (expr, spelled): (Option<&str>, Option<&[String]>), texts: &[(f64, String, f64, f64)]) -> Result<String, Diagnostic> {
        let (value, text, ..) = &texts[index];
        let base = spelled.map_or(text, |spelled| &spelled[index]).clone();
        let spoken = match expr {
            None => base,
            Some(src) => crate::labels_expr::speak_value(context, "y", src, *value, &base, index, texts.len(), &crate::labels_expr::env()).map_err(Diagnostic::refused)?,
        };
        self.cased(&spoken)
    }

    /// The ghost's labels, each slid onto the column's decimal marks were it left-aligned, the widest of them capped at the
    /// limit, and the widest reach of a left-aligned one, slide included; `None` when none is shown: the ghost reuses the
    /// primary's parity mask, so a label the primary hides reserves nothing.
    fn ghost_labels(
        &self, context: &Context,
        mirror: Mirror<'a>,
        texts: &[(f64, String, f64, f64)],
        shown: &[bool],
    ) -> Result<Option<(Vec<GhostLabel>, f64, f64)>, Diagnostic> {
        let ValueLabels { font, limit, .. } = self.labels;
        let (own, expr) = match mirror {
            Mirror::Repeat | Mirror::Swapped { .. } => (None, None),
            Mirror::Relabel { format, expr } => (format, expr),
        };
        let spelled = self.spell_relabel(context, own, texts)?;
        let mut labels = Vec::new();
        let mut widths = Vec::new();
        for (index, ((value, _, advance, y), _)) in texts.iter().zip(shown).enumerate().filter(|(_, (_, &shown))| shown) {
            let text = self.relabeled(context, index, (expr, spelled.as_deref()), texts)?;
            widths.push(if own.is_none() && expr.is_none() { *advance } else { self.book.run(&text, &font).map_err(diag::err_internal)?.advance });
            labels.push(GhostLabel { value: *value, y: *y, text, dx: 0.0, gap: 0.0 });
        }
        let painted: Vec<&str> = labels.iter().map(|label| label.text.as_str()).collect();
        let gaps = self.prefix_gaps(&painted, font)?;
        let shifts = self.decimal_shifts(&painted, &gaps)?;
        let (mut widest, mut reach) = (0.0_f64, 0.0_f64);
        for (((label, width), shift), gap) in labels.iter_mut().zip(widths).zip(shifts).zip(gaps) {
            label.dx = shift;
            label.gap = gap;
            let width = width + gap;
            widest = widest.max(width.min(limit));
            reach = reach.max((shift + width).min(limit));
        }
        Ok((!labels.is_empty()).then_some((labels, widest, reach)))
    }

    /// [`text_ink::decimal_shifts`] of a column of these labels, in their face and the board's number locale.
    fn decimal_shifts(&self, texts: &[&str], gaps: &[f64]) -> Result<Vec<f64>, Diagnostic> {
        let font = self.labels.font;
        text_ink::decimal_shifts(texts, gaps, &self.labels.locale.locale, |part| Ok(self.book.run(part, &font)?.advance)).map_err(diag::err_internal)
    }

    /// [`text_ink::prefix_gaps`] of a column of these labels in `font`. A turned label, a date and text an authored `expr`
    /// printed form no number column.
    fn prefix_gaps(&self, texts: &[&str], font: Font) -> Result<Vec<f64>, Diagnostic> {
        if self.hidden || self.angle != 0.0 || self.labels.expr.is_some() || matches!(self.domain.ladder, Ladder::Dates { .. }) {
            return Ok(vec![0.0; texts.len()]);
        }
        text_ink::prefix_gaps(texts, |part| Ok(self.book.run(part, &font)?.advance)).map_err(diag::err_internal)
    }

    /// The labels on a plot of `plot` px, centered on their rung. A label's box
    /// is its advance (capped at `limit`) wide; which labels show is Vega's parity
    /// rule over boxes the font size tall, and where they are inked a box is the
    /// face's ascent plus descent tall (quirk class Q2d). The side gutter is the
    /// widest box of all, shown or not, and the anchor's distance from the plot;
    /// the top and bottom gutters are the shown labels' overhang. An axis that
    /// draws no rung reserves what its [`GutterRule`] says. A right axis over a
    /// `BySize` ladder sizes its gutter by [`Self::estimated_gutter`], the
    /// rungs Vega will draw not being known: always for `Right`, and for
    /// `RightAway` when the rule says `Estimated`.
    pub fn place(&self, context: &Context, plot: Size) -> Result<Placement, Diagnostic> {
        self.place_over(context, plot, true)
    }

    /// [`Self::place`] with the gutter measured over the drawn rungs alone, which is the ink Vega measures: a concat's pane takes
    /// its axis's extent from what is drawn, where [`Self::place`] also reserves the rungs of a stack's baked ladder past its top.
    pub fn place_drawn(&self, context: &Context, plot: Size) -> Result<Placement, Diagnostic> {
        self.place_over(context, plot, false)
    }

    fn place_over(&self, context: &Context, plot: Size, baked: bool) -> Result<Placement, Diagnostic> {
        if matches!(self.labels.side, Side::Bottom | Side::Top) {
            return self.place_across(context, plot);
        }
        let ValueLabels {
            font,
            side,
            tick,
            padding,
            limit,
            rule,
            ..
        } = self.labels;
        let hidden = self.hidden;
        let padding = if hidden { 0.0 } else { padding };
        let mirror = self.labels.mirror;
        let mut texts = Vec::new();
        let (lo, hi) = (self.domain.bounds.extent.lo(), self.domain.bounds.extent.hi());
        let mut drawn_at = Vec::new();
        for (value, text) in self.fitted_rungs(context, plot.height)? {
            drawn_at.push(lo - (hi - lo) * 1e-9 <= value);
            let advance = if hidden { 0.0 } else { self.book.run(&text, &font).map_err(diag::err_internal)?.advance };
            texts.push((
                value,
                text,
                advance,
                crate::plot::tear::down(self.tear.as_ref(), self.domain, value, plot.height),
            ));
        }
        // An axis on the mirror's edge wears the relabeling itself; the ghost on the other edge repeats the plain labels.
        let plain = match mirror {
            Some(Mirror::Swapped { format: own, expr }) => {
                let plain = texts.clone();
                let spelled = self.spell_relabel(context, own, &texts)?;
                for (index, label) in texts.iter_mut().enumerate() {
                    let text = self.relabeled(context, index, (expr, spelled.as_deref()), &plain)?;
                    label.2 = self.book.run(&text, &font).map_err(diag::err_internal)?.advance;
                    label.1 = text;
                }
                Some(plain)
            }
            _ => None,
        };
        let gaps = self.prefix_gaps(&texts.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), font)?;
        texts.iter_mut().zip(&gaps).for_each(|(label, gap)| label.2 += gap);
        // A stack's gutter is sized over its resolved ladder, before the flush-pinned top drops the
        // rungs past it, so those rungs still reserve their width.
        let mut measured: Vec<f64> = texts.iter().filter(|_| !self.hidden).map(|t| t.2).collect();
        let beyond = if baked && !self.hidden { self.rungs_beyond(context)? } else { Vec::new() };
        for (_, text) in &beyond {
            measured.push(self.book.run(text, &font).map_err(diag::err_internal)?.advance);
        }
        // A right axis's labels end at the gutter baked as their `labelPadding`: the drawn
        // ladder's widest label shaped at the default instance of the painted face (`measured_off`,
        // `scatter/layout.rs`; `gutter_of`, `bar/vertical.rs` and `line/layout.rs`).
        let painted = Font { family: font.family, size: font.size, weight: None, italic: false, features: &[] };
        // A layer's re-nice comes after that measure: a domain that states its gutter bounds sizes it over those rungs.
        let gutter_rungs = if self.hidden { None } else { self.gutter_rungs(context)? };
        let sized: Vec<&str> = match &gutter_rungs {
            Some(rungs) => rungs.iter().map(String::as_str).collect(),
            None => texts.iter().filter(|_| !self.hidden).map(|t| t.1.as_str()).collect(),
        };
        // In the labels' own face: the measuring instance below has no tabular figures, whose widths would pad a column that paints none.
        let sized_gaps = self.prefix_gaps(&sized, font)?;
        let baked_gutter = sized
            .into_iter()
            .zip(sized_gaps)
            .chain(beyond.iter().map(|(_, text)| (text.as_str(), 0.0)))
            .filter(|_| !hidden)
            .map(|(text, gap)| self.book.run(text, &painted).map(|run| run.advance + gap).map_err(diag::err_internal))
            .try_fold(0.0_f64, |widest, width| Ok::<_, Diagnostic>(widest.max(width?)))?
            .min(limit);
        let by_size = matches!(self.domain.ladder, Ladder::BySize { .. } | Ladder::Counted(_)) || self.labels.estimate.is_some_and(|estimate| estimate.unbaked || estimate.log_base.is_some());
        // A turned label anchors where Vega-Lite's default puts a label of its angle, and the gutter reaches
        // the widest turned ink (`histogram/layout.rs`, `y_ink_gutter`), which only the gutter laws that
        // count the clamped widest label can take its place.
        let tilt = (self.angle != 0.0).then(|| tilted_y_anchor(self.angle.rem_euclid(360.0), side == Side::Left));
        if tilt.is_some() && (side == Side::Right || by_size || rule.left_width != LabelWidth::Clamped || rule.away_baked != BakedAway::Padded) {
            return Err(diag::err_internal("the gutter law of a tilted value axis label counts its widest label clamped"));
        }
        let clamped = measured.iter().map(|width| width.min(limit)).fold(0.0, f64::max);
        let unclamped = measured.iter().copied().fold(0.0, f64::max);
        let spanning = |align: Align, anchor: f64, width: f64| match align {
            Align::Left => (anchor, anchor + width),
            Align::Right => (anchor - width, anchor),
            Align::Center => (anchor - width / 2.0, anchor + width / 2.0),
        };
        let clamped = match tilt {
            Some((align, baseline)) => measured
                .iter()
                .map(|width| {
                    let turned = vega_space(spanning(align, 0.0, width.min(limit)), (0.0, 0.0), baseline, font.size, 1, self.angle);
                    if side == Side::RightAway { turned.x2 } else { -turned.x1 }
                })
                .fold(0.0, f64::max),
            None => clamped,
        };
        let measured = self.labels.estimate.is_some_and(|estimate| estimate.measured);
        let estimated = (by_size || measured)
            && !self.hidden
            && match side {
                Side::Left | Side::Bottom | Side::Top => false,
                Side::Right => true,
                Side::RightAway => rule.away_by_size == AwayReach::Estimated,
            };
        let estimate = if estimated {
            self.estimated_gutter()?
        } else {
            0.0
        };
        // An aligned ghost ends the gutter measured over its labels past its tick (`mirror_axis.py` re-measures its `labelPadding`).
        let aligned_gutter = if self.labels.ghost_aligned && side == Side::Left && mirror.is_some() {
            Some(if by_size { self.estimated_gutter()? } else { baked_gutter + RIGHT_GUTTER_PAD })
        } else {
            None
        };
        // A padded prefix stands out past every number, where a right axis's gutter, measured in the default face, has no room
        // for it: the gutter grows by the prefix, in the labels' own face, as the gap it stands behind is.
        let overhang = match texts.iter().zip(&gaps).find(|(_, gap)| **gap > 0.0) {
            Some(((_, text, ..), _)) if !hidden => {
                let prefix = text_ink::number_start(text).map_or("", |at| &text[..at]);
                self.book.run(prefix, &font).map_err(diag::err_internal)?.advance
            }
            _ => 0.0,
        };
        let (distance, left_of_anchor, reach) = match side {
            Side::Left => {
                let widest = match rule.left_width {
                    LabelWidth::Clamped => clamped,
                    LabelWidth::Unclamped => unclamped,
                };
                match (self.start_outer, measured) {
                    (true, true) => {
                        let gutter = self.estimated_gutter()?;
                        (-(tick + gutter), false, tick + gutter)
                    }
                    (true, false) => (-(tick + padding + widest), false, tick + padding + widest),
                    (false, _) => (-(tick + padding), true, tick + padding + widest),
                }
            }
            Side::Right => {
                let reach = tick
                    + if hidden {
                        0.0
                    } else if by_size || measured {
                        estimate
                    } else if self.domain.bounds.reason == bind::bound::BoundsReason::Unfed {
                        // An axis over no value paints no label for the gutter pad to clear.
                        baked_gutter
                    } else {
                        baked_gutter + RIGHT_GUTTER_PAD
                    }
                    + overhang;
                (plot.width + reach, true, reach)
            }
            Side::Bottom | Side::Top => unreachable!("a horizontal axis is placed across"),
            Side::RightAway => {
                let away = if hidden {
                    0.0
                } else if by_size {
                    match rule.away_by_size {
                        AwayReach::Padded => padding + clamped,
                        AwayReach::Estimated => estimate,
                    }
                } else {
                    match rule.away_baked {
                        BakedAway::Padded => padding + clamped,
                        BakedAway::Plain => clamped + RIGHT_GUTTER_PAD,
                    }
                };
                // Labels above their gridlines end at the gutter's outer edge.
                match self.above {
                    true => (plot.width + tick + away, true, tick + away),
                    false => (plot.width + tick + padding, false, tick + away),
                }
            }
        };
        // Labels that start at their anchor stand on their decimal marks, and reach the farther by the widest slide.
        let starts = tilt.is_none() && !hidden && !left_of_anchor;
        let shifts = if starts { self.decimal_shifts(&texts.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), &gaps)? } else { vec![0.0; texts.len()] };
        let slid = texts.iter().zip(&shifts).map(|(t, shift)| t.2 + shift).fold(0.0_f64, f64::max) - texts.iter().map(|t| t.2).fold(0.0_f64, f64::max);
        let (distance, reach) = if side == Side::Left { (distance - slid, reach + slid) } else { (distance, reach + slid) };
        let reach = if texts.is_empty() && rule.empty_axis == EmptyAxis::Zero {
            0.0
        } else {
            reach
        };
        let boxed = |y: f64, width: f64, height: f64| side_box(distance, left_of_anchor, y, width, height);
        // A Vega box's offset from its anchor is the same for every label, so
        // it cancels in the gaps the parity rule reads.
        // A risen label's box stands as far above its tick as its baseline moves.
        let rise = vega_baseline(0.0, Baseline::Bottom, font.size) - vega_baseline(0.0, Baseline::Middle, font.size);
        let vega: Vec<Bounds> = texts
            .iter()
            .map(|&(_, _, w, y)| {
                let risen = self.above || (self.rises_bottom_label && self.parity_reads_rise && (y - plot.height).abs() <= 0.5);
                boxed(if risen { y + rise } else { y }, w.min(limit), font.size)
            })
            .collect();
        let mut shown = drawn_labels(self.domain, &texts.iter().map(|t| t.0).collect::<Vec<_>>(), &texts.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), &vega, self.labels.min_gap);
        if hidden {
            shown.iter_mut().for_each(|drawn| *drawn = false);
        }
        // A tear is no floor: under an authored domain its edge's value goes unlabeled.
        if let Some(edge) = self.tear.and_then(|tear| tear.unlabeled()) {
            for (shown, text) in shown.iter_mut().zip(&texts) {
                *shown &= text.0 != edge;
            }
        }
        let ghost_shown: Vec<bool> = shown.iter().zip(&drawn_at).map(|(shown, drawn)| *shown && *drawn).collect();
        let ghost = match mirror {
            None => None,
            Some(Mirror::Swapped { .. }) => self.ghost_labels(context, Mirror::Repeat, plain.as_deref().unwrap_or(&texts), &ghost_shown)?,
            Some(mirror) => self.ghost_labels(context, mirror, &texts, &ghost_shown)?,
        };
        // A ghost whose labels start at its x stands on their decimal marks; one that ends its labels there does not slide.
        let aligned_reach = aligned_gutter.filter(|_| ghost.is_some()).map(|gutter| tick + gutter);
        let ghost_starts = tilt.is_none()
            && match (side, self.above) {
                (Side::Left, true) | (Side::Right, false) => false,
                (Side::Left, false) => aligned_reach.is_none(),
                (Side::Right | Side::RightAway, true) => true,
                _ => false,
            };
        let ghost = ghost.map(|(mut labels, widest, reach)| match ghost_starts {
            true => (labels, reach),
            false => {
                labels.iter_mut().for_each(|label| label.dx = 0.0);
                (labels, widest)
            }
        });
        let ghost_width = ghost.as_ref().map(|(_, width)| *width);
        let height = self.ascent + self.descent;
        let mut rungs: Vec<PlacedRung> = texts
            .into_iter()
            .zip(shown)
            .zip(shifts)
            .zip(gaps)
            .map(|((((value, text, width, y), visible), dx), gap)| {
                let (align, baseline) = tilt.unwrap_or((if left_of_anchor { Align::Right } else { Align::Left }, if self.above { Baseline::Bottom } else { Baseline::Middle }));
                let ink = match tilt {
                    None => boxed(if self.above { y + rise } else { y }, width.min(limit), height),
                    Some(_) => {
                        let (x1, x2) = spanning(align, distance, width.min(limit));
                        vega_turn(Bounds { x1, y1: y - height / 2.0, x2, y2: y + height / 2.0 }, self.angle, (distance, y))
                    }
                };
                let across = match tilt {
                    None => (ink.x1, ink.x2),
                    Some(_) => spanning(align, distance, width.min(limit)),
                };
                PlacedRung { dx, gap,
                    value,
                    text,
                    x: distance,
                    y,
                    align,
                    baseline,
                    visible,
                    ink,
                    space: vega_space(across, (distance, y), baseline, font.size, 1, self.angle),
                    width,
                }
            })
            .collect();
        let (mut top, mut bottom) = (0.0_f64, 0.0_f64);
        for rung in rungs.iter().filter(|r| r.visible) {
            // The fit unions the ink of the label as drawn: the bottom one stands on its tick where the axis rises it.
            let space = match rung.drawn_baseline(self.rises_bottom_label, plot.height) {
                baseline if baseline != rung.baseline => vega_space((rung.ink.x1, rung.ink.x2), (rung.x, rung.y), baseline, font.size, 1, self.angle),
                _ => rung.space,
            };
            top = top.max(-space.y1);
            bottom = bottom.max(space.y2 - plot.height);
        }
        let mut undrawn = drawn_at.iter();
        rungs.retain(|_| *undrawn.next().expect("one flag per rung"));
        // The ghost starts where the primary's labels do on its own edge, so a left axis's ghost
        // hangs from the right tick and a right axis's ends at the far edge of the primary's
        // gutter: the primary's reserve is inherited, and each ghost label's width extends the
        // margin a second time.
        let band = side_title_band(self.labels.title);
        // An aligned ghost ends where a right axis's labels would: past the plot by the tick and the gutter measured over its
        // labels, and the margin reaches no further (`ghost_aligned`).
        // The ghost's labels stand where the primary's would on the far edge, read the other way.
        // A right axis whose labels are not turned away ends its ghost at the primary's own gutter's far side
        // (`ghost_pad = val_gutter`), one turned away at the label gap (`base_label_pad`). A turned label takes
        // Vega-Lite's anchor for the ghost's own edge (`ghost_anchor_at`).
        let flat_baseline = if self.above { Baseline::Bottom } else { Baseline::Middle };
        let turned_ghost = tilt.filter(|_| !self.above).map(|_| tilted_y_anchor(self.angle.rem_euclid(360.0), side != Side::Left));
        let ghost_at = |labels: Vec<GhostLabel>, x: f64, align: Align| {
            let (align, baseline) = turned_ghost.unwrap_or((align, flat_baseline));
            Ghost { x, align, baseline, labels }
        };
        let ghost = ghost.map(|(labels, widest)| {
            // Above their gridlines the ghost's labels end (a left primary's) or start (a right one's) on the gutter's outer edge, the
            // widest ghost label past the label gap (`ghost_off`).
            match (side, self.above) {
                (Side::Left, true) => ghost_at(labels, ghost_x(false, true, plot.width, tick + padding, widest), Align::Right),
                (Side::RightAway, true) => ghost_at(labels, ghost_x(true, true, plot.width, tick + padding, widest), Align::Left),
                (Side::Right, true) => ghost_at(labels, ghost_x(true, true, plot.width, reach, widest), Align::Left),
                (Side::Left, false) => match aligned_reach {
                    Some(reach) => Ghost { x: ghost_x(false, false, plot.width, reach, 0.0), align: Align::Right, baseline: flat_baseline, labels },
                    None => ghost_at(labels, ghost_x(false, false, plot.width, tick + padding, 0.0), Align::Left),
                },
                (Side::Right, false) => ghost_at(labels, ghost_x(true, false, plot.width, reach, 0.0), Align::Right),
                _ => ghost_at(labels, ghost_x(true, false, plot.width, tick + padding, 0.0), Align::Right),
            }
        });
        // A turned ghost reserves the reach of its turned ink about each anchor, past the plot on its own edge and above and below it
        // (`y_ink_gutter`'s twin: the fit unions each ghost label's rotated ink).
        let mut ghost_reach = ghost_width;
        if let (Some(ghost), true) = (&ghost, self.angle != 0.0) {
            let mut reach_out = 0.0_f64;
            for label in &ghost.labels {
                let advance = self.book.run(&label.text, &font).map_err(diag::err_internal)?.advance.min(limit);
                let across = match ghost.align {
                    Align::Left => (ghost.x, ghost.x + advance),
                    Align::Right => (ghost.x - advance, ghost.x),
                    Align::Center => (ghost.x - advance / 2.0, ghost.x + advance / 2.0),
                };
                let space = vega_space(across, (ghost.x, label.y), ghost.baseline, font.size, 1, self.angle);
                top = top.max(-space.y1);
                bottom = bottom.max(space.y2 - plot.height);
                reach_out = reach_out.max(if ghost.x > plot.width / 2.0 { space.x2 - plot.width } else { -space.x1 });
            }
            ghost_reach = Some(reach_out);
        }
        let turned_by = |flat: f64| if self.angle != 0.0 { ghost_reach.unwrap_or(0.0) } else { flat };
        let gutter = match side {
            Side::Left => Insets {
                top,
                right: aligned_reach.unwrap_or_else(|| turned_by(ghost_width.map_or(0.0, |width| tick + padding + width))),
                bottom,
                left: reach + band,
            },
            Side::Right => Insets {
                top,
                right: reach + band,
                bottom,
                left: ghost_width.map_or(0.0, |width| reach + width),
            },
            Side::RightAway => Insets {
                top,
                right: reach + band,
                bottom,
                left: turned_by(ghost_width.map_or(0.0, |width| tick + padding + width)),
            },
            Side::Bottom | Side::Top => unreachable!("a horizontal axis is placed across"),
        };
        // The title sits `padding` plus its rotation's nudge past the labels' far edge: the widest label's
        // start on a left axis, the anchor or the gutter's end on a right one.
        let title = self
            .labels
            .title
            .filter(|title| !title.flat)
            .map(|title| place_rotated_title(self.book, title, plot, if side == Side::Left { -reach } else { plot.width + reach }, side == Side::Left))
            .transpose()?;
        // The fit reserves the title's own ink where it overhangs the plot's top and bottom; Vega measures it shaped at the face's default
        // instance (`widest_title_line`), not at its painted weight (`vertical.rs`: `val_title_w`).
        let mut gutter = gutter;
        let mut flat = None;
        if let Some(authored) = self.labels.title {
            if authored.flat {
                let placed = place_flat_title(self.book, authored, plot, gutter.top, -reach, side == Side::Left)?;
                gutter.top = -placed.ink.y1;
                flat = Some(placed);
            } else {
                let mut length = 0.0_f64;
                for line in authored.text.split('\n') {
                    length = length.max(self.book.run(line, &Font { weight: None, ..authored.font }).map_err(diag::err_internal)?.advance);
                }
                gutter.top = gutter.top.max((length - plot.height) / 2.0);
                gutter.bottom = gutter.bottom.max((length - plot.height) / 2.0);
            }
        }
        let title = title.or(flat);
        Ok(Placement {
            rungs,
            gutter,
            title,
            ghost,
            mirror: Vec::new(),
        })
    }

    /// Whether the axis stands above the plot.
    pub fn is_above(&self) -> bool {
        self.labels.side == Side::Top
    }

    /// Whether the axis hangs on the plot's right edge.
    pub fn is_right(&self) -> bool {
        matches!(self.labels.side, Side::Right | Side::RightAway)
    }

    /// A bottom or top axis on a plot of `plot` px. Which labels show is Vega's
    /// parity rule over boxes of its measure ([`parity_advance`], capped
    /// at the limit) by the font size; where they are inked a box is the shaped advance (capped)
    /// by the face's ascent plus descent (quirk class Q2d). Space is reserved as Vega does: the
    /// gutter reaches the labels' room ([`vega_space`]) and then the title's band,
    /// and the title's baseline sits the label size plus its padding past theirs, or
    /// its near edge `padding` off the plot edge when nothing is rung, since no tick is drawn. The
    /// outermost ticks' stroke is the caller's.
    fn place_across(&self, context: &Context, plot: Size) -> Result<Placement, Diagnostic> {
        let ValueLabels {
            font,
            side,
            padding,
            limit,
            min_gap,
            flush,
            ..
        } = self.labels;
        let hidden = self.hidden;
        let padding = if hidden { 0.0 } else { padding };
        let below = side == Side::Bottom;
        let edge = if below { plot.height } else { 0.0 };
        let away = |distance: f64| {
            if below {
                edge + distance
            } else {
                edge - distance
            }
        };
        // An x tick hangs into the label gap and adds no height.
        let anchor = away(padding);
        let baseline = if below {
            Baseline::Top
        } else {
            Baseline::Bottom
        };
        let boxed = |x: f64, width: f64, align: Align, height: f64| across_box(below, anchor, x, width, align, height);
        let height = self.ascent + self.descent;
        // A turned label anchors where Vega-Lite's default puts a label of its angle (`bare_label_anchor`).
        let turn = (self.angle != 0.0).then(|| tilted_anchor(self.angle.rem_euclid(360.0), below));
        let (mut vega, mut placed) = (Vec::new(), Vec::new());
        for (value, text) in self.rungs(context, plot.width)? {
            let span = self.inset.span(plot.width);
            let x = pixel(self.domain, value, self.inset.left, self.inset.left + span);
            let along = x - self.inset.left;
            let align = turn.map_or_else(|| flush_align(along, span, flush), |(align, _)| align);
            let advance = if hidden { 0.0 } else { self.book.run(&text, &font).map_err(diag::err_internal)?.advance };
            let numeral = if hidden || turn.is_some() { 0.0 } else { self.numeral(&text, align, advance, self.labels.expr.is_some())? };
            let decided = if self.shaped_parity {
                let upright = Font { weight: Some(400.0), italic: false, ..font };
                self.book.run(&text, &upright).map_err(diag::err_internal)?.advance
            } else {
                parity_advance(self.book, &text, &font)?
            };
            let (ink, space) = match turn {
                Some((_, tilted)) => {
                    let spanning = |width: f64| match align {
                        Align::Left => (x, x + width),
                        Align::Right => (x - width, x),
                        Align::Center => (x - width / 2.0, x + width / 2.0),
                    };
                    let width = advance.min(limit);
                    vega.push(vega_space(spanning(decided.min(limit)), (x, anchor), tilted, font.size, 1, self.angle));
                    (vega_turn(Bounds { x1: spanning(width).0, y1: anchor, x2: spanning(width).1, y2: anchor + height }, self.angle, (x, anchor)), vega_space(spanning(width), (x, anchor), tilted, font.size, 1, self.angle))
                }
                None => {
                    vega.push(boxed(x, decided.min(limit), align, font.size));
                    let ink = boxed(x, advance.min(limit), align, height);
                    (ink, vega_space((ink.x1, ink.x2), (x, anchor), baseline, font.size, 1, 0.0))
                }
            };
            placed.push((value, text, (x, numeral), align, ink, space));
        }
        let every_edge_fits = self.bin_edges && {
            let gap = LABEL_GAP_SPACES_NUMERIC * parity_advance(self.book, " ", &font)?;
            vega.windows(2).all(|pair| !close(&pair[0], &pair[1], gap))
        };
        let mut shown = if every_edge_fits {
            vec![true; placed.len()]
        } else {
            drawn_labels(self.domain, &placed.iter().map(|p| p.0).collect::<Vec<_>>(), &placed.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), &vega, min_gap)
        };
        if hidden {
            shown.iter_mut().for_each(|drawn| *drawn = false);
        }
        let mut rungs: Vec<PlacedRung> = placed
            .into_iter()
            .zip(shown)
            .map(
                |((value, text, (x, dx), align, ink, space), visible)| PlacedRung { dx, gap: 0.0,
                    value,
                    text,
                    x,
                    y: anchor,
                    align,
                    baseline: turn.map_or(baseline, |(_, tilted)| tilted),
                    visible,
                    ink,
                    space,
                    width: ink.x2 - ink.x1,
                },
            )
            .collect();
        let torn = self.tear.and_then(|tear| tear.unlabeled());
        for rung in rungs.iter_mut().filter(|rung| Some(rung.value) == torn) {
            rung.visible = false;
        }
        let outer = |reach: f64, ink: Bounds| {
            if below {
                reach.max(ink.y2)
            } else {
                reach.min(ink.y1)
            }
        };
        // A hidden axis reserves the reach of its tick marks, which no label hides (`plain_x_axis`: `tick_reach`); a horizontal bar's
        // value axis reserves none, and keeps its title where the labels' row would have put it.
        let tick_reach = if self.hidden && !self.shaped_parity && !rungs.is_empty() { self.labels.tick } else { 0.0 };
        let mut reach = away(tick_reach);
        let mut gutter = Insets::ZERO;
        for space in rungs.iter().filter(|r| r.visible).map(|r| r.space) {
            reach = outer(reach, space);
            gutter.left = gutter.left.max(-space.x1);
            gutter.right = gutter.right.max(space.x2 - plot.width);
        }
        let mut mirror = self.across_mirror(context, &rungs, plot)?;
        for space in mirror.iter().map(|r| r.space) {
            if below {
                gutter.top = gutter.top.max(-space.y1);
            } else {
                gutter.bottom = gutter.bottom.max(space.y2 - plot.height);
            }
            gutter.left = gutter.left.max(-space.x1);
            gutter.right = gutter.right.max(space.x2 - plot.width);
        }
        // Turned labels set the title by the reach of their ink past the anchor (`axisTitleLayout`), flat ones by their row.
        let label_baseline = (!rungs.is_empty() && (!self.hidden || self.shaped_parity)).then(|| match turn {
            Some(_) => {
                let title_size = self.labels.title.map_or(0.0, |title| title.font.size);
                if below { (reach + vega_baseline(0.0, Baseline::Top, title_size) - font.size, font.size) } else { (reach + font.size + vega_baseline(0.0, Baseline::Bottom, title_size), font.size) }
            }
            None => (vega_baseline(anchor, baseline, font.size), font.size),
        });
        let title = self
            .labels
            .title
            .map(|title| place_across_title(self.book, title, plot, label_baseline, tick_reach, (below, title.wraps)))
            .transpose()?;
        // The fit reserves the title's own ink where it overhangs the plot's edges.
        // Vega measures the title shaped at the face's default instance (`widest_title_line`), not at its painted weight.
        if let (Some(placed), Some(authored)) = (&title, self.labels.title) {
            let mut reach = 0.0_f64;
            for line in authored.text.split('\n') {
                reach = reach.max(self.book.run(line, &Font { weight: None, ..authored.font }).map_err(diag::err_internal)?.advance);
            }
            gutter.left = gutter.left.max(reach / 2.0 - placed.x);
            gutter.right = gutter.right.max(placed.x + reach / 2.0 - plot.width);
        }
        // The title band: the padding and the title's Vega line, below
        // its top anchor.
        let band = self.labels.title.map_or(0.0, |title| {
            title.padding + vega_line(0.0, Baseline::Top, title.font.size).1 + crate::chrome::axis_title::extra_title_lines(title.text, title.font.size)
        });
        if below {
            gutter.bottom = reach - edge + band;
        } else {
            gutter.top = edge - reach + band;
        }
        // The fit read every label unslid; a slide may only use the room it left.
        for rung in rungs.iter_mut().filter(|rung| rung.visible).chain(mirror.iter_mut()) {
            rung.dx = rung.dx.clamp(-gutter.left - rung.space.x1, plot.width + gutter.right - rung.space.x2);
        }
        Ok(Placement {
            rungs,
            gutter,
            title,
            ghost: None,
            mirror,
        })
    }

    /// How far a centered numeral label `advance` wide slides so its anchor stands inside its digits
    /// (`text_ink::numeral_shift`). A date, a label cut at the limit, or text an authored `expr` printed is no numeral.
    fn numeral(&self, text: &str, align: Align, advance: f64, expr: bool) -> Result<f64, Diagnostic> {
        let font = self.labels.font;
        match bind::formats::DigitRun::of(text) {
            Some(run) if matches!(align, Align::Center) && !expr && advance <= self.labels.limit && !matches!(self.domain.ladder, Ladder::Dates { .. }) => {
                text_ink::numeral_shift(text, run, advance, |part| Ok(self.book.run(part, &font)?.advance)).map_err(diag::err_internal)
            }
            _ => Ok(0.0),
        }
    }

    /// The mirror's labels on the edge opposite a bottom or top axis: the primary's shown rungs, relabeled by the mirror's own
    /// `format` and `expr`, on the far edge's anchor, with the primary's alignment and parity verdict and no title
    /// (`mirror_axis.py` overrides only `orient`, `grid` and `title`).
    fn across_mirror(&self, context: &Context, rungs: &[PlacedRung], plot: Size) -> Result<Vec<PlacedRung>, Diagnostic> {
        let Some(mirror) = self.labels.mirror else { return Ok(Vec::new()) };
        if matches!(mirror, Mirror::Swapped { .. }) {
            return Err(diag::err_internal("a swapped mirror reached a bottom or top value axis"));
        }
        let ValueLabels { font, side, padding, limit, .. } = self.labels;
        let below = side != Side::Bottom;
        let anchor = if below { plot.height + padding } else { -padding };
        let baseline = if below { Baseline::Top } else { Baseline::Bottom };
        let texts: Vec<(f64, String, f64, f64)> = rungs.iter().map(|rung| (rung.value, rung.text.clone(), rung.width, rung.x)).collect();
        let shown: Vec<bool> = rungs.iter().map(|rung| rung.visible).collect();
        let Some((labels, ..)) = self.ghost_labels(context, mirror, &texts, &shown)? else { return Ok(Vec::new()) };
        let height = self.ascent + self.descent;
        labels
            .into_iter()
            .map(|label| {
                let rung = rungs.iter().find(|rung| rung.x == label.y).ok_or_else(|| diag::err_internal("a mirror label stands on no rung"))?;
                let advance = self.book.run(&label.text, &font).map_err(diag::err_internal)?.advance;
                let ink = across_box(below, anchor, label.y, advance.min(limit), rung.align, height);
                let space = vega_space((ink.x1, ink.x2), (label.y, anchor), baseline, font.size, 1, 0.0);
                let expr = match mirror {
                    Mirror::Relabel { expr, .. } => expr.is_some(),
                    _ => self.labels.expr.is_some(),
                };
                let dx = if self.angle == 0.0 { self.numeral(&label.text, rung.align, advance, expr)? } else { 0.0 };
                Ok(PlacedRung { dx, gap: 0.0, value: rung.value, text: label.text, x: label.y, y: anchor, align: rung.align, baseline, visible: true, ink, space, width: ink.x2 - ink.x1 })
            })
            .collect()
    }
}

/// The box of a label `width` by `height` standing on `anchor` of a bottom (`below`) or top axis, aligned on `x`.
fn across_box(below: bool, anchor: f64, x: f64, width: f64, align: Align, height: f64) -> Bounds {
    let x1 = match align {
        Align::Left => x,
        Align::Center => x - width / 2.0,
        Align::Right => x - width,
    };
    let y1 = if below { anchor } else { anchor - height };
    Bounds { x1, y1, x2: x1 + width, y2: y1 + height }
}

/// The box of a label `width` by `height` on a left or right axis, centered on `y`, ending at the anchor
/// `distance` when `left_of_anchor` and starting on it otherwise.
pub(crate) fn side_box(distance: f64, left_of_anchor: bool, y: f64, width: f64, height: f64) -> Bounds {
    let x1 = if left_of_anchor { distance - width } else { distance };
    Bounds { x1, y1: y - height / 2.0, x2: x1 + width, y2: y + height / 2.0 }
}

/// The band a left or right axis's title takes in the gutter, past its labels: its padding less the rise
/// of its turned text.
pub(crate) fn side_title_band(title: Option<AxisTitle>) -> f64 {
    title.filter(|title| !title.flat).map_or(0.0, |title| title.padding - text_ink::rise(title.font.size, "bottom") + extra_title_lines(title.text, title.font.size))
}

/// A left or right axis title, turned a quarter and centered on the plot's height, `label_edge` the
/// plot-local x of the labels' far edge. It sits `padding` plus the turn's nudge past it.
/// A wrapped title's lines after
/// the first step toward the plot, so the first stands as many `lineHeight`s further out; its plot never
/// bounds it: a title longer than the plot overflows it.
pub(crate) fn place_rotated_title(book: &FontBook, title: AxisTitle, plot: Size, label_edge: f64, left: bool) -> Result<PlacedTitle, Diagnostic> {
    if title.text.contains(measure::LINE_SEP) {
        return Err(diag::err_internal(
            "an axis title reached layout on more than one line: an authored break is joined before layout",
        ));
    }
    let lines: Vec<&str> = title.text.split('\n').collect();
    let advances = lines.iter().map(|line| book.run(line, &title.font).map(|run| run.advance)).collect::<Result<Vec<_>, _>>().map_err(diag::err_internal)?;
    let run = book.run(lines[0], &title.font).map_err(diag::err_internal)?;
    let width = advances.into_iter().fold(0.0, f64::max);
    let extra = extra_title_lines(title.text, title.font.size);
    let sign = if left { -1.0 } else { 1.0 };
    let x = label_edge + sign * (title.padding - measure::baseline_shift("bottom", title.font.size) + extra);
    let y = plot.height / 2.0;
    Ok(PlacedTitle {
        text: title.text.to_string(),
        x,
        y,
        baseline: Baseline::Bottom,
        turn: Some(sign * 90.0),
        // The turned text's up points away from the plot, its later lines toward it.
        ink: Bounds {
            x1: x - if left { run.ascent } else { run.descent + extra },
            y1: y - width / 2.0,
            x2: x + if left { run.descent + extra } else { run.ascent },
            y2: y + width / 2.0,
        },
    })
}

/// A left or right axis title standing flat above the labels, `top` the room the labels leave over the plot and `edge` the plot-local x
/// the labels' column starts on: it begins there on a left axis and ends on the plot's side of the column on a right one, so it runs
/// over the plot, never off the card.
fn place_flat_title(book: &FontBook, title: AxisTitle, plot: Size, top: f64, label_edge: f64, left: bool) -> Result<PlacedTitle, Diagnostic> {
    if title.text.contains(measure::LINE_SEP) {
        return Err(diag::err_internal("an axis title reached layout on more than one line: an authored break is joined before layout"));
    }
    let mut run = book.run(title.text.split('\n').next().unwrap_or_default(), &title.font).map_err(diag::err_internal)?;
    for line in title.text.split('\n').skip(1) {
        run.advance = run.advance.max(book.run(line, &title.font).map_err(diag::err_internal)?.advance);
    }
    let height = run.ascent + run.descent + extra_title_lines(title.text, title.font.size);
    let (x1, x2) = if left { (label_edge, label_edge + run.advance) } else { (plot.width - label_edge - run.advance, plot.width - label_edge) };
    let y = -(top + title.padding);
    Ok(PlacedTitle {
        text: title.text.to_string(),
        x: (x1 + x2) / 2.0,
        y,
        baseline: Baseline::Bottom,
        turn: None,
        ink: Bounds { x1, y1: y - height, x2, y2: y },
    })
}

/// A bottom or top axis title centered on the plot: its baseline the label
/// size plus `padding` past the labels' (`label_baseline`, with their size), or,
/// when nothing is rung or labeled, its near edge (the top of a bottom axis's title, the
/// bottom of a top axis's) `padding` off the plot edge, or off the `tick_reach` of the tick marks an axis
/// with hidden labels still draws. Its anchor is where
/// Vega's baseline offset puts that baseline; its ink is the face's own.
/// A title wider than the plot overhangs it: the caller wraps it in the
/// budget it is wrapped to, which this axis does not see. A line break never reaches here, since
/// an authored one is joined, except a band axis's below the plot, which a facet wraps (`wraps`) in
/// its panel's budget.
pub(crate) fn place_across_title(
    book: &FontBook,
    title: AxisTitle,
    plot: Size,
    label_baseline: Option<(f64, f64)>,
    tick_reach: f64,
    (below, wraps): (bool, bool),
) -> Result<PlacedTitle, Diagnostic> {
    if title.text.contains(measure::LINE_SEP) || (!(below && wraps) && title.text.contains('\n')) {
        return Err(diag::err_internal(
            "an axis title reached layout on more than one line: an authored break is joined before layout",
        ));
    }
    // A wrapped title's lines past the first step `lineHeight` down the way a bottom axis grows.
    let mut run = book.run(title.text.split('\n').next().unwrap_or_default(), &title.font).map_err(diag::err_internal)?;
    for line in title.text.split('\n').skip(1) {
        let next = book.run(line, &title.font).map_err(diag::err_internal)?;
        run.advance = run.advance.max(next.advance);
    }
    let height = run.ascent + run.descent + crate::chrome::axis_title::extra_title_lines(title.text, title.font.size);
    let sign = if below { 1.0 } else { -1.0 };
    let baseline = if below {
        Baseline::Top
    } else {
        Baseline::Bottom
    };
    let edge = if below { plot.height } else { 0.0 };
    let y = match label_baseline {
        None => edge + sign * (tick_reach + title.padding),
        Some((at, size)) => {
            let title_baseline = at + sign * (size + title.padding);
            title_baseline - vega_baseline(0.0, baseline, title.font.size)
        }
    };
    let y1 = if below { y } else { y - height };
    let x = plot.width / 2.0;
    Ok(PlacedTitle {
        text: title.text.to_string(),
        x,
        y,
        baseline,
        turn: None,
        ink: Bounds {
            x1: x - run.advance / 2.0,
            y1,
            x2: x + run.advance / 2.0,
            y2: y1 + height,
        },
    })
}
