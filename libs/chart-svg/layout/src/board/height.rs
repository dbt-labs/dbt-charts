//! Board heights and boxes: each board's height bottom-up from its charts'
//! natural heights, then every drawn item's box top-down in the height its
//! board is given (SL L7–L14, N2–N4, S4, S5). A chart's natural plan is fallible.

use std::collections::{BTreeMap, BTreeSet};

use diagnostic::{diag, Diagnostic};

use crate::board::band::{row_shifts, TitleShift};
use crate::board::grid::grid_cells;
use crate::board::tree::{Cell, Chart, Content, Details, Item, Kind, Node, Spare, Title};
use crate::board::width::{item_widths, Placed};
use crate::title::TitleMetrics;

/// One pagination control bar, which the board's sizer owns and hands the renderer as
/// `board_style.pagination_control_height`, so both sides reserve the same
/// band. It has two meanings there too: how much taller than its authored `height:` a lone table's slot may grow, to
/// hold every row rather than paginate (here), and the band under a scrolling or paged table's rows that the pager
/// takes (`layout/src/families/table.rs`'s `visible_rows` and canvas).
pub const TABLE_PAGINATION_CONTROL_HEIGHT: f64 = 28.0;

/// What a chart needs at a width: its natural height there, card padding
/// included but not the shift its title band gives it, and where its
/// title sits from its top, `None` for a chart that takes no part in a row's
/// title band (a kpi, a callout, an untitled chart).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NaturalPlan {
    pub height: f64,
    pub title: Option<TitleMetrics>,
}

/// A chart's natural plan at its box width, its title in the face of the second width's tier.
pub type Natural<'a> = dyn FnMut(&Chart, f64, f64) -> Result<NaturalPlan, Diagnostic> + 'a;

/// A board measured: its height, and what each drawn item needs. Heights are
/// measured once; assignment reads them back, so the two cannot disagree.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// The board's height: its band, its layout and its vertical chrome.
    pub height: f64,
    /// Its layout's height alone, which a board drawn at its own height gives its items, so the
    /// band and chrome are never added and taken off again.
    layout: f64,
    /// The width of the board's content, which its columns and tracks divide.
    width: f64,
    /// Per item, `None` when not drawn.
    items: Vec<Option<Slot>>,
    /// Per item, the grid cell it occupies, an auto-placed item's included.
    cells: Vec<Option<Cell>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Slot {
    width: f64,
    /// What the item needs: a chart's natural height at `width`, a board's
    /// height with any details bar above it, and the body shift its title band
    /// gives it.
    content: f64,
    /// A chart's title metrics; a board's are on its node.
    title: Option<TitleMetrics>,
    /// Where the item's title and body move in its title band.
    shift: TitleShift,
    /// A nested board's measure; `None` for a chart, or while collapsed.
    board: Option<Measured>,
}

/// A drawn item's box, in its board's layout area: below the board's band,
/// inside its chrome. A nested board's items are in `board`, likewise relative
/// to its own layout area.
#[derive(Debug, Clone, PartialEq)]
pub struct Boxed {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The shift its title band gives the item. A board's band and layout area
    /// sit `body_dy` below where its chrome puts them.
    pub shift: TitleShift,
    /// How much taller its `cols` row makes the chart than its own natural height, the row's title
    /// shifts apart: the chart is rendered this much taller at the row's height
    /// (`fix_slot_heights`). Zero outside a `cols` row.
    pub stretch: f64,
    /// Whether an ancestor's row made the board this item sits in taller than the layout it measured: the slot height is set
    /// through the tree, and a card it does not re-render, a KPI, keeps its own height inside it.
    pub grown: bool,
    /// How far above its drawn place sizing's frame puts it: sizing stacks a row of KPIs at the cards' static height, though the row draws at
    /// what its cards need, so what follows it is drawn lower than sizing places it.
    pub sized_dy: f64,
    pub board: Option<Vec<Option<Boxed>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Boxes {
    /// Per item, `None` when not drawn.
    pub items: Vec<Option<Boxed>>,
    pub diagnostics: Vec<Diagnostic>,
}

/// A board's drawn items with what was measured for each.
struct Drawn<'a> {
    item: &'a Item,
    slot: &'a Slot,
    cell: Option<Cell>,
    /// Its index among all the board's items.
    at: usize,
}

/// Measures `board` in `available` px of content width. `natural` is asked once
/// for each drawn chart, at the width its box will have and the title tier its row gives it. Every `cols` row's
/// title band is resolved before any height is, so each cell's height holds its
/// own shift. A chart whose natural height cannot be found is that error.
pub fn measure(board: &Node, available: f64, card_gap: f64, natural: &mut Natural) -> Result<Measured, Diagnostic> {
    let placed = item_widths(board, available, card_gap)?;
    let mut measured = plan(board, available, &placed, natural, None)?;
    shift_rows(board, &mut measured)?;
    finish(board, &mut measured, card_gap);
    Ok(measured)
}

