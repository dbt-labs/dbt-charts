//! Where a bar chart's tear sits (`resolve/chart/_torn_outlier.py`): the break the value axis ends at, or
//! none when no bar needs tearing, and the shapes a tear cannot represent, which production refuses as
//! `ERR-TORN-OUTLIER-UNSUPPORTED`. The drawing is the layout's; this decides only where and whether.

use std::collections::HashMap;
use std::hash::Hash;

use d3rs::measure_axis::apply_headroom;
use d3rs::ticks::nice_tick_values;
use diagnostic::{diag, Diagnostic};

/// The chart shapes a tear cannot draw, as the `reason` of `ERR-TORN-OUTLIER-UNSUPPORTED`.
pub struct Shape {
    pub stack_normalize: bool,
    pub ranged: bool,
    pub multiples: bool,
    /// A bar layer draws on the shared value scale.
    pub bar_layer_on_shared_scale: bool,
    pub authored_domain: Option<(f64, f64)>,
    pub zero_false: bool,
}

impl Shape {
    /// The first reason in production's order (`resolve_torn_break`).
    fn reason(&self) -> Option<&'static str> {
        let above_zero = self.authored_domain.is_some_and(|(low, _)| low > 0.0);
        [
            (self.stack_normalize, "on a `stack: normalize` chart"),
            (self.ranged, "with `y_start` (ranged bars)"),
            (self.multiples, "with `multiples`"),
            (self.bar_layer_on_shared_scale, "with a bar layer on the shared axis_y scale"),
            (above_zero, "with an authored axis_y domain above zero"),
            (self.zero_false, "with `axis_y.scale.continuous.zero: false`"),
        ]
        .into_iter()
        .find_map(|(shaped, reason)| shaped.then_some(reason))
    }
}

/// `bar_extents`: each bar's positive length (a stack's positive pile when `stacked`) and the lowest negative end
/// (0 when no bar hangs below zero). `cells` are `(category, value)`, a null value left out.
pub fn bar_extents<K: Eq + Hash>(cells: impl IntoIterator<Item = (K, f64)>, stacked: bool) -> (Vec<f64>, f64) {
    let (mut extents, mut floor) = (Vec::new(), 0.0_f64);
    let (mut positive, mut negative): (HashMap<K, f64>, HashMap<K, f64>) = (HashMap::new(), HashMap::new());
    for (category, value) in cells {
        match (stacked, value < 0.0) {
            (true, true) => *negative.entry(category).or_default() += value,
            (true, false) => *positive.entry(category).or_default() += value,
            (false, true) => floor = floor.min(value),
            (false, false) => extents.push(value),
        }
    }
    extents.extend(positive.into_values());
    (extents, negative.into_values().fold(floor, f64::min))
}

/// Where the tear sits and, when the plot reaches below zero, its low end (`TornPlan`).
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub break_value: f64,
    pub domain_min: Option<f64>,
}

/// `resolve_torn_break`: the chart's tear, or `None` for a chart that draws untorn.
/// `layer_values` are those of layers sharing the bars' scale.
#[allow(clippy::too_many_arguments)]
pub fn resolve(chart_id: &str, shape: &Shape, extents: &[f64], floor: f64, (headroom, median_multiplier): (Option<f64>, Option<f64>), layer_values: &[f64]) -> Result<Option<Plan>, Diagnostic> {
    if let Some(reason) = shape.reason() {
        return Err(diag::err_torn_outlier_unsupported(chart_id, reason));
    }
    let highest = |values: &[f64]| values.iter().copied().reduce(f64::max);
    let (break_value, domain_min) = match shape.authored_domain {
        Some((low, high)) => ((highest(extents).unwrap_or(0.0) > high).then_some(high), Some(low)),
        None => {
            let floor = layer_values.iter().copied().fold(floor, f64::min);
            (pick_break(extents, headroom, median_multiplier, highest(layer_values)), (floor < 0.0).then(|| apply_negative(floor, headroom)))
        }
    };
    let Some(break_value) = break_value else { return Ok(None) };
    refuse_values_past(chart_id, break_value, layer_values, "a layer value")?;
    Ok(Some(Plan { break_value, domain_min }))
}

/// `_headroom_floor`.
pub fn apply_negative(floor: f64, headroom: Option<f64>) -> f64 {
    d3rs::measure_axis::apply_negative_headroom(floor, headroom)
}

