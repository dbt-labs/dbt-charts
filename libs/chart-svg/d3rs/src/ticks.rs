// Nice tick values: nice-step selection with inclusive bounds.

use crate::js_math::{js_max, js_round, pow};

/// Return the tick values of a "nice" step: 1, 2, 2.5 or 5 × 10^k, the one whose ladder draws at most `count`
/// ticks inside `[lo, hi]` and nearest `count - 1` of them (a tie goes to the denser): an authored `ticks.count`'s pick. A 2.5 step is
/// allowed only where every label prints with no decimal in compact form: 25, 250 and 25k, never 2.5k or 0.25. An `auto` axis picks by
/// pixel spacing instead ([`candidate_steps`], [`pick_by_spacing`]).
///
/// Mirrors d3-scale's tick algorithm with an upper bound on tick count.
/// `lo == hi` → `[lo]`. Reverse domain (`lo > hi`) → descending ticks.
///
/// `min_step`, when given, floors the chosen step: a fixed-decimal axis
/// format cannot paint ticks finer than its own precision as distinct labels,
/// so a step below the floor is bumped up to it (always a bare power of ten,
/// itself a "nice" candidate). The floored ladder is used only when at least
/// one of its rungs lands inside `[lo, hi]`; otherwise the unfloored pick
/// stands.
pub fn nice_tick_values(lo: f64, hi: f64, count: usize, min_step: Option<f64>) -> Vec<f64> {
    count_ladder(lo, hi, count, min_step, |lo, hi| count_step(lo, hi, count, min_step, AXIS_K_TIER, &[1.0, 2.0, 2.5, 5.0, 10.0]))
}

/// [`nice_tick_values`] as a niced color bar takes it: the pick is among 1, 2 and 5, and a 2.5 step only stands in for a picked 2
/// step, where it lands on both ends the bar draws, so it never adds a label (0 to 92 rounds out to 100 and reads 25s; 0 to 1.42B and
/// 0 to 1,150 do not).
pub fn key_tick_values(lo: f64, hi: f64, count: usize, min_step: Option<f64>) -> Vec<f64> {
    count_ladder(lo, hi, count, min_step, |lo, hi| {
        let step = count_step(lo, hi, count, min_step, AXIS_K_TIER, &[1.0, 2.0, 5.0, 10.0]);
        let drawn = [(lo / step + 1e-9).floor() * step, (hi / step - 1e-9).ceil() * step];
        half_for_two(step, drawn, min_step, AXIS_K_TIER)
    })
}

/// A 2.5 step in place of a 2 `step`, where it lands on both ends of the range the key draws and every label prints with no decimal.
fn half_for_two(step: f64, [lo, hi]: [f64; 2], min_step: Option<f64>, k_from: f64) -> f64 {
    let half = step * 1.25;
    let is_two = (step / 10f64.powf(step.log10().floor()) - 2.0).abs() < 1e-9;
    let lands = |end: f64| (end / half - (end / half).round()).abs() < 1e-9;
    let prints = prints_whole_compact(half, min_step.unwrap_or(1.0), lo.abs().max(hi.abs()), k_from);
    if is_two && prints && lands(lo) && lands(hi) { half } else { step }
}

/// The ladder of the step `pick` takes over the ordered domain, rounded out to it and floored at `min_step`.
fn count_ladder(lo: f64, hi: f64, count: usize, min_step: Option<f64>, pick: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    if count <= 1 || lo == hi {
        return vec![round10(lo)];
    }

    let (reverse, domain_min, domain_max) = if hi < lo {
        (true, hi, lo)
    } else {
        (false, lo, hi)
    };

    let natural_step = pick(domain_min, domain_max);

    let mut ticks = ticks_at_step(domain_min, domain_max, natural_step);
    if let Some(floor) = min_step.filter(|floor| natural_step < *floor) {
        let floored = ticks_at_step(domain_min, domain_max, floor);
        if floored.iter().any(|t| domain_min <= *t && *t <= domain_max) {
            ticks = floored;
        }
    }

    if reverse {
        ticks.reverse();
    }
    ticks
}

/// The step nearest `count - 1` drawn ticks among the `mults` x 10^k steps that draw at most `count`.
fn count_step(domain_min: f64, domain_max: f64, count: usize, min_step: Option<f64>, k_from: f64, mults: &[f64]) -> f64 {
    let span = domain_max - domain_min;
    let raw_step = span / (count - 1) as f64;
    let exp = if raw_step > 0.0 { raw_step.log10().floor() as i32 } else { 0 };
    let mag = 10f64.powi(exp);
    // The unit a label prints in: a fixed-decimal format's own, else whole numbers.
    let unit = min_step.unwrap_or(1.0);
    // A line labels at least two values for a relative scale, so the target never falls under two drawn ticks.
    let target = (count as i64 - 1).max(2);
    mults
        .iter()
        .map(|m| m * mag)
        .filter(|&s| drawn_count(domain_min, domain_max, s) <= count)
        .filter(|&s| s / mag != 2.5 || prints_whole_compact(s, unit, domain_min.abs().max(domain_max.abs()), k_from))
        .min_by_key(|&s| {
            let n = drawn_count(domain_min, domain_max, s);
            ((n as i64 - target).abs(), usize::MAX - n)
        })
        .unwrap_or(10.0 * mag)
}

/// The ladder of `step` over `[lo, hi]`, its ends rounded out to the step (descending when `hi < lo`).
pub fn ticks_at_step(lo: f64, hi: f64, step: f64) -> Vec<f64> {
    let (domain_min, domain_max) = if hi < lo { (hi, lo) } else { (lo, hi) };
    let start = (domain_min / step).floor() * step;
    let end = (domain_max / step).ceil() * step;
    let intervals = ((end - start) / step).round() as usize;
    let mut ticks: Vec<f64> = (0..=intervals).map(|i| round10(start + i as f64 * step)).collect();
    if hi < lo {
        ticks.reverse();
    }
    ticks
}

