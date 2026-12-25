//! The layout tree from board-model's board: each body's layout, items, cells,
//! drawn flags, gaps and chrome, read from the board, bind's drawn set and each
//! body's style, then the board's widths, heights and boxes over it (spec § 6.5
//! steps 1, 2, 5 and 6).
//!
//! Style is read once per body, through [`board_geometry`], from the body's
//! effective style patch (theme, `extends:` and its own `style:` as the spine
//! folds them) until the spine hands layout each body's total style, when that
//! function alone changes: a leaf the patch leaves unset is an error naming its
//! path, never a default. What text measures to (a body's own width, band and
//! title) and what each chart needs come from [`Facts`]. [`Facts::root_band`] is the root's title band
//! at the width the hug decided.

use bind::bound::DrawnSet;
use board_model::board::layout::{GridItem, Layout, LayoutItem, NestedBoard, Placement};
use indexmap::IndexMap;
use board_model::board::value::Length;
use board_model::board::{items, Board, BoardBody};
use board_model::ids::{BoardId, ChartId, ItemId};
use board_model::primitives::SpacingValuesPatch;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use model_core::{Leaf, Tri};

use crate::board::align::{align_plots, Reading};
use crate::geom::Rect;
use crate::board::band::TitleShift;
use crate::family::Align;
use crate::board::height::{boxes, measure, Boxed, NaturalPlan};
use crate::board::prose::Source;
use crate::board::prose_plan::{plan_board_prose, ProsePlans};
use crate::board::tree::{Chart, Content, Details, Dim, Item, Kind, Node, Place, Title};
use crate::board::width::{container_width, intrinsic, item_widths, Frame, IntrinsicWidth, Placed as PlacedWidth};
use std::collections::BTreeMap;

/// A body's effective style patch: the theme, its `extends:` and its own `style:`.
pub type StylePatch = <Style as Leaf>::Patch;

/// What a body's text measures to: its title and prose, and at the root the footer row (`Node::own`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Own {
    pub width: IntrinsicWidth,
}

/// What a nested board's own title, prose and variables take above its layout at the content width
/// its box gives it: their height with the gap below them, and what the board contributes to the
/// title band of its `cols` row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NestedBand {
    pub band: f64,
    pub title: Title,
}

impl NestedBand {
    /// A board with no title, prose or variables of its own.
    pub const NONE: Self = Self { band: 0.0, title: Title::None };
}

/// The measured and data-derived facts the tree holds but the board does not: board layout's only questions to the host
/// about a chart. A new cross-chart decision adds a method here, never a composer pass.
pub trait Facts {
    /// The effective style patch `body` lays out with.
    fn style(&self, body: &BoardBody) -> Result<&StylePatch, Diagnostic>;
    /// `body`'s own text, measured. `root` is the board's own body.
    fn own(&mut self, at: &ItemId, body: &BoardBody, root: bool) -> Result<Own, Diagnostic>;
    /// The root's own title and text above its layout, as sizing reserves them: the height of the
    /// bands at the root's content width, 0 when it has none. Only the root's depends on a width
    /// the tree decides (the hug), so it is asked after the container width is known.
    fn root_band(&mut self, body: &BoardBody, content_width: f64) -> Result<f64, Diagnostic>;
    /// The own band of the nested board at `at` (a tab's pane has none) at its content width, known
    /// once the container's widths are placed. `prose` is where every board's text sits on its card grid.
    fn nested_band(&mut self, at: &ItemId, content_width: f64, has_items: bool, prose: &ProsePlans) -> Result<NestedBand, Diagnostic>;
    /// `text`, the words of the board or tab pane at `at`, with the style and fonts it is measured in.
    fn prose<'a>(&'a self, at: &ItemId, text: &'a str) -> Result<Source<'a>, Diagnostic>;
    /// What the tab pane at `at` measures to: its own `text`, when it has one.
    fn pane_own(&mut self, at: &ItemId, text: Option<&str>) -> Result<Own, Diagnostic>;
    /// The width facts of the chart `id` drawn at `at`.
    fn chart(&mut self, at: &ItemId, id: &ChartId) -> Result<Chart, Diagnostic>;
    /// A drawn chart's natural plan at a width, its title in the face of the `tier` width's tier.
    fn natural(&mut self, chart: &Chart, width: f64, tier: f64) -> Result<NaturalPlan, Diagnostic>;
    /// The effective style patch tab `tab` of the tabs board `body` lays out with.
    fn pane_style(&self, pane: &BoardId) -> Result<&StylePatch, Diagnostic>;
    /// `body`'s tabs layout: where its pane starts (below a top bar, or right of a left rail) and the
    /// height a rail needs.
    fn tabs_kind(&mut self, at: &ItemId, tabs: &IndexMap<String, NestedBoard>) -> Result<Kind, Diagnostic>;
    /// The height of the details summary bar of a section inside the board or pane at `container`, which reads the
    /// container's style (`details_chrome_height`).
    fn summary_height(&mut self, container: &ItemId) -> Result<f64, Diagnostic>;
    /// The box `placed` draws its plot at in its cell when unaligned, and how the plot reads; `None` for a chart that
    /// cannot take its neighbors' shared edges and keeps its own.
    fn alignable_plot(&mut self, placed: &Placed) -> Result<Option<(Rect, Reading)>, Diagnostic>;
    /// The wheel `placed` draws in its cell, aligned as `placed` is; `None` for a chart that draws no wheel.
    fn ring(&mut self, placed: &Placed) -> Result<Option<crate::family::Ring>, Diagnostic>;
}