/// `pick_torn_break`: the value the measure axis ends at, or `None` when no bar needs tearing. A bar tears when it
/// is at least `median_multiplier` times the median bar (`None` turns tearing off); the break is the headroom-expanded
/// top of the bars that stay and `layer_top`, and headroom that lifts it past the shortest torn bar leaves nothing to tear.
pub fn pick_break(extents: &[f64], headroom: Option<f64>, median_multiplier: Option<f64>, layer_top: Option<f64>) -> Option<f64> {
    let cutoff = median_multiplier? * median(extents)?;
    let kept = extents.iter().copied().filter(|v| *v < cutoff).reduce(f64::max)?;
    let shortest_torn = extents.iter().copied().filter(|v| *v >= cutoff).reduce(f64::min)?;
    let break_value = apply_headroom(layer_top.map_or(kept, |top| kept.max(top)), headroom);
    (break_value < shortest_torn).then_some(break_value)
}

/// `plan_off_chart`'s break, for a `variant: torn` chart: a pinned axis maximum a bar passes, else [`pick_break`].
pub fn off_chart_break(extents: &[f64], (headroom, median_multiplier): (Option<f64>, Option<f64>), authored_domain: Option<(f64, f64)>, layer_top: Option<f64>) -> Option<f64> {
    match authored_domain {
        Some((_, high)) => extents.iter().copied().reduce(f64::max).unwrap_or(0.0).gt(&high).then_some(high),
        None => pick_break(extents, headroom, median_multiplier, layer_top),
    }
}

/// Python's `statistics.median`.
fn median(values: &[f64]) -> Option<f64> {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let middle = ordered.len() / 2;
    match ordered.len() {
        0 => None,
        n if n % 2 == 1 => Some(ordered[middle]),
        _ => Some((ordered[middle - 1] + ordered[middle]) / 2.0),
    }
}

/// `refuse_values_past`: a value past the break has no place on a plot that ends there.
pub fn refuse_values_past(chart_id: &str, break_value: f64, values: &[f64], what: &str) -> Result<(), Diagnostic> {
    match values.iter().copied().filter(|value| *value > break_value).reduce(f64::max) {
        Some(past) => Err(diag::err_torn_outlier_unsupported(chart_id, format!("with {what} at {}, past the break at {}", general(past), general(break_value)))),
        None => Ok(()),
    }
}

