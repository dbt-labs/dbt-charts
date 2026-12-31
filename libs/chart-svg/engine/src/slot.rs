//! A drawn chart's slot: the board lays out around each chart as it is sized, with the
//! static estimate of its family. A chart that resolved takes its own padding in it, a failed one the board's.
//!
//! Slot heights by family:
//! - A failed chart is a card slotted at its family's static estimate.
//! - A KPI card is inset by the card and chart padding in the chart wrapper, and slotted at
//!   the same estimate on the chart's own padding.
//! - A callout card is inset by the card padding in the chart wrapper, slotted at its natural height
//!   in the width that padding leaves, and drawn at that height whatever its cell's.
//! - A plain table of text columns is inset like a KPI's, slotted at the height the table draws at
//!   in the width its padding leaves; its wrapper carries the chart canvas as `Slot.canvas`.
//! - A direct-mode pie or donut is slotted at `pie_content_height`, the chart's pie aspect ratio at
//!   the slot width clamped to the chart's own `min_height`/`max_height`, else the board's
//!   `charts.` ones, never the family's, plus the card and family padding. The wrapper's selection boxes sit around the
//!   chart's own `<svg>` and its canvas is `Pie.canvas`. A pie the size stage draws beside or under
//!   its table (hybrid, full table) is slotted at the height its wheel and table compose to
//!   (`pie_height`). A pie on an unsized board hugs its family's preferred width, grown to hold its plain
//!   title on one line unless its own `style:` pins the width.
//! - A geoshape base map is slotted at the geo family's aspect ratio at the slot width, clamped to
//!   the chart's own `min_height`/`max_height`, else the board's, plus the card and family padding
//!   (`geoshape_natural_height`), and takes spare height as a plot does. Its canvas is
//!   `Geoshape.canvas`. In a `cols` row it takes the row's title shift as a pie does; a geoshape placed
//!   twice is refused.
//!
//! A KPI's and a callout's family style (faces, card, slot width and padding) is read from
//! `ChartStyles` at the placement (`Slot.placed`), so a nested scope's `charts.kpi` or
//! `charts.callout` restyle draws in that scope.

use bind::context::Context;
use model_core::IsAuthored;
use std::cell::Cell;

/// The canvas a header measured for its height is given: the band's height does not depend on its fill, and
/// the drawn header (`compose`) errors on a canvas it cannot fill with.
const MEASURE_ONLY_CANVAS: &str = "#000000";
use std::collections::BTreeMap;

use bind::board::ChartStyles;
use bind::failed::FailedText;
use bind::bound::{self, Failure, Family, Frame, Sizing};
use layout::plot::cartesian::plot_height;
use board_model::board::layout::{Layout, LayoutItem, NestedBoard};
use indexmap::IndexMap;
use board_model::board::{items, Board, BoardBody};
use board_model::chart::{BarChart, Chart as ModelChart, ScatterChart};
use board_model::ids::{BoardId, ChartId, ItemId};
use board_model::style::board::ChartTitleStyle;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use serde_json::json;

use crate::texts::ReadsData;
use layout::board::cut_marker::{cut_marker as cut_marker_of, CutMarker};
use layout::board::{bands, chrome};
use layout::board::band::TitleShift;
use layout::families::failed::ChartTitle;
use layout::geom::{Insets, Rect, Size};
use layout::title::TitleMetrics;
use measure::shaped::FontBook;
use bind::run::RunResult;
use bind::variables::Controls;
use layout::board::align::Reading as PlotReading;
use layout::board::assemble::{board_geometry, leaf, Facts, NestedBand, Own, Placed, StylePatch};
use layout::board::height::NaturalPlan;
use layout::board::prose::{self, Reading, Source};
use layout::board::prose_plan::ProsePlans;
use layout::board::tree::{CategoryFloor, Chart, Spare, Title};
use layout::board::width::IntrinsicWidth;
use layout::families::callout::{CalloutCard, CalloutStyle};
use layout::families::geo::{geoshape::GeoshapeCard, point_map::PointMapCard};
use layout::families::pie::{PieBoxes, PieCard};
use layout::families::failed::{ErrorCard, ErrorTile};
use layout::families::kpi::{KpiCard, KpiFaces};
use layout::families::heatmap::HeatmapCard;
use layout::family::{Constraints, Family as CardFamily};
use layout::families::spark_bar::{self, SparkBarCard};
use layout::families::table::{self, Cell as TableCell, TableCard, TableFaces};

use crate::compose::{title_text, Header, HeaderFrame, HeaderProse, HeaderPath};
use crate::EngineFacts;

/// What the engine knows of one drawn chart before layout asks.
pub(crate) struct Slot<'a> {
    /// The board's zone, locales and week start the chart prints in.
    pub context: &'a Context,
    /// The board body that places it, whose style sizes and paints it.
    pub body: &'a BoardBody,
    pub chart: &'a ModelChart,
    /// The style of this placement: the chart's own `style:` folded over the scope it sits in,
    /// whose family slot is the chart's whole total family style.
    pub placed: &'a Style,
    /// The chart's own `style:` tier, whose `min_height` and `max_height` win over the board's; a failed plot
    /// takes its `aspect_ratio` here too.
    own: &'a StylePatch,
    /// What it bound to, which a callout's natural height wraps.
    drawn: &'a Result<Family, Failure>,
    /// What it bound to, whole: a plot's floor is asked of it (`PlotCard`).
    bound: &'a bound::Chart,
    /// The sizing and padding facts of a drawn plot.
    frame: Option<&'a Frame>,
    /// A drawn plot's or table's title and subtitle as bound (a template filled), which its title band is laid out from.
    pub title: Option<&'a str>,
    pub subtitle: Option<&'a str>,
    pub facts: Chart,
    /// Whether the run recorded this chart's error before the draw (a resolve failure), as opposed to one the draw raises.
    pub resolve_failed: bool,
    /// A KPI's [`row_labeled`]; false for any other chart, which reads none.
    pub row_labeled: bool,
    /// The slot height every width gets: the family's estimate, not its card.
    pub estimate: f64,
    /// The canvas a table paints on, which its wrapper records (`ChartIdentity.canvas`); a KPI,
    /// callout and failed chart carry none.
    pub canvas: Option<String>,
    /// Under the board's drop shadow, the canvas its chart cards stand on (`chart_defaults.ink_canvas`),
    /// which fills the shadow of a KPI, callout or failed chart's card.
    pub ink: Option<String>,
    /// The board ink and the canvas it draws on, when this card draws in the ink.
    pub ink_check: Option<(String, String)>,
    /// The nested board that declares the chart, which its authored path starts from; a chart of
    /// the root has none.
    pub authored_in: Option<ItemId>,
    /// A chart whose own `width:` or `style:` `preferred_width` the author wrote: a statement
    /// about this one chart, which the hug never grows.
    pub width_pinned: bool,
    /// The limit that cut the result this chart reads, whose marker the card draws.
    pub cut: Option<column_types::TruncationReason>,
    /// The card width whose tier picks the chart's title face, set when layout first asks the chart's height: the
    /// width of the chart's first placement under an equal style, whose resolve a later placement
    /// reuses.
    title_width: Cell<Option<f64>>,
}

/// A mark chart in a closed tab, whose hug width grows to hold its plain title on one line.
pub(crate) struct ClosedTitled<'a> {
    chart: &'a ModelChart,
    placed: &'a Style,
    body: &'a BoardBody,
    title: &'a str,
}

/// A tab's pane: the nested board built from the tab, which holds the tab's own `text`
/// over its layout in the tab's total style.
pub(crate) struct Pane<'a> {
    /// The body whose items the pane holds, where it sits, and the tabs down from the body's own layout to this pane.
    pub body: &'a BoardBody,
    pub body_at: ItemId,
    pub path: Vec<usize>,
    /// The id the pane's own tabs layout keys its open tab by, and the pane's style (`BoardId::pane`).
    pub id: BoardId,
    pub tab: &'a NestedBoard,
    pub total: &'a Style,
}

/// The title and text a board or pane draws above its layout, in its total style.
pub(crate) struct Words<'a> {
    pub title: Option<&'a str>,
    pub text: Option<&'a str>,
    pub total: &'a Style,
    /// Whether the text draws raw HTML blocks (`prose::trusts_raw_html` of the board that owns it).
    pub trusted_raw: bool,
}

pub(crate) struct Slots<'a> {
    /// The render's facet draws: the height pass and the placing pass reuse each other's.
    pub draws: layout::families::plot::DrawMemo,
    /// Each drawn chart's slot, by where it is placed: a chart placed twice has two.
    by_placement: BTreeMap<ItemId, Slot<'a>>,
    /// The root's body and each drawn nested board's, by where it sits.
    pub boards: BTreeMap<ItemId, &'a BoardBody>,
    /// The width facts of a chart in a closed tab, which nothing binds: a tabs board hugs the widest of
    /// all its tabs.
    closed: BTreeMap<ItemId, Chart>,
    /// The unpinned pies in closed tabs whose plain title the hug widens them to hold: their style, title and board.
    closed_titled: BTreeMap<ItemId, ClosedTitled<'a>>,
    /// Each board's semantic heading level: the root's authored
    /// integer `style.title.level`, else the count of titled boards from the root down to it, itself
    /// included.
    pub levels: BTreeMap<ItemId, u32>,
    /// What the run hides, opens and selects.
    pub drawn: &'a bound::DrawnSet,
    /// The resolved facts of the board's placements, tabs and details.
    pub styles: &'a ChartStyles,
    /// Each tab pane, by the pane's position: a pane has no body, its own text is its tab's.
    pub panes: BTreeMap<ItemId, Pane<'a>>,
    /// Whether the root authors its `width:`; an unauthored one hugs its title, text and controls.
    width_authored: bool,
    /// Each board whose authored title or text reads query data, which sizing reads from its template.
    reads_data: &'a BTreeMap<ItemId, ReadsData>,
    /// The controls of the root and of each drawn nested board with variables, by where it sits.
    pub controls: BTreeMap<ItemId, Controls>,
}

/// Whether a KPI the chart at `target` lines up with authors a non-empty label: the charts of its own `cols`
/// row or grid, itself included, or itself alone under `rows`. When none does, a stacked KPI
/// reserves no label line (`layout::families::kpi::plan`).
pub(crate) fn row_labeled(board: &Board, target: &ItemId) -> Result<bool, Diagnostic> {
    fn lined_up<'a>(body: &'a BoardBody, at: &ItemId, target: &ItemId) -> Option<Vec<&'a LayoutItem>> {
        let placements: Vec<_> = items(body, at).collect();
        if let Some(hit) = placements.iter().find(|p| &p.id == target && matches!(p.item, LayoutItem::Chart { .. })) {
            let mut layout = &body.layout;
            for &tab in &hit.pane {
                let Layout::Tabs(tabs) = layout else { return None };
                layout = &tabs.get_index(tab)?.1.body.layout;
            }
            return Some(match layout {
                Layout::Cols(_) | Layout::Grid(_) => placements.iter().filter(|p| p.pane == hit.pane).map(|p| p.item).collect(),
                Layout::Rows(_) | Layout::Tabs(_) => vec![hit.item],
            });
        }
        placements.iter().find_map(|p| match p.item {
            LayoutItem::Board(nested) => lined_up(&nested.body, &p.id, target),
            LayoutItem::Chart { .. } => None,
        })
    }
    let row = lined_up(&board.body, &ItemId::root(), target).ok_or_else(|| diag::err_internal(format!("no board places the chart at {target}")))?;
    Ok(row.into_iter().any(|item| match item {
        LayoutItem::Chart { id, .. } => matches!(board.body.charts.get(id.as_str()), Some(ModelChart::Kpi(kpi)) if kpi.label.as_ref().is_some_and(|label| !label.as_str().is_empty())),
        LayoutItem::Board(_) => false,
    }))
}

/// The total style a board scope draws with: normalize puts one on every body.
pub(crate) fn total_style(body: &BoardBody) -> Result<&Style, Diagnostic> {
    body.style.as_deref().ok_or_else(|| diag::err_internal("a normalized board carries its total style"))
}

pub(crate) fn plan<'a>(board: &'a Board, styles: &'a ChartStyles, bound: &'a bound::Board, reads_data: &'a BTreeMap<ItemId, ReadsData>, run: &RunResult, facts: &impl EngineFacts) -> Result<Slots<'a>, Diagnostic> {
    let mut slots = Slots { by_placement: BTreeMap::new(), boards: BTreeMap::from([(ItemId::root(), &board.body)]), levels: BTreeMap::new(), drawn: bound.drawn(), closed: BTreeMap::new(), closed_titled: BTreeMap::new(), panes: BTreeMap::new(), styles, width_authored: board.width.is_some(), reads_data, controls: BTreeMap::new(), draws: layout::families::plot::DrawMemo::default() };
    let root = bind::variables::controls(&styles.context, &bind::variables::drawn(&board.body, &board.body)?, run, total_style(&board.body)?, styles)?;
    if !root.list.is_empty() {
        slots.controls.insert(ItemId::root(), root);
    }
    Walk { board, styles, bound, run, facts }.walk(&board.body, &ItemId::root(), 0, false, &mut slots)?;
    Ok(slots)
}

