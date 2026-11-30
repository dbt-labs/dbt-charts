//! The render engine (rust-render-bind-size-print spec § 2): a board, one run of its queries and the
//! caller's facts to an SVG and its report. bind decides what the data says, layout every box and
//! node, print the bytes; this crate sequences them and composes the board's frame.
//!
//! The text a board draws is measured in a later slice, so a board that needs it is refused by name.
//! What the spine's total `Style` and the host will own is a caller fact for now ([`EngineFacts`]),
//! each the one place that changes when it lands.
//!
//! `render_board(&Board, &ChartStyles, &RunResult, &FontBook, &mut impl EngineFacts)` returns a `Rendered`
//! (`svg` and `report`): bind, `layout::board::assemble::lay_out`, the board's frame composed on
//! nodes (`compose`), and one `print`. The board's language and time locale are open for all of it
//! (`scope`); `compose` prints each markdown rule once per `<svg>`. Nothing in production calls it.
//!
//! The engine draws only what it models, and anything else is refused by name rather than
//! approximated: failed charts, KPI cards, callout cards, plain tables of text columns and
//! pies and donuts, the hybrid and full-table modes beside or under their table included (`slot`). `Slots` and layout's `Facts` are keyed by placement
//! `ItemId`, and each chart is drawn at every placement in the style of the body that places it.
//! A failed chart reports its error at each placement, as production does.

mod compose;
mod custom_card;
pub mod documents;
pub mod embed;
mod facts;
pub mod host;
pub mod plan;
mod plot;
mod scope;
mod slot;
mod font_faces;
pub mod stylesheet;
mod styles;
mod texts;

pub use facts::{Background, Chrome, EngineFacts};
pub use plan::{plan, plan_on};
pub use styles::chart_styles;

use std::collections::BTreeMap;

use bind::board::ChartStyles;
use bind::run::RunResult;
use board_model::board::Board;
use board_model::ids::{ChartId, ItemId};
use diagnostic::{codes, Diagnostic};
use layout::geom::Rect;
use measure::shaped::FontBook;

/// A rendered board: its SVG and what it reports about the render.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub svg: String,
    /// Each drawn chart's own `<svg>`, keyed as `Report.boxes` is: see [`host::chart_svgs`].
    pub charts: Vec<(String, String)>,
    pub report: Report,
    /// The rungs each chart's value axis drew, by chart id: what a host that words a chart's range labels it with.
    pub y_rungs: BTreeMap<String, Vec<f64>>,
}

/// What a render says beside its picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Each failed placement's error, the execute error or the one bind found in the data (a chart
    /// placed twice fails, and is reported, at both, as production reports it), then the layout's
    /// own findings, then the data warnings bind raised (production adds its restated-key warnings
    /// last too).
    pub diagnostics: Vec<Diagnostic>,
    /// Every drawn chart's cell, in the frame sizing lays the board out in: its placement in its
    /// board's layout area plus each enclosing nested board's own, with none of the chrome the
    /// composer adds when it draws.
    pub boxes: Vec<(ItemId, ChartId, Rect)>,
    /// The board's sized width and height (the drawn SVG is taller when a card outgrows its slot).
    pub width: f64,
    pub height: f64,
}

/// Renders `board` over `run`: bind, layout, then the board's frame, printed once. `book` is the
/// host's font book, built once from the font bytes at init: the engine builds no font book of its own.
pub fn render_board(board: &Board, styles: &ChartStyles, run: &RunResult, book: &FontBook, facts: &mut impl EngineFacts) -> Result<Rendered, Diagnostic> {
    scope::of(board.regional.as_ref())?.within(|| render_scoped(board, styles, run, book, facts))
}

