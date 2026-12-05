//! Breaking plain text into lines that fit a width.

use crate::fit::{fit_with, FittedText};
use crate::fonts::FontMeasurer;
use crate::FontBook;

/// `fit_with(...).lines or [text]` against `measurer`, the font
/// `get_font_measurer(family)` loads, and whether the line cap cut the text. Unweighted: its caller,
/// the error card, paints no `font-weight`, so the browser draws it at 400.
pub fn wrap_plain(measurer: &FontMeasurer, text: &str, width: f64, size: f64, max_lines: usize) -> (Vec<String>, bool) {
    let fitted = fit_with(text, width, size, measurer, Some(max_lines));
    if fitted.lines.is_empty() {
        (vec![text.to_string()], false)
    } else {
        (fitted.lines, fitted.cut)
    }
}

/// The title wrap (`prepare_title_text`): the measurer of the face `family` resolves to, instanced at the CSS
/// `weight` the text paints at, whitespace-normalized, at most `max_lines` lines.
pub fn wrap_label(
    book: &FontBook,
    family: &str,
    weight: &str,
    text: &str,
    limit: f64,
    size: f64,
    max_lines: Option<usize>,
) -> Result<FittedText, String> {
    let measurer = book.measurer_at_weight(family, weight)?;
    Ok(fit_with(text, limit, size, &measurer, max_lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "Inter";

    #[test]
    fn a_label_wraps_at_the_weight_it_paints_at() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        );
        let fonts = FontBook::load_dir(dir).expect("shipped fonts load");
        let text = "Quarterly recurring revenue";
        let regular = fonts.measure(text, FAMILY, 14.0).unwrap();
        let wraps_at = |weight: &str| {
            wrap_label(&fonts, FAMILY, weight, text, regular + 0.5, 14.0, None).unwrap().lines.len() > 1
        };
        assert!(!wraps_at("400"), "the regular label fits its own width");
        assert!(wraps_at("700"), "the bold label is wider than that width");
    }
}
