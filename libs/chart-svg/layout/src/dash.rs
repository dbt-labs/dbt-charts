//! A stroke's authored `dasharray` as Vega's SVG renderer writes it: the list
//! `bind::dash` parses (below bind so the line's bind reads
//! it too), the attribute value its lengths print as, and the one law that stretches a dashed stroke so it starts and ends on ink.

pub use bind::dash::parse;
use d3rs::js_math::js_round;

use crate::plot::constants::{LIGHT_INK_DASH_PX, LIGHT_INK_GAP_PX, LIGHT_INK_LINE_WIDTH_PX};

/// A dash length as JavaScript prints it: `String(number)`, with `NaN` and
/// `Infinity` spelled out and negative zero as `0`.
fn js_length(v: f64) -> String {
    if v.is_nan() {
        "NaN".to_string()
    } else if v.is_infinite() {
        if v > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        d3rs::js_math::js_number_string(v + 0.0)
    }
}

/// The `stroke-dasharray` attribute value Vega's SVG renderer writes: each
/// length as a JavaScript number, comma-joined. A length that never reached
/// the expression (an authored non-finite one) crossed JSON as `null` and
/// prints empty.
pub fn svg_value(dashes: &[f64], fitted: bool) -> String {
    dashes
        .iter()
        .map(|v| if v.is_finite() || fitted { js_length(*v) } else { String::new() })
        .collect::<Vec<_>>()
        .join(",")
}

/// A dashed legend swatch shows two cycles of its pattern, and is never shorter than the solid line glyph.
const SWATCH_CYCLES: f64 = 2.0;
const SWATCH_MIN_LEN: f64 = 20.0;
/// The stroke of a legend symbol (`VEGA_SYMBOL_STROKE_WIDTH`).
const SWATCH_STROKE: f64 = 1.5;

/// The dash lengths of a light-ink line: the short dashes and gaps of its dither.
const LIGHT_INK: [f64; 2] = [LIGHT_INK_DASH_PX, LIGHT_INK_GAP_PX];

/// The stroke of a light-ink line, a gray series' (`bound::Series::gray`): one fixed thin dither in `ink`, butt-capped so each dash
/// keeps its length, whatever the series' own width or slot.
pub fn light_ink(ink: &str, join: &str) -> scene::Attrs {
    scene::Attrs::new()
        .set("fill", "none")
        .set("stroke", ink)
        .num("stroke-width", LIGHT_INK_LINE_WIDTH_PX)
        .set("stroke-linecap", "butt")
        .set("stroke-linejoin", join)
        .set("stroke-dasharray", svg_value(&LIGHT_INK, false))
}

/// A light-ink line's legend swatch centered on `at`: a segment of the dither [`light_ink`] draws, as long as a dash swatch.
pub fn light_ink_swatch(ink: &str, at: (f64, f64), scale: f64) -> scene::Node {
    let d = crate::scene_path::scene_path(&d3rs::vega_symbol::VegaSymbol::Stroke.draw((swatch_len(&LIGHT_INK) * scale).powi(2)));
    scene::Node::path(scene::Role::Legend, d, light_ink(ink, "round")).translate(at.0, at.1)
}

/// The reach of a [`light_ink_swatch`] at `scale`: its length.
pub fn light_ink_swatch_len(scale: f64) -> f64 {
    swatch_len(&LIGHT_INK) * scale
}

/// The length of a dash swatch: two cycles of `lengths` (a list of odd length repeats to even, as SVG reads it), at least the
/// solid line glyph's.
pub fn swatch_len(lengths: &[f64]) -> f64 {
    let cycle: f64 = lengths.iter().sum::<f64>() * if lengths.len() % 2 == 1 { 2.0 } else { 1.0 };
    (SWATCH_CYCLES * cycle).max(SWATCH_MIN_LEN)
}

/// The swatch cell a legend holding dash swatches up to `widest` long takes: the segment and its stroke, at least the font size
/// (`legend_grid`'s `widest_dash`).
pub fn swatch_cell(widest: f64, font_size: f64) -> f64 {
    (widest + SWATCH_STROKE).ceil().max(font_size)
}