/// The ladder that splits `[lo, hi]` into `intervals` equal steps, ending exactly on both: a step derived from the span can miss by
/// float noise, and [`ticks_at_step`] would round it out to a rung past the end.
pub fn even_ticks(lo: f64, hi: f64, intervals: u32) -> Vec<f64> {
    (0..=intervals).map(|i| round10(lo + (hi - lo) * f64::from(i) / f64::from(intervals))).collect()
}

/// How a value axis picks its step: the gap its gridlines aim for, and whether the lines' reach across the domain decides among the
/// steps near that gap. A vertical axis aims for 80 px; a horizontal one for 120 px and takes the step whose lines reach furthest
/// (RJ 2026-12-20: gridlines are a quick scale reference, and the last one should sit near where the data ends).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub target: f64,
    pub coverage: bool,
}

pub const VERTICAL: Spacing = Spacing { target: 80.0, coverage: false };
pub const HORIZONTAL: Spacing = Spacing { target: 120.0, coverage: true };
/// The band around a coverage axis's target its candidate spacings fall in, as shares of the target.
const BAND: (f64, f64) = (0.7, 1.4);
/// The least gap two gridlines keep, in pixels.
pub const SPACING_FLOOR: f64 = 40.0;
/// The most lines a baked candidate draws: a plot of `MAX_CANDIDATE_LINES * SPACING_FLOOR` px.
const MAX_CANDIDATE_LINES: usize = 64;

/// The steps a value axis over `[lo, hi]` may draw at: 1, 2, 2.5 and 5 × 10^k that draw at least one line, never finer than
/// the label format's `min_step`. No step prints a decimal the labels do not need (a 2.5 step never; any other where a whole step draws three lines); `unit` is the value of one printed unit (0.01 for a share a percent format prints, else 1) (25, 250,
/// 25k), and where it draws three or more lines it replaces the 2 step (0 to 100 gets 25s, never 20s). Coarsest last.
/// `k_from` is the magnitude the axis's labels start printing in k (see [`AXIS_K_TIER`]).
/// None for a domain with no span.
pub fn candidate_steps(lo: f64, hi: f64, min_step: Option<f64>, unit: f64, k_from: f64) -> Vec<f64> {
    let (domain_min, domain_max) = if hi < lo { (hi, lo) } else { (lo, hi) };
    let span = domain_max - domain_min;
    if !(span.is_finite() && span > 0.0) {
        return Vec::new();
    }
    let top = domain_min.abs().max(domain_max.abs());
    let lines = |step: f64| drawn_count(domain_min, domain_max, step);
    let decade = span.log10().floor() as i32;
    let mut steps = Vec::new();
    for k in (decade - 6)..=(decade + 1) {
        let mag = 10f64.powi(k);
        steps.extend([1.0, 2.0, 2.5, 5.0].map(|m| m * mag));
    }
    steps.retain(|&step| min_step.is_none_or(|floor| step >= floor * (1.0 - 1e-9)) && (1..=MAX_CANDIDATE_LINES).contains(&lines(step)));
    // No step prints a decimal the labels do not need: the 2.5 steps always print whole, and where any whole step draws three lines the others go.
    let whole = |step: f64| prints_whole_compact(step, unit, top, k_from);
    if steps.iter().any(|&step| whole(step) && lines(step) >= 3) {
        steps.retain(|&step| whole(step));
    } else {
        let is_half = |step: f64| (step / 10f64.powf(step.log10().floor()) - 2.5).abs() < 1e-9;
        steps.retain(|&step| whole(step) || !is_half(step));
    }
    if steps.is_empty() {
        steps.push(count_step(domain_min, domain_max, 6, min_step, k_from, &[1.0, 2.0, 2.5, 5.0, 10.0]).max(min_step.unwrap_or(0.0)));
    }
    steps
}

/// The fewest gridlines a picked step draws where none clears the spacing floor: a lone 0 gives no sense of scale (RJ 2026-12-20).
const LEAST_LINES: usize = 2;

/// A horizontal axis whose coverage pick draws this many lines is crowded, and takes the nearest coarser step drawing [`UNCROWDED_LINES`] (RJ 2026-12-21).
const CROWDED_LINES: usize = 7;
const UNCROWDED_LINES: usize = 4;

/// Whether `step` is a 2 whose decade's 2.5 step draws `least` lines or more: the 2 is then no choice (0 to 100 gets 25s, never 20s).
fn gives_way_to_half(choices: &[(f64, usize, f64)], step: f64, least: usize) -> bool {
    choices.iter().any(|&(half, lines, _)| lines >= least && (half - step * 1.25).abs() < step * 1e-9)
}

