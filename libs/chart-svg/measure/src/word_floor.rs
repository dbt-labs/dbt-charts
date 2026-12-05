//! The narrowest a text column can be: the widest word it cannot break.

use crate::{Measure, Typeface};

/// Longer tokens are opaque IDs or base64 chunks that would force a floor no
/// column could reach.
const MAX_TOKEN_CHARS: usize = 40;

/// Whether a token may set a floor: not a URL, and no unit of it longer than
/// [`MAX_TOKEN_CHARS`] once cut at its break opportunities.
fn sets_floor(token: &str) -> bool {
    !token.starts_with("http://")
        && !token.starts_with("https://")
        && break_units(token).iter().all(|unit| unit.chars().count() <= MAX_TOKEN_CHARS)
}

/// Ideographs, kana, hangul and fullwidth forms: UAX #14's `ID` class, which may break from either neighbor.
fn is_ideographic(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x303F | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// UAX #14's `CL`, `NS`, `EX` and `IN` for the ideographic set: punctuation, the prolonged-sound mark and small kana never start a line.
fn never_starts_line(c: char) -> bool {
    "、。，．・：；？！ー）」』】〕〉》〙〗｝］゛゜ゝゞヽヾ々ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ‥…".contains(c)
}

/// UAX #14's `OP`: an opening bracket never ends a line.
fn never_ends_line(c: char) -> bool {
    "（「『【〔〈《〘〖｛［".contains(c)
}

/// The pieces of `word` a line may break between: after an ideographic character unless the next never starts a line, and
/// before one unless the previous never ends a line. A word without ideographs is one piece.
pub fn break_units(word: &str) -> Vec<&str> {
    let mut units = Vec::new();
    let mut start = 0;
    let mut previous: Option<char> = None;
    for (at, c) in word.char_indices() {
        if let Some(before) = previous {
            if (is_ideographic(before) || is_ideographic(c)) && !never_starts_line(c) && !never_ends_line(before) {
                units.push(&word[start..at]);
                start = at;
            }
        }
        previous = Some(c);
    }
    if start < word.len() {
        units.push(&word[start..]);
    }
    units
}

/// The widest unbreakable unit of `text` that [`sets_floor`] admits (a whitespace token, cut where [`break_units`] allows),
/// and its width under `width`; `(0.0, "")` when none qualifies. The measurer is the caller's: a table measures raw advances.
pub fn widest_word_with(text: &str, mut width: impl FnMut(&str) -> Result<f64, String>) -> Result<(f64, &str), String> {
    let mut widest = (0.0_f64, "");
    for token in text.split_whitespace().filter(|t| sets_floor(t)) {
        for unit in break_units(token) {
            let unit_width = width(unit)?;
            if unit_width > widest.0 {
                widest = (unit_width, unit);
            }
        }
    }
    Ok(widest)
}

impl Measure<'_> {
    /// [`widest_word_with`] under the book's measure.
    pub fn widest_word<'t>(&self, text: &'t str, face: Typeface, size: f64) -> Result<(f64, &'t str), String> {
        widest_word_with(text, |token| self.fonts.measure_in(token, face, size))
    }

    /// The width of [`Self::widest_word`].
    pub fn widest_token(&self, text: &str, face: Typeface, size: f64) -> Result<f64, String> {
        Ok(self.widest_word(text, face, size)?.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{break_units, widest_word_with};

    fn chars_wide(text: &str) -> Result<f64, String> {
        Ok(text.chars().count() as f64)
    }

    /// The token cap counts characters, not bytes: 35 accented letters (70 bytes) still set the floor; a URL and a 41-character
    /// opaque ID never do; a CJK run sets it by its widest unit, whatever its length.
    #[test]
    fn the_floor_is_the_widest_unit_a_token_cap_and_a_url_leave_standing() {
        let accented = "é".repeat(35);
        assert_eq!(widest_word_with(&format!("ab {accented}"), chars_wide).unwrap(), (35.0, accented.as_str()));
        assert_eq!(widest_word_with(&"x".repeat(41), chars_wide).unwrap(), (0.0, ""));
        assert_eq!(widest_word_with("short https://example.com/a/very/long/path/to/nowhere", chars_wide).unwrap(), (5.0, "short"));
        assert_eq!(widest_word_with(&"日本語".repeat(20), chars_wide).unwrap(), (1.0, "日"));
    }

    #[test]
    fn a_line_breaks_between_ideographs_but_not_before_closing_punctuation_or_after_an_opening_bracket() {
        assert_eq!(break_units("日本語"), ["日", "本", "語"]);
        assert_eq!(break_units("東京、大阪"), ["東", "京、", "大", "阪"]);
        assert_eq!(break_units("「東京」です"), ["「東", "京」", "で", "す"]);
        assert_eq!(break_units("ペット"), ["ペッ", "ト"]);
        assert_eq!(break_units("abc東京"), ["abc", "東", "京"]);
        assert_eq!(break_units("Infrastructure"), ["Infrastructure"]);
    }
}
