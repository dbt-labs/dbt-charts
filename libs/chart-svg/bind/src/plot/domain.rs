//! The value domain of a linear measure axis and the data half of its tick ladder.
//! The nice ladder and the exact bounds come from `d3rs::measure_axis::bake_ticks`,
//! the one law bind and the renderer share.

use d3rs::measure_axis::{bake_ticks, MeasureAxis};
use d3rs::scale::Continuous;
use diagnostic::{diag, Diagnostic};

use crate::bound::{Authored, Bounds, BoundsReason, Extent, Invalid, Ladder, Pin, PinReason, Rung, Spelling, ValueDomain, ValueScale, Zero};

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

/// The `domainMin` a zero-anchored measure scale pins (`zero_anchor_pinned_floor`): its baked ladder's
/// lowest rung, never an authored `scale.values` (a statement about tick positions, not the domain). `None` pins nothing:
/// a literal 0 would sit at the bottom of an all-negative domain.
pub fn zero_anchor_floor(authored_values: bool, ticks: &[f64]) -> Option<f64> {
    if authored_values { None } else { ticks.first().copied() }
}

/// The `(lo, hi)` a measure axis renders (`effective_measure_domain`), in this branch order:
/// an `authored` domain wins outright; else each baked pin (`floor`, `ceiling`); else a zero-anchored axis reaches zero
/// on both ends of the `data` extent, its low end at the baked ladder's `first_rung` when it has one; else the data's
/// own extent. `None` when there is no data: the engine bails out even where a ceiling is baked.
pub fn effective_domain(authored: Option<(f64, f64)>, (floor, ceiling): (Option<f64>, Option<f64>), zero_anchored: bool, first_rung: Option<f64>, data: Option<(f64, f64)>) -> Option<(f64, f64)> {
    if let Some((a, b)) = authored {
        return Some((a.min(b), a.max(b)));
    }
    let (data_lo, data_hi) = data?;
    let hi = ceiling.unwrap_or(if zero_anchored { data_hi.max(0.0) } else { data_hi });
    let lo = match floor {
        Some(floor) => floor,
        None if zero_anchored => first_rung.unwrap_or_else(|| data_lo.min(0.0)),
        None => data_lo,
    };
    Some((lo, hi))
}

/// Prints a ladder's rungs together: the ruler law reads the whole ladder. Given the ladder, the rungs
/// of it Vega draws (inside the baked domain's ends: its top rung is often dropped), which pick the
/// end a symbol anchors on, and whether the domain's top end is baked (an unbaked one is fitted by
/// Vega, and the ruler anchors on the magnitude extreme).
pub type RungText<'a> = &'a dyn Fn(&[f64], &[f64], bool) -> Vec<Spelling>;

/// The rungs of `ticks` inside the baked domain's `(min, max)` ends.
fn drawn((min, max): (Option<f64>, Option<f64>), ticks: &[f64]) -> Vec<f64> {
    ticks.iter().copied().filter(|tick| min.is_none_or(|lo| *tick >= lo) && max.is_none_or(|hi| *tick <= hi)).collect()
}

