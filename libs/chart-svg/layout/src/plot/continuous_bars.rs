//! The bars of a continuous x: the width ladder a mark's sizing keys feed, a layer's own sizing on the shared scale, the box each
//! bar stands in, and the warning for bars wider than the closest two x values are apart.

use bind::plot::bar_width::{bar_px, ContinuousWidth};
use diagnostic::{codes, Diagnostic};
use serde_json::json;

/// The mark keys the width law reads (`style.marks.bar`'s `size`, `gap`, `min_size` and `max_size`).
#[derive(Clone, Copy, Debug)]
pub struct BarSizing {
    pub size: Option<f64>,
    pub gap: Option<f64>,
    pub min_size: Option<f64>,
    pub max_size: Option<f64>,
}

/// [`ContinuousWidth`] of `sizing`. Production asserts `gap`/`min_size` only when `size` is unset, so a
/// payload missing one is a contract violation, never a default.
pub fn continuous_width(sizing: &BarSizing) -> Result<ContinuousWidth, String> {
    match sizing.size {
        Some(_) => Ok(ContinuousWidth::ladder(sizing.size, 0.0, 0.0, sizing.max_size)),
        None => Ok(ContinuousWidth::ladder(
            None,
            sizing.gap.ok_or("bar: style.mark.gap absent (theme required when mark.size is unset)")?,
            sizing.min_size.ok_or("bar: style.mark.min_size absent (theme required when mark.size is unset)")?,
            sizing.max_size,
        )),
    }
}

/// A bar layer's width on the shared x scale: its own ladder over the closest pair of its own x values, `min_step` in x units.
pub struct LayerBarSizing {
    width: ContinuousWidth,
    min_step: f64,
}

impl LayerBarSizing {
    pub fn new(sizing: &BarSizing, min_step: f64) -> Result<Self, String> {
        Ok(Self { width: continuous_width(sizing)?, min_step })
    }

    /// The layer's bar width on a plot `plot` px across whose x domain is `domain`.
    pub fn at(&self, plot: f64, domain: (f64, f64)) -> f64 {
        bar_px(&self.width, self.min_step, plot, domain)
    }
}

/// One bar's horizontal extent in plot pixels, and the x its value label centers on.
pub struct Placed {
    pub left: f64,
    pub width: f64,
    pub center: f64,
}

/// The boxes of the bars at `xs`, each `bar_w` px wide, on a plot `plot` px across whose x domain is `(x_lo, x_hi)`.
pub fn place_bars(xs: impl IntoIterator<Item = f64>, (x_lo, x_hi): (f64, f64), bar_w: f64, plot: f64) -> Vec<Placed> {
    xs.into_iter()
        .map(|xv| {
            let center = (xv - x_lo) / (x_hi - x_lo) * plot;
            Placed { left: center - bar_w / 2.0, width: bar_w, center }
        })
        .collect()
}

/// `WARN-BAR-BAND-WIDTH-TOO-NARROW` over a numeric x: the bar is wider than
/// the closest two x values are apart, so neighbors overlap. `min_band_width`
/// carries that step, and the `continuous` sink param tells the Python sink to
/// word it as production's continuous branch does.
pub fn warn_continuous_bars_overlap(chart_id: &str, sizing: &BarSizing, xs: Vec<f64>, render_width: f64) -> Result<(), String> {
    continuous_overlap(chart_id, &continuous_width(sizing)?, xs, render_width).into_iter().for_each(diagnostic::warn);
    Ok(())
}

/// The warning of [`warn_continuous_bars_overlap`] over a resolved `width` law.
pub fn continuous_overlap(chart_id: &str, width: &ContinuousWidth, mut xs: Vec<f64>, render_width: f64) -> Option<Diagnostic> {
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let (Some(&first), Some(&last)) = (xs.first(), xs.last()) else { return None };
    if xs.len() < 2 || last - first <= 0.0 {
        return None;
    }
    let usable = render_width - width.lone();
    if usable <= 0.0 {
        return None;
    }
    let step_px = xs.windows(2).map(|w| w[1] - w[0]).fold(f64::INFINITY, f64::min) * (usable / (last - first));
    let bar_width = width.at(step_px);
    (bar_width > step_px).then(|| {
        let wording = format!(
            "draws {} bars ~{bar_width:.2}px wide across {render_width:.0}px, but the closest two x values are only ~{step_px:.2}px apart \u{2014} bars will overlap their neighbors.",
            xs.len()
        );
        // The numbers ride as sink params: the message is the wording, and a host that reads the measured values reads them there.
        Diagnostic::new(&codes::WARN_BAR_BAND_WIDTH_TOO_NARROW, [("chart_id", json!(chart_id)), ("wording", json!(wording))])
            .with_sink_param("bar_width", json!(bar_width))
            .with_sink_param("distinct", json!(xs.len()))
            .with_sink_param("min_band_width", json!(step_px))
            .with_sink_param("render_width", json!(render_width))
            .with_sink_param("series", json!(1))
            .with_sink_param("continuous", json!(true))
    })
}

/// `bar_band_width_too_narrow._MIN_BAND_WIDTH_PX`: below it a bar's fill is swallowed by the border strokes bracketing it.
const MIN_BAND_WIDTH_PX: f64 = 4.0;

/// `WARN-BAR-BAND-WIDTH-TOO-NARROW` over a band scale: `extent` px split into `distinct` bands, each split again across
/// `series` grouped columns.
pub fn band_too_narrow(chart_id: &str, extent: f64, distinct: usize, series: usize) -> Option<Diagnostic> {
    if distinct == 0 {
        return None;
    }
    let bar_width = extent / distinct as f64 / series as f64;
    (bar_width < MIN_BAND_WIDTH_PX).then(|| {
        let wording = format!(
            "has {distinct} bands x {series} series across {extent:.0}px (~{bar_width:.2}px per bar); {MIN_BAND_WIDTH_PX:.0}px is the threshold this configuration crosses, so bars will read as a merged block instead of separate marks."
        );
        Diagnostic::new(&codes::WARN_BAR_BAND_WIDTH_TOO_NARROW, [("chart_id", json!(chart_id)), ("wording", json!(wording))])
            .with_sink_param("bar_width", json!(bar_width))
            .with_sink_param("distinct", json!(distinct))
            .with_sink_param("min_band_width", json!(MIN_BAND_WIDTH_PX))
            .with_sink_param("render_width", json!(extent))
            .with_sink_param("series", json!(series))
    })
}
