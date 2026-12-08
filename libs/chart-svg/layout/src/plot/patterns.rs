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
    (0..plot.series().len()).map(|series| recolored(plan, plot, series, None)).collect()
}

/// Series `series`' paint under `plan` in `hue`, its own where none is given: a rule that colors a stretch of a patterned fill keeps the
/// series' motif and draws it in that color.
pub fn recolored(plan: &PatternPlan, plot: &Plane, series: usize, hue: Option<&str>) -> Result<Paint, Diagnostic> {
    let values = plot.series().iter().filter(|series| matches!(series.key, SeriesKey::Value(_))).count();
    let drawn = plot.series().get(series).ok_or_else(|| Diagnostic::from(format!("no series {series}")))?;
    let own = match &drawn.paint {
        bind::bound::Paint::Solid(hue) => dbt_charts_color::rgb01_to_hex(hue.0, hue.1, hue.2),
        bind::bound::Paint::Verbatim { css, .. } => css.clone(),
    };
    let recolor = hue;
    let hue = hue.unwrap_or(&own);
    match drawn.key {
        SeriesKey::Value(_) => {
            let position = plot.series()[..series].iter().filter(|before| matches!(before.key, SeriesKey::Value(_))).count();
            let (rung, count) = drawn.rung.unwrap_or((position, values));
            match recolor {
                Some(color) => plan.recolored(drawn.slot, rung, count, color),
                None => plan.category(drawn.slot, rung, count, hue),
            }
            .map_err(Diagnostic::from)
        }
        SeriesKey::Measure(_) | SeriesKey::Layer(_) => Ok(Paint::Color(hue.to_string())),
    }
}