/// What a tabs layout's panes are read from: the body whose items they hold and where it sits, the id its open tab is
/// keyed by, the tabs down to the layout from the body's own, and where the layout sits.
struct Owner<'a, 'o> {
    body: &'a BoardBody,
    body_at: &'o ItemId,
    id: &'o BoardId,
    path: &'o [usize],
    at: &'o ItemId,
}

/// `normalize_board`'s `this_level`: an integer `style.title.level` is the board's level, and
/// its descendants count on from it. It is read from the board's theme and own style
/// alone, so a level a nested board only inherits from an ancestor is counted, not re-authored
/// (a root `level: 2` over titled nested boards draws 18/14/14/14). A tab pane counts the same way.
fn counted_level(body: &BoardBody, at: &ItemId, parent_level: u32, styles: &ChartStyles) -> Result<u32, Diagnostic> {
    let own_level = *at == ItemId::root() || styles.authored.get(at.as_str()).is_some_and(|own| own.title.base.level.is_authored());
    let authored = layout::markdown_style::authored_title_level(total_style(body)?).filter(|_| own_level);
    Ok(authored.unwrap_or(parent_level + u32::from(title_text(body).is_some())))
}

/// Every tab pane of `layout`, and of the tabs layouts written in them, registered at the pane's position.
fn register_panes<'a>(layout: &'a board_model::board::Layout, owner: &Owner<'a, '_>, level: u32, out: &mut Slots<'a>) -> Result<(), Diagnostic> {
    let board_model::board::Layout::Tabs(tabs) = layout else { return Ok(()) };
    for (index, tab) in tabs.values().enumerate() {
        let total = total_style(&tab.body)?;
        let pane_at = owner.at.key("tabs").index(index);
        let (id, path) = (owner.id.pane(index), [owner.path, &[index]].concat());
        let level = counted_level(&tab.body, &pane_at, level, out.styles)?;
        out.levels.insert(pane_at.clone(), level);
        out.panes.insert(pane_at.clone(), Pane { body: owner.body, body_at: owner.body_at.clone(), path: path.clone(), id: id.clone(), tab, total });
        register_panes(&tab.body.layout, &Owner { id: &id, path: &path, at: &pane_at, ..*owner }, level, out)?;
    }
    Ok(())
}

/// What every level of the walk reads and none changes.
struct Walk<'a, 'r, F: EngineFacts> {
    board: &'a Board,
    styles: &'a ChartStyles,
    bound: &'a bound::Board,
    run: &'r RunResult,
    facts: &'r F,
}

impl<'a, F: EngineFacts> Walk<'a, '_, F> {
fn walk(&self, body: &'a BoardBody, at: &ItemId, parent_level: u32, closed: bool, out: &mut Slots<'a>) -> Result<(), Diagnostic> {
    let Self { board, styles, bound, run, facts } = *self;
    let context = &styles.context;
    let level = counted_level(body, at, parent_level, styles)?;
    out.levels.insert(at.clone(), level);
    // A collapsed details board draws its summary bar alone, and a tabs board its open tab. A closed
    // tab's boards record neither, and the hug counts every section and tab.
    if !closed && body.details.is_some() && bound.drawn().details_open(&body.id) != Some(true) {
        return Ok(());
    }
    register_panes(&body.layout, &Owner { body, body_at: at, id: &body.id, path: &[], at }, level, out)?;
    // An open tab pane draws its own variables band, as a nested board does.
    let open: Vec<(ItemId, &BoardBody, &Style)> = out
        .panes
        .iter()
        .filter(|(_, pane)| !closed && pane.body_at == *at && bound.drawn().in_open_tab(&body.id, &pane.path))
        .map(|(pane_at, pane)| (pane_at.clone(), &pane.tab.body, pane.total))
        .collect();
    for (pane_at, tab, total) in open {
        let drawn = bind::variables::drawn(tab, &board.body)?;
        let controls = bind::variables::controls(context, &drawn, run, total, styles)?;
        if !controls.list.is_empty() {
            out.controls.insert(pane_at, controls);
        }
    }
    for placement in items(body, at) {
        // A closed tab is walked for its width only: the board hugs the widest of all its tabs. The run
        // records nothing in it (`bind::board::hide` reads its `visible:` only on a hugged board).
        let closed = closed || !bound.drawn().in_open_tab(&body.id, &placement.pane);
        if bound.drawn().is_hidden(&placement.id) {
            continue;
        }
        match placement.item {
            LayoutItem::Board(nested) => {
                out.boards.insert(placement.id.clone(), &nested.body);
                // Closed panes feed width only, so a closed tab's nested board builds no controls.
                if !closed && !model_core::Empty::is_empty(&nested.body.variables) {
                    let drawn = bind::variables::drawn(&nested.body, &board.body)?;
                    let controls = bind::variables::controls(context, &drawn, run, total_style(&nested.body)?, styles)?;
                    if !controls.list.is_empty() {
                        out.controls.insert(placement.id.clone(), controls);
                    }
                }
                // A titled tab pane is a heading level deeper than its board, and so are the boards it holds.
                let held_level = if placement.pane.is_empty() { level } else { *out.levels.get(&layout::board::assemble::pane_at(at, &placement.pane)).ok_or_else(|| diag::err_internal("a tab pane is registered before its items are walked"))? };
                self.walk(&nested.body, &placement.id, held_level, closed, out)?
            }
            LayoutItem::Chart { id, .. } if closed => {
                let chart = board.body.charts.get(id.as_str()).ok_or_else(|| diag::err_internal(format!("chart {id} is not in the board")))?;
                let placed = styles.at(&placement.id)?;
                out.closed.insert(placement.id.clone(), closed_chart(chart, placed, &placement.id, id)?);
                let pinned = own_width_pinned(chart, styles.own_at(&placement.id)?, styles.own_width_pinned.contains(&placement.id));
                if let (Some(title), false) = (grown_title(chart), out.width_authored || pinned) {
                    out.closed_titled.insert(placement.id.clone(), ClosedTitled { chart, placed, body, title });
                }
            }
            LayoutItem::Chart { id, .. } => {
                let chart = board.body.charts.get(id.as_str()).ok_or_else(|| diag::err_internal(format!("chart {id} is not in the board")))?;
                let drawn = bound.charts().get(&placement.id).ok_or_else(|| diag::err_internal(format!("chart {id} at {} is not bound", placement.id)))?;
                let placed = styles.at(&placement.id)?;
                let own = styles.own_at(&placement.id)?;
                let mut slot = slot(SlotOf { context: &styles.context, body, chart, placed, own, at: &placement.id, id, bound: drawn }, facts.style(body)?, matches!(chart, ModelChart::Kpi(_)) && row_labeled(board, &placement.id)?)?;
                slot.authored_in = styles.chart_boards.get(id).cloned();
                slot.resolve_failed = run.chart_errors.contains_key(id);
                slot.cut = bind::cut_of(chart, run)?.map(|cut| cut.reason);
                // A shifted plot's re-render is skipped only where resolving it failed; one that
                // resolves and then fails to draw keeps the row's shift inside its card.
                slot.facts.absorbs &= !slot.resolve_failed;
                slot.width_pinned = own_width_pinned(chart, styles.own_at(&placement.id)?, styles.own_width_pinned.contains(&placement.id));
                if let (ModelChart::Table(_), Ok(Family::Table(_))) = (chart, &drawn.family) {
                    let placed = bind::board::placement(board, styles, &placement.id, chart)?;
                    slot.canvas = Some(placed.canvas(&placed.own.charts.table.background, placed.scope())?);
                }
                if let (ModelChart::SparkBar(_), Ok(Family::SparkBar(_))) = (chart, &drawn.family) {
                    let placed = bind::board::placement(board, styles, &placement.id, chart)?;
                    slot.canvas = Some(placed.canvas(&model_core::Tri::Unset, placed.scope())?);
                }
                let card = matches!(chart, ModelChart::Kpi(_) | ModelChart::Callout(_));
                let inked = drawn.family.is_err() || card;
                if inked && slot.placed.box_shadow.is_some() {
                    let placed = bind::board::placement(board, styles, &placement.id, chart)?;
                    slot.ink = Some(placed.canvas(&model_core::Tri::Unset, placed.scope())?);
                }
                if let (Ok(family), Some(ink)) = (&drawn.family, { let scope = styles.scope_at(&placement.id)?; bind::derived::scoped_ink(&scope.total, scope) }) {
                    let titled = |color: &str| drawn.title.as_deref().is_some_and(|title| !title.is_empty()) && color.eq_ignore_ascii_case(ink);
                    let (canvas, title_ink) = match (&drawn.frame, family) {
                        (Some(frame), _) => (Some(bind::families::cartesian::hex(frame.canvas)), titled(frame.title.font.color.as_str())),
                        (None, Family::Pie(pie)) => (Some(pie.canvas.clone()), titled(slot.placed.charts.title.font.color.as_str())),
                        (None, Family::Geoshape(geo)) => (Some(geo.canvas.clone()), titled(slot.placed.charts.title.font.color.as_str())),
                        (None, Family::PointMap(map)) => (Some(map.canvas.clone()), titled(slot.placed.charts.title.font.color.as_str())),
                        (None, Family::Custom(custom)) => (Some(custom.canvas.clone()), titled(slot.placed.charts.title.font.color.as_str())),
                        (None, Family::Table(_) | Family::SparkBar(_)) => (slot.canvas.clone(), titled(slot.placed.charts.title.font.color.as_str())),
                        (None, _) => {
                            let placed = bind::board::placement(board, styles, &placement.id, chart)?;
                            (Some(placed.canvas(&model_core::Tri::Unset, placed.scope())?), false)
                        }
                    };
                    if styles.chart_inks.contains_key(&placement.id) || (!card && title_ink) {
                        slot.ink_check = canvas.map(|canvas| (ink.to_string(), canvas));
                    }
                }
                out.by_placement.insert(placement.id.clone(), slot);
            }
        }
    }
    Ok(())
}
}

/// A chart's own `width:` (cartesian, funnel, pie, geo): its slot in `rows`, capped at the row
/// (`rows_item_width`), and the width a board with none hugs it to, pinned (`preferred_chart_width`).
fn authored_width(chart: &ModelChart) -> Option<f64> {
    match chart {
        ModelChart::Scatter(ScatterChart { cartesian, .. }) | ModelChart::Histogram(BarChart { cartesian, .. }) | ModelChart::Bar(BarChart { cartesian, .. }) | ModelChart::Funnel(BarChart { cartesian, .. }) => cartesian.width,
        ModelChart::Line(l) => l.cartesian.width,
        ModelChart::Area(a) => a.cartesian.width,
        ModelChart::Heatmap(h) => h.cartesian.width,
        ModelChart::Pie(c) | ModelChart::Donut(c) => c.radial.width,
        ModelChart::Geoshape(c) | ModelChart::Map(c) => c.map.width,
        ModelChart::PointMap(c) | ModelChart::BubbleMap(c) => c.map.width,
        _ => None,
    }
    .map(|w| w.get())
}

/// A chart in a closed tab, as the width hug sees it: its own `width:`, else the preferred width its
/// placement's style gives its family, with no data (`without_data`): a tabs layout measures every
/// item that way, a table and a pie included (`config_chart_width`).
fn closed_chart(chart: &ModelChart, placed: &Style, at: &ItemId, id: &ChartId) -> Result<Chart, Diagnostic> {
    let authored = authored_width(chart);
    let preferred = match authored {
        Some(width) => width,
        None => match chart {
            ModelChart::Kpi(_) => placed.charts.kpi.preferred_width,
            ModelChart::Callout(_) => placed.charts.callout.preferred_width,
            ModelChart::SparkBar(_) => placed.charts.spark_bar.preferred_width,
            ModelChart::Scatter(_) => placed.charts.scatter.cartesian.painted.base.preferred_width,
            ModelChart::Bar(_) | ModelChart::Funnel(_) => placed.charts.bar.cartesian.painted.base.preferred_width,
            ModelChart::Line(_) => placed.charts.line.cartesian.painted.base.preferred_width,
            ModelChart::Area(_) => placed.charts.area.cartesian.painted.base.preferred_width,
            ModelChart::Histogram(_) => placed.charts.histogram.cartesian.painted.base.preferred_width,
            ModelChart::Heatmap(_) => placed.charts.heatmap.cartesian.painted.base.preferred_width,
            ModelChart::Geoshape(_) | ModelChart::Map(_) => placed.charts.geoshape.geo.base.preferred_width,
            ModelChart::PointMap(_) | ModelChart::BubbleMap(_) => placed.charts.point_map.geo.base.preferred_width,
            ModelChart::Table(_) => placed.charts.table.preferred_width,
            ModelChart::Custom(_) => placed.charts.preferred_width,
            ModelChart::Pie(_) | ModelChart::Donut(_) => placed.charts.pie.base.preferred_width,
        },
    };
    let width = IntrinsicWidth { min: None, preferred: Some(preferred) };
    Ok(Chart { at: at.clone(), id: id.as_str().to_string(), width: authored, intrinsic: width, without_data: width, in_grid: false, content_sized: content_sized_type(chart), kpi: false, titled: false, estimate: None, absorbs: false, pinned: false, table: false, grows: false, spare: Spare::WhenAlone, floor: None, in_cols: false, in_pane: false, lone_area: false })
}

