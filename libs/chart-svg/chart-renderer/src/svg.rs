//! Tiny SVG emission helpers shared by all families. Escaping is `print`'s.

/// The port of `svg_utils.format_svg_numeric`: integers bare, else the
/// float's own full (non-truncated) representation. `board.rs` uses this at
/// every call site production routes through `format_svg_numeric` (the root
/// svg's `width=`/`height=`, the footer/timestamp positions): a measured value
/// like the footer timestamp's `x`, placed from an unsnapped attribution width,
/// keeps its full precision.
pub fn num_full(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e12 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn num_full_still_drops_it_format_svg_numeric_style() {
        assert_eq!(num_full(372.0), "372");
        assert_eq!(num_full(0.06657894736842104), "0.06657894736842104");
    }
}
