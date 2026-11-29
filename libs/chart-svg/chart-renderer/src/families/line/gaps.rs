//! A line breaks across a gap the data does not fill.
//!
//! Two rules, either of which breaks a gap between drawn neighbors:
//!
//! - **Far wider than usual.** The yardstick is the series' 90th-percentile step,
//!   not its median: trading-day data steps 1 day most of the time and 3 or 4 across
//!   a weekend or holiday, and those ordinary long steps must not break it. A gap
//!   breaks when it is more than `STEP_MULTIPLE` of that step and more than
//!   `MIN_PLOT_SHARE` of the plot width, so a dense series never draws a break too
//!   narrow to read as one.
//! - **A skipped period in evenly spaced data.** In a short series the gap is its
//!   own yardstick (5 yearly points with one year missing), so the first rule
//!   cannot see it. When most steps equal the smallest one, the data has a period;
//!   a gap of at least one and a half periods skips one, and it breaks once it spans
//!   more than `SKIP_PLOT_SHARE` of the plot. Unevenly spaced data (samples at
//!   1800, 1900, 1950, 2000) has no period to skip. A series with no weekend rows
//!   does not skip a period across a weekend.
//!
//! Evenly spaced points with nothing missing never break, however sparse.

pub use ::bind::plot::line_gaps::{split_at_large_gaps, split_runs};

#[cfg(test)]
mod tests {
    use super::*;

    fn lens(runs: Vec<Vec<f64>>, plot_w: f64, days: bool) -> Vec<usize> {
        split_runs(runs, days, plot_w).iter().map(Vec::len).collect()
    }

    fn split(xs: &[f64], plot_w: f64) -> Vec<usize> {
        lens(vec![xs.to_vec()], plot_w, false)
    }

    #[test]
    fn a_six_month_hole_in_monthly_data_breaks() {
        let xs: Vec<f64> = (0..36).filter(|m| !(14..20).contains(m)).map(f64::from).collect();
        assert_eq!(split(&xs, 35.0), [14, 16]);
    }

    #[test]
    fn one_missing_month_in_three_years_stays_joined() {
        let xs: Vec<f64> = (0..36).filter(|&m| m != 16).map(f64::from).collect();
        assert_eq!(split(&xs, 35.0), [35]);
    }

    #[test]
    fn evenly_spaced_sparse_points_never_break() {
        let xs: Vec<f64> = (0..8).map(|i| f64::from(i) * 100.0).collect();
        assert_eq!(split(&xs, 700.0), [8]);
    }

    #[test]
    fn weekends_and_holidays_in_trading_days_stay_joined() {
        // Mon-Fri for 13 weeks from Monday 2025-01-06, with a 4-day holiday weekend in week 8.
        let monday = 20094.0;
        let xs: Vec<f64> = (0..91).filter(|d| d % 7 < 5 && *d != 53).map(|d| monday + f64::from(d)).collect();
        assert_eq!(lens(vec![xs.clone()], 90.0, true), [xs.len()]);
    }

    #[test]
    fn a_weekend_in_two_weeks_of_trading_days_stays_joined() {
        let monday = 20094.0;
        let xs: Vec<f64> = (0..12).filter(|d| d % 7 < 5).map(|d| monday + f64::from(d)).collect();
        assert_eq!(lens(vec![xs.clone()], 11.0, true), [xs.len()]);
    }

    #[test]
    fn a_break_narrower_than_the_floor_stays_joined() {
        // Two years of daily points with a 4-day outage: 5 steps wide, 0.7% of the plot.
        let xs: Vec<f64> = (0..730).filter(|d| !(184..188).contains(d)).map(f64::from).collect();
        assert_eq!(split(&xs, 729.0), [xs.len()]);
    }

    #[test]
    fn three_points_never_break() {
        assert_eq!(split(&[0.0, 1.0, 100.0], 100.0), [3]);
    }

    #[test]
    fn a_missing_year_among_five_yearly_points_breaks() {
        assert_eq!(split(&[0.0, 1.0, 2.0, 4.0, 5.0], 5.0), [3, 2]);
    }

    #[test]
    fn unevenly_spaced_samples_have_no_period_to_skip() {
        // World population sampled at 1800, 1900, 1950, 2000, 2025.
        assert_eq!(split(&[1800.0, 1900.0, 1950.0, 2000.0, 2025.0], 225.0), [5]);
    }

    #[test]
    fn existing_runs_stay_split_and_join_their_steps() {
        let runs = vec![vec![0.0, 1.0, 2.0, 3.0], vec![5.0, 6.0, 7.0, 20.0, 21.0, 22.0]];
        assert_eq!(lens(runs, 22.0, false), [4, 3, 3]);
    }
}