/// The slots of `board`'s drawn items, each chart asked, no height folded yet. `band_tier` is the
/// title tier width of the `cols` row whose band an untitled wrapper passes its titles into.
fn plan(
    board: &Node,
    available: f64,
    placed: &[Option<Placed>],
    natural: &mut Natural,
    band_tier: Option<f64>,
) -> Result<Measured, Diagnostic> {
    let row_tier = if board.kind == Kind::Cols { narrowest(board, placed) } else { None };
    let first = placed.iter().position(Option::is_some);
    let passes = |at: usize| board.title == Title::Wraps && board.details.is_none() && (board.kind == Kind::Cols || Some(at) == first);
    let items: Vec<Option<Slot>> = board
        .items
        .iter()
        .zip(placed)
        .enumerate()
        .map(|(at, (item, placed))| {
            let Some(placed) = placed.as_ref() else { return Ok(None) };
            let tier = match (row_tier, band_tier.filter(|_| passes(at))) {
                (Some(row), Some(band)) => Some(row.min(band)),
                (row, band) => row.or(band),
            };
            let (content, title, nested) = match &item.content {
                Content::Chart(chart) => {
                    let tier = tier.filter(|_| chart.titled).unwrap_or(placed.width);
                    let plan = natural(chart, placed.width, tier)?;
                    (plan.height, plan.title, None)
                }
                Content::Board(Node {
                    details:
                        Some(Details {
                            collapsed: true,
                            summary_height,
                            ..
                        }),
                    ..
                }) => (*summary_height, None, None),
                Content::Board(inner) => {
                    let inner_placed = placed
                        .board
                        .as_deref()
                        .expect("item_widths places a nested board's items");
                    let planned = plan(inner, placed.width - inner.chrome, inner_placed, natural, tier)?;
                    (0.0, None, Some(planned))
                }
            };
            Ok(Some(Slot {
                width: placed.width,
                content,
                title,
                shift: TitleShift::default(),
                board: nested,
            }))
        })
        .collect::<Result<_, Diagnostic>>()?;
    let cells = match board.kind {
        Kind::Grid { columns } => place_grid(columns, board, &items),
        _ => vec![None; items.len()],
    };
    Ok(Measured {
        height: 0.0,
        layout: 0.0,
        width: available,
        items,
        cells,
    })
}

/// The narrowest card among the titled charts of a `cols` row, which every one of them takes the
/// title tier of; `None` when it has none. They are found as [`title_targets`] walks the row, before
/// any is asked its plan.
fn narrowest(board: &Node, placed: &[Option<Placed>]) -> Option<f64> {
    let mut widths = Vec::new();
    for (item, placed) in board.items.iter().zip(placed) {
        if let Some(placed) = placed {
            titled_widths(item, placed, &mut widths);
        }
    }
    widths.into_iter().reduce(f64::min)
}

fn titled_widths(item: &Item, placed: &Placed, widths: &mut Vec<f64>) {
    match &item.content {
        Content::Chart(chart) if chart.titled => widths.push(placed.width),
        Content::Board(inner) if inner.details.is_none() && inner.title == Title::Wraps => {
            let inner_placed = placed.board.as_deref().expect("item_widths places a nested board's items");
            let count = if inner.kind == Kind::Cols { usize::MAX } else { 1 };
            let drawn = inner.items.iter().zip(inner_placed).filter_map(|(item, placed)| Some((item, placed.as_ref()?)));
            for (item, placed) in drawn.take(count) {
                titled_widths(item, placed, widths);
            }
        }
        _ => {}
    }
}

/// Gives every title band's titled cells their shifts (a `cols` row, or the cards that start on one grid row), inner boards first: a
/// row inside an untitled `cols` wrapper shares its parent's band, so the
/// parent's shift is the one that stands.
///
/// A title an untitled wrapper passes into the band that the band moves from
/// where the wrapper's own row put it. The band moves it after sizing, without reflowing the row
/// (quirk class Q2g's law), and the moved item's cell grows by the move, a chart's or a board's
/// (D-30, Q2g's clean law).
fn shift_rows(board: &Node, measured: &mut Measured) -> Result<(), Diagnostic> {
    for (item, slot) in board.items.iter().zip(measured.items.iter_mut()) {
        if let (Content::Board(inner), Some(slot)) = (&item.content, slot) {
            if let Some(planned) = slot.board.as_mut() {
                shift_rows(inner, planned)?;
            }
        }
    }
    // A `cols` row is one band; a grid's band is the cards that start on one row.
    let mut bands: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (at, slot) in measured.items.iter().enumerate() {
        if slot.is_none() {
            continue;
        }
        let start = match board.kind {
            Kind::Cols => 0,
            Kind::Grid { .. } => measured.cells[at].expect("a grid places every drawn item").row,
            _ => return Ok(()),
        };
        bands.entry(start).or_default().push(at);
    }
    for band in bands.into_values() {
        let mut targets = Vec::new();
        for &at in &band {
            let slot = measured.items[at].as_ref().expect("a band holds drawn items");
            title_targets(&board.items[at], slot, &mut vec![at], 0.0, &mut targets);
        }
        let shifts = row_shifts(&targets.iter().map(|(_, m)| *m).collect::<Vec<_>>());
        for ((path, _), shift) in targets.iter().zip(shifts) {
            // A heading-text card moves by `title_dy` and is that much taller (`boards.py`'s `text_shift`): the row's
            // `body_dy` below its heading is not its own, as it has no title block to move the body under.
            let text_card = matches!(item_at(board, path).content, Content::Board(Node { title: Title::OwnText(_), .. }));
            let shift = if text_card { TitleShift { title_dy: shift.title_dy, body_dy: shift.title_dy } } else { shift };
            slot_at(measured, path).shift = shift;
        }
    }
    Ok(())
}

