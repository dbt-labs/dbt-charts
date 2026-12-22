//! What every axis's labels share: how a label sits on its anchor, Vega's flush anchor, the parity
//! rule and its measure, and Vega's baseline. [`vega_space`] is the room reserved for a
//! label, which every gutter reads while the ink stays the face's own.

use bind::bound::{Ladder, ValueDomain, ValueScale};

use crate::plot::constants::{LOG_GRID_MIN_GAP_PX, LOG_LABEL_MIN_GAP_PX};
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use scene::Bounds;

/// Where a label's anchor sits along its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Which edge of its text sits on a label's anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Baseline {
    Top,
    Middle,
    Bottom,
}

/// Vega's `labelFlush` with its default `labelFlushOffset` of 0: a label within `threshold` pixels
/// of a range end anchors on it, the nearer end winning a tie; no threshold centers every label
/// (`flush_edge`, with `axis.labels.flush` read through `flush_threshold`).
pub(crate) fn flush_align(x: f64, span: f64, threshold: Option<f64>) -> Align {
    let Some(threshold) = threshold else {
        return Align::Center;
    };
    let (near_start, near_end) = (x.abs(), (span - x).abs());
    if near_start < near_end && near_start <= threshold {
        Align::Left
    } else if near_end <= threshold {
        Align::Right
    } else {
        Align::Center
    }
}

/// Where Vega puts the baseline of a text whose `baseline` edge sits on `anchor`
/// (`baseline_shift`; the ink is the face's own).
pub(crate) fn vega_baseline(anchor: f64, baseline: Baseline, size: f64) -> f64 {
    let edge = match baseline {
        Baseline::Top => "top",
        Baseline::Middle => "middle",
        Baseline::Bottom => "bottom",
    };
    anchor + measure::baseline_shift(edge, size)
}

/// The vertical span Vega reserves for one line of such a text: the font size tall, its top
/// `round(0.8 fs)` above the baseline (`text_ink`). Space is decided on it; the ink
/// is the face's own.
pub(crate) fn vega_line(anchor: f64, baseline: Baseline, size: f64) -> (f64, f64) {
    let top = vega_baseline(anchor, baseline, size) - (0.8 * size).round();
    (top, top + size)
}

/// The box reserved for a label of `rows` rows spanning `x1..x2`: its Vega line
/// ([`vega_line`]) plus a row height for each row after the first, turned `angle` degrees about
/// its anchor `(x, y)` as `vega_bounds::Bounds::rotate` turns it. Gutters are decided on it; the
/// ink is the face's own.
pub(crate) fn vega_space(
    (x1, x2): (f64, f64),
    (x, y): (f64, f64),
    baseline: Baseline,
    size: f64,
    rows: usize,
    angle: f64,
) -> Bounds {
    let (top, bottom) = vega_line(y, baseline, size);
    let flat = Bounds {
        x1,
        y1: top,
        x2,
        y2: bottom + rows.saturating_sub(1) as f64 * crate::text::line_height(size),
    };
    vega_turn(flat, angle, (x, y))
}