/// The tree's item ids beside its items, nested as the tree nests.
#[derive(Debug, Clone, PartialEq)]
pub struct Ids {
    pub items: Vec<(ItemId, Held)>,
}

/// What an item of the tree holds, by its board-model id.
#[derive(Debug, Clone, PartialEq)]
pub enum Held {
    Chart(ChartId),
    Board(Ids),
}

/// How far an item's ink may run past each side edge: half the gap to the item on that side, `None` where nothing is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Room {
    pub left: Option<f64>,
    pub right: Option<f64>,
    /// Whether a lone area stands nearest on that side, which may want the same gap for its own values.
    pub lone_left: bool,
    pub lone_right: bool,
}

fn holds_lone_area(content: &Content) -> bool {
    match content {
        Content::Chart(facts) => facts.lone_area,
        Content::Board(node) => node.items.iter().any(|item| holds_lone_area(&item.content)),
    }
}

/// One drawn chart's box, in its board's layout area (`Boxed`).
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub item: ItemId,
    pub chart: ChartId,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Whether a board other than the root holds it.
    pub nested: bool,
    /// Where its `cols` row moves its title and body.
    pub shift: TitleShift,
    /// How much taller its `cols` row makes it than its natural height (`height::Boxed::stretch`).
    pub stretch: f64,
    /// Whether an ancestor's row made its board taller than the layout it measured (`height::Boxed::grown`).
    pub grown: bool,
    /// Whether a `cols` row holds it, which aligns it to its row.
    pub in_cols: bool,
    /// How far its ink may run past its left and right edges.
    pub room: Room,
    /// Whether a `grid` layout holds it (`tree::Chart::in_grid`).
    pub in_grid: bool,
    /// Where sizing's frame puts it above its drawn place (`height::Boxed::sized_dy`).
    pub sized_dy: f64,
    /// The plot edges its column or row shares with it ([`align_plots`]); none when it keeps its own.
    pub align: Align,
}

/// One board's drawn items in layout order, each in the box its layout gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidBoard {
    /// Where the board that owns this layout sits (a tab pane's position is its tab's).
    pub at: ItemId,
    pub kind: Kind,
    /// What separates one item's edge from the next: the board's gap and the card gap.
    pub pitch: f64,
    /// The board's own part of `pitch`; the card gap is the rest.
    pub gap: f64,
    /// `style.layout.align_plots`: whether this layout's plots share edges.
    pub align_plots: bool,
    pub items: Vec<LaidItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LaidItem {
    Chart(Placed),
    Board(PlacedBoard),
}

/// A nested board's box in its parent's layout area, and its own items inside its content area.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedBoard {
    pub item: ItemId,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Where its `cols` row moves its title and body.
    pub shift: TitleShift,
    /// Where sizing's frame puts it above its drawn place (`height::Boxed::sized_dy`), and every item inside it.
    pub sized_dy: f64,
    pub layout: LaidBoard,
}

