//! The value domain of a linear measure axis and the data half of its tick ladder.
//! The nice ladder and the exact bounds come from `d3rs::measure_axis::bake_ticks`,
//! the one law bind and the renderer share.

use d3rs::measure_axis::{bake_ticks, MeasureAxis};
use d3rs::scale::Continuous;
use d3rs::ticks::nice_tick_values;
use diagnostic::{diag, Diagnostic};

use crate::bound::{FixedLadder, Authored, Bounds, BoundsReason, Extent, Gutter, Invalid, Ladder, Pin, PinReason, Rung, Spelling, ValueDomain, ValueScale, Zero};

/// `ticks.count: auto`.
pub const AUTO_TICK_TARGET: usize = 6;

/// `ticks.count`, when set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Count {
    Auto,
    N(usize),
}

impl Count {
    pub(crate) fn target(self) -> usize {
        match self {
            Count::Auto => AUTO_TICK_TARGET,
            Count::N(n) => n,
        }
    }

    /// The count the author set; `auto` picks by the plot's length.
    pub(crate) fn authored(self) -> Option<usize> {
        match self {
            Count::Auto => None,
            Count::N(n) => Some(n),
        }
    }
}

/// What the axis authors and the format implies.
pub struct Axis {
    /// A bent scale (pow, sqrt, symlog) ticks and rounds as a linear one does, in the data's own
    /// space, and only draws its marks bent: `linear` carries the type through. A log scale has its
    /// own ladder ([`log`]).
    pub scale: ValueScale,
    pub zero: Zero,
    /// `scale.headroom`, 0 when unset.
    pub headroom: f64,
    /// The axis's format is a percent: headroom on values within [0, 1] stops at those bounds.
    pub percent: bool,
    pub count: Option<Count>,
    /// `scale.values`.
    pub values: Option<Vec<f64>>,
    /// `scale.domain`, in authored order (a reversed domain stays reversed).
    pub domain: Option<(f64, f64)>,
    /// `scale.include`: values joined to the data's extent before the axis fits, rounds and takes headroom.
    pub include: Vec<f64>,
    /// The format's fixed-decimal step floor; `None` when the axis is not a measure.
    pub min_step: Option<f64>,
    /// `multiples.scale: independent`.
    pub independent: bool,
    /// `scale.nice`: absent leaves the default rule, a bool forces it.
    pub nice: Option<bool>,
    /// The authored `scale.nice`. A line or area whose domain is pinned reads only `nice`; every other measure axis lets it override `nice`.
    pub authored_nice: Option<bool>,
    /// The low end an anchored ranged bar's domain fits instead of the zero its ladder reaches: the base rows' own lowest end.
    pub floor: Option<f64>,
    /// A line whose base holds no row, its scale spanning its layers' values alone: the top takes headroom as a share of the
    /// value, as the engine's empty extent does, where a base's rows zoom by their span.
    pub empty_base: bool,
    pub mark: Mark,
}

/// What draws the axis: the families disagree on when the scale rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A vertical bar without `y_start` pins `nice: false` unless the author set one.
    VerticalBar,
    /// Any other bar rounds only an unpinned, unauthored axis.
    Bar,
    /// Line and area: rounds after the pins, whatever they are.
    Plotted,
    /// A scatter's measure axis: its scale reads the pins verbatim, so only an unpinned,
    /// unauthored extent rounds, as on a bar.
    Points,
}

/// The ends a one-sided `axis_y.scale.continuous.domain` closes to (`close_open_y_domain`): the pinned end stays exact and the open one is the
/// fit the axis would have without a domain: anchored, the headroom-expanded floor under zero and the headroomed top over it; zoomed, the
/// data extreme moved out by `headroom` of the span (a percent axis over [0, 1] stops at those bounds); log, the data extreme.
pub fn close_open_ends(chart: &str, (pin, low_open): (f64, bool), values: &[f64], (anchored, log, headroom, percent): (bool, bool, f64, bool)) -> Result<Option<(f64, f64)>, Diagnostic> {
    let (Some(low), Some(high)) = (values.iter().copied().reduce(f64::min), values.iter().copied().reduce(f64::max)) else { return Ok(None) };
    let headroom = (!log).then_some(headroom);
    let capped = percent && low >= 0.0 && high <= 1.0;
    let (free_low, free_high) = if anchored && !log {
        (0f64.min(d3rs::measure_axis::apply_negative_headroom(low, headroom)), 0f64.max(d3rs::measure_axis::headroom_top(high, headroom, percent, (low, high))))
    } else {
        let reach = headroom.filter(|h| *h != 0.0).map_or(0.0, |h| h * (high - low));
        let (lo, hi) = (low - reach, high + reach);
        if capped { (lo.max(0.0), hi.min(1.0)) } else { (lo, hi) }
    };
    let fitted = if low_open { free_low } else { free_high };
    if !(if low_open { fitted < pin } else { fitted > pin }) {
        return Err(diag::err_domain_open_end_inverted(chart, if low_open { "upper" } else { "lower" }, pin, fitted, if low_open { "below" } else { "above" }));
    }
    Ok(Some(if low_open { (fitted, pin) } else { (pin, fitted) }))
}

/// The `domainMin` a zero-anchored measure scale pins (`zero_anchor_pinned_floor`): its baked ladder's
/// lowest rung, never an authored `scale.values` (a statement about tick positions, not the domain). `None` pins nothing:
/// a literal 0 would sit at the bottom of an all-negative domain.
pub fn zero_anchor_floor(authored_values: bool, ticks: &[f64]) -> Option<f64> {
    if authored_values { None } else { ticks.first().copied() }
}

/// The `(lo, hi)` a measure axis renders (`effective_measure_domain`), in this branch order:
/// an `authored` domain wins outright; else each baked pin (`floor`, `ceiling`); else a zero-anchored axis reaches zero
/// on both ends of the `data` extent; else the data's own extent. `None` when there is no data: the engine bails out even where a ceiling is baked.
pub fn effective_domain(authored: Option<(f64, f64)>, (floor, ceiling): (Option<f64>, Option<f64>), zero_anchored: bool, data: Option<(f64, f64)>) -> Option<(f64, f64)> {
    if let Some((a, b)) = authored {
        return Some((a.min(b), a.max(b)));
    }
    let (data_lo, data_hi) = data?;
    let hi = ceiling.unwrap_or(if zero_anchored { data_hi.max(0.0) } else { data_hi });
    let lo = match floor {
        Some(floor) => floor,
        None if zero_anchored => data_lo.min(0.0),
        None => data_lo,
    };
    Some((lo, hi))
}

/// Prints a ladder's rungs together: the ruler law reads the whole ladder. Given the ladder, the rungs
/// of it Vega draws (inside the baked domain's ends: its top rung is often dropped), which pick the
/// end a symbol anchors on, and whether the domain's top end is baked (an unbaked one is fitted by
/// Vega, and the ruler anchors on the magnitude extreme).
pub type RungText<'a> = &'a dyn Fn(&[f64], &[f64]) -> Vec<Spelling>;

/// The rungs of an unstacked authored ladder its ruler is read off: those inside the baked ends, or every one under an authored domain.
pub(crate) fn authored_drawn(domain: &ValueDomain, ladder: &[f64]) -> Vec<f64> {
    let bounds = domain.bounds;
    let end = |pin: Option<Pin>, niced: f64| pin.map(|pin| if bounds.reason == BoundsReason::Niced { niced } else { pin.value });
    let ends = if domain.authored.is_some() { (None, None) } else { (end(domain.min, bounds.extent.lo()), end(domain.max, bounds.extent.hi())) };
    drawn(ends, ladder)
}

/// The rungs of `ticks` inside the baked domain's `(min, max)` ends.
fn drawn((min, max): (Option<f64>, Option<f64>), ticks: &[f64]) -> Vec<f64> {
    ticks.iter().copied().filter(|tick| min.is_none_or(|lo| *tick >= lo) && max.is_none_or(|hi| *tick <= hi)).collect()
}

/// What a value axis's scale is fitted to.
pub enum Spread<'a> {
    /// Every number drawn against the axis.
    Values(&'a [f64]),
    /// A stack. `values` is every number on the measure columns (the ladder's floor and data max), `floor` the lowest end the
    /// stack reaches (`Stack::floor`), `panel_max` the folded tallest total (`None` falls back to the data max), `annotations` the
    /// annotation anchors. `flush_top` pins a zero stack's top to its tallest panel total, headroom 0 included.
    Stacked { values: &'a [f64], floor: f64, annotations: &'a [f64], panel_max: Option<f64>, flush_top: bool },
    /// A normalized bar stack.
    NormalizedBar,
    /// A normalized area stack: `authored` the pair an endpoint rail's absence keeps, `counted` the theme's tick count under layers.
    NormalizedArea { authored: Option<(f64, f64)>, counted: Option<usize> },
}

/// The one entry point of a value axis's scale: its ends, its step and the rungs it bakes over `spread`. `None` when there is
/// nothing to draw.
pub fn scale_for(axis: &Axis, spread: Spread, text: RungText) -> Result<Option<ValueDomain>, Invalid> {
    match spread {
        Spread::Values(values) => values_scale(axis, values, text),
        Spread::Stacked { values, floor, annotations, panel_max, flush_top } => stacked_scale(axis, (values, floor, annotations, panel_max, flush_top), text),
        Spread::NormalizedBar => normalized_bar(text).map(Some),
        Spread::NormalizedArea { authored, counted } => normalized_area(authored, counted).map(Some),
    }
}