/// The items that draw a band cell's titles, as paths from the row, with the
/// title metrics each has from the cell's top. A titled chart or board draws its
/// own. An untitled board that only wraps a `cols` draws one title per item, and
/// one that only wraps a `rows` draws its first item's; those items are the
/// targets, `above` px below the cell's top. A details section draws a summary
/// bar, not a title.
fn title_targets(
    item: &Item,
    slot: &Slot,
    path: &mut Vec<usize>,
    above: f64,
    targets: &mut Vec<(Vec<usize>, TitleMetrics)>,
) {
    let shifted = |m: TitleMetrics| TitleMetrics {
        ascent: m.ascent + above,
        tail: m.tail,
    };
    match &item.content {
        Content::Chart(_) => targets.extend(slot.title.map(|m| (path.clone(), shifted(m)))),
        Content::Board(inner) if inner.details.is_some() => {}
        Content::Board(Node {
            title: Title::Own(m) | Title::OwnText(m),
            ..
        }) => targets.push((path.clone(), shifted(*m))),
        Content::Board(inner) if inner.title == Title::Wraps => {
            let planned = slot.board.as_ref().expect("a drawn board is planned");
            let wrapped = inner
                .items
                .iter()
                .zip(&planned.items)
                .enumerate()
                .filter_map(|(at, (item, slot))| Some((at, item, slot.as_ref()?)));
            let count = if inner.kind == Kind::Cols {
                usize::MAX
            } else {
                1
            };
            for (at, item, slot) in wrapped.take(count) {
                path.push(at);
                title_targets(item, slot, path, above + inner.chrome_top, targets);
                path.pop();
            }
        }
        Content::Board(_) => {}
    }
}

/// The item a path from `board` names.
fn item_at<'a>(board: &'a Node, path: &[usize]) -> &'a Item {
    let item = &board.items[path[0]];
    match (&item.content, &path[1..]) {
        (_, []) => item,
        (Content::Board(inner), rest) => item_at(inner, rest),
        (Content::Chart(_), _) => unreachable!("a path descends through boards"),
    }
}

fn slot_at<'a>(measured: &'a mut Measured, path: &[usize]) -> &'a mut Slot {
    let slot = measured.items[path[0]].as_mut().expect("a target is drawn");
    match path[1..] {
        [] => slot,
        _ => slot_at(
            slot.board.as_mut().expect("a wrapper is planned"),
            &path[1..],
        ),
    }
}

/// Folds heights bottom-up: a chart is its natural height and its shift; a
/// board its band, layout and chrome, and its own shift when a title band
/// gave it one.
fn finish(board: &Node, measured: &mut Measured, card_gap: f64) {
    let gap = board.gap + card_gap;
    for (item, slot) in board.items.iter().zip(measured.items.iter_mut()) {
        let Some(slot) = slot else { continue };
        if let (Content::Board(inner), Some(planned)) = (&item.content, slot.board.as_mut()) {
            finish(inner, planned, card_gap);
            slot.content = planned.height + details_chrome(inner);
        }
        slot.content += grown_by_shift(item, slot);
    }
    measured.layout = layout_extent(board, measured, gap);
    measured.height = board.band + measured.layout + board.chrome_height;
}

/// The summary bar a details section adds above its content, and the offset the content sits
/// below it: the section's border ends with its content, so its cell is what it draws. A plain
/// board adds nothing.
fn details_chrome(board: &Node) -> f64 {
    board
        .details
        .map_or(0.0, |d| d.summary_height + d.content_offset)
}

fn drawn<'a>(board: &'a Node, measured: &'a Measured) -> Vec<Drawn<'a>> {
    board
        .items
        .iter()
        .zip(&measured.items)
        .zip(&measured.cells)
        .enumerate()
        .filter_map(|(at, ((item, slot), cell))| {
            Some(Drawn {
                item,
                slot: slot.as_ref()?,
                cell: *cell,
                at,
            })
        })
        .collect()
}

