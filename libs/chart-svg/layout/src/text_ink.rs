//! Where a single line of text's ink box sits against its anchor, per vega-scenegraph
//! `marks/text.js bound()`: the box top sits at `baseline_shift - round(0.8 * fs)` and spans one
//! `fs`, and horizontally it spans the text's width from the anchor per `align`.

use crate::vega_bounds::Bounds;
use measure::baseline_shift;

/// How far the box's top sits from the anchor's y.
pub fn rise(font_size: f64, baseline: &str) -> f64 {
    baseline_shift(baseline, font_size) - (0.8 * font_size).round()
}

/// How far the box's left edge sits from the anchor's x, for text `width` wide.
pub fn left(width: f64, align: &str) -> f64 {
    match align {
        "center" => -width / 2.0,
        "right" => -width,
        _ => 0.0,
    }
}

/// Ink bounds of a single-line text item: the box spans one `font_size` of height from
/// [`rise`] below the anchor, and `width` from [`left`] of it.
pub fn text_ink(x: f64, y: f64, width: f64, font_size: f64, align: &str, baseline: &str) -> Bounds {
    let (dx, dy) = (left(width, align), rise(font_size, baseline));
    Bounds::new(x + dx, y + dy, x + dx + width, y + dy + font_size)
}

/// [`text_ink`] of a label that paints on `rows` lines: each line after the first adds a line height below.
pub fn text_ink_rows(x: f64, y: f64, width: f64, font_size: f64, align: &str, baseline: &str, rows: usize) -> Bounds {
    let mut ink = text_ink(x, y, width, font_size, align, baseline);
    ink.y2 += rows.saturating_sub(1) as f64 * crate::text::line_height(font_size);
    ink
}

/// How far a text of the given Vega `baseline` hangs above its anchor: the ink rise (`0.8 * font_size`, rounded) less Vega's baseline shift.
pub fn baseline_rise(font_size: f64, baseline: &str) -> f64 {
    -rise(font_size, baseline)
}

/// How far a `middle`-baselined text hangs above its anchor.
pub fn middle_rise(font_size: f64) -> f64 {
    -rise(font_size, "middle")
}

/// How far inside a numeral's digit run a centered label keeps its anchor.
const NUMERAL_GUARD: f64 = 2.0;

/// How far a label centered on its anchor shifts so the anchor stands [`NUMERAL_GUARD`] inside its digit run: `prefix` is the
/// width ahead of the digits, `digits` their run, `whole` the label's. A label whose anchor already stands that far in does
/// not move; a run narrower than two guards is centered on.
pub fn numeral_dx(prefix: f64, digits: f64, whole: f64) -> f64 {
    let anchor = whole / 2.0;
    let target = if digits < 2.0 * NUMERAL_GUARD { prefix + digits / 2.0 } else { anchor.clamp(prefix + NUMERAL_GUARD, prefix + digits - NUMERAL_GUARD) };
    anchor - target
}

/// The width ahead of `text`'s digit run `run` and the run's own, measured by `width` so kerning across the cuts holds.
fn digit_span(text: &str, run: bind::formats::DigitRun, width: impl Fn(&str) -> Result<f64, String>) -> Result<(f64, f64), String> {
    let cut = |chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at);
    let prefix = width(&text[..cut(run.lead)])?;
    Ok((prefix, width(&text[..cut(run.lead + run.len)])? - prefix))
}

/// [`numeral_dx`] of `text` whose digit run is `run` (`lead` chars, then `len`), `whole` wide: `width` is the call that measured
/// `whole`, so kerning across the cuts holds.
pub fn numeral_shift(text: &str, run: bind::formats::DigitRun, whole: f64, width: impl Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
    let (prefix, digits) = digit_span(text, run, width)?;
    Ok(numeral_dx(prefix, digits, whole))
}

/// How far a tick label centered on its gridline shifts so the gridline meets the middle of its digit run `run`: the sign,
/// currency or unit around the numeral hangs outside it.
pub fn numeral_centered(text: &str, run: bind::formats::DigitRun, whole: f64, width: impl Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
    let (prefix, digits) = digit_span(text, run, width)?;
    Ok(whole / 2.0 - prefix - digits / 2.0)
}

/// Where a label's number starts: its first digit, or the sign standing on it.
pub fn number_start(text: &str) -> Option<usize> {
    let at = text.find(|c: char| c.is_ascii_digit())?;
    Some(match text[..at].chars().next_back() {
        Some(sign @ ('-' | '\u{2212}' | '+')) => at - sign.len_utf8(),
        _ => at,
    })
}