/// Independent panels each own their scale and floor, and no baked ladder: layout picks the rungs by size.
#[allow(clippy::disallowed_methods, reason = "the value axis's step picker")]
fn values_scale(axis: &Axis, values: &[f64], text: RungText) -> Result<Option<ValueDomain>, Invalid> {
    if values.is_empty() && axis.independent {
        return empty_panel(axis, text).map(Some);
    }
    let included: Vec<f64>;
    let values = if axis.include.is_empty() || values.is_empty() {
        values
    } else {
        included = values.iter().chain(&axis.include).copied().collect();
        &included
    };
    let (Some(lo), Some(hi)) = (
        values.iter().copied().reduce(f64::min),
        values.iter().copied().reduce(f64::max),
    ) else {
        return Ok(None);
    };
    if matches!(axis.scale, ValueScale::Log { .. }) {
        return Err(Invalid::LogScaleLinearLadder);
    }
    let authored = authored(axis.domain)?;
    let anchored = axis.zero_anchors();
    let (ladder, min, max) = if axis.independent && axis.values.is_none() && (axis.domain.is_none() || axis.nice == Some(true)) {
        // Each panel picks its own rungs by its own length, layers sharing a panel's scale too.
        (Ladder::BySize { min_step: axis.min_step, count: None }, None, None)
    } else {
        let measure = |step| MeasureAxis {
            headroom: Some(axis.headroom),
            percent: axis.percent,
            authored_domain: axis.domain,
            authored_ladder: axis.values.clone(),
            target_count: axis.count.map(Count::target),
            step,
            min_step: axis.min_step,
        };
        let mut baked = bake_ticks(&measure(None), values, anchored);
        // An authored ladder bakes no bound, so a bar draws it from the data's top with headroom over a floor of 0
        // (`bar/domain.rs::value_domain_and_ticks`: `raw_max * (1 + headroom)`), a negative bar below it clipped.
        // A ranged bar (`Mark::Bar` off zero) keeps its fitted floor under the same headroomed top, un-niced.
        if axis.values.is_some() && matches!(axis.mark, Mark::Bar | Mark::VerticalBar) && authored.is_none() {
            if anchored && hi >= 0.0 {
                baked.domain_max = Some(hi * (1.0 + axis.headroom));
                baked.domain_min = Some(0.0);
            } else if !anchored && axis.mark == Mark::Bar {
                baked.domain_max = Some(hi * (1.0 + axis.headroom));
            }
        }
        // Where a pinned end has no unrounded baked value it keeps `None`; a rounded domain draws the rungs inside
        // its rounded ends, so the symbol anchors on the top rung Vega draws.
        if axis.empty_base && !anchored && authored.is_none() && axis.values.is_none() {
            baked.domain_max = Some(headroom_top(hi, axis.headroom, axis.percent, (lo, hi)));
            baked.domain_min = None;
            // The engine bakes the ladder an empty extent covers from zero, and draws the rungs inside the domain.
            baked.ticks = bake_ticks(&measure(None), values, true).ticks;
        }
        let max_pin = baked.domain_max.map(|value| Pin { value, reason: PinReason::Headroom });
        let min_pin = if axis.independent { None } else { baked.domain_min }.map(|value| Pin { value, reason: if anchored && lo < 0.0 && hi >= 0.0 { PinReason::FormatFloor } else { PinReason::Headroom } });
        let rounded = linear_bounds(axis, anchored, (lo, hi), authored, min_pin, max_pin)?;
        let ends = match rounded.reason {
            BoundsReason::Niced => (baked.domain_min.or(axis.floor).map(|_| rounded.extent.lo()), baked.domain_max.map(|_| rounded.extent.hi())),
            _ => (baked.domain_min.or(axis.floor), baked.domain_max),
        };
        // An independent panel owns its floor; only the authored domain reaches here.
        let min = if axis.independent { None } else { baked.domain_min };
        let mixed_sign = anchored && lo < 0.0 && hi >= 0.0;
        let min = min.map(|value| Pin {
            value,
            reason: if mixed_sign { PinReason::FormatFloor } else { PinReason::Headroom },
        });
        // A vertical bar's mixed-sign zero-anchored floor is its computed ladder's first rung
        // (`zero_anchor_domain_floor`), unless a floor was already pinned.
        let ladder_floor = (axis.mark == Mark::VerticalBar && mixed_sign && min.is_none())
            .then(|| zero_anchor_floor(axis.values.is_some(), &baked.ticks).map(|value| Pin { value, reason: PinReason::FormatFloor }))
            .flatten();
        let min = min.or(ladder_floor);
        let ladder = if let Some(authored_values) = &axis.values {
            Ladder::Authored(rungs(authored_values, ends, text))
        } else if axis.count.is_none() {
            Ladder::BySize { min_step: axis.min_step, count: None }
        } else {
            // A line or area's authored domain also ticks each end the ladder misses (`with_authored_end_ticks`,
            // `line/layout.rs: end_ticks`).
            let ladder_of = |ticks: Vec<f64>| -> Result<FixedLadder, Invalid> {
                let ticks = match axis.domain {
                    Some(domain) if axis.mark == Mark::Plotted => with_authored_end_ticks(clip_to_domain(&ticks, domain), domain.0, domain.1),
                    Some(domain) => clip_to_domain(&ticks, domain),
                    None => ticks,
                };
                // A line's zoomed floor is the data minimum, so a rung under it is not drawn: an anchored unit sits on a rung
                // Vega draws (a bar's floor is its ladder's first rung).
                let within = if axis.mark == Mark::Plotted { (Some(rounded.extent.lo()), Some(rounded.extent.hi())) } else { (None, Some(rounded.extent.hi())) };
                fixed_to(ticks, ends, within, authored.map(|a| a.extent), text)
            };
            // `auto` also bakes the ladder of every step the axis may draw at; layout picks by the plot's length.
            let by_step = match (axis.count, baked.range) {
                (Some(Count::Auto), Some((near, far))) => {
                    let steps = d3rs::ticks::candidate_steps(near, far, axis.min_step, printed_unit(axis.percent), d3rs::ticks::AXIS_K_TIER);
                    let tiling: Vec<f64> = steps.iter().copied().filter(|&step| axis.mark != Mark::Plotted || axis.domain.is_none_or(|(a, b)| tiles(step, a) && tiles(step, b))).collect();
                    let steps = if tiling.is_empty() { steps } else { tiling };
                    steps.into_iter().map(|step| Ok((step, ladder_of(d3rs::ticks::ticks_at_step(min.map_or(rounded.extent.lo(), |pin| pin.value.min(rounded.extent.lo())), baked.domain_max.map_or(rounded.extent.hi(), |end| end.max(rounded.extent.hi())), step))?))).collect::<Result<_, Invalid>>()?
                }
                _ => Vec::new(),
            };
            Ladder::Fixed(ladder_of(baked.ticks)?.with_steps(by_step))
        };
        let max = baked.domain_max.map(|value| Pin { value, reason: PinReason::Headroom });
        (ladder, min, max)
    };
    let extent = Extent::new(lo, hi)?;
    let bounds = linear_bounds(axis, anchored, (lo, hi), authored, min, max)?;
    Ok(Some(ValueDomain { scale: axis.scale, extent, zero: axis.zero, headroom: axis.headroom, authored, ladder, min, max, bounds, gutter: None }))
}

/// Whether `end` sits on a gridline of `step`: a line's authored domain ticks both its ends, so it is drawn only by a step that lands on both
/// (a set never mixes two steps).
fn tiles(step: f64, end: f64) -> bool {
    let at = end / step;
    (at - at.round()).abs() < 1e-9
}

/// The value of one printed unit on a value axis: a percent format prints a share times 100.
pub(crate) fn printed_unit(percent: bool) -> f64 {
    if percent { 0.01 } else { 1.0 }
}

/// A normalized bar stack's rungs: the quartiles the bar emitter bakes; an
/// area's normalize axis bakes the domain alone.
const NORMALIZE_QUARTILES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// A normalized bar stack's domain: exactly `[0, 1]`, flush at the top, on the quartile rungs. An authored
/// domain never reaches it (`value_domain_and_ticks` returns the unit extent before reading one).
fn normalized_bar(text: RungText) -> Result<ValueDomain, Invalid> {
    let extent = Extent::new(0.0, 1.0)?;
    Ok(ValueDomain {
        scale: ValueScale::Linear,
        extent,
        zero: Zero::Anchored,
        headroom: 0.0,
        authored: None,
        ladder: fixed(NORMALIZE_QUARTILES.to_vec(), (None, None), None, text)?,
        min: None,
        max: Some(Pin { value: 1.0, reason: PinReason::FlushTop }),
        bounds: Bounds { extent, reason: BoundsReason::Stacked },
        gutter: None,
    })
}

/// A normalized area stack's domain: `[0, 1]` where an endpoint rail pins it, whatever the author set, else the pair the author wrote
/// (`authored`; the engine bakes `[0, 1]` where none was: `layout.rs`' `authored_domain`), with no ladder baked
/// (`_CartesianTickResolution((), None)`): layout picks it by the plot's size, in whole percents, or, under
/// layers (`counted`), at an authored count.
fn normalized_area(authored: Option<(f64, f64)>, counted: Option<usize>) -> Result<ValueDomain, Invalid> {
    let (first, last) = authored.unwrap_or((0.0, 1.0));
    let extent = Extent::new(first.min(last), first.max(last))?;
    Ok(ValueDomain {
        scale: ValueScale::Linear,
        extent,
        zero: Zero::Anchored,
        headroom: 0.0,
        authored: Some(Authored {
            extent,
            reversed: first > last,
        }),
        ladder: Ladder::BySize { min_step: Some(printed_unit(true)), count: counted },
        min: None,
        max: None,
        bounds: Bounds {
            extent,
            reason: BoundsReason::Authored,
        },
        gutter: None,
    })
}

/// Whether the format's `min_step` leaves a negative floor no baked ladder: the floored ladder
/// reaches below the unfloored one, or its first step is the floor's own and a negative reach under half of it is a zero, not a row.
#[allow(clippy::disallowed_methods, reason = "the value axis's step picker")]
fn ladder_dropped(ticks: &[f64], (tick_min, tick_max, target): (f64, f64, usize), min_step: Option<f64>) -> bool {
    let Some(min_step) = min_step.filter(|_| tick_min < 0.0) else { return false };
    let unfloored = nice_tick_values(tick_min, tick_max, target, None);
    let phantom = ticks.windows(2).next().is_some_and(|w| w[1] - w[0] <= min_step && -tick_min < (w[1] - w[0]) / 2.0);
    ticks[0] < unfloored[0] || phantom
}

/// The stacked domain: zero to the headroom top of the tallest total. A floor that would push
/// a ladder rung below the data leaves the ladder to the plot's size.
#[allow(clippy::disallowed_methods, reason = "the stacked value axis's step picker")]
fn stacked_scale(axis: &Axis, (values, domain_floor, annotations, panel_max, flush_top): (&[f64], f64, &[f64], Option<f64>, bool), text: RungText) -> Result<Option<ValueDomain>, Invalid> {
    let Some(data_max) = values.iter().copied().reduce(f64::max) else {
        return Ok(None);
    };
    // `scale.include` stretches the stack's top as an annotation does, and its floor as a pile below zero does.
    let annotations: &[f64] = &annotations.iter().chain(&axis.include).copied().collect::<Vec<_>>();
    let domain_floor = axis.include.iter().copied().fold(domain_floor, f64::min);
    let tallest = annotations.iter().copied().fold(panel_max.unwrap_or(data_max), f64::max);
    let floor = values.iter().chain(annotations).copied().fold(0.0, f64::min);
    let authored_domain = authored(axis.domain)?;
    let headroomed = headroom_top(tallest, axis.headroom, axis.percent, (floor, tallest));
    let (tick_min, tick_max) = axis.domain.unwrap_or((floor, headroomed));
    let baked = |count: Count| count_ticks((tick_min, tick_max), count.target(), axis.min_step);
    let max = (flush_top && panel_max.is_some() && tallest > 0.0).then_some(Pin { value: headroomed, reason: PinReason::FlushTop });
    let stacked = match authored_domain {
        Some(authored) => Bounds { extent: authored.extent, reason: BoundsReason::Authored },
        None => {
            let top = max.map_or(tallest, |pin| pin.value);
            // An area stack whose zero is not pinned takes the engine's `nice_ends(floor, total)` floor whatever its ladder steps (`line/layout.rs`'s stacked domain); a zero-pinned one takes the baked ladder's lowest rung (`y_zero_scale`: `zero_anchor_floor`), which rounds below the pile, and the data's floor where no ladder is baked.
            let area_floor = axis.mark == Mark::Plotted && flush_top && axis.values.is_none() && domain_floor < 0.0;
            let low = match (area_floor, axis.zero == Zero::Pinned(true), axis.count) {
                (false, ..) => domain_floor,
                (true, false, _) => nice_ends(domain_floor, tallest).0,
                (true, true, Some(count)) => {
                    let ticks = baked(count);
                    // A ladder the format's step drops bakes no rung to pin the floor to.
                    let dropped = ladder_dropped(&ticks, (tick_min, tick_max, count.target()), axis.min_step);
                    ticks.first().copied().filter(|_| !dropped).unwrap_or(domain_floor)
                }
                (true, true, None) => domain_floor,
            };
            Bounds { extent: Extent::new(low, top)?, reason: BoundsReason::Stacked }
        }
    };
    // A stack whose own extent is already d3-nice stays a stack's bounds: its baked ladder's rungs past them still size the gutter.
    let niced = nice_bounds(stacked, axis.nice == Some(true))?;
    let bounds = if niced.extent == stacked.extent { stacked } else { niced };
    let domain = |ladder| -> Result<Option<ValueDomain>, Invalid> {
        Ok(Some(ValueDomain {
            scale: axis.scale,
            extent: Extent::new(domain_floor, tallest)?,
            zero: Zero::Anchored,
            headroom: axis.headroom,
            authored: authored_domain,
            ladder,
            min: None,
            max,
            bounds,
            // A zero area stack's baked top stays at its tallest total under an authored domain, and only the rungs up to it size the right axis's gutter.
            gutter: match (authored_domain, max) {
                (Some(authored), Some(pin)) if axis.mark == Mark::Plotted => Some(Gutter { bounds: Extent::new(authored.extent.lo().min(pin.value), pin.value)?, rungs: None }),
                _ => None,
            },
        }))
    };
    if let Some(authored_values) = &axis.values {
        return domain(Ladder::Authored(rungs(authored_values, (None, None), text)));
    }
    let Some(count) = axis.count else {
        return domain(Ladder::BySize { min_step: axis.min_step, count: None });
    };
    if axis.independent && axis.domain.is_none() {
        return domain(Ladder::None);
    }
    let ticks = baked(count);
    if axis.domain.is_some() {
        return domain(fixed(clip_to_domain(&ticks, (tick_min, tick_max)), (None, None), authored_domain.map(|a| a.extent), text)?);
    }
    if ladder_dropped(&ticks, (tick_min, tick_max, count.target()), axis.min_step) {
        return domain(Ladder::BySize { min_step: axis.min_step, count: None });
    }
    // The ruler's anchor is the last rung drawn: a flush-pinned top drops the rungs past the pin (`max`), and an area's pile is
    // drawn up to its bounds, so the baked ladder's rungs past them are spelled but not drawn.
    // A zero-pinned bar's pile pins its floor to the baked ladder's lowest rung (`zero_anchor_domain_floor`).
    let floor_pin = (axis.zero == Zero::Pinned(true) && domain_floor < 0.0).then(|| ticks.first().map(|value| Pin { value: *value, reason: PinReason::FormatFloor })).flatten();
    // A pile niced past its flush pin draws the rungs the nice domain reaches, so the ruler's anchor is the last of them.
    let drawn_top = max.map(|pin| pin.value.max(bounds.extent.hi()));
    // A bar's pile bakes no domain max into its tick resolution (`bar.py`: `_CartesianTickResolution(tick_values, None, None)`), so its ruler
    // anchors on the whole ladder's magnitude extreme, where an area's is baked; the rungs it paints are the ones inside its domain, a
    // pile's floor included.
    let ladder_of = |ticks: Vec<f64>| fixed_to(ticks, (None, drawn_top), ((axis.mark != Mark::Plotted).then(|| bounds.extent.lo()), (!flush_top).then(|| bounds.extent.hi())), None, text);
    // `auto` also bakes the ladder of every step the axis may draw at; layout picks by the plot's length.
    let by_step = match axis.count {
        Some(Count::Auto) => step_ladders((tick_min, tick_max), axis, ladder_of)?,
        _ => Vec::new(),
    };
    let pinned = domain(Ladder::Fixed(ladder_of(ticks)?.with_steps(by_step)))?;
    Ok(pinned.map(|domain| ValueDomain { min: floor_pin, ..domain }))
}