/// Python's `format(x, "g")`: six significant digits, trailing zeros dropped.
fn general(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let exponent = value.abs().log10().floor() as i32;
    if !(-4..6).contains(&exponent) {
        let text = format!("{value:.5e}");
        let (mantissa, power) = text.split_once('e').expect("exponent form");
        let mantissa = if mantissa.contains('.') { mantissa.trim_end_matches('0').trim_end_matches('.') } else { mantissa };
        let power: i32 = power.parse().expect("an exponent");
        return format!("{mantissa}e{}{:02}", if power < 0 { '-' } else { '+' }, power.abs());
    }
    let text = format!("{:.*}", (5 - exponent).max(0) as usize, value);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

/// `torn_ticks`: the measure axis ladder up to the break, nothing past it. Below zero it keeps to `domain_min`,
/// except on a stack, whose zero-anchored floor is the ladder's first rung and must not sit above its negative pile.
/// `authored` is the authored `scale.values` ladder, `count` the resolved `ticks.count` (`None`: no ticks).
pub fn ticks(authored: Option<&[f64]>, count: Option<usize>, min_step: Option<f64>, break_value: f64, domain_min: Option<f64>, stacked: bool) -> Vec<f64> {
    let low = domain_min.unwrap_or(0.0);
    if let Some(authored) = authored {
        return authored.iter().copied().filter(|v| low <= *v && *v <= break_value).collect();
    }
    let Some(count) = count else { return Vec::new() };
    let ladder = nice_tick_values(low, break_value, count, min_step);
    if stacked { ladder } else { ladder.into_iter().filter(|v| *v >= low).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases of production's `test_torn_outlier.py` (`pick_torn_break`).
    #[test]
    fn the_break_is_picked_as_production_picks_it() {
        type Case<'a> = (&'a [f64], Option<f64>, Option<f64>, Option<f64>);
        let cases: [Case; 6] = [
            (&[108.0, 10.0, 9.0, 8.0, 6.0], Some(12.0), None, Some(10.0)),
            (&[107.0, 10.0, 9.0, 8.0, 6.0], Some(12.0), None, None),
            (&[100.0, 10.0, 9.0, 8.0], Some(4.0), Some(0.1), Some(11.0)),
            (&[900.0, 700.0, 10.0, 9.0, 8.0, 7.0, 6.0], Some(12.0), None, Some(10.0)),
            (&[1000.0, 1.0], Some(12.0), None, None),
            (&[100.0, 10.0, 9.0, 8.0], None, None, None),
        ];
        for (extents, multiplier, headroom, expected) in cases {
            let picked = pick_break(extents, headroom, multiplier, None);
            assert!(picked.zip(expected).is_none_or(|(p, e)| (p - e).abs() < 1e-9) && picked.is_some() == expected.is_some(), "{extents:?}: {picked:?}");
        }
        assert_eq!(pick_break(&[30.0, 10.0, 9.0, 8.0], Some(2.5), Some(3.0), None), None);
    }

    #[test]
    fn a_layer_value_lifts_the_break_and_one_past_it_is_refused() {
        let lifted = pick_break(&[100.0, 10.0, 9.0, 8.0], None, Some(4.0), Some(40.0));
        assert_eq!(lifted, Some(40.0));
        let shape = Shape { stack_normalize: false, ranged: false, multiples: false, bar_layer_on_shared_scale: false, authored_domain: Some((0.0, 20.0)), zero_false: false };
        let error = resolve("c", &shape, &[100.0, 10.0], 0.0, (None, Some(12.0)), &[25.0]).unwrap_err();
        assert_eq!(error, diag::err_torn_outlier_unsupported("c", "with a layer value at 25, past the break at 20"));
    }

    #[test]
    fn each_unsupported_shape_names_its_reason() {
        let base = || Shape { stack_normalize: false, ranged: false, multiples: false, bar_layer_on_shared_scale: false, authored_domain: None, zero_false: false };
        let cases = [
            (Shape { stack_normalize: true, ..base() }, "on a `stack: normalize` chart"),
            (Shape { ranged: true, ..base() }, "with `y_start` (ranged bars)"),
            (Shape { multiples: true, ..base() }, "with `multiples`"),
            (Shape { bar_layer_on_shared_scale: true, ..base() }, "with a bar layer on the shared axis_y scale"),
            (Shape { authored_domain: Some((1.0, 9.0)), ..base() }, "with an authored axis_y domain above zero"),
            (Shape { zero_false: true, ..base() }, "with `axis_y.scale.continuous.zero: false`"),
        ];
        for (shape, reason) in cases {
            assert_eq!(resolve("c", &shape, &[], 0.0, (None, None), &[]).unwrap_err(), diag::err_torn_outlier_unsupported("c", reason));
        }
    }

    #[test]
    fn extents_are_bars_or_category_piles_and_the_floor_is_the_lowest_negative() {
        let cells = [("a", 5.0), ("a", 7.0), ("b", -3.0), ("b", -4.0), ("b", 2.0)];
        let (mut plain, floor) = bar_extents(cells, false);
        plain.sort_by(f64::total_cmp);
        assert_eq!((plain, floor), (vec![2.0, 5.0, 7.0], -4.0));
        let (mut stacked, floor) = bar_extents(cells, true);
        stacked.sort_by(f64::total_cmp);
        assert_eq!((stacked, floor), (vec![2.0, 12.0], -7.0));
    }

    #[test]
    fn an_authored_domain_is_the_break_only_where_a_bar_passes_it() {
        let shape = Shape { stack_normalize: false, ranged: false, multiples: false, bar_layer_on_shared_scale: false, authored_domain: Some((-5.0, 40.0)), zero_false: false };
        assert_eq!(resolve("c", &shape, &[90.0, 5.0], 0.0, (None, None), &[]).unwrap(), Some(Plan { break_value: 40.0, domain_min: Some(-5.0) }));
        assert_eq!(resolve("c", &shape, &[30.0, 5.0], 0.0, (None, None), &[]).unwrap(), None);
    }

    #[test]
    fn ticks_stop_at_the_break_and_an_authored_ladder_is_cut_to_it() {
        assert_eq!(ticks(Some(&[0.0, 5.0, 10.0, 20.0]), Some(5), None, 10.0, None, false), vec![0.0, 5.0, 10.0]);
        assert_eq!(ticks(None, None, None, 10.0, None, false), Vec::<f64>::new());
        assert_eq!(ticks(None, Some(3), None, 10.0, None, false), vec![0.0, 5.0, 10.0]);
    }

    #[test]
    fn a_number_prints_as_python_g_does() {
        for (value, text) in [(25.0, "25"), (0.5, "0.5"), (1234567.0, "1.23457e+06"), (0.00001, "1e-05"), (12.34, "12.34")] {
            assert_eq!(general(value), text);
        }
    }
}