/// The index of the choice (a step and the lines it draws) whose gridlines sit nearest the spacing's target px apart on a plot `length` px
/// long over a domain `span` wide: choices closer than [`SPACING_FLOOR`] are dropped, the choices drawing the most lines up to three
/// are preferred (two beat one, so a line axis labels two values where it can), and the least `|ln(spacing / target)|` wins.
/// A 2 step is not a choice where the 2.5 step of its decade draws three or more lines over the drawn domain (0 to 100 gets 25s, never 20s)
/// on a vertical axis, and on a horizontal axis only in the crowded fallback below (where the 2.5 step must draw four): its coverage pick keeps the 2 step (-30 to 70 over 600 px
/// reads 20s). A horizontal pick drawing [`CROWDED_LINES`] or more gives way to the nearest coarser step drawing [`UNCROWDED_LINES`].
/// When every choice is closer than the floor, the widest spacing stands. A choice drawing fewer than [`LEAST_LINES`] is dropped first
/// (every value axis keeps a second labeled value for scale, under the floor too), unless none draws that many.
pub fn pick_by_spacing(choices: &[(f64, usize, f64)], length: f64, span: f64, spacing: Spacing) -> Option<usize> {
    let target = spacing.target;
    if spacing.coverage {
        let near: Vec<(usize, f64, f64)> = choices.iter().enumerate().filter(|&(_, &(_, lines, _))| lines >= 3).map(|(at, &(step, _, reach))| (at, length * step / span, reach)).filter(|&(_, gap, _)| gap >= SPACING_FLOOR && (BAND.0 * target..=BAND.1 * target).contains(&gap)).collect();
        let furthest = near.iter().map(|c| c.2).fold(f64::MIN, f64::max);
        let off = |gap: f64| (gap / target).ln().abs();
        if let Some(&(at, ..)) = near.iter().filter(|c| c.2 >= furthest - 1e-9).min_by(|a, b| off(a.1).total_cmp(&off(b.1))) {
            // A step that crowds the axis (seven lines or more) gives way to the nearest coarser step that still draws four, band or no band,
            // a 2 step standing aside for its decade's 2.5 where that draws four, so the fallback always has a step to take.
            let picked = choices.get(at).copied().filter(|c| c.1 >= CROWDED_LINES);
            let coarser = picked.and_then(|(step, ..)| choices.iter().enumerate().filter(|&(_, &(other, lines, _))| other > step && lines >= UNCROWDED_LINES && !gives_way_to_half(choices, other, UNCROWDED_LINES)).min_by(|a, b| a.1 .0.total_cmp(&b.1 .0)).map(|c| c.0));
            return Some(coarser.unwrap_or(at));
        }
    }
    let replaced = |step: f64| !spacing.coverage && gives_way_to_half(choices, step, 3);
    let spaced: Vec<(usize, f64, usize)> = choices.iter().enumerate().filter(|&(_, &(step, ..))| !replaced(step)).map(|(at, &(step, lines, _))| (at, length * step / span, lines)).collect();
    // An axis keeps its two labeled lines even where they sit under the floor: a step drawing fewer is no choice, unless none draws enough.
    let enough: Vec<(usize, f64, usize)> = spaced.iter().copied().filter(|c| c.2 >= LEAST_LINES).collect();
    let spaced: Vec<(usize, f64, usize)> = (if enough.is_empty() { spaced } else { enough }).into_iter().map(|(at, spacing, lines)| (at, spacing, lines.min(3))).collect();
    let Some(most) = spaced.iter().filter(|c| c.1 >= SPACING_FLOOR).map(|c| c.2).max() else {
        return spaced.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|c| c.0);
    };
    let off = |spacing: f64| (spacing / target).ln().abs();
    spaced.iter().filter(|c| c.1 >= SPACING_FLOOR && c.2 == most).min_by(|a, b| off(a.1).total_cmp(&off(b.1))).map(|c| c.0)
}

/// The gridlines of an axis with no baked ladder, inside `start..stop` (either order): the ladder of the candidate step whose
/// gridlines sit nearest the spacing's target px apart on a plot `length` px long ([`pick_by_spacing`]).
pub fn spacing_ticks(start: f64, stop: f64, min_step: Option<f64>, length: f64, spacing: Spacing) -> Vec<f64> {
    if start == stop {
        return vec![start];
    }
    let (lo, hi) = if stop < start { (stop, start) } else { (start, stop) };
    let steps = candidate_steps(lo, hi, min_step, min_step.unwrap_or(1.0), AXIS_K_TIER);
    if steps.is_empty() {
        return vec![start];
    }
    let choices: Vec<(f64, usize, f64)> = steps.iter().map(|&step| choice(lo, hi, step)).collect();
    let Some(&step) = pick_by_spacing(&choices, length, hi - lo, spacing).and_then(|at| steps.get(at)) else {
        return vec![start];
    };
    let mut ticks = step_ticks(lo, hi, step);
    if stop < start {
        ticks.reverse();
    }
    ticks
}

/// The rungs of `step` inside `lo..=hi`, give or take a rounding error.
pub fn step_ticks(lo: f64, hi: f64, step: f64) -> Vec<f64> {
    let slack = (hi - lo) * 1e-9;
    ticks_at_step(lo, hi, step).into_iter().filter(|t| lo - slack <= *t && *t <= hi + slack).collect()
}

const E10: f64 = 7.0710678118654755; // sqrt(50)
const E5: f64 = 3.1622776601683795; // sqrt(10)
const E2: f64 = std::f64::consts::SQRT_2;

/// d3-array `ticks(start, stop, count)` — the exact algorithm Vega runs for
/// an axis with no baked tick ladder: every tick lies INSIDE the domain
/// (unlike `nice_tick_values`, the cover-ladder, whose ticks
/// extend to enclose it).
pub fn d3_ticks(start: f64, stop: f64, count: usize) -> Vec<f64> {
    d3_ticks_fractional(start, stop, count as f64)
}

/// [`d3_ticks`] over a count that need not be whole: d3-scale's log ticks ask
/// for `min(logs(hi) - logs(lo), count)` exponents.
pub fn d3_ticks_fractional(start: f64, stop: f64, count: f64) -> Vec<f64> {
    #[allow(clippy::neg_cmp_op_on_partial_ord, reason = "a NaN count draws nothing, which `count <= 0.0` would not say")]
    if !(count > 0.0) {
        return vec![];
    }
    if start == stop {
        return vec![start];
    }
    let reverse = stop < start;
    let (i1, i2, inc) = if reverse {
        tick_spec(stop, start, count)
    } else {
        tick_spec(start, stop, count)
    };
    #[allow(clippy::neg_cmp_op_on_partial_ord, reason = "a NaN step range draws nothing, which `i2 < i1` would not say")]
    if !(i2 >= i1) {
        return vec![];
    }
    let n = (i2 - i1 + 1.0) as usize;
    (0..n)
        .map(|i| {
            let i = i as f64;
            let v = if reverse { i2 - i } else { i1 + i };
            if inc < 0.0 {
                v / -inc
            } else {
                v * inc
            }
        })
        .collect()
}