/// A layout's height: its drawn items folded per layout type, never under `min_height`; with
/// nothing drawn, `min_height`.
fn layout_extent(board: &Node, measured: &Measured, gap: f64) -> f64 {
    let items = drawn(board, measured);
    if items.is_empty() {
        return board.min_height;
    }
    let cost = |slot: &Slot| slot.content;
    let height = match board.kind {
        Kind::Rows => rows_measure(&items, gap, cost),
        // `cols_boxes`: an authored height at least the content wins; otherwise the row is the content.
        Kind::Cols => {
            let demand = cols_demand(&items, 0.0, |d| d.slot.content);
            let row = if demand.specified > 0.0 && demand.specified >= demand.auto {
                demand.specified
            } else {
                demand.auto
            };
            row.max(grown_row(&items, 0.0))
        }
        Kind::Grid { .. } => {
            let rows = grid_rows(&items, 0.0, cost).0;
            rows.values().sum::<f64>() + gap * (rows.len() - 1) as f64
        }
        Kind::Tabs { pane_top, rail, .. } => (pane_top + rows_measure(&items[..1], 0.0, cost)).max(rail),
    };
    height.max(board.min_height)
}

/// An item's authored height in px, `None` when auto. A percentage resolves
/// against `against`; the measure has no room yet and passes 0, so it falls
/// through to the content, and assignment resolves it.
fn authored(item: &Item, against: f64) -> Option<f64> {
    item.height
        .map(|height| height.resolve(against))
        .filter(|&px| px > 0.0)
}

fn rows_measure(items: &[Drawn], gap: f64, cost: impl Fn(&Slot) -> f64) -> f64 {
    let heights: f64 = items
        .iter()
        .zip(rows_specified(items, 0.0))
        .map(|(d, specified)| specified.unwrap_or_else(|| cost(d.slot)))
        .sum();
    heights + gap * (items.len() - 1) as f64
}

/// A rows item's authored height as a ceiling over its content, `None` when auto:
/// `min(authored, content)` when anything inside measures, so a card that
/// draws to its content under a shorter authored height is clamped to it. A lone table whose rows
/// overshoot the height by no more than one pagination bar takes its content instead.
fn rows_specified(items: &[Drawn], against: f64) -> Vec<Option<f64>> {
    items
        .iter()
        .map(|d| {
            let authored = authored(d.item, against)?;
            let content = d.slot.content;
            Some(if is_single_table(d.item) && content > authored && content - authored <= TABLE_PAGINATION_CONTROL_HEIGHT {
                content
            } else if content > 0.0 {
                authored.min(content)
            } else {
                // Nothing inside measures (a color swatch): the box is all there is.
                authored
            })
        })
        .collect()
}

/// A `height:` wrapper around exactly one table.
fn is_single_table(item: &Item) -> bool {
    matches!(&item.content, Content::Board(inner)
        if matches!(inner.items.as_slice(),
            [Item { content: Content::Chart(chart), .. }] if chart.table))
}

/// What a cols row's cells ask for, in px: the tallest authored height, the
/// tallest content of a cell with none, and the tallest a cell draws.
struct ColsDemand {
    specified: f64,
    auto: f64,
    drawn: f64,
}

/// A percentage height resolves against `available`. A content-sized cell
/// (every chart in it draws to its content) with an authored height reserves
/// the row at that height but draws only its content.
fn cols_demand(items: &[Drawn], available: f64, content: impl Fn(&Drawn) -> f64) -> ColsDemand {
    let mut demand = ColsDemand {
        specified: 0.0,
        auto: 0.0,
        drawn: 0.0,
    };
    for d in items {
        match authored(d.item, available) {
            Some(px) if !holds_only_content_sized(d.item) => {
                demand.specified = demand.specified.max(px);
                demand.drawn = demand.drawn.max(px);
            }
            Some(px) => {
                demand.specified = demand.specified.max(px);
                demand.drawn = demand.drawn.max(content(d).min(px));
            }
            None => {
                demand.auto = demand.auto.max(content(d));
                demand.drawn = demand.drawn.max(content(d));
            }
        }
    }
    demand
}

/// How tall a cols row is once the cells that grow by their title shift are drawn: such a cell is
/// the row as sized before any shift, then its own `body_dy` (`render_cols_layout` stacks by what each
/// cell drew). A table and a spark_bar grow (a titled nested board holds its shift instead, `held_shift`); a plot's cell grows by its shift too
/// (D-30, Q2g), which the row's content already holds. A table draws at its own height
/// plus its shift whatever sits beside it, up to the row's; a spark_bar and the other content-sized cards are the row's height plus their shift.
fn grown_row(items: &[Drawn], available: f64) -> f64 {
    let unshifted = cols_demand(items, available, unshifted_content);
    let pinned = unshifted.specified > 0.0 && unshifted.specified >= unshifted.auto;
    let row = if pinned { unshifted.specified } else { unshifted.auto };
    let cell = if pinned { unshifted.drawn.min(row) } else { row };
    items
        .iter()
        .map(|d| {
            let own = unshifted_content(d);
            growth(d.item, d.slot) + if holds_only_tables(d.item) { row.min(own) } else if holds_only_content_sized(d.item) { row } else { cell }
        })
        .fold(0.0, f64::max)
}

