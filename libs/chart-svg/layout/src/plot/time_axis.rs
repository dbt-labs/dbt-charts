//! A cartesian plot's temporal x axis: the rungs it ticks at a plot width, their text, which
//! labels show, where they sit, and the gutter their ink takes past the plot.
//!
//! An axis over no calendar grain (bind's `TimeDomain.unit` is `None`) is Vega's continuous time
//! axis: d3's tick rung for a count of a fortieth of the width, or the author's interval, each
//! printed by d3's multi-scale format and thinned by Vega's parity pass.
//!
//! Against [`crate::plot::negotiate::negotiate`] the gutter is a contraction while every shown label
//! is no wider than the plot: a centered label at fraction `f` of the plot hands back `f` of its
//! growth on the left or `1 - f` on the right, and only one side overhangs at a time, so at most a
//! half. A label wider than the plot overhangs both sides and hands back all of it, and the flush
//! anchor switching one pixel from an edge makes the gutter jump by up to half a label; the
//! negotiation then has no fixed point and lands where the third pass does.
//!
//! The gutter is the labels' ink; the outermost ticks' stroke is the caller's.
//!
//! The x range keeps `TimeLabels::inset` (an `EdgePad`, one per end) pixels off each plot edge: a
//! line or area end a drawn line stands on keeps none, any other the bare dot's radius and two pixels
//! (`PlotPlan::ends_on_lines`), and an authored `scale.padding` its own pixels. An instant at
//! fraction `f` of the extent stands at `left + (width - left - right) f`,
//! and the plot's edges are the labels' to overhang. A grained axis flushes a label within a pixel
//! of an end of that inset range; a continuous one flushes by the fraction of the whole plot
//! (`bare_label_anchor`). The end-point clearance and the interval labels' clip test read the
//! whole plot and the card's estimate. What the pad does to the marks' ink,
//! the annotation scale and a support strip's columns is the caller's.
//!
//! A continuous axis over times of day ([`clock`]) ticks the finest clock step that fits, words each
//! tick on the clock face (stacking the date under a midnight), and names the data's first and last
//! instants or each day where there is room; an aware column reads its clock in the board zone. Every
//! other continuous axis keeps d3's ticks and text. One tick carries several rows there, so a label is
//! as many lines as its ticks stack.
//!
//! An axis over a calendar grain (a year, quarter, month, week or day) labels by the cadence ladder
//! ([`crate::plot::time_cadence`]); when its labels name periods coarser than the data and nothing
//! is thinned, it ticks the period boundaries and centers each label between two of them. Every
//! other grained axis stands its labels on its ticks (`on_ticks`).
//!
//! An axis whose calendar grain was dropped (bind's `TimeDomain.grain_drop`, the scaffold budget or
//! an
//! authored `time_unit: none`) is the continuous axis over the grain's ladder: the ladder still settles how
//! crowded the labels are, but the ticks are the curated ladder's own labels at their dates when the drop was the
//! budget's and nothing names its own ticks, d3's rung otherwise ([`dropped`]).
//!
//! An authored `ticks.time_unit` pins the ticks to its interval and the labels to them: the period
//! labels of the interval axis and the end-point names are off (`interval_labels_allowed`,
//! `labels_unpinned`), and a tick speaks where its own date opens a label period.

mod clock;
mod dropped;
pub(crate) mod intervals;
mod on_ticks;
mod strip;

pub use clock::{Clock, ClockPlan, DayLabels};

use bind::context::Context;
use bind::bound::{GrainDrop, TimeDomain};
use bind::plot::time::TimeUnitSetting;
use bind::temporal::{enumerate_continuous_span, floor_to_bucket_start, next_bucket, TimePart, TimeUnit};
use bind::time_format::AuthoredTimeFormat;
use board_model::style::font::LetterCase;
use d3rs::calendar::{civil_from_days, days_from_civil, MS_PER_DAY};
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use scene::Bounds;
use crate::plot::label::tilted_anchor;

use crate::geom::{Insets, EdgePad, Size};
use crate::plot::label::{flush_align, parity_visible, vega_baseline, vega_line, vega_space};
use crate::plot::value_axis::{default_tick_count, place_across_title, AxisTitle, PlacedTitle};
use crate::plot::label::{Align, Baseline};
use crate::plot::time_cadence::{self, Cadence, Crowding, Words};
use crate::time_labels::{generic_layout, openers_at, DroppedGrain, LabelUnit};
use crate::time_ladder::{
    interval_instants, ladder_zone, no_cadence, zone_instants, AuthoredTickCadence,
};
use clock::{Bare, Mark};
use crate::time_part::{named_label_unit_of, part_default_tick_count, part_min_step_days, part_tick_text};

/// The ticks' labels thin among themselves by Vega's parity rule; an end point shows only where it clears the nearest one
/// shown, so naming it never costs a tick its label.
fn thin_around_ends(boxes: &[Bounds], ends: &[bool], min_gap: f64) -> Vec<bool> {
    let inner: Vec<usize> = (0..boxes.len()).filter(|&i| !ends[i]).collect();
    let kept = parity_visible(&inner.iter().map(|&i| boxes[i]).collect::<Vec<_>>(), min_gap);
    let mut shown = vec![false; boxes.len()];
    for (&i, keep) in inner.iter().zip(kept) {
        shown[i] = keep;
    }
    for i in (0..boxes.len()).filter(|&i| ends[i]) {
        shown[i] = !inner.iter().any(|&j| shown[j] && crate::plot::label::close(&boxes[i], &boxes[j], min_gap));
    }
    shown
}

