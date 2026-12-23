//! The string laws of a numeral column's decimal alignment: the pad
//! table a column of mixed fractional depths is aligned with and the gate that
//! decides whether a column has a shared decimal position at all. The unit
//! strings the table is built from are measured from a font
//! (`measure::reservation`).

use std::collections::HashSet;

/// `decimal_reservation_pad`: the trailing padding that makes a trimmed
/// decimal value as wide as its untrimmed sibling. `missing_len` is
/// `len(full_text) - len(trimmed_text)` for the same spec with/without
/// `~`; `has_dot` is whether the decimal point itself survived trimming.
pub fn decimal_reservation_pad(
    missing_len: usize,
    has_dot: bool,
    digit_unit: &str,
    dot_unit: &str,
) -> String {
    if missing_len == 0 {
        return String::new();
    }
    let digit_pad_count = missing_len - usize::from(!has_dot);
    format!(
        "{}{}",
        digit_unit.repeat(digit_pad_count),
        if has_dot { "" } else { dot_unit }
    )
}

/// `build_decimal_pad_table`: pre-built pad table for a fixed-point format
/// at `precision`. Index `i` (0..=precision+1) is the trailing pad for
/// `missing_len == i`; index `precision + 1` is the whole-number case
/// (fractional part AND dot both trimmed).
pub fn build_decimal_pad_table(precision: usize, digit_unit: &str, dot_unit: &str) -> Vec<String> {
    (0..=precision + 1)
        .map(|i| decimal_reservation_pad(i, i < precision + 1, digit_unit, dot_unit))
        .collect()
}

/// `decimal_pad_table_for`'s gate: the precision a pad table is built at for a
/// literal d3 spec, which is a trim-enabled fixed-point or percent type with
/// decimals (declared precision, or 6 when absent). `None` for every other spec, a
/// native name or anything d3 cannot parse.
pub fn pad_table_precision(spec: &str) -> Option<usize> {
    let parts = crate::format::parse_parts(spec).ok()?;
    if !parts.trim || !matches!(parts.type_, 'f' | '%') {
        return None;
    }
    Some(parts.precision.unwrap_or(6)).filter(|&precision| precision > 0)
}

/// The byte where the digits of the label `text` end and its padding goes: past the last digit, ahead of the authored
/// `suffix`, whose own digits (`m3`, `m²`) are a unit's.
pub fn digits_end(text: &str, suffix: &str) -> usize {
    let head = text.strip_suffix(suffix).unwrap_or(text);
    head.char_indices().rfind(|(_, c)| c.is_numeric()).map_or(head.len(), |(i, c)| i + c.len_utf8())
}

/// The digit characters
/// after the locale's `decimal` mark, so a trailing non-digit (an accounting
/// `)`, a magnitude suffix letter) never inflates the depth.
pub fn fractional_digit_count(num_str: &str, decimal: &str) -> usize {
    num_str
        .split_once(decimal)
        .map_or(0, |(_, fraction)| fraction.chars().filter(|c| c.is_numeric()).count())
}

/// The decision to pad over a row's own printed cells: the
/// precision to pad to, the deepest fractional depth printed, when every
/// finite non-zero cell shares one printed unit and the depths differ.
pub fn unscaled_pad_precision(cells: &[(f64, String)], decimal: &str, trailing_currency: &str) -> Option<usize> {
    if !column_shares_one_printed_unit(cells, trailing_currency) {
        return None;
    }
    let depths: HashSet<usize> = cells.iter().map(|(_, text)| fractional_digit_count(text, decimal)).collect();
    depths.iter().copied().max().filter(|_| depths.len() > 1)
}

/// The trailing SI magnitude-suffix letters a d3
/// `s`-type spec printed, or `""` for a value printed with none. A closing
/// accounting `)` is stripped first, then the locale's currency a locale places after the digits (`"12,1k €"`).
fn printed_si_suffix(formatted: &str, trailing_currency: &str) -> String {
    let text = formatted.strip_suffix(')').unwrap_or(formatted);
    let text = if trailing_currency.is_empty() { text } else { text.strip_suffix(trailing_currency).unwrap_or(text) };
    let end = text
        .char_indices()
        .rev()
        .find(|(_, c)| !c.is_alphabetic())
        .map_or(0, |(i, c)| i + c.len_utf8());
    text[end..].to_string()
}

/// `column_shares_one_printed_unit`: true when every non-zero, finite
/// value's actual printed SI suffix agrees, the gate a no-shared-tier
/// decimal-pad bake must pass before it means anything to pad cells
/// together at all. `cells` pairs each value with its own formatted text.
pub fn column_shares_one_printed_unit(cells: &[(f64, String)], trailing_currency: &str) -> bool {
    let suffixes: HashSet<String> = cells
        .iter()
        .filter(|(v, _)| *v != 0.0 && v.is_finite())
        .map(|(_, text)| printed_si_suffix(text, trailing_currency))
        .collect();
    suffixes.len() <= 1
}