/// A cell's content before its title shift: a cell that grows by one (`growth`) holds it already, wherever it sits, on its own slot or its wrapped target's.
fn unshifted_content(d: &Drawn) -> f64 {
    d.slot.content - held_shift(d.item, d.slot).max(growth(d.item, d.slot))
}

/// The shift a cell's content holds that the row's height does not take in: a board's own shift is
/// inside the board (its band is that much taller, its layout that much shorter in a given cell),
/// so the cell asks for its whole content and the row is never grown for it.
fn held_shift(item: &Item, slot: &Slot) -> f64 {
    match (&item.content, &slot.board) {
        (Content::Board(inner), _) if inner.title != Title::Wraps => 0.0,
        (Content::Chart(_), _) => grown_by_shift(item, slot),
        _ => slot.shift.body_dy,
    }
}

/// How much a chart's cell grows by its title band's shift: its body's `body_dy`, less the `title_dy` a plot takes inside its own
/// height, where the plot's title is drawn lower and its body shorter in the same cell; a plot of facet panels grows its cell by
/// nothing, its panels giving up the whole shift.
fn grown_by_shift(item: &Item, slot: &Slot) -> f64 {
    match &item.content {
        Content::Chart(chart) if chart.pinned => 0.0,
        Content::Chart(chart) if chart.absorbs => slot.shift.body_dy - slot.shift.title_dy,
        _ => slot.shift.body_dy,
    }
}

/// How much taller a cell is drawn for its title shift: a table's or a spark_bar's own and,
/// for an untitled wrapper, its target's. A nested board's own shift comes out of its own cell. Zero when nothing in it grows.
fn growth(item: &Item, slot: &Slot) -> f64 {
    match (&item.content, &slot.board) {
        (Content::Chart(chart), _) if chart.grows => slot.shift.body_dy,
        (Content::Chart(_), _) => 0.0,
        (Content::Board(inner), Some(planned)) if inner.title == Title::Wraps => inner
            .items
            .iter()
            .zip(&planned.items)
            .filter_map(|(item, slot)| Some(growth(item, slot.as_ref()?)))
            .fold(0.0, f64::max),
        (Content::Board(_), _) => 0.0,
    }
}

/// Whether every chart in the item, at any depth and drawn or not, draws to its
/// content, and there is at least one.
fn holds_only_content_sized(item: &Item) -> bool {
    fn collect(item: &Item, sized: &mut Vec<bool>) {
        match &item.content {
            Content::Chart(chart) => sized.push(chart.content_sized),
            Content::Board(inner) => inner.items.iter().for_each(|item| collect(item, sized)),
        }
    }
    let mut sized = Vec::new();
    collect(item, &mut sized);
    !sized.is_empty() && sized.iter().all(|&s| s)
}

/// Whether every chart in the item, at any depth, is a table, and there is at least one: the one card drawn at its own
/// height in a `cols` row, where a spark_bar and the other content-sized cards are sized to the row.
fn holds_only_tables(item: &Item) -> bool {
    fn collect(item: &Item, tables: &mut Vec<bool>) {
        match &item.content {
            Content::Chart(chart) => tables.push(chart.table),
            Content::Board(inner) => inner.items.iter().for_each(|item| collect(item, tables)),
        }
    }
    let mut tables = Vec::new();
    collect(item, &mut tables);
    !tables.is_empty() && tables.iter().all(|&t| t)
}

/// The static height of the tallest KPI in an item that holds KPIs alone (`style.charts.kpi.default_height`).
fn kpi_estimate(item: &Item) -> Option<f64> {
    fn tallest(item: &Item) -> Option<f64> {
        match &item.content {
            Content::Chart(chart) => chart.estimate,
            Content::Board(inner) => inner.items.iter().try_fold(0.0_f64, |tallest_so_far, item| Some(tallest_so_far.max(tallest(item)?))),
        }
    }
    if holds_only_kpis(item) { tallest(item) } else { None }
}

/// Whether every chart in the item, at any depth, is a KPI, and there is at least one.
fn holds_only_kpis(item: &Item) -> bool {
    fn collect(item: &Item, kpis: &mut Vec<bool>) {
        match &item.content {
            Content::Chart(chart) => kpis.push(chart.kpi),
            Content::Board(inner) => inner.items.iter().for_each(|item| collect(item, kpis)),
        }
    }
    let mut kpis = Vec::new();
    collect(item, &mut kpis);
    !kpis.is_empty() && kpis.iter().all(|&k| k)
}

