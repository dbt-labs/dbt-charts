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
//! (`scope`); `compose` prints each markdown rule once per `<svg>`.
//!
//! The engine draws only what it models, and anything else is refused by name rather than
//! approximated: failed charts, KPI cards, callout cards, plain tables of text columns and
//! pies and donuts, the hybrid and full-table modes beside or under their table included (`slot`). `Slots` and layout's `Facts` are keyed by placement
//! `ItemId`, and each chart is drawn at every placement in the style of the body that places it.
//! A failed chart reports its error at each placement.

mod anchors;
pub mod auto_link;
pub mod compile_context;
mod compose;
mod custom_card;
pub mod documents;
pub mod drawn;
pub mod drawn_words;
pub mod finish;
pub mod placed;
pub mod embed;
mod facts;
pub mod host;
pub mod plan;
pub mod style_facts;
pub mod routing_key;
pub mod run_input;
pub mod theme_chrome;
pub mod wire_render;
mod plot;
mod scope;
mod slot;
mod spacing;
mod font_faces;
pub mod stylesheet;
mod styles;
mod charges;
pub mod text_edit;
mod texts;

pub use facts::{Background, Chrome, EngineFacts};
pub use plan::{plan, plan_on, PlanOptions};
pub use styles::chart_styles;

use std::collections::BTreeMap;

use bind::board::ChartStyles;
use bind::run::RunResult;
use board_model::board::Board;
use board_model::ids::{ChartId, ItemId};
use diagnostic::{codes, diag, Diagnostic};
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
    /// What each chart's layout noted that its picture does not say, by chart id: joined to its [`drawn`] record.
    pub notes: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    /// What each chart's value axes decided, by chart id: the scale law's record, read by tests alone.
    pub axes: BTreeMap<String, Vec<layout::plot::value_axis::AxisRecord>>,
    /// The painted scene `svg` prints, which only a text document reads again ([`drawn::records`]).
    pub nodes: Vec<scene::Node>,
    /// The placement of the text [`EngineFacts::edited_text`] names, when the board drew it.
    pub edited_text: Option<Box<layout::board::prose::Placed>>,
}

