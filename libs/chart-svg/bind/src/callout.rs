//! A callout's text: its message and title as drawn. A callout reads no
//! query of its own, so the engine validates none of its data; its text is filled from the run's
//! variables and the results of the queries it reads, and what this slice does
//! not model is refused by name (a query read from a nested board's text). An image binds as
//! its text writes it: layout draws it from its authored size, as the engine's fetch-off renderer
//! does.

use crate::context::Context;
use board_model::chart::CalloutChart;
use board_model::primitives::Tone;
use board_model::ids::ChartId;
use diagnostic::Diagnostic;
use indexmap::IndexMap;

use crate::board::ChartStyles;
use crate::bound::{AuthoredText, Callout, CalloutSign, Failure, Family};
use crate::derived::Placed;
use crate::run::RunResult;

/// Binds `chart`, placed as `placed`, to its filled text.
pub fn bind_callout(id: &ChartId, chart: &CalloutChart, placed: &Placed, styles: &ChartStyles, run: &RunResult) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let aliases = crate::formats::aliases(&placed.scope().formats);
    let filled = |text: &str| filled_text(context, id, text, styles, run, &aliases);
    let message = filled(chart.message.as_str())?;
    // `r.title.filter(|t| !t.is_empty())`: an empty title is no title.
    let title = chart.title.as_ref().map(|title| filled(title.as_str())).transpose()?.filter(|title| !title.is_empty());
    let authored = AuthoredText { title: chart.title.as_ref().map(|title| title.as_str().to_string()), message: chart.message.as_str().to_string() };
    // Only the chart's own `tone` draws a sign: a theme's default tone colors the card and draws none.
    let sign = match placed.own.charts.callout.tone {
        Some(Tone::Warning) => Some(CalloutSign::Warning),
        Some(Tone::Info) => Some(CalloutSign::Info),
        Some(Tone::Negative) => Some(CalloutSign::Negative),
        Some(Tone::Positive) | None => None,
    };
    Ok(Ok(Family::Callout(Callout { title, message, sign, authored })))
}

/// `text` as resolve leaves it: template syntax filled from the run's variables and the
/// queries it reads (`text_datasets`). Its images bind as filled: the engine's resolve refuses a
/// project image path a template builds (`check_images_written_out`), which layout decides over the authored text the callout
/// carries, and draws every other image from the host's images, refusing by name one it was not given.
fn filled_text(context: &Context, id: &ChartId, text: &str, styles: &ChartStyles, run: &RunResult, aliases: &IndexMap<String, crate::formats::Alias>) -> Result<String, Diagnostic> {
    if !(text.contains("{{") || text.contains("{%")) {
        return Ok(text.to_string());
    }
    let queries = crate::display_text::text_datasets(text, Some(id), styles, run)?;
    let words = crate::display_text::render_text_in(context, text, &run.variables, &run.builtins, &queries, &Default::default(), aliases)?;
    run.env.record(crate::run::Ledger::Chart(id.clone(), text.to_string()), crate::display_text::text_chunks(context, text, &run.variables, &run.builtins, &queries, &Default::default(), aliases)?);
    Ok(words)
}
