//! The board's template output budget, drawn down as production's legacy render draws it.
//!
//! Production resolves a templated text once per pass that reads it (`resolve_display_text` over
//! `render_with_budget`), and each resolve draws the text's Jinja chunks down one render-wide ceiling. The passes run in
//! a fixed order (`calculate_data_aware_layout`, then `_render_board_svg`), so the chunk that crosses the ceiling, and the
//! total drawn when it does, depend on that order. [`sizing`] lists and applies the draws of the sizing passes, which
//! decide which charts the budget fails; [`painting`] those of the render pass, which the board's header (its title band)
//! shapes and so runs as the board is composed.
//!
//! A crossing aborts the text it lands in (the generator stops, the rest of its chunks are never drawn) and the resolve
//! around it. What follows depends on the pass: a text outside a `try` fails the board; a table measured for its width is
//! resolved where production catches the error ([`Raise::Swallowed`]), so the render goes on with the budget spent; a chart
//! resolved for its height ([`Raise::Fails`]) becomes an error card, whose authored title is then drawn, and charged, at
//! render, where production catches the error again.

use std::collections::{BTreeMap, BTreeSet};

use bind::bound::DrawnSet;
use bind::run::{Ledger, RunResult};
use board_model::board::layout::{items, Layout, LayoutItem};
use board_model::board::{Board, BoardBody};
use board_model::chart::Chart;
use board_model::ids::{BoardId, ChartId, ItemId};
use board_model::style::style::Style;
use diagnostic::Diagnostic;

/// What the root's title costs beyond a stacked title's three render passes (`render_title`, `get_title_height`,
/// `title_line_box`).
#[derive(Clone, Copy)]
pub(crate) struct TitlePasses {
    /// The title-inline check resolved it once first.
    pub checked: bool,
    /// Its variables share the title's band, which resolves it five times (the widths, `render_title`,
    /// `get_title_height`, `title_line_box`, `title_baseline_offset`) in place of the three.
    pub banded: bool,
}

impl TitlePasses {
    fn count(self) -> usize {
        usize::from(self.checked) + if self.banded { 5 } else { 3 }
    }
}

/// What a crossing does to the render.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Raise {
    /// The error reaches the board.
    Board,
    /// Production catches it where the text is resolved; the render goes on.
    Swallowed,
    /// The chart's resolve fails: the chart is an error card carrying the error, at every placement.
    Fails(ChartId),
    /// The same, but at the placement that resolves it: the placements walked before it are already resolved, so only the ones after fail.
    FailsAfter(ChartId, ItemId),
}

/// A chart the budget failed, with the error its error card carries.
pub(crate) struct Failure {
    pub error: Diagnostic,
    /// The placement after which the chart fails, in layout order; none fails it at every placement.
    pub after: Option<ItemId>,
}

/// One resolve of a recorded text.
#[derive(Clone, Debug)]
struct Step {
    key: Ledger,
    raise: Raise,
    /// The resolve this draw belongs to: once a crossing aborts it, its later draws are not made.
    group: Option<usize>,
}

fn step(key: Ledger, raise: Raise) -> Step {
    Step { key, raise, group: None }
}

fn board_step(key: Ledger) -> Step {
    step(key, Raise::Board)
}

struct Builder<'a> {
    board: &'a Board,
    drawn: &'a DrawnSet,
    /// The nested boards a cols row moves down once the layout is assigned.
    shifted: &'a BTreeSet<ItemId>,
    steps: Vec<Step>,
    groups: usize,
}