/// The ticks an authored `ticks.count` draws over `range`: the step picker's at that count.
#[allow(clippy::disallowed_methods, reason = "the value axis's step picker at an authored count")]
pub fn count_ticks((lo, hi): (f64, f64), count: usize, min_step: Option<f64>) -> Vec<f64> {
    nice_tick_values(lo, hi, count, min_step)
}

/// Every step an `auto` axis over `range` may draw at, each with the ladder `ladder_of` makes of its multiples across
/// `range`: layout picks one by the plot's length (`FixedLadder::at_length`). Ticks on authored ends are the caller's.
#[allow(clippy::disallowed_methods, reason = "the value axis's step picker")]
pub fn step_ladders((lo, hi): (f64, f64), axis: &Axis, ladder_of: impl Fn(Vec<f64>) -> Result<FixedLadder, Invalid>) -> Result<Vec<(f64, FixedLadder)>, Invalid> {
    d3rs::ticks::candidate_steps(lo, hi, axis.min_step, printed_unit(axis.percent), d3rs::ticks::AXIS_K_TIER)
        .into_iter()
        .map(|step| Ok((step, ladder_of(d3rs::ticks::ticks_at_step(lo, hi, step))?)))
        .collect()
}

/// An independent panel whose rows hold no value: Vega widens its zero-span domain one unit each way and
/// ticks the lone `0` at mid-height.
fn empty_panel(axis: &Axis, text: RungText) -> Result<ValueDomain, Invalid> {
    let bounds = Extent::new(-1.0, 1.0)?;
    let ladder = fixed(vec![0.0], (None, None), Some(bounds), text)?;
    Ok(ValueDomain {
        scale: axis.scale,
        extent: Extent::new(0.0, 0.0)?,
        zero: axis.zero,
        headroom: axis.headroom,
        authored: None,
        ladder,
        min: None,
        max: None,
        bounds: Bounds { extent: bounds, reason: BoundsReason::Empty },
        gutter: None,
    })
}

/// A pin stands as is. A bar or a scatter rounds only an unpinned, unauthored extent (zero
/// included when anchored), and a vertical bar not even that; line and area round after the
/// pins. An authored `scale.nice` overrides either way and rounds a pinned, authored
/// or stacked extent outward. A flat unpinned extent cannot round, so it takes headroom.
fn linear_bounds(
    axis: &Axis,
    anchored: bool,
    (lo, hi): (f64, f64),
    authored: Option<Authored>,
    min: Option<Pin>,
    max: Option<Pin>,
) -> Result<Bounds, Invalid> {
    let (near, far) = if anchored { (axis.floor.unwrap_or(lo.min(0.0)), hi.max(0.0)) } else { (lo, hi) };
    let pinned = min.is_some() || max.is_some();
    let flat = !pinned && authored.is_none() && axis.mark == Mark::Plotted && far <= near;
    let base = match authored {
        Some(authored) => Bounds { extent: authored.extent, reason: BoundsReason::Authored },
        None if pinned => Bounds {
            extent: Extent::new(min.map_or(near, |pin| pin.value), max.map_or(far, |pin| pin.value))?,
            reason: BoundsReason::Pinned,
        },
        None if flat => Bounds {
            extent: Extent::new(near, headroom_top(far, axis.headroom, axis.percent, (near, far)).max(near))?,
            reason: BoundsReason::Fitted,
        },
        None => Bounds { extent: Extent::new(near, far)?, reason: BoundsReason::Fitted },
    };
    let default = authored.is_none()
        && match axis.mark {
            Mark::VerticalBar => false,
            Mark::Bar | Mark::Points => !pinned,
            // An independent panel's zero-anchored extent stands as it is (`zero: true, nice: false`).
            Mark::Plotted => !flat && !(axis.independent && anchored),
        };
    let pinned_plot = axis.mark == Mark::Plotted && pinned && authored.is_none();
    // A line's or area's authored ladder bakes no bound, and an unbounded domain is niced whichever way the axis sits
    // (`resolve_measure_domain`) unless `scale.nice` is authored false, save the zoomed leaf with no `ticks.count`, which keeps the raw extent.
    let ladder_nices = axis.values.is_some() && !pinned && authored.is_none() && axis.mark == Mark::Plotted && (axis.count.is_some() || anchored);
    // A zero-anchored extent with no `ticks.count` and no pin bakes no domain bound, so Vega nices it on every leaf, a single series' included (D1,
    // `docs/laws-line-area.md`): the `apply_nice == false` arm is only a baked bound's.
    let unbaked_nices = axis.mark == Mark::Plotted && !pinned && authored.is_none() && axis.count.is_none() && anchored && !axis.independent && axis.values.is_none();
    let forced = if ladder_nices { Some(axis.authored_nice != Some(false)) } else if unbaked_nices { axis.authored_nice } else if pinned_plot { axis.nice } else { axis.authored_nice.or(axis.nice) };
    nice_bounds(base, forced.unwrap_or(default))
}

/// The domain of a continuous x over the pair `raw` (an authored pair verbatim, else the data's extent), as a
/// scatter and a line read it (`LinearX::domain_at`): zero joined when `zero`, `pad` applied to the pair, then
/// rounded out by d3's nice at 10 when `nice`. A reversed pair nices as its own mirror; `fit` (a scatter's
/// data-fit domain, `Some((tick_count, min_step))`) rounds clear of the data instead. A line insets its pixel
/// range rather than padding its domain, so it passes the identity for `pad`.
pub fn continuous_x(raw: (f64, f64), zero: bool, nice: bool, fit: Option<(usize, Option<f64>)>, pad: impl FnOnce((f64, f64)) -> (f64, f64)) -> (f64, f64) {
    let (lo, hi) = if zero { (raw.0.min(0.0), raw.1.max(0.0)) } else { raw };
    let (lo, hi) = pad((lo, hi));
    if !nice || lo.is_nan() || hi.is_nan() {
        (lo, hi)
    } else if lo > hi {
        let (nice_hi, nice_lo) = nice_ends(hi, lo);
        (nice_lo, nice_hi)
    } else if let Some((tick_count, min_step)) = fit {
        nice_clear_of_data(lo, hi, raw, tick_count, min_step)
    } else {
        nice_ends(lo, hi)
    }
}

/// A data-fit domain rounded out to the axis's own tick boundaries at `tick_count`, then one
/// tick step further past a non-zero end a data value still lands on: a dot on the plot edge
/// reads as clipped, unless the edge is zero. A step past zero stops at zero. An axis that draws
/// no tick (a count below 1) fits at d3's default count of 10, where its own step is infinite.
#[allow(clippy::disallowed_methods, reason = "the value axis's end picker")]
pub fn nice_clear_of_data(lo: f64, hi: f64, (data_lo, data_hi): (f64, f64), tick_count: usize, min_step: Option<f64>) -> (f64, f64) {
    let tick_count = if tick_count == 0 { 10 } else { tick_count };
    let (nice_lo, nice_hi) = d3rs::ticks::d3_nice(lo, hi, tick_count);
    if nice_hi <= nice_lo {
        return (nice_lo, nice_hi);
    }
    let count = d3rs::ticks::vega_tick_count(nice_lo, nice_hi, tick_count, min_step);
    let step = d3rs::ticks::d3_tick_step(nice_lo, nice_hi, count);
    // Rounded as the rungs are, or a rung landing on the stepped end falls outside it.
    let clamp_to_zero = |from: f64, to: f64| if from.signum() == to.signum() { d3rs::ticks::round10(to) } else { 0.0 };
    (
        if data_lo == nice_lo && nice_lo != 0.0 { clamp_to_zero(nice_lo, nice_lo - step) } else { nice_lo },
        if data_hi == nice_hi && nice_hi != 0.0 { clamp_to_zero(nice_hi, nice_hi + step) } else { nice_hi },
    )
}

/// `(lo, hi)` rounded outward by d3's nice at its default count of 10, whatever the axis's tick count: how every value
/// axis that rounds its ends rounds them.
#[allow(clippy::disallowed_methods, reason = "the value axis's end picker")]
pub fn nice_ends(lo: f64, hi: f64) -> (f64, f64) {
    d3rs::ticks::d3_nice(lo, hi, 10)
}

/// `bounds` rounded outward by [`nice_ends`].
pub(crate) fn nice_bounds(bounds: Bounds, nice: bool) -> Result<Bounds, Invalid> {
    if !nice {
        return Ok(bounds);
    }
    let (lo, hi) = nice_ends(bounds.extent.lo(), bounds.extent.hi());
    Ok(Bounds { extent: Extent::new(lo, hi)?, reason: BoundsReason::Niced })
}

impl Axis {
    /// `pin is True or (pin is None and data >= 0)`, already folded into the verdict.
    fn zero_anchors(&self) -> bool {
        matches!(self.zero, Zero::Anchored | Zero::Pinned(true))
    }
}