/// `vega_bounds::Bounds::rotate`: `b` turned `degrees` about `(x, y)`, flat when 0.
pub(crate) fn vega_turn(b: Bounds, degrees: f64, (x, y): (f64, f64)) -> Bounds {
    if degrees == 0.0 {
        return b;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (dx, dy) = (x - x * cos + y * sin, y - x * sin - y * cos);
    let corners = [(b.x1, b.y1), (b.x1, b.y2), (b.x2, b.y1), (b.x2, b.y2)];
    Bounds::of_points(corners.map(|(px, py)| (cos * px - sin * py + dx, sin * px + cos * py + dy)))
        .expect("four corners")
}

/// The width Vega's parity pass judges a label's text by on the axes that do not shape it (a band
/// axis, a continuous x, a y axis): the shaped advance of the face's upright weight-400 instance in
/// the family as authored, whatever the painted weight and style.
/// A horizontal bar's value axis judges by shaped advances instead (`ValueAxis::shaped_parity`).
pub(crate) fn parity_advance(book: &FontBook, text: &str, font: &Font) -> Result<f64, Diagnostic> {
    let upright = Font {
        weight: Some(400.0),
        italic: false,
        ..*font
    };
    book.run(text, &upright).map(|run| run.advance).map_err(diag::err_internal)
}

/// Vega's `labelOverlap: parity` over label boxes in axis order: while three or more labels remain
/// and any neighboring pair sits closer than `separation` (the larger of the pair's x and y gaps),
/// every odd-indexed survivor goes; once fewer than three remain with the axis's last label gone,
/// that last label shows in place of the last survivor.
pub(crate) fn parity_visible(ink: &[Bounds], separation: f64) -> Vec<bool> {
    let close = |a: &Bounds, b: &Bounds| close(a, b, separation);
    let crowded = |kept: &[usize]| kept.windows(2).any(|w| close(&ink[w[0]], &ink[w[1]]));
    let mut kept: Vec<usize> = (0..ink.len()).collect();
    if kept.len() < 3 || !crowded(&kept) {
        return vec![true; ink.len()];
    }
    while kept.len() >= 3 && crowded(&kept) {
        kept = kept.into_iter().step_by(2).collect();
    }
    let mut visible: Vec<bool> = (0..ink.len()).map(|i| kept.contains(&i)).collect();
    let last = ink.len() - 1;
    if kept.len() < 3 && !visible[last] {
        if kept.len() > 1 {
            visible[kept[kept.len() - 1]] = false;
        }
        visible[last] = true;
    }
    visible
}

/// A value axis's thinning when a rung stands at zero: while three or more labels remain and any neighboring pair sits closer than
/// `separation`, keep every `k`th rung counted from zero (k = 2, 3, ...), so 0 is always labeled (−20,000, 0, 20,000, never
/// −30,000, −10,000, 10,000). `None` where no rung is zero or nothing is crowded, which leaves the labels to Vega's parity rule.
pub(crate) fn zero_parity_visible(values: &[f64], ink: &[Bounds], separation: f64) -> Option<Vec<bool>> {
    let slack = values.iter().fold(0.0_f64, |most, value| most.max(value.abs())) * 1e-9;
    let origin = values.iter().position(|value| value.abs() <= slack)?;
    let crowded = |kept: &[usize]| kept.windows(2).any(|w| close(&ink[w[0]], &ink[w[1]], separation));
    let all: Vec<usize> = (0..ink.len()).collect();
    if all.len() < 3 || !crowded(&all) {
        return None;
    }
    let kept = (2..=ink.len()).map(|k| all.iter().copied().filter(|i| i.abs_diff(origin) % k == 0).collect::<Vec<_>>()).find(|kept| kept.len() > 1 && !crowded(kept))?;
    Some(all.iter().map(|i| kept.contains(i)).collect())
}

/// Whether two label boxes sit closer than `separation` (Vega's `Overlap.js` bound test).
pub(crate) fn close(a: &Bounds, b: &Bounds, separation: f64) -> bool {
    separation > (b.x1 - a.x2).max(a.x1 - b.x2).max(b.y1 - a.y2).max(a.y1 - b.y2)
}

/// Vega's `labelOverlap: greedy` (`Overlap.js`'s greedy reducer, `vega_fit::greedy_visible`) over label boxes in
/// axis order: the first is kept, and each later one is hidden only if it overlaps the last one kept,
/// under the same outer guards as [`parity_visible`]: with fewer than three boxes, or none overlapping,
/// every one stays; and when fewer than three survive with the last one gone, it shows in place of
/// the last survivor.
pub(crate) fn greedy_visible(ink: &[Bounds], separation: f64) -> Vec<bool> {
    let close = |a: &Bounds, b: &Bounds| close(a, b, separation);
    let crowded = |kept: &[usize]| kept.windows(2).any(|w| close(&ink[w[0]], &ink[w[1]]));
    let all: Vec<usize> = (0..ink.len()).collect();
    if all.len() < 3 || !crowded(&all) {
        return vec![true; ink.len()];
    }
    let mut kept: Vec<usize> = Vec::new();
    for &i in &all {
        if kept.last().is_none_or(|&last| !close(&ink[last], &ink[i])) {
            kept.push(i);
        }
    }
    let mut visible: Vec<bool> = all.iter().map(|i| kept.contains(i)).collect();
    let last = ink.len() - 1;
    if kept.len() < 3 && !visible[last] {
        if kept.len() > 1 {
            visible[kept[kept.len() - 1]] = false;
        }
        visible[last] = true;
    }
    visible
}

/// The mantissas a log axis labels before it falls to powers, widest first: each set is tried over the whole axis and
/// the first whose labels all clear the gap wins.
const LOG_MANTISSA_SETS: [&[f64]; 2] = [&[1.0, 2.0, 5.0], &[1.0, 3.0]];

/// d3's `tickFormat` split of each log tick into its power and mantissa.
fn log_split(base: f64, values: &[f64]) -> Vec<(f64, f64)> {
    values
        .iter()
        .map(|&v| {
            let power = v.log(base).round();
            let mantissa = v / base.powf(power);
            (power, if mantissa * base < base - 0.5 { mantissa * base } else { mantissa })
        })
        .collect()
}

fn is_power(mantissa: f64) -> bool {
    (mantissa - 1.0).abs() < 1e-9
}

/// The one walk down a log axis's powers: every power, then every 2nd, 3rd, ... (counted from the base's own exponent 0)
/// while at least two remain, the first stride whose `picked` accepts. Labels and gridlines both thin by it.
fn power_walk<T>(split: &[(f64, f64)], picked: impl Fn(&dyn Fn(f64, f64) -> bool) -> Option<T>) -> Option<T> {
    (1..)
        .map(|n| (n, split.iter().filter(|(p, m)| is_power(*m) && (*p as i64).rem_euclid(n) == 0).count()))
        .take_while(|&(_, powers)| powers >= 2)
        .find_map(|(n, _)| picked(&|p, m| is_power(m) && (p as i64).rem_euclid(n) == 0))
}

/// The rungs of a log axis that are gridlines (and ticks), given `px_per_power` along the axis: all of them while the
/// tightest pair, `base - 1` to `base`, stands [`LOG_GRID_MIN_GAP_PX`] apart; else the powers only, every Nth power
/// when those crowd too. A domain with fewer than two powers has none to thin to and keeps every rung.
pub fn log_grid_visible(base: f64, values: &[f64], px_per_power: f64) -> Vec<bool> {
    let tightest = px_per_power * (base / (base - 1.0)).ln() / base.ln();
    if tightest >= LOG_GRID_MIN_GAP_PX {
        return vec![true; values.len()];
    }
    let split = log_split(base, values);
    let picked = |keep: &dyn Fn(f64, f64) -> bool| -> Option<Vec<bool>> {
        let kept: Vec<f64> = split.iter().filter(|&&(p, m)| keep(p, m)).map(|&(p, _)| p).collect();
        let clear = kept.windows(2).all(|w| (w[1] - w[0]) * px_per_power >= LOG_GRID_MIN_GAP_PX);
        (kept.len() >= 2 && clear).then(|| split.iter().map(|&(p, m)| keep(p, m)).collect())
    };
    power_walk(&split, picked).unwrap_or_else(|| vec![true; values.len()])
}

/// The labels of a log axis at `base`, one set for the whole axis: the first of the mantissas 1-2-5, 1-3, the
/// powers of the base, then every 2nd, 3rd, ... power that gives at least two labels, every one clear of its
/// neighbor by `separation` or [`LOG_LABEL_MIN_GAP_PX`], whichever is wider. With no such set, a lone power inside
/// the domain is labeled alone; with none (a domain inside one decade, say) every rung is a candidate for
/// [`parity_visible`] at `separation`. Labels pick among the rungs given, which a thinned axis has already cut to
/// gridlines, so a label never stands off its gridline.
pub fn log_cadence_visible(base: f64, values: &[f64], ink: &[Bounds], separation: f64) -> Vec<bool> {
    let gap = separation.max(LOG_LABEL_MIN_GAP_PX);
    let split = log_split(base, values);
    let picked = |keep: &dyn Fn(f64, f64) -> bool| -> Option<Vec<bool>> {
        let kept: Vec<usize> = (0..ink.len()).filter(|&i| keep(split[i].0, split[i].1)).collect();
        let clear = kept.windows(2).all(|w| !close(&ink[w[0]], &ink[w[1]], gap));
        (kept.len() >= 2 && clear).then(|| (0..ink.len()).map(|i| kept.contains(&i)).collect())
    };
    let by_mantissa = LOG_MANTISSA_SETS.iter().find_map(|set| picked(&|_, m| set.iter().any(|s| (m - s).abs() < 1e-9)));
    let lone_power = || {
        let powers: Vec<bool> = split.iter().map(|&(_, m)| is_power(m)).collect();
        (powers.iter().filter(|&&p| p).count() == 1).then_some(powers)
    };
    by_mantissa.or_else(|| power_walk(&split, picked)).or_else(lone_power).unwrap_or_else(|| parity_visible(ink, separation))
}

/// The labels of a value axis over `domain` that are drawn, given each label's value, text and box in axis
/// order: a log axis whose rungs are d3's own picks them by mantissa cadence ([`log_cadence_visible`]), and every other axis runs Vega's parity `labelOverlap`. Both run over
/// the labels that print text alone.
pub(crate) fn drawn_labels(domain: &ValueDomain, values: &[f64], texts: &[&str], ink: &[Bounds], separation: f64) -> Vec<bool> {
    let printed: Vec<usize> = (0..texts.len()).filter(|&i| !texts[i].is_empty()).collect();
    let boxes: Vec<Bounds> = printed.iter().map(|&i| ink[i]).collect();
    let survivors = match (domain.scale, &domain.ladder) {
        (ValueScale::Log { base }, Ladder::Log { cadence: true, .. }) => {
            let candidates: Vec<f64> = printed.iter().map(|&i| values[i]).collect();
            log_cadence_visible(base, &candidates, &boxes, separation)
        }
        _ => zero_parity_visible(&printed.iter().map(|&i| values[i]).collect::<Vec<_>>(), &boxes, separation).unwrap_or_else(|| parity_visible(&boxes, separation)),
    };
    let mut visible = vec![false; texts.len()];
    for (&i, shown) in printed.iter().zip(survivors) {
        visible[i] = shown;
    }
    visible
}

/// Vega-Lite's default label anchor on a bottom or top axis for an angle in `[0, 360)`
/// (`defaultLabelAlign` and `defaultLabelBaseline`): centered at 0° and 180°, else the text's
/// start or end on the anchor by which half-turn the angle is in, its middle on the anchor within
/// 45° of vertical and hanging or standing by the side of the axis. The one copy, which
pub fn tilted_anchor(angle: f64, orient_bottom: bool) -> (Align, Baseline) {
    let align = if angle % 180.0 == 0.0 {
        Align::Center
    } else if (0.0 < angle && angle < 180.0) == orient_bottom {
        Align::Left
    } else {
        Align::Right
    };
    let baseline = if (45.0 < angle && angle < 135.0) || (225.0 < angle && angle < 315.0) {
        Baseline::Middle
    } else if (angle <= 45.0 || 315.0 <= angle) == !orient_bottom {
        Baseline::Bottom
    } else {
        Baseline::Top
    };
    (align, baseline)
}

/// Vega-Lite's default label anchor on a left or right axis for an angle in `[0, 360)`
/// (`defaultLabelAlign` and `defaultLabelBaseline`; `vega_fit::vl_y_label_anchor`):
/// centered at 90° and 270°, else the text's start or end on the anchor by which half-turn the
/// angle is in relative to the axis side, and the baseline at the edge facing away from the plot
/// between 45° and 135° (and its mirror), else the middle. The one copy, which
/// `vega_fit::vl_y_label_anchor` reads.
pub fn tilted_y_anchor(angle: f64, orient_left: bool) -> (Align, Baseline) {
    let align = if (angle - 90.0) % 180.0 == 0.0 {
        Align::Center
    } else if (90.0 < angle && angle < 270.0) == orient_left {
        Align::Left
    } else {
        Align::Right
    };
    let baseline = if 45.0 < angle && angle < 135.0 {
        if orient_left { Baseline::Top } else { Baseline::Bottom }
    } else if 225.0 < angle && angle < 315.0 {
        if orient_left { Baseline::Bottom } else { Baseline::Top }
    } else {
        Baseline::Middle
    };
    (align, baseline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_ink::text_ink;

    fn at(center: f64) -> Bounds {
        Bounds { x1: center - 10.0, y1: 0.0, x2: center + 10.0, y2: 11.0 }
    }

    #[test]
    fn greedy_tests_each_candidate_against_the_last_kept_not_its_predecessor() {
        // Right-oriented labels of a log y axis (11px, gap 16) share their right edge; "400M"/"4G" sit
        // 21.36px from the last kept box and go, "500M"/"5G" sit 26.93px from that same box and stay.
        let ys = [345.0, 293.52387074145935, 263.4122654429379, 242.04774148291864, 225.4761292585408, 174.00000000000014, 122.5238707414592, 92.41226544293774, 71.04774148291852, 54.476129258540944, 3.0];
        let ink: Vec<Bounds> = ys.iter().map(|&y| text_ink(0.0, y, 0.0, 11.0, "right", "middle").into()).collect();
        assert_eq!(greedy_visible(&ink, 16.0), [true, true, true, false, true, true, true, true, false, true, true]);
        assert!(greedy_visible(&[], 16.0).is_empty());
        let apart: Vec<Bounds> = (0..5).map(|i| at(i as f64 * 100.0)).collect();
        assert!(greedy_visible(&apart, 16.0).iter().all(|&shown| shown));
    }

    #[test]
    fn a_value_axis_thins_to_every_other_gridline_from_zero() {
        // −30k to 30k, labels 41 px apart under a 45 px gap: every other one from 0, not from the first.
        let ink: Vec<Bounds> = (0..7).map(|i| at(i as f64 * 61.0)).collect();
        let values = [-30.0, -20.0, -10.0, 0.0, 10.0, 20.0, 30.0];
        assert_eq!(zero_parity_visible(&values, &ink, 45.0), Some(vec![false, true, false, true, false, true, false]));
        assert_eq!(zero_parity_visible(&[1.0, 2.0, 3.0], &ink[..3], 45.0), None, "no zero rung: Vega's parity decides");
        // Zero first: 0, 50k, 100k, 150k with labels 61 px apart under a 90 px gap keeps 0 and 100k, not 0 and the last rung.
        assert_eq!(zero_parity_visible(&[0.0, 50.0, 100.0, 150.0], &ink[..4], 45.0 * 2.0), Some(vec![true, false, true, false]));
    }

    #[test]
    fn greedy_hides_nothing_under_three_candidates() {
        assert_eq!(greedy_visible(&[at(0.0), at(5.0)], 16.0), [true, true]);
    }

    #[test]
    fn greedy_shows_the_last_label_in_place_of_the_last_survivor_when_fewer_than_three_survive() {
        let ink = [at(0.0), at(10.0), at(50.0), at(55.0), at(70.0)];
        assert_eq!(greedy_visible(&ink, 16.0), [true, false, false, false, true]);
    }

    #[test]
    fn greedy_leaves_the_last_label_hidden_when_three_survive_without_it() {
        let ink = [at(0.0), at(10.0), at(50.0), at(55.0), at(100.0), at(105.0)];
        assert_eq!(greedy_visible(&ink, 16.0), [true, false, true, false, true, false]);
    }

    #[test]
    fn a_turned_label_takes_the_corner_box_of_its_rotated_corners() {
        // A 60x11 box anchored at its right edge, turned 270 degrees about (100, 6): it hangs below the anchor
        // and spans one font height across it.
        let turned = vega_turn(text_ink(100.0, 6.0, 60.0, 11.0, "right", "middle").into(), 270.0, (100.0, 6.0));
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(turned.x1, 94.0) && near(turned.x2, 105.0) && near(turned.y1, 6.0) && near(turned.y2, 66.0), "{turned:?}");
        // 330 degrees: a right/top box reaches w*cos left and h*sin plus w/2 down.
        let tilted = vega_turn(text_ink(0.0, 0.0, 60.0, 11.0, "right", "top").into(), 330.0, (0.0, 0.0));
        assert!(near(tilted.x1, -60.0 * 0.75_f64.sqrt()), "{tilted:?}");
        assert!(near(tilted.y2, 60.0 * 0.5 + 11.0 * 0.75_f64.sqrt()), "{tilted:?}");
    }
}