/// An x axis' labels as resolved: the face, the width a label is cut at, how far below the axis
/// line they hang (tick size plus label padding), the least gap Vega's parity rule leaves between
/// labels (`labelSeparation`), and the two `time_unit` keys as authored: `ticks.time_unit` with
/// its `ticks.step`, and `labels.time_unit`.
///
/// A grained axis also reads how its crowding resolves: `crowding` (its `flush`, `skip`, `tilt`
/// and the width it is judged against) and `edge_width`, the plot width a clipped edge period's
/// label is judged against: the estimate, the card less the value axis, before the fit
/// settles it. A continuous axis reads neither.
///
/// A grained axis whose labels stand on its ticks also assumes the caller refused what layout cannot
/// see and the engine reads there: an authored `labels.align`, `labels.angle`, `labels.values`
/// or `labels.expr` (`labels_unpinned`, `x_label_align`) keep end-point labels away or move the
/// anchor, so such a board must not reach this axis. An authored `ticks.count` is the axis's own
/// (`tick_count`); the label formats layout cannot read are stated (`date_format`) and refused by name.
///
/// An axis over times of day also assumes the caller refused what layout cannot see and the engine
/// reads
/// there: `labels.values`, `labels.expr` and `scale.continuous.domain`, each of which keeps
/// Vega's own labels or extent. An authored `labels.angle` tilts a one-row clock axis's labels
/// about their ticks (a multi-day
/// or stacked clock, and a turn past 90 degrees, are the caller's to refuse).
///
/// Two laws are the caller's to state where families disagree: `crowding.bucket_aligned` and
/// `spans_buckets` (both a bar's, which a bucket-aligned axis sets together), and `clock.points`
/// (a scatter has none).
#[derive(Debug, Clone, Copy)]
pub struct TimeLabels<'a> {
    pub font: Font<'a>,
    pub limit: f64,
    pub offset: f64,
    pub min_gap: f64,
    pub tick_unit: TimeUnitSetting,
    pub tick_step: Option<f64>,
    pub label_unit: LabelGrain,
    pub crowding: Crowding<'a>,
    pub edge_width: f64,
    /// Pixels the x range keeps off each plot edge: ticks and labels stand over `[inset.left, width - inset.right]`
    /// (`x_scale_pad`). A scatter's or a bar's pads its domain instead and keeps both ends equal. The caller states it; layout does not derive it. Any finite
    /// value is a valid one: `x_edge_pad(edge_size)` (at least 2) when `scale.padding` is
    /// unauthored
    /// or authored 0, else the authored padding as written, a negative one included (the range
    /// then overruns the plot) and one past half the plot (the range collapses).
    pub inset: EdgePad,
    /// `labels.font.case`: the cased text is measured and painted (`AxisLabels::cased`).
    pub case: LetterCase,
    /// An authored `ticks.count`: a capped count ticks (`AuthoredTickCadence::Count`) on a
    /// grained axis and picks d3's rung by it on a continuous one. Exclusive with `tick_unit`.
    pub tick_count: Option<usize>,
    /// An authored `labels.format`: every label of a grained axis prints through it
    /// (`AuthoredTimeFormat`) and turns the interval labels off (`interval_labels_allowed`). A
    /// redefined `date_<grain>` name is not read.
    pub format: Option<AuthoredTimeFormat<'a>>,
    /// What an axis over times of day reads; unread without one.
    pub clock: Clock<'a>,
    /// The marks span their buckets, as a bar's do: a grained scale reaches the end of the data's last
    /// bucket (`bar/time_x.rs:382`, `kept.push(end_of(ladder.last()))`), where a line or area's stops at its
    /// last instant. The cadence still reads the data's own buckets. An axis over no grain keeps the
    /// instants (`spanning` is `None`, `:339`).
    pub spans_buckets: bool,
    /// An authored `labels.values`, in days: a label outside the set is blanked, its tick and gridline kept
    /// (`label_values_filter_expr`). Such an axis keeps its labels on their ticks and names no end point
    /// (`labels_unpinned`).
    pub listed: Option<&'a [f64]>,
    /// An authored `labels.expr`: Vega's own d3 ticks, each worded by it over `datum.value` (the instant) and `datum.label` (the
    /// text the axis would have drawn), whatever the grain.
    pub expr: Option<&'a str>,
}

/// `labels.time_unit` as authored. `none` and a time part leave Vega its own per-grain text on its own
/// interval ticks (`Raw`), the part naming only the vocabulary the crowding test measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelGrain {
    Absent,
    Auto,
    Calendar(TimeUnit),
    Raw(Option<TimePart>),
}

/// A label as placed: its text (the year row of a stacked label under a newline), the instant in
/// days it stands on, its anchor in plot coordinates (the axis line at `y = 0`), the degrees it is
/// turned clockwise about that anchor, whether the parity rule keeps it, its ink (turned with
/// it), and the room reserved for it ([`vega_space`]), which the gutter reads. Hidden
/// labels still draw their tick.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLabel {
    pub text: String,
    pub day: f64,
    pub x: f64,
    pub y: f64,
    pub align: Align,
    pub baseline: Baseline,
    pub angle: f64,
    pub visible: bool,
    pub ink: Bounds,
    pub space: Bounds,
    /// Each row's own width, top row first, capped at the truncation limit; `ink` spans the widest of a flat label's.
    pub rows: Vec<f64>,
    /// The days of the period the label names, which the support table reads to find each bucket's label: an
    /// interval label's slice of its period in view, an on-tick label's from its own day on.
    pub span: (f64, f64),
}

/// The ticks drawn (instants in days) and the labels on them. Over one instant (one bucket) the
/// single tick and its labels stand at the middle of the plot, as d3 centers a degenerate domain.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub ticks: Vec<f64>,
    pub labels: Vec<PlacedLabel>,
    pub gutter: Insets,
    /// The labels stand between period boundaries (`place_intervals`): this axis' tick marks are
    /// drawn
    /// (`x_ticks_visible = ticks.visible.unwrap_or(true) || interval_axis.is_some()`).
    pub interval: bool,
    /// The axis title, standing below the label rows; its band is part of the gutter.
    pub title: Option<PlacedTitle>,
}

/// The first and last day an axis over `domain` spans: the data's own, widened to the days annotations anchor at,
/// or, when the marks span their buckets, to the end of the last bucket. An authored pin replaces each end it holds; an end it
/// leaves open (`domain.ends`) follows the data as above.
pub fn day_extent(domain: &TimeDomain, spans_buckets: bool) -> (f64, f64) {
    let days = domain.buckets.iter().filter(|b| !b.nan).map(|b| b.pos);
    let (first, last) = bind::time_axis::widen_extent(
        (
            days.clone().fold(f64::INFINITY, f64::min),
            days.fold(f64::NEG_INFINITY, f64::max),
        ),
        domain.anchored.iter().copied(),
    );
    let followed = || {
        // A domain no instant feeds is d3's empty one: the epoch.
        if first > last {
            return (0.0, 0.0);
        }
        let fiscal_start = domain.fiscal_start.map_or(1, bind::bound::Month::get);
        match domain.grain().filter(|_| spans_buckets) {
            Some(unit) => {
                let (y, m, d) = civil_from_days(last as i64);
                let (y, m, d) = next_bucket(floor_to_bucket_start((y, m, d), unit, fiscal_start), unit);
                (domain.reach.iter().copied().fold(first, f64::min), domain.reach.iter().copied().fold(days_from_civil(y, m, d) as f64, f64::max))
            }
            None => (first, last),
        }
    };
    match domain.pinned {
        None => followed(),
        Some((low, high)) if !domain.ends.open.contains(&true) => (low, high),
        Some((low, high)) => {
            let data = followed();
            (if domain.ends.open[0] { data.0 } else { low }, if domain.ends.open[1] { data.1 } else { high })
        }
    }
}

/// The x of `day` on a plot `width` across when the axis spans `extent` and keeps `inset` px off
/// each edge: the range collapses to its start once the insets meet, and a single instant stands at
/// the middle of the range, as d3 centers a degenerate domain.
pub fn x_on_range(extent: (f64, f64), inset: impl Into<EdgePad>, day: f64, width: f64) -> f64 {
    let inset = inset.into();
    let frac = if extent.0 == extent.1 { 0.5 } else { (day - extent.0) / (extent.1 - extent.0) };
    inset.left + inset.span(width) * frac
}