/// The board laid out: its container width and height and every drawn item's box.
#[derive(Debug, Clone, PartialEq)]
pub struct Laid {
    pub width: f64,
    pub height: f64,
    pub root: LaidBoard,
    /// Where each board's text sits on its card grid: decided once, ahead of sizing and drawing.
    pub prose: ProsePlans,
    pub diagnostics: Vec<Diagnostic>,
}

impl Laid {
    /// Every drawn chart's box, in reading order, each in its own board's layout area.
    pub fn charts(&self) -> Vec<&Placed> {
        fn collect<'a>(board: &'a LaidBoard, out: &mut Vec<&'a Placed>) {
            for item in &board.items {
                match item {
                    LaidItem::Chart(chart) => out.push(chart),
                    LaidItem::Board(nested) => collect(&nested.layout, out),
                }
            }
        }
        let mut out = Vec::new();
        collect(&self.root, &mut out);
        out
    }
}

/// `opens_with_text`: whether the first drawn item of a `rows` board is a text block of its own (text,
/// no title, not a details section).
pub fn opens_with_text(body: &BoardBody, at: &ItemId, drawn: &DrawnSet) -> bool {
    opens_in(&body.layout, items(body, at), drawn)
}

/// `opens_with_text` of the pane `tab` of `body` at `at`, which sits down the tabs `path` from the body's own layout.
pub fn pane_opens_with_text(body: &BoardBody, at: &ItemId, path: &[usize], tab: &NestedBoard, drawn: &DrawnSet) -> bool {
    opens_in(&tab.body.layout, items(body, at).filter(|placement| placement.pane == path), drawn)
}

fn opens_in<'a>(layout: &Layout, mut placements: impl Iterator<Item = Placement<'a>>, drawn: &DrawnSet) -> bool {
    if !matches!(layout, Layout::Rows(_)) {
        return false;
    }
    let first = placements.find(|placement| !drawn.is_hidden(&placement.id));
    match first.map(|placement| placement.item) {
        Some(LayoutItem::Board(nested)) => crate::board::prose::board_text(&nested.body).is_some() && nested.body.title.is_none() && nested.body.details.is_none(),
        _ => false,
    }
}

/// Lays `board` out: its tree, the container width (its `width:` or the hug in
/// the page frame), every board's height, then every drawn chart's box.
pub fn lay_out(board: &Board, drawn: &DrawnSet, facts: &mut impl Facts) -> Result<Laid, Diagnostic> {
    let body = &board.body;
    let geometry = board_geometry(facts.style(body)?)?;
    let frame = Frame { max_width: geometry.max_width, margin: geometry.frame_margin };
    let card_gap = if body.card_gap { geometry.card_gap } else { 0.0 };
    let (mut root, ids) = node(body, &geometry, &ItemId::root(), true, (false, false), card_gap, None, drawn, facts)?;
    let max_content = (frame.max_width - 2.0 * frame.margin).max(0.0);
    let authored = board.width.map(|w| w.px());
    let width = container_width(authored, intrinsic(&root, true, max_content, card_gap), &frame);
    let available = (width - 2.0 * frame.margin).max(0.0);
    // `calculate_data_aware_layout`: a titled board's height also carries its title and the gaps below it.
    let band = facts.root_band(body, available)?;
    if band > 0.0 {
        root.band = band + root.hug_gap + card_gap;
    }
    let mut slots = BTreeMap::from([(ItemId::root(), available)]);
    content_widths(&root, &ids, &item_widths(&root, available, card_gap)?, &mut slots);
    let prose = plan_board_prose(body, &slots, available, card_gap, drawn, &*facts)?;
    fill_nested_bands(&mut root, &ids, available, card_gap, &prose, facts)?;
    let mut natural = |chart: &Chart, at: f64, tier: f64| facts.natural(chart, at, tier);
    let measured = measure(&root, available, card_gap, &mut natural)?;
    let laid = boxes(&root, &measured, measured.height, card_gap);
    let mut root = collect(&root, &ItemId::root(), &ids, &laid.items, card_gap, false, Room::default());
    align_plots(&mut root, facts)?;
    Ok(Laid { width, height: measured.height, root, prose, diagnostics: laid.diagnostics })
}

