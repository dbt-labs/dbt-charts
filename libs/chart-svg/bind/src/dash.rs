//! A stroke's authored `dasharray` as lengths. `layout::dash` prints it.

/// The lengths of a `StrokeDasharray`, which admits only a list `dash_lengths` reads, so the list is never empty for want of
/// a token.
pub fn held(raw: &str) -> Vec<f64> {
    d3rs::py_str::dash_lengths(raw).unwrap_or_default()
}

/// The authored list, refused by name when a token is no float. With `fit` it is also refused where a plateau fit's
/// expression cannot compile: a non-finite length or period, or a negative last entry (it prints `--3.0`, a decrement).
pub fn parse(family: &str, raw: &str, fit: bool) -> Result<Vec<f64>, String> {
    let unreadable = || {
        format!(
            "{family}: line_mark.stroke.dasharray {raw:?}, not a list of non-negative \
             finite lengths, is not supported"
        )
    };
    let lengths = d3rs::py_str::dash_lengths(raw).ok_or_else(unreadable)?;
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
