//! Stacked totals and the stacked ladder. Stacking itself (offsets, series order) is
//! `crate::stack`.

use crate::context::Context;
use std::collections::HashMap;
use std::hash::Hash;

use d3rs::ticks::nice_tick_values;

use super::domain::{authored, clip_to_domain, fixed, fixed_to, headroom_top, nice_bounds, Axis, Mark, RungText};
use crate::bound::{
    Authored, Bounds, BoundsReason, Extent, Gutter, Invalid, Ladder, Pin, PinReason, ValueDomain,
    ValueScale, Zero,
};

/// The tallest category total, `rows` being one panel's `(category, measures)` with the
/// category present. A stack piles positives up and negatives down separately, so only
/// positives count. A row of one measure with no value adds nothing; a wide row adds
/// its non-null measures, so a category of nulls totals 0.
pub fn max_total<'a, K: Hash + Eq>(rows: impl IntoIterator<Item = (K, &'a [Option<f64>])>) -> Option<f64> {
    let mut totals: HashMap<K, f64> = HashMap::new();
    for (category, measures) in rows {
        if let [None] = measures {
            continue;
        }
        *totals.entry(category).or_insert(0.0) += measures.iter().flatten().map(|v| v.max(0.0)).sum::<f64>();
    }
    totals.into_values().reduce(f64::max)
}

/// `stack: normalize` forces `.0%` labels unconditionally, bypassing any ruler, baked `tick_label`, or authored
/// `labels.format` (`pin_normalize_axis_format`, which pops the composed `labelExpr`
/// too): neither a ruler's compaction nor an unauthored SI `tick_label` default ever reaches a normalized axis.
pub fn normalized_label(context: &Context, value: f64) -> Result<String, String> {
    crate::formats::locale::d3_format(&context.number_locale, ".0%", value).map_err(|e| format!("normalize tick label: {e}"))
}

/// A normalized bar stack's rungs: the quartiles the bar emitter bakes; an
/// area's normalize axis bakes the domain alone.
pub const NORMALIZE_QUARTILES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// A normalized bar stack's domain: exactly `[0, 1]`, flush at the top, on the quartile rungs. An authored
/// domain never reaches it (`value_domain_and_ticks` returns the unit extent before reading one).
pub fn bar_normalized(text: RungText) -> Result<ValueDomain, Invalid> {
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
/// (`_CartesianTickResolution((), None)`) and no tick-step floor (`ay_floors_tick_step`): Vega ticks it by the plot's size, or, under
/// layers (`counted`), at the theme's count, which the engine keeps there.
pub fn area_normalized(authored: Option<(f64, f64)>, counted: Option<usize>) -> Result<ValueDomain, Invalid> {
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
        ladder: Ladder::BySize { min_step: None, count: counted },
        min: None,
        max: None,
        bounds: Bounds {
            extent,
            reason: BoundsReason::Authored,
        },
        gutter: None,
    })
}

/// The exact top of a zero stack, flush with its tallest total (annotations
/// included). A non-positive total pins nothing.
fn pinned_top(tallest: f64, annotations: &[f64], axis: &Axis, floor: f64) -> Option<f64> {
    let total = annotations.iter().copied().fold(tallest, f64::max);
    (total > 0.0).then(|| headroom_top(total, axis.headroom, axis.percent, (floor, total)))
}

/// Whether the format's `min_step` leaves a negative floor no baked ladder: the floored ladder
/// reaches below the unfloored one, or its first step is the floor's own and a negative reach under half of it is a zero, not a row.
fn ladder_dropped(ticks: &[f64], (tick_min, tick_max, target): (f64, f64, usize), min_step: Option<f64>) -> bool {
    let Some(min_step) = min_step.filter(|_| tick_min < 0.0) else { return false };
    let unfloored = nice_tick_values(tick_min, tick_max, target, None);
    let phantom = ticks.windows(2).next().is_some_and(|w| w[1] - w[0] <= min_step && -tick_min < (w[1] - w[0]) / 2.0);
    ticks[0] < unfloored[0] || phantom
}

