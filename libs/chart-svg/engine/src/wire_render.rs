//! A board drawn from a host's wire facts, and the report it hands back as plain data: the one recipe the PyO3
//! extension (`_engine.render_board`) and the WASM build (`renderBoard`) both run. Each only parses its inputs
//! into [`crate::run_input`] types, calls [`render_wire`] and formats the result.

use std::collections::BTreeMap;

use bind::board::ChartStyles;
use bind::run::RunResult;
use diagnostic::Diagnostic;
use measure::shaped::FontBook;
use serde_json::{json, Map, Value};

use crate::host::{self, Prepared, RunFacts};
use crate::run_input::PageChrome;
use crate::Rendered;

/// Why a draw did not happen: the engine's own refusal, or a fact the host got wrong.
#[derive(Debug, Clone)]
pub enum Refusal {
    Diagnostic(Diagnostic),
    Host(String),
}

impl From<Diagnostic> for Refusal {
    fn from(d: Diagnostic) -> Self {
        Self::Diagnostic(d)
    }
}

impl From<String> for Refusal {
    fn from(text: String) -> Self {
        Self::Host(text)
    }
}

/// The board, its style scopes and the run a render reads.
pub type PreparedRun = (Prepared, RunResult);

/// `compiled`'s board over `facts`: the board widened by the formats the host derived, and the run.
pub fn prepared_run(compiled: &normalize::CompiledBoard, facts: RunFacts) -> Result<PreparedRun, Refusal> {
    let prepared = host::prepare(compiled)?;
    let board = host::widened(&prepared.0, &facts.derived_formats)?.unwrap_or(prepared.0);
    let run = host::run_result(compiled, &board, facts)?;
    Ok(((board, prepared.1, prepared.2, prepared.3), run))
}

/// A chart's public id, from the id a diagnostic or a box names it by.
pub struct PublicIds {
    by_internal: BTreeMap<String, String>,
}

impl PublicIds {
    pub fn of(styles: &ChartStyles) -> Self {
        Self { by_internal: styles.public_ids.iter().map(|(id, public)| (id.as_str().to_string(), public.clone())).collect() }
    }

    /// A layout warning names its chart by internal id, a bind one by public id; neither may name a chart the board does not have.
    pub fn public(&self, id: &str) -> Result<String, String> {
        match self.by_internal.get(id) {
            Some(public) => Ok(public.clone()),
            None if self.by_internal.values().any(|public| public == id) => Ok(id.to_string()),
            None => Err(format!("no public id for the chart {id}")),
        }
    }
}

/// A finished diagnostic as the host reads it: `code`, `params`, `chart`, and where it sits (`path`, `related`) and the column it is
/// about (`field`) when it says.
pub fn wire_diagnostic(d: &Diagnostic, chart: Option<String>) -> Value {
    json!({
        "code": d.code,
        "params": d.params,
        "chart": chart,
        "path": d.path.as_ref().map(ToString::to_string),
        "related": d.related.iter().map(|r| json!({"path": r.path.as_ref().map(ToString::to_string), "message": r.message})).collect::<Vec<_>>(),
        "field": d.field(),
    })
}

/// A drawn board's report as plain data. `boxes` is each placed chart's cell (`id`, then `id#2` for a second placement) and `width` and
/// `height` the board's sized extent; `horizontal` is whether each cartesian chart the engine bound and drew is horizontal, by public chart id; `text_lines` is `{public chart id: [line]}`, the finished lines of the plain-text rendering.
#[derive(Debug, Clone, serde::Serialize)]
pub struct WireReport {
    pub diagnostics: Vec<Value>,
    pub boxes: Map<String, Value>,
    pub horizontal: Map<String, Value>,
    pub text_lines: Map<String, Value>,
    pub width: f64,
    pub height: f64,
}

/// Draws `compiled` over `facts` as `chrome` paints it, its fonts standalone when `chrome` carries them. The report names each chart by its public id.
pub fn render_wire(compiled: &normalize::CompiledBoard, facts: RunFacts, chrome: &PageChrome, book: &FontBook) -> Result<(Rendered, WireReport), Refusal> {
    let ((board, styles, resolved, nested), run) = prepared_run(compiled, facts)?;
    let ids = PublicIds::of(&styles);
    host::check_presets(&board, &run)?;
    let mut engine_facts = host::Facts::of(&board, styles, &resolved, nested, chrome.stylesheet.clone());
    engine_facts.chrome = chrome.chrome.clone();
    let styles = std::mem::take(&mut engine_facts.styles);
    let mut rendered = crate::render_board(&board, &styles, &run, book, &mut engine_facts)?;
    if let Some(files) = &chrome.font_files {
        rendered.svg = crate::embed::embed_fonts(&rendered.svg, chrome.emoji_monochrome, files)?;
    }
    let report = report_of(&rendered, &ids)?;
    Ok((rendered, report))
}

fn report_of(rendered: &Rendered, ids: &PublicIds) -> Result<WireReport, Refusal> {
    let diagnostics = crate::finish::finish(&rendered.report.diagnostics, |id| ids.public(id).ok())?
        .iter()
        .map(|finished| {
            let chart = finished.diagnostic.params.get("chart_id").and_then(Value::as_str).map(|id| ids.public(id)).transpose()?;
            let mut wired = wire_diagnostic(&finished.diagnostic, chart);
            wired["message"] = json!(finished.message);
            wired["fix"] = json!(finished.fix);
            Ok(wired)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut placed = BTreeMap::<String, usize>::new();
    let mut boxes = Map::new();
    for (_, chart, r) in &rendered.report.boxes {
        let id = ids.public(chart.as_str())?;
        let n = placed.entry(id.clone()).or_default();
        *n += 1;
        let key = if *n == 1 { id } else { format!("{id}#{n}") };
        boxes.insert(key, json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height}));
    }
    let mut horizontal = Map::new();
    for (chart, export) in &rendered.report.chart_exports {
        horizontal.insert(ids.public(chart.as_str())?, Value::Bool(export.horizontal));
    }
    let mut text_lines = Map::new();
    for (chart, line) in &rendered.report.text_lines {
        let held = text_lines.entry(ids.public(chart)?).or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(held) = held {
            held.push(Value::String(line.clone()));
        }
    }
    Ok(WireReport { diagnostics, boxes, horizontal, text_lines, width: rendered.report.width, height: rendered.report.height })
}