/// Each occupied grid row's height, and the rows an authored height pins. An
/// item costs each row it spans an equal share of its height; a row costs its
/// costliest item.
fn grid_rows(items: &[Drawn], available: f64, cost: impl Fn(&Slot) -> f64) -> (BTreeMap<usize, f64>, BTreeSet<usize>) {
    let mut rows = BTreeMap::new();
    let mut pinned = BTreeSet::new();
    for d in items {
        let cell = d.cell.expect("a grid places every drawn item");
        let height = match authored(d.item, available) {
            Some(px) => {
                pinned.extend(cell.row..cell.row + cell.row_span);
                px
            }
            None => cost(d.slot),
        };
        for row in cell.row..cell.row + cell.row_span {
            let share = height / cell.row_span as f64;
            let current: &mut f64 = rows.entry(row).or_insert(0.0);
            *current = current.max(share);
        }
    }
    (rows, pinned)
}

/// Every drawn item's cell, by the placement law widths share (`grid_cells`).
fn place_grid(columns: usize, board: &Node, slots: &[Option<Slot>]) -> Vec<Option<Cell>> {
    let drawn: Vec<&Item> = board.items.iter().zip(slots).filter(|(_, slot)| slot.is_some()).map(|(item, _)| item).collect();
    let mut cells = grid_cells(columns, &drawn).into_iter();
    slots.iter().map(|slot| slot.as_ref().and_then(|_| cells.next())).collect()
}

/// Whether an item can use more height than it needs: a nested board when
/// anything in it can, a chart by its kind, and anything that is `alone` in its
/// layout, a pie excepted.
fn takes_spare(item: &Item, alone: bool) -> bool {
    match &item.content {
        Content::Board(inner) => {
            if inner.details.is_some_and(|d| d.collapsed) {
                return false;
            }
            let drawn: Vec<&Item> = inner.items.iter().filter(|item| item.drawn).collect();
            alone || drawn.iter().any(|sub| takes_spare(sub, drawn.len() == 1))
        }
        Content::Chart(chart) => match chart.spare {
            Spare::Never => false,
            Spare::Always => true,
            Spare::WhenAlone => alone,
        },
    }
}

/// Every drawn item's box when the root `board`, measured, is `height` tall, and
/// the warnings its charts' floors raise against the slots they got. A chart
/// under an authored `height:`, its own or an ancestor's, whose category floor
/// is taller than its slot warns.
///
/// The root lays its items out in its whole height, its title band included
/// (`calculate_data_aware_layout` hands `calculate_layout_items` the container
/// height): its rows never scale to the band's rounding, and a percentage
/// height is of that whole height. A nested board's area is the layout height it
/// measured, plus whatever its cell gives beyond the board's own height (`place`).
pub fn boxes(board: &Node, measured: &Measured, height: f64, card_gap: f64) -> Boxes {
    let mut diagnostics = Vec::new();
    let items = place(
        board,
        measured,
        (height - board.chrome_height).max(0.0),
        card_gap,
        false,
        false,
        &mut diagnostics,
    );
    Boxes { items, diagnostics }
}

