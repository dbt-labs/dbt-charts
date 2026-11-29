//! Where the engine breaks a line across a gap the data does not fill (`line/gaps.rs`), shared by the layout that draws the
//! break and the warning that says a line joins a gap it does not break.

/// How many usual steps a gap spans before the line breaks across it (`line/gaps.rs`:
/// `STEP_MULTIPLE`).
const STEP_MULTIPLE: f64 = 3.0;
/// The narrowest break drawn, as a share of the plot width (`MIN_PLOT_SHARE`).
const MIN_PLOT_SHARE: f64 = 0.02;
/// The narrowest skipped period that breaks, as a share of the plot width (`SKIP_PLOT_SHARE`).
const SKIP_PLOT_SHARE: f64 = 0.15;
/// How far a step may exceed the smallest and still be one period: a calendar month runs 28 to 31
/// days (`PERIOD_TOLERANCE`).
const PERIOD_TOLERANCE: f64 = 1.15;

/// `runs` split wherever two neighbors of a run sit across a gap the data does not fill. `at` is a
/// point's index, `x` an index's pixel position on a continuous axis, and `days` each index's day
/// count when x is a date (a number x has none, and every skipped period counts). Either a step far
/// wider than the series' 90th-percentile step (and than a fiftieth of the plot) breaks the run, or,
/// in evenly spaced data, a gap of one and a half periods that spans over 15% of the plot and skips
/// a weekday when the data holds weekdays only. The one copy of the law: layout and chart-renderer's
/// `line/gaps.rs` import it.
pub fn split_at_large_gaps<T: Copy>(runs: Vec<Vec<T>>, at: impl Fn(T) -> usize, x: impl Fn(usize) -> f64, days: Option<&[f64]>, plot_w: f64) -> Vec<Vec<T>> {
    let step = |a: T, b: T| x(at(b)) - x(at(a));
    let mut steps: Vec<f64> = runs.iter().flat_map(|run| run.windows(2).map(|w| step(w[0], w[1]))).filter(|s| *s > 0.0).collect();
    if steps.len() < 2 {
        return runs;
    }
    steps.sort_by(f64::total_cmp);
    let usual = steps[(0.9 * (steps.len() - 1) as f64).round() as usize];
    let wide = (STEP_MULTIPLE * usual).max(MIN_PLOT_SHARE * plot_w);
    let period = steps[0];
    let regular = 2 * steps.iter().filter(|&&s| s <= PERIOD_TOLERANCE * period).count() > steps.len();
    let weekday = |d: f64| (d.floor() as i64 + 3).rem_euclid(7);
    let weekdays_only = days.is_some_and(|days| runs.iter().flatten().all(|&p| weekday(days[at(p)]) < 5));
    let skips = |a: T, b: T| {
        if !regular || step(a, b) < 1.5 * period {
            return false;
        }
        match days.filter(|_| weekdays_only) {
            Some(days) => (days[at(a)].floor() as i64 + 1..days[at(b)].floor() as i64).any(|d| weekday(d as f64) < 5),
            None => true,
        }
    };
    let breaks = |a: T, b: T| step(a, b) > wide || (step(a, b) > SKIP_PLOT_SHARE * plot_w && skips(a, b));
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        let mut current: Vec<T> = Vec::with_capacity(run.len());
        for p in run {
            if current.last().is_some_and(|&prev| breaks(prev, p)) {
                out.push(std::mem::take(&mut current));
            }
            current.push(p);
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

/// [`split_at_large_gaps`] over runs of plain positions, one unit a pixel; with
/// `dates` the positions are also day counts. The rule as a caller outside the
/// layout sees it (the line-gap warning, and the Python extension that reads it).
pub fn split_runs(runs: Vec<Vec<f64>>, dates: bool, plot_w: f64) -> Vec<Vec<f64>> {
    let xs: Vec<f64> = runs.iter().flatten().copied().collect();
    let mut starts = runs.iter().scan(0, |start, run| Some(std::mem::replace(start, *start + run.len())));
    let indexed: Vec<Vec<usize>> = runs.iter().zip(&mut starts).map(|(run, start)| (start..start + run.len()).collect()).collect();
    split_at_large_gaps(indexed, |i| i, |i| xs[i], dates.then_some(xs.as_slice()), plot_w)
        .into_iter()
        .map(|run| run.into_iter().map(|i| xs[i]).collect())
        .collect()
}

