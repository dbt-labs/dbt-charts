//! Tiny SVG emission helpers shared by all families. Escaping is `print`'s.

/// Integers bare, else the float's own full (non-truncated) representation. `board.rs` uses this
/// at the root svg's `width=`/`height=` and the footer/timestamp positions: a measured value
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
    fn num_full_prints_integers_bare_and_floats_in_full() {
        assert_eq!(num_full(372.0), "372");
        assert_eq!(num_full(0.06657894736842104), "0.06657894736842104");
    }
}
