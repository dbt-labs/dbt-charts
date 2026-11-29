//! A line's authored `stroke.dasharray` as production paints it, and the fit
//! a disconnected band-step plateau applies to it. Production reads the string
//! through `_dasharray_to_vl` (`vl_field_maps.py:132`) and, on a disconnected
//! step band, rewrites it with `fit_dash_to_plateau` (`step_band.py:80`).

pub(crate) use ::layout::dash::{parse, svg_value};
pub(crate) use ::layout::step_band::{band_step_edges, band_step_pair, band_step_runs, dasharray, Cell};

#[cfg(test)]
mod tests {
    use super::*;

    /// Production's expression `d*span/(n*period-last)`, spelled out, over the
    /// pace-overlay case: a 5-on 4-off dash on a 122.35-wide band.
    #[test]
    fn a_plateau_holds_n_dashes_and_n_less_one_gaps() {
        let bandwidth = 122.352_941_176_470_59;
        let span = bandwidth * 0.9;
        let fitted = ::layout::dash::fit(&[5.0, 4.0], span, false);
        let n = 13.0; // round((span + 4) / 9) = round(12.68)
        assert_eq!(fitted, [5.0 * span / (n * 9.0 - 4.0), 4.0 * span / (n * 9.0 - 4.0)]);
        assert!((n * (fitted[0] + fitted[1]) - fitted[1] - span).abs() < 1e-9);
    }

    #[test]
    fn a_plateau_shorter_than_one_period_still_holds_one_dash() {
        let fitted = ::layout::dash::fit(&[5.0, 4.0], 1.8, false);
        assert!((fitted[0] - 5.0 * 1.8 / (9.0 - 4.0)).abs() < 1e-12, "{fitted:?}");
    }

    #[test]
    fn an_odd_list_repeats_and_a_zero_ink_list_stays_as_repeated() {
        assert_eq!(::layout::dash::fit(&[6.0, 2.0, 1.0], 90.0, false).len(), 6);
        assert_eq!(::layout::dash::fit(&[0.0, 8.0], 90.0, false), [0.0, 8.0]);
        assert_eq!(::layout::dash::fit(&[0.0, 8.0, 0.0], 90.0, false).len(), 6);
    }

    #[test]
    fn a_negative_plateau_fit_scales_to_nan() {
        assert_eq!(::layout::dash::fit(&[-1.0, 1.0], 90.0, false).iter().map(|v| v.is_nan()).collect::<Vec<_>>(), [true, true]);
    }

    /// `d * span / den` is `(d * span) / den`: on this band `5 * (span / den)`
    /// lands one ulp lower (5.061085017313571), and Vega prints the digits.
    #[test]
    fn a_dash_is_scaled_as_d_times_span_then_divided() {
        let bandwidth = 129.338_839_331_346_83;
        let span = bandwidth * 0.9;
        let fitted = ::layout::dash::fit(&[5.0, 6.0], span, false);
        let den = 11.0 * 11.0 - 6.0;
        assert_ne!(5.0 * span / den, 5.0 * (span / den));
        assert_eq!(fitted[0], 5.061_085_017_313_572);
        assert_eq!(fitted[1], 6.0 * span / den);
    }

    /// A short trailing gap lets `round((span + last) / period)` reach 0; the
    /// plateau still holds one dash.
    #[test]
    fn a_plateau_below_half_a_period_rounds_up_to_one_dash() {
        let fitted = ::layout::dash::fit(&[5.0, 1.0], 0.9, false);
        assert_eq!(fitted, [5.0 * 0.9 / 5.0, 1.0 * 0.9 / 5.0]);
    }
}