/// The content width each drawn nested board's box gives it, under no collapsed details section.
fn content_widths(board: &Node, ids: &Ids, placed: &[Option<PlacedWidth>], out: &mut BTreeMap<ItemId, f64>) {
    for ((item, (at, held)), placed) in board.items.iter().zip(&ids.items).zip(placed) {
        let (Content::Board(inner), Held::Board(inner_ids), Some(placed)) = (&item.content, held, placed) else { continue };
        if inner.details.is_some_and(|details| details.collapsed) {
            continue;
        }
        out.insert(at.clone(), placed.width - inner.chrome);
        if let Some(nested) = &placed.board {
            content_widths(inner, inner_ids, nested, out);
        }
    }
}

/// Gives every nested board its own band at the content width its box gets: the widths are placed
/// before any height, and a band moves none of them.
fn fill_nested_bands(board: &mut Node, ids: &Ids, available: f64, card_gap: f64, prose: &ProsePlans, facts: &mut impl Facts) -> Result<(), Diagnostic> {
    let placed = item_widths(board, available, card_gap)?;
    for ((item, (at, held)), placed) in board.items.iter_mut().zip(&ids.items).zip(placed) {
        let (Content::Board(inner), Held::Board(inner_ids), Some(placed)) = (&mut item.content, held, placed) else { continue };
        let width = placed.width - inner.chrome;
        let own = facts.nested_band(at, width, !inner.items.is_empty(), prose)?;
        inner.band = own.band;
        inner.title = own.title;
        fill_nested_bands(inner, inner_ids, width, card_gap, prose, facts)?;
    }
    Ok(())
}

/// The laid board of `node`, whose items are pitched by `gap + card_gap`. A tab pane is drawn with the board's card gap, as it is sized
/// (`render_tabs_layout` hands the active pane `card_gap`), and so is everything inside it.
/// `room` is half the gap beside the enclosing board, which an item with nothing beside it takes.
fn collect(node: &Node, at: &ItemId, ids: &Ids, boxes: &[Option<Boxed>], card_gap: f64, nested: bool, room: Room) -> LaidBoard {
    let mut items = Vec::new();
    for ((item, (id, held)), boxed) in node.items.iter().zip(&ids.items).zip(boxes) {
        let Some(boxed) = boxed else { continue };
        // Half the gap to the nearest item on each side of this one, else what the board itself has.
        let edge = boxed.x + boxed.width;
        let level = || boxes.iter().flatten().filter(|other| other.y < boxed.y + boxed.height && boxed.y < other.y + other.height);
        let right = level().filter(|other| other.x >= edge - 0.5).map(|other| (other.x - edge).max(0.0) / 2.0).reduce(f64::min);
        let left = level().filter(|other| other.x + other.width <= boxed.x + 0.5).map(|other| (boxed.x - other.x - other.width).max(0.0) / 2.0).reduce(f64::min);
        let lone_at = |half: Option<f64>, gap: fn(&Boxed, &Boxed) -> f64| half.map(|half| node.items.iter().zip(boxes).any(|(other, beside)| beside.as_ref().is_some_and(|other_box| other_box.y < boxed.y + boxed.height && boxed.y < other_box.y + other_box.height && (gap(boxed, other_box) - 2.0 * half).abs() < 0.5) && holds_lone_area(&other.content)));
        let lone_left = lone_at(left, |me, other| me.x - other.x - other.width).unwrap_or(room.lone_left);
        let lone_right = lone_at(right, |me, other| other.x - me.x - me.width).unwrap_or(room.lone_right);
        let room = Room { left: left.or(room.left), right: right.or(room.right), lone_left, lone_right };
        match (&item.content, held, &boxed.board) {
            (Content::Chart(facts), Held::Chart(chart), _) => items.push(LaidItem::Chart(Placed {
                item: id.clone(),
                chart: chart.clone(),
                x: boxed.x,
                y: boxed.y,
                width: boxed.width,
                height: boxed.height,
                nested,
                shift: boxed.shift,
                stretch: boxed.stretch,
                grown: boxed.grown,
                in_cols: facts.in_cols,
                in_grid: facts.in_grid,
                room,
                sized_dy: boxed.sized_dy,
                align: Align::default(),
            })),
            (Content::Board(inner_node), Held::Board(inner_ids), Some(inner_boxes)) => {
                items.push(LaidItem::Board(PlacedBoard {
                    item: id.clone(),
                    x: boxed.x,
                    y: boxed.y,
                    width: boxed.width,
                    height: boxed.height,
                    shift: boxed.shift,
                    sized_dy: boxed.sized_dy,
                    layout: collect(inner_node, id, inner_ids, inner_boxes, card_gap, true, room),
                }))
            }
            // A collapsed details board is placed with nothing inside it: only its bar is drawn.
            (Content::Board(inner_node), Held::Board(_), None) if inner_node.details.is_some_and(|d| d.collapsed) => {
                items.push(LaidItem::Board(PlacedBoard {
                    item: id.clone(),
                    x: boxed.x,
                    y: boxed.y,
                    width: boxed.width,
                    height: boxed.height,
                    shift: boxed.shift,
                    sized_dy: boxed.sized_dy,
                    layout: LaidBoard { at: id.clone(), kind: inner_node.kind, pitch: inner_node.gap + card_gap, gap: inner_node.gap, align_plots: inner_node.align_plots, items: Vec::new() },
                }))
            }
            _ => {}
        }
    }
    LaidBoard { at: at.clone(), kind: node.kind, pitch: node.gap + card_gap, gap: node.gap, align_plots: node.align_plots, items }
}