/// What an axis authors beyond its domain that shapes a log ladder: `scale.nice`, the authored `scale.values` (the rungs Vega's
/// `validTicks` keeps inside the domain, every label kept: `noSkip`).
pub struct LogShape<'a> {
    pub nice: Option<bool>,
    pub rungs: Option<&'a [f64]>,
    /// An authored `scale.padding` and the plot length it is pixels of: the pair widens by it before any rounding (`LogAxis::new`).
    pub pad: Option<(f64, f64)>,
}

/// The domain of a log axis over `values` at `base`, with the rungs Vega draws on it. The engine
/// bakes no ladder for a log axis, so there are no pins and no headroom: the bounds are the authored
/// pair verbatim (a descending one keeps its direction; `nice: true` rounds it out), else the data extent (as is under `nice: false`) rounded out to powers
/// of the base (`LogAxis::new`). The rungs are d3's
/// loggish ticks (or the authored `rungs` inside the bounds) over those bounds at `count` (`scale.ticks(count)`), all printed
/// together by `text`; layout picks which show by cadence unless the values are authored. The caller
/// has refused non-positive values.
pub fn log(base: f64, count: usize, values: &[f64], authored_domain: Option<(f64, f64)>, shape: LogShape<'_>, text: RungText) -> Result<Option<ValueDomain>, Invalid> {
    let LogShape { nice, rungs: authored_rungs, pad } = shape;
    let (Some(lo), Some(hi)) = (
        values.iter().copied().reduce(f64::min),
        values.iter().copied().reduce(f64::max),
    ) else {
        return Ok(None);
    };
    let scale = ValueScale::Log { base };
    let extent = Extent::new(lo, hi)?;
    let authored = authored(authored_domain)?;
    let niced = |pair: [f64; 2]| -> Result<Extent, Invalid> {
        let niced = Continuous::new(scale.transform(), pair, [0.0, 1.0]).nice(0).domain;
        Extent::new(niced[0], niced[1])
    };
    let widened = |lo: f64, hi: f64| match pad {
        Some((pad, length)) => d3rs::zoom::pad_domain((lo, hi), length, pad, scale.transform()),
        None => (lo, hi),
    };
    let bounds = match authored {
        Some(authored) => {
            let (lo, hi) = widened(authored.extent.lo(), authored.extent.hi());
            if nice == Some(true) {
                Bounds { extent: niced([lo, hi])?, reason: BoundsReason::Niced }
            } else {
                Bounds { extent: Extent::new(lo, hi)?, reason: BoundsReason::Authored }
            }
        }
        None => {
            let (lo, hi) = widened(lo, hi);
            if nice == Some(false) {
                Bounds { extent: Extent::new(lo, hi)?, reason: BoundsReason::Fitted }
            } else {
                Bounds { extent: niced([lo, hi])?, reason: BoundsReason::Niced }
            }
        }
    };
    let reversed = matches!(authored, Some(Authored { reversed: true, .. }));
    let (start, stop) = if reversed { (bounds.extent.hi(), bounds.extent.lo()) } else { (bounds.extent.lo(), bounds.extent.hi()) };
    let ticks = Continuous::new(scale.transform(), [start, stop], [0.0, 1.0]);
    let values_at = match authored_rungs {
        Some(rungs) => {
            let (lo, hi) = (start.min(stop), start.max(stop));
            let eps = (hi - lo) * 1e-9;
            let mut kept: Vec<f64> = rungs.iter().copied().filter(|v| *v >= lo - eps && *v <= hi + eps).collect();
            if reversed {
                kept.reverse();
            }
            kept
        }
        None => ticks.ticks(count),
    };
    let rungs = values_at.iter().zip(text(&values_at, &values_at)).map(|(&value, text)| Rung::spelled(value, text)).collect();
    Ok(Some(ValueDomain { scale, extent, zero: Zero::Free, headroom: 0.0, authored, ladder: Ladder::Log { rungs, cadence: authored_rungs.is_none() }, min: None, max: None, bounds, gutter: None }))
}

/// A log area with no authored domain draws on the data extent plus the positive
/// annotation values.
pub fn log_area_domain(data: &[f64], annotations: &[f64]) -> Result<Option<Extent>, Invalid> {
    let all: Vec<f64> = data.iter().copied().chain(annotations.iter().copied().filter(|v| *v > 0.0)).collect();
    match (all.iter().copied().reduce(f64::min), all.iter().copied().reduce(f64::max)) {
        (Some(lo), Some(hi)) => Extent::new(lo, hi).map(Some),
        _ => Ok(None),
    }
}

/// An authored `scale.domain` with its direction kept.
pub fn authored(domain: Option<(f64, f64)>) -> Result<Option<Authored>, Invalid> {
    domain
        .map(|(a, b)| Ok(Authored { extent: Extent::new(a.min(b), a.max(b))?, reversed: a > b }))
        .transpose()
}

/// Rungs on the ladder `ticks`, printed together.
pub(crate) fn fixed(ticks: Vec<f64>, ends: (Option<f64>, Option<f64>), authored: Option<Extent>, text: RungText) -> Result<Ladder, Invalid> {
    fixed_to(ticks, ends, (None, None), authored, text).map(Ladder::Fixed)
}

/// [`fixed`] for a ladder with rungs past the domain: the rungs outside `drawn_within` are spelled but not drawn, so a ruler
/// or an anchored symbol sits on the rung Vega draws.
pub(crate) fn fixed_to(ticks: Vec<f64>, ends: (Option<f64>, Option<f64>), drawn_within: (Option<f64>, Option<f64>), authored: Option<Extent>, text: RungText) -> Result<FixedLadder, Invalid> {
    let bounds = match authored {
        Some(authored) => authored,
        None => {
            let lo = ticks.iter().copied().reduce(f64::min).unwrap_or(f64::NAN);
            let hi = ticks.iter().copied().reduce(f64::max).unwrap_or(f64::NAN);
            Extent::new(lo, hi)?
        }
    };
    let baked: Vec<Rung> = ticks.iter().zip(text(&ticks, &ticks)).map(|(&value, spelling)| Rung::spelled(value, spelling)).collect();
    Ok(crate::bound::FixedLadder::new(rungs_to(&ticks, ends, drawn_within, text), bounds)?.with_baked(baked))
}

pub(crate) fn rungs(values: &[f64], ends: (Option<f64>, Option<f64>), text: RungText) -> Vec<Rung> {
    rungs_to(values, ends, (None, None), text)
}

fn rungs_to(values: &[f64], ends: (Option<f64>, Option<f64>), (drawn_from, drawn_to): (Option<f64>, Option<f64>), text: RungText) -> Vec<Rung> {
    let mut shown = drawn(ends, values);
    if let Some(lo) = drawn_from {
        let slack = (lo.abs() + 1.0) * 1e-9;
        shown.retain(|tick| *tick >= lo - slack);
    }
    if let Some(hi) = drawn_to {
        let slack = (hi.abs() + 1.0) * 1e-9;
        shown.retain(|tick| *tick <= hi + slack);
    }
    let texts = text(values, &shown);
    assert_eq!(texts.len(), values.len(), "rung text must name every rung");
    values.iter().zip(texts).map(|(&value, spelling)| Rung::spelled(value, spelling)).collect()
}

/// An end tick closer than this fraction of the domain span to a neighboring tick
/// is dropped: the two labels would collide.
const END_TICK_MIN_GAP: f64 = 0.08;

/// The ticks an authored domain `(a, b)` draws: the scale's own ticks plus a tick at
/// each authored end that is not already one, so a `[20, 1]` rank axis shows both 1
/// and 20. An end within `END_TICK_MIN_GAP` of the span from a neighboring tick stays
/// unlabeled. The result runs in the domain's direction (d3 hands a descending
/// domain's ticks back reversed). A line or an area draws these (`Mark::Plotted`).
pub fn with_authored_end_ticks(ticks: Vec<f64>, a: f64, b: f64) -> Vec<f64> {
    let span = (b - a).abs();
    let eps = span * 1e-9;
    let mut out = ticks;
    for end in [a, b] {
        let gap = out.iter().map(|t| (t - end).abs()).fold(f64::INFINITY, f64::min);
        if gap > eps && gap >= span * END_TICK_MIN_GAP {
            out.push(end);
        }
    }
    out.sort_by(|x, y| if a <= b { x.total_cmp(y) } else { y.total_cmp(x) });
    out
}

/// Rungs inside the authored domain plus both authored ends. A nice ladder rounds
/// outward, so an end that is not a rung joins only when it sits on the step's
/// magnitude grid (a finer end would print rounded), and an interior rung within half
/// a step of an added end goes.
pub(crate) fn clip_to_domain(ticks: &[f64], authored: (f64, f64)) -> Vec<f64> {
    let (lo, hi) = (authored.0.min(authored.1), authored.0.max(authored.1));
    let inside: Vec<f64> = ticks.iter().copied().filter(|t| lo <= *t && *t <= hi).collect();
    if inside.len() < 2 {
        return inside;
    }
    let step = inside.windows(2).filter(|w| w[0] != w[1]).map(|w| (w[1] - w[0]).abs()).fold(f64::INFINITY, f64::min);
    let unit = 10f64.powf(step.log10().floor());
    let ends: Vec<f64> = [lo, hi]
        .into_iter()
        .filter(|e| !inside.contains(e) && (e / unit - (e / unit).round()).abs() < 1e-9)
        .collect();
    let mut merged: Vec<f64> = inside
        .into_iter()
        .filter(|t| ends.iter().all(|e| (t - e).abs() >= step / 2.0))
        .chain(ends.iter().copied())
        .collect();
    merged.sort_by(f64::total_cmp);
    if authored.0 > authored.1 {
        merged.reverse();
    }
    merged
}

/// The topmost value `headroom` buys above a positive total.
pub fn headroom_top(total: f64, headroom: f64, percent: bool, data: (f64, f64)) -> f64 {
    d3rs::measure_axis::headroom_top(total, Some(headroom), percent, data)
}

/// What set one end of a value axis's scale. The record a render keeps of every value axis names it, so a test can hold
/// each end to the scale law clause it should follow (`docs/laws-line-area.md` § The scale law's owners and record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// A zero end: zero kept, or the top of a zero-kept all-negative axis.
    Zero,
    /// A dropped zero's low end: the smallest value less headroom of the data's spread.
    Mirror,
    /// The extreme plus headroom.
    Headroom,
    /// A stack's tallest total plus headroom.
    StackTop,
    /// A percent axis's headroom stopped at 100%.
    PercentCap,
    /// An end of data spanning zero: its extreme plus headroom.
    SpansZero,
    /// `scale.domain`.
    Authored,
    /// A normalized stack's 0 or 100%.
    NormalizedStack,
    /// An axis with no value.
    Empty,
    /// Equal values, zero dropped: the value padded by its own size.
    AllEqual,
    /// d3's nice at count 10.
    Niced,
    /// d3's nice at the tick count, a step past a value on the edge (`nice_clear_of_data`).
    ClearOfData,
    /// The data's own extreme.
    Data,
    /// The first rung of the baked ladder.
    FirstRung,
    /// A log axis rounded out to powers of its base.
    LogPower,
}

impl End {
    /// The scale law's clause this rule is; `None` for a rule the law does not have.
    pub fn clause(self) -> Option<u8> {
        Some(match self {
            End::Zero => 14,
            End::Mirror => 15,
            End::Headroom => 16,
            End::StackTop => 17,
            End::PercentCap => 18,
            End::SpansZero => 19,
            End::Authored => 22,
            End::NormalizedStack => 23,
            End::Empty => 24,
            End::AllEqual => 20,
            End::Niced | End::ClearOfData | End::Data | End::FirstRung | End::LogPower => return None,
        })
    }
}

