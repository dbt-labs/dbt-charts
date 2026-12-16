//! The one law that fits text to a width and a line limit.

use std::cell::RefCell;

use d3rs::py_str::is_py_space;

use crate::fonts::{
    measure_text_precise, FontMeasurer, pieces_to_text, split_token_precise, wrap_measured_pieces, WrapPiece,
};

/// Text fitted to a width: the lines to draw and what the fit cost.
#[derive(Debug, Clone, PartialEq)]
pub struct FittedText {
    /// The lines drawn; the last ends in an ellipsis when `cut`.
    pub lines: Vec<String>,
    /// How many lines the text takes with no limit.
    pub natural_lines: usize,
    /// The limit dropped text.
    pub cut: bool,
}

/// `text` wrapped to `width` by `measure` and held to `max_lines` (`None` draws every line).
///
/// Whitespace collapses to single spaces. A word wider than the line breaks after its last
/// seam character that fits, else after its longest fitting prefix. A line's width is the sum
/// of its pieces' measured widths and the spaces between them, never a re-measure of the joined
/// text. Past `max_lines`, the last line holds the rest of the text cut by [`truncate`]. The first
/// error `measure` returns is the error.
///
/// # Panics
/// When `max_lines` is `Some(0)`: a line limit is at least one line.
pub fn fit_lines<E>(
    text: &str,
    width: f64,
    measure: &dyn Fn(&str) -> Result<f64, E>,
    max_lines: Option<usize>,
) -> Result<FittedText, E> {
    assert!(max_lines != Some(0), "fit_lines: max_lines must be at least 1");
    let failed = RefCell::new(None);
    let measured = |piece: &str| match measure(piece) {
        Ok(w) => w,
        Err(e) => {
            failed.borrow_mut().get_or_insert(e);
            0.0
        }
    };
    let fitted = fit_infallible(text, width, &measured, max_lines);
    match failed.into_inner() {
        Some(e) => Err(e),
        None => Ok(fitted),
    }
}

/// [`fit_lines`], except that text taking two lines never leaves a short word alone on the second: the top line's
/// last word moves down to join it, and no more than that. A lone word a third of the width or wider reads as a line,
/// not an orphan, and where the joined line would overflow, the greedy wrap stands.
pub fn fit_without_orphan<E>(
    text: &str,
    width: f64,
    measure: &dyn Fn(&str) -> Result<f64, E>,
    max_lines: Option<usize>,
) -> Result<FittedText, E> {
    let fitted = fit_lines(text, width, measure, max_lines)?;
    if fitted.natural_lines != 2 || fitted.cut || fitted.lines[1].contains(' ') || text.split_whitespace().last() != Some(fitted.lines[1].as_str()) {
        return Ok(fitted);
    }
    if measure(&fitted.lines[1])? >= width / 3.0 {
        return Ok(fitted);
    }
    let Some((top, moved)) = fitted.lines[0].rsplit_once(' ') else { return Ok(fitted) };
    let bottom = format!("{moved} {}", fitted.lines[1]);
    if measure(&bottom)? > width {
        return Ok(fitted);
    }
    Ok(FittedText { lines: vec![top.to_string(), bottom], ..fitted })
}

/// [`fit_lines`] against a font measurer at `size`.
pub fn fit_with(text: &str, width: f64, size: f64, measurer: &FontMeasurer, max_lines: Option<usize>) -> FittedText {
    fit_infallible(text, width, &|t| measure_text_precise(t, size, measurer), max_lines)
}

fn fit_infallible(text: &str, width: f64, measure: &dyn Fn(&str) -> f64, max_lines: Option<usize>) -> FittedText {
    let text = d3rs::py_str::normalize_whitespace(text.trim_matches(is_py_space));
    if text.is_empty() {
        return FittedText { lines: Vec::new(), natural_lines: 0, cut: false };
    }
    let space_width = measure(" ");
    let mut pieces: Vec<WrapPiece> = Vec::new();
    for (word_index, word) in text.split(' ').enumerate() {
        let chunks = crate::word_floor::break_units(word).into_iter().flat_map(|unit| split_token_precise(unit, width, measure));
        for (chunk_index, chunk) in chunks.enumerate() {
            let spaced = word_index > 0 && chunk_index == 0;
            pieces.push(WrapPiece {
                width: measure(&chunk),
                text: chunk,
                separator: if spaced { " " } else { "" }.to_string(),
                separator_width: if spaced { space_width } else { 0.0 },
                meta: None,
                glued: false,
            });
        }
    }
    let lines = wrap_measured_pieces(&pieces, width, false);
    let natural_lines = lines.len();
    match max_lines {
        Some(cap) if natural_lines > cap => {
            let tail: Vec<WrapPiece> = lines[cap - 1..].iter().flatten().cloned().collect();
            let mut drawn: Vec<String> = lines[..cap - 1].iter().map(|l| pieces_to_text(l)).collect();
            drawn.push(
                truncate(&pieces_to_text(&tail), width, |t| Ok::<_, std::convert::Infallible>(measure(t))).unwrap_or_else(|never| match never {}),
            );
            FittedText { lines: drawn, natural_lines, cut: true }
        }
        _ => FittedText { lines: lines.iter().map(|l| pieces_to_text(l)).collect(), natural_lines, cut: false },
    }
}