/// A dash legend swatch centered on `at`: a segment of [`swatch_len`] of `lengths` in `fill`, round-capped and dashed as `pattern`
/// writes the attribute unless that is empty (an engine's is [`svg_value`] of the lengths).
pub fn swatch(lengths: &[f64], pattern: &str, fill: &str, at: (f64, f64), scale: f64) -> scene::Node {
    let attrs = scene::Attrs::new().set("fill", fill).set("stroke", fill).num("stroke-width", SWATCH_STROKE).set("stroke-linecap", "round");
    let attrs = attrs.set_if(!pattern.is_empty(), "stroke-dasharray", pattern);
    let d = crate::scene_path::scene_path(&d3rs::vega_symbol::VegaSymbol::Stroke.draw((swatch_len(lengths) * scale).powi(2)));
    scene::Node::path(scene::Role::Legend, d, attrs).translate(at.0, at.1)
}

/// `dashes` rescaled to fit a stroke `length` px long. An odd list repeats first (SVG
/// repeats it, so its last entry is a gap); a list with no ink is returned as repeated.
///
/// An open stroke holds `n` periods less the trailing gap, so ink sits on both ends. A
/// `closed` outline holds exactly `n` periods, so the pattern closes the loop with no seam.
/// `n` is the period count nearest the authored pattern, at least one. The scale is
/// `d*length/(n*period-tail)`, in JavaScript's arithmetic (`round` passes a NaN on),
/// because a disconnected step-band plateau's fit is a Vega expression.
pub fn fit(dashes: &[f64], length: f64, closed: bool) -> Vec<f64> {
    let repeated: Vec<f64> = if dashes.len() % 2 == 1 { [dashes, dashes].concat() } else { dashes.to_vec() };
    if repeated.iter().step_by(2).sum::<f64>() == 0.0 {
        return repeated;
    }
    let period: f64 = repeated.iter().sum();
    let tail = if closed { 0.0 } else { repeated[repeated.len() - 1] };
    let rounded = js_round((length + tail) / period);
    let periods = if rounded.is_nan() { rounded } else { rounded.max(1.0) };
    let scaled_period = periods * period - tail;
    repeated.iter().map(|d| d * length / scaled_period).collect()
}

/// [`fit`] for an authored stroke: `dashes` stretched to a stroke `length` px long, or as they are
/// when the stroke has no length or the pattern no ink.
pub fn fit_list(dashes: &[f64], length: f64, closed: bool) -> Vec<f64> {
    if length <= 0.0 || dashes.iter().step_by(2).sum::<f64>() == 0.0 {
        return dashes.to_vec();
    }
    fit(dashes, length, closed)
}

/// [`fit_list`] over an engine `stroke-dasharray` (comma- or space-joined numbers), printed as
/// JavaScript numbers, comma-joined. A list Vega writes as it is (empty, a non-finite length printed
/// as nothing, a negative length) has no pattern to stretch and stays as is.
pub fn fit_pattern(pattern: &str, length: f64, closed: bool) -> String {
    let lengths: Vec<f64> = pattern.split([',', ' ']).filter(|n| !n.is_empty()).map(|n| n.parse().expect("an engine dasharray is numbers")).collect();
    let unfittable = pattern.is_empty() || pattern.split(',').any(str::is_empty) || lengths.iter().any(|v| !v.is_finite() || *v < 0.0);
    if unfittable || length <= 0.0 || lengths.iter().step_by(2).sum::<f64>() == 0.0 {
        return pattern.to_string();
    }
    fit(&lengths, length, closed).iter().map(|v| d3rs::js_math::js_number_string(v + 0.0)).collect::<Vec<_>>().join(",")
}

/// `attrs` with its `stroke-dasharray`, when it has one, stretched to a stroke `length` px long.
pub fn fit_attrs(attrs: scene::Attrs, length: f64, closed: bool) -> scene::Attrs {
    attrs.map_values(&["stroke-dasharray"], |pattern| fit_pattern(pattern, length, closed))
}

/// A line from `from` to `to`, its dash fitted to its length.
pub fn line(role: scene::Role, from: (f64, f64), to: (f64, f64), attrs: scene::Attrs) -> scene::Node {
    let length = (to.0 - from.0).hypot(to.1 - from.1);
    scene::Node::line(role, from, to, fit_attrs(attrs, length, false))
}

/// The outline length of a `w` by `h` rectangle with corner radius `rx` (clamped to half the
/// shorter side, as SVG draws it).
pub fn rect_perimeter(w: f64, h: f64, rx: f64) -> f64 {
    let r = rx.min(w / 2.0).min(h / 2.0).max(0.0);
    2.0 * (w + h) - (8.0 - std::f64::consts::TAU) * r
}