/// Whether a chart draws to the slot it is given (a plot, map or pie) and not to its content.
fn draws_to_slot(chart: &ModelChart) -> bool {
    !matches!(chart, ModelChart::Kpi(_) | ModelChart::Table(_) | ModelChart::SparkBar(_) | ModelChart::Callout(_) | ModelChart::Custom(_))
}

/// A chart's authored chart-root `height:` (cartesian, funnel, geo).
fn authored_height(chart: &ModelChart) -> Option<f64> {
    match chart {
        ModelChart::Scatter(ScatterChart { cartesian, .. }) | ModelChart::Histogram(BarChart { cartesian, .. }) | ModelChart::Bar(BarChart { cartesian, .. }) | ModelChart::Funnel(BarChart { cartesian, .. }) => cartesian.height,
        ModelChart::Line(l) => l.cartesian.height,
        ModelChart::Area(a) => a.cartesian.height,
        ModelChart::Heatmap(h) => h.cartesian.height,
        ModelChart::Geoshape(c) | ModelChart::Map(c) => c.map.height,
        ModelChart::PointMap(c) | ModelChart::BubbleMap(c) => c.map.height,
        _ => None,
    }
    .map(|h| h.get())
}

/// Whether a direct chart takes spare height, decided by the chart's type alone, so a chart that
/// failed takes the spare its family would: a pie never, a custom chart always, a plot or map
/// unless its chart-root `height` is authored, anything else only alone.
fn spare_of(chart: &ModelChart) -> Spare {
    match chart {
        ModelChart::Pie(_) | ModelChart::Donut(_) => Spare::Never,
        ModelChart::Custom(_) => Spare::Always,
        ModelChart::Scatter(_) | ModelChart::Histogram(_) | ModelChart::Bar(_) | ModelChart::Funnel(_) | ModelChart::Line(_) | ModelChart::Area(_) | ModelChart::Heatmap(_) | ModelChart::Geoshape(_) | ModelChart::Map(_) | ModelChart::PointMap(_) | ModelChart::BubbleMap(_) if authored_height(chart).is_none() => Spare::Always,
        _ => Spare::WhenAlone,
    }
}

/// `is_content_sized_chart` decides by the chart's type (`NON_ASPECT_RATIO_TYPES` and
/// `custom`), so a plot that failed to bind, or one in a closed tab, is no card that draws to its content.
fn content_sized_type(chart: &ModelChart) -> bool {
    matches!(chart, ModelChart::Table(_) | ModelChart::Kpi(_) | ModelChart::SparkBar(_) | ModelChart::Callout(_) | ModelChart::Custom(_))
}

struct SlotOf<'a, 'b> {
    context: &'a Context,
    body: &'a BoardBody,
    chart: &'a ModelChart,
    placed: &'a Style,
    own: &'a StylePatch,
    at: &'b ItemId,
    id: &'b ChartId,
    bound: &'a bound::Chart,
}