/// The stacked domain: zero to the headroom top of the tallest total. `values` is every
/// number on the measure columns (the ladder's floor and data max), `domain_floor` the lowest end the
/// stack reaches (`Stack::floor`), `panel_max` the folded tallest total (`None` falls back to the data
/// max), `annotations` the annotation anchors. `flush_top` pins a zero
/// stack's top to its tallest panel total, headroom 0 included. A floor that would push
/// a ladder rung below the data leaves the ladder to the plot's size.
pub fn linear(
    axis: &Axis,
    values: &[f64],
    domain_floor: f64,
    annotations: &[f64],
    panel_max: Option<f64>,
    flush_top: bool,
    text: RungText,
) -> Result<Option<ValueDomain>, Invalid> {
    let Some(data_max) = values.iter().copied().reduce(f64::max) else {
        return Ok(None);
    };
    // `scale.include` stretches the stack's top as an annotation does, and its floor as a pile below zero does.
    let annotations: &[f64] = &annotations.iter().chain(&axis.include).copied().collect::<Vec<_>>();
    let domain_floor = axis.include.iter().copied().fold(domain_floor, f64::min);
    let tallest = annotations.iter().copied().fold(panel_max.unwrap_or(data_max), f64::max);
    let floor = values.iter().chain(annotations).copied().fold(0.0, f64::min);
    let authored_domain = authored(axis.domain)?;
    let max = panel_max
        .filter(|_| flush_top)
        .and_then(|total| pinned_top(total, annotations, axis, floor))
        .map(|value| Pin { value, reason: PinReason::FlushTop });
    let stacked = match authored_domain {
        Some(authored) => Bounds { extent: authored.extent, reason: BoundsReason::Authored },
        None => {
            let top = max.map_or(tallest, |pin| pin.value);
            // An area stack whose zero is not pinned takes the engine's `d3_nice(floor, total, 10)` floor whatever its ladder steps (`line/layout.rs`'s stacked domain); a zero-pinned one takes the baked ladder's lowest rung (`y_zero_scale`: `zero_anchor_floor`), which rounds below the pile, and the data's floor where no ladder is baked.
            let area_floor = axis.mark == Mark::Plotted && flush_top && axis.values.is_none() && domain_floor < 0.0;
            let low = match (area_floor, axis.zero == Zero::Pinned(true), axis.count) {
                (false, ..) => domain_floor,
                (true, false, _) => d3rs::ticks::d3_nice(domain_floor, tallest, 10).0,
                (true, true, Some(count)) => {
                    let (tick_max, target) = (headroom_top(tallest, axis.headroom, axis.percent, (floor, tallest)), count.target());
                    let ticks = nice_tick_values(floor, tick_max, target, axis.min_step);
                    // A ladder the format's step drops bakes no rung to pin the floor to.
                    let dropped = ladder_dropped(&ticks, (floor, tick_max, target), axis.min_step);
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
        return domain(Ladder::Authored(super::domain::rungs(authored_values, (None, None), text)));
    }
    let Some(count) = axis.count else {
        return domain(Ladder::BySize { min_step: axis.min_step, count: None });
    };
    let target = count.target();
    let (tick_min, tick_max) = match (axis.domain, axis.independent) {
        (Some(authored), _) => authored,
        (None, true) => return domain(Ladder::None),
        (None, false) => (floor, headroom_top(tallest, axis.headroom, axis.percent, (floor, tallest))),
    };
    let ticks = nice_tick_values(tick_min, tick_max, target, axis.min_step);
    if axis.domain.is_some() {
        return domain(fixed(clip_to_domain(&ticks, (tick_min, tick_max)), (None, None), authored_domain.map(|a| a.extent), text)?);
    }
    if ladder_dropped(&ticks, (tick_min, tick_max, target), axis.min_step) {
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
    let bar_text = |ticks: &[f64], drawn: &[f64], top_baked: bool| text(ticks, drawn, top_baked && axis.mark == Mark::Plotted);
    let pinned = domain(fixed_to(ticks, (None, drawn_top), ((axis.mark != Mark::Plotted).then(|| bounds.extent.lo()), (!flush_top).then(|| bounds.extent.hi())), None, &bar_text)?)?;
    Ok(pinned.map(|domain| ValueDomain { min: floor_pin, ..domain }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plot::domain::{Count, Mark};

    fn digits(values: &[f64], _drawn: &[f64], _top_baked: bool) -> Vec<crate::bound::Spelling> {
        values.iter().map(|v| crate::bound::Spelling::plain(v.to_string())).collect()
    }

    fn axis() -> Axis {
        Axis { scale: crate::bound::ValueScale::Linear, zero: Zero::Anchored, headroom: 0.0, percent: false, count: Some(Count::N(5)), values: None, domain: None, include: Vec::new(), min_step: None, independent: false, nice: None, authored_nice: None, floor: None, empty_base: false, mark: Mark::Bar }
    }

    fn rungs(domain: &ValueDomain) -> Vec<f64> {
        match &domain.ladder {
            Ladder::Fixed(fixed) => fixed.rungs().iter().map(|r| r.value).collect(),
            other => panic!("not fixed: {other:?}"),
        }
    }

    #[test]
    fn totals_sum_positives_only() {
        let rows: [(&str, &[Option<f64>]); 4] = [
            ("a", &[Some(3.0)]),
            ("a", &[Some(4.0)]),
            ("a", &[Some(-9.0)]),
            ("b", &[None]),
        ];
        assert_eq!(max_total(rows), Some(7.0));
    }

    #[test]
    fn wide_rows_sum_their_measures_and_a_null_row_totals_zero() {
        let rows: [(&str, &[Option<f64>]); 3] =
            [("a", &[Some(2.0), Some(3.0)]), ("b", &[Some(-1.0), None]), ("c", &[None, None])];
        assert_eq!(max_total(rows), Some(5.0));
        assert_eq!(max_total([("c", &[None, None][..])]), Some(0.0));
        assert_eq!(max_total::<&str>([]), None);
    }

    #[test]
    fn a_normalized_stack_is_the_unit_extent_on_quartile_rungs() {
        let domain = bar_normalized(&digits).unwrap();
        assert_eq!((domain.bounds.extent.lo(), domain.bounds.extent.hi()), (0.0, 1.0));
        assert_eq!(domain.max, Some(Pin { value: 1.0, reason: PinReason::FlushTop }));
        assert_eq!(rungs(&domain), NORMALIZE_QUARTILES);
    }

    #[test]
    fn the_ladder_spans_zero_to_the_headroom_top_of_the_tallest_total() {
        let axis = Axis { headroom: 0.1, ..axis() };
        let domain = linear(&axis, &[3.0, 4.0, 2.0], 0.0, &[], Some(95.0), false, &digits).unwrap().unwrap();
        assert_eq!(rungs(&domain), [0.0, 50.0, 100.0, 150.0]);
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
        let text = |ticks: &[f64], drawn: &[f64], top_baked: bool| {
            *seen.borrow_mut() = Some((ticks.to_vec(), drawn.to_vec()));
            digits(ticks, drawn, top_baked)
        };
        let domain = linear(&axis, &[3.0, 4.0, 2.0], 0.0, &[], Some(95.0), true, &text).unwrap().unwrap();
        assert!(domain.max.is_some_and(|pin| pin.value < 150.0), "the pin sits below the top rung");
        let (ticks, drawn) = seen.into_inner().unwrap();
        assert_eq!(ticks, [0.0, 50.0, 100.0, 150.0]);
        assert_eq!(drawn, [0.0, 50.0, 100.0]);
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
        assert_eq!(domain.min, Some(Pin { value: -1000.0, reason: PinReason::FormatFloor }), "{rungs:?}");
        let free = linear(&axis(), &[1200.0, 800.0, -300.0], -300.0, &[], Some(2000.0), false, &digits).unwrap().unwrap();
        assert_eq!(free.min, None);
    }

    #[test]
    fn a_zero_pinned_area_stack_floors_at_the_ladders_lowest_rung() {
        let area = Axis { mark: Mark::Plotted, ..axis() };
        let pinned = Axis { zero: Zero::Pinned(true), mark: Mark::Plotted, ..axis() };
        let (values, top) = ([150.0, 120.0, -120.0], 300.0);
        let floor = |axis: &Axis| linear(axis, &values, -120.0, &[], Some(top), true, &digits).unwrap().unwrap().bounds.extent.lo();
        assert_eq!(floor(&pinned), nice_tick_values(-120.0, top, 5, None)[0]);
        assert!(floor(&pinned) < -120.0);
        assert_eq!(floor(&area), d3rs::ticks::d3_nice(-120.0, top, 10).0);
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
        assert_eq!(pinned_top(10.0, &[50.0], &Axis { headroom: 0.1, ..axis() }, 0.0), Some(55.00000000000001));
        assert_eq!(pinned_top(0.0, &[], &Axis { headroom: 0.1, ..axis() }, 0.0), None);
    }
}