impl<'a> Builder<'a> {
    fn chart(&self, id: &ChartId) -> Option<&'a Chart> {
        self.board.body.charts.get(id.as_str())
    }

    /// `_assign_title_shifts_in_tree`: each layout's conditions, the layouts below it first, then, for a `cols` row, its conditions
    /// again and the title of each cell measured.
    fn title_shifts(&mut self, body: &'a BoardBody, at: &ItemId) {
        self.level(body, at);
        for (nested_at, nested) in self.drawn_boards(body, at) {
            self.title_shifts(nested, &nested_at);
        }
        if matches!(body.layout, Layout::Cols(_)) {
            self.level(body, at);
            for (_, nested) in self.drawn_boards(body, at) {
                self.cell_title(nested);
            }
        }
    }

    /// `_title_band_targets`: a nested board in a `cols` row with a title measures it twice (`get_title_height`,
    /// `title_baseline_offset`).
    fn cell_title(&mut self, board: &BoardBody) {
        if board.title.is_some() {
            self.steps.extend([board_step(Ledger::Title(board.id.clone())), board_step(Ledger::Title(board.id.clone()))]);
        }
    }

    /// `_shifts_a_board`: the layout's conditions, then each nested board in turn until one is moved, the boards below it asked first.
    fn shifts_a_board(&mut self, body: &'a BoardBody, at: &ItemId) -> bool {
        self.level(body, at);
        for (nested_at, nested) in self.drawn_boards(body, at) {
            if self.shifted.contains(&nested_at) || self.shifts_a_board(nested, &nested_at) {
                return true;
            }
        }
        false
    }

    /// `size_layout`: each chart and nested board measured, the root title, the layout assigned its cells, the pie modes recorded and
    /// the cols rows' titles shifted.
    fn size_layout(&mut self, resolved: &mut Resolved<'a>) {
        let (body, root) = (&self.board.body, ItemId::root());
        self.height(body, &root, resolved, Scope { root: true, style: body.style.as_deref() });
        self.steps.push(board_step(Ledger::Title(body.id.clone())));
        self.layout_items(body, &root, resolved);
        self.round(body, &root);
        self.title_shifts(body, &root);
    }

    /// The draws of resolving the chart `id`: a pie's slice labels, then its authored texts in its family's order.
    fn resolve(&mut self, id: &ChartId, chart: &Chart, raise: Raise) {
        self.groups += 1;
        let group = Some(self.groups);
        let labels = matches!(chart, Chart::Pie(_) | Chart::Donut(_)).then(|| Ledger::Labels(id.clone()));
        let texts = bind::failed::resolve_texts(chart).into_iter().map(|text| Ledger::Chart(id.clone(), text.to_string()));
        let steps: Vec<Step> = labels.into_iter().chain(texts).map(|key| Step { key, raise: raise.clone(), group }).collect();
        self.steps.extend(steps);
    }

    /// The conditions of the items a layout draws from, in layout order: `active_layout_items` and `drawn_items` evaluate each
    /// item's `visible:` whether or not it draws, and an inactive tab's items are not asked.
    fn level(&mut self, body: &BoardBody, at: &ItemId) {
        for placement in items(body, at).filter(|placement| self.drawn.in_open_tab(&body.id, &placement.pane)) {
            self.steps.push(board_step(Ledger::Condition(placement.id.clone())));
        }
    }

    /// The nested boards a body draws, in layout order, with where each sits.
    fn drawn_boards(&self, body: &'a BoardBody, at: &ItemId) -> Vec<(ItemId, &'a BoardBody)> {
        if self.drawn.details_open(&body.id) == Some(false) {
            return Vec::new();
        }
        items(body, at)
            .filter(|placement| self.drawn.in_open_tab(&body.id, &placement.pane) && !self.drawn.is_hidden(&placement.id))
            .filter_map(|placement| match placement.item {
                LayoutItem::Board(nested) => Some((placement.id, &nested.body)),
                LayoutItem::Chart { .. } => None,
            })
            .collect()
    }

    /// A walk of the whole tree that asks each drawn level's conditions (`_drawn_text`, `_record_pie_modes_in_tree`, ...).
    fn round(&mut self, body: &'a BoardBody, at: &ItemId) {
        self.level(body, at);
        for (nested_at, nested) in self.drawn_boards(body, at) {
            self.round(nested, &nested_at);
        }
    }

    /// The tab pane a tabs layout draws, which production sizes as a nested board holding the tab's text.
    fn open_pane(&self, body: &BoardBody) -> Option<BoardId> {
        match (&body.layout, self.drawn.active_tab(&body.id)) {
            (Layout::Tabs(_), Some(open)) => Some(body.id.pane(open)),
            _ => None,
        }
    }

    /// The texts of every drawn board, the root first, nested boards in layout order below their parent, a tab pane after its tabs layout's board.
    fn texts(&self, body: &'a BoardBody, at: &ItemId, out: &mut Vec<Ledger>) {
        out.push(Ledger::Text(body.id.clone()));
        out.extend(self.open_pane(body).map(Ledger::Text));
        for (nested_at, nested) in self.drawn_boards(body, at) {
            self.texts(nested, &nested_at, out);
        }
    }

    /// `board_intrinsic_width`: a board's own title and text, then its layout's items, a table's columns and a nested board's own width.
    fn width(&mut self, body: &'a BoardBody, at: &ItemId, hugs_table: &dyn Fn(&ItemId) -> bool, data: bool) {
        let (title, text) = (Ledger::Title(body.id.clone()), Ledger::Text(body.id.clone()));
        self.steps.extend([board_step(title.clone()), board_step(title), board_step(text)]);
        if let Layout::Tabs(tabs) = &body.layout {
            // A tabs layout is measured without data, each pane's own width in turn and the drawn pane's items after it.
            for index in 0..tabs.len() {
                let pane = body.id.pane(index);
                self.steps.extend([board_step(Ledger::Title(pane.clone())), board_step(Ledger::Title(pane.clone())), board_step(Ledger::Text(pane))]);
                if self.drawn.active_tab(&body.id) == Some(index) {
                    self.width_items(body, at, hugs_table, false);
                }
            }
        } else {
            self.width_items(body, at, hugs_table, data);
        }
    }

    /// A layout's conditions, then each drawn item's width: a table's columns and a nested board's own width.
    fn width_items(&mut self, body: &'a BoardBody, at: &ItemId, hugs_table: &dyn Fn(&ItemId) -> bool, data: bool) {
        self.level(body, at);
        for placement in items(body, at).filter(|placement| self.drawn.in_open_tab(&body.id, &placement.pane) && !self.drawn.is_hidden(&placement.id)) {
            match placement.item {
                LayoutItem::Chart { id, .. } => {
                    if let Some(chart @ Chart::Table(_)) = self.chart(id).filter(|_| data && hugs_table(&placement.id)) {
                        self.resolve(id, chart, Raise::Swallowed);
                    }
                }
                LayoutItem::Board(nested) if self.drawn.details_open(&nested.body.id) != Some(false) => self.width(&nested.body, &placement.id, hugs_table, data),
                LayoutItem::Board(_) => {}
            }
        }
    }

    /// `opens_with_text`: a rows layout asks each item's condition until one is drawn.
    fn opens_with_text(&mut self, body: &BoardBody, at: &ItemId) {
        if !matches!(body.layout, Layout::Rows(_)) {
            return;
        }
        for placement in items(body, at) {
            self.steps.push(board_step(Ledger::Condition(placement.id.clone())));
            if !self.drawn.is_hidden(&placement.id) {
                return;
            }
        }
    }

    /// `calculate_layout_height`: the layout's conditions, then each item measured in order: a chart resolved once per board that
    /// holds it, a nested board's title and text and then its own layout's height.
    fn height(&mut self, body: &'a BoardBody, at: &ItemId, resolved: &mut Resolved<'a>, scope: Scope<'a>) {
        self.level(body, at);
        if let Some(pane) = self.open_pane(body) {
            self.steps.extend([board_step(Ledger::Title(pane.clone())), board_step(Ledger::Text(pane))]);
        }
        for placement in items(body, at).filter(|placement| self.drawn.in_open_tab(&body.id, &placement.pane) && !self.drawn.is_hidden(&placement.id)) {
            match placement.item {
                LayoutItem::Chart { id, .. } => {
                    if let (true, Some(chart)) = (resolved.first_placement(&scope, id), self.chart(id)) {
                        self.resolve(id, chart, Raise::Fails(id.clone()));
                    }
                }
                LayoutItem::Board(nested) if self.drawn.details_open(&nested.body.id) != Some(false) => {
                    self.row_height(&nested.body, &placement.id, resolved);
                }
                LayoutItem::Board(_) => {}
            }
        }
    }

    /// A nested board measured as a row's content (`get_item_content_height`): its title and text, the item that opens it, then its
    /// own layout's height.
    fn row_height(&mut self, board: &'a BoardBody, at: &ItemId, resolved: &mut Resolved<'a>) {
        self.steps.extend([board_step(Ledger::Title(board.id.clone())), board_step(Ledger::Text(board.id.clone()))]);
        self.opens_with_text(board, at);
        self.height(board, at, resolved, Scope { root: false, style: board.style.as_deref() });
    }

    /// `calculate_layout_items`: the layout's conditions, each nested board it draws measured as a row, then each laid out in turn:
    /// its title, text and opening item, and its own items after.
    fn layout_items(&mut self, body: &'a BoardBody, at: &ItemId, resolved: &mut Resolved<'a>) {
        self.level(body, at);
        if let Some(pane) = self.open_pane(body) {
            for _ in 0..2 {
                self.steps.extend([board_step(Ledger::Title(pane.clone())), board_step(Ledger::Text(pane.clone()))]);
            }
        }
        let nested = self.drawn_boards(body, at);
        for (nested_at, board) in &nested {
            self.row_height(board, nested_at, resolved);
        }
        for (nested_at, board) in nested {
            self.steps.extend([board_step(Ledger::Title(board.id.clone())), board_step(Ledger::Text(board.id.clone()))]);
            self.opens_with_text(board, &nested_at);
            self.layout_items(board, &nested_at, resolved);
        }
    }

    /// `calculate_data_aware_layout`, after the host's own first walk of the conditions (`chart_facts_of`, which the Python side keeps
    /// drawing down before the engine runs): the width pass, the prose plan, each chart resolved for its height, the root title
    /// measured, the layout assigned its cells, and the walks that settle each placement.
    fn sizing(&mut self, hugs_table: &dyn Fn(&ItemId) -> bool) {
        let body = &self.board.body;
        let root = ItemId::root();
        // `board_container_width`: an authored `width:` is the container, so nothing is measured for it.
        if self.board.width.is_none() {
            self.width(body, &root, hugs_table, true);
        }
        // `plan_board_prose` walks the tree twice, then reads each board's text twice (`_run_grid`, `_goes_multi_column`).
        self.round(body, &root);
        self.round(body, &root);
        let mut texts = Vec::new();
        self.texts(body, &root, &mut texts);
        for _ in 0..2 {
            self.steps.extend(texts.iter().cloned().map(board_step));
        }
        let mut resolved = Resolved::default();
        self.size_layout(&mut resolved);
        // A nested board a cols row moved down drops its layout, which the first pass sized without it: sized again.
        if self.shifts_a_board(body, &root) {
            self.size_layout(&mut resolved);
        }
        // `_snapshot_authored_slot_heights`, `_ensure_resolved_variants_in_tree`.
        for _ in 0..2 {
            self.round(body, &root);
        }
        self.unsized_charts(body, &root, true);
    }

    /// `_build_resolved_layout`: each chart the sizing never measured (a hidden item, a closed details, an inactive tab, whatever such a
    /// board holds) is resolved once more at its own placement, in layout order, each a chart of its own that can fail.
    fn unsized_charts(&mut self, body: &'a BoardBody, at: &ItemId, sized: bool) {
        let sized = sized && self.drawn.details_open(&body.id) != Some(false);
        for placement in items(body, at) {
            let placement_sized = sized && self.drawn.in_open_tab(&body.id, &placement.pane) && !self.drawn.is_hidden(&placement.id);
            match placement.item {
                LayoutItem::Chart { id, .. } if !placement_sized => {
                    if let Some(chart) = self.chart(id) {
                        self.resolve(id, chart, Raise::FailsAfter(id.clone(), placement.id.clone()));
                    }
                }
                LayoutItem::Chart { .. } => {}
                LayoutItem::Board(nested) => self.unsized_charts(&nested.body, &placement.id, placement_sized),
            }
        }
    }

    /// `render_board_svg` onward: a board's title, its text, and for the root the page title again; then each item in layout
    /// order, its `visible:` condition first, a failed chart's title, a nested board's own pass.
    fn painting(&mut self, body: &BoardBody, at: &ItemId, root: Option<TitlePasses>, failed: &BTreeSet<ItemId>) {
        if self.drawn.details_open(&body.id) == Some(false) {
            return;
        }
        let title = Ledger::Title(body.id.clone());
        self.steps.extend((0..root.map_or(3, TitlePasses::count)).map(|_| board_step(title.clone())));
        self.steps.push(board_step(Ledger::Text(body.id.clone())));
        if root.is_some() {
            self.steps.push(board_step(title));
        }
        if let (Layout::Tabs(_), Some(open)) = (&body.layout, self.drawn.active_tab(&body.id)) {
            self.steps.push(board_step(Ledger::Text(body.id.pane(open))));
        }
        if root.is_some() {
            self.opens_with_text(body, at);
        }
        for placement in items(body, at) {
            if !self.drawn.in_open_tab(&body.id, &placement.pane) {
                continue;
            }
            self.steps.push(board_step(Ledger::Condition(placement.id.clone())));
            if self.drawn.is_hidden(&placement.id) {
                continue;
            }
            match placement.item {
                // A failed chart's card draws its authored title, and production catches the budget error there.
                LayoutItem::Chart { id, .. } if failed.contains(&placement.id) => {
                    self.steps.push(step(Ledger::FailedTitle(id.clone()), Raise::Swallowed));
                    if let Some(title) = self.chart(id).and_then(bind::failed::authored_title) {
                        self.steps.push(step(Ledger::Chart(id.clone(), title.to_string()), Raise::Swallowed));
                    }
                }
                LayoutItem::Chart { .. } => {}
                LayoutItem::Board(nested) => self.painting(&nested.body, &placement.id, None, failed),
            }
        }
        self.opens_with_text(body, at);
    }
}