/// The domain of `values`, every number drawn against the axis. `None` when there is
/// nothing to draw. Independent panels each own their scale and floor, and no baked ladder: layout picks the rungs by size.
pub fn linear(axis: &Axis, values: &[f64], text: RungText) -> Result<Option<ValueDomain>, Invalid> {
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
        // Layers on a panel's scale share it, and its ladder is the one over the panel's own rows at the fixed count
        // of 10, which the shared scale then rounds out past (`nice_shared_scale`); layout would re-tick by size.
        let ladder = if axis.nice == Some(true) {
            let (near, far) = match authored {
                Some(authored) => (authored.extent.lo(), authored.extent.hi()),
                None if anchored => (lo.min(0.0), hi.max(0.0)),
                None => (lo, hi),
            };
            let ticks = d3rs::ticks::d3_ticks(near, far, d3rs::ticks::vega_tick_count(near, far, 6, axis.min_step));
            fixed(ticks, (None, None), None, text)?
        } else {
            Ladder::BySize { min_step: axis.min_step, count: None }
        };
        (ladder, None, None)
    } else {
        let measure = MeasureAxis {
            headroom: Some(axis.headroom),
            percent: axis.percent,
            authored_domain: axis.domain,
            authored_ladder: axis.values.clone(),
            target_count: axis.count.map(Count::target),
            min_step: axis.min_step,
        };
        let mut baked = bake_ticks(&measure, values, anchored);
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
            baked.ticks = bake_ticks(&measure, values, true).ticks;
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
            let ticks = match axis.domain {
                // A line or area's authored domain also ticks each end the ladder misses (`with_authored_end_ticks`,
                // `line/layout.rs: end_ticks`).
                Some(domain) if axis.mark == Mark::Plotted => with_authored_end_ticks(clip_to_domain(&baked.ticks, domain), domain.0, domain.1),
                Some(domain) => clip_to_domain(&baked.ticks, domain),
                None => baked.ticks,
            };
            // A line's zoomed floor is the data minimum, so a rung under it is not drawn: an anchored unit sits on a rung
            // Vega draws (a bar's floor is its ladder's first rung).
            let within = if axis.mark == Mark::Plotted { (Some(rounded.extent.lo()), Some(rounded.extent.hi())) } else { (None, None) };
            fixed_to(ticks, ends, within, authored.map(|a| a.extent), text)?
        };
        let max = baked.domain_max.map(|value| Pin { value, reason: PinReason::Headroom });
        (ladder, min, max)
    };
    let extent = Extent::new(lo, hi)?;
    let bounds = linear_bounds(axis, anchored, (lo, hi), authored, min, max)?;
    Ok(Some(ValueDomain { scale: axis.scale, extent, zero: axis.zero, headroom: axis.headroom, authored, ladder, min, max, bounds, gutter: None }))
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
        let (nice_hi, nice_lo) = d3rs::ticks::d3_nice(hi, lo, 10);
        (nice_lo, nice_hi)
    } else if let Some((tick_count, min_step)) = fit {
        nice_clear_of_data(lo, hi, raw, tick_count, min_step)
    } else {
        d3rs::ticks::d3_nice(lo, hi, 10)
    }
}

/// A data-fit domain rounded out to the axis's own tick boundaries at `tick_count`, then one
/// tick step further past a non-zero end a data value still lands on: a dot on the plot edge
/// reads as clipped, unless the edge is zero. A step past zero stops at zero. An axis that draws
/// no tick (a count below 1) fits at d3's default count of 10, where its own step is infinite.
pub fn nice_clear_of_data(lo: f64, hi: f64, (data_lo, data_hi): (f64, f64), tick_count: usize, min_step: Option<f64>) -> (f64, f64) {
    let tick_count = if tick_count == 0 { 10 } else { tick_count };
    let (nice_lo, nice_hi) = d3rs::ticks::d3_nice(lo, hi, tick_count);
    if nice_hi <= nice_lo {
        return (nice_lo, nice_hi);
    }
    let count = d3rs::ticks::vega_tick_count(nice_lo, nice_hi, tick_count, min_step);
    let step = d3rs::ticks::d3_tick_step(nice_lo, nice_hi, count);
    let clamp_to_zero = |from: f64, to: f64| if from.signum() == to.signum() { to } else { 0.0 };
    (
        if data_lo == nice_lo && nice_lo != 0.0 { clamp_to_zero(nice_lo, nice_lo - step) } else { nice_lo },
        if data_hi == nice_hi && nice_hi != 0.0 { clamp_to_zero(nice_hi, nice_hi + step) } else { nice_hi },
    )
}

/// `bounds` rounded outward by d3's nice at count 10, whatever the ladder's count.
pub(crate) fn nice_bounds(bounds: Bounds, nice: bool) -> Result<Bounds, Invalid> {
    if !nice {
        return Ok(bounds);
    }
    let (lo, hi) = d3rs::ticks::d3_nice(bounds.extent.lo(), bounds.extent.hi(), 10);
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
    let rungs = values_at.iter().zip(text(&values_at, &values_at, false)).map(|(&value, text)| Rung::spelled(value, text)).collect();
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
    fixed_to(ticks, ends, (None, None), authored, text)
}