/// What a container reserves above a details section's content (`details_chrome_height`): the summary bar of the
/// container's style, and its item gap plus the card gap.
#[derive(Clone, Copy)]
struct Chrome {
    summary_height: f64,
    content_offset: f64,
}

/// The details chrome of `body` as a section of the container that places it: a collapsed one is only its bar.
fn details_of(body: &BoardBody, container: Option<Chrome>, closed: bool, drawn: &DrawnSet) -> Result<Option<Details>, Diagnostic> {
    if body.details.is_none() {
        return Ok(None);
    }
    let Chrome { summary_height, content_offset } = container.ok_or_else(|| diag::err_internal("a details section is placed by a container"))?;
    Ok(Some(Details { summary_height, content_offset, collapsed: !closed && drawn.details_open(&body.id) != Some(true) }))
}

/// `body` as a tree node: the root takes the page frame's minimum height and
/// keeps its chrome outside (the frame's margin is the container's); a nested
/// body adds its padding, border and margin and fills the box it is given.
fn node(
    body: &BoardBody,
    geometry: &BoardGeometry,
    at: &ItemId,
    root: bool,
    (closed, in_pane): (bool, bool),
    card_gap: f64,
    container: Option<Chrome>,
    drawn: &DrawnSet,
    facts: &mut impl Facts,
) -> Result<(Node, Ids), Diagnostic> {
    let details = details_of(body, container, closed, drawn)?;
    let (kind, layout_gap) = match &body.layout {
        Layout::Tabs(tabs) => (facts.tabs_kind(at, tabs)?, 0.0),
        layout => kind_of(layout, geometry),
    };
    // `get_board_gap`: card gap owns the spacing when it is on, and a tabs layout (matched above) has no gap of its own.
    let hug_gap = if body.card_gap { 0.0 } else { layout_gap };
    let own_gap = geometry.gap.unwrap_or(0.0);
    let (chrome, chrome_height, chrome_top) = if root { (0.0, 0.0, 0.0) } else { geometry.chrome() };
    let min_height = if root { geometry.min_height } else { 0.0 };
    let own = facts.own(at, body, root)?;
    let mut node_items = Vec::new();
    let mut ids = Vec::new();
    let items_gap = if root { hug_gap } else { own_gap };
    let sections = items(body, at).any(|p| matches!(p.item, LayoutItem::Board(nested) if nested.body.details.is_some()));
    let details_chrome = if sections { Some(Chrome { summary_height: facts.summary_height(at)?, content_offset: items_gap + card_gap }) } else { None };
    // A collapsed details board draws its summary bar alone.
    if details.is_none_or(|d| !d.collapsed) {
        match &body.layout {
            Layout::Tabs(tabs) => {
                (node_items, ids) = panes(&Owner { body, at, id: &body.id, path: &[] }, tabs, closed, (items_gap, card_gap), drawn, facts)?;
            }
            layout => {
                // A hidden item takes no space, and nothing of it is measured.
                for placement in items(body, at).filter(|p| !drawn.is_hidden(&p.id)) {
                    let (item, inner) = item(layout, &placement, (closed, in_pane), card_gap, details_chrome, drawn, facts)?;
                    node_items.push(item);
                    ids.push((placement.id, inner));
                }
            }
        }
    }
    let node = Node {
        kind,
        items: node_items,
        hug_gap,
        gap: if root { hug_gap } else { own_gap },
        own: own.width,
        chrome,
        chrome_height,
        chrome_top,
        title: Title::None,
        band: 0.0,
        min_height,
        fill_height: !root,
        details,
        align_plots: geometry.align_plots,
    };
    Ok((node, Ids { items: ids }))
}