/// Vega's `tickCount` (vega-scale `ticks.js`, as bundled by vl-convert 1.9,
/// vega v6.2.0) for a numeric `count` on a linear scale: an axis's
/// `tickMinStep` caps the count at `floor(span(domain) / minStep || 1) + 1`,
/// `span` being vega-util's `(last - first) || 0` of the domain in scale
/// order — so a descending domain caps negative and draws no ticks, exactly
/// as Vega does. The cap alone is the whole rule here: the `tickStep` loop
/// a later vega release adds after it is not in the oracle, so a span just
/// over a multiple of `minStep` can still tick finer than `minStep`.
/// `None` is an axis with no `tickMinStep`.
pub fn vega_tick_count(start: f64, stop: f64, count: usize, min_step: Option<f64>) -> usize {
    let Some(min_step) = min_step else {
        return count;
    };
    let quotient = (stop - start) / min_step;
    let quotient = if quotient == 0.0 || quotient.is_nan() {
        1.0
    } else {
        quotient
    };
    (count as f64).min(quotient.floor() + 1.0).max(0.0) as usize
}

/// The ticks Vega draws on a linear axis asked for `count` of them: d3's [`d3_ticks`] at [`vega_tick_count`]'s count, so no
/// finer than `min_step`.
pub fn vega_ticks(start: f64, stop: f64, count: usize, min_step: Option<f64>) -> Vec<f64> {
    d3_ticks(start, stop, vega_tick_count(start, stop, count, min_step))
}

/// d3-array `tickSpec`: the tick indices `i1..=i2` and the increment, encoded
/// d3-style — positive = the step itself; negative = −1/step for sub-unit steps
/// (so the index arithmetic stays integral). `Math.pow` is V8's, whose last-bit
/// errors move a sub-unit ladder's ends: `10 ** 26` is `9.999999999999999e25`.
fn tick_spec(start: f64, stop: f64, count: f64) -> (f64, f64, f64) {
    let step = (stop - start) / js_max(0.0, count);
    let power = step.log10().floor();
    let error = step / pow(10.0, power);
    let factor = if error >= E10 {
        10.0
    } else if error >= E5 {
        5.0
    } else if error >= E2 {
        2.0
    } else {
        1.0
    };
    let (mut i1, mut i2, mut inc);
    if power < 0.0 {
        inc = pow(10.0, -power) / factor;
        i1 = js_round(start * inc);
        i2 = js_round(stop * inc);
        if i1 / inc < start {
            i1 += 1.0;
        }
        if i2 / inc > stop {
            i2 -= 1.0;
        }
        inc = -inc;
    } else {
        inc = pow(10.0, power) * factor;
        i1 = js_round(start / inc);
        i2 = js_round(stop / inc);
        if i1 * inc < start {
            i1 += 1.0;
        }
        if i2 * inc > stop {
            i2 -= 1.0;
        }
    }
    if i2 < i1 && (0.5..2.0).contains(&count) {
        return tick_spec(start, stop, count * 2.0);
    }
    (i1, i2, inc)
}

/// d3-array `tickIncrement`: [`tick_spec`]'s encoded increment.
pub(crate) fn tick_increment(start: f64, stop: f64, count: f64) -> f64 {
    tick_spec(start, stop, count).2
}

/// d3-array `tickStep(start, stop, count)`: [`tick_increment`] decoded back
/// into a plain step, negative for a descending domain. d3-time's
/// `utcTickInterval` calls it to size the multi-year rung of its ladder
/// (`year.every(tickStep(start/durationYear, stop/durationYear, count))`).
pub fn d3_tick_step(start: f64, stop: f64, count: usize) -> f64 {
    let reverse = stop < start;
    let inc = if reverse {
        tick_increment(stop, start, count as f64)
    } else {
        tick_increment(start, stop, count as f64)
    };
    (if reverse { -1.0 } else { 1.0 }) * if inc < 0.0 { 1.0 / -inc } else { inc }
}

/// The rungs a legend draws inside `(start, stop)`, aiming at `count` of them: the step picker as [`key_tick_values`] takes it, the
/// drawn range being `(start, stop)` itself (its count caps the rungs and aims one under) and none of the rest of the axis law. An empty extent has none.
pub fn legend_ticks(start: f64, stop: f64, count: usize, min_step: Option<f64>) -> Vec<f64> {
    if !start.is_finite() || !stop.is_finite() {
        return Vec::new();
    }
    let ladder = count_ladder(start, stop, count + 1, min_step, |lo, hi| {
        let step = count_step(lo, hi, count + 1, min_step, AXIS_K_TIER, &[1.0, 2.0, 5.0, 10.0]);
        half_for_two(step, [lo, hi], min_step, AXIS_K_TIER)
    });
    let slack = match ladder.as_slice() {
        &[first, second, ..] => (second - first).abs() * 1e-9,
        _ => 0.0,
    };
    let (lo, hi) = (start.min(stop) - slack, start.max(stop) + slack);
    ladder.into_iter().filter(|tick| (lo..=hi).contains(tick)).collect()
}

/// d3-array `nice(start, stop, count)` — the domain extension Vega's linear
/// scale applies for `nice: true` (d3's default count 10): widen both ends
/// to the tick increment, re-deriving the increment until it stabilizes.
pub fn d3_nice(start: f64, stop: f64, count: usize) -> (f64, f64) {
    d3_nice_fractional(start, stop, count as f64)
}

/// [`d3_nice`] over a count that need not be whole (a histogram's threshold count is whatever its rule returns).
pub fn d3_nice_fractional(mut start: f64, mut stop: f64, count: f64) -> (f64, f64) {
    let mut prestep: Option<f64> = None;
    // Uncapped like d3-array's `nice`, which d3-array's `bin` uses (the bin
    // oracle pins it); d3-scale's `maxIter = 10` binds only near f64 overflow.
    loop {
        let step = tick_increment(start, stop, count);
        if prestep == Some(step) || step == 0.0 || !step.is_finite() {
            return (start, stop);
        }
        if step > 0.0 {
            start = (start / step).floor() * step;
            stop = (stop / step).ceil() * step;
        } else {
            start = (start * step).ceil() / step;
            stop = (stop * step).floor() / step;
        }
        prestep = Some(step);
    }
}

