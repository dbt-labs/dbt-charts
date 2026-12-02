//! A stroke's authored `dasharray` as production reads it: the list `_dasharray_to_vl`
//! (`vl_field_maps.py:132`) parses. `layout::dash` prints it.

/// Python's `float(token)`: ASCII digits with single underscores between digits.
fn python_float(token: &str) -> Option<f64> {
    let bytes = token.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'_' && !(i > 0 && bytes[i - 1].is_ascii_digit() && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            return None;
        }
    }
    token.replace('_', "").parse().ok()
}

/// The authored list: Python floats separated by spaces or commas, as the `Dasharray` grammar of the other
/// dash fields admits. A line's own `stroke.dasharray` is a plain string, so this reader is what holds it to a list. A token Python cannot read raises there, as does a plateau fit
/// (`fit`) whose expression production cannot compile: a non-finite length or
/// period (`inf`, `nan` print into it as unknown signals), or a negative last
/// entry (it prints `--3.0`, a decrement).
pub fn parse(family: &str, raw: &str, fit: bool) -> Result<Vec<f64>, String> {
    let unreadable = || {
        diagnostic::refuse!(
            "{family}: line_mark.stroke.dasharray {raw:?}, not a list of non-negative \
             finite lengths, is not supported"
        )
    };
    let lengths = d3rs::py_str::dash_pattern_separated(raw)
        .split_whitespace()
        .map(|part| python_float(part).ok_or_else(unreadable))
        .collect::<Result<Vec<f64>, String>>()?;
    if fit && !lengths.is_empty() {
        let repeated: Vec<f64> = if lengths.len() % 2 == 1 { [&lengths[..], &lengths[..]].concat() } else { lengths.clone() };
        let inked = repeated.iter().step_by(2).sum::<f64>() != 0.0;
        let last = repeated[repeated.len() - 1];
        if inked && (!repeated.iter().sum::<f64>().is_finite() || repeated.iter().any(|v| !v.is_finite()) || last.is_sign_negative()) {
            return Err(unreadable());
        }
    }
    Ok(lengths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_floats_read_underscores_between_digits_only() {
        assert_eq!(python_float("1_0"), Some(10.0));
        assert_eq!(python_float("_1"), None);
        assert_eq!(python_float("1__0"), None);
        assert_eq!(python_float("1_.5"), None);
        assert_eq!(python_float("-inf"), Some(f64::NEG_INFINITY));
        assert_eq!(python_float("abc"), None);
    }

    /// The fit's expression embeds the last entry and the period as text, so a
    /// negative last entry (`+-3.0`) or a non-finite one fails to compile.
    #[test]
    fn a_plateau_fit_production_cannot_compile_refuses() {
        for raw in ["-3", "1 -1", "5 inf", "nan 1", "1e308 1e308"] {
            assert!(parse("line", raw, true).is_err(), "{raw}");
            assert!(parse("line", raw, false).is_ok() || raw.contains("inf") || raw.contains("nan"), "{raw}");
        }
        for raw in ["", "-1 1", "-5 1", "0 -2", "0 inf"] {
            assert!(parse("line", raw, true).is_ok(), "{raw}");
        }
    }
}