/// The width a column's digits lane takes: its widest signed number, prefix left out. A prefix hangs left of the lane, in a
/// table column and on a value axis alike.
pub fn digit_lane(digits: impl IntoIterator<Item = f64>) -> f64 {
    digits.into_iter().fold(0.0, f64::max)
}

/// What each label of a right-aligned column leaves before its digits so its prefix stands left of the [`digit_lane`], where
/// it would stand on the widest number. Only a column that anchors its prefix pads: where every nonzero label wears one, or
/// none does, all are 0. An accounting parenthesis alone is no prefix.
pub fn prefix_gaps(texts: &[&str], width: impl Fn(&str) -> Result<f64, String>) -> Result<Vec<f64>, String> {
    let split: Vec<Option<(bool, &str)>> = texts
        .iter()
        .map(|text| {
            let at = number_start(text)?;
            let prefixed = text[..at].chars().any(|c| !(c.is_whitespace() || c == '('));
            Some((prefixed, &text[at..]))
        })
        .collect();
    if !split.iter().flatten().any(|&(prefixed, digits)| !prefixed && digits.contains(|c: char| matches!(c, '1'..='9'))) {
        return Ok(vec![0.0; texts.len()]);
    }
    let widths = split.iter().map(|part| part.map_or(Ok(0.0), |(_, digits)| width(digits))).collect::<Result<Vec<_>, _>>()?;
    let lane = digit_lane(widths.iter().copied());
    // Under half a pixel is one width: a reservation composes a magnitude word's space only that closely.
    Ok(split.iter().zip(widths).map(|(part, own)| if part.is_some_and(|(prefixed, _)| prefixed) && lane - own >= 0.5 { lane - own } else { 0.0 }).collect())
}

/// How far each label of a left-aligned column moves right so the column stands on its decimal marks: the widest integer part
/// less the label's own. A label's integer part runs to `locale`'s first decimal mark that follows a digit, or where it has none
/// through its last digit; a label with no digit does not move. Read by the digits alone, whatever printed them; `width` measures in the painted face,
/// and `gaps` is what each label's [`prefix_gaps`] already widen it by.
pub fn decimal_shifts(texts: &[&str], gaps: &[f64], locale: &d3rs::format::Locale, width: impl Fn(&str) -> Result<f64, String>) -> Result<Vec<f64>, String> {
    let digit = |c: char| c.is_ascii_digit() || locale.numerals.as_ref().is_some_and(|numerals| numerals.iter().any(|n| n.chars().eq([c])));
    let mut heads = Vec::with_capacity(texts.len());
    for (text, gap) in texts.iter().zip(gaps) {
        let mark = text.match_indices(locale.decimal.as_str()).find(|&(at, _)| !locale.decimal.is_empty() && text[..at].chars().next_back().is_some_and(digit)).map(|(at, _)| at);
        let cut = mark.or_else(|| text.char_indices().rev().find(|&(_, c)| digit(c)).map(|(at, c)| at + c.len_utf8()));
        heads.push(match cut {
            Some(cut) => Some(width(&text[..cut])? + gap),
            None => None,
        });
    }
    let widest = heads.iter().flatten().copied().fold(0.0_f64, f64::max);
    Ok(heads.into_iter().map(|head| head.map_or(0.0, |head| widest - head)).collect())
}

/// `shift` held to `room`, which the fit reserved without it: a slide never carries `ink` past it, so it never widens the plot.
pub fn slide_within(shift: f64, ink: &Bounds, room: &Bounds) -> f64 {
    shift.clamp((room.x1 - ink.x1).min(0.0), (room.x2 - ink.x2).max(0.0))
}

#[cfg(test)]
mod numeral_tests {
    use super::{numeral_centered, numeral_dx, numeral_shift};
    use bind::formats::DigitRun;

    #[test]
    fn an_anchor_already_two_pixels_inside_the_digits_does_not_move() {
        assert_eq!(numeral_dx(6.0, 30.0, 36.0), 0.0);
        assert_eq!(numeral_dx(0.0, 12.0, 12.0), 0.0, "no affix: whole-string centering");
    }

    #[test]
    fn an_anchor_short_of_the_digits_moves_by_the_least_that_puts_it_two_pixels_in() {
        // `$5`: prefix 7, digit 6, whole 13: the anchor at 6.5 sits on the `$`.
        assert_eq!(numeral_dx(7.0, 6.0, 13.0), -2.5, "the label moves left, under the digits");
        // `5 km`: digit 6, tail 20, whole 26: the anchor at 13 sits in the tail.
        assert_eq!(numeral_dx(0.0, 6.0, 26.0), 9.0);
    }

    #[test]
    fn a_run_narrower_than_four_pixels_is_centered_on() {
        assert_eq!(numeral_dx(5.0, 3.0, 20.0), 3.5);
    }