/// A step as [`pick_by_spacing`] weighs it over `[lo, hi]`: the step, the lines it draws, and how far across the domain its last line
/// reaches (0 at `lo`, 1 at `hi`).
fn choice(lo: f64, hi: f64, step: f64) -> (f64, usize, f64) {
    let lines = drawn_count(lo, hi, step);
    let first = (lo / step - 1e-9).ceil();
    (step, lines, ((first + lines.saturating_sub(1) as f64) * step - lo) / (hi - lo))
}

/// The ticks of step `step` that lie inside `[lo, hi]`: the rungs a pinned domain draws.
fn drawn_count(lo: f64, hi: f64, step: f64) -> usize {
    let first = (lo / step - 1e-9).ceil();
    let last = (hi / step + 1e-9).floor();
    (last - first + 1.0).max(0.0) as usize
}

/// The magnitude from which a value axis prints its labels in k: five digits (RJ 2026-12-21: 0 to 25,000 draws 5,000s).
pub const AXIS_K_TIER: f64 = 1e4;

/// Whether `step`, in label units of `unit`, prints with no decimal as the axis labels it (law-v2 clause 2, the ruler rule): labels read
/// in full digits until the domain's larger end `top` reaches five digits, where the k tier starts (m from a million), so 0 to 1,230 may take
/// 250s where 0 to 23,000 cannot (0.25k), and 0 to 25,000 draws 5,000s, never 2,500s (RJ 2026-12-21). 25 and 250k pass; 2.5k, 0.25 and 2.5% fail.
fn prints_whole_compact(step: f64, unit: f64, top: f64, k_from: f64) -> bool {
    let reach = top / unit;
    let tier = if reach >= 1e6 { 1e6 } else if reach >= k_from { 1e3 } else { 1.0 };
    let scaled = step / unit / tier;
    (scaled - scaled.round()).abs() < 1e-9
}

// Matches Python's round(x, 10) — removes floating-point noise from step arithmetic.
pub fn round10(x: f64) -> f64 {
    (x * 1e10).round() / 1e10
}

#[cfg(test)]
mod tests {
    use super::*;

    // All expected values verified against:
    //   uv run python -c "from dbt_charts.core.numeric import nice_tick_values; ..."

    fn approx_eq(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
    }

    /// d3-array `ticks(5.03, 5.6, 0.57)`: a count under 1 retries at double.
    /// RJ's L7 ruling (2026-12-18): a legend takes the axis's step picker, 2.5 included, and none of the rest of its law.
    #[test]
    fn a_legend_ladder_is_the_step_pickers() {
        assert!(approx_eq(&legend_ticks(0.0, 100.0, 5, None), &[0.0, 25.0, 50.0, 75.0, 100.0]));
        assert!(approx_eq(&legend_ticks(0.0, 1000.0, 4, None), &[0.0, 500.0, 1000.0]), "2.5 never replaces 5");
        assert!(approx_eq(&legend_ticks(0.0, 92.0, 5, None), &[0.0, 20.0, 40.0, 60.0, 80.0]), "only the rungs inside the domain");
        assert!(approx_eq(&legend_ticks(0.0, 10000.0, 5, None), &[0.0, 2000.0, 4000.0, 6000.0, 8000.0, 10000.0]), "no 2.5k");
        assert!(approx_eq(&legend_ticks(7.0, 7.0, 5, None), &[7.0]));
        assert!(legend_ticks(f64::INFINITY, f64::NEG_INFINITY, 5, None).is_empty(), "an empty extent has no rung");
        // A count's key steps by whole numbers.
        let counts = |max| legend_ticks(0.0, max, 5, Some(1.0));
        assert!(approx_eq(&counts(1.0), &[0.0, 1.0]));
        assert!(approx_eq(&counts(3.0), &[0.0, 1.0, 2.0, 3.0]));
        assert!(approx_eq(&counts(7.0), &[0.0, 2.0, 4.0, 6.0]));
        assert!(approx_eq(&counts(11.0), &[0.0, 2.0, 4.0, 6.0, 8.0, 10.0]));
        assert!(approx_eq(&counts(60.0), &[0.0, 20.0, 40.0, 60.0]));
        assert!(approx_eq(&counts(1700.0), &[0.0, 500.0, 1000.0, 1500.0]));
    }

    #[test]
    fn a_fractional_count_retries_at_double_and_a_non_positive_one_is_empty() {
        assert!(approx_eq(&d3_ticks_fractional(5.03, 5.6, 0.57), &[5.5]));
        assert!(d3_ticks_fractional(5.0, 6.0, -0.4).is_empty());
        assert!(d3_ticks_fractional(5.0, 6.0, f64::NAN).is_empty());
    }

    #[test]
    fn test_basic_cases() {
        assert!(approx_eq(
            &nice_tick_values(0.0, 4000.0, 6, None),
            &[0.0, 1000.0, 2000.0, 3000.0, 4000.0]
        ));
        assert!(approx_eq(
            &nice_tick_values(0.0, 1400.0, 5, None),
            &[0.0, 500.0, 1000.0, 1500.0]
        ));
        assert!(approx_eq(
            &nice_tick_values(0.0, 60.0, 6, None),
            &[0.0, 20.0, 40.0, 60.0]
        ));
    }

    /// RJ's density rule (2026-12-19): the step whose gridlines sit nearest 80 px apart, never under 40, three lines or more when
    /// any step draws them, and a 2.5 step standing in for the 2 step once it draws three lines.
    #[test]
    fn the_step_is_the_one_nearest_eighty_pixels_apart() {
        let at = |hi: f64, length: f64| spacing_ticks(0.0, hi, None, length, VERTICAL);
        assert!(approx_eq(&at(100.0, 300.0), &[0.0, 25.0, 50.0, 75.0, 100.0]));
        assert!(approx_eq(&at(100.0, 160.0), &[0.0, 50.0, 100.0]));
        assert!(approx_eq(&at(100.0, 70.0), &[0.0, 100.0]));
        assert!(approx_eq(&at(400.0, 300.0), &[0.0, 100.0, 200.0, 300.0, 400.0]));
        assert!(approx_eq(&at(400.0, 160.0), &[0.0, 200.0, 400.0]));
        assert!(approx_eq(&at(100.0, 400.0), &[0.0, 25.0, 50.0, 75.0, 100.0]));
        assert!(candidate_steps(0.0, 400.0, None, 1.0, AXIS_K_TIER).iter().any(|step| (step - 200.0).abs() < 1e-9));
    }

