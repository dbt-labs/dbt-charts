//! A board's title and text with their Jinja filled from the run's variables
//! before it draws (`resolve_display_text`): every layout stage then reads the words that draw. Only a
//! drawn board is filled: the open tab's pane alone is resolved (`render_tabs_layout`) and
//! no hidden item or collapsed section, so their words never refuse the board. A text
//! that reads a query defined in another file is refused by name: the engine fills no data there. The `format`
//! filter reads the board's `style.formats` aliases.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

use bind::run::{Ledger, RunResult};
use bind::bound::DrawnSet;
use board_model::board::layout::{items, Layout, LayoutItem};
use board_model::board::{Board, BoardBody};
use board_model::ids::{BoardId, ItemId};
use bind::board::ChartStyles;
use diagnostic::{diag, Diagnostic};
use layout::board::prose::has_template_syntax;

use crate::facts::EngineFacts;

/// What sizing reads of a board whose title or text reads query data, which is not
/// resolved before the render (`text_needs_render_data`): each one's literal words
/// (`template_literal_text`, fenced code kept as written). A board is sized by what its author
/// wrote, so a template that fills to nothing still asks for its width.
#[derive(Debug, Default)]
pub(crate) struct ReadsData {
    pub title: Option<String>,
    pub text: Option<String>,
}