/// [`fixed`] for a ladder with rungs past the domain: the rungs outside `drawn_within` are spelled but not drawn, so a ruler
/// or an anchored symbol sits on the rung Vega draws.
pub(crate) fn fixed_to(ticks: Vec<f64>, ends: (Option<f64>, Option<f64>), drawn_within: (Option<f64>, Option<f64>), authored: Option<Extent>, text: RungText) -> Result<Ladder, Invalid> {
    let bounds = match authored {
        Some(authored) => authored,
        None => {
            let lo = ticks.iter().copied().reduce(f64::min).unwrap_or(f64::NAN);
            let hi = ticks.iter().copied().reduce(f64::max).unwrap_or(f64::NAN);
            Extent::new(lo, hi)?
        }
    };
    let baked: Vec<Rung> = ticks.iter().zip(text(&ticks, &ticks, ends.1.is_some())).map(|(&value, spelling)| Rung::spelled(value, spelling)).collect();
    Ok(Ladder::Fixed(crate::bound::FixedLadder::new(rungs_to(&ticks, ends, drawn_within, text), bounds)?.with_baked(baked)))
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
    let texts = text(values, &shown, ends.1.is_some());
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

    /// The engine's branch order: authored, baked pins, the zero anchor's first rung or zero, the data.
    #[test]
    fn the_effective_domain_reads_the_recorded_branches_in_order() {
        let data = Some((3.0, 9.0));
        assert_eq!(effective_domain(Some((8.0, 2.0)), (Some(1.0), Some(5.0)), true, None, data), Some((2.0, 8.0)));
        assert_eq!(effective_domain(None, (Some(1.0), Some(5.0)), true, Some(0.5), data), Some((1.0, 5.0)));
        assert_eq!(effective_domain(None, (None, None), true, Some(2.0), data), Some((2.0, 9.0)));
        assert_eq!(effective_domain(None, (None, None), true, None, Some((-9.0, -3.0))), Some((-9.0, 0.0)));
        assert_eq!(effective_domain(None, (None, None), false, None, data), Some((3.0, 9.0)));
        assert_eq!(effective_domain(None, (None, Some(5.0)), false, None, None), None);
    }

    fn digits(values: &[f64], _drawn: &[f64], _top_baked: bool) -> Vec<Spelling> {
        values.iter().map(|v| Spelling::plain(v.to_string())).collect()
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
        assert_eq!(rung_values(&domain), [0.0, 50.0, 100.0, 150.0]);
        assert_eq!((domain.min, domain.max), (None, Some(Pin { value: 92.0 * 1.1, reason: PinReason::Headroom })));
        assert_eq!((domain.extent.lo(), domain.extent.hi()), (3.0, 92.0));
    }

    #[test]
    fn auto_is_six_and_a_zoomed_axis_gets_span_headroom() {
        let axis = Axis { count: Some(Count::Auto), headroom: 0.1, ..axis(Zero::Free) };
        let domain = linear(&axis, &[100.0, 200.0], &digits).unwrap().unwrap();
        assert_eq!((domain.min.map(|p| p.value), domain.max.map(|p| p.value)), (Some(90.0), Some(210.0)));
        assert_eq!(rung_values(&domain), [50.0, 100.0, 150.0, 200.0, 250.0]);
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
        assert!(matches!(ladder(&auto), Ladder::Fixed(_)));
        assert_eq!(ladder(&auto), ladder(&explicit));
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
    fn an_unpinned_axis_nices_its_extent_at_count_ten() {
        let axis = Axis { headroom: 0.08, ..axis(Zero::Anchored) };
        let domain = linear(&axis, &[3.0, 92.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (0.0, 100.0, BoundsReason::Niced));
        let zoomed = Axis { zero: Zero::Free, ..axis };
        let domain = linear(&zoomed, &[103.0, 192.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (100.0, 200.0, BoundsReason::Niced));
    }

    #[test]
    fn a_vertical_bar_over_mixed_signs_floors_at_its_first_rung() {
        let bar = Axis { mark: Mark::VerticalBar, count: Some(Count::Auto), headroom: 0.08, ..axis(Zero::Anchored) };
        let domain = linear(&bar, &[-5.0, 40.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (-10.0, 43.2, BoundsReason::Pinned));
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
        let expected = d3rs::ticks::d3_nice(18400.0, 41600.0, 10);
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
        let line = Axis { mark: Mark::Plotted, headroom: 0.08, ..axis(Zero::Free) };
        let domain = linear(&line, &[120.0, 120.0], &digits).unwrap().unwrap();
        assert_eq!(bounds(&domain), (120.0, 120.0 * 1.08, BoundsReason::Fitted));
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