    /// No step adds a decimal place to the labels that another step draws without one (RJ 2026-12-21, "odd going to fractional labels when they
    /// aren't necessary"): 0 to 4.1m reads in m, so 500k (0.5m) is no candidate beside 1m; 0 to 1.2 keeps its tenths, as no whole step draws
    /// three lines there.
    #[test]
    fn a_step_never_adds_a_decimal_place_a_nearby_step_avoids() {
        let has = |hi: f64, step: f64| candidate_steps(0.0, hi, None, 1.0, AXIS_K_TIER).iter().any(|s| (s - step).abs() < step * 1e-9);
        assert!(has(4_100_000.0, 1_000_000.0) && !has(4_100_000.0, 500_000.0));
        assert!(has(100.0, 25.0) && has(100.0, 20.0) && !has(5.0, 0.5) && has(5.0, 1.0));
        assert!(has(1.2, 0.2) && has(1.2, 0.5));
    }

    /// A horizontal axis takes, of the steps whose gridlines sit 84 to 168 px apart, the one whose last line reaches furthest from the
    /// axis's own start, which need not be zero: -30 to 70 over 600 px reads -20 to 60 by 20s (reach 0.9), never 25s (-25 to 50, reach 0.8).
    #[test]
    fn a_horizontal_axis_measures_reach_from_its_own_start() {
        assert!(approx_eq(&spacing_ticks(-30.0, 70.0, None, 600.0, HORIZONTAL), &[-20.0, 0.0, 20.0, 40.0, 60.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 67.6, None, 478.0, HORIZONTAL), &[0.0, 20.0, 40.0, 60.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 67.6, None, 478.0, VERTICAL), &[0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0]));
    }

    /// A horizontal axis whose picked step would crowd it with seven lines or more takes the nearest coarser step that draws four or more,
    /// even past the band: 0 to 194 over 707 px reads 0, 50, 100, 150 (RJ 2026-12-21, "too many on AFTER"), not 0 to 175 by 25. A vertical axis keeps its pick.
    #[test]
    fn a_horizontal_axis_crowded_to_seven_lines_takes_the_nearest_coarser_step() {
        assert!(approx_eq(&spacing_ticks(0.0, 194.0, None, 707.0, HORIZONTAL), &[0.0, 50.0, 100.0, 150.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 1_890_000.0, None, 852.0, HORIZONTAL), &[0.0, 500_000.0, 1_000_000.0, 1_500_000.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 67.6, None, 478.0, HORIZONTAL), &[0.0, 20.0, 40.0, 60.0]), "four lines are not crowded");
    }

    /// The crowded fallback skips a 2 step where the 2.5 step of its decade draws three or more lines, as every other pick does: a wide
    /// horizontal 0 to 100 reads 0, 25, 50, 75, 100 (never 20s), 0 to 1,000 reads 250s, 0 to 180 stays on 50s, and where the 2.5 step is
    /// not whole (0 to 10,800 reads in k) the 2 step stays.
    #[test]
    fn the_crowded_fallback_prefers_the_two_and_a_half_step_to_the_two() {
        assert!(approx_eq(&spacing_ticks(0.0, 100.0, None, 1075.0, HORIZONTAL), &[0.0, 25.0, 50.0, 75.0, 100.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 1000.0, None, 1075.0, HORIZONTAL), &[0.0, 250.0, 500.0, 750.0, 1000.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 180.0, None, 707.0, HORIZONTAL), &[0.0, 50.0, 100.0, 150.0]));
        assert!(approx_eq(&spacing_ticks(0.0, 60.0, None, 600.0, HORIZONTAL), &[0.0, 20.0, 40.0, 60.0]), "a 2.5 step drawing three lines cannot replace a 2 step drawing four");
        assert!(approx_eq(&spacing_ticks(0.0, 10_800.0, None, 1200.0, HORIZONTAL), &[0.0, 2000.0, 4000.0, 6000.0, 8000.0, 10_000.0]));
    }

    /// A 2.5 step drawing three lines over the drawn domain replaces the 2 step; drawing two, it does not.
    #[test]
    fn a_two_and_a_half_step_of_three_lines_replaces_the_two() {
        assert_eq!(pick_by_spacing(&[(20.0, 3, 1.0), (25.0, 3, 1.0), (50.0, 2, 1.0)], 240.0, 75.0, VERTICAL), Some(1));
        assert_eq!(pick_by_spacing(&[(20.0, 3, 1.0), (25.0, 2, 1.0), (50.0, 1, 1.0)], 240.0, 75.0, VERTICAL), Some(0));
    }

    /// The 2.5 guard reads the labels in the tier of the domain's largest end: a value axis prints full digits under 10,000, so 0 to 1,000
    /// takes 250 where 0 to 10,800 reads in k and 2,500 fails (2.5k); 0 to 1.5m reads in m, so 250k fails (0.25m); a percent of fractions
    /// reads whole points. A gradient's strip key reads k from 1,000.
    #[test]
    fn a_two_and_a_half_step_is_whole_in_the_domains_tier() {
        let has = |hi: f64, unit: f64, step: f64| candidate_steps(0.0, hi, None, unit, AXIS_K_TIER).iter().any(|s| (s - step).abs() < step * 1e-9);
        assert!(has(900.0, 1.0, 250.0) && has(1_000.0, 1.0, 250.0) && !has(10_800.0, 1.0, 2_500.0));
        assert!(!candidate_steps(0.0, 1_000.0, None, 1.0, 1e3).iter().any(|s| (s - 250.0).abs() < 1e-9));
        assert!(has(100.0, 1.0, 25.0) && has(60_000.0, 1.0, 25_000.0) && !has(1_893_387.0, 1.0, 250_000.0));
        assert!(has(1.0, 0.01, 0.25) && !has(0.108, 0.01, 0.025));
    }