/// The style a board's charts resolve under: its own, which normalize cascades from its parents, the root's apart from every nested
/// board's.
#[derive(Clone, Copy, PartialEq)]
struct Scope<'a> {
    root: bool,
    style: Option<&'a Style>,
}

/// The charts production has resolved for their height. Its cache is keyed by the chart and the value of the resolved style of the
/// board that holds it, so nested boards with equal styles share one resolve.
#[derive(Default)]
struct Resolved<'a>(Vec<(Scope<'a>, ChartId)>);

impl<'a> Resolved<'a> {
    fn first_placement(&mut self, scope: &Scope<'a>, chart: &ChartId) -> bool {
        let seen = self.0.iter().any(|(held, id)| held == scope && id == chart);
        if !seen {
            self.0.push((*scope, chart.clone()));
        }
        !seen
    }
}

/// Draws `steps` down the ceiling. The first chunk past it ends its text and the resolve around it; a [`Raise::Board`] crossing is
/// production's `ERR-TEMPLATE-OUTPUT-TOO-LARGE` with the total drawn at that chunk, a chart's is that error as the chart's own, any
/// other leaves the budget spent for the next draw.
fn draw_down(run: &RunResult, steps: &[Step]) -> Result<BTreeMap<ChartId, Failure>, Diagnostic> {
    let (mut aborted, mut failures) = (BTreeSet::new(), BTreeMap::new());
    for step in steps {
        if step.group.is_some_and(|group| aborted.contains(&group)) || matches!(&step.raise, Raise::Fails(chart) | Raise::FailsAfter(chart, _) if failures.contains_key(chart)) {
            continue;
        }
        if let Err(crossed) = run.env.charge_chunks(&step.key) {
            match &step.raise {
                Raise::Board => return Err(crossed),
                Raise::Swallowed => {}
                Raise::Fails(chart) => {
                    failures.entry(chart.clone()).or_insert(Failure { error: crossed, after: None });
                }
                Raise::FailsAfter(chart, at) => {
                    failures.entry(chart.clone()).or_insert(Failure { error: crossed, after: Some(at.clone()) });
                }
            }
            aborted.extend(step.group);
        }
    }
    Ok(failures)
}