/// Whether any non-zero finite cell printed an SI suffix: a column of plain
/// digits (3.5, 12.1) prints none and so is no evidence of a compact notation.
pub fn prints_si_suffix(cells: &[(f64, String)], trailing_currency: &str) -> bool {
    cells.iter().any(|(v, text)| *v != 0.0 && v.is_finite() && !printed_si_suffix(text, trailing_currency).is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_precision_plus_two_entries() {
        let table = build_decimal_pad_table(2, "D", "P");
        assert_eq!(table, ["", "D", "DD", "DDP"].map(String::from));
    }

    #[test]
    fn only_a_trim_fixed_point_or_percent_spec_with_decimals_pads() {
        assert_eq!(pad_table_precision(",.2~f"), Some(2));
        assert_eq!(pad_table_precision(".1~%"), Some(1));
        assert_eq!(pad_table_precision(",~f"), Some(6));
        for spec in [",.2f", ",.0~f", ".1%", ".3~s", "not a spec"] {
            assert_eq!(pad_table_precision(spec), None, "{spec}");
        }
    }

    #[test]
    fn depth_counts_digits_after_the_decimal_mark_only() {
        assert_eq!(fractional_digit_count("(2.5)", "."), 1);
        assert_eq!(fractional_digit_count("4.00M", "."), 2);
        assert_eq!(fractional_digit_count("2,5", ","), 1);
        assert_eq!(fractional_digit_count("25", "."), 0);
    }

    #[test]
    fn an_unscaled_row_pads_to_its_deepest_cell_only_when_the_depths_differ_under_one_unit() {
        let cell = |v: f64, t: &str| (v, t.to_string());
        assert_eq!(unscaled_pad_precision(&[cell(15e3, "15k"), cell(3.5e3, "3.5k")], ".", ""), Some(1));
        assert_eq!(unscaled_pad_precision(&[cell(15e3, "15k"), cell(5e3, "5k")], ".", ""), None);
        assert_eq!(unscaled_pad_precision(&[cell(12.1e3, "12.1k"), cell(900.0, "900")], ".", ""), None);
    }

    #[test]
    fn a_column_with_two_printed_units_shares_none() {
        let cells = [(12_100.0, "12.1k".to_string()), (900.0, "900".to_string())];
        assert!(!column_shares_one_printed_unit(&cells, ""));
        let same = [(12_100.0, "12.1k".to_string()), (5_000.0, "5k".to_string())];
        assert!(column_shares_one_printed_unit(&same, ""));
        // A currency the locale places after the digits is no part of the unit (`"12,1k €"`).
        let euros = [(12.1e3, "12,1k\u{a0}€".to_string()), (3.5e3, "3,5k\u{a0}€".to_string()), (900.0, "900\u{a0}€".to_string())];
        assert!(!column_shares_one_printed_unit(&euros, "\u{a0}€"));
        assert!(column_shares_one_printed_unit(&euros[..2], "\u{a0}€"));
    }

    /// A column shares one printed unit when the SI suffixes its cells actually print agree: the text decides, not the raw value, so a
    /// milli prefix, a value that rounds up across a tier edge, and the parens of an accounting sign are read as printed.
    #[test]
    fn a_column_shares_the_unit_its_cells_print_and_not_the_tier_its_values_have() {
        let column = |cells: &[(f64, &str)]| column_shares_one_printed_unit(&cells.iter().map(|(v, t)| (*v, t.to_string())).collect::<Vec<_>>(), "");
        assert!(column(&[(1.2e6, "1.2M"), (3e6, "3M"), (5e6, "5M")]), "one real tier");
        assert!(column(&[(84.3, "84.3"), (88.0, "88"), (128.4, "128"), (42.0, "42")]), "all below the smallest tier");
        assert!(column(&[(1200.0, "1.2k"), (3000.0, "3k"), (5600.0, "5.6k")]), "thousands, short of the compaction digits");
        assert!(!column(&[(4.5e6, "4.5M"), (800_000.0, "800k")]), "two real tiers");
        assert!(!column(&[(0.671, "671m"), (84.3, "84.3")]), "a milli prefix is a printed unit");
        assert!(!column(&[(999.96, "1k"), (84.3, "84.3")]), "999.96 prints as 1k at three figures");
        assert!(column(&[(4.5e6, "$4.5M"), (-4.5e6, "($4.5M)"), (5e6, "$5M")]), "an accounting paren carries no unit");
        assert!(column(&[]) && column(&[(0.0, "0"), (0.0, "0")]), "an empty or zero column agrees with itself");
        assert!(column(&[(30.0, "30"), (84.3, "84.3"), (128.0, "128"), (f64::INFINITY, "\u{221e}")]), "an infinite cell has no unit to disagree with");
        assert!(column(&[(30.0, "30"), (84.3, "84.3"), (128.0, "128"), (f64::NAN, "NaN")]), "a NaN cell has no unit to disagree with");
    }
}