fn render_scoped(board: &Board, styles: &ChartStyles, run: &RunResult, book: &FontBook, facts: &mut impl EngineFacts) -> Result<Rendered, Diagnostic> {
    run.env.template_spent.store(0, std::sync::atomic::Ordering::Relaxed);
    let reads_data = texts::reading_data(board);
    let texts::Filled { board: filled, templated } = texts::filled(board, styles, run, &*facts)?;
    let board = &filled;
    let mut bound = bind::bind(board, styles, run)?;
    // A chart the slots cannot place, or whose family's plan or draw refuses, is that chart's refusal,
    // as one the bind cannot read is: the rest of the board is laid out and drawn without it.
    // Each attempt redraws every custom chart, so each starts from what the texts charged.
    let texts_spent = run.env.template_spent.load(std::sync::atomic::Ordering::Relaxed);
    let (settled, y_rungs) = layout::observed::collecting(|| loop {
        run.env.template_spent.store(texts_spent, std::sync::atomic::Ordering::Relaxed);
        layout::observed::restart();
        match lay_out_and_draw(board, styles, &bound, &reads_data, &templated, run, book, &*facts) {
            Ok(done) => break Ok(done),
            Err(refusal) => {
                if let Err(unplaced) = refuse_chart(board, styles, &mut bound, refusal) {
                    break Err(unplaced);
                }
            }
        }
    });
    let (laid, boxes, nodes, drawn): Drawn = settled?;
    let mut diagnostics: Vec<Diagnostic> = bound
        .charts()
        .values()
        .filter_map(|chart| match &chart.family {
            Err(failure) => Some(failure.diagnostic.clone()),
            _ => None,
        })
        .collect();
    diagnostics.extend(laid.diagnostics.iter().cloned());
    // A chart that raised production's error at its card's width draws nothing else, and no warning of its own; a render-time
    // detector that reads only the resolved chart (`WARN-BAR-CENTERED-NO-BASELINE`) still runs, so a centered stack keeps its.
    let raised: Vec<&str> = drawn.iter().filter(|d| [&codes::ERR_MULTIPLES_ENDPOINT_LABELS, &codes::ERR_ENDPOINT_LABELS_UNORDERABLE_SORT, &codes::ERR_ENDPOINT_LABELS_NEGATIVE_STACK].iter().any(|code| d.code == code.id)).filter_map(|d| d.params.get("chart_id")?.as_str()).collect();
    diagnostics.extend(bound.diagnostics.iter().filter(|d| !d.params.get("chart_id").and_then(serde_json::Value::as_str).is_some_and(|id| raised.contains(&id))).cloned());
    diagnostics.extend(drawn);
    Ok(Rendered {
        charts: host::chart_svgs(&nodes),
        svg: print::print(&nodes),
        report: Report { diagnostics, boxes, width: laid.width, height: laid.height },
        y_rungs,
    })
}

type Drawn = (layout::board::assemble::Laid, Vec<(ItemId, ChartId, Rect)>, Vec<scene::Node>, Vec<Diagnostic>);

#[allow(clippy::too_many_arguments)]
fn lay_out_and_draw(board: &Board, styles: &ChartStyles, bound: &bind::bound::Board, reads_data: &BTreeMap<ItemId, texts::ReadsData>, templated: &BTreeMap<String, String>, run: &RunResult, book: &FontBook, facts: &impl EngineFacts) -> Result<Drawn, Diagnostic> {
    let slots = slot::plan(board, styles, bound, reads_data, run, facts)?;
    let pictures = layout::board::prose::Pictures { uris: &run.images, failures: &run.image_failures, templated };
    let laid = layout::board::assemble::lay_out(board, bound.drawn(), &mut slots.facts(facts, book, pictures))?;
    let mut boxes = compose::boxes(board, &laid, &slots, bound.drawn());
    let (nodes, drawn, pie_heights) = compose::board(board, bound, &slots, &laid, run, pictures, facts, book)?;
    for (item, _, rect) in &mut boxes {
        if let Some(height) = pie_heights.get(item) {
            rect.height = *height;
        }
    }
    Ok((laid, boxes, nodes, drawn))
}

/// The error tagged with one placement (`slot::scoped`), made that chart's failure at every placement: production
/// fails a chart by its id, so once it fails anywhere it fails everywhere. An error with no placement is the board's.
fn refuse_chart(board: &Board, styles: &ChartStyles, bound: &mut bind::bound::Board, refusal: Diagnostic) -> Result<(), Diagnostic> {
    let placement = match refusal.params.get("placement") {
        Some(serde_json::Value::String(placement)) => placement.clone(),
        _ => return Err(refusal),
    };
    let drawn = bound.drawn().charts(board);
    let (_, id) = drawn.iter().find(|(at, _)| at.to_string() == placement).ok_or_else(|| diagnostic::diag::err_internal(format!("no chart is placed at {placement}")))?;
    // The placement only routes the error here; production's error carries none.
    let mut refusal = refusal;
    if refusal.code != diagnostic::codes::ERR_ENGINE_REFUSED.id {
        refusal.params.remove("placement");
    }
    let failure = bind::board::refusal_failure(styles, id, refusal)?;
    for (at, _) in drawn.iter().filter(|(_, chart)| chart == id) {
        bound.fail(at, failure.clone()).map_err(|e| diagnostic::diag::err_internal(format!("{e:?}")))?;
        if bind::checks::raised_at_render(&failure.diagnostic) {
            if let Some(legend) = bind::board::held_legend(board, styles, at, id)? {
                bound.note_held_legend(at.clone(), legend);
            }
        }
    }
    Ok(())
}