/// The sizing passes' draws, and the charts the budget failed with the error each carries.
pub(crate) fn sizing(board: &Board, drawn: &DrawnSet, hugs_table: &dyn Fn(&ItemId) -> bool, shifted: &BTreeSet<ItemId>, run: &RunResult) -> Result<BTreeMap<ChartId, Failure>, Diagnostic> {
    let mut builder = Builder { board, drawn, shifted, steps: Vec::new(), groups: 0 };
    builder.sizing(hugs_table);
    draw_down(run, &builder.steps)
}

/// The render pass's draws; `failed` holds the placements drawn as error cards.
pub(crate) fn painting(board: &Board, drawn: &DrawnSet, failed: &BTreeSet<ItemId>, root: TitlePasses, run: &RunResult) -> Result<(), Diagnostic> {
    let no_shifts = BTreeSet::new();
    let mut builder = Builder { board, drawn, shifted: &no_shifts, steps: Vec::new(), groups: 0 };
    builder.painting(&board.body, &ItemId::root(), Some(root), failed);
    draw_down(run, &builder.steps).map(|_| ())
}

/// Whether a drawn `cols` row holds a nested board: only then can a title shift move one.
pub(crate) fn cols_hold_board(board: &Board, drawn: &DrawnSet) -> bool {
    fn has_cols_with_board(body: &BoardBody, at: &ItemId, drawn: &DrawnSet) -> bool {
        let nested: Vec<_> = items(body, at)
            .filter(|placement| drawn.in_open_tab(&body.id, &placement.pane) && !drawn.is_hidden(&placement.id))
            .filter_map(|placement| match placement.item {
                LayoutItem::Board(nested) => Some((placement.id, &nested.body)),
                LayoutItem::Chart { .. } => None,
            })
            .collect();
        (matches!(body.layout, Layout::Cols(_)) && !nested.is_empty()) || nested.iter().any(|(nested_at, nested)| has_cols_with_board(nested, nested_at, drawn))
    }
    has_cols_with_board(&board.body, &ItemId::root(), drawn)
}

/// The placements of `chart` that come after `marker` in layout order, nested boards and hidden items included.
pub(crate) fn placements_after(board: &Board, marker: &ItemId, chart: &ChartId) -> Vec<ItemId> {
    fn walk(body: &BoardBody, at: &ItemId, chart: &ChartId, out: &mut Vec<ItemId>) {
        for placement in items(body, at) {
            match placement.item {
                LayoutItem::Chart { id, .. } if id == chart => out.push(placement.id),
                LayoutItem::Chart { .. } => {}
                LayoutItem::Board(nested) => walk(&nested.body, &placement.id, chart, out),
            }
        }
    }
    let mut all = Vec::new();
    walk(&board.body, &ItemId::root(), chart, &mut all);
    let from = all.iter().position(|at| at == marker).map_or(0, |index| index + 1);
    all.split_off(from)
}