/// The engine's one truncation law: `text` whole when it measures within `limit`, else its longest
/// character prefix whose right-trimmed text plus `…` fits, else the bare `…`. A cut always ends in
/// the ellipsis, so a reader can tell the text was cut; a lone first character would read as a whole
/// label. Characters stay as authored: a caller that collapses whitespace does so before the call.
pub fn truncate<E>(text: &str, limit: f64, measure: impl Fn(&str) -> Result<f64, E>) -> Result<String, E> {
    if text.is_empty() || measure(text)? <= limit {
        return Ok(text.to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi, mut best) = (0usize, chars.len(), None::<String>);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let prefix: String = chars[..mid].iter().collect();
        let candidate = format!("{}\u{2026}", prefix.trim_end_matches(is_py_space));
        if measure(&candidate)? <= limit {
            best = Some(candidate);
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    Ok(best.unwrap_or_else(|| "\u{2026}".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    /// Every character is 10 px wide.
    fn fit(text: &str, width: f64, max_lines: Option<usize>) -> FittedText {
        let measure = |t: &str| Ok::<_, Infallible>(t.chars().count() as f64 * 10.0);
        fit_lines(text, width, &measure, max_lines).unwrap()
    }

    #[test]
    fn a_two_line_wrap_pulls_one_word_down_to_a_lone_last_word_and_no_more() {
        let measure = |t: &str| Ok::<_, Infallible>(t.chars().count() as f64 * 10.0);
        let f = fit_without_orphan("aaaaaa bbbbbb cc dd", 160.0, &measure, None).unwrap();
        assert_eq!(f.lines, vec!["aaaaaa bbbbbb", "cc dd"]);
        let pair = fit_without_orphan("aaaa bbbb cccc dd ee", 140.0, &measure, None).unwrap();
        assert_eq!(pair.lines, vec!["aaaa bbbb cccc", "dd ee"], "two words below stay as wrapped");
        let wide = fit_without_orphan("a bbbbbbbbbbbbb ccc", 150.0, &measure, None).unwrap();
        assert_eq!(wide.lines, vec!["a bbbbbbbbbbbbb", "ccc"], "a joined line that would overflow keeps the greedy wrap");
        let long = fit_without_orphan("aaaa bbbb cccccccccc", 160.0, &measure, None).unwrap();
        assert_eq!(long.lines, vec!["aaaa bbbb", "cccccccccc"], "a last word a third of the line or wider is no orphan");
    }

    #[test]
    fn a_line_limit_caps_the_lines_and_ends_the_last_in_an_ellipsis() {
        let f = fit("alpha beta gamma delta", 100.0, Some(2));
        assert_eq!(f.lines, ["alpha beta", "gamma del…"]);
        assert!(f.cut);
        assert_eq!(f.natural_lines, 3);
    }

    #[test]
    fn no_limit_draws_every_line_and_cuts_nothing() {
        let f = fit("alpha beta gamma delta", 100.0, None);
        assert_eq!(f.lines, ["alpha beta", "gamma", "delta"]);
        assert!(!f.cut);
        assert_eq!(f.natural_lines, 3);
    }

    #[test]
    fn text_that_fits_the_limit_is_not_cut() {
        let f = fit("alpha beta", 100.0, Some(1));
        assert_eq!((f.lines, f.natural_lines, f.cut), (vec!["alpha beta".to_string()], 1, false));
    }

    #[test]
    fn one_line_cuts_the_whole_text_to_the_width() {
        let f = fit("alpha beta gamma", 100.0, Some(1));
        assert_eq!(f.lines, ["alpha bet…"]);
        assert!(f.cut);
    }

    #[test]
    fn whitespace_collapses_and_empty_text_has_no_lines() {
        assert_eq!(fit("  a \n  b ", 100.0, None).lines, ["a b"]);
        let empty = fit(" \t", 100.0, Some(2));
        assert_eq!((empty.lines, empty.natural_lines, empty.cut), (vec![], 0, false));
    }

    #[test]
    fn a_word_wider_than_the_line_breaks_at_a_seam_then_anywhere() {
        assert_eq!(fit("path/to/file", 70.0, None).lines, ["path/", "to/file"]);
        assert_eq!(fit("abcdefghij", 40.0, None).lines, ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn a_measure_error_is_the_error() {
        let measure = |_: &str| Err::<f64, _>("no such face");
        assert_eq!(fit_lines("a b", 10.0, &measure, None), Err("no such face"));
    }

    #[test]
    #[should_panic(expected = "at least 1")]
    fn a_limit_of_zero_lines_is_refused() {
        fit("a", 10.0, Some(0));
    }

    fn label(text: &str, limit: f64) -> String {
        let measure = |t: &str| Ok::<_, Infallible>(t.chars().count() as f64 * 10.0);
        truncate(text, limit, measure).unwrap()
    }

    #[test]
    fn a_label_keeps_its_characters_whole_when_it_fits_and_cuts_to_an_ellipsis_when_not() {
        assert_eq!(label("1\u{a0}B", 100.0), "1\u{a0}B");
        assert_eq!(label("alpha beta", 70.0), "alpha…");
    }

    #[test]
    fn text_with_no_room_for_a_character_is_the_bare_ellipsis_however_it_is_cut() {
        assert_eq!(label("alpha", 5.0), "\u{2026}");
        assert_eq!(fit("alpha", 5.0, Some(1)).lines, ["\u{2026}"]);
    }

    #[test]
    fn a_cut_after_a_space_drops_the_space_before_the_ellipsis() {
        assert_eq!(label("Net Sales", 50.0), "Net\u{2026}");
    }

    #[test]
    fn the_trim_before_the_ellipsis_is_pythons_whitespace() {
        assert_eq!(label("ab\x1c\x1ccdefgh", 40.0), "ab\u{2026}");
    }

    #[test]
    fn empty_text_stays_empty_under_any_limit() {
        assert_eq!(label("", -1.0), "");
    }
}