/// A scale that pads its domain (`scale.padding`, a scatter's) rather than its range: Vega's `padDomain` widens the
/// extent about its center so its ends stand `inset` px inside a range `width` wide, and a time scale's domain
/// holds whole milliseconds (`zoom::pad_domain`, `scatter_axis.rs`: `Scale::domain_at`). The ticks and the
/// marks land where [`x_on_range`] puts them either way; the scale's description names these ends.
pub fn padded_extent((lo, hi): (f64, f64), inset: f64, width: f64) -> (f64, f64) {
    let whole_ms = |day: f64| (day * MS_PER_DAY).trunc() / MS_PER_DAY;
    if inset <= 0.0 {
        return (whole_ms(lo), whole_ms(hi));
    }
    let widen = width / (width - 2.0 * inset);
    let center = (lo + hi) / 2.0;
    (whole_ms(center + (lo - center) * widen), whole_ms(center + (hi - center) * widen))
}

/// What a calendar grain adds to an axis: the grain, the fiscal year's first month, every bucket
/// from the data's first to its last (the dates the ladder judges and the labels name) and the
/// ladder's verdict.
struct Grained {
    data: TimeUnit,
    fiscal_start: u8,
    span: Vec<(i32, u8, u8)>,
    cadence: Cadence,
    /// The labels are Vega's own text on every tick (`labels.time_unit: none` or a time part).
    raw: bool,
}

impl TimeAxis<'_> {
    fn interval_frame<'f>(&'f self, size: &'f dyn Fn(&str) -> Result<f64, Diagnostic>) -> intervals::Frame<'f> {
        intervals::Frame { extent: self.extent, words: self.labels.words(), size }
    }

    /// A label's width in the face the axis judges its crowding in.
    fn decided_width(&self, text: &str) -> Result<f64, Diagnostic> {
        time_cadence::decision_width(self.book, text, &self.labels.font)
    }
}

impl<'a> TimeLabels<'a> {
    /// What prints a grained label's text.
    pub fn words(&self) -> Words<'a> {
        Words { case: self.case, format: self.format }
    }
}

/// An axis whose calendar grain was dropped: the ladder still decides the labels' crowding, but the
/// ticks are its own, the curated ladder's labels or d3's.
#[derive(Debug, Clone, Copy)]
struct Dropped {
    ladder: bool,
    /// Vega's overlap pass still thins the labels (an authored nominal type over dates).
    thins: bool,
}

/// A time-part axis (`axis_x.time_unit: monthofyear` .. `hourofday`): Vega's own ticks over the part's cycle, labeled by the
/// part's text, under the crowding verdict of its band texts.
#[derive(Debug, Clone, Copy)]
struct Parted {
    part: TimePart,
    angle: f64,
    parity: bool,
    collision: Option<usize>,
}

pub struct TimeAxis<'a> {
    labels: TimeLabels<'a>,
    book: &'a FontBook,
    extent: (f64, f64),
    aware: bool,
    cadence: Option<AuthoredTickCadence>,
    grained: Option<Grained>,
    dropped: Option<Dropped>,
    clock: Option<ClockPlan>,
    parted: Option<Parted>,
    ascent: f64,
    descent: f64,
    bare: bool,
    /// An authored `labels.angle`: it skips the thinning ladder, so every bucket keeps its label at the axis's own grain
    /// (`resolve_vega_x_labels`), and pins the labels to their ticks (`labels_unpinned`).
    authored_angle: Option<f64>,
    /// An authored `labels.align`: it replaces the flush-edge default of every label and turns the centered interval labels off
    /// (`interval_labels_allowed`, `x_label_align`).
    authored_align: Option<Align>,
    title: Option<(AxisTitle<'a>, f64)>,
    /// An authored domain stands for the scale: its ticks are d3's over it, not bounded by the rows.
    authored_domain: bool,
    /// The axis stands on the plot's top edge (`XEdge::Top`): its first label row rises above the plot.
    above: bool,
    expr: Option<crate::labels_expr::Expr>,
    /// `labels.visible: false`: the ticks stay, no label is drawn and none reserves a row.
    hidden: bool,
    /// The room a seated end gave up, per side: its label hangs that much further past the plot into free space, unreserved.
    spill: EdgePad,
}

impl<'a> TimeAxis<'a> {
    /// Whether the axis stands on a calendar grain, which is a detected cadence.
    /// Whether no instant feeds the axis: it draws neither tick, label nor the offset that holds them.
    pub fn is_bare(&self) -> bool {
        self.bare
    }

    pub fn is_grained(&self) -> bool {
        self.grained.is_some() && self.dropped.is_none()
    }

    pub fn new(context: &Context,
        domain: &TimeDomain,
        labels: TimeLabels<'a>,
        book: &'a FontBook,
    ) -> Result<Self, Diagnostic> {
        Self::angled(context, domain, labels, book, None)
    }