    /// A plot too short for any step's floor takes the widest step; two lines beat one on a short plot.
    #[test]
    fn a_short_plot_takes_the_widest_step_and_prefers_two_lines_to_one() {
        assert_eq!(pick_by_spacing(&[(10.0, 11, 1.0), (50.0, 3, 1.0)], 30.0, 100.0, VERTICAL), Some(1));
        // 0 to 108 at 55 px: step 100 draws two lines, 200 only one (spacing 100 and 200 are both over the floor).
        assert_eq!(pick_by_spacing(&[(100.0, 2, 1.0), (200.0, 1, 1.0)], 55.0, 108.0, VERTICAL), Some(0), "a lone label loses to two");
    }

    /// A value axis keeps two labeled lines even where they sit under the floor.
    #[test]
    fn an_axis_keeps_two_lines_under_the_floor() {
        // 0 to 60 over 30 px: 50 draws two lines 25 px apart, 100 one line 50 px away.
        let choices = [(10.0, 7, 1.0), (50.0, 2, 1.0), (100.0, 1, 1.0)];
        assert_eq!(pick_by_spacing(&choices, 30.0, 60.0, VERTICAL), Some(1), "two lines beat the one that clears the floor");
    }

    /// A percent axis stored as fractions passes the 2.5 guard through the format's own step (25%, never 20%).
    #[test]
    fn a_fraction_percent_axis_gets_quarters() {
        let step = crate::numeral_scale::tick_min_step_for_format(".0%");
        let steps = candidate_steps(0.0, 1.0, step, 0.01, AXIS_K_TIER);
        assert!(steps.iter().any(|s| (s - 0.25).abs() < 1e-9));
        let choices: Vec<(f64, usize, f64)> = steps.iter().map(|&step| choice(0.0, 1.0, step)).collect();
        assert!((choices[pick_by_spacing(&choices, 300.0, 1.0, VERTICAL).unwrap()].0 - 0.25).abs() < 1e-9);
    }

    /// RJ 2026-12-21: on a key, a 2.5 step stands in for a 2 step only, where it lands on both ends that step rounds out to.
    #[test]
    fn a_keys_half_step_replaces_only_a_two_step_on_its_ends() {
        let strip = |hi| key_tick_values(0.0, hi, 6, None);
        // A key prints k where an axis does, from five digits (RJ 2026-12-21), so 250s to 1,000 read whole.
        assert_eq!(strip(1000.0), [0.0, 250.0, 500.0, 750.0, 1000.0]);
        assert_eq!(strip(92.0), [0.0, 25.0, 50.0, 75.0, 100.0]);
        assert_eq!(strip(1.42e9), [0.0, 5e8, 1e9, 1.5e9]);
        assert_eq!(strip(1150.0), [0.0, 200.0, 400.0, 600.0, 800.0, 1000.0, 1200.0]);
        assert_eq!(strip(2.3e7), [0.0, 5e6, 1e7, 1.5e7, 2e7, 2.5e7]);
    }