    #[test]
    fn a_tick_label_slides_until_its_gridline_meets_the_middle_of_its_digits() {
        let width = |text: &str| Ok(text.chars().count() as f64 * 6.0);
        // `$5`: the digit spans 6..12, its middle 9; the label's middle is 6.
        assert_eq!(numeral_centered("$5", DigitRun { lead: 1, len: 1 }, 12.0, width), Ok(-3.0));
        // `5m`: the digit spans 0..6, its middle 3; the label's middle is 6.
        assert_eq!(numeral_centered("5m", DigitRun { lead: 0, len: 1 }, 12.0, width), Ok(3.0));
        assert_eq!(numeral_centered("−$5m", DigitRun { lead: 2, len: 1 }, 24.0, width), Ok(-3.0));
    }

    #[test]
    fn the_shift_measures_the_prefix_and_the_prefix_with_digits_in_the_sites_own_call() {
        let width = |text: &str| Ok(text.chars().count() as f64 * 6.0);
        // `$5%`: 3 chars, whole 18, anchor 9; digits span 6..12.
        assert_eq!(numeral_shift("$5%", DigitRun { lead: 1, len: 1 }, 18.0, width), Ok(0.0));
        assert_eq!(numeral_shift("$5 km", DigitRun { lead: 1, len: 1 }, 30.0, width), Ok(5.0));
        assert_eq!(numeral_shift("−$5", DigitRun { lead: 2, len: 1 }, 18.0, width), Ok(-5.0));
    }
}

#[cfg(test)]
mod decimal_tests {
    use super::{decimal_shifts, prefix_gaps};
    use d3rs::format::Locale;

    /// Each character is 10 px wide, the decimal mark 4.
    fn width(text: &str) -> Result<f64, String> {
        Ok(text.chars().map(|c| if c == '.' || c == ',' { 4.0 } else { 10.0 }).sum())
    }

    #[test]
    fn only_an_anchored_prefix_is_padded_to_the_widest_digits() {
        let width = |part: &str| Ok(part.chars().count() as f64);
        // The minus stays on its digits and counts in the lane, as in a table; zero is no bare number.
        assert_eq!(prefix_gaps(&["\u{2212}12,000", "$\u{2212}6,000"], width).unwrap(), vec![0.0, 1.0]);
        assert_eq!(prefix_gaps(&["\u{2212}12,000", "US$ \u{2212}6"], width).unwrap(), vec![0.0, 5.0]);
        assert_eq!(prefix_gaps(&["0", "$\u{2212}6,000"], width).unwrap(), vec![0.0, 0.0]);
        assert_eq!(prefix_gaps(&["$\u{2212}12,000", "$\u{2212}6,000"], width).unwrap(), vec![0.0, 0.0]);
        assert_eq!(prefix_gaps(&["12,000", "$\u{2212}6,000"], width).unwrap(), vec![0.0, 0.0]);
        assert_eq!(prefix_gaps(&["(12,000)", "(6)"], width).unwrap(), vec![0.0, 0.0]);
    }

    #[test]
    fn a_column_stands_on_its_decimal_marks() {
        assert_eq!(decimal_shifts(&["0.0%", "50.0%", "181.8%"], &[0.0; 3], &Locale::en_us(), width).unwrap(), vec![20.0, 10.0, 0.0]);
    }

    #[test]
    fn a_label_with_no_decimal_mark_stands_on_its_last_digit() {
        assert_eq!(decimal_shifts(&["0", "500", "1,500 km"], &[0.0; 3], &Locale::en_us(), width).unwrap(), vec![34.0, 14.0, 0.0]);
    }

    #[test]
    fn a_label_with_no_digit_stays_and_a_lone_label_never_moves() {
        assert_eq!(decimal_shifts(&["n/a", "1.5"], &[0.0; 2], &Locale::en_us(), width).unwrap(), vec![0.0, 0.0]);
        assert_eq!(decimal_shifts(&["$12.5"], &[0.0], &Locale::en_us(), width).unwrap(), vec![0.0]);
    }

    #[test]
    fn a_mark_in_an_affix_is_no_decimal_mark() {
        assert_eq!(decimal_shifts(&["5 hrs.", "10.5 hrs.", "v.10"], &[0.0; 3], &Locale::en_us(), width).unwrap(), vec![24.0, 14.0, 0.0]);
    }

    #[test]
    fn the_mark_is_the_locale_s() {
        let de = Locale { decimal: ",".into(), ..Locale::en_us() };
        assert_eq!(decimal_shifts(&["1.500,5", "0,5"], &[0.0; 2], &de, width).unwrap(), vec![0.0, 34.0]);
    }
}