fn kind_of(layout: &Layout, geometry: &BoardGeometry) -> (Kind, f64) {
    match layout {
        Layout::Rows(_) => (Kind::Rows, geometry.rows_gap),
        Layout::Cols(_) => (Kind::Cols, geometry.cols_gap),
        Layout::Grid(g) => (Kind::Grid { columns: g.columns as usize }, geometry.grid_gap),
        Layout::Tabs(_) => unreachable!("callers match a tabs layout first"),
    }
}

/// A tabs layout's owner: the body whose items it holds, where the body sits, the id the layout's open tab is
/// keyed by (the body's, or its tab pane's when the layout is written in a pane) and the tabs down from the body's own
/// layout to it.
struct Owner<'a> {
    body: &'a BoardBody,
    at: &'a ItemId,
    id: &'a BoardId,
    path: &'a [usize],
}

/// The panes of the tabs layout `tabs` of `owner`: one board per tab, the open one drawn. A tabs board in a closed tab has no
/// recorded open tab, and every one of its tabs counts for the hug.
fn panes(owner: &Owner, tabs: &IndexMap<String, NestedBoard>, closed: bool, (gap, card_gap): (f64, f64), drawn: &DrawnSet, facts: &mut impl Facts) -> Result<(Vec<Item>, Vec<(ItemId, Held)>), Diagnostic> {
    let own_at = if owner.path.is_empty() { owner.at.clone() } else { pane_at(owner.at, owner.path) };
    let sections = tabs.values().any(|tab| tab.body.details.is_some());
    let details_chrome = if sections { Some(Chrome { summary_height: facts.summary_height(&own_at)?, content_offset: gap + card_gap }) } else { None };
    let (mut node_items, mut ids) = (Vec::new(), Vec::new());
    for (index, tab) in tabs.values().enumerate() {
        let id = own_at.key("tabs").index(index);
        if drawn.is_hidden(&id) {
            continue;
        }
        let open = match closed {
            true => None,
            false => Some(drawn.active_tab(owner.id).ok_or_else(|| diag::err_internal(format!("no open tab for the tabs board {}", owner.id)))?),
        };
        let path = [owner.path, &[index]].concat();
        let (pane, inner) = pane(owner, &path, &owner.id.pane(index), tab, &id, open != Some(index), (details_chrome, card_gap), drawn, facts)?;
        node_items.push(Item { width: tab.width.map(dim), height: tab.height.map(dim), place: None, drawn: open == Some(index), drawn_without_data: true, content: Content::Board(pane) });
        ids.push((id, Held::Board(inner)));
    }
    Ok((node_items, ids))
}

/// Where the pane down the tabs `path` of the body at `at` sits.
pub fn pane_at(at: &ItemId, path: &[usize]) -> ItemId {
    path.iter().fold(at.clone(), |at, &tab| at.key("tabs").index(tab))
}