/// `svg_utils.border_dash_attrs`: the one builder of a dashed border's stroke attributes. Empty (solid, the
/// default) when `dash_array` is unset, gated on that field alone, never on the border's width. Otherwise `stroke-dasharray`, then
/// `stroke-linecap` and `stroke-dashoffset` when set. Dashes and the offset print as `{:g}` (`format_g`). A closed outline's pattern
/// is stretched to whole periods around its `perimeter`; `None` is a stroke that is not a closed box (a tab bar's rail), which keeps
/// the authored pattern.
pub fn border_dash_pairs(dash_array: Option<&[f64]>, line_cap: Option<&str>, dash_offset: Option<f64>, perimeter: Option<f64>) -> Vec<(&'static str, String)> {
    let Some(dash_array) = dash_array else {
        return Vec::new();
    };
    let dashes = match perimeter {
        Some(perimeter) => fit_list(dash_array, perimeter, true),
        None => dash_array.to_vec(),
    };
    let mut pairs = vec![("stroke-dasharray", dashes.iter().map(|v| d3rs::py_float::format_g(*v)).collect::<Vec<_>>().join(","))];
    if let Some(line_cap) = line_cap {
        pairs.push(("stroke-linecap", line_cap.to_string()));
    }
    if let Some(dash_offset) = dash_offset {
        pairs.push(("stroke-dashoffset", d3rs::py_float::format_g(dash_offset)));
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dash_swatch_is_two_cycles_long_and_no_shorter_than_a_solid_one() {
        assert_eq!(swatch_len(&[]), 20.0);
        assert_eq!(swatch_len(&[6.0, 3.0]), 20.0);
        assert_eq!(swatch_len(&[20.0, 10.0]), 60.0);
        assert_eq!(swatch_len(&[10.0, 5.0, 5.0]), 80.0);
        assert_eq!(swatch_cell(56.0, 11.0), 58.0);
    }

    #[test]
    fn svg_value_prints_what_javascript_prints() {
        assert_eq!(svg_value(&[5.0, 4.5, 0.0], false), "5,4.5,0");
        assert_eq!(svg_value(&[-0.0, 5.0], false), "0,5");
        assert_eq!(svg_value(&[1e-7, 1e21], false), "1e-7,1e+21");
        assert_eq!(svg_value(&[1e-6, 1e20], false), "0.000001,100000000000000000000");
        assert_eq!(svg_value(&[5.0, f64::INFINITY, f64::NAN], false), "5,,");
        assert_eq!(svg_value(&[f64::NAN, f64::NEG_INFINITY], true), "NaN,-Infinity");
    }

    #[test]
    fn an_open_stroke_holds_n_dashes_and_n_less_one_gaps() {
        let fitted = fit(&[6.0, 3.0], 100.0, false);
        let n = 11.0; // round((100 + 3) / 9)
        assert!((n * (fitted[0] + fitted[1]) - fitted[1] - 100.0).abs() < 1e-9, "{fitted:?}");
    }

    #[test]
    fn a_closed_outline_holds_n_whole_periods() {
        let fitted = fit(&[6.0, 3.0], 100.0, true);
        let n = 11.0; // round(100 / 9)
        assert!((n * (fitted[0] + fitted[1]) - 100.0).abs() < 1e-9, "{fitted:?}");
    }

    #[test]
    fn an_odd_list_repeats_and_a_list_without_ink_is_left_alone() {
        assert_eq!(fit(&[4.0], 40.0, true), [4.0, 4.0]);
        assert_eq!(fit(&[0.0, 5.0], 50.0, false), [0.0, 5.0]);
    }

    #[test]
    fn a_rounded_rect_swaps_each_corner_for_a_quarter_arc() {
        assert_eq!(rect_perimeter(20.0, 10.0, 0.0), 60.0);
        assert!((rect_perimeter(20.0, 10.0, 2.0) - (60.0 - 8.0 * 2.0 + std::f64::consts::TAU * 2.0)).abs() < 1e-12);
        assert!((rect_perimeter(10.0, 10.0, 99.0) - 10.0 * std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn a_stroke_shorter_than_one_period_still_holds_one_dash() {
        let fitted = fit(&[5.0, 4.0], 1.8, false);
        assert!((fitted[0] - 5.0 * 1.8 / 5.0).abs() < 1e-12, "{fitted:?}");
    }

    #[test]
    fn a_pattern_stretches_to_a_line_and_a_loop() {
        assert_ne!(fit_pattern("6,3", 100.0, false), fit_pattern("6,3", 100.0, true));
        assert_eq!(fit_pattern("0,5", 100.0, false), "0,5");
        assert_eq!(fit_pattern("6,3", 0.0, false), "6,3");
    }
}
