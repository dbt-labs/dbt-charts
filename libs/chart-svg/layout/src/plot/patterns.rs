//! A plot's `pattern:` channel: the plan its marks and legend keys paint with, and each series' paint under it.

use bind::bound::{Mark, Plane, SeriesKey};
use diagnostic::Diagnostic;

use crate::pattern::library::CROSSING_MOTIFS;
use crate::pattern::{Paint, PatternPlan};

/// The plan of `plot`'s pattern channel, drawn for chart `chart_id`; a plot with none keeps every series' plain hue.
pub fn plan(plot: &Plane, chart_id: &str) -> Result<PatternPlan, Diagnostic> {
    match plot.pattern() {
        Some(pattern) => Ok(PatternPlan::new(chart_id, Some(pattern.resolved.clone()), &pattern.canvas)?),
        None => Ok(PatternPlan::default()),
    }
}

/// The series of an unstacked area on a pattern ladder, largest first by the area each covers: the largest takes the ladder's
/// solid step and draws at the back, each smaller one the next step, in front. `None` for any other plot, whose series keep
/// their order.
pub fn by_size(plan: &PatternPlan, plot: &Plane) -> Option<Vec<usize>> {
    let layer = plot.layers().first()?;
    if !plan.is_ladder() || !matches!(&layer.mark, Mark::Areas(area) if !area.stacked) {
        return None;
    }
    let mut sizes = vec![0.0; plot.series().len()];
    for datum in layer.panels.iter().flatten() {
        sizes[datum.series] += (datum.y1 - datum.y0).abs();
    }
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| sizes[b].total_cmp(&sizes[a]));
    Some(order)
}

/// Whether `plot` is unstacked areas on a pattern ladder, as many as there are see-through motifs or fewer and at least two,
/// none gray or stepped by the author: they cross, and each takes one ([`PatternPlan::crossing`]); more keep the ladder.
pub fn crosses(plan: &PatternPlan, plot: &Plane) -> bool {
    let values = plot.series().iter().filter(|series| matches!(series.key, SeriesKey::Value(_))).count();
    (2..=CROSSING_MOTIFS.len()).contains(&values) && by_size(plan, plot).is_some() && plot.series().iter().all(|series| series.rung.is_none() && !series.gray)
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
    // The series' place among the value series, in series order.
    let before = plot.series().iter().take(series).filter(|before| matches!(before.key, SeriesKey::Value(_))).count();
    match &drawn.key {
        SeriesKey::Value(key) => {
            let value = bind::support_table::key_text(key);
            let position = match by_size(plan, plot) {
                Some(order) => order.iter().filter(|&&at| matches!(plot.series()[at].key, SeriesKey::Value(_))).position(|&at| at == series).expect("the size order ranks every series"),
                None => before,
            };
            let (rung, count) = drawn.rung.unwrap_or((position, values));
            // A gray series draws the open end of the ladder (`hollowed`), so beside one the others stop a step short of it.
            let grayed = plot.series().iter().any(|series| series.gray);
            let count = count + usize::from(!drawn.gray && grayed);
            if crosses(plan, plot) {
                // A pair gives the larger area the lines; three to five take the motifs in series order.
                let rank = if values == 2 { position } else { before };
                return plan.crossing(Some(&value), drawn.slot, rank, values, hue, recolor.is_some()).map_err(Diagnostic::from);
            }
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
    paints
        .into_iter()
        .zip(plot.series())
        .zip(steps)
        .map(|((paint, series), step)| match step.map(Ok).or_else(|| ladder_end(plan, plot, series, paint.ink())) {
            Some(paint) => paint,
            None if series.gray => Ok(Paint::Hollow { canvas: canvas.to_string(), ink: paint.ink().to_string() }),
            None => Ok(paint),
        })
        .collect()
}

/// The light end of the ladder a series takes when no gray step names it, the paint its mark and its key both draw: a lone gray
/// series is the open end; a lone range band (no value splits it) the lightest pattern rung, never see-through ink. None off a ladder.
pub fn ladder_end(plan: &PatternPlan, plot: &Plane, series: &bind::bound::Series, ink: &str) -> Option<Result<Paint, Diagnostic>> {
    if plot.pattern().is_none_or(|pattern| pattern.resolved.ladder.is_none()) {
        return None;
    }
    let rung = if series.gray { 0 } else if matches!(series.key, SeriesKey::Measure(_)) { 1 } else { return None };
    Some(plan.light_end(rung, ink).map_err(Diagnostic::from))
}