/// The boxes of `board`'s items in a layout area `room` tall.
fn place(
    board: &Node,
    measured: &Measured,
    room: f64,
    card_gap: f64,
    authored_above: bool,
    grown_above: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Option<Boxed>> {
    let gap = board.gap + card_gap;
    let items = drawn(board, measured);
    if items.is_empty() {
        return vec![None; board.items.len()];
    }
    let mut row_height = 0.0;
    let mut sized_dys = vec![0.0; items.len()];
    let rects = match board.kind {
        Kind::Rows => {
            let (rects, dys) = rows_boxes(board, &items, room, gap);
            sized_dys = dys;
            rects
        }
        Kind::Cols => {
            let (rects, row) = cols_boxes(board, &items, room, gap, authored_above);
            row_height = row;
            rects
        }
        Kind::Grid { columns } => grid_boxes(board, measured, &items, columns, room, gap),
        Kind::Tabs {
            pane_offset,
            pane_top,
            ..
        } => {
            let available = room - pane_top;
            // A pane is a one-item row of the pane box: an authored height is its ceiling.
            let height = match rows_specified(&items[..1], available)[0] {
                Some(authored) => authored,
                None if board.fill_height => available,
                None => items[0].slot.content.min(available),
            };
            items
                .iter()
                .map(|d| Rect::new(pane_offset, pane_top, d.slot.width, height))
                .collect()
        }
    };
    // The title shifts the row's cells share: its cells' natural heights are what `fix_slot_heights` compares.
    let row_shift = items.iter().map(|d| d.slot.shift.body_dy).fold(0.0, f64::max);
    let kpi_row = items.iter().all(|d| d.item.height.is_none() && holds_only_kpis(d.item));
    let mut boxed: Vec<Option<Boxed>> = vec![None; board.items.len()];
    for ((d, rect), sized_dy) in items.iter().zip(rects).zip(sized_dys) {
        let authored_here = authored_above || d.item.height.is_some();
        let nested = match (&d.item.content, &d.slot.board) {
            (Content::Board(inner), Some(inner_measured)) => {
                // The room its layout measured, grown or cut by what the parent gave beyond its own
                // height: zero, and exact, for a board drawn at the height it measured.
                let inner_room = (inner_measured.layout + (rect.height - d.slot.content)).max(0.0);
                Some(place(
                    inner,
                    inner_measured,
                    inner_room,
                    card_gap,
                    authored_here,
                    grown_above || rect.height - d.slot.content > 0.5,
                    diagnostics,
                ))
            }
            (Content::Chart(chart), _) => {
                if let Some((field, cap)) = chart.floor.and_then(|f| f.own_cap.filter(|&(_, cap)| f.categories > 0 && f.min_height > cap)) {
                    diagnostics.push(diag::warn_chart_height_below_category_floor(chart.id.as_str(), chart.floor.map_or(0, |f| f.categories), chart.floor.map_or(0.0, |f| f.min_height), field, cap));
                }
                if let Some(floor) = chart.floor.filter(|floor| {
                    authored_here
                        && rect.height > 0.0
                        && floor.categories > 0
                        && floor.min_height > rect.height
                }) {
                    diagnostics.push(diag::warn_layout_min_exceeds_height(
                        chart.id.as_str(),
                        floor.categories,
                        floor.min_height,
                        rect.height,
                    ));
                }
                None
            }
            _ => None,
        };
        // A KPI under an authored height is boxed at its family's static height, though its card draws at its own.
        let box_height = match &d.item.content {
            Content::Chart(chart) if chart.kpi && authored_above && board.kind == Kind::Rows => rect.height.min(chart.estimate.expect("a KPI's slot carries its static height")),
            _ => rect.height,
        };
        boxed[d.at] = Some(Boxed {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: box_height,
            shift: d.slot.shift,
            // A row of KPIs alone, none with an authored height, grows their containers and leaves each card at its own height;
            // beside anything else the row aligns and a card fills the cell.
            stretch: match (&d.item.content, board.kind) {
                (Content::Chart(chart), Kind::Cols) if chart.content_sized && !kpi_row => 0.0,
                (Content::Chart(_), Kind::Cols) => (row_height - row_shift - (d.slot.content - grown_by_shift(d.item, d.slot))).max(0.0),
                _ => 0.0,
            },
            grown: grown_above,
            sized_dy,
            board: nested,
        });
    }
    boxed
}

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// The title shift an item holds, which its content carries: its own, or for an untitled wrapper the largest of its
/// items' (`growth` reads the same tree).
fn shift_inside(item: &Item, slot: &Slot) -> f64 {
    match (&item.content, &slot.board) {
        (Content::Board(inner), Some(planned)) if inner.title == Title::Wraps => inner
            .items
            .iter()
            .zip(&planned.items)
            .filter_map(|(item, slot)| Some(shift_inside(item, slot.as_ref()?)))
            .fold(0.0, f64::max),
        _ => held_shift(item, slot),
    }
}

/// What a stacked item takes of the stack's height: its content without the title shift its band gave it, plus what
/// it is drawn taller for that shift.
fn drawn_cost(d: &Drawn) -> f64 {
    d.slot.content - shift_inside(d.item, d.slot) + growth(d.item, d.slot)
}

/// Rows stack. A pinned item keeps its ceiling height; the auto items share
/// what is left, scaling down in proportion when it is short, and, when the
/// board fills its box, sharing what is spare among those that can use it in
/// proportion to their content.
fn rows_boxes(board: &Node, items: &[Drawn], room: f64, gap: f64) -> (Vec<Rect>, Vec<f64>) {
    let n = items.len();
    let room = room - gap * (n - 1) as f64;
    let specified = rows_specified(items, room);
    // The room is divided by sizing's heights, where a row of KPIs counts its cards' static height though it draws at what its
    // cards need: what it draws past that overflows the stack.
    let pinned: f64 = items.iter().zip(&specified).filter_map(|(d, s)| s.map(|height| kpi_estimate(d.item).map_or(height, |estimate| height.min(estimate)))).sum();
    let remaining = (room - pinned).max(0.0);
    let auto_total: f64 = items
        .iter()
        .zip(&specified)
        .filter(|(_, s)| s.is_none())
        .map(|(d, _)| d.slot.content)
        .sum();
    let autos: Vec<usize> = (0..n).filter(|&i| specified[i].is_none()).collect();
    let mut heights: Vec<f64> = items
        .iter()
        .zip(&specified)
        .map(|(d, s)| s.unwrap_or(d.slot.content))
        .collect();
    if auto_total > 0.0 && remaining < auto_total {
        for &i in &autos {
            heights[i] = items[i].slot.content * remaining / auto_total;
        }
    }
    // A stack that fills its cell divides what is left among the items that take spare by what each takes without its row's
    // title shift: a plot absorbs that shift, so identical charts beside a titled card share the cell evenly. The rest keep
    // their content.
    let takes: Vec<bool> = (0..n).map(|i| specified[i].is_none() && takes_spare(items[i].item, n == 1)).collect();
    let cost: Vec<f64> = items.iter().map(drawn_cost).collect();
    let growing_total: f64 = (0..n).filter(|&i| takes[i]).map(|i| cost[i]).sum();
    let fixed: f64 = autos.iter().filter(|&&i| !takes[i]).map(|&i| items[i].slot.content).sum();
    let spare = remaining - fixed - growing_total;
    if board.fill_height && spare > 0.0 && growing_total > 0.0 {
        for i in (0..n).filter(|&i| takes[i]) {
            heights[i] = cost[i] + spare * cost[i] / growing_total;
        }
    }
    let mut y = 0.0;
    let mut sized_dy = 0.0;
    let mut dys = Vec::with_capacity(n);
    let rects = items
        .iter()
        .zip(&specified)
        .zip(heights)
        .map(|((d, s), height)| {
            let rect = Rect::new(0.0, y, d.slot.width, height);
            y += height + gap;
            dys.push(sized_dy);
            if let (Some(drawn), Some(estimate)) = (s, kpi_estimate(d.item)) {
                sized_dy -= (drawn - drawn.min(estimate)).max(0.0);
            }
            rect
        })
        .collect();
    (rects, dys)
}

/// Cols share one row height: the tallest authored height wins and overflows
/// the room; otherwise the tallest content, capped at the room, or all of it
/// when the board fills.
fn cols_boxes(board: &Node, items: &[Drawn], room: f64, gap: f64, authored_above: bool) -> (Vec<Rect>, f64) {
    let demand = cols_demand(items, room, |d| d.slot.content);
    let grown = grown_row(items, room);
    // The row law keeps a zero row when nothing asks for height, but a nested
    // board paints at least its slot (`render_nested_board`'s `available_height`), so cells that ask
    // for nothing (a board of blank text) are given the room a filling row has.
    let (row, cell) = if demand.specified > 0.0 && demand.specified >= demand.auto {
        (demand.specified.max(grown), demand.drawn.min(demand.specified))
    } else if board.fill_height {
        (room, room)
    } else {
        let row = demand.auto.max(grown).min(room);
        (row, row)
    };
    let mut x = 0.0;
    let rects = items
        .iter()
        .map(|d| {
            // Under an authored height a nested board of KPIs is left alone at its cards' own height.
            let height = if authored_above && matches!(d.item.content, Content::Board(_)) && holds_only_kpis(d.item) {
                d.slot.content.min(row)
            } else if holds_only_content_sized(d.item) {
                row
            } else {
                cell
            };
            let rect = Rect::new(x, 0.0, d.slot.width, height);
            x += d.slot.width + gap;
            rect
        })
        .collect();
    (rects, row)
}

/// Grid rows cost their tallest item; over the room, only rows no authored
/// height pins scale down; spare goes to the rows that can use it.
fn grid_boxes(
    board: &Node,
    measured: &Measured,
    items: &[Drawn],
    columns: usize,
    room: f64,
    gap: f64,
) -> Vec<Rect> {
    let (mut rows, pinned) = grid_rows(items, room, |slot| slot.content);
    let gaps = gap * (rows.len() - 1) as f64;
    let total: f64 = rows.values().sum();
    if total + gaps > room {
        let pinned_total: f64 = pinned.iter().filter_map(|r| rows.get(r)).sum();
        let auto_total = total - pinned_total;
        let budget = (room - gaps - pinned_total).max(0.0);
        if auto_total > 0.0 {
            let autos: Vec<usize> = rows.keys().copied().filter(|r| !pinned.contains(r)).collect();
            for row in autos {
                let height = rows[&row];
                rows.insert(row, height * budget / auto_total);
            }
        }
    }
    let spare = room - gaps - rows.values().sum::<f64>();
    if board.fill_height && spare > 0.0 {
        let growing: BTreeSet<usize> = items
            .iter()
            .filter(|d| takes_spare(d.item, items.len() == 1))
            .flat_map(|d| {
                let cell = d.cell.expect("a grid places every drawn item");
                cell.row..cell.row + cell.row_span
            })
            .filter(|row| !pinned.contains(row))
            .collect();
        let growing_total: f64 = growing.iter().map(|r| rows[r]).sum();
        if growing_total > 0.0 {
            for row in growing {
                let height = rows[&row];
                rows.insert(row, height + spare * height / growing_total);
            }
        }
    }
    let mut tops = BTreeMap::new();
    let mut y = 0.0;
    for (row, height) in &rows {
        tops.insert(*row, y);
        y += height + gap;
    }
    let track = (measured.width - gap * (columns - 1) as f64) / columns as f64;
    items
        .iter()
        .map(|d| {
            let cell = d.cell.expect("a grid places every drawn item");
            let spanned: f64 = (cell.row..cell.row + cell.row_span).map(|r| rows[&r]).sum();
            Rect::new(
                cell.col as f64 * (track + gap),
                tops[&cell.row],
                d.slot.width,
                spanned + gap * (cell.row_span - 1) as f64,
            )
        })
        .collect()
}