    /// [`Self::new`] under an authored `labels.angle`, which skips the label ladder.
    pub fn angled(context: &Context,
        domain: &TimeDomain,
        labels: TimeLabels<'a>,
        book: &'a FontBook,
        authored_angle: Option<f64>,
    ) -> Result<Self, Diagnostic> {
        if !labels.inset.left.is_finite() || !labels.inset.right.is_finite() {
            return Err(diag::err_internal(format!(
                "a time axis inset of {:?} px is not a pixel count",
                labels.inset
            )));
        }
        if !labels.clock.points && labels.inset.left != labels.inset.right {
            return Err(diag::err_internal(format!("a point axis pads its domain evenly, not {:?}", labels.inset)));
        }
        // A moved fiscal year or quarter is drawn ordinally (`resolve_cartesian_x_type`), so a
        // caller routing on the x type never builds a continuous axis for it.
        if domain.fiscal_start.is_some_and(|m| m.get() != 1)
            && matches!(domain.unit, Some(TimeUnit::Year | TimeUnit::YearQuarter))
        {
            return Err(diag::err_internal(
                "a moved fiscal year or quarter grain reached a continuous time axis",
            ));
        }
        let cadence = match (labels.tick_unit, labels.tick_count) {
            (TimeUnitSetting::Absent, count) => count.map(AuthoredTickCadence::Count),
            (TimeUnitSetting::Auto, _) => return Err(no_cadence("auto")),
            (TimeUnitSetting::Part(_), _) => return Err(diag::err_internal("`ticks.time_unit` names a time part")),
            (TimeUnitSetting::Unit(unit), None) => {
                Some(AuthoredTickCadence::authored(unit, labels.tick_step))
            }
            (TimeUnitSetting::Unit(_), Some(_)) => {
                return Err(diag::err_internal(
                    "an axis authors `ticks.time_unit` and `ticks.count` together, which the style schema excludes",
                ))
            }
        };
        // An aware timestamp prints its wall clock in the board zone; a bare date or a naive
        // timestamp keeps the one it was written with.
        let aware = domain.aware();
        // An authored format words every tick itself, so it replaces the clock's vocabulary (`label_override`).
        let clock = match domain.axis_clock_extent() {
            _ if labels.format.is_some() || labels.expr.is_some() || domain.axis.grain().part.is_some() => None,
            None => None,
            Some(_) if domain.unit.is_some() => {
                return Err(diag::err_internal(
                    "a calendar grain keys a time of day to its bucket, so a grained domain holds none",
                ))
            }
            Some(extent) => ClockPlan::of(context, &extent, &labels.clock, cadence, aware)?,
        };
        // A dropped-grain axis draws its ticks itself: the curated ladder for a scaffold-budget
        // drop it keeps (`keeps_dropped_grain_ladder`), d3's for an authored `time_unit: none` or any axis
        // that names its own. An axis that keeps a clock plan is that clock's (no unit to drop there).
        let dropped = domain.grain_drop.filter(|_| clock.is_none()).map(|why| Dropped {
            thins: why == GrainDrop::AuthoredNominal,
            ladder: DroppedGrain {
                calendar_fill: why == GrainDrop::ScaffoldBudget,
                cadence: cadence.is_some(),
                time_format: labels.format.is_some(),
                label_unit_none: labels.label_unit == LabelGrain::Raw(None),
                ..DroppedGrain::default()
            }
            .keeps_ladder(),
        });
        if domain.buckets.is_empty() {
            return Err(diag::err_internal("a time axis over no x values"));
        }
        // Vega's `timeunit` yields NaN for a year below 100: such a row stays out of the domain and the ladder,
        // and a domain of such rows alone has no tick or label to draw.
        let bare = domain.buckets.iter().all(|b| b.nan);
        let extent = day_extent(domain, labels.spans_buckets);
        let expr = labels.expr.map(|src| crate::labels_expr::parse_on(src, "x").map_err(Diagnostic::refused)).transpose()?;
        let run = book.run("0", &labels.font).map_err(diag::err_internal)?;
        let parted = domain.axis.grain().part.filter(|_| !bare).map(|part| Self::parted(context, domain, part, &labels, book)).transpose()?;
        let grained = domain
            .unit
            .filter(|_| !bare)
            .map(|data| Self::grained(context, domain, data, &labels, extent, authored_angle, book))
            .transpose()?;
        Ok(Self {
            labels,
            book,
            extent,
            grained,
            dropped,
            aware,
            clock,
            parted,
            cadence,
            ascent: run.ascent,
            descent: run.descent,
            bare,
            authored_angle,
            authored_align: None,
            title: None,
            authored_domain: domain.pinned.is_some(),
            above: false,
            expr,
            hidden: false,
            spill: EdgePad::default(),
        })
    }

    /// The crowding verdict of a part axis's band texts: one text per distinct label of the part's vocabulary (or the authored
    /// `labels.time_unit`'s), each measured with a space, judged as a flat, parity or tilted row.
    fn parted(context: &Context, domain: &TimeDomain, part: TimePart, labels: &TimeLabels, book: &FontBook) -> Result<Parted, Diagnostic> {
        let dates = bind::time_axis::Dates {
            text: domain.buckets.iter().map(|b| b.iso.clone()).collect(),
            day: domain.buckets.iter().map(|b| Some(b.at)).collect(),
            date: domain.buckets.iter().map(|b| Some(b.date)).collect(),
        };
        let texts = crate::time_part::part_band_texts(context, &dates, part, named_label_unit_of(labels.label_unit), labels.format).map_err(diag::err_internal)?;
        let measure = |text: &str| time_cadence::decision_width(book, text, &labels.font);
        let gap = measure(" ")?;
        let widths = texts.iter().map(|text| Ok(measure(text)? + gap)).collect::<Result<Vec<_>, Diagnostic>>()?;
        let Crowding { skip, tilt, usable_width, font_size, .. } = labels.crowding;
        let layout = generic_layout(&widths, usable_width, skip, tilt.is_some(), tilt, font_size).map_err(diag::err_internal)?;
        Ok(Parted { part, angle: layout.angle, parity: layout.parity || layout.collision.is_some() && skip, collision: layout.collision })
    }

    /// The grain the labels read at and whether it is the data's own (`label_unit_with_boundary`): a week names an
    /// instant rather than a span, so it is kept whatever the extent (`names_span`); every other
    /// grain
    /// needs a boundary to center between.
    fn label_grain(unit: LabelGrain, data: TimeUnit, extent: (f64, f64), fiscal_start: u8) -> (TimeUnit, bool) {
        match unit {
            LabelGrain::Absent | LabelGrain::Auto | LabelGrain::Raw(_) => (data, true),
            LabelGrain::Calendar(unit) if unit == TimeUnit::YearWeek => (unit, false),
            LabelGrain::Calendar(unit) => {
                let (y, m, d) = civil_from_days(extent.0.floor() as i64);
                let (ny, nm, nd) = next_bucket(floor_to_bucket_start((y, m, d), unit, fiscal_start), unit);
                if days_from_civil(ny, nm, nd) as f64 <= extent.1 { (unit, false) } else { (data, true) }
            }
        }
    }

    /// The cadence ladder over a grained domain. `labels.time_unit` names the label grain; one
    /// whose period the data's extent does not span is no cadence (`label_unit_with_boundary`):
    /// with no boundary to center between, the finer on-tick labels read better.
    fn grained(context: &Context,
        domain: &TimeDomain,
        data: TimeUnit,
        labels: &TimeLabels,
        extent: (f64, f64),
        authored_angle: Option<f64>,
        book: &FontBook,
    ) -> Result<Grained, Diagnostic> {
        let fiscal_start = domain.fiscal_start.map_or(1, bind::bound::Month::get);
        // The days a layer or an annotation joins the axis at are dates the ladder judges too
        // (`rendered_x_domain`).
        let mut dates: Vec<_> = domain.buckets.iter().filter(|b| !b.nan).map(|b| b.date).collect();
        dates.extend(domain.anchored.iter().chain(&domain.reach).map(|day| civil_from_days(day.floor() as i64)));
        let span = enumerate_continuous_span(&dates, data, fiscal_start);
        let mut measure = |text: &str| time_cadence::decision_width(book, text, &labels.font);
        let cadence = match (authored_angle, labels.label_unit) {
            (Some(angle), unit) => {
                let (format, _) = Self::label_grain(unit, data, extent, fiscal_start);
                Cadence { format, visibility: format, year_step: 1, parity: false, angle, collision: None }
            }
            (None, LabelGrain::Raw(part)) => Self::raw_cadence(context, domain, &span, data, fiscal_start, part, labels, book)?,
            (None, unit) => {
                let (format, label_auto) = Self::label_grain(unit, data, extent, fiscal_start);
                time_cadence::resolve(context,
                    &span,
                    data,
                    format,
                    label_auto,
                    fiscal_start,
                    &labels.crowding,
                    &labels.words(),
                    &mut measure,
                )?
            }
        };
        Ok(Grained {
            data,
            fiscal_start,
            span,
            cadence,
            raw: matches!(labels.label_unit, LabelGrain::Raw(_)),
        })
    }