/// What picked a value axis's step: the ladder that draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepBy {
    /// The cover ladder bind bakes at `ticks.count` (`d3rs::measure_axis::bake_ticks`).
    Baked,
    /// The step picker's, by the plot's length or at an authored count, over the domain layout settles (`Ladder::BySize`, `Ladder::Counted`).
    BySize,
    /// A normalized stack's quartiles.
    Quartiles,
    /// `scale.values`.
    Authored,
    /// A log axis's mantissa ladder.
    Log,
    /// Calendar ticks, or none.
    Unticked,
}

impl StepBy {
    /// The scale law's clause this picker is; `None` for one the law does not have.
    pub fn clause(self) -> Option<u8> {
        match self {
            StepBy::Baked => Some(4),
            StepBy::BySize => Some(4),
            StepBy::Log => Some(11),
            StepBy::Quartiles | StepBy::Authored | StepBy::Unticked => None,
        }
    }
}

/// The rules that set a value axis's two ends and its step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decided {
    pub low: End,
    pub high: End,
    pub step: StepBy,
}

/// The rules behind `domain`'s scale ends and its ladder, read from what its owners recorded: the bounds' reason and the pin each end took.
pub fn decided(domain: &ValueDomain) -> Decided {
    let (lo, hi) = (domain.bounds.extent.lo(), domain.bounds.extent.hi());
    let data = domain.extent;
    let anchored = matches!(domain.zero, Zero::Anchored | Zero::Pinned(true));
    let spans = data.lo() < 0.0 && data.hi() >= 0.0;
    let quartiles = matches!(&domain.ladder, Ladder::Fixed(fixed) if fixed.rungs().iter().map(|rung| rung.value).eq(NORMALIZE_QUARTILES));
    let unpinned = |value: f64, extreme: f64| match domain.bounds.reason {
        BoundsReason::Authored => End::Authored,
        BoundsReason::Empty | BoundsReason::Unfed => End::Empty,
        _ if value == 0.0 && anchored => End::Zero,
        BoundsReason::Niced | BoundsReason::LayerNiced if matches!(domain.scale, ValueScale::Log { .. }) => End::LogPower,
        BoundsReason::Niced | BoundsReason::LayerNiced => End::Niced,
        BoundsReason::ClearOfData => End::ClearOfData,
        BoundsReason::Fitted | BoundsReason::Pinned | BoundsReason::Stacked if value == extreme => End::Data,
        BoundsReason::Fitted | BoundsReason::Pinned | BoundsReason::Stacked => End::Headroom,
    };
    let pinned = |pin: Option<Pin>, value: f64| pin.filter(|pin| pin.value == value && !matches!(domain.bounds.reason, BoundsReason::Authored | BoundsReason::Niced | BoundsReason::LayerNiced));
    let low = match pinned(domain.min, lo) {
        Some(_) if spans && !quartiles => End::SpansZero,
        Some(Pin { reason: PinReason::FormatFloor, .. }) => End::FirstRung,
        Some(_) if quartiles => End::NormalizedStack,
        Some(_) if spans => End::SpansZero,
        Some(_) if anchored => End::Headroom,
        Some(_) if lo == 0.0 => End::PercentCap,
        Some(_) => End::Mirror,
        None => unpinned(lo, data.lo()),
    };
    let high = match pinned(domain.max, hi) {
        _ if hi == 0.0 && anchored && domain.bounds.reason != BoundsReason::Authored => End::Zero,
        Some(_) if quartiles => End::NormalizedStack,
        Some(Pin { reason: PinReason::FormatFloor, .. }) => End::FirstRung,
        Some(_) if hi == 1.0 && data.lo() >= 0.0 && d3rs::measure_axis::apply_headroom(data.hi(), Some(domain.headroom)) > 1.0 => End::PercentCap,
        Some(_) if domain.bounds.reason == BoundsReason::Stacked => End::StackTop,
        Some(_) if spans => End::SpansZero,
        Some(_) => End::Headroom,
        None => unpinned(hi, data.hi()),
    };
    let equal = data.lo() == data.hi() && data.lo() != 0.0 && !anchored && matches!(domain.bounds.reason, BoundsReason::Fitted | BoundsReason::Pinned);
    let (low, high) = if equal { (End::AllEqual, End::AllEqual) } else { (low, high) };
    let step = match &domain.ladder {
        Ladder::Authored(_) => StepBy::Authored,
        Ladder::Fixed(_) if quartiles => StepBy::Quartiles,
        Ladder::Fixed(_) => StepBy::Baked,
        Ladder::BySize { .. } | Ladder::Counted(_) => StepBy::BySize,
        Ladder::Log { .. } => StepBy::Log,
        Ladder::Dates { .. } | Ladder::None => StepBy::Unticked,
    };
    Decided { low, high, step }
}

/// Which axis of a log chart the data refuses.
#[derive(Debug, Clone, Copy)]
pub enum Side {
    X,
    Y,
}

/// Any value `<= 0` on a log axis refuses; every value is scanned. `field` is the
/// column the values came from (a layer's own column for a layer).
pub fn require_positive(chart_id: &str, side: Side, field: &str, values: &[f64]) -> Result<(), Diagnostic> {
    if values.iter().all(|v| *v > 0.0 || v.is_nan()) {
        return Ok(());
    }
    Err(match side {
        Side::X => diag::err_log_scale_requires_positive_x_data(chart_id, field),
        Side::Y => diag::err_log_scale_requires_positive_data(chart_id, field),
    })
}

/// Any size value `<= 0` under `style.size.type: log` refuses; a log domain is undefined there.
pub fn require_positive_size(chart_id: &str, field: &str, values: &[f64]) -> Result<(), Diagnostic> {
    if values.iter().all(|v| *v > 0.0 || v.is_nan()) {
        return Ok(());
    }
    Err(diag::err_log_size_scale_requires_positive_data(chart_id, field))
}

/// Whether `error` is one of the compile errors the engine raises for an axis scale (`require_positive`,
/// `refuse_log`, `cartesian::refuse_scale`, and the measure axis's `ticks.step`): the chart's own error card, which the rest of the board
/// draws beside.
pub fn is_scale_error(error: &Diagnostic) -> bool {
    [
        diagnostic::codes::ERR_LOG_SCALE_REQUIRES_POSITIVE_DATA.id,
        diagnostic::codes::ERR_LOG_SCALE_REQUIRES_POSITIVE_X_DATA.id,
        diagnostic::codes::ERR_LOG_SIZE_SCALE_REQUIRES_POSITIVE_DATA.id,
        diagnostic::codes::ERR_BAR_LOG_SCALE_NOT_SUPPORTED.id,
        diagnostic::codes::ERR_HISTOGRAM_LOG_SCALE_NOT_SUPPORTED.id,
        diagnostic::codes::ERR_SCALE_TYPE_SCATTER_ONLY.id,
        diagnostic::codes::ERR_AREA_STACKED_LOG_SCALE_NOT_SUPPORTED.id,
        diagnostic::codes::ERR_AREA_LOG_SCALE_INDEPENDENT_MULTIPLES.id,
        diagnostic::codes::ERR_TICKS_COUNT_REQUIRES_NON_LOG_SCALE.id,
        diagnostic::codes::ERR_AXIS_DOMAIN_NOT_NUMBERS.id,
        diagnostic::codes::ERR_TICKS_INTERVAL_MEASURE_AXIS.id,
        diagnostic::codes::ERR_DOMAIN_OPEN_END_UNSUPPORTED.id,
        diagnostic::codes::ERR_DOMAIN_OPEN_END_INVERTED.id,
        diagnostic::codes::ERR_DOMAIN_OPEN_END_INDEPENDENT_SCALE.id,
    ]
    .contains(&error.code)
}

/// What a family cannot do on a log axis.
#[derive(Debug, Clone, Copy)]
pub enum LogUse<'a> {
    Bar,
    /// `stack` is the resolved mode, `"none"` when unstacked.
    Area { stack: &'a str, independent: bool, authored_domain: bool },
    Other,
}