/// Each board, by where it sits, whose authored title or text reads query data.
pub(crate) fn reading_data(board: &Board) -> BTreeMap<ItemId, ReadsData> {
    fn walk(body: &BoardBody, at: &ItemId, out: &mut BTreeMap<ItemId, ReadsData>) {
        let literal = |source: &str| -> Option<String> {
            template::reads_render_data(source).then(|| {
                let Ok(literal) = template::mask::resolve_outside_fences(source, |masked| Ok::<_, Infallible>(template::literal_text(masked)));
                literal
            })
        };
        let title = body.title.as_ref().and_then(|title| literal(title.as_str()));
        let text = body.text.as_ref().and_then(|text| literal(text.as_str()));
        if title.is_some() || text.is_some() {
            out.insert(at.clone(), ReadsData { title, text });
        }
        for placement in items(body, at) {
            if let LayoutItem::Board(nested) = placement.item {
                walk(&nested.body, &placement.id, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&board.body, &ItemId::root(), &mut out);
    out
}

/// A board with its words filled, and the filled words of each drawn title and text whose template builds a
/// project image path, to the first such path (`layout::board::prose::Pictures::templated`).
pub(crate) struct Filled {
    pub board: Board,
    pub templated: BTreeMap<String, String>,
}

/// Whether each drawn title's and text's words build a project image path, by the words layout reads them as.
#[derive(Default)]
struct Verdicts(BTreeMap<String, Option<String>>);

impl Verdicts {
    /// The verdict on `authored` filled to `filled`, under `read`, the words layout reads.
    fn record(&mut self, authored: &str, filled: &str, read: &str) -> Result<(), Diagnostic> {
        let verdict = layout::board::prose::templated_image(authored, filled);
        match self.0.get(read) {
            Some(known) if *known != verdict => Err(diag::err_internal(format!(
                "two drawn texts fill to the words {read:?}, one writing its project image out and one building it"
            ))),
            _ => {
                self.0.insert(read.to_string(), verdict);
                Ok(())
            }
        }
    }
}

/// `board`, with each title and text that carries template syntax replaced by its filled words.
pub(crate) fn filled(board: &Board, styles: &ChartStyles, run: &RunResult, facts: &impl EngineFacts) -> Result<Filled, Diagnostic> {
    let drawn = bind::board::drawn_set(board, styles, run)?;
    let mut shown = BTreeSet::new();
    drawn_boards(&board.body, &ItemId::root(), &drawn, &mut shown);
    let mut board = board.clone();
    let mut verdicts = Verdicts::default();
    fill(&mut board.body, &shown, &drawn, styles, run, facts, &mut verdicts)?;
    let templated = verdicts.0.into_iter().filter_map(|(words, url)| Some((words, url?))).collect();
    Ok(Filled { board, templated })
}

/// `board` with every board's words filled, drawn or not: what a document shows of each board, a hidden tab's included.
pub(crate) fn filled_everywhere(board: &Board, styles: &ChartStyles, run: &RunResult, facts: &impl EngineFacts) -> Result<Board, Diagnostic> {
    fn every(body: &BoardBody, out: &mut BTreeSet<BoardId>) {
        out.insert(body.id.clone());
        match &body.layout {
            Layout::Rows(items) | Layout::Cols(items) => items.iter().for_each(|item| every_item(item, out)),
            Layout::Grid(grid) => grid.items.iter().for_each(|cell| every_item(&cell.item, out)),
            Layout::Tabs(tabs) => tabs.values().for_each(|tab| every(&tab.body, out)),
        }
    }
    fn every_item(item: &LayoutItem, out: &mut BTreeSet<BoardId>) {
        if let LayoutItem::Board(nested) = item {
            every(&nested.body, out);
        }
    }
    let drawn = bind::board::drawn_set(board, styles, run)?;
    let mut shown = BTreeSet::new();
    every(&board.body, &mut shown);
    let mut board = board.clone();
    fill(&mut board.body, &shown, &drawn, styles, run, facts, &mut Verdicts::default())?;
    fill_pane_titles(&mut board.body.layout, &board.body.id, styles, run, facts)?;
    Ok(board)
}

/// A tab pane's own title, which `fill` leaves to the drawn page (a pane is shown by its tab's label): filled for a document, the panes
/// of every nested board included.
fn fill_pane_titles(layout: &mut Layout, owner: &BoardId, styles: &ChartStyles, run: &RunResult, facts: &impl EngineFacts) -> Result<(), Diagnostic> {
    let items: Vec<&mut LayoutItem> = match layout {
        Layout::Rows(items) | Layout::Cols(items) => items.iter_mut().collect(),
        Layout::Grid(grid) => grid.items.iter_mut().map(|cell| &mut cell.item).collect(),
        Layout::Tabs(tabs) => {
            for (index, tab) in tabs.values_mut().enumerate() {
                let pane = owner.pane(index);
                if let Some(title) = &tab.body.title {
                    if has_template_syntax(title.as_str()) {
                        let filled = words(title.as_str(), &pane, facts.pane_style(&pane)?, styles, run, None)?;
                        tab.body.title = Some(filled.try_into().map_err(|_| diag::err_internal("a filled tab title is not a display text"))?);
                    }
                }
                fill_pane_titles(&mut tab.body.layout, &pane, styles, run, facts)?;
            }
            Vec::new()
        }
    };
    for item in items {
        if let LayoutItem::Board(nested) = item {
            let id = nested.body.id.clone();
            fill_pane_titles(&mut nested.body.layout, &id, styles, run, facts)?;
        }
    }
    Ok(())
}

/// The id of every board `drawn` draws: `body` unless it is a collapsed section, and the nested
/// boards of its open tab pane that are not hidden.
fn drawn_boards(body: &BoardBody, at: &ItemId, drawn: &DrawnSet, out: &mut BTreeSet<BoardId>) {
    if drawn.details_open(&body.id) == Some(false) {
        return;
    }
    out.insert(body.id.clone());
    for placement in items(body, at) {
        if !drawn.in_open_tab(&body.id, &placement.pane) || drawn.is_hidden(&placement.id) {
            continue;
        }
        if let LayoutItem::Board(nested) = placement.item {
            drawn_boards(&nested.body, &placement.id, drawn, out);
        }
    }
}

fn fill(body: &mut BoardBody, shown: &BTreeSet<BoardId>, drawn: &DrawnSet, styles: &ChartStyles, run: &RunResult, facts: &impl EngineFacts, verdicts: &mut Verdicts) -> Result<(), Diagnostic> {
    // A title and a text are decided by what the author wrote (`if board.title:`; the model
    // holds no authored empty one), so one a template fills to nothing is still drawn, as an empty
    // heading or text.
    if !shown.contains(&body.id) {
        return fill_layout(&mut body.layout, shown, drawn, styles, run, facts, verdicts);
    }
    if let Some(title) = &body.title {
        let filled = if has_template_syntax(title.as_str()) { words(title.as_str(), &body.id, facts.style(body)?, styles, run, Some(Ledger::Title(body.id.clone())))? } else { title.as_str().to_string() };
        verdicts.record(title.as_str(), &filled, &filled)?;
        if filled != title.as_str() {
            body.title = Some(filled.try_into().map_err(|_| diag::err_internal("a filled board title is not a display text"))?);
        }
    }
    if let Some(text) = &body.text {
        let filled = if has_template_syntax(text.as_str()) { words(text.as_str(), &body.id, facts.style(body)?, styles, run, Some(Ledger::Text(body.id.clone())))? } else { text.as_str().to_string() };
        let linked = bind::links::rewrite_board_links(&filled, run.env.link_context.as_ref());
        verdicts.record(text.as_str(), &filled, &linked)?;
        if linked != text.as_str() {
            body.text = Some(linked.try_into().map_err(|_| diag::err_internal("a filled board text is not markdown"))?);
        }
    }
    fill_open_pane(&mut body.layout, &body.id, drawn, styles, run, facts, verdicts)?;
    fill_layout(&mut body.layout, shown, drawn, styles, run, facts, verdicts)
}

/// The open tab's pane is resolved alone, its own text included, and so is the open pane of a tabs
/// layout written in it.
fn fill_open_pane(layout: &mut Layout, owner: &BoardId, drawn: &DrawnSet, styles: &ChartStyles, run: &RunResult, facts: &impl EngineFacts, verdicts: &mut Verdicts) -> Result<(), Diagnostic> {
    let (Layout::Tabs(tabs), Some(open)) = (layout, drawn.active_tab(owner)) else { return Ok(()) };
    // Every pane's text is measured for the tabs' width, so the closed ones are rendered, and drawn
    // down, as well.
    for (index, other) in tabs.values().enumerate().filter(|(index, _)| *index != open) {
        if let Some(text) = other.body.text.as_ref().filter(|text| has_template_syntax(text.as_str())) {
            let closed = owner.pane(index);
            // A closed pane's text that raises is never drawn; only the budget it draws down, or the engine's own fault, fails the board.
            match words(text.as_str(), &closed, facts.pane_style(&closed)?, styles, run, Some(Ledger::Text(closed.clone()))) {
                Err(error) if [diagnostic::codes::ERR_TEMPLATE_OUTPUT_TOO_LARGE.id, diagnostic::codes::ERR_INTERNAL.id].contains(&error.code) => return Err(error),
                Err(_) | Ok(_) => {}
            }
        }
    }
    let pane = owner.pane(open);
    let tab = &mut tabs[open].body;
    if let Some(text) = &tab.text {
        let filled = if has_template_syntax(text.as_str()) { words(text.as_str(), &pane, facts.pane_style(&pane)?, styles, run, Some(Ledger::Text(pane.clone())))? } else { text.as_str().to_string() };
        verdicts.record(text.as_str(), &filled, &filled)?;
        if filled != text.as_str() {
            tab.text = Some(filled.try_into().map_err(|_| diag::err_internal("a filled tab text is not markdown"))?);
        }
    }
    fill_open_pane(&mut tab.layout, &pane, drawn, styles, run, facts, verdicts)
}

/// Every nested board a layout holds, a tab pane's included; `fill` passes over the ones not drawn.
fn fill_layout(layout: &mut Layout, shown: &BTreeSet<BoardId>, drawn: &DrawnSet, styles: &ChartStyles, run: &RunResult, facts: &impl EngineFacts, verdicts: &mut Verdicts) -> Result<(), Diagnostic> {
    let items: Vec<&mut LayoutItem> = match layout {
        Layout::Rows(items) | Layout::Cols(items) => items.iter_mut().collect(),
        Layout::Grid(grid) => grid.items.iter_mut().map(|cell| &mut cell.item).collect(),
        Layout::Tabs(tabs) => {
            for tab in tabs.values_mut() {
                fill_layout(&mut tab.body.layout, shown, drawn, styles, run, facts, verdicts)?;
            }
            Vec::new()
        }
    };
    for item in items {
        if let LayoutItem::Board(nested) = item {
            fill(&mut nested.body, shown, drawn, styles, run, facts, verdicts)?;
        }
    }
    Ok(())
}

/// `text` with its templates filled as the own text of `board` (a board or tab pane, in its `style`): from the variables, the results of the queries it reads and what its listing calls return.
pub(crate) fn words(text: &str, board: &BoardId, style: &layout::board::assemble::StylePatch, styles: &ChartStyles, run: &RunResult, ledger: Option<Ledger>) -> Result<String, Diagnostic> {
    let context = &styles.context;
    let queries = bind::display_text::text_datasets(text, None, styles, run)?;
    let listings = run.listings.get(board).cloned().unwrap_or_default();
    let formats = bind::formats::aliases_patch(&style.formats);
    let words = bind::display_text::render_text_in(context, text, &run.variables, &run.builtins, &queries, &listings, &formats)?;
    if let Some(key) = ledger {
        run.env.record(key, bind::display_text::text_chunks(context, text, &run.variables, &run.builtins, &queries, &listings, &formats)?);
    }
    Ok(words)
}