    /// The crowding verdict of Vega's own labels, one per bucket the data's grain spans
    /// (`resolve_none_layout`): it measures the author's format, a part's vocabulary or the
    /// band's own text, plus a space, and judges them as a flat, parity or tilted row.
    fn raw_cadence(context: &Context,
        domain: &TimeDomain,
        span: &[(i32, u8, u8)],
        data: TimeUnit,
        fiscal_start: u8,
        part: Option<TimePart>,
        labels: &TimeLabels,
        book: &FontBook,
    ) -> Result<Cadence, Diagnostic> {
        let measure = |text: &str| time_cadence::decision_width(book, text, &labels.font);
        let gap = measure(" ")?;
        let widths = openers_at(span, data, data, 1, fiscal_start)
            .into_iter()
            .map(|at| {
                let (y, m, d) = span[at];
                let band = domain
                    .buckets
                    .iter()
                    .find(|b| b.date == span[at])
                    .map_or_else(|| format!("{y:04}-{m:02}-{d:02}"), |b| b.iso.clone());
                let text = LabelUnit::Raw(part)
                    .raw_measure_text(context, &band, Some(span[at]), Some(days_from_civil(y, m, d) as f64), labels.format)
                    .map_err(diag::err_internal)?;
                Ok(measure(&text)? + gap)
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let Crowding { skip, tilt, usable_width, font_size, .. } = labels.crowding;
        let layout = generic_layout(&widths, usable_width, skip, tilt.is_some(), tilt, font_size)
            .map_err(diag::err_internal)?;
        Ok(Cadence {
            format: data,
            visibility: data,
            year_step: 1,
            parity: layout.parity,
            angle: layout.angle,
            collision: layout.collision,
        })
    }

    /// The cadence the ladder settled on; `None` over no calendar grain.
    pub fn cadence(&self) -> Option<Cadence> {
        self.grained.as_ref().map(|g| g.cadence)
    }

    /// `WARN-AXIS-LABEL-COLLISION` when every strategy was tried and the labels still collide.
    pub fn collision(&self, chart_id: &str, field: &str) -> Option<Diagnostic> {
        let count = self.parted.map_or_else(|| self.grained.as_ref()?.cadence.collision, |parted| parted.collision)?;
        Some(diag::warn_axis_label_collision(chart_id, field, count))
    }

    /// The instants ticked on an axis `length` px long: the authored interval, else d3's rung for
    /// `ceil(length / 40)` ticks. A domain of one instant ticks it, the finest interval d3 tries.
    fn instants(&self, context: &Context, length: f64) -> Result<Vec<f64>, Diagnostic> {
        // A scatter's or a bar's scale pads its domain (`Scale::domain_at`), so a tick in the pad is drawn; a line's
        // scale ticks the data's own extent.
        let (lo, hi) = match self.labels.clock.points {
            false if self.extent.0 != self.extent.1 => padded_extent(self.extent, self.labels.inset.left, length),
            _ => self.extent,
        };
        // d3's `tickInterval(s, s, 0)` is `0 / 0`, whose `every(NaN)` is null: a count of 0 ticks nothing,
        // one instant included.
        if let Some(AuthoredTickCadence::Count(0) | AuthoredTickCadence::UncappedCount(0)) = self.cadence {
            return Ok(Vec::new());
        }
        if let Some(parted) = self.parted {
            return self.part_instants(context, parted.part, length);
        }
        if lo == hi {
            return Ok(vec![lo]);
        }
        if let Some(ticks) = self.clock.as_ref().and_then(|c| c.ticks(lo, hi)) {
            return ticks.map_err(Diagnostic::refused);
        }
        let zone = ladder_zone(context, self.aware);
        let ticks = match self.cadence {
            Some(AuthoredTickCadence::Interval(interval)) => {
                interval_instants(context, interval, lo, hi, zone.as_ref())
            }
            Some(AuthoredTickCadence::Count(count) | AuthoredTickCadence::UncappedCount(count)) => {
                zone_instants(context, lo, hi, count, zone.as_ref())
            }
            None => zone_instants(context,
                lo,
                hi,
                default_tick_count(length).max(1),
                zone.as_ref(),
            ),
        };
        ticks.map_err(Diagnostic::refused)
    }

    /// Vega's ticks of a part's own scale: d3's local-time ladder over the cycle's extent, at the authored
    /// `ticks.count` or Vega-Lite's default for the part, capped by the unit's `tickMinStep`.
    fn part_instants(&self, context: &Context, part: TimePart, length: f64) -> Result<Vec<f64>, Diagnostic> {
        let (lo, hi) = self.extent;
        if lo == hi {
            return Ok(vec![lo]);
        }
        let authored = match self.cadence {
            Some(AuthoredTickCadence::Count(count) | AuthoredTickCadence::UncappedCount(count)) => Some(count),
            _ => None,
        };
        let count = authored.or_else(|| part_default_tick_count(part, length)).unwrap_or(10);
        let count = part_min_step_days(part).map_or(count, |step| count.min(crate::time_ladder::min_step_ticks(hi - lo, step)));
        zone_instants(context, lo, hi, count, None).map_err(diag::err_internal)
    }

    /// Whether the axis authors what pins its labels to their ticks and keeps end points off (`labels_unpinned`):
    /// a tick cadence, the dates a label keeps, or Vega's own labels (`labels.time_unit: none` or a part).
    pub(super) fn pinned(&self) -> bool {
        self.cadence.is_some()
            || self.expr.is_some()
            || self.labels.listed.is_some()
            || matches!(self.labels.label_unit, LabelGrain::Raw(_))
            || self.authored_angle.is_some()
    }

    /// Whether the label at `day` is one `labels.values` keeps.
    pub(super) fn is_listed(&self, day: f64) -> bool {
        crate::time_labels::is_listed(self.labels.listed, day)
    }

    /// Whether this is a line or area axis, which names points beside its ticks where a scatter's and a bar's do not.
    pub(super) fn is_line(&self) -> bool {
        self.labels.clock.points
    }

    /// The x of `day` on a plot `width` across (a tick's, where a gridline stands).
    pub fn x_of(&self, day: f64, width: f64) -> f64 {
        x_on_range(self.extent, self.labels.inset, day, width)
    }

    /// A grained label's anchor: Vega's flush read on the inset range (`flat_label_anchor`), its
    /// span left unclamped, at `labels.flush`'s threshold (none centers).
    fn range_align(&self, frac: f64, width: f64) -> Align {
        if let Some(align) = self.authored_align {
            return align;
        }
        let span = width - (self.labels.inset.left + self.labels.inset.right);
        flush_align(frac * span, span, self.labels.crowding.flush)
    }

    /// A tilted label's anchor: Vega's by the angle, its horizontal side replaced by an authored `labels.align`.
    pub(super) fn tilt_anchor(&self, angle: f64) -> (Align, Baseline) {
        let (align, baseline) = tilted_anchor(angle.rem_euclid(360.0), true);
        (self.authored_align.unwrap_or(align), baseline)
    }

    /// The axis on the plot's top edge when `above`.
    pub fn on_top(self, above: bool) -> Self {
        Self { above, ..self }
    }

    pub fn is_above(&self) -> bool {
        self.above
    }

    /// The axis' room over a plot `width` across on its top edge: the tallest visible label's first row, one font size of ink at its
    /// offset, stands above the plot and its further rows inside it (`union_label_ink`, `XEdge::Top`: `-ink.y1`).
    fn above_gutter(placed: &Placement, size: f64, width: f64) -> Insets {
        placed.labels.iter().filter(|label| label.visible).fold(Insets::ZERO, |gutter, label| Insets {
            top: gutter.top.max(Self::rise(label, size)),
            right: gutter.right.max(label.space.x2 - width),
            left: gutter.left.max(-label.space.x1),
            ..gutter
        })
    }

    /// How far a label's box reaches above its anchor's row: a flat label's first row is one font size of ink above it, a turned
    /// label's reserved `space` hangs from it ([`Self::above_space`]).
    pub(crate) fn rise(label: &PlacedLabel, size: f64) -> f64 {
        if label.angle == 0.0 { label.y + size } else { 2.0 * label.y - label.space.y1 }
    }

    /// A turned label's box as reserved over a top axis, hung from its anchor on the axis' line:
    /// the box of the
    /// anchor a top axis has (`line/layout.rs`'s `tilt_reach`, `-ink.y1`, over `tilted_temporal_label`'s
    /// `vl_x_label_anchor(angle, edge == Bottom)`), though its labels are painted on the bottom edge's anchor.
    fn above_space(&self, label: &PlacedLabel) -> Result<Bounds, Diagnostic> {
        let (align, baseline) = tilted_anchor(label.angle.rem_euclid(360.0), false);
        let align = self.authored_align.unwrap_or(align);
        let rows: Vec<&str> = label.text.split('\n').collect();
        let width = rows.iter().try_fold(0.0_f64, |widest, row| Ok::<_, Diagnostic>(widest.max(self.advance(row)?)))?;
        let across = match align {
            Align::Left => (label.x, label.x + width),
            Align::Center => (label.x - width / 2.0, label.x + width / 2.0),
            Align::Right => (label.x - width, label.x),
        };
        Ok(vega_space(across, (label.x, label.y), baseline, self.labels.font.size, rows.len(), label.angle))
    }

    /// The axis whose end labels hang `spill` px past the plot unreserved on each side ([`Self::spill`]).
    pub fn spilling(self, spill: EdgePad) -> Self {
        Self { spill, ..self }
    }

    /// The axis whose labels are hidden: they stand nowhere and the gutter keeps no row for them.
    pub fn labels_hidden(self, hidden: bool) -> Self {
        Self { hidden, ..self }
    }

    /// The axis whose labels all stand as `align` says.
    pub fn aligned(self, align: Option<Align>) -> Self {
        Self { authored_align: align, ..self }
    }

    /// The axis titled `title`, which stands below the label rows; `offset` is the axis line's distance below the plot
    /// (`ticks.offset`), which the labels hang from.
    pub fn titled(self, title: AxisTitle<'a>, offset: f64) -> Self {
        Self { title: Some((title, offset)), ..self }
    }

    /// The ticks and labels on a plot `plot` across, and the title past them (below, or above on the top edge) when the axis has one, with the room they take.
    pub fn place(&self, context: &Context, plot: Size) -> Result<Placement, Diagnostic> {
        let mut placed = self.place_labels(context, plot)?;
        if self.hidden {
            placed.labels.iter_mut().for_each(|label| label.visible = false);
            placed.gutter = Insets::ZERO;
        }
        if self.above && !self.hidden {
            for label in placed.labels.iter_mut().filter(|label| label.angle != 0.0) {
                label.space = self.above_space(label)?;
            }
            placed.gutter = Self::above_gutter(&placed, self.labels.font.size, plot.width);
        }
        let Some((title, offset)) = self.title else { return Ok(placed) };
        // The title stands past the last label row's top edge whatever the labels' angle: it is set
        // from the row
        // count alone, so a turned label's ink reaches over it.
        let size = self.labels.font.size;
        let rungs: Vec<&PlacedLabel> = placed.labels.iter().filter(|label| label.visible).collect();
        let label_baseline = if self.above {
            // Over a top axis the title clears the first label row's reach above the anchor, then its padding.
            (!rungs.is_empty()).then(|| {
                let rows = rungs.iter().map(|label| label.text.matches('\n').count() + 1).max().unwrap_or(1);
                // A line's title clears its whole block's height, though the rows hang down from the first baseline; a point plot's clears one row.
                let first = vega_baseline(-(offset + self.labels.offset), Baseline::Bottom, size);
                (first, if self.is_line() { size + (rows - 1) as f64 * crate::text::line_height(size) } else { size })
            })
        } else {
            (!rungs.is_empty()).then(|| {
                let rows = rungs.iter().map(|label| label.text.matches('\n').count() + 1).max().unwrap_or(1);
                (vega_baseline(plot.height + offset + self.labels.offset, Baseline::Top, size) + (rows - 1) as f64 * crate::text::line_height(size), size)
            })
        };
        let band = title.padding + vega_line(0.0, Baseline::Top, title.font.size).1 + crate::chrome::axis_title::extra_title_lines(title.text, title.font.size);
        placed.title = Some(place_across_title(self.book, title, plot, label_baseline, 0.0, (!self.above, title.wraps))?);
        if self.above {
            placed.gutter.top += band;
        } else {
            placed.gutter.bottom += band;
        }
        Ok(placed)
    }

    fn place_labels(&self, context: &Context, plot: Size) -> Result<Placement, Diagnostic> {
        if self.bare {
            return Ok(Placement { ticks: Vec::new(), labels: Vec::new(), gutter: Insets::ZERO, interval: false, title: None });
        }
        if self.expr.is_some() {
            return match (&self.grained, self.dropped) {
                (Some(grained), None) => self.place_on_ticks(context, grained, plot),
                _ => self.place_continuous(context, plot),
            };
        }
        match (&self.grained, self.dropped) {
            (None, _) => self.place_continuous(context, plot),
            // A scatter reads the interval axis on a dropped grain as on a grained one; a line's continuous axis
            // never does (`line/layout.rs`: `!continuous_axis`).
            (Some(grained), Some(dropped)) => {
                let interval = if self.is_line() || self.pinned() {
                    None
                } else {
                    self.place_intervals(context, grained, plot)?
                };
                match interval {
                    Some(placed) => Ok(placed),
                    None => self.place_dropped(context, grained, dropped.ladder, plot),
                }
            }
            // An authored cadence pins the labels to its ticks (`interval_labels_allowed`).
            (Some(grained), None) if self.pinned() => self.place_on_ticks(context, grained, plot),
            // An authored format turns the interval labels off (`interval_labels_allowed`).
            (Some(grained), None) if self.labels.format.is_some() || self.authored_align.is_some() => {
                self.place_on_ticks(context, grained, plot)
            }
            (Some(grained), None) => match self.place_intervals(context, grained, plot)? {
                Some(placed) => Ok(placed),
                None => self.place_on_ticks(context, grained, plot),
            },
        }
    }

    /// The labels on a continuous axis `plot` px across. A label is cut at the limit; which show is Vega's
    /// parity rule over boxes the font size tall (a second row adds the font size and two pixels), and
    /// where they are inked a box is the face's ascent plus descent tall per row (quirk class Q2d). An
    /// edge label within a pixel of the plot edge flushes to it. The gutter is the shown labels' overhang,
    /// and a stacked clock axis reserves its second row whatever shows.
    fn place_continuous(&self, context: &Context, plot: Size) -> Result<Placement, Diagnostic> {
        let TimeLabels {
            font,
            limit,
            offset,
            ..
        } = self.labels;
        let instants = self.instants(context, plot.width)?;
        let bare = match &self.clock {
            Some(clock) => self.clock_ticks(context, clock, &instants, plot.width)?,
            None => self.plain_ticks(context, &instants)?,
        };
        let height = self.ascent + self.descent;
        let boxed = |x: f64, width: f64, align: Align, height: f64| {
            let x1 = match align {
                Align::Left => x,
                Align::Center => x - width / 2.0,
                Align::Right => x - width,
            };
            Bounds {
                x1,
                y1: offset,
                x2: x1 + width,
                y2: offset + height,
            }
        };
        let upright = Font {
            weight: Some(400.0),
            italic: false,
            ..font
        };
        // A bare axis flushes on the fraction of the whole plot, not of the inset range
        // (`bare_label_anchor`).
        let angle = self.authored_angle.or(self.parted.map(|parted| parted.angle)).unwrap_or(0.0);
        let mut cut = Vec::new();
        let mut vega = Vec::new();
        let mut inks = Vec::new();
        let mut aligns = Vec::new();
        for tick in bare.iter().filter(|t| t.mark != Mark::TickOnly) {
            let rows: Vec<&str> = std::iter::once(tick.row1.as_str())
                .chain(
                    tick.row2
                        .as_deref()
                        .filter(|row| !row.is_empty() || !self.is_line()),
                )
                .collect();
            let mut text = Vec::new();
            let mut widths = Vec::new();
            let (mut ink, mut parity) = (0.0_f64, 0.0_f64);
            for row in &rows {
                text.push(
                    measure::fit::truncate(row, limit, |t| self.book.advance(t, &font)).map_err(diag::err_internal)?,
                );
                let width = self.book.run(row, &font).map_err(diag::err_internal)?.advance;
                widths.push(width.min(limit));
                ink = ink.max(width);
                // Vega's parity pass reads `measure_shaped`, the face's upright default instance whatever the
                // painted weight and style; the ink is the painted run.
                parity = parity.max(
                    self.book
                        .run(row, &upright)
                        .map_err(diag::err_internal)?
                        .advance,
                );
            }
            // A turned line label paints its first row alone, though its ink reserves every row (`line.rs`, `LineXAxisBody::Bare`).
            if angle != 0.0 && self.is_line() {
                text.truncate(1);
            }
            let x = self.x_of(tick.day, plot.width);
            let (align, baseline, ink, space) = if angle == 0.0 {
                let align = flush_align(tick.frac * plot.width, plot.width, self.labels.crowding.flush);
                // Flat labels share one top, so a second row never changes a gap between boxes.
                vega.push(boxed(x, parity.min(limit), align, font.size));
                let ink = boxed(x, ink.min(limit), align, height * rows.len() as f64);
                let space = vega_space((ink.x1, ink.x2), (x, offset), Baseline::Top, font.size, rows.len(), 0.0);
                (align, Baseline::Top, ink, space)
            } else {
                let boxes = on_ticks::tilted(self.tilt_anchor(angle), angle, x, (offset, plot.height), (font.size, height), rows.len(), (ink.min(limit), parity.min(limit)));
                vega.push(boxes.vega);
                (boxes.align, boxes.baseline, boxes.ink, boxes.space)
            };
            inks.push((ink, space));
            aligns.push((tick, x, align, baseline));
            cut.push((text.join("\n"), widths));
        }
        // A dropped grain under an authored expression keeps every label: no overlap removal is set
        // there, and
        // an authored angle skips the overlap ladder (`bare_label_layout`).
        let keeps_all = self.expr.is_some() && self.dropped.is_some_and(|dropped| !dropped.thins) || self.authored_angle.is_some() || self.parted.is_some_and(|parted| !parted.parity);
        let ends: Vec<bool> = aligns.iter().map(|(tick, ..)| tick.mark == Mark::EndPoint).collect();
        let shown = if keeps_all {
            vec![true; vega.len()]
        } else {
            thin_around_ends(&vega, &ends, self.labels.min_gap)
        };
        let labels: Vec<PlacedLabel> = aligns
            .into_iter()
            .zip(cut)
            .zip(inks)
            .zip(shown)
            .map(
                |((((tick, x, align, baseline), (text, rows)), (ink, space)), visible)| PlacedLabel {
                    text,
                    rows,
                    day: tick.day,
                    x,
                    y: offset,
                    align,
                    baseline,
                    angle,
                    visible,
                    ink,
                    space,
                    span: (tick.day, f64::INFINITY),
                },
            )
            .collect();
        let mut gutter = gutter_of(&labels, plot.width, self.spill);
        // A bare axis reserves its room for every label the parity rule keeps, listed or not.
        let labels: Vec<PlacedLabel> = labels
            .into_iter()
            .map(|label| PlacedLabel { visible: label.visible && self.is_listed(label.day), ..label })
            .collect();
        if self.clock.as_ref().is_some_and(ClockPlan::stacked) {
            let rows = vega_space((0.0, 0.0), (0.0, offset), Baseline::Top, font.size, 2, 0.0);
            gutter.bottom = gutter.bottom.max(rows.y2);
        }
        Ok(Placement {
            ticks: bare
                .iter()
                .filter(|t| !matches!(t.mark, Mark::LabelOnly | Mark::EndPoint))
                .map(|t| t.day)
                .collect(),
            labels,
            gutter,
            interval: false,
            title: None,
        })
    }

    /// d3's multi-scale text at each tick (Vega's own labels).
    fn plain_ticks(&self, context: &Context, instants: &[f64]) -> Result<Vec<Bare>, Diagnostic> {
        let (lo, hi) = self.extent;
        let locale = &context.time_locale;
        instants
            .iter()
            .enumerate()
            .map(|(index, &day)| {
                // A part's instants are its cycle's, never an aware timestamp's.
                let wall = if self.aware && self.parted.is_none() {
                    bind::time_zone::wall_day(&context.zone, day).map_err(diag::err_internal)?
                } else {
                    day
                };
                // A point plot's expression reads the tick's whole day: `datum.label` names the day's midnight and an
                // unaware `datum.value` is that midnight (`scatter_axis.rs`: `labels_on_scale`).
                let whole_day = self.expr.is_some() && !self.is_line();
                let own = match &self.labels.format {
                    Some(format) => format.text_at(context, wall),
                    None if self.parted.is_some() => part_tick_text(context, self.parted.expect("checked").part, wall).map_err(diag::err_internal)?,
                    None => {
                        let named = if whole_day { wall.floor() } else { wall };
                        d3rs::time_format::multi_format((named * MS_PER_DAY).round(), 0.0, locale).map_err(diag::err_internal)?
                    }
                };
                let text = match &self.expr {
                    Some(expr) => {
                        let valued = if whole_day && !self.aware { day.floor() } else { day };
                        crate::labels_expr::speak_instant(context, expr, valued * MS_PER_DAY, &own, index, instants.len())?
                    }
                    None => own,
                };
                Ok(Bare {
                    day,
                    frac: if lo == hi { 0.5 } else { (day - lo) / (hi - lo) },
                    row1: if self.expr.is_some() { text } else { crate::plot::time_cadence::cased(self.labels.case, &text)? },
                    row2: None,
                    mark: Mark::Both,
                })
            })
            .collect()
    }

    /// A grained axis whose labels name periods coarser than its data, unthinned: ticks on the
    /// period boundaries, each label centered between two of them over the slice of its period
    /// in view. A period clipped by the data's ends loses its label when the text plus a space does
    /// not fit its slice of `edge_width` (`interval_axis`). The periods end at the next bucket of
    /// their grain from the fiscal start, as the bucket ends do. `None`: the labels stay on
    /// their ticks (`interval_axis` returns no interval).
    fn place_intervals(
        &self, context: &Context,
        grained: &Grained,
        plot: Size,
    ) -> Result<Option<Placement>, Diagnostic> {
        let Grained {
            data,
            fiscal_start,
            cadence,
            ..
        } = *grained;
        let TimeLabels {
            font,
            limit,
            offset,
            edge_width,
            ..
        } = self.labels;
        let (lo, hi) = self.extent;
        let period = cadence.visibility;
        // A day or a week names an instant, not a span: its labels stay on their ticks.
        if cadence.thinned()
            || rank(cadence.format) < rank(TimeUnit::YearMonth)
            || rank(period) <= rank(data)
            || hi <= lo
        {
            return Ok(None);
        }
        let Some(intervals::Intervals { ticks, spans }) =
            intervals::intervals(&self.interval_frame(&|text| self.decided_width(text)), context, period, fiscal_start, edge_width, false)?
        else {
            return Ok(None);
        };
        // A label's drawn text is cut at the limit; its clip test reads the uncut decision width and
        // its ink the uncut shaped advance capped at the limit.
        let measure = |text: &str| -> Result<(String, f64, f64), Diagnostic> {
            let cut = measure::fit::truncate(text, limit, |t| self.book.advance(t, &font)).map_err(diag::err_internal)?;
            let uncut = self
                .book
                .run(text, &font)
                .map_err(diag::err_internal)?
                .advance;
            let decided = time_cadence::decision_width(self.book, text, &font)?;
            Ok((cut, uncut, decided))
        };
        let line = self.ascent + self.descent;
        let mut labels: Vec<PlacedLabel> = Vec::new();
        for intervals::Span {
            rows: (row1, row2),
            date: _,
            lo: slice_lo,
            hi: slice_hi,
        } in spans
        {
            let (row1, w1, _) = measure(&row1)?;
            let (row2, w2, _) = if row2.is_empty() {
                (row2, 0.0, 0.0)
            } else {
                measure(&row2)?
            };
            let width = w1.max(w2);
            let widths = if row2.is_empty() { vec![w1.min(limit)] } else { vec![w1.min(limit), w2.min(limit)] };
            let day = (slice_lo + slice_hi) / 2.0;
            let frac = (day - lo) / (hi - lo);
            let x = self.x_of(day, plot.width);
            let align = self.range_align(frac, plot.width);
            let width = width.min(limit);
            let x1 = match align {
                Align::Left => x,
                Align::Center => x - width / 2.0,
                Align::Right => x - width,
            };
            let rows = if row2.is_empty() { 1.0 } else { 2.0 };
            labels.push(PlacedLabel {
                text: if row2.is_empty() {
                    row1
                } else {
                    format!("{row1}\n{row2}")
                },
                day,
                x,
                y: offset,
                align,
                baseline: Baseline::Top,
                angle: 0.0,
                visible: true,
                rows: widths,
                span: (slice_lo, slice_hi),
                ink: Bounds {
                    x1,
                    y1: offset,
                    x2: x1 + width,
                    y2: offset + rows * line,
                },
                space: vega_space(
                    (x1, x1 + width),
                    (x, offset),
                    Baseline::Top,
                    font.size,
                    rows as usize,
                    0.0,
                ),
            });
        }
        let gutter = gutter_of(&labels, plot.width, self.spill);
        Ok(Some(Placement {
            ticks,
            labels,
            gutter,
            interval: true,
            title: None,
        }))
    }
}

/// How far the shown labels' ink reaches past the plot: below it and beyond each side, less what spills unreserved.
fn gutter_of(labels: &[PlacedLabel], width: f64, spill: EdgePad) -> Insets {
    labels
        .iter()
        .filter(|l| l.visible)
        .fold(Insets::ZERO, |g, l| Insets {
            top: 0.0,
            right: g.right.max(l.space.x2 - width - spill.right),
            bottom: g.bottom.max(l.space.y2),
            left: g.left.max(-l.space.x1 - spill.left),
        })
}

/// How coarse a period is (`period_rank`).
fn rank(unit: TimeUnit) -> u8 {
    match unit {
        TimeUnit::YearMonthDate => 1,
        TimeUnit::YearWeek => 2,
        TimeUnit::YearMonth => 3,
        TimeUnit::YearQuarter => 4,
        TimeUnit::Year => 5,
    }
}