/// Refusals of a log measure axis in the order the engine raises them. A concrete
/// `ticks.count` refuses everywhere; `auto` does not.
pub fn refuse_log(chart_id: &str, family: LogUse, count: Option<Count>) -> Result<(), Diagnostic> {
    match family {
        LogUse::Bar => return Err(diag::err_bar_log_scale_not_supported(chart_id)),
        LogUse::Area { stack, .. } if stack != "none" => {
            return Err(diag::err_area_stacked_log_scale_not_supported(chart_id, stack))
        }
        LogUse::Area { independent: true, authored_domain: false, .. } => {
            return Err(diag::err_area_log_scale_independent_multiples(chart_id))
        }
        _ => {}
    }
    match count {
        Some(Count::N(_)) => Err(diag::err_ticks_count_requires_non_log_scale(chart_id)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_stepped_off_the_data_lands_on_the_step_without_float_noise() {
        assert_eq!(nice_clear_of_data(0.2, 0.4, (0.2, 0.4), 5, None), (0.15, 0.45));
    }

    /// The engine's branch order: authored, baked pins, zero, the data.
    #[test]
    fn the_effective_domain_reads_the_recorded_branches_in_order() {
        let data = Some((3.0, 9.0));
        assert_eq!(effective_domain(Some((8.0, 2.0)), (Some(1.0), Some(5.0)), true, data), Some((2.0, 8.0)));
        assert_eq!(effective_domain(None, (Some(1.0), Some(5.0)), true, data), Some((1.0, 5.0)));
        assert_eq!(effective_domain(None, (None, None), true, data), Some((0.0, 9.0)));
        assert_eq!(effective_domain(None, (None, None), true, Some((-9.0, -3.0))), Some((-9.0, 0.0)));
        assert_eq!(effective_domain(None, (None, None), false, data), Some((3.0, 9.0)));
        assert_eq!(effective_domain(None, (None, Some(5.0)), false, None), None);
    }

    fn digits(values: &[f64], _drawn: &[f64]) -> Vec<Spelling> {
        values.iter().map(|v| Spelling::plain(v.to_string())).collect()
    }

    fn linear(axis: &Axis, values: &[f64], text: RungText) -> Result<Option<ValueDomain>, Invalid> {
        scale_for(axis, Spread::Values(values), text)
    }

    fn axis(zero: Zero) -> Axis {
        Axis { scale: ValueScale::Linear, zero, headroom: 0.0, percent: false, count: None, values: None, domain: None, include: Vec::new(), min_step: None, independent: false, nice: None, authored_nice: None, floor: None, empty_base: false, mark: Mark::Bar }
    }

    fn rung_values(domain: &ValueDomain) -> Vec<f64> {
        match &domain.ladder {
            Ladder::Fixed(fixed) => fixed.rungs().iter().map(|r| r.value).collect(),
            other => panic!("not a fixed ladder: {other:?}"),
        }
    }

    #[test]
    fn an_included_value_stretches_the_axis_and_data_beyond_it_still_does() {
        let plain = Axis { count: Some(Count::Auto), headroom: 0.1, ..axis(Zero::Free) };
        let top = |axis: &Axis, values: &[f64]| linear(axis, values, &digits).unwrap().unwrap().bounds.extent.hi();
        let kept = Axis { include: vec![500.0], ..plain };
        assert!(top(&kept, &[100.0, 200.0]) >= 500.0, "an included value past the data stays in view");
        assert!(top(&kept, &[100.0, 900.0]) >= 900.0, "data past an included value still grows the axis");
    }

    #[test]
    fn a_set_count_fixes_a_nice_ladder_with_headroom_on_the_anchored_top() {
        let axis = Axis { count: Some(Count::N(6)), headroom: 0.1, ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(rung_values(&domain), [0.0, 25.0, 50.0, 75.0, 100.0, 125.0]);
        assert_eq!((domain.min, domain.max), (None, Some(Pin { value: 92.0 * 1.1, reason: PinReason::Headroom })));
        assert_eq!((domain.extent.lo(), domain.extent.hi()), (3.0, 92.0));
    }

    #[test]
    fn auto_is_six_and_a_zoomed_axis_gets_span_headroom() {
        let axis = Axis { count: Some(Count::Auto), headroom: 0.1, ..axis(Zero::Free) };
        let domain = linear(&axis, &[100.0, 200.0], &digits).unwrap().unwrap();
        assert_eq!((domain.min.map(|p| p.value), domain.max.map(|p| p.value)), (Some(90.0), Some(210.0)));
        assert_eq!(rung_values(&domain), [75.0, 100.0, 125.0, 150.0, 175.0, 200.0, 225.0]);
    }

    #[test]
    fn a_percent_zoomed_axis_stops_headroom_at_the_unit_bounds() {
        let axis = Axis { count: Some(Count::Auto), headroom: 0.08, percent: true, mark: Mark::Plotted, ..axis(Zero::Free) };
        let domain = linear(&axis, &[0.38, 0.7, 1.0], &digits).unwrap().unwrap();
        assert_eq!(domain.max.map(|p| p.value), Some(1.0));
        assert_eq!(domain.min.map(|p| p.value), Some(0.38 - 0.08 * 0.62));
        let low = linear(&axis, &[0.02, 0.5], &digits).unwrap().unwrap();
        assert_eq!(low.min.map(|p| p.value), Some(0.0));
        assert_eq!(low.max.map(|p| p.value), Some(0.5 + 0.08 * 0.48));
    }

    #[test]
    fn a_percent_axis_past_the_unit_bounds_or_not_a_percent_keeps_headroom() {
        let axis = Axis { count: Some(Count::Auto), headroom: 0.1, percent: true, ..axis(Zero::Free) };
        let over = linear(&axis, &[0.4, 1.2], &digits).unwrap().unwrap();
        assert_eq!(over.max.map(|p| p.value), Some(1.2 + 0.1 * 0.8));
        let plain = Axis { percent: false, ..axis };
        let domain = linear(&plain, &[0.4, 1.0], &digits).unwrap().unwrap();
        assert_eq!(domain.max.map(|p| p.value), Some(1.0 + 0.1 * 0.6));
    }

    #[test]
    fn a_percent_anchored_top_stops_at_100() {
        let axis = Axis { count: Some(Count::Auto), headroom: 0.08, percent: true, ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[0.4, 1.0], &digits).unwrap().unwrap();
        assert_eq!(domain.max.map(|p| p.value), Some(1.0));
        let below = linear(&axis, &[0.4, 0.5], &digits).unwrap().unwrap();
        assert_eq!(below.max.map(|p| p.value), Some(0.5 * 1.08));
    }

    #[test]
    fn auto_count_bakes_the_target_ladder_and_an_absent_count_bakes_none() {
        let auto = Axis { count: Some(Count::Auto), ..axis(Zero::Anchored) };
        let explicit = Axis { count: Some(Count::N(AUTO_TICK_TARGET)), ..axis(Zero::Anchored) };
        let absent = axis(Zero::Anchored);
        let ladder = |axis: &Axis| linear(axis, &[1.0, 95.0], &digits).unwrap().unwrap().ladder;
        let (Ladder::Fixed(auto), Ladder::Fixed(explicit)) = (ladder(&auto), ladder(&explicit)) else { panic!("a set count bakes a ladder") };
        assert_eq!(auto.rungs(), explicit.rungs());
        // `auto` also bakes the ladder of every step; layout picks by the plot's length. A count the author set stands at every length.
        let at = |length| auto.at_length(length, (0.0, 102.6), d3rs::ticks::VERTICAL).rungs().iter().map(|rung| rung.value).collect::<Vec<_>>();
        assert!(!auto.steps().is_empty());
        assert_eq!(at(300.0), vec![0.0, 25.0, 50.0, 75.0, 100.0]);
        assert_eq!(at(160.0), vec![0.0, 50.0, 100.0]);
        assert_eq!(explicit.at_length(300.0, (0.0, 102.6), d3rs::ticks::VERTICAL), &explicit);
        assert_eq!(ladder(&absent), Ladder::BySize { min_step: None, count: None });
    }

    #[test]
    fn an_unset_count_is_by_size_and_authored_values_pass_verbatim() {
        let by_size = Axis { min_step: Some(1.0), ..axis(Zero::Anchored) };
        let domain = linear(&by_size, &[1.0, 5.0], &digits).unwrap().unwrap();
        assert_eq!(domain.ladder, Ladder::BySize { min_step: Some(1.0), count: None });
        let authored = Axis { values: Some(vec![25.0, 50.0, 100.0]), ..axis(Zero::Anchored) };
        let domain = linear(&authored, &[1.0, 5.0], &digits).unwrap().unwrap();
        assert_eq!(rung_values_authored(&domain), [25.0, 50.0, 100.0]);
        // A bar pins the ladder's axis from 0 to the data's top with headroom (none here), whatever the rungs say.
        assert_eq!((domain.min.map(|pin| pin.value), domain.max.map(|pin| pin.value)), (Some(0.0), Some(5.0)));
    }

    fn rung_values_authored(domain: &ValueDomain) -> Vec<f64> {
        match &domain.ladder {
            Ladder::Authored(rungs) => rungs.iter().map(|r| r.value).collect(),
            other => panic!("not authored: {other:?}"),
        }
    }

    #[test]
    fn independent_multiples_pin_nothing_and_ladder_by_size_unless_a_domain_is_authored() {
        let independent = Axis { count: Some(Count::N(5)), independent: true, ..axis(Zero::Anchored) };
        let domain = linear(&independent, &[1.0, 5.0], &digits).unwrap().unwrap();
        assert_eq!(domain.ladder, Ladder::BySize { min_step: None, count: None });
        assert_eq!((domain.min, domain.max), (None, None));
        let authored = Axis { domain: Some((0.0, 10.0)), ..independent };
        let domain = linear(&authored, &[1.0, 5.0], &digits).unwrap().unwrap();
        assert_eq!(rung_values(&domain), [0.0, 5.0, 10.0]);
    }

    #[test]
    fn an_authored_domain_clips_the_ladder_and_ticks_its_ends() {
        assert_eq!(clip_to_domain(&[0.0, 5.0, 10.0, 15.0, 20.0, 25.0], (1.0, 20.0)), [1.0, 5.0, 10.0, 15.0, 20.0]);
        assert_eq!(clip_to_domain(&[0.0, 5.0, 10.0], (10.5, 0.0)), [10.0, 5.0, 0.0]);
        assert_eq!(clip_to_domain(&[0.0, 5.0, 10.0, 15.0], (4.0, 11.0)), [4.0, 11.0]);
    }

    #[test]
    fn an_all_negative_anchored_axis_pins_its_data_floor() {
        let axis = Axis { count: Some(Count::N(5)), headroom: 0.1, ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[-100.0, -20.0], &digits).unwrap().unwrap();
        assert_eq!(domain.min, Some(Pin { value: -110.00000000000001, reason: PinReason::Headroom }));
        assert_eq!(domain.max, None);
    }

    #[test]
    fn a_reversed_authored_domain_stays_reversed() {
        let axis = Axis { count: Some(Count::N(5)), domain: Some((10.0, 0.0)), ..axis(Zero::Free) };
        let domain = linear(&axis, &[1.0, 5.0], &digits).unwrap().unwrap();
        let authored = domain.authored.unwrap();
        assert_eq!((authored.extent.lo(), authored.extent.hi(), authored.reversed), (0.0, 10.0, true));
        assert_eq!(rung_values(&domain), [10.0, 5.0, 0.0]);
    }

    #[test]
    fn a_mixed_sign_format_floor_names_its_reason() {
        let axis = Axis { count: Some(Count::N(8)), min_step: Some(10.0), ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[-3.0, 25.0], &digits).unwrap().unwrap();
        assert_eq!(domain.min, Some(Pin { value: -3.0, reason: PinReason::FormatFloor }));
    }

    fn bounds(domain: &ValueDomain) -> (f64, f64, BoundsReason) {
        (domain.bounds.extent.lo(), domain.bounds.extent.hi(), domain.bounds.reason)
    }

    #[test]
    fn an_unpinned_axis_without_headroom_nices_its_extent_at_count_ten() {
        let axis = axis(Zero::Anchored);
        let domain = linear(&axis, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 100.0, BoundsReason::Niced));
        let zoomed = Axis { zero: Zero::Free, ..axis };
        let domain = linear(&zoomed, &[103.0, 192.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (100.0, 200.0, BoundsReason::Niced));
    }

    #[test]
    fn an_axis_with_headroom_ends_on_its_extreme_plus_it_whatever_its_ladder() {
        let axis = Axis { headroom: 0.08, ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 99.36000000000001, BoundsReason::Pinned));
    }

    #[test]
    fn a_vertical_bar_over_mixed_signs_ends_past_each_extreme_by_the_spans_headroom() {
        let bar = Axis { mark: Mark::VerticalBar, count: Some(Count::Auto), headroom: 0.08, ..axis(Zero::Anchored) };
        let domain = linear(&bar, &[-5.0, 40.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (-8.6, 43.6, BoundsReason::Pinned));
        let positive = linear(&bar, &[5.0, 40.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&positive), (0.0, 43.2, BoundsReason::Pinned));
    }

    #[test]
    fn a_vertical_bar_fits_its_extent_instead_of_nicing() {
        let bar = Axis { mark: Mark::VerticalBar, ..axis(Zero::Anchored) };
        let domain = linear(&bar, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 92.0, BoundsReason::Fitted));
        let horizontal = Axis { mark: Mark::Bar, ..bar };
        let domain = linear(&horizontal, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 100.0, BoundsReason::Niced));
    }

    #[test]
    fn line_and_area_round_after_the_pins_and_a_scatter_keeps_them() {
        let line = Axis { mark: Mark::Plotted, headroom: 0.08, count: Some(Count::Auto), ..axis(Zero::Free) };
        let domain = linear(&line, &[20000.0, 40000.0], &digits).unwrap().unwrap();
        assert_eq!(domain.min.map(|p| p.value), Some(18400.0));
        let expected = nice_ends(18400.0, 41600.0);
        assert_eq!(bounds(&domain), (expected.0, expected.1, BoundsReason::Niced));
        for mark in [Mark::Bar, Mark::Points] {
            let pinned = Axis { mark, values: None, include: Vec::new(), ..line };
            let domain = linear(&pinned, &[20000.0, 40000.0], &digits).unwrap().unwrap();
            assert_eq!(bounds(&domain), (18400.0, 41600.0, BoundsReason::Pinned));
        }
    }

    #[test]
    fn an_anchored_ranged_bar_fits_its_floor_to_the_floor_it_is_given() {
        let ranged = Axis { mark: Mark::Bar, count: Some(Count::N(5)), floor: Some(50.0), ..axis(Zero::Anchored) };
        let domain = linear(&ranged, &[0.0, 50.0, 130.0], &digits).unwrap().unwrap();
        assert_eq!(domain.bounds.extent.lo(), 50.0);
        assert!(domain.min.is_none(), "a floor the rows fit is no baked pin: a layer's baseline still stands outside the domain");
        let anchored = Axis { floor: None, ..ranged };
        assert_eq!(linear(&anchored, &[0.0, 50.0, 130.0], &digits).unwrap().unwrap().bounds.extent.lo(), 0.0);
    }

    #[test]
    fn a_flat_unpinned_line_takes_headroom_instead_of_rounding() {
        let line = Axis { mark: Mark::Plotted, headroom: 0.08, nice: Some(false), ..axis(Zero::Free) };
        let domain = linear(&line, &[120.0, 120.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (120.0 - 120.0 * 0.08, 120.0 + 120.0 * 0.08, BoundsReason::Pinned));
    }

    #[test]
    fn an_authored_nice_overrides_the_default_either_way() {
        let off = Axis { nice: Some(false), ..axis(Zero::Anchored) };
        let domain = linear(&off, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 92.0, BoundsReason::Fitted));
        let pinned = Axis { nice: Some(true), headroom: 0.08, count: Some(Count::N(5)), mark: Mark::VerticalBar, ..axis(Zero::Anchored) };
        let domain = linear(&pinned, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 100.0, BoundsReason::Niced));
        let authored = Axis { nice: Some(true), domain: Some((0.0, 3654.0)), ..axis(Zero::Anchored) };
        let domain = linear(&authored, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 4000.0, BoundsReason::Niced));
    }

    #[test]
    fn a_pinned_end_is_not_niced() {
        let axis = Axis { headroom: 0.08, count: Some(Count::N(5)), ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 92.0 * 1.08, BoundsReason::Pinned));
    }

    #[test]
    fn an_authored_domain_is_not_niced() {
        let axis = Axis { domain: Some((90.0, 3.5)), ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (3.5, 90.0, BoundsReason::Authored));
    }

    fn log_rungs(domain: &ValueDomain) -> Vec<(f64, String)> {
        match &domain.ladder {
            Ladder::Log { rungs, .. } => rungs.iter().map(|r| (r.value, r.text.clone())).collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_log_axis_nices_to_powers_and_spells_every_tick_for_layout_to_pick_from() {
        let domain = log(10.0, 10, &[3.0, 920.0], None, LogShape { nice: None, rungs: None, pad: None }, &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (1.0, 1000.0, BoundsReason::Niced));
        assert_eq!(domain.scale, ValueScale::Log { base: 10.0 });
        // Under three decades every mantissa ticks and every tick has its text.
        let rungs = log_rungs(&domain);
        assert_eq!(rungs.len(), 28);
        assert!(rungs.iter().all(|(value, text)| *text == value.to_string()));
        assert!(matches!(domain.ladder, Ladder::Log { cadence: true, .. }));
    }

    #[test]
    fn a_log_axis_with_authored_values_has_no_cadence() {
        let rungs = [10.0, 30.0, 100.0];
        let domain = log(10.0, 10, &[3.0, 920.0], None, LogShape { nice: None, rungs: Some(&rungs), pad: None }, &digits).unwrap().unwrap();
        assert_eq!(log_rungs(&domain).len(), 3);
        assert!(matches!(domain.ladder, Ladder::Log { cadence: false, .. }));
    }

    #[test]
    fn an_authored_log_domain_stands_and_keeps_its_direction() {
        let domain = log(10.0, 10, &[7.0, 300.0], Some((500.0, 5.0)), LogShape { nice: None, rungs: None, pad: None }, &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (5.0, 500.0, BoundsReason::Authored));
        let rungs = log_rungs(&domain);
        assert_eq!((rungs.first().unwrap().0, rungs.last().unwrap().0), (500.0, 5.0));
    }

    #[test]
    fn a_log_axis_over_a_base_ticks_its_powers() {
        let domain = log(2.0, 10, &[4.0, 7000.0], None, LogShape { nice: None, rungs: None, pad: None }, &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (4.0, 8192.0, BoundsReason::Niced));
        let values: Vec<f64> = log_rungs(&domain).iter().map(|r| r.0).collect();
        assert_eq!(values, [4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0, 4096.0, 8192.0]);
    }

    #[test]
    fn a_log_axis_with_nice_false_keeps_the_data_extent_and_nice_true_rounds_an_authored_pair() {
        let shape = |nice| LogShape { nice, rungs: None, pad: None };
        let exact = log(10.0, 10, &[3.0, 920.0], None, shape(Some(false)), &digits).unwrap().unwrap();
        assert_eq!(bounds(&exact), (3.0, 920.0, BoundsReason::Fitted));
        let rounded = log(10.0, 10, &[5.0, 50.0], Some((3.0, 300.0)), shape(Some(true)), &digits).unwrap().unwrap();
        assert_eq!(bounds(&rounded), (1.0, 1000.0, BoundsReason::Niced));
        let kept = log(10.0, 10, &[5.0, 50.0], Some((3.0, 300.0)), shape(None), &digits).unwrap().unwrap();
        assert_eq!(bounds(&kept), (3.0, 300.0, BoundsReason::Authored));
    }

    #[test]
    fn authored_values_are_the_rungs_inside_the_domain_all_labeled_and_reversed_with_a_descending_pair() {
        let rungs = [10.0, 30.0, 100.0, 300.0, 1000.0, 3000.0];
        let shape = LogShape { nice: None, rungs: Some(&rungs), pad: None };
        let domain = log(10.0, 10, &[10.0, 2000.0], Some((10.0, 1000.0)), shape, &digits).unwrap().unwrap();
        assert_eq!(log_rungs(&domain).iter().map(|r| r.0).collect::<Vec<_>>(), [10.0, 30.0, 100.0, 300.0, 1000.0]);
        let shape = LogShape { nice: None, rungs: Some(&rungs), pad: None };
        let flipped = log(10.0, 10, &[10.0, 2000.0], Some((1000.0, 10.0)), shape, &digits).unwrap().unwrap();
        assert_eq!(log_rungs(&flipped).iter().map(|r| r.0).collect::<Vec<_>>(), [1000.0, 300.0, 100.0, 30.0, 10.0]);
    }

    #[test]
    fn a_log_scale_has_no_linear_ladder() {
        let axis = Axis { scale: ValueScale::Log { base: 10.0 }, ..axis(Zero::Free) };
        assert_eq!(linear(&axis, &[1.0, 10.0], &digits), Err(Invalid::LogScaleLinearLadder));
    }

    #[test]
    fn a_bent_scale_ticks_and_rounds_as_a_linear_one() {
        let linear_domain = linear(&Axis { count: Some(Count::N(5)), ..axis(Zero::Free) }, &[3000.0, 6000.0], &digits).unwrap().unwrap();
        let sqrt = Axis { scale: ValueScale::Sqrt, count: Some(Count::N(5)), ..axis(Zero::Free) };
        let bent = linear(&sqrt, &[3000.0, 6000.0], &digits).unwrap().unwrap();
        assert_eq!(bent, ValueDomain { scale: ValueScale::Sqrt, ..linear_domain });
    }

    #[test]
    fn no_values_have_no_domain() {
        assert!(linear(&axis(Zero::Anchored), &[], &digits).unwrap().is_none());
    }

    #[test]
    fn log_refuses_by_name_and_scans_every_value() {
        let mut values = vec![1.0; 10_000];
        values.push(0.0);
        let refused = require_positive("c", Side::Y, "rev", &values).unwrap_err();
        assert_eq!(refused.code, "ERR-LOG-SCALE-REQUIRES-POSITIVE-DATA");
        let refused = require_positive("c", Side::X, "w", &[-1.0]).unwrap_err();
        assert_eq!(refused.code, "ERR-LOG-SCALE-REQUIRES-POSITIVE-X-DATA");
        assert!(require_positive("c", Side::Y, "rev", &[0.5, 2.0]).is_ok());
    }

    #[test]
    fn log_family_refusals_in_the_recorded_order() {
        let code = |family, count| refuse_log("c", family, count).unwrap_err().code.to_string();
        assert_eq!(code(LogUse::Bar, None), "ERR-BAR-LOG-SCALE-NOT-SUPPORTED");
        let area = |stack, independent, authored_domain| LogUse::Area { stack, independent, authored_domain };
        assert_eq!(code(area("zero", true, false), None), "ERR-AREA-STACKED-LOG-SCALE-NOT-SUPPORTED");
        assert_eq!(code(area("none", true, false), None), "ERR-AREA-LOG-SCALE-INDEPENDENT-MULTIPLES");
        assert_eq!(code(LogUse::Other, Some(Count::N(5))), "ERR-TICKS-COUNT-REQUIRES-NON-LOG-SCALE");
        assert!(refuse_log("c", area("none", true, true), Some(Count::Auto)).is_ok());
    }

    fn ends(domain: &ValueDomain) -> (End, End) {
        let decided = decided(domain);
        (decided.low, decided.high)
    }

    #[test]
    fn each_end_names_the_rule_that_set_it() {
        let niced = linear(&Axis { headroom: 0.08, ..axis(Zero::Anchored) }, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&niced), (End::Zero, End::Headroom));
        let pinned = linear(&Axis { headroom: 0.08, count: Some(Count::N(5)), ..axis(Zero::Anchored) }, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&pinned), (End::Zero, End::Headroom));
        let zoomed = linear(&Axis { count: Some(Count::Auto), headroom: 0.1, ..axis(Zero::Free) }, &[100.0, 200.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&zoomed), (End::Mirror, End::Headroom));
        let percent = linear(&Axis { count: Some(Count::Auto), headroom: 0.08, percent: true, ..axis(Zero::Anchored) }, &[0.4, 1.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&percent), (End::Zero, End::PercentCap));
        let negative = linear(&Axis { count: Some(Count::N(5)), headroom: 0.1, ..axis(Zero::Anchored) }, &[-100.0, -20.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&negative), (End::Headroom, End::Zero));
        let mixed = linear(&Axis { count: Some(Count::Auto), headroom: 0.08, mark: Mark::VerticalBar, ..axis(Zero::Anchored) }, &[-5.0, 40.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&mixed), (End::SpansZero, End::SpansZero));
        let authored = linear(&Axis { domain: Some((90.0, 3.5)), ..axis(Zero::Anchored) }, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&authored), (End::Authored, End::Authored));
        let authored_to_zero = linear(&Axis { domain: Some((-10.0, 0.0)), ..axis(Zero::Anchored) }, &[-8.0, -2.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&authored_to_zero), (End::Authored, End::Authored));
        let fitted = linear(&Axis { nice: Some(false), ..axis(Zero::Free) }, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(ends(&fitted), (End::Data, End::Data));
        let logged = log(10.0, 10, &[3.0, 920.0], None, LogShape { nice: None, rungs: None, pad: None }, &digits).unwrap().unwrap();
        assert_eq!(ends(&logged), (End::LogPower, End::LogPower));
    }

    #[test]
    fn a_rule_names_the_law_clause_it_implements_and_a_legacy_rule_none() {
        assert_eq!([End::Zero, End::Mirror, End::Headroom, End::StackTop, End::PercentCap, End::SpansZero, End::Authored, End::NormalizedStack, End::Empty, End::AllEqual].map(End::clause), [14, 15, 16, 17, 18, 19, 22, 23, 24, 20].map(Some));
        assert_eq!([End::Niced, End::ClearOfData, End::Data, End::FirstRung, End::LogPower].map(End::clause), [None; 5]);
        assert_eq!([StepBy::Log, StepBy::BySize].map(StepBy::clause), [Some(11), Some(4)]);
        assert_eq!([StepBy::Baked, StepBy::BySize, StepBy::Quartiles, StepBy::Authored].map(StepBy::clause), [Some(4), Some(4), None, None]);
    }

    #[test]
    fn the_step_is_named_by_the_ladder_that_draws_it() {
        let baked = linear(&Axis { count: Some(Count::Auto), ..axis(Zero::Anchored) }, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(decided(&baked).step, StepBy::Baked);
        let sized = linear(&axis(Zero::Anchored), &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(decided(&sized).step, StepBy::BySize);
    }

    #[test]
    fn a_log_area_draws_on_the_data_and_positive_annotations() {
        let extent = log_area_domain(&[2.0, 50.0], &[-1.0, 100.0]).unwrap().unwrap();
        assert_eq!((extent.lo(), extent.hi()), (2.0, 100.0));
    }
}

#[cfg(test)]
mod end_tick_tests {
    use super::*;

    #[test]
    fn a_rank_domain_gains_its_missing_end() {
        assert_eq!(with_authored_end_ticks(vec![20.0, 15.0, 10.0, 5.0], 20.0, 1.0), [20.0, 15.0, 10.0, 5.0, 1.0]);
    }

    #[test]
    fn an_end_that_is_already_a_tick_is_not_repeated() {
        assert_eq!(with_authored_end_ticks(vec![0.0, 1000.0, 2000.0, 3000.0, 4000.0], 0.0, 4000.0), [0.0, 1000.0, 2000.0, 3000.0, 4000.0]);
    }

    #[test]
    fn an_end_crowding_a_neighbor_stays_unlabeled() {
        // 490 sits 10 from the 500 tick, 0.3% of the span: a collision, so no tick.
        assert_eq!(with_authored_end_ticks(vec![500.0, 1000.0, 4000.0], 490.0, 4000.0), [500.0, 1000.0, 4000.0]);
        // 20 from 3 is far enough on a span of 19.
        assert_eq!(with_authored_end_ticks(vec![5.0], 1.0, 20.0), [1.0, 5.0, 20.0]);
    }

    #[test]
    fn the_minimum_spacing_is_a_fraction_of_the_span() {
        // Span 100: an end 8 away from its neighbor is the closest that still gets a tick.
        assert_eq!(with_authored_end_ticks(vec![8.0, 50.0, 100.0], 0.0, 100.0), [0.0, 8.0, 50.0, 100.0]);
        assert_eq!(with_authored_end_ticks(vec![7.9, 50.0, 100.0], 0.0, 100.0), [7.9, 50.0, 100.0]);
    }
}

#[cfg(test)]
mod stacked_tests {
    use super::*;

    fn digits(values: &[f64], _drawn: &[f64]) -> Vec<Spelling> {
        values.iter().map(|v| Spelling::plain(v.to_string())).collect()
    }

    fn axis() -> Axis {
        Axis { scale: ValueScale::Linear, zero: Zero::Anchored, headroom: 0.0, percent: false, count: Some(Count::N(5)), values: None, domain: None, include: Vec::new(), min_step: None, independent: false, nice: None, authored_nice: None, floor: None, empty_base: false, mark: Mark::Bar }
    }

    fn linear(axis: &Axis, values: &[f64], floor: f64, annotations: &[f64], panel_max: Option<f64>, flush_top: bool, text: RungText) -> Result<Option<ValueDomain>, Invalid> {
        scale_for(axis, Spread::Stacked { values, floor, annotations, panel_max, flush_top }, text)
    }

    fn rungs(domain: &ValueDomain) -> Vec<f64> {
        match &domain.ladder {
            Ladder::Fixed(fixed) => fixed.rungs().iter().map(|r| r.value).collect(),
            other => panic!("not fixed: {other:?}"),
        }
    }

    #[test]
    fn a_stacked_axis_of_any_mark_keeps_two_lines_under_the_floor() {
        let at = |mark| {
            let axis = Axis { count: Some(Count::Auto), mark, ..axis() };
            let Ladder::Fixed(fixed) = linear(&axis, &[3.0, 40.0, 20.0], 0.0, &[], Some(60.0), false, &digits).unwrap().unwrap().ladder else { panic!("auto bakes a ladder") };
            fixed.at_length(30.0, (0.0, 60.0), d3rs::ticks::VERTICAL).rungs().len()
        };
        assert!(at(Mark::Plotted) >= 2 && at(Mark::Bar) >= 2, "an area and a bar both draw 0 and one more");
    }

    #[test]
    fn a_normalized_stack_is_the_unit_extent_on_quartile_rungs() {
        let domain = scale_for(&axis(), Spread::NormalizedBar, &digits).unwrap().unwrap();
        assert_eq!((domain.bounds.extent.lo(), domain.bounds.extent.hi()), (0.0, 1.0));
        assert_eq!(domain.max, Some(Pin { value: 1.0, reason: PinReason::FlushTop }));
        assert_eq!(rungs(&domain), NORMALIZE_QUARTILES);
    }

    #[test]
    fn the_ladder_spans_zero_to_the_headroom_top_of_the_tallest_total() {
        let axis = Axis { headroom: 0.1, ..axis() };
        let domain = linear(&axis, &[3.0, 4.0, 2.0], 0.0, &[], Some(95.0), false, &digits).unwrap().unwrap();
        assert_eq!(rungs(&domain), [0.0, 25.0, 50.0, 75.0, 100.0, 125.0]);
        assert_eq!((domain.extent.lo(), domain.extent.hi()), (0.0, 95.0));
    }

    #[test]
    fn a_zero_area_stack_rounds_its_negative_floor_against_its_raw_tallest_total() {
        // The engine nices the floor against the stacked total (`domain_col_total`), before headroom grows the top past a d3 step.
        let axis = Axis { headroom: 0.08, mark: Mark::Plotted, ..axis() };
        let domain = linear(&axis, &[64.0], -5.0, &[], Some(64.0), true, &digits).unwrap().unwrap();
        assert_eq!(domain.bounds.extent.lo(), -5.0);
    }

    #[test]
    fn the_ruler_anchors_a_stacked_ladder_on_its_last_drawn_rung() {
        // The rungs above a flush-pinned top are not drawn: the ruler paints over the drawn rungs, so the
        // magnitude word sits on the last of them (`100K`, not a dropped `150K`).
        let axis = Axis { headroom: 0.1, ..axis() };
        let seen = std::cell::RefCell::new(None);
        let text = |ticks: &[f64], drawn: &[f64]| {
            *seen.borrow_mut() = Some((ticks.to_vec(), drawn.to_vec()));
            digits(ticks, drawn)
        };
        let domain = linear(&axis, &[3.0, 4.0, 2.0], 0.0, &[], Some(95.0), true, &text).unwrap().unwrap();
        assert!(domain.max.is_some_and(|pin| pin.value < 125.0), "the pin sits below the top rung");
        let (ticks, drawn) = seen.into_inner().unwrap();
        assert_eq!(ticks, [0.0, 25.0, 50.0, 75.0, 100.0, 125.0]);
        assert_eq!(drawn, [0.0, 25.0, 50.0, 75.0, 100.0]);
    }

    #[test]
    fn a_percent_stack_totalling_100_stops_headroom_at_100() {
        let axis = Axis { headroom: 0.1, percent: true, ..axis() };
        let domain = linear(&axis, &[0.6, 0.4], 0.0, &[], Some(1.0), true, &digits).unwrap().unwrap();
        assert_eq!(domain.max.map(|p| p.value), Some(1.0));
        assert_eq!(*rungs(&domain).last().unwrap(), 1.0);
        let over = linear(&axis, &[0.6, 0.6], 0.0, &[], Some(1.2), true, &digits).unwrap().unwrap();
        assert_eq!(over.max.map(|p| p.value), Some(1.2 * 1.1));
    }

    #[test]
    fn a_stack_is_not_niced() {
        let domain = linear(&axis(), &[3.0, 4.0, 2.0], 0.0, &[], Some(95.0), false, &digits).unwrap().unwrap();
        assert_eq!((domain.bounds.extent.lo(), domain.bounds.extent.hi()), (0.0, 95.0));
        assert_eq!(domain.bounds.reason, BoundsReason::Stacked);
        let pinned = linear(&Axis { headroom: 0.1, ..axis() }, &[3.0], 0.0, &[], Some(95.0), true, &digits).unwrap().unwrap();
        assert_eq!(pinned.bounds.extent.hi(), 95.0 * 1.1);
    }

    #[test]
    fn a_zero_pinned_pile_with_a_negative_floor_pins_it_to_the_ladders_lowest_rung() {
        let pinned = Axis { zero: Zero::Pinned(true), ..axis() };
        let domain = linear(&pinned, &[1200.0, 800.0, -300.0], -300.0, &[], Some(2000.0), false, &digits).unwrap().unwrap();
        let rungs = rungs(&domain);
        assert_eq!(domain.min, Some(Pin { value: -500.0, reason: PinReason::FormatFloor }), "{rungs:?}");
        let free = linear(&axis(), &[1200.0, 800.0, -300.0], -300.0, &[], Some(2000.0), false, &digits).unwrap().unwrap();
        assert_eq!(free.min, None);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "pins the floor to the picker's own lowest rung")]
    fn a_zero_pinned_area_stack_floors_at_the_ladders_lowest_rung() {
        let area = Axis { mark: Mark::Plotted, ..axis() };
        let pinned = Axis { zero: Zero::Pinned(true), mark: Mark::Plotted, ..axis() };
        let (values, top) = ([150.0, 120.0, -120.0], 300.0);
        let floor = |axis: &Axis| linear(axis, &values, -120.0, &[], Some(top), true, &digits).unwrap().unwrap().bounds.extent.lo();
        assert_eq!(floor(&pinned), nice_tick_values(-120.0, top, 5, None)[0]);
        assert!(floor(&pinned) < -120.0);
        assert_eq!(floor(&area), nice_ends(-120.0, top).0);
        let unbaked = Axis { count: None, ..pinned };
        assert_eq!(floor(&unbaked), -120.0, "no ladder is baked, so the data's floor stands");
    }

    #[test]
    fn a_zero_pinned_area_stack_whose_format_step_drops_the_ladder_keeps_the_data_floor() {
        let pinned = Axis { zero: Zero::Pinned(true), mark: Mark::Plotted, min_step: Some(0.01), ..axis() };
        let (values, top) = ([0.01, 0.015, -0.004], 0.025);
        let domain = linear(&pinned, &values, -0.004, &[], Some(top), true, &digits).unwrap().unwrap();
        assert_eq!(domain.bounds.extent.lo(), -0.004, "a dropped ladder bakes no rung to floor at");
        assert!(matches!(domain.ladder, Ladder::BySize { .. }), "{:?}", domain.ladder);
    }

    #[test]
    fn an_authored_nice_rounds_a_stack_outward() {
        let nice = Axis { nice: Some(true), ..axis() };
        let domain = linear(&nice, &[3.0], 0.0, &[], Some(95.5), false, &digits).unwrap().unwrap();
        assert_eq!((domain.bounds.extent.hi(), domain.bounds.reason), (100.0, BoundsReason::Niced));
    }

    #[test]
    fn independent_panels_and_unset_counts_choose_no_data_ladder() {
        let independent = Axis { independent: true, ..axis() };
        assert_eq!(linear(&independent, &[1.0], 0.0, &[], None, false, &digits).unwrap().unwrap().ladder, Ladder::None);
        let unset = Axis { count: None, min_step: Some(1.0), ..axis() };
        assert_eq!(linear(&unset, &[1.0], 0.0, &[], None, false, &digits).unwrap().unwrap().ladder, Ladder::BySize { min_step: Some(1.0), count: None });
    }

    #[test]
    fn a_floor_that_pushes_a_rung_below_the_data_leaves_the_ladder_to_the_size() {
        let floored = Axis { min_step: Some(10.0), count: Some(Count::N(8)), ..axis() };
        let domain = linear(&floored, &[-3.0, 25.0], -3.0, &[], Some(25.0), false, &digits).unwrap().unwrap();
        assert_eq!(domain.ladder, Ladder::BySize { min_step: Some(10.0), count: None });
    }

    #[test]
    fn a_zero_stack_pins_its_top_flush_even_without_headroom() {
        let top = |panel_max, annotations: &[f64], headroom| {
            let axis = Axis { headroom, ..axis() };
            linear(&axis, &[1.0], 0.0, annotations, panel_max, true, &digits).unwrap().unwrap().max
        };
        assert_eq!(top(Some(95.0), &[], 0.0), Some(Pin { value: 95.0, reason: PinReason::FlushTop }));
        assert_eq!(top(None, &[], 0.0), None);
        assert_eq!(top(Some(10.0), &[50.0], 0.1), Some(Pin { value: 55.00000000000001, reason: PinReason::FlushTop }));
        assert_eq!(top(Some(0.0), &[], 0.1), None);
    }
}
