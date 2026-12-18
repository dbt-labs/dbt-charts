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

/// Each series' paint under `plan`: its pinned motif, else the motif of its slot, when a `color:` field splits the series; else its plain hue.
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
    match &drawn.key {
        SeriesKey::Value(key) => {
            let value = bind::support_table::key_text(key);
            let position = plot.series()[..series].iter().filter(|before| matches!(before.key, SeriesKey::Value(_))).count();
            let (rung, count) = drawn.rung.unwrap_or((position, values));
            // A gray series draws the open end of the ladder (`hollowed`), so beside one the others stop a step short of it.
            let count = count + usize::from(!drawn.gray && plot.series().iter().any(|series| series.gray));
            match recolor {
                Some(color) => plan.recolored(Some(&value), drawn.slot, rung, count, color),
                None => plan.category(Some(&value), drawn.slot, rung, count, hue),
            }
            .map_err(Diagnostic::from)
        }
        SeriesKey::Measure(_) | SeriesKey::Layer(_) => Ok(Paint::Color(hue.to_string())),
    }
}

/// Each gray series' fill when several share the chart (`bind::bound::Series::gray`): in series order, the open step of the one-ink
/// ladder, then its lightest rungs; the dark end is left to the series that are not gray. `None` for a series that is not gray, and for
/// every series where one is gray alone or the plot has no ladder, which [`hollowed`] leaves open.
pub fn gray_steps(plan: &PatternPlan, plot: &Plane) -> Result<Vec<Option<Paint>>, Diagnostic> {
    let gray: Vec<usize> = (0..plot.series().len()).filter(|&at| plot.series()[at].gray).collect();
    let mut steps = vec![None; plot.series().len()];
    if gray.len() < 2 || plot.pattern().is_none_or(|pattern| pattern.resolved.ladder.is_none()) {
        return Ok(steps);
    }
    for (rank, &at) in gray.iter().enumerate() {
        let drawn = &plot.series()[at];
        let ink = drawn.paint.css();
        steps[at] = Some(plan.light_end(rank, &ink).map_err(Diagnostic::from)?);
    }
    Ok(steps)
}

/// `paints` with each gray series (`bind::bound::Series::gray`) drawn hollow: the `canvas` under an ink outline, or, where several are
/// gray, the light end of the one-ink ladder. A line or point keeps its ink.
pub fn hollowed(paints: Vec<Paint>, plan: &PatternPlan, plot: &Plane, canvas: &str) -> Result<Vec<Paint>, Diagnostic> {
    let steps = gray_steps(plan, plot)?;
    // On a ladder a lone gray series is its open end, the key its legend swatch draws.
    let laddered = plot.pattern().is_some_and(|pattern| pattern.resolved.ladder.is_some());
    paints
        .into_iter()
        .zip(plot.series())
        .zip(steps)
        .map(|((paint, series), step)| match step {
            Some(step) => Ok(step),
            None if series.gray && laddered => plan.light_end(0, paint.ink()).map_err(Diagnostic::from),
            None if series.gray => Ok(Paint::Hollow { canvas: canvas.to_string(), ink: paint.ink().to_string() }),
            None => Ok(paint),
        })
        .collect()
}