/// One tab's pane: a nested board of the tab's own layout, in the tab's scope (`pane_style`), holding
/// the items under it when it is the open tab. A tab with its own `details` is a section of the tabs board: its bar
/// alone while collapsed. A tab's `text` is its pane's own prose, over its layout; one that reads
/// data is filled with the open pane. Its notes ride on the pane's wrapper group, which the engine draws. A
/// pane whose layout is `tabs` holds that layout's panes.
fn pane(owner: &Owner, path: &[usize], pane_id: &BoardId, tab: &NestedBoard, at: &ItemId, closed: bool, (container, card_gap): (Option<Chrome>, f64), drawn: &DrawnSet, facts: &mut impl Facts) -> Result<(Node, Ids), Diagnostic> {
    let pane_body = &tab.body;
    let details = details_of(pane_body, container, closed, drawn)?;
    let text = crate::board::prose::board_text(pane_body);
    let geometry = board_geometry(facts.pane_style(pane_id)?)?;
    let (kind, layout_gap) = match &pane_body.layout {
        Layout::Tabs(tabs) => (facts.tabs_kind(at, tabs)?, 0.0),
        layout => kind_of(layout, &geometry),
    };
    let (chrome, chrome_height, chrome_top) = geometry.chrome();
    let (node_items, ids) = match &pane_body.layout {
        _ if details.is_some_and(|d| d.collapsed) => (Vec::new(), Vec::new()),
        Layout::Tabs(tabs) => panes(&Owner { id: pane_id, path, ..*owner }, tabs, closed, (geometry.gap.unwrap_or(0.0), card_gap), drawn, facts)?,
        layout => {
            let placements: Vec<Placement> = items(owner.body, owner.at).filter(|p| p.pane == path && !drawn.is_hidden(&p.id)).collect();
            let sections = placements.iter().any(|p| matches!(p.item, LayoutItem::Board(nested) if nested.body.details.is_some()));
            let details_chrome = if sections { Some(Chrome { summary_height: facts.summary_height(at)?, content_offset: geometry.gap.unwrap_or(0.0) + card_gap }) } else { None };
            let (mut node_items, mut ids) = (Vec::new(), Vec::new());
            for placement in placements {
                let (item, inner) = item(layout, &placement, (closed, true), card_gap, details_chrome, drawn, facts)?;
                node_items.push(item);
                ids.push((placement.id, inner));
            }
            (node_items, ids)
        }
    };
    let node = Node {
        kind,
        items: node_items,
        hug_gap: if owner.body.card_gap { 0.0 } else { layout_gap },
        gap: geometry.gap.unwrap_or(0.0),
        own: facts.pane_own(at, text)?.width,
        chrome,
        chrome_height,
        chrome_top,
        title: Title::None,
        band: 0.0,
        min_height: 0.0,
        fill_height: true,
        details,
        align_plots: geometry.align_plots,
    };
    Ok((node, Ids { items: ids }))
}

fn item(layout: &Layout, placement: &Placement, (closed, in_pane): (bool, bool), card_gap: f64, container: Option<Chrome>, drawn: &DrawnSet, facts: &mut impl Facts) -> Result<(Item, Held), Diagnostic> {
    let place = match (placement.cell, layout) {
        (Some(grid), Layout::Grid(_)) => Some(grid_place(grid)?),
        _ => None,
    };
    let (width, height, content, ids) = match placement.item {
        LayoutItem::Chart { id, .. } => {
            let chart = Chart { in_cols: matches!(layout, Layout::Cols(_)), in_grid: matches!(layout, Layout::Grid(_)), in_pane, ..facts.chart(&placement.id, id)? };
            (None, None, Content::Chart(chart), Held::Chart(id.clone()))
        }
        LayoutItem::Board(nested) => {
            let geometry = board_geometry(facts.style(&nested.body)?)?;
            let (node, ids) = node(&nested.body, &geometry, &placement.id, false, (closed, in_pane), card_gap, container, drawn, facts)?;
            (nested.width.map(dim), nested.height.map(dim), Content::Board(node), Held::Board(ids))
        }
    };
    let item = Item { width, height, place, drawn: true, drawn_without_data: true, content };
    Ok((item, ids))
}

