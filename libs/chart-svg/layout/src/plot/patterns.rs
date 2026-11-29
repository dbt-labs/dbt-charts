//! A plot's `pattern:` channel: the plan its marks and legend keys paint with, and each series' paint under it.

use bind::bound::{Plane, SeriesKey};
use diagnostic::Diagnostic;

use crate::pattern::{Paint, PatternPlan};

/// The plan of `plot`'s pattern channel, drawn for chart `chart_id`; a plot with none keeps every series' plain hue.
pub fn plan(plot: &Plane, chart_id: &str) -> Result<PatternPlan, Diagnostic> {
    match plot.pattern() {
        Some(pattern) => Ok(PatternPlan::new(chart_id, Some(pattern.resolved.clone()), &pattern.canvas)?),
        None => Ok(PatternPlan::default()),
    }
}

/// Each series' paint under `plan`: the motif of its slot when a `color:` field splits the series, else its plain hue.
pub fn series_paints(plan: &PatternPlan, plot: &Plane) -> Result<Vec<Paint>, Diagnostic> {
    let values = plot.series().iter().filter(|series| matches!(series.key, SeriesKey::Value(_))).count();
    let mut rung = 0;
    plot.series()
        .iter()
        .map(|series| {
            let hue = match &series.paint {
                bind::bound::Paint::Solid(hue) => dbt_charts_color::rgb01_to_hex(hue.0, hue.1, hue.2),
                bind::bound::Paint::Verbatim { css, .. } => css.clone(),
            };
            match series.key {
                SeriesKey::Value(_) => {
                    rung += 1;
                    plan.category(series.slot, rung - 1, values, &hue)
                }
                SeriesKey::Measure(_) | SeriesKey::Layer(_) => Ok(Paint::Color(hue)),
            }
        })
        .collect::<Result<Vec<_>, String>>()
        .map_err(Diagnostic::from)
}