fn slot<'a>(of: SlotOf<'a, '_>, style: &StylePatch, row_labeled: bool) -> Result<Slot<'a>, Diagnostic> {
    let SlotOf { context, body, chart, placed, own, at, id, bound } = of;
    let drawn = &bound.family;
    let failed = drawn.is_err();
    let (preferred, content, table) = match chart {
        ModelChart::Kpi(_) => (Some(placed.charts.kpi.preferred_width), leaf(style.charts.kpi.default_height, "style.charts.kpi.default_height")?, false),
        ModelChart::Table(_) => (Some(placed.charts.table.preferred_width), leaf(style.charts.default_table_height, "style.charts.default_table_height")?, true),
        ModelChart::Callout(_) => (Some(placed.charts.callout.preferred_width), 0.0, false),
        ModelChart::Pie(_) | ModelChart::Donut(_) => (Some(placed.charts.pie.base.preferred_width), 0.0, false),
        ModelChart::SparkBar(_) if matches!(drawn, Ok(Family::SparkBar(_))) => {
            let content = match drawn {
                Ok(Family::SparkBar(spark)) => {
                    let width = placed.charts.spark_bar.preferred_width;
                    let heading = spark_bar::Heading::of(spark.title.as_deref(), spark.subtitle.as_deref(), placed, width)?;
                    spark_bar::natural_height(spark, &heading, &placed.charts.spark_bar, TitleShift::default())
                }
                _ => return Err(diag::err_internal("a drawn spark_bar chart binds to a spark_bar body")),
            };
            (Some(placed.charts.spark_bar.preferred_width), content, false)
        }
        ModelChart::Scatter(_) if matches!(drawn, Ok(Family::Cartesian(_))) => (Some(placed.charts.scatter.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Bar(_) | ModelChart::Funnel(_) if matches!(drawn, Ok(Family::Cartesian(_))) => (Some(placed.charts.bar.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Line(_) if matches!(drawn, Ok(Family::Cartesian(_))) => (Some(placed.charts.line.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Area(_) if matches!(drawn, Ok(Family::Cartesian(_))) => (Some(placed.charts.area.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Histogram(_) if matches!(drawn, Ok(Family::Cartesian(_))) => (Some(placed.charts.histogram.cartesian.painted.base.preferred_width), 0.0, false),
        // A heatmap over no rows binds the cartesian "No results" card.
        ModelChart::Heatmap(_) if matches!(drawn, Ok(Family::Heatmap(_) | Family::Cartesian(_))) => (Some(placed.charts.heatmap.cartesian.painted.base.preferred_width), 0.0, false),
        // A failed plot is the error card in a slot sized like any plot's, and the width hug counts it at its family's preferred
        // width as the measurer does (`config_chart_width` answers for every chart, a failed one
        // included). A template that fails to draw is the error card in the slot its aspect-ratio
        // box sized.
        ModelChart::Custom(_) if failed => (Some(placed.charts.preferred_width), 0.0, false),
        ModelChart::Scatter(_) if failed => (Some(placed.charts.scatter.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Line(_) if failed => (Some(placed.charts.line.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Area(_) if failed => (Some(placed.charts.area.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Bar(_) | ModelChart::Funnel(_) if failed => (Some(placed.charts.bar.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Histogram(_) if failed => (Some(placed.charts.histogram.cartesian.painted.base.preferred_width), 0.0, false),
        ModelChart::Heatmap(_) if failed => (Some(placed.charts.heatmap.cartesian.painted.base.preferred_width), 0.0, false),
        // A failed spark_bar is the error card in its family's width, which every spark_bar placement
        // hugs, and its estimated height, read off the board's style: the resolved chart that would
        // carry the chart's own is what failed.
        ModelChart::SparkBar(c) if failed => {
            let titled = c.shared.title.as_ref().is_some_and(|title| !title.as_str().is_empty());
            (Some(placed.charts.spark_bar.preferred_width), spark_bar::estimated_height(&total_style(body)?.charts.spark_bar, titled), false)
        }
        ModelChart::Geoshape(_) | ModelChart::Map(_) if failed => (Some(placed.charts.geoshape.geo.base.preferred_width), 0.0, false),
        ModelChart::PointMap(_) | ModelChart::BubbleMap(_) if failed => (Some(placed.charts.point_map.geo.base.preferred_width), 0.0, false),
        ModelChart::Geoshape(_) | ModelChart::Map(_) if matches!(drawn, Ok(Family::Geoshape(_))) => (Some(placed.charts.geoshape.geo.base.preferred_width), 0.0, false),
        ModelChart::PointMap(_) | ModelChart::BubbleMap(_) if matches!(drawn, Ok(Family::PointMap(_))) => (Some(placed.charts.point_map.geo.base.preferred_width), 0.0, false),
        // A custom chart has no family slot: it takes the board-wide `charts.preferred_width` (`preferred_chart_width`).
        ModelChart::Custom(_) if matches!(drawn, Ok(Family::Custom(_))) => (Some(placed.charts.preferred_width), 0.0, false),
        _ => (None, 0.0, false),
    };
    let authored = authored_width(chart);
    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
    let padding = match chart {
        ModelChart::Kpi(k) if !failed => (placed.charts.kpi.padding.top, placed.charts.kpi.padding.bottom),
        ModelChart::Table(_) if !failed => (placed.charts.table.padding.top, placed.charts.table.padding.bottom),
        ModelChart::SparkBar(_) if !failed => (placed.charts.spark_bar.padding.top, placed.charts.spark_bar.padding.bottom),
        ModelChart::Pie(_) | ModelChart::Donut(_) if !failed => (placed.charts.pie.base.padding.top, placed.charts.pie.base.padding.bottom),
        ModelChart::Geoshape(_) | ModelChart::Map(_) if matches!(drawn, Ok(Family::Geoshape(_))) => (placed.charts.geoshape.geo.base.padding.top, placed.charts.geoshape.geo.base.padding.bottom),
        ModelChart::PointMap(_) | ModelChart::BubbleMap(_) if matches!(drawn, Ok(Family::PointMap(_))) => (placed.charts.point_map.geo.base.padding.top, placed.charts.point_map.geo.base.padding.bottom),
        ModelChart::Scatter(_) | ModelChart::Line(_) | ModelChart::Area(_) | ModelChart::Histogram(_) | ModelChart::Bar(_) | ModelChart::Funnel(_) | ModelChart::Heatmap(_) if !failed => {
            let frame = bound.frame.as_ref().ok_or_else(|| diag::err_internal("a plot carries its frame"))?;
            (frame.padding.top, frame.padding.bottom)
        }
        _ => (leaf(style.charts.padding.top, "style.charts.padding.top")?, leaf(style.charts.padding.bottom, "style.charts.padding.bottom")?),
    };
    let width = IntrinsicWidth { min: None, preferred: authored.or(preferred) };
    let spare = spare_of(chart);
    // A plot or map draws to its slot; every other family draws to its content.
    let sized_by_frame = !draws_to_slot(chart);
    let content_sized = sized_by_frame && content_sized_type(chart);
    // A horizontal bar's categories floor its card, against a height an ancestor authored (`WARN-LAYOUT-MIN-EXCEEDS-HEIGHT`).
    // A facet in columns narrows its panels' categories only while each can afford its own axis, which its draw decides from
    // the card's width and fonts, so its floor is not known here.
    let floor = match &bound.family {
        Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) if !failed && !matches!(plot.panels(), bound::Panels::Grid(grid) if grid.cols().is_some()) => {
            layout::plot::bars::horizontal_categories(plot)?.map(|(categories, min_height)| {
                let sizing = bound.frame.as_ref().map(|frame| frame.sizing);
                let own_cap = sizing.and_then(|s| s.height).map(|h| ("height", h)).or(sizing.and_then(|s| s.own_max_height).map(|h| ("style.max_height", h)));
                let single = matches!(plot.panels(), bound::Panels::Single);
                CategoryFloor { categories, min_height, own_cap: own_cap.filter(|_| single) }
            })
        }
        _ => None,
    };
    let faceted = matches!(&bound.family, Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) if !matches!(plot.panels(), bound::Panels::Single));
    let estimate = content + 2.0 * card_padding + padding.0 + padding.1;
    let lone_area = !faceted && matches!(&bound.family, Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) if matches!(&plot.layers()[0].mark, bound::Mark::Areas(area) if area.flank_dot.is_some()));
    Ok(Slot {
        context,
        body,
        chart,
        placed,
        own,
        drawn,
        bound,
        frame: bound.frame.as_ref(),
        title: bound.title.as_deref(),
        subtitle: bound.subtitle.as_deref(),
        // kpi, table and callout draw to their content and take spare height only alone
        // (`NON_ASPECT_RATIO_TYPES`).
        facts: Chart { at: at.clone(), id: id.as_str().to_string(), width: authored, intrinsic: width, without_data: width, in_grid: false, content_sized, kpi: matches!(chart, ModelChart::Kpi(_)), titled: chart.title().is_some(), estimate: Some(estimate), absorbs: matches!(chart, ModelChart::Bar(_) | ModelChart::Line(_) | ModelChart::Area(_) | ModelChart::Scatter(_) | ModelChart::Histogram(_) | ModelChart::Funnel(_) | ModelChart::Heatmap(_)), pinned: faceted, table, grows: matches!(chart, ModelChart::Table(_) | ModelChart::SparkBar(_)), spare, floor, in_cols: false, in_pane: false, lone_area },
        row_labeled,
        estimate,
        resolve_failed: false,
        canvas: None,
        ink: None,
        ink_check: None,
        authored_in: None,
        width_pinned: false,
        cut: None,
        title_width: Cell::new(None),
    })
}

/// What a pie's or map's sizing and card read of its placement: the board slot's, or a host's cell's.
#[derive(Clone, Copy)]
pub(crate) struct ChartSite<'a> {
    pub context: &'a Context,
    pub body: &'a BoardBody,
    pub chart: &'a ModelChart,
    pub placed: &'a Style,
    pub own: &'a StylePatch,
    pub id: &'a str,
    /// Which of the chart's drawn placements this is, in drawing order (`next_placement`); sizing reads none.
    pub placement: usize,
    /// The card width whose tier picks the title's face ([`Slot::tier`]); a host's cell is its own.
    pub title_width: f64,
    /// The cut marker the card draws; sizing passes none, and the natural height adds its band (`natural`).
    pub cut: Option<&'a CutMarker>,
}

/// The board style leaves a chart's content height is sized by.
#[derive(Clone, Copy)]
pub(crate) struct Heights {
    pub card_padding: f64,
    min: f64,
    max: f64,
    default: f64,
}

impl Heights {
    pub fn of_patch(style: &StylePatch) -> Result<Self, Diagnostic> {
        Ok(Heights {
            card_padding: leaf(style.frame.card_padding, "style.frame.card_padding")?,
            min: leaf(style.charts.min_height, "style.charts.min_height")?,
            max: leaf(style.charts.max_height, "style.charts.max_height")?,
            default: leaf(style.charts.default_chart_height, "style.charts.default_chart_height")?,
        })
    }
}

impl<'a> Slot<'a> {
    pub(crate) fn site(&self) -> Result<ChartSite<'_>, Diagnostic> {
        Ok(ChartSite { context: self.context, body: self.body, chart: self.chart, placed: self.placed, own: self.own, id: self.facts.id.as_str(), placement: 0, title_width: self.tier()?, cut: None })
    }

    /// The width whose tier picks this placement's title face.
    pub(crate) fn tier(&self) -> Result<f64, Diagnostic> {
        self.title_width.get().ok_or_else(|| diag::err_internal(format!("the placement of chart {} was drawn before its height was asked", self.facts.id.as_str())))
    }
}

/// `pie_content_height` plus the padding around it (`pie_box`) for a drawn pie: the placement's pie
/// aspect ratio in the chart's own height range. This is the slot the wheel alone is drawn in; its mode is decided in
/// [`pie_mode_height`]'s box.
pub(crate) fn pie_natural_height(site: &ChartSite, heights: &Heights, width: f64) -> Result<f64, Diagnostic> {
    pie_slot(site, heights, width, site.placed.charts.pie.aspect_ratio)
}

/// A pie's `content_slot` at `aspect`: its authored height, else `aspect` at `width` in its own height range.
fn pie_slot(site: &ChartSite, heights: &Heights, width: f64, aspect: f64) -> Result<f64, Diagnostic> {
    let padding = &site.placed.charts.pie.base.padding;
    let (ModelChart::Pie(chart) | ModelChart::Donut(chart)) = site.chart else {
        return Err(diag::err_internal("a pie's chart is a pie or donut"));
    };
    content_slot(site.body, chart.radial.height.map(|h| h.get()), aspect, pie_sizing(site.own), heights, width, (padding.top, padding.bottom))
}

/// The box the size stage decides a pie's mode in (`pie_box`): `pie_content_height` over the board's
/// own pie (or donut) aspect ratio (`chart_defaults`), never the chart's own `style.aspect_ratio`,
/// which sizes only the slot the wheel is drawn in ([`pie_natural_height`]).
fn pie_mode_height(site: &ChartSite, heights: &Heights, width: f64) -> Result<f64, Diagnostic> {
    pie_slot(site, heights, width, board_pie_aspect(site.body, site.chart)?)
}

/// `chart_defaults.donut if is_donut else chart_defaults.pie`: the board's pie aspect ratio, a
/// donut's `charts.donut` one over it.
fn board_pie_aspect(body: &BoardBody, chart: &ModelChart) -> Result<f64, Diagnostic> {
    let board = total_style(body)?;
    Ok(match chart {
        ModelChart::Donut(_) => board.charts.donut.as_ref().and_then(|patch| patch.aspect_ratio).unwrap_or(board.charts.pie.aspect_ratio),
        _ => board.charts.pie.aspect_ratio,
    })
}

/// The geo family style a map chart draws with.
pub(crate) fn geo_style<'a>(placed: &'a Style, chart: &ModelChart) -> Result<&'a board_model::style::chart_base::GeoChartStyle, Diagnostic> {
    match chart {
        ModelChart::Geoshape(_) | ModelChart::Map(_) => Ok(&placed.charts.geoshape.geo),
        ModelChart::PointMap(_) | ModelChart::BubbleMap(_) => Ok(&placed.charts.point_map.geo),
        _ => Err(diag::err_internal("only a map chart has a geo style")),
    }
}

/// A map's slot height: its authored height, else the geo family's aspect ratio at `width`, clamped, in the card
/// and chart padding.
pub(crate) fn geoshape_natural_height(site: &ChartSite, heights: &Heights, width: f64) -> Result<f64, Diagnostic> {
    let geo = geo_style(site.placed, site.chart)?;
    let (authored, own) = match site.chart {
        ModelChart::Geoshape(chart) | ModelChart::Map(chart) => (chart.map.height, &site.own.charts.geoshape.geo),
        ModelChart::PointMap(chart) | ModelChart::BubbleMap(chart) => (chart.map.height, &site.own.charts.point_map.geo),
        _ => return Err(diag::err_internal("only a map chart has a natural height")),
    };
    content_slot(site.body, authored.map(|h| h.get()), geo.aspect_ratio, geo_sizing(own), heights, width, (geo.base.padding.top, geo.base.padding.bottom))
}

/// A custom chart's slot height (`custom_chart_height` and the vertical inset): its aspect ratio at the width the
/// card and chart padding leave, clamped to its own `style.min_height`/`max_height`, else the board's, inside
/// that padding. It has no authored height, and no family aspect ratio of its own.
pub(crate) fn custom_natural_height(site: &ChartSite, heights: &Heights, width: f64) -> Result<f64, Diagnostic> {
    let ModelChart::Custom(chart) = site.chart else { return Err(diag::err_internal("only a custom chart is sized by `custom_chart_height`")) };
    let pad = &site.placed.charts.padding;
    let own = (chart.style.aspect_ratio, chart.style.min_height, chart.style.max_height);
    content_slot(site.body, None, 0.0, own, heights, width - 2.0 * heights.card_padding - pad.left - pad.right, (pad.top, pad.bottom))
}

/// The card a bound pie is laid out and drawn as, in the card and chart padding: painted under `site`, sized
/// under `sized`. It is laid out in the slot the wheel alone is drawn in ([`pie_natural_height`]), its mode
/// decided in [`pie_mode_height`]'s box.
pub(crate) fn pie_card<'a>(site: &ChartSite<'a>, sized: &ChartSite<'a>, heights: &Heights, bound_pie: &'a bound::Pie) -> Result<PieCard<'a>, Diagnostic> {
    let (site, sized, heights) = (*site, *sized, *heights);
    let boxes = move |width: f64| Ok(PieBoxes { mode: pie_mode_height(&sized, &heights, width)?, natural: pie_natural_height(&sized, &heights, width)? });
    Ok(PieCard {
        context: site.context,
        pie: bound_pie,
        style: &site.placed.charts.pie,
        placed: site.placed,
        chart_id: site.id,
        placement: site.placement,
        title_width: site.title_width,
        cut: site.cut,
        pad: additive_padding(heights.card_padding, &sized.placed.charts.pie.base.padding),
        boxes: Box::new(boxes),
    })
}

/// The height a pie's slot is: the wheel's natural one, or what the wheel and its table compose
/// to when the size stage draws it beside or under a table.
pub(crate) fn pie_height(site: &ChartSite, heights: &Heights, bound_pie: &bound::Pie, width: f64, book: &FontBook) -> Result<(f64, bool), Diagnostic> {
    let natural = pie_card(site, site, heights, bound_pie)?.layout(&Constraints::natural(width), book)?;
    Ok((natural.extent()?.height, natural.decisions.is_table()))
}

/// The card a bound base map is laid out and drawn as, in the card and chart padding.
pub(crate) fn geoshape_card<'a>(site: &ChartSite<'a>, heights: &Heights, geo: &'a bound::Geoshape, width: f64) -> Result<GeoshapeCard<'a>, Diagnostic> {
    let natural_height = geoshape_natural_height(site, heights, width)?;
    let pad = additive_padding(heights.card_padding, &site.placed.charts.geoshape.geo.base.padding);
    Ok(GeoshapeCard { context: site.context, geo, placed: site.placed, chart_id: site.id, placement: site.placement, pad, natural_height, title_width: site.title_width, cut: site.cut })
}

/// The card a bound point map is laid out and drawn as ([`geoshape_card`]).
pub(crate) fn point_map_card<'a>(site: &ChartSite<'a>, heights: &Heights, map: &'a bound::PointMap, width: f64) -> Result<PointMapCard<'a>, Diagnostic> {
    let natural_height = geoshape_natural_height(site, heights, width)?;
    let pad = additive_padding(heights.card_padding, &site.placed.charts.point_map.geo.base.padding);
    Ok(PointMapCard { context: site.context, map, placed: site.placed, chart_id: site.id, placement: site.placement, pad, natural_height, title_width: site.title_width, cut: site.cut })
}

/// A chart whose query failed is slotted at its content height inside the card and the board's
/// chart padding. A plot reads its own `aspect_ratio`, `min_height` and
/// `max_height` first, as the normalized chart carries them; a pie takes its board's aspect ratio in its own height range.
fn failed_height(slot: &Slot, style: &StylePatch, width: f64) -> Result<f64, Diagnostic> {
    let board = total_style(slot.body)?;
    let padding = (leaf(style.charts.padding.top, "style.charts.padding.top")?, leaf(style.charts.padding.bottom, "style.charts.padding.bottom")?);
    let (authored, family, own) = match slot.chart {
        ModelChart::Pie(c) | ModelChart::Donut(c) => return content_slot(slot.body, c.radial.height.map(|h| h.get()), board_pie_aspect(slot.body, slot.chart)?, pie_sizing(slot.own), &Heights::of_patch(style)?, width, padding),
        ModelChart::Scatter(c) => (c.cartesian.height, board.charts.scatter.cartesian.painted.aspect_ratio, own_sizing(&slot.own.charts.scatter.cartesian.painted)),
        ModelChart::Bar(c) | ModelChart::Funnel(c) => (c.cartesian.height, board.charts.bar.cartesian.painted.aspect_ratio, own_sizing(&slot.own.charts.bar.cartesian.painted)),
        ModelChart::Histogram(c) => (c.cartesian.height, board.charts.histogram.cartesian.painted.aspect_ratio, own_sizing(&slot.own.charts.bar.cartesian.painted)),
        ModelChart::Line(c) => (c.cartesian.height, board.charts.line.cartesian.painted.aspect_ratio, own_sizing(&slot.own.charts.line.cartesian.painted)),
        ModelChart::Area(c) => (c.cartesian.height, board.charts.area.cartesian.painted.aspect_ratio, own_sizing(&slot.own.charts.area.cartesian.painted)),
        ModelChart::Heatmap(c) => (c.cartesian.height, board.charts.heatmap.cartesian.painted.aspect_ratio, own_sizing(&slot.own.charts.heatmap.cartesian.painted)),
        ModelChart::Geoshape(c) | ModelChart::Map(c) => (c.map.height, board.charts.geoshape.geo.aspect_ratio, geo_sizing(&slot.own.charts.geoshape.geo)),
        ModelChart::PointMap(c) | ModelChart::BubbleMap(c) => (c.map.height, board.charts.point_map.geo.aspect_ratio, geo_sizing(&slot.own.charts.point_map.geo)),
        ModelChart::Custom(c) => (None, 0.0, (c.style.aspect_ratio, c.style.min_height, c.style.max_height)),
        _ => return Err(diag::err_internal("only a pie, a plot or a custom chart is slotted by its content height")),
    };
    content_slot(slot.body, authored.map(|h| h.get()), family, own, &Heights::of_patch(style)?, width, padding)
}

/// A chart's own aspect ratio and height range, which win over the board's (`get_chart_content_height`).
type OwnSizing = (Option<f64>, Option<f64>, Option<f64>);

fn own_sizing(painted: &board_model::style::chart_base::PaintedChartStyleBasePatch) -> OwnSizing {
    (painted.aspect_ratio.as_ref().copied(), painted.min_height.as_ref().copied(), painted.max_height.as_ref().copied())
}

/// A pie's own height range; its caller resolves its aspect ratio.
fn pie_sizing(own: &StylePatch) -> OwnSizing {
    (None, own.charts.pie.min_height.as_ref().copied(), own.charts.pie.max_height.as_ref().copied())
}

fn geo_sizing(geo: &board_model::style::chart_base::GeoChartStylePatch) -> OwnSizing {
    (geo.aspect_ratio.as_ref().copied(), geo.min_height.as_ref().copied(), geo.max_height.as_ref().copied())
}

/// `get_chart_content_height` and the card padding around it: the chart's own `height`, else its own
/// aspect ratio, else the family's (the board's global one when that is 0) at `width`, clamped to the
/// chart's own height range, else the board's, else `default_chart_height` when `width` or the ratio is
/// not positive.
fn content_slot(body: &BoardBody, authored: Option<f64>, family_aspect: f64, (own_aspect, own_min, own_max): OwnSizing, heights: &Heights, width: f64, (top, bottom): (f64, f64)) -> Result<f64, Diagnostic> {
    let aspect = match own_aspect {
        Some(own) => own,
        None if family_aspect != 0.0 => family_aspect,
        None => total_style(body)?.charts.aspect_ratio,
    };
    let content = if authored.is_some() || (width > 0.0 && aspect > 0.0) {
        Sizing { height: authored, aspect_ratio: aspect, min_height: own_min.unwrap_or(heights.min), max_height: own_max.unwrap_or(heights.max), own_max_height: own_max, default_height: heights.default }.content_height(width)?
    } else {
        heights.default
    };
    Ok(content + 2.0 * heights.card_padding + top + bottom)
}

pub(crate) fn additive_padding(card_padding: f64, own: &board_model::style::board::PaddingStyle) -> (f64, f64, f64, f64) {
    (card_padding + own.left, card_padding + own.right, card_padding + own.top, card_padding + own.bottom)
}

impl<'a> Slots<'a> {
    /// Whether any chart the board draws shows a result a limit cut.
    pub(crate) fn any_cut(&self) -> bool {
        self.by_placement.values().any(|slot| slot.cut.is_some() && slot.drawn.is_ok())
    }

    /// The total style of the layout at `at`: a board's, or a tab pane's.
    pub fn style_of(&self, at: &ItemId) -> Result<&'a Style, Diagnostic> {
        match (self.boards.get(at), self.panes.get(at)) {
            (Some(body), _) => total_style(body),
            (None, Some(pane)) => Ok(pane.total),
            (None, None) => Err(diag::err_internal(format!("the layout at {at} has no style"))),
        }
    }

    /// The card gap the root's sizing passes down to every nested board (`board.card_gap`).
    pub fn card_gap(&self) -> Result<f64, Diagnostic> {
        let root = self.boards.get(&ItemId::root()).ok_or_else(|| diag::err_internal("the root board has no slot"))?;
        Ok(if root.card_gap { total_style(root)?.frame.card_gap } else { 0.0 })
    }

    /// The title and text the board or pane at `at` draws above its layout, in its total style.
    pub fn own_words(&self, at: &ItemId) -> Result<Option<Words<'a>>, Diagnostic> {
        match (self.boards.get(at), self.panes.get(at)) {
            (Some(body), _) => Ok(Some(Words { title: title_text(body), text: prose::board_text(body), total: total_style(body)?, trusted_raw: prose::trusts_raw_html(body) })),
            (None, Some(pane)) => Ok(Some(Words { title: title_text(&pane.tab.body), text: prose::board_text(&pane.tab.body), total: pane.total, trusted_raw: prose::trusts_raw_html(pane.body) })),
            (None, None) => Ok(None),
        }
    }

    /// Whether the text of the board or pane at `at` draws raw HTML blocks: a pane takes its tabs' board's policy.
    pub fn trusts_raw_html(&self, at: &ItemId) -> Result<bool, Diagnostic> {
        match (self.boards.get(at), self.panes.get(at)) {
            (Some(body), _) => Ok(prose::trusts_raw_html(body)),
            (None, Some(pane)) => Ok(prose::trusts_raw_html(pane.body)),
            (None, None) => Err(diag::err_internal(format!("the layout at {at} has no html policy"))),
        }
    }

    /// `opens_with_text` of the board or pane at `at`.
    pub fn opens_with_text(&self, at: &ItemId) -> bool {
        match (self.boards.get(at), self.panes.get(at)) {
            (Some(body), _) => layout::board::assemble::opens_with_text(body, at, self.drawn),
            (None, Some(pane)) => layout::board::assemble::pane_opens_with_text(pane.body, &pane.body_at, &pane.path, pane.tab, self.drawn),
            (None, None) => false,
        }
    }

    /// The opaque canvas the layout at `at` paints (`composite_over_canvas`): its background over that of
    /// each board and pane that holds it. `None` when the layers do not come to an opaque color.
    pub fn canvas_of(&self, at: &ItemId) -> Result<Option<String>, Diagnostic> {
        let holds = |held: &ItemId| {
            let rest = at.as_str().strip_prefix(held.as_str());
            held == &ItemId::root() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
        };
        let mut holders: Vec<&ItemId> = self.boards.keys().chain(self.panes.keys()).filter(|held| holds(held)).collect();
        holders.sort_by_key(|held| std::cmp::Reverse(held.as_str().len()));
        let mut layers = Vec::new();
        for held in holders {
            layers.push(self.style_of(held)?.background.as_str());
        }
        Ok(color::ink_canvas(&layers).ok())
    }

    pub fn get(&self, at: &ItemId) -> Result<&Slot<'a>, Diagnostic> {
        self.by_placement.get(at).ok_or_else(|| diag::err_internal(format!("the chart at {at} has no slot")))
    }

    /// Which heading a board's title is: the root's, or a nested board's, at its level.
    pub fn title_kind(&self, at: &ItemId, root: bool) -> Result<prose::TitleKind, Diagnostic> {
        let level = *self.levels.get(at).ok_or_else(|| diag::err_internal(format!("no heading level for the board at {at}")))?;
        Ok(prose::TitleKind { level, root })
    }

    /// The root board's total style.
    pub fn root_style(&self) -> Result<&'a Style, Diagnostic> {
        total_style(self.boards[&ItemId::root()])
    }

    /// How many placements draw the chart `id`.
    pub fn placements_of(&self, id: &str) -> usize {
        self.by_placement.values().filter(|slot| slot.facts.id.as_str() == id).count()
    }

    pub fn facts<'f, F: EngineFacts>(&'f self, facts: &'f F, book: &'f FontBook, pictures: prose::Pictures<'f>) -> Adapter<'f, 'a, F> {
        Adapter { slots: self, facts, book, images: pictures.uris, pictures, natural_heights: BTreeMap::new(), first_widths: Vec::new() }
    }
}

/// Layout's view of the caller's facts and the slots.
pub(crate) struct Adapter<'f, 'a, F> {
    slots: &'f Slots<'a>,
    facts: &'f F,
    book: &'f FontBook,
    images: &'f bind::run::Images,
    pictures: prose::Pictures<'f>,
    /// A plot's natural height by chart id and width (`natural_heights`): keyed with no style, so a later
    /// placement of the chart at the same width takes the first's, raised to its own estimate.
    natural_heights: BTreeMap<(String, u64), f64>,
    /// The title tier width of each chart's first placement under each style it was placed in (`canonical_resolved`).
    first_widths: Vec<(String, &'a Style, f64)>,
}

impl<F: EngineFacts> Facts for Adapter<'_, '_, F> {
    fn style(&self, body: &BoardBody) -> Result<&StylePatch, Diagnostic> {
        self.facts.style(body)
    }

    fn own(&mut self, at: &ItemId, body: &BoardBody, root: bool) -> Result<Own, Diagnostic> {
        let reads_data = self.slots.reads_data.get(at);
        let title = match reads_data.and_then(|reads| reads.title.as_deref()) {
            Some(literal) => Some(Reading::Template(literal)),
            None => title_text(body).map(Reading::Words),
        };
        let text = match reads_data.and_then(|reads| reads.text.as_deref()) {
            Some(literal) => Some(Reading::Template(literal)),
            None => prose::board_text(body).map(Reading::Words),
        };
        self.own_of(at, total_style(body)?, title, text, root)
    }

    fn pane_own(&mut self, at: &ItemId, text: Option<&str>) -> Result<Own, Diagnostic> {
        let pane = self.slots.panes.get(at).ok_or_else(|| diag::err_internal(format!("no pane at {at}")))?;
        self.own_of(at, pane.total, title_text(&pane.tab.body).map(Reading::Words), text.map(Reading::Words), false)
    }

    fn prose<'a>(&'a self, at: &ItemId, text: &'a str) -> Result<Source<'a>, Diagnostic> {
        Ok(Source { style: self.slots.style_of(at)?, text, book: self.book, pictures: self.pictures, trusted_raw: self.slots.trusts_raw_html(at)? })
    }

    fn root_band(&mut self, body: &BoardBody, content_width: f64) -> Result<f64, Diagnostic> {
        let Some(title) = title_text(body) else { return Ok(0.0) };
        let style = total_style(body)?;
        let width = (content_width - 2.0 * style.frame.card_padding).max(0.0);
        Ok(prose::title(style, title, self.book, width, self.slots.title_kind(&ItemId::root(), true)?, self.pictures)?.height)
    }

    fn nested_band(&mut self, at: &ItemId, content_width: f64, has_items: bool, prose: &ProsePlans) -> Result<NestedBand, Diagnostic> {
        if let Some(pane) = self.slots.panes.get(at) {
            let (title, text) = (title_text(&pane.tab.body), prose::board_text(&pane.tab.body));
            let controls = self.slots.controls.get(at);
            if title.is_none() && text.is_none() && controls.is_none() {
                return Ok(NestedBand::NONE);
            }
            let geometry = board_geometry(self.facts.pane_style(&pane.id)?)?;
            let frame = HeaderFrame::nested(&geometry, self.slots.card_gap()?, has_items, self.slots.opens_with_text(at), self.slots.title_kind(at, false)?, TitleShift::default(), HeaderPath::Root);
            let none = Controls { list: Vec::new(), reset_enabled: false, language: None, live: true };
            let header = Header::of(&Words { title, text, total: pane.total, trusted_raw: prose::trusts_raw_html(pane.body) }, &frame, self.book, controls.unwrap_or(&none), content_width, None, HeaderProse { plan: prose.get(at), pictures: self.pictures, scope: &mut mdsvg::StyleScope::default(), heading_ids: &mut Default::default() })?;
            return Ok(NestedBand { band: header.band(), title: Title::None });
        }
        let Some(body) = self.slots.boards.get(at) else { return Ok(NestedBand::NONE) };
        // `has_layout_items` counts the items the board authors, hidden ones included.
        let has_items = authored_items(body);
        let controls = self.slots.controls.get(at);
        if prose::board_text(body).is_none() && title_text(body).is_none() && controls.is_none() {
            // An untitled board that only wraps a stack draws its first item's
            // title (`rows`) or every item's (`cols`), so those join the row's band.
            let wraps = matches!(body.layout, board_model::board::Layout::Rows(_) | board_model::board::Layout::Cols(_));
            return Ok(NestedBand { band: 0.0, title: if wraps { Title::Wraps } else { Title::None } });
        }
        let geometry = board_geometry(self.facts.style(body)?)?;
        let kind = self.slots.title_kind(at, false)?;
        let total = total_style(body)?;
        let frame = HeaderFrame::nested(&geometry, self.slots.card_gap()?, has_items, self.slots.opens_with_text(at), kind, TitleShift::default(), HeaderPath::Root);
        let none = Controls { list: Vec::new(), reset_enabled: false, language: None, live: true };
        let header = Header::of(&Words { title: title_text(body), text: prose::board_text(body), total, trusted_raw: prose::trusts_raw_html(body) }, &frame, self.book, controls.unwrap_or(&none), content_width, Some(MEASURE_ONLY_CANVAS), HeaderProse { plan: prose.get(at), pictures: self.pictures, scope: &mut mdsvg::StyleScope::default(), heading_ids: &mut Default::default() })?;
        let title = match title_text(body) {
            // A title that shares a band with its controls sizes itself and is not aligned.
            Some(_) if header.inline => Title::None,
            // `board_title_metrics`: the first baseline and the body top of a plain title, from the board's top.
            Some(text) => {
                let card_padding = total.frame.card_padding;
                let block = prose::title(total, text, self.book, (content_width - 2.0 * card_padding).max(1.0), kind, self.pictures)?;
                let height = block.height.max(total.title.base.min_height);
                let gap_below = if prose::board_text(body).is_some() {
                    0.0
                } else if has_items {
                    geometry.gap.unwrap_or(0.0) + card_padding
                } else if controls.is_some() {
                    geometry.gap.unwrap_or(0.0)
                } else {
                    0.0
                };
                Title::Own(TitleMetrics { ascent: geometry.chrome().2 + card_padding + block.baseline, tail: height - block.baseline + gap_below })
            }
            // A board with text alone and no controls, items or title takes its
            // heading's first baseline as its title when its text opens with one; a text that reads
            // query data joins no band.
            None if controls.is_none() && !authored_items(body) && prose::board_text(body).is_some() && self.slots.reads_data.get(at).is_none_or(|reads| reads.text.is_none()) => {
                let text = prose::board_text(body).expect("checked");
                let card_padding = total.frame.card_padding;
                let slot = prose::Slot { width: prose::slot_width(content_width, card_padding).max(1.0), plan: prose.get(at).ok_or_else(|| diag::err_internal(format!("the text of the board at {at} has no plan")))? };
                match prose::first_baseline(total, text, self.book, slot, self.pictures, prose::trusts_raw_html(body))? {
                    Some(baseline) => Title::OwnText(TitleMetrics { ascent: geometry.chrome().2 + card_padding + baseline, tail: 0.0 }),
                    None => Title::None,
                }
            }
            None => Title::None,
        };
        Ok(NestedBand { band: header.band(), title })
    }

    fn chart(&mut self, at: &ItemId, _id: &ChartId) -> Result<Chart, Diagnostic> {
        match self.slots.closed.get(at) {
            Some(closed) => {
                let mut facts = closed.clone();
                if let (Some(pie), Some(preferred)) = (self.slots.closed_titled.get(at), closed.intrinsic.preferred) {
                    let grown = self.grown_title_width(pie.chart, pie.placed, pie.body, pie.title, preferred)?;
                    facts.intrinsic.preferred = Some(grown);
                    facts.without_data.preferred = Some(grown);
                }
                Ok(facts)
            }
            None => {
                let slot = self.slots.get(at)?;
                let mut facts = slot.facts.clone();
                if let Some(width) = self.table_hug(at, slot)? {
                    facts.intrinsic.preferred = Some(width);
                }
                // An unpinned mark chart on a board with no `width:` widens until its plain title fits one line
                // (`config_chart_width`): the grown width can cross a title tier, which sets the title
                // again, so it is grown a second time.
                if !self.slots.width_authored && !slot.width_pinned {
                    if let (Some(preferred), Some(title)) = (facts.intrinsic.preferred, grown_title(slot.chart)) {
                        let grown = self.grown_title_width(slot.chart, slot.placed, slot.body, title, preferred)?;
                        facts.intrinsic.preferred = Some(grown);
                        facts.without_data.preferred = Some(grown);
                    }
                }
                Ok(facts)
            }
        }
    }

    fn pane_style(&self, pane: &BoardId) -> Result<&StylePatch, Diagnostic> {
        self.facts.pane_style(pane)
    }

    fn tabs_kind(&mut self, at: &ItemId, tabs: &IndexMap<String, NestedBoard>) -> Result<layout::board::tree::Kind, Diagnostic> {
        let style = self.slots.style_of(at)?;
        // The strip holds the tabs it draws: a hidden tab has no cell.
        let titles = tabs.keys().enumerate().filter(|&(i, _)| !self.slots.drawn.is_hidden(&at.key("tabs").index(i))).map(|(_, label)| label.as_str()).collect::<Vec<_>>();
        Ok(chrome::tab_strip(style, &titles, self.book)?.kind(style))
    }

    fn summary_height(&mut self, container: &ItemId) -> Result<f64, Diagnostic> {
        Ok(chrome::summary_height(self.slots.style_of(container)?))
    }

    /// A chart that fails to measure keeps its own edges; its draw raises what failed. The placement only names the plot's
    /// clip scope, never its geometry.
    fn alignable_plot(&mut self, placed: &Placed) -> Result<Option<(Rect, PlotReading)>, Diagnostic> {
        let slot = self.slots.get(&placed.item)?;
        let card_padding = leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
        let cell = Size { width: placed.width, height: placed.height };
        let marker = cut_marker(self.facts, slot, placed.width, self.book)?;
        Ok(crate::plot::alignable_plot(slot.bound, (placed.chart.as_str(), 0), cell, placed.shift, self.book, &self.slots.draws, slot.placed, card_padding, (placed.in_cols, placed.room), slot.tier()?, marker.as_ref()).ok().flatten())
    }

    /// A pie that fails to lay out keeps its own wheel; its draw raises what failed.
    fn ring(&mut self, placed: &Placed) -> Result<Option<layout::family::Ring>, Diagnostic> {
        let slot = self.slots.get(&placed.item)?;
        let Ok(Family::Pie(pie)) = &slot.bound.family else { return Ok(None) };
        let heights = Heights::of_patch(self.facts.style(slot.body)?)?;
        let marker = cut_marker(self.facts, slot, placed.width, self.book)?;
        let site = ChartSite { cut: marker.as_ref(), ..slot.site()? };
        let cell = crate::compose::PieCell { cell: crate::compose::CardBox { width: placed.width, height: Some(placed.height) }, stretched: placed.stretch > crate::compose::STRETCH_NOISE, shift: placed.shift, align: placed.align.clone() };
        Ok(crate::compose::pie_ring(&site, &heights, pie, cell, self.book).ok().flatten())
    }

    fn natural(&mut self, chart: &Chart, width: f64, tier: f64) -> Result<NaturalPlan, Diagnostic> {
        let failed = self.slots.by_placement[&chart.at].drawn.is_err();
        // A family's own plan that refuses is this chart's refusal; the error card's is the board's.
        let plan = self.natural_of(chart, width, tier).map_err(|refusal| if failed { refusal } else { scoped(&chart.at, refusal) })?;
        let marker = cut_marker(self.facts, &self.slots.by_placement[&chart.at], width, self.book)?;
        Ok(NaturalPlan { height: plan.height + marker.map_or(0.0, |marker| marker.height), ..plan })
    }
}

/// The authored title of a chart that paints marks (`PAINTS_MARKS`) when it is plain text: a templated one has none to
/// measure before a render, so it never widens the hug.
fn grown_title(chart: &ModelChart) -> Option<&str> {
    let shared = match chart {
        ModelChart::Scatter(c) => &c.cartesian.shared,
        ModelChart::Bar(c) | ModelChart::Histogram(c) | ModelChart::Funnel(c) => &c.cartesian.shared,
        ModelChart::Line(c) => &c.cartesian.shared,
        ModelChart::Area(c) => &c.cartesian.shared,
        ModelChart::Heatmap(c) => &c.cartesian.shared,
        ModelChart::Pie(c) | ModelChart::Donut(c) => &c.radial.shared,
        ModelChart::Geoshape(c) | ModelChart::Map(c) => &c.map.shared,
        ModelChart::PointMap(c) | ModelChart::BubbleMap(c) => &c.map.shared,
        _ => return None,
    };
    let title = shared.title.as_ref()?.as_str();
    (!title.is_empty() && !title.contains("{{") && !title.contains("{%")).then_some(title)
}

/// Whether the author wrote this chart's own `width:` or the family's `preferred_width` on its own `style:`: a
/// statement about this one chart, which the hug never grows.
fn own_width_pinned(chart: &ModelChart, own: &StylePatch, authored_funnel_pin: bool) -> bool {
    let charts = &own.charts;
    let styled = match chart {
        ModelChart::Pie(_) | ModelChart::Donut(_) => charts.pie.base.preferred_width.is_some(),
        ModelChart::Scatter(_) => charts.scatter.cartesian.painted.base.preferred_width.is_some(),
        // A histogram's own `style:` is folded into the bar slot (`bind::style::Tiers::of`).
        ModelChart::Bar(_) | ModelChart::Histogram(_) => charts.bar.cartesian.painted.base.preferred_width.is_some(),
        // A funnel's own tier holds its whole recipe (`funnel_scope`), so a set `preferred_width` there says nothing of the author:
        // read the chart's own `style:` before the recipe is folded under it.
        ModelChart::Funnel(_) => false,
        ModelChart::Line(_) => charts.line.cartesian.painted.base.preferred_width.is_some(),
        ModelChart::Area(_) => charts.area.cartesian.painted.base.preferred_width.is_some(),
        ModelChart::Heatmap(_) => charts.heatmap.cartesian.painted.base.preferred_width.is_some(),
        ModelChart::Geoshape(_) | ModelChart::Map(_) => charts.geoshape.geo.base.preferred_width.is_some(),
        ModelChart::PointMap(_) | ModelChart::BubbleMap(_) => charts.point_map.geo.base.preferred_width.is_some(),
        _ => false,
    };
    styled || authored_funnel_pin || authored_width(chart).is_some()
}

/// The family's own side padding, which its card keeps beside the title (`getattr(ctx, slot).padding`).
fn side_padding(chart: &ModelChart, placed: &Style) -> Option<f64> {
    let charts = &placed.charts;
    let padding = match chart {
        ModelChart::Pie(_) | ModelChart::Donut(_) => &charts.pie.base.padding,
        ModelChart::Scatter(_) => &charts.scatter.cartesian.painted.base.padding,
        ModelChart::Bar(_) | ModelChart::Funnel(_) => &charts.bar.cartesian.painted.base.padding,
        ModelChart::Histogram(_) => &charts.histogram.cartesian.painted.base.padding,
        ModelChart::Line(_) => &charts.line.cartesian.painted.base.padding,
        ModelChart::Area(_) => &charts.area.cartesian.painted.base.padding,
        ModelChart::Heatmap(_) => &charts.heatmap.cartesian.painted.base.padding,
        ModelChart::Geoshape(_) | ModelChart::Map(_) => &charts.geoshape.geo.base.padding,
        ModelChart::PointMap(_) | ModelChart::BubbleMap(_) => &charts.point_map.geo.base.padding,
        _ => return None,
    };
    Some(padding.left + padding.right)
}

/// `board.layout.items`: whether the board's authored layout holds any item, drawn or hidden
/// (the layout tree has already dropped the hidden ones).
pub(crate) fn authored_items(body: &BoardBody) -> bool {
    layout_has_items(&body.layout)
}

/// Whether `layout` holds any authored item, drawn or hidden: a tab pane's layout is its tab's own.
pub(crate) fn layout_has_items(layout: &board_model::board::Layout) -> bool {
    use board_model::board::Layout;
    match layout {
        Layout::Rows(items) | Layout::Cols(items) => !items.is_empty(),
        Layout::Grid(grid) => !grid.items.is_empty(),
        Layout::Tabs(tabs) => !tabs.is_empty(),
    }
}

impl<'a, F: EngineFacts> Adapter<'_, 'a, F> {
    /// An unpinned mark chart's hug width grown to hold its plain `title` on one line (`config_chart_width`): the grown width
    /// can cross a title tier, which sets the title again, so it is grown a second time.
    fn grown_title_width(&self, chart: &ModelChart, placed: &Style, body: &BoardBody, title: &str, preferred: f64) -> Result<f64, Diagnostic> {
        let side = side_padding(chart, placed).ok_or_else(|| diag::err_internal("a chart whose title grows its hug has a family padding"))?;
        let chrome = 2.0 * leaf(self.facts.style(body)?.frame.card_padding, "style.frame.card_padding")? + side;
        let need = |width: f64| layout::title::one_line_title_width(placed, &placed.charts.title, title, width, chrome, self.book);
        let grown = preferred.max(need(preferred)?);
        Ok(if grown > preferred { grown.max(need(grown)?) } else { grown })
    }

    /// The width a board with no authored `width:` hugs an unpinned table to: its natural
    /// column width inside the card and chart padding. A table pinned by a `preferred_width` of its own, or one the run
    /// recorded an error for (a resolve failure), keeps the configured width a slot already holds. A table whose check only the draw raises
    /// hugs to its bound table's width, as the measure does before the error. The title's tier
    /// reads the estimate.
    fn table_hug(&self, at: &ItemId, slot: &Slot) -> Result<Option<f64>, Diagnostic> {
        if !matches!(slot.chart, ModelChart::Table(_)) || self.slots.width_authored || self.slots.styles.own_at(at)?.charts.table.preferred_width.is_some() {
            return Ok(None);
        }
        let table = match slot.drawn {
            Ok(Family::Table(table)) => table,
            // A table hugs to the width its measure returns, and the measure only binds: a failure
            // it raises (or a resolve failure) leaves the configured width. A check only the draw
            // raises keeps the table it bound, which the hug measures.
            Err(failure) if slot.resolve_failed || bind::checks::raised_at_table_measure(&failure.diagnostic) || bind::checks::raised_at_table_resolve(&failure.diagnostic) => return Ok(None),
            Err(Failure { table: Some(table), .. }) => table,
            Err(failure) => return Err(diag::err_internal(format!("a table failed with {} before its bind, which no measure raises", failure.diagnostic.code))),
            Ok(_) => return Err(diag::err_internal("a table chart draws a table")),
        };
        let chart_style = &slot.placed.charts.table;
        let faces = TableFaces::of(chart_style, slot.placed, slot.title, slot.subtitle, chart_style.preferred_width, &table.pins)?;
        let natural = table::intrinsic(&TableCard { context: slot.context, table, style: chart_style, faces: &faces, cell: None }, self.book)?;
        let card_padding = leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
        let (left, right, ..) = additive_padding(card_padding, &chart_style.padding);
        Ok(natural.preferred.map(|width| width + left + right))
    }

    /// What the title and text of the board or pane at `at` measure to, over its own band.
    fn own_of(&self, at: &ItemId, total: &Style, title: Option<Reading>, text: Option<Reading>, root: bool) -> Result<Own, Diagnostic> {
        let own = bands::own(&self.slots.styles.context, root, total, self.book)?;
        let controls = self.slots.controls.get(at);
        // An authored `width:` ignores a board's own content; a hugged board takes its title's, text's and controls'.
        if self.slots.width_authored || (title.is_none() && text.is_none() && controls.is_none()) {
            return Ok(own);
        }
        let band = match controls {
            Some(controls) => layout::board::variables::intrinsic(controls, title.is_some(), total.frame.card_padding, total, self.book)?,
            None => IntrinsicWidth::NONE,
        };
        let ask = prose::own_width(total, title, self.slots.title_kind(at, root)?, text, self.book, self.pictures, self.slots.trusts_raw_html(at)?)?;
        Ok(Own { width: own.width.combine_max(ask).combine_max(band) })
    }

    fn natural_of(&mut self, chart: &Chart, width: f64, tier: f64) -> Result<NaturalPlan, Diagnostic> {
        // `plan` filled a slot for every placement the layout asks about.
        let slots = self.slots;
        let slot = &slots.by_placement[&chart.at];
        // A chart placed again under an equal style reuses its first placement's resolve, title face included; a pie
        // resolves afresh at each width but keeps that title face.
        let tier = match self.first_widths.iter().find(|(id, placed, _)| *id == chart.id && *placed == slot.placed) {
            Some(&(_, _, first)) => first,
            None => {
                self.first_widths.push((chart.id.clone(), slot.placed, tier));
                tier
            }
        };
        slot.title_width.set(Some(tier));
        // A titled chart's row band holds its cut marker, which the natural height adds (`natural`).
        let marker = cut_marker(self.facts, slot, width, self.book)?;
        let height = match (slot.drawn, slot.chart) {
            (Ok(Family::Callout(callout)), ModelChart::Callout(_)) => {
                let style = CalloutStyle::of(&slot.placed.charts.callout, total_style(slot.body)?)?;
                let card_padding = leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
                let height = natural_pass(&CalloutCard { callout, style: &style, id: &chart.id, images: self.images, scope: None }, (width - 2.0 * card_padding).max(0.0), self.book)?;
                return Ok(NaturalPlan { height: height + 2.0 * card_padding, title: None });
            }
            // A table's slot is the height the engine draws it at, unbounded, in the width its
            // padding leaves, plus that padding.
            (Ok(Family::Table(bound_table)), ModelChart::Table(_)) => {
                let style = self.facts.style(slot.body)?;
                let chart_style = &slot.placed.charts.table;
                let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                let (left, right, top, bottom) = additive_padding(card_padding, &chart_style.padding);
                let faces = TableFaces::of(chart_style, slot.placed, slot.title, slot.subtitle, slot.tier()?, &bound_table.pins)?;
                // The slot is sized for the tallest page, whichever page the table opens on (the
                // sizing pass reads no page variable).
                let sized = bound::Table { page: 1, ..bound_table.clone() };
                let card = TableCard { context: slot.context, table: &sized, style: chart_style, faces: &faces, cell: Some(TableCell { id: chart.id.as_str(), placement: 0, padding: (left, right, top, bottom) }) };
                let planned = card.layout(&Constraints::natural((width - left - right).max(0.0)), self.book)?;
                let title = planned.title.map(|TitleMetrics { ascent, tail }| TitleMetrics { ascent: top + ascent, tail });
                // The vertical inset adds the padding unrounded, though the card draws inside whole-pixel padding (`layout::geom::px`).
                return Ok(NaturalPlan { height: planned.extent()?.height + top + bottom, title });
            }
            // A pie's slot is its content height (`pie_content_height`) inside the card and chart padding.
            (Ok(Family::Pie(bound_pie)), ModelChart::Pie(_) | ModelChart::Donut(_)) => {
                let style = self.facts.style(slot.body)?;
                let heights = Heights::of_patch(style)?;
                let key = (chart.id.clone(), width.to_bits());
                let (drawn, table) = pie_height(&slot.site()?, &heights, bound_pie, width, self.book)?;
                // A pie trusts any undershoot of its estimate and clamps an overshoot within `PROBE_TOLERANCE` to it.
                let estimate = pie_natural_height(&slot.site()?, &heights, width)?;
                let height = if drawn > estimate && drawn <= estimate + PROBE_TOLERANCE { estimate } else { drawn };
                // A pie keeps its first sizing at a width for every later placement and draws the
                // first's cached render at it, whatever the style of the later one.
                let height = *self.natural_heights.entry(key).or_insert(height);
                let (left, right, top, _) = additive_padding(leaf(style.frame.card_padding, "style.frame.card_padding")?, &slot.placed.charts.pie.base.padding);
                // A pie drawn as a table stays out of a `cols` row's title band (`chart_title_metrics`).
                let title = if table { None } else { chart_title_metrics(slot, &slot.placed.charts.title, (bound_pie.title.as_deref(), bound_pie.subtitle.as_deref(), marker.as_ref()), width, (left, right, top), self.book)? };
                return Ok(NaturalPlan { height, title });
            }
            // A custom chart's slot is its aspect-ratio box (`custom_chart_height`) inside the card and chart padding;
            // it has no natural height to measure, so a template failure shows when it is drawn.
            (Ok(Family::Custom(_)), ModelChart::Custom(_)) => {
                let heights = Heights::of_patch(self.facts.style(slot.body)?)?;
                let height = custom_natural_height(&slot.site()?, &heights, width)?;
                // A titled custom chart shares its `cols` row's band with the Vega families.
                let (left, right, top, _) = additive_padding(heights.card_padding, &slot.placed.charts.padding);
                let title = chart_title_metrics(slot, &slot.placed.charts.title, (slot.title, slot.subtitle, None), width, (left, right, top), self.book)?;
                return Ok(NaturalPlan { height, title });
            }
            (Ok(Family::Geoshape(geo)), ModelChart::Geoshape(_) | ModelChart::Map(_)) => {
                let style = self.facts.style(slot.body)?;
                let heights = Heights::of_patch(style)?;
                let own = &slot.placed.charts.geoshape.geo;
                let height = geoshape_natural_height(&slot.site()?, &heights, width)?;
                let (left, right, top, _) = additive_padding(heights.card_padding, &own.base.padding);
                let title = chart_title_metrics(slot, &slot.placed.charts.title, (geo.title.as_deref(), geo.subtitle.as_deref(), marker.as_ref()), width, (left, right, top), self.book)?;
                return Ok(NaturalPlan { height, title });
            }
            (Ok(Family::PointMap(map)), ModelChart::PointMap(_) | ModelChart::BubbleMap(_)) => {
                let style = self.facts.style(slot.body)?;
                let heights = Heights::of_patch(style)?;
                let own = &slot.placed.charts.point_map.geo;
                let height = geoshape_natural_height(&slot.site()?, &heights, width)?;
                let (left, right, top, _) = additive_padding(heights.card_padding, &own.base.padding);
                let title = chart_title_metrics(slot, &slot.placed.charts.title, (map.title.as_deref(), map.subtitle.as_deref(), marker.as_ref()), width, (left, right, top), self.book)?;
                return Ok(NaturalPlan { height, title });
            }
            // A failed chart's slot is exactly its estimate: the error card draws in it, and
            // the next row stacks by what the card drew.
            (Err(_), ModelChart::Pie(_) | ModelChart::Donut(_) | ModelChart::Scatter(_) | ModelChart::Bar(_) | ModelChart::Funnel(_) | ModelChart::Histogram(_) | ModelChart::Line(_) | ModelChart::Area(_) | ModelChart::Heatmap(_) | ModelChart::Geoshape(_) | ModelChart::Map(_) | ModelChart::PointMap(_) | ModelChart::BubbleMap(_)) => {
                failed_height(slot, self.facts.style(slot.body)?, width)?
            }
            // `get_chart_content_height`: the authored height, else the aspect ratio's at this width
            // clamped, under the card and chart padding the slot carries.
            // A heatmap's slot is its card's natural layout: the content height under the padding, or what its
            // axes' gutters need when that is more (D-45: the content wins and the board grows).
            (Ok(Family::Heatmap(heat)), ModelChart::Heatmap(_)) => {
                let frame = plot_frame(slot)?;
                let card_padding = leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
                let key = (chart.id.clone(), width.to_bits());
                let card = heatmap_card(slot, heat, card_padding, 0, None)?;
                let height = match self.natural_heights.get(&key) {
                    Some(&first) => first.max(plot_height(frame, 0.0, card_padding, width)?),
                    None if card.boxed_at_natural_estimate(width) => natural_pass(&card, width, self.book)?.max(plot_height(frame, 0.0, card_padding, width)?),
                    None => natural_pass(&card, width, self.book)?,
                };
                self.natural_heights.insert(key, height);
                let (left, right, top) = (card_padding + frame.padding.left, card_padding + frame.padding.right, card_padding + frame.padding.top);
                let title = chart_title_metrics(slot, &frame.title, (slot.title, slot.subtitle, marker.as_ref()), width, (left, right, top), self.book)?;
                return Ok(NaturalPlan { height, title });
            }
            (Ok(Family::Cartesian(cartesian)), ModelChart::Scatter(_) | ModelChart::Histogram(_) | ModelChart::Bar(_) | ModelChart::Funnel(_) | ModelChart::Line(_) | ModelChart::Area(_) | ModelChart::Heatmap(_)) => {
                let frame = plot_frame(slot)?;
                let card_padding = leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
                let growth = match cartesian {
                    bound::Cartesian::Plane(plot) => layout::plot::bars::torn_growth(plot, frame.sizing.height),
                    _ => 0.0,
                };
                let estimate = plot_height(frame, growth, card_padding, width)?;
                let key = (chart.id.clone(), width.to_bits());
                let height = match self.natural_heights.get(&key) {
                    // A faceted plot's second placement reuses the first's slot render, whose canvas may fall short of the estimate.
                    Some(&first) => match cartesian {
                        bound::Cartesian::Plane(plot) if plot.panels() != &bound::Panels::Single => first,
                        _ => first.max(estimate),
                    },
                    None => {
                        // A horizontal bar's canvas grows to the height its categories need (`horizontal.rs`:
                        // `payload_height.max(derived)`).
                        let sizing = crate::plot::PlotSizing { chart: slot.bound, chart_id: chart.id.as_str(), width, book: self.book, draws: &self.slots.draws, placed: slot.placed, card_padding, title_width: slot.tier()? };
                        let floor = match cartesian {
                            bound::Cartesian::Plane(plot) => layout::plot::bars::horizontal_floor(plot)?,
                            _ => None,
                        };
                        let canvas = floor.into_iter().chain(crate::plot::strip_canvas_height(sizing, (chart.in_cols, chart.in_pane))?).fold(estimate, f64::max);
                        // A probe within `PROBE_TOLERANCE` of the estimate is the estimate.
                        let probed = if canvas > estimate + PROBE_TOLERANCE { canvas } else { estimate };
                        // A faceted plot's box is its own sizing render's canvas, which `PlotCard::layout` already clamps.
                        let faceted = crate::plot::facet_box_height(sizing)?;
                        faceted.unwrap_or(probed)
                    }
                };
                self.natural_heights.insert(key, height);
                let (left, right, top) = (card_padding + frame.padding.left, card_padding + frame.padding.right, card_padding + frame.padding.top);
                let title = chart_title_metrics(slot, &frame.title, (slot.title, slot.subtitle, marker.as_ref()), width, (left, right, top), self.book)?;
                return Ok(NaturalPlan { height, title });
            }
            // A custom chart whose template failed is the error card in the slot its aspect-ratio box sized.
            (Err(failure), ModelChart::Custom(_)) if bind::checks::raised_at_render(&failure.diagnostic) => {
                custom_natural_height(&slot.site()?, &Heights::of_patch(self.facts.style(slot.body)?)?, width)?
            }
            // A custom chart that failed before its template ran is sized like a plot that failed.
            (Err(_), ModelChart::Custom(_)) => failed_height(slot, self.facts.style(slot.body)?, width)?,
            (Err(_), _) => slot.estimate,
            // A KPI's slot holds its card's natural height inside the card and chart padding: the
            // card draws at least that (`kpi::draw`), and the next row stacks by what it drew.
            (Ok(Family::Kpi(kpi)), ModelChart::Kpi(_)) => {
                let chart_style = &slot.placed.charts.kpi;
                let faces = KpiFaces::of(chart_style).ruled_by(kpi);
                let card_padding = leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
                let (left, right, top, bottom) = additive_padding(card_padding, &chart_style.padding);
                let card = KpiCard { id: chart.id.as_str(), kpi, style: chart_style, faces: &faces, pad: Insets { top, right, bottom, left }, row_labeled: slot.row_labeled, cut: None };
                let natural = natural_pass(&card, (width - left - right).max(0.0), self.book)?;
                // `get_chart_content_height` reads the board's `kpi.default_height`, not the chart's. A `grid` sizes its KPI cells by it alone
                // and never grows them for what a card draws (a support line or a wrapped label makes the card overflow its cell, which is its stamp); a card
                // in `rows` or `cols` stacks by what it drew.
                if chart.in_grid { slot.estimate } else { (natural + top + bottom).max(slot.estimate) }
            }
            // A spark_bar's slot holds its title block and rows inside the whole-pixel padding it draws
            // in; a titled one joins its row's band at its fixed title row.
            (Ok(Family::SparkBar(spark)), ModelChart::SparkBar(_)) => {
                let (left, right, top, bottom) = additive_padding(leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?, &slot.placed.charts.spark_bar.padding);
                let heading = spark_bar::Heading::of(spark.title.as_deref(), spark.subtitle.as_deref(), slot.placed, tier)?;
                let chart_style = &slot.placed.charts.spark_bar;
                let (face, fill) = (spark_bar::face_of(chart_style), spark_bar::fill_of(slot.placed)?);
                let placeholder = spark_bar::overlay_of(spark, slot.placed, &face)?;
                let card = SparkBarCard { id: chart.id.as_str(), spark, heading: &heading, style: chart_style, face: &face, fill: &fill, placeholder };
                let natural = natural_pass(&card, (width - left - right).max(0.0), self.book)?;
                let height = (natural + top + bottom).max(slot.estimate);
                let title = heading.band().map(|(ascent, tail)| TitleMetrics { ascent: top + ascent, tail });
                return Ok(NaturalPlan { height, title });
            }
            _ => slot.estimate,
        };
        let title = match slot.drawn {
            Err(failure) => failed_title_metrics(slot, failure, width, leaf(self.facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?, slots.root_style()?, self.book)?,
            Ok(_) => None,
        };
        Ok(NaturalPlan { height, title })
    }
}

/// The marker of a drawn chart whose result a limit cut, `None` for any other chart. A table whose pager at its natural
/// height already prints the cut note takes none: the marker would say it twice.
pub(crate) fn cut_marker(facts: &impl EngineFacts, slot: &Slot, width: f64, book: &FontBook) -> Result<Option<CutMarker>, Diagnostic> {
    let (Some(reason), Ok(drawn)) = (slot.cut, slot.drawn) else { return Ok(None) };
    let style = facts.style(slot.body)?;
    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
    if let (Family::Table(table), ModelChart::Table(_)) = (drawn, slot.chart) {
        let chart_style = &slot.placed.charts.table;
        let (left, right, top, bottom) = additive_padding(card_padding, &chart_style.padding);
        let faces = TableFaces::of(chart_style, slot.placed, slot.title, slot.subtitle, slot.tier()?, &table.pins)?;
        let sized = bound::Table { page: 1, ..table.clone() };
        let card = TableCard { context: slot.context, table: &sized, style: chart_style, faces: &faces, cell: Some(TableCell { id: slot.facts.id.as_str(), placement: 0, padding: (left, right, top, bottom) }) };
        if table::cut_note_drawn(&card, book, (width - left - right).max(0.0), TitleShift::default())? {
            return Ok(None);
        }
    }
    cut_marker_of(slot.placed, reason, book).map(Some)
}

/// An error raised while placing or drawing the chart at `at`, tagged with its placement so `render_scoped` makes it
/// that chart's failure (`refuse_chart`): any error, an unexpected one as
/// `ERR-INTERNAL`, becomes the chart's error card and never aborts the board.
pub(crate) fn scoped(at: &ItemId, error: Diagnostic) -> Diagnostic {
    error.with_sink_param("placement", json!(at.to_string()))
}

/// The band a failed chart's title takes, which the error card draws on and a `cols` row aligns by: none
/// without a title. A custom chart whose template failed is banded as its drawn title is
/// (`chart_title_metrics`); every other failure by the failed-tier law.
fn failed_title_metrics(slot: &Slot, failure: &Failure, width: f64, card_padding: f64, root: &Style, book: &FontBook) -> Result<Option<TitleMetrics>, Diagnostic> {
    let Some(text) = slot.title else { return Ok(None) };
    if matches!(slot.chart, ModelChart::Custom(_)) && bind::checks::raised_at_render(&failure.diagnostic) {
        let (left, right, top, _) = additive_padding(card_padding, &slot.placed.charts.padding);
        let metrics = chart_title_metrics(slot, &slot.placed.charts.title, (Some(text), None, None), width, (left, right, top), book)?;
        return metrics.map(Some).ok_or_else(|| diag::err_internal("a titled custom chart has a title band"));
    }
    // A plot that failed while it drew is banded as its drawn title block is, subtitle included (`chart_title_metrics`).
    if let (Some(frame), true) = (slot.frame, bind::checks::raised_at_render(&failure.diagnostic)) {
        let pad = &frame.padding;
        let metrics = chart_title_metrics(slot, &frame.title, (Some(text), slot.subtitle, None), width, (card_padding + pad.left, card_padding + pad.right, card_padding + pad.top), book)?;
        return metrics.map(Some).ok_or_else(|| diag::err_internal("a titled plot has a title band"));
    }
    // A table the engine failed to build is banded as its drawn title block is, subtitle height included (`table_title_geometry`).
    if matches!(slot.chart, ModelChart::Table(_)) && !slot.resolve_failed && bind::checks::raised_at_table_render(&failure.diagnostic) {
        let chart_style = &slot.placed.charts.table;
        let (left, right, top, _) = additive_padding(card_padding, &chart_style.padding);
        let faces = TableFaces::of(chart_style, slot.placed, Some(text), slot.subtitle, slot.tier()?, &bind::bound::FacePins::default())?;
        let band = table::failed_title_metrics(&faces, chart_style, book, (width - left - right).max(0.0))?;
        return Ok(band.map(|TitleMetrics { ascent, tail }| TitleMetrics { ascent: top + ascent, tail }));
    }
    let style = failed_title_style(slot, failure, root);
    ChartTitle::metrics(style, &failed_title_face(slot, style)?, width, card_padding).map(Some)
}

/// The style a failed chart's title is drawn in: its placement's, except for a callout or spark_bar that failed
/// while the engine measured it, which keeps the root board's title fonts even inside a nested
/// board.
fn failed_title_style<'s>(slot: &'s Slot, failure: &Failure, root: &'s Style) -> &'s Style {
    match slot.chart {
        ModelChart::Callout(_) | ModelChart::SparkBar(_) if bind::checks::raised_at_measure(&failure.diagnostic) => root,
        _ => slot.placed,
    }
}

/// The title face a failed chart's title draws in over `style` (`own_title_fonts`).
fn failed_title_face(slot: &Slot, style: &Style) -> Result<ChartTitleStyle, Diagnostic> {
    bind::failed::title_style(slot.chart, slot.own, style, slot.facts.id.as_str())
}

/// A failed chart's card: no padding inset, its text from the failure.
/// Its authored title sits above the tile on the band a chart of `width` gives it, moved by its
/// `cols` row's `shift`.
pub(crate) fn error_card(facts: &impl EngineFacts, slot: &Slot, failure: &Failure, width: f64, shift: TitleShift, root: &Style, book: &FontBook) -> Result<ErrorCard, Diagnostic> {
    let card_padding = leaf(facts.style(slot.body)?.frame.card_padding, "style.frame.card_padding")?;
    let title = match (slot.title, failed_title_metrics(slot, failure, width, card_padding, root, book)?) {
        (Some(text), Some(metrics)) => {
            let style = failed_title_style(slot, failure, root);
            Some(ChartTitle::of(text, style, &failed_title_face(slot, style)?, width, metrics, shift)?)
        }
        _ => None,
    };
    Ok(ErrorCard { id: slot.facts.id.as_str().to_string(), text: FailedText::of(failure, facts.docs_site())?, tile: ErrorTile::of(total_style(slot.body)?)?, content_left: card_padding, title })
}

/// What a `cols` row aligns a drawn chart's title by: the sizing block (`vega_title_block`)
/// at `top` under the card's edge, in the `width` the padding's `left` and `right` leave, in the
/// chart's `title_style` (its walked title, or the board's for a family whose title is not walked).
fn chart_title_metrics(slot: &Slot, title_style: &ChartTitleStyle, (text, subtitle, cut): (Option<&str>, Option<&str>, Option<&CutMarker>), width: f64, (left, right, top): (f64, f64, f64), book: &FontBook) -> Result<Option<TitleMetrics>, Diagnostic> {
    let Some(text) = text else { return Ok(None) };
    let title = layout::title::chart_title(slot.facts.id.as_str(), text, subtitle, cut, slot.placed, title_style, slot.tier()?, width - left - right, book)?;
    Ok(title.map(|t| TitleMetrics { ascent: top + t.metrics.ascent, tail: t.metrics.tail }))
}

/// The card a bound heatmap is laid out and drawn as, in the slot's board and placement.
pub(crate) fn heatmap_card<'s>(slot: &'s Slot<'_>, heat: &'s bound::Heatmap, card_padding: f64, placement: usize, cut: Option<&'s CutMarker>) -> Result<HeatmapCard<'s>, Diagnostic> {
    Ok(HeatmapCard { context: slot.context, id: slot.facts.id.as_str(), placement, heat, title: slot.title, subtitle: slot.subtitle, frame: plot_frame(slot)?, placed: slot.placed, card_padding, title_width: slot.tier()?, cut })
}

/// How far a probe may overshoot the static estimate and still be it: the fractional rounding of a drawn height.
const PROBE_TOLERANCE: f64 = 2.0;

/// A card's natural height: the root extent of its nodes laid out at `width`.
fn natural_pass(card: &impl CardFamily, width: f64, book: &FontBook) -> Result<f64, Diagnostic> {
    Ok(card.layout(&Constraints::natural(width), book)?.extent()?.height)
}

fn plot_frame<'a>(slot: &Slot<'a>) -> Result<&'a Frame, Diagnostic> {
    slot.frame.ok_or_else(|| diag::err_internal("a plot carries its frame"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizing(height: Option<f64>) -> Sizing {
        Sizing { height, aspect_ratio: 1.5, min_height: 180.0, max_height: 900.0, own_max_height: None, default_height: 300.0 }
    }

    #[test]
    fn a_plot_s_content_is_its_authored_height_else_the_clamped_aspect_height() {
        assert_eq!(sizing(Some(300.0)).content_height(600.0).unwrap(), 300.0);
        assert_eq!(sizing(None).content_height(600.0).unwrap(), 400.0);
        assert_eq!(sizing(None).content_height(90.0).unwrap(), 180.0);
        assert_eq!(sizing(None).content_height(3000.0).unwrap(), 900.0);
        assert!(Sizing { aspect_ratio: 0.0, ..sizing(None) }.content_height(600.0).is_err());
    }
}