/// What a render says beside its picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Each failed placement's error, the execute error or the one bind found in the data (a chart
    /// placed twice fails, and is reported, at both), then the layout's
    /// own findings, then the data warnings bind raised.
    pub diagnostics: Vec<Diagnostic>,
    /// Every drawn chart's cell, in the frame sizing lays the board out in: its placement in its
    /// board's layout area plus each enclosing nested board's own, with none of the chrome the
    /// composer adds when it draws.
    pub boxes: Vec<(ItemId, ChartId, Rect)>,
    /// What each cartesian chart's bind decided for the host, at the chart's first placement.
    pub chart_exports: Vec<(ChartId, bind::bound::Export)>,
    /// Each bar's plot-height estimate at its narrowest placement (a later placement at the same width replacing an earlier
    /// one's), by internal chart id: the whole card's, so a faceted bar's is the flat bar's.
    pub plot_heights: Vec<(String, layout::plot::plot_height::Facts)>,
    /// The finished lines the plain-text rendering adds about a chart (`(internal chart id, line)`), placed verbatim by the host.
    pub text_lines: Vec<(String, String)>,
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
    run.env.template_spent.store(run.env.template_consumed, std::sync::atomic::Ordering::Relaxed);
    run.env.template_ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    let reads_data = texts::reading_data(board);
    let texts::Filled { board: filled, templated } = texts::filled(board, styles, run, &*facts)?;
    let board = &filled;
    let mut bound = bind::bind(board, styles, run)?;
    let hugs_table = |at: &ItemId| styles.own_at(at).is_ok_and(|own| own.charts.table.preferred_width.is_none());
    let shifted = if charges::cols_hold_board(board, bound.drawn()) { shifted_by_layout(board, styles, &mut bound, &reads_data, &templated, run, book, &*facts)? } else { Default::default() };
    let overspent = charges::sizing(board, bound.drawn(), &hugs_table, &shifted, run)?;
    fail_charts(board, styles, &mut bound, overspent)?;
    // A chart the slots cannot place, or whose family's plan or draw refuses, is that chart's refusal,
    // as one the bind cannot read is: the rest of the board is laid out and drawn without it.
    // Each attempt redraws every custom chart, so each starts from what the texts charged.
    let texts_spent = run.env.template_spent.load(std::sync::atomic::Ordering::Relaxed);
    let (settled, seen) = layout::observed::collecting(|| loop {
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
    let (laid, boxes, nodes, drawn, plot_heights, sunk, text_lines): Drawn = settled?;
    let mut diagnostics: Vec<Diagnostic> = bound
        .charts()
        .values()
        .filter_map(|chart| match &chart.family {
            Err(failure) => Some(failure.diagnostic.clone()),
            _ => None,
        })
        .collect();
    diagnostics.extend(laid.diagnostics.iter().cloned());
    // A chart that raised its error at its card's width draws nothing else, and no warning of its
    // own; a render-time detector that reads only the resolved chart
    // (`WARN-BAR-CENTERED-NO-BASELINE`) still runs, so a centered stack keeps its.
    let raised: Vec<&str> = drawn.iter().filter(|d| [&codes::ERR_MULTIPLES_ENDPOINT_LABELS, &codes::ERR_ENDPOINT_LABELS_UNORDERABLE_SORT, &codes::ERR_ENDPOINT_LABELS_NEGATIVE_STACK].iter().any(|code| d.code == code.id)).filter_map(|d| d.params.get("chart_id")?.as_str()).collect();
    diagnostics.extend(bound.diagnostics.iter().filter(|d| !d.params.get("chart_id").and_then(serde_json::Value::as_str).is_some_and(|id| raised.contains(&id))).cloned());
    diagnostics.extend(drawn);
    diagnostics.extend(
        sunk.into_iter()
            .filter(|warning| !diagnostics.contains(warning))
            .collect::<Vec<_>>(),
    );
    anchor_value_labels(&mut diagnostics, board, styles, &bound)?;
    anchors::anchor_warnings(
        &mut diagnostics,
        |public| {
            let (id, _) = styles.public_ids.iter().find(|(_, shown)| shown.as_str() == public)?;
            match board.body.charts.get(id.as_str())? {
                board_model::chart::Chart::Bar(bar) | board_model::chart::Chart::Funnel(bar) => bar.cartesian.x.as_ref().map(|x| x.as_str().to_string()),
                _ => None,
            }
        },
        |raised| styles.public_ids.iter().find(|(id, _)| id.as_str() == raised).map(|(_, public)| public.clone()),
    );
    // The one estimate the host's floor reads (the whole card's, so a faceted bar's is the flat bar's), taken at the chart's narrowest placement.
    for (internal, facts) in plot_heights.iter().filter(|(_, facts)| facts.below_floor()) {
        let public = styles
            .public_ids
            .iter()
            .find(|(id, _)| id.as_str() == internal)
            .map(|(_, public)| public.as_str())
            .ok_or_else(|| diag::err_internal(format!("no public id for the chart {internal}")))?;
        diagnostics.push(diag::warn_plot_height_below_minimum(
            public,
            facts.plot,
            facts.card,
            facts.floor,
        ));
    }
    Ok(Rendered {
        charts: host::chart_svgs(&nodes),
        svg: print::print(&nodes),
        report: Report {
            diagnostics,
            boxes,
            chart_exports: chart_exports(board, &bound),
            plot_heights,
            text_lines,
            width: laid.width,
            height: laid.height,
        },
        y_rungs: seen.y_rungs,
        notes: seen.notes,
        axes: seen.axes,
        edited_text: seen.edited_text,
        nodes,
    })
}

/// Anchors the value-label warnings (`bind::value_labels::anchor_warnings`) on the labels style of the drawn chart that raised them.
fn anchor_value_labels(diagnostics: &mut Vec<Diagnostic>, board: &Board, styles: &ChartStyles, bound: &bind::bound::Board) -> Result<(), Diagnostic> {
    let placed = bound.drawn().charts(board);
    bind::value_labels::anchor_warnings(diagnostics, |chart, layer| {
        let (at, id) = placed.iter().find(|(_, id)| id.as_str() == chart).ok_or_else(|| diag::err_internal(format!("no drawn chart {chart}")))?;
        bind::board::value_labels_site(board, styles, at, id, layer).map(Some)
    })
}

/// Each cartesian chart's [`bind::bound::Export`], once per chart (its first placement).
fn chart_exports(board: &Board, bound: &bind::bound::Board) -> Vec<(ChartId, bind::bound::Export)> {
    let mut exports: Vec<(ChartId, bind::bound::Export)> = Vec::new();
    for (at, id) in bound.drawn().charts(board) {
        let Some(Ok(bind::bound::Family::Cartesian(bind::bound::Cartesian::Plane(plane)))) =
            bound.charts().get(&at).map(|chart| &chart.family)
        else {
            continue;
        };
        if !exports.iter().any(|(seen, _)| seen == id) {
            exports.push((
                id.clone(),
                bind::bound::Export {
                    y_axis: plane.y_axis(),
                    ..plane.export().clone()
                },
            ));
        }
    }
    exports
}

type Drawn = (
    layout::board::assemble::Laid,
    Vec<(ItemId, ChartId, Rect)>,
    Vec<scene::Node>,
    Vec<Diagnostic>,
    Vec<(String, layout::plot::plot_height::Facts)>,
    Vec<Diagnostic>,
    Vec<(String, String)>,
);

#[allow(clippy::too_many_arguments)]
fn lay_out_and_draw(board: &Board, styles: &ChartStyles, bound: &bind::bound::Board, reads_data: &BTreeMap<ItemId, texts::ReadsData>, templated: &BTreeMap<String, String>, run: &RunResult, book: &FontBook, facts: &impl EngineFacts) -> Result<Drawn, Diagnostic> {
    let slots = slot::plan(board, styles, bound, reads_data, run, facts)?;
    let pictures = layout::board::prose::Pictures { uris: &run.images, failures: &run.image_failures, templated, links: run.env.link_context.as_ref(), unfilled: false };
    let laid = layout::board::assemble::lay_out(board, bound.drawn(), &mut slots.facts(facts, book, pictures))?;
    let mut boxes = compose::boxes(board, &laid, &slots, bound.drawn());
    // Layout raises its geometry warnings into the diagnostic sink as it paints; the report keeps
    // the painted render's alone, never what the slot plan or the sizing measured at another width.
    let ((painted, sunk), text_lines) = diagnostic::collect_text_lines(|| {
        diagnostic::collect(|| {
            compose::board(compose::Painted { board, bound, slots: &slots, laid: &laid, run }, pictures, facts, book)
        })
    });
    let (nodes, drawn, pie_heights, plot_heights) = painted?;
    for (item, _, rect) in &mut boxes {
        if let Some(height) = pie_heights.get(item) {
            rect.height = *height;
        }
    }
    Ok((laid, boxes, nodes, drawn, plot_heights, sunk, text_lines))
}

/// The nested boards a cols row moves down, from a layout of the board as bound. A chart that
/// raises is sized as its error card, in both of its sizing passes, so a placement-scoped error
/// cards its chart here as the render's retry loop does; any other error is the render's too.
#[allow(clippy::too_many_arguments)]
fn shifted_by_layout(board: &Board, styles: &ChartStyles, bound: &mut bind::bound::Board, reads_data: &BTreeMap<ItemId, texts::ReadsData>, templated: &BTreeMap<String, String>, run: &RunResult, book: &FontBook, facts: &impl EngineFacts) -> Result<std::collections::BTreeSet<ItemId>, Diagnostic> {
    fn collect(laid: &layout::board::assemble::LaidBoard, out: &mut std::collections::BTreeSet<ItemId>) {
        for item in &laid.items {
            if let layout::board::assemble::LaidItem::Board(nested) = item {
                if nested.shift != layout::board::band::TitleShift::default() {
                    out.insert(nested.item.clone());
                }
                collect(&nested.layout, out);
            }
        }
    }
    loop {
        let attempt = slot::plan(board, styles, bound, reads_data, run, facts).and_then(|slots| {
            let pictures = layout::board::prose::Pictures { uris: &run.images, failures: &run.image_failures, templated, links: run.env.link_context.as_ref(), unfilled: false };
            let laid = layout::board::assemble::lay_out(board, bound.drawn(), &mut slots.facts(facts, book, pictures))?;
            let mut out = std::collections::BTreeSet::new();
            collect(&laid.root, &mut out);
            Ok(out)
        });
        match attempt {
            Ok(shifted) => return Ok(shifted),
            Err(refusal) => refuse_chart(board, styles, bound, refusal)?,
        }
    }
}

/// The charts the template output budget failed while they were sized: each is that chart's error
/// card, at every placement.
fn fail_charts(board: &Board, styles: &ChartStyles, bound: &mut bind::bound::Board, failures: std::collections::BTreeMap<board_model::ids::ChartId, charges::Failure>) -> Result<(), Diagnostic> {
    for (id, charges::Failure { error, after }) in failures {
        let failure = bind::board::refusal_failure(styles, &id, error)?;
        let later = after.map(|marker| charges::placements_after(board, &marker, &id));
        for (at, _) in bound.drawn().charts(board).iter().filter(|(at, chart)| **chart == id && later.as_ref().is_none_or(|later| later.contains(at))) {
            bound.fail(at, failure.clone()).map_err(|e| diagnostic::diag::err_internal(format!("{e:?}")))?;
        }
    }
    Ok(())
}

/// The error tagged with one placement (`slot::scoped`), made that chart's failure at every
/// placement: a chart fails by its id, so once it fails anywhere it fails everywhere. An error with
/// no placement is the board's.
fn refuse_chart(board: &Board, styles: &ChartStyles, bound: &mut bind::bound::Board, refusal: Diagnostic) -> Result<(), Diagnostic> {
    let placement = match refusal.params.get("placement") {
        Some(serde_json::Value::String(placement)) => placement.clone(),
        _ => return Err(refusal),
    };
    let drawn = bound.drawn().charts(board);
    let (_, id) = drawn.iter().find(|(at, _)| at.to_string() == placement).ok_or_else(|| diagnostic::diag::err_internal(format!("no chart is placed at {placement}")))?;
    // The placement only routes the error here; the error itself carries none.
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