    /// RJ's cadence ladder (2026-12-18): steps 1, 2, 2.5, 5 × 10^k; 2.5 only where every label prints with no decimal in
    /// compact form (25, 250, 25k, never 2.5k or 0.25); about five drawn ticks.
    #[test]
    fn the_step_is_one_two_two_and_a_half_or_five_by_the_nearest_five_drawn_ticks() {
        let ladder = |lo, hi, count, min_step| nice_tick_values(lo, hi, count, min_step);
        assert!(approx_eq(&ladder(0.0, 100.0, 6, None), &[0.0, 25.0, 50.0, 75.0, 100.0]));
        assert!(approx_eq(&ladder(0.0, 125.0, 6, None), &[0.0, 25.0, 50.0, 75.0, 100.0, 125.0]));
        assert!(approx_eq(&ladder(0.0, 10000.0, 6, None), &[0.0, 2000.0, 4000.0, 6000.0, 8000.0, 10000.0]));
        assert!(approx_eq(&ladder(0.0, 1000.0, 6, None), &[0.0, 250.0, 500.0, 750.0, 1000.0]), "0 to 1,000 prints full digits: 250 is whole");
        assert!(approx_eq(&ladder(0.0, 1.0, 6, None), &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0]));
        assert!(approx_eq(&ladder(40.0, 120.0, 2, None), &[0.0, 50.0, 100.0, 150.0]), "two drawn ticks even at a count of two");
        assert!(approx_eq(&ladder(0.0, 1_000_000.0, 6, None), &[0.0, 200_000.0, 400_000.0, 600_000.0, 800_000.0, 1_000_000.0]), "no 250k step that reaches 1M");
        assert!(approx_eq(&ladder(-1_000_000.0, 0.0, 6, None), &[-1_000_000.0, -800_000.0, -600_000.0, -400_000.0, -200_000.0, 0.0]), "the same for a negative axis");
        assert!(approx_eq(&ladder(0.0, 250000.0, 6, None), &[0.0, 50000.0, 100000.0, 150000.0, 200000.0, 250000.0]));
    }

    #[test]
    fn test_non_zero_origin() {
        // Step 5 draws five ticks inside the domain, the nearest to five.
        assert!(approx_eq(
            &nice_tick_values(99.8, 124.6, 6, None),
            &[95.0, 100.0, 105.0, 110.0, 115.0, 120.0, 125.0]
        ));
    }

    // Values from `nice_tick_values(..., min_step=...)`.
    #[test]
    fn test_min_step_floors_the_step_when_a_rung_lands_inside() {
        assert!(approx_eq(
            &nice_tick_values(0.0, 2.0, 6, Some(1.0)),
            &[0.0, 1.0, 2.0]
        ));
        assert!(approx_eq(
            &nice_tick_values(0.0, 0.3, 6, Some(0.1)),
            &[0.0, 0.1, 0.2, 0.3]
        ));
    }

    #[test]
    fn test_min_step_is_ignored_when_no_floored_rung_lands_inside() {
        assert!(approx_eq(
            &nice_tick_values(0.2, 0.8, 6, Some(1.0)),
            &[0.2, 0.4, 0.6, 0.8]
        ));
    }

    #[test]
    fn test_lo_eq_hi() {
        assert!(approx_eq(&nice_tick_values(0.0, 0.0, 5, None), &[0.0]));
        assert!(approx_eq(&nice_tick_values(1.0, 1.0, 5, None), &[1.0]));
    }

    #[test]
    fn test_zero_crossing() {
        assert!(approx_eq(
            &nice_tick_values(-100.0, 100.0, 5, None),
            &[-100.0, -50.0, 0.0, 50.0, 100.0]
        ));
    }

    #[test]
    fn test_fractional_domain() {
        assert!(approx_eq(
            &nice_tick_values(0.0, 1.0, 5, None),
            &[0.0, 0.5, 1.0]
        ));
    }

    #[test]
    fn test_reverse_domain() {
        assert!(approx_eq(
            &nice_tick_values(4000.0, 0.0, 6, None),
            &[4000.0, 3000.0, 2000.0, 1000.0, 0.0]
        ));
    }

    #[test]
    fn test_few_ticks() {
        assert!(approx_eq(
            &nice_tick_values(0.0, 100.0, 3, None),
            &[0.0, 100.0]
        ));
    }

    #[test]
    fn test_non_aligned_domain() {
        // Nice step forces start below lo.
        assert!(approx_eq(
            &nice_tick_values(1234.0, 5678.0, 4, None),
            &[1000.0, 2000.0, 3000.0, 4000.0, 5000.0, 6000.0]
        ));
    }

    #[test]
    fn d3_ticks_stay_inside_the_domain() {
        // Verified against d3-array: d3.ticks(0, 1641600, 6) — step 2e5,
        // no tick past the stop (the cover-ladder would add 2M).
        assert!(approx_eq(
            &d3_ticks(0.0, 1_641_600.0, 6),
            &[
                0.0,
                200_000.0,
                400_000.0,
                600_000.0,
                800_000.0,
                1_000_000.0,
                1_200_000.0,
                1_400_000.0,
                1_600_000.0
            ]
        ));
        // d3.ticks(0, 1, 5) → fifths via the sub-unit branch.
        assert!(approx_eq(
            &d3_ticks(0.0, 1.0, 5),
            &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0]
        ));
        // Zoomed domain: ticks clamp inside.
        assert!(approx_eq(
            &d3_ticks(113.36, 209.64, 6),
            &[120.0, 140.0, 160.0, 180.0, 200.0]
        ));
    }

    #[test]
    fn test_count_one() {
        // count <= 1 returns [lo].
        assert!(approx_eq(&nice_tick_values(0.0, 100.0, 1, None), &[0.0]));
    }

    #[test]
    fn d3_nice_matches_d3_scale_nice() {
        // Verified against the captured scatter oracle specs (Vega linear
        // scale nice: true = d3 nice with its default count 10):
        // health_scatter x data [0.52, 0.81] nices to [0.52, 0.82] — a
        // count-6 nice would give [0.50, 0.85] and a flush 50% label the
        // scenegraph does not show.
        assert_eq!(d3_nice(0.52, 0.81, 10), (0.52, 0.82));
        // spend_vs_pipeline x [0, 39] → [0, 40].
        assert_eq!(d3_nice(0.0, 39.0, 10), (0.0, 40.0));
        // types_4 x [0, 139] → [0, 140].
        assert_eq!(d3_nice(0.0, 139.0, 10), (0.0, 140.0));
        // Already-nice domain is a fixed point.
        assert_eq!(d3_nice(0.0, 40.0, 10), (0.0, 40.0));
        // One pass gives [-20, 130]; the re-derived step then widens it to 140.
        assert_eq!(d3_nice(-14.0, 127.0, 10), (-20.0, 140.0));
    }

    /// d3-array's `tickStep`: [`tick_increment`] decoded back to a plain
    /// step, sub-unit `−1/step` form included. The 55-year case is the one
    /// `utcTickInterval`'s year rung asks for on a
    /// `2020-01-15 .. 2075-06-29` domain at count 3, where Vega draws
    /// `2040, 2060`.
    #[test]
    fn tick_step_decodes_the_increment() {
        assert_eq!(d3_tick_step(0.0, 100.0, 10), 10.0);
        assert_eq!(d3_tick_step(0.0, 1.0, 10), 0.1);
        assert_eq!(d3_tick_step(2020.04, 2075.49, 3), 20.0);
    }

    #[test]
    fn vega_tick_count_caps_the_count_at_the_domain_span_over_min_step() {
        // [0, 2.16] at tickMinStep 1: floor(2.16) + 1 = 3 ticks' worth.
        assert_eq!(vega_tick_count(0.0, 2.16, 12, Some(1.0)), 3);
        assert_eq!(d3_ticks(0.0, 2.16, 3), vec![0.0, 1.0, 2.0]);
        // A count already below the cap stands.
        assert_eq!(vega_tick_count(0.0, 100.0, 4, Some(1.0)), 4);
        // No tickMinStep leaves the count alone.
        assert_eq!(vega_tick_count(0.0, 2.16, 12, None), 12);
    }

    #[test]
    fn vega_tick_count_reads_a_zero_span_as_one() {
        // `Math.floor(0 / minStep || 1) + 1` is 2.
        assert_eq!(vega_tick_count(5.0, 5.0, 12, Some(1.0)), 2);
    }

    #[test]
    fn vega_tick_count_of_a_descending_domain_draws_nothing() {
        // span(domain) = first - last < 0, so the cap is negative and d3's
        // `ticks` returns [] for a non-positive count.
        let count = vega_tick_count(2.0, 0.0, 12, Some(1.0));
        assert_eq!(count, 0);
        assert!(d3_ticks(2.0, 0.0, count).is_empty());
    }
}
