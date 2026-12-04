//! The width of a bar on a continuous x, one law for the bind that sizes it, the layout that draws it
//! and the renderer the engine runs (`bar.rs::ContinuousWidth`).

/// Vega-Lite's default view step (20 px) less two: the width of a bar on a point scale.
pub const VIEW_STEP_BAR_SIZE: f64 = 18.0;

/// The share of a time bucket a bar over a line spans (`bar.rs::DEFAULT_BAND_WIDTH`).
pub const DEFAULT_BAND_WIDTH: f64 = 0.8;

/// `constants/bar.rs::CONTINUOUS_BAR_MAX_SIZE`: the ceiling of an unauthored continuous bar.
pub const CONTINUOUS_BAR_MAX_SIZE: f64 = 20.0;

/// `continuous_bar_max_size`: the authored ceiling, else the engine's.
pub fn max_size(authored: Option<f64>) -> f64 {
    authored.unwrap_or(CONTINUOUS_BAR_MAX_SIZE)
}

/// `continuous_pad_px`: the pixels a continuous x scale keeps off each plot edge, the axis's `scale.padding` or half of
/// the widest bar (the authored `size`, else the ceiling), whichever is more.
pub fn pad_px(size: Option<f64>, max_size_authored: Option<f64>, padding: f64) -> f64 {
    padding.max(size.unwrap_or_else(|| max_size(max_size_authored)) / 2.0)
}

/// The closest pair of distinct values in `xs`, infinite when fewer than two.
pub fn min_gap(xs: impl IntoIterator<Item = f64>) -> f64 {
    let mut xs: Vec<f64> = xs.into_iter().collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    xs.windows(2).map(|w| w[1] - w[0]).fold(f64::INFINITY, f64::min)
}

/// A numeric x's domain on a plot `width` px across: Vega's `padLinear` widens the `raw` extent by `span * pad /
/// (width - 2 pad)` so its ends stand `pad` px inside the range, then d3's nice rounds it at count 10.
pub fn padded_domain((lo, hi): (f64, f64), pad: f64, width: f64) -> (f64, f64) {
    let denom = width - 2.0 * pad;
    let widen = if denom > 0.0 { (hi - lo) * pad / denom } else { 0.0 };
    d3rs::ticks::d3_nice(lo - widen, hi + widen, 10)
}

/// The width of a numeric x's bar on a plot `plot` px across whose domain is `(lo, hi)`: the law over the pixels
/// the closest pair of x values stands apart, `min_step` in x units.
pub fn bar_px(width: &ContinuousWidth, min_step: f64, plot: f64, (lo, hi): (f64, f64)) -> f64 {
    width.at(min_step * plot / (hi - lo))
}

/// A continuous-x bar's width law: the authored `size`, else `continuous_bar_size_prop`'s
/// `(step - gap).clamp(min_size, max_size)` over the closest pair of distinct x positions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContinuousWidth {
    size: Option<f64>,
    ladder: Option<(f64, f64, f64)>,
}

impl ContinuousWidth {
    /// The authored `size`, else the ladder's `gap`, `min_size` and the authored or default ceiling.
    pub fn ladder(size: Option<f64>, gap: f64, min_size: f64, max_size: Option<f64>) -> Self {
        Self { size, ladder: size.is_none().then_some((gap, min_size, self::max_size(max_size))) }
    }

    pub fn has_authored_size(&self) -> bool {
        self.size.is_some()
    }

    /// The width of a bar on a point scale: the authored `size`, else Vega-Lite's view step less two.
    pub fn stepped(size: Option<f64>) -> Self {
        Self { size: Some(size.unwrap_or(VIEW_STEP_BAR_SIZE)), ladder: None }
    }

    /// The width with no pair of x positions to measure a step from: `continuous_bar_size_prop`'s literal
    /// `max_size`.
    pub fn lone(&self) -> f64 {
        match (self.size, self.ladder) {
            (Some(size), _) => size,
            (None, Some((_, _, max))) => max,
            (None, None) => unreachable!("a ladder resolved when the size is unset"),
        }
    }

    /// Vega's `Math.max(min, Math.min(max, x))`: an authored `min_size` above the ceiling wins.
    pub fn at(&self, step_px: f64) -> f64 {
        match (self.size, self.ladder) {
            (Some(size), _) => size,
            (None, Some((gap, min, max))) => (step_px - gap).min(max).max(min),
            (None, None) => unreachable!("a ladder resolved when the size is unset"),
        }
    }
}

/// A horizontal bar whose names stand above it keeps a row this tall for each category, its bar the last `NAME_ABOVE_BAR_PX` of it
/// (`constants/bar.py`), and sets the name one `NAME_ABOVE_BASELINE_GAP_PX` clear of the bar's top.
pub const NAME_ABOVE_ROW_PX: f64 = 44.0;
pub const NAME_ABOVE_BAR_PX: f64 = 19.0;
pub const NAME_ABOVE_BASELINE_GAP_PX: f64 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ladder_clamps_the_step_less_the_gap() {
        let width = ContinuousWidth::ladder(None, 2.0, 3.0, None);
        for (step, expected) in [(100.0, 20.0), (15.0, 13.0), (4.0, 3.0), (-5.0, 3.0)] {
            assert_eq!(width.at(step), expected, "step {step}");
        }
        assert_eq!(width.lone(), 20.0);
    }

    #[test]
    fn the_pad_is_the_padding_or_half_the_widest_bar() {
        assert_eq!(pad_px(None, None, 0.0), 10.0);
        assert_eq!(pad_px(Some(12.0), None, 0.0), 6.0);
        assert_eq!(pad_px(None, Some(8.0), 0.0), 4.0);
        assert_eq!(pad_px(None, None, 14.0), 14.0);
    }

    #[test]
    fn min_gap_is_the_closest_distinct_pair() {
        assert_eq!(min_gap([10.0, 2.0, 7.0, 7.0, 3.0]), 1.0);
        assert!(min_gap([5.0, 5.0]).is_infinite());
    }

    #[test]
    fn the_padded_domain_widens_by_the_pad_then_nices() {
        // 100 px of range keeps 10 px per side: the 0..10 span grows by 10 * 10 / 80.
        assert_eq!(padded_domain((0.0, 10.0), 10.0, 100.0), (-2.0, 12.0));
        assert_eq!(padded_domain((0.0, 10.0), 0.0, 100.0), (0.0, 10.0));
    }

    #[test]
    fn an_authored_size_ignores_the_step() {
        let width = ContinuousWidth::ladder(Some(7.0), 2.0, 3.0, None);
        assert_eq!((width.at(100.0), width.at(1.0), width.lone()), (7.0, 7.0, 7.0));
    }

    #[test]
    fn a_point_scale_bar_is_the_view_step_less_two() {
        assert_eq!(ContinuousWidth::stepped(None).at(50.0), 18.0);
        assert_eq!(ContinuousWidth::stepped(Some(9.0)).lone(), 9.0);
    }
}