/// A grid item's place: its row and column as written, spans falling back from
/// `col_span` to `width` to one (a 0 is unset). A span wider than the grid is kept: it starts at column 0 and
/// overhangs: the width math clamps it.
fn grid_place(grid: &GridItem) -> Result<Place, Diagnostic> {
    let index = |v: Option<i64>, name: &str| {
        v.map(|v| usize::try_from(v).map_err(|_| diag::err_internal(format!("grid {name} {v} is negative")))).transpose()
    };
    let place = Place {
        row: index(grid.row, "row")?,
        col: index(grid.col, "col")?,
        row_span: grid_span(grid.row_span, grid.height),
        col_span: grid_span(grid.col_span, grid.width),
    };
    Ok(place)
}

/// A grid item's span: `span` (`col_span`, `row_span`), else its alias (`width`, `height`), else one; a 0 is unset.
pub fn grid_span(span: Option<u32>, alias: Option<u32>) -> usize {
    span.filter(|s| *s > 0).or(alias.filter(|s| *s > 0)).unwrap_or(1) as usize
}

fn dim(length: Length) -> Dim {
    match length {
        Length::Px(px) => Dim::Px(px.get()),
        Length::Percent(percent) => Dim::Percent(percent),
    }
}

/// Spacing on each side of a box.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sides {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

/// Everything board layout reads from a body's style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoardGeometry {
    /// `style.frame`: the page frame, which only the root reads.
    pub max_width: f64,
    pub frame_margin: f64,
    pub min_height: f64,
    pub card_gap: f64,
    /// `style.layout.<type>.gap`.
    pub rows_gap: f64,
    pub cols_gap: f64,
    pub grid_gap: f64,
    /// `style.gap`, which pitches a nested body's items; `None` when unset.
    pub gap: Option<f64>,
    /// `style.padding` and `style.margin`, a side zero when unset, and `style.border.width`.
    pub padding: Sides,
    pub margin: Sides,
    pub border_width: f64,
    /// `style.layout.align_plots`.
    pub align_plots: bool,
}

impl BoardGeometry {
    /// A nested body's chrome across, down, and above its content:
    /// `effective_padding` (padding plus the border's width on each side) plus its margin.
    pub fn chrome(&self) -> (f64, f64, f64) {
        let (p, m, b) = (self.padding, self.margin, self.border_width);
        (
            p.left + p.right + 2.0 * b + m.left + m.right,
            p.top + p.bottom + 2.0 * b + m.top + m.bottom,
            m.top + p.top + b,
        )
    }
}

/// The one read of a body's style for board layout. A leaf the style leaves
/// unset is an error naming its path, never a default.
pub fn board_geometry(style: &StylePatch) -> Result<BoardGeometry, Diagnostic> {
    // `SpacingValues`: a side the block does not write is 0, as is an unwritten block.
    let sides = |spacing: &Tri<SpacingValuesPatch>| match spacing {
        Tri::Value(s) => Sides {
            top: s.top.unwrap_or(0.0),
            right: s.right.unwrap_or(0.0),
            bottom: s.bottom.unwrap_or(0.0),
            left: s.left.unwrap_or(0.0),
        },
        Tri::Unset | Tri::Null => Sides::default(),
    };
    Ok(BoardGeometry {
        max_width: leaf(style.frame.max_width, "style.frame.max_width")?,
        frame_margin: leaf(style.frame.margin, "style.frame.margin")?,
        min_height: leaf(style.frame.min_height, "style.frame.min_height")?,
        card_gap: leaf(style.frame.card_gap, "style.frame.card_gap")?,
        rows_gap: leaf(style.layout.rows.gap, "style.layout.rows.gap")?,
        cols_gap: leaf(style.layout.cols.gap, "style.layout.cols.gap")?,
        grid_gap: leaf(style.layout.grid.gap, "style.layout.grid.gap")?,
        gap: match style.gap {
            Tri::Value(gap) => Some(gap.px()),
            Tri::Unset | Tri::Null => None,
        },
        padding: sides(&style.padding),
        margin: sides(&style.margin),
        border_width: leaf(style.border.width, "style.border.width")?,
        align_plots: leaf(style.layout.align_plots, "style.layout.align_plots")?,
    })
}

/// A style leaf the body sets, or an error naming its path.
pub fn leaf<T>(slot: Option<T>, path: &str) -> Result<T, Diagnostic> {
    slot.ok_or_else(|| diag::err_internal(format!("{path} is unset in the board's style")))
}
