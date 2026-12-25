//! The bound model: bind's output and layout's input (spec § 5.2). Every field is a
//! data fact: no pixel, font or width. Types with an invariant keep their fields
//! private behind a checked constructor, so layout never sees a broken value.

use crate::context::Context;
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};

use std::collections::{BTreeMap, BTreeSet};

use board_model::board::{items, Board as SourceBoard, BoardBody, LayoutItem};
use board_model::facet::FontWeightValue;
use crate::legend_numerals::{legend_numerals, LegendNumeral};
use board_model::primitives::{LinkOpen, SizeScaleStyle, SizeScaleType};
use board_model::rule::Auto;
use board_model::style::axis::TextAlign;
use model_core::Engine;
use board_model::ids::{BoardId, ChartId, ItemId};
use board_model::style::board::{ChartTitleStyle, PaddingStyle};
use board_model::style::font::FontStyle;
use board_model::style::style::Style;
use board_model::primitives::LineLimit;
use board_model::style::table::CellAlign;
use board_model::style::marks::RectMarkStyle;
use board_model::style::legend::{LegendAlign, LegendEdge, LegendStyle, LegendStyleBase};
use crate::legend_position::Placement;
use color::Rgba;
use d3rs::vega_symbol::VegaSymbol;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;

use crate::links::checked_href;
use crate::pattern::ResolvedPattern;
use crate::support_table::SupportStrip;
use crate::formats::ResolvedFormat;
use crate::temporal::TimeUnit;
use crate::time_axis::{Instant, TimeAxis};

/// A bound value that breaks a construction invariant: a bind bug, never a user error.
#[derive(Debug, Clone, PartialEq)]
pub enum Invalid {
    Extent { lo: f64, hi: f64 },
    Month(u8),
    BandLength { keys: usize, text: usize },
    BandDuplicate(Key),
    GridDuplicate(Key),
    /// A grid that facets on neither rows nor columns.
    GridNoAxis,
    RungOutside { value: f64 },
    /// A log scale asked for a linear ladder: a log axis takes `domain::log`'s.
    LogScaleLinearLadder,
    GridCells { expected: usize, got: usize },
    /// A grid's panel ids are not `0, 1, 2, …` in cell order.
    GridPanels,
    NoMeasureScale,
    /// A plot whose axis styles are not one per measure scale.
    AxisStyles { styles: usize, scales: usize },
    /// A plot whose panels each own their measure scale, but not one scale per panel on one bar, line, area or
    /// point layer: only those read their panel's scale (`Plane::y_scale`).
    PanelScales { scales: usize, panels: usize, layers: usize },
    /// A narrowed plot holds a band scale for each panel, or none.
    PanelBands { scales: usize, panels: usize },
    /// A plot holds each panel's annotations, or none.
    PanelAnnotations { lists: usize, panels: usize },
    /// A plot with no datum in any layer or panel: no rows is [`Cartesian::NoData`], the one empty path.
    EmptyPlot,
    /// A point layer on a plot whose mark style walked no point mark.
    PointsUnstyled { layer: usize },
    /// A bar layer on a plot whose mark style walked no bar mark.
    BarsUnstyled { layer: usize },
    BinsUnstyled { layer: usize },
    /// A layer reads a measure scale `y` does not hold.
    LayerYScale {
        layer: usize,
        y_scale: usize,
        scales: usize,
    },
    /// A datum names a series the plot does not hold.
    DatumSeries {
        layer: usize,
        series: usize,
        series_len: usize,
    },
    /// A line layer's per-series dashes that are not one list per series.
    SeriesDashes { layer: usize, dashes: usize, series_len: usize },
    /// A sized point layer whose size scale has no value for a datum's row.
    SizeRow { layer: usize, row: usize },
    /// A sized point layer whose size domain breaks its scale type: zero-anchored for linear and sqrt, positive and ordered for log.
    SizeDomain { layer: usize },
    /// A shaped point layer whose shape scale has no category for a datum's row.
    ShapeRow { layer: usize, row: usize },
    /// A legend toggle that does not name one series of its domain per entry.
    LegendToggle { legend: usize },
    /// A panel no layer draws a datum in: an absent facet combination is a `None` grid cell.
    EmptyPanel { panel: usize },
    /// A layer holds a different number of panels than the plot's [`Panels`].
    LayerPanels {
        layer: usize,
        expected: usize,
        got: usize,
    },
    /// A datum's numeric x, base or value is NaN or infinite; `datum` indexes its layer's datums
    /// across panels, in order.
    NonFinite {
        layer: usize,
        datum: usize,
    },
    /// A datum's position is not of the kind the x scale's [`ScaleKind`] takes.
    PosKind {
        layer: usize,
    },
    /// A band position past the end of the x scale's domain.
    PosOutside {
        layer: usize,
        index: usize,
        len: usize,
    },
    /// The rail, a top-legend entry or a legend entry names a series the plot does not hold.
    NamingSeries {
        series: usize,
        series_len: usize,
    },
    /// A failed chart's failure names another chart than the one placed where it is bound.
    FailureChart { key: ItemId, chart: ChartId },
    /// At bind, a chart's frame is present exactly when its family is a [`Family::Cartesian`] or a [`Family::Heatmap`].
    ChartFrame(ItemId),
    /// A drawn placement with no bound chart.
    DrawnUnbound(ItemId),
    /// A bound chart at a place no drawn item holds.
    BoundUndrawn(ItemId),
    /// The bound charts are the drawn placements, but not in board order.
    ChartOrder,
}

impl Invalid {
    /// The internal error for an invariant `what` broke: `map_err(Invalid::within("bar"))`.
    pub fn within(what: &str) -> impl Fn(Invalid) -> Diagnostic + '_ {
        move |invalid| diag::err_internal(format!("{what} is invalid: {invalid:?}"))
    }
}

/// A board's drawn set, its bound charts and its data diagnostics.
#[derive(Debug)]
pub struct Board {
    drawn: DrawnSet,
    charts: IndexMap<ItemId, Chart>,
    /// What the engine's resolve decided about a legend for each chart that failed at render or draws no rows, which its
    /// width-fallback warning reads off the resolved chart whatever happens later: the authored legend and whether it asked for
    /// direct labels.
    held_legends: IndexMap<ItemId, (AuthoredLegend, bool)>,
    /// Data WARNs; layout appends its own.
    pub diagnostics: Vec<Diagnostic>,
}

impl Board {
    /// `charts` holds one bound chart per placement `drawn` draws on `board`, in board order;
    /// a failure must name the chart placed at its key.
    pub fn new(
        board: &SourceBoard,
        drawn: DrawnSet,
        charts: IndexMap<ItemId, Chart>,
        diagnostics: Vec<Diagnostic>,
    ) -> Result<Self, Invalid> {
        let placed = drawn.charts(board);
        if let Some((at, _)) = placed.iter().find(|(at, _)| !charts.contains_key(at)) {
            return Err(Invalid::DrawnUnbound(at.clone()));
        }
        if let Some(at) = charts.keys().find(|at| !placed.iter().any(|(drawn_at, _)| drawn_at == *at)) {
            return Err(Invalid::BoundUndrawn(at.clone()));
        }
        for (key, bound) in &charts {
            if let Err(failure) = &bound.family {
                if placed.iter().any(|(at, chart)| at == key && **chart != failure.chart) {
                    return Err(Invalid::FailureChart { key: key.clone(), chart: failure.chart.clone() });
                }
            }
            if bound.frame.is_some() != matches!(bound.family, Ok(Family::Cartesian(_) | Family::Heatmap(_))) {
                return Err(Invalid::ChartFrame(key.clone()));
            }
        }
        if !charts.keys().eq(placed.iter().map(|(at, _)| at)) {
            return Err(Invalid::ChartOrder);
        }
        Ok(Self { drawn, charts, held_legends: IndexMap::new(), diagnostics })
    }

    /// This board with the legends of its charts that failed at render or draw no rows.
    pub fn with_held_legends(self, held_legends: IndexMap<ItemId, (AuthoredLegend, bool)>) -> Self {
        Self { held_legends, ..self }
    }

    /// A chart placed at `at` failed at render, holding a legend the width fallback reads.
    pub fn note_held_legend(&mut self, at: ItemId, legend: (AuthoredLegend, bool)) {
        self.held_legends.insert(at, legend);
    }

    /// The authored legend of the chart placed at `at` that failed at render or draws no rows, and whether it asked for direct labels.
    pub fn held_legend(&self, at: &ItemId) -> Option<&(AuthoredLegend, bool)> {
        self.held_legends.get(at)
    }

    pub fn drawn(&self) -> &DrawnSet {
        &self.drawn
    }

    pub fn charts(&self) -> &IndexMap<ItemId, Chart> {
        &self.charts
    }

    /// The chart placed at `at` becomes the failure `failure`, as a chart the engine refuses to bind
    /// is: the rest of the board still draws. A placement the board does not draw is the caller's bug.
    /// A failure raised at render keeps the title the chart resolved.
    pub fn fail(&mut self, at: &ItemId, failure: Failure) -> Result<(), Invalid> {
        let chart = self.charts.get_mut(at).ok_or_else(|| Invalid::DrawnUnbound(at.clone()))?;
        // A chart that fails while it draws keeps its title block, which bands its error card.
        let (title, subtitle, frame) = if crate::checks::raised_at_render(&failure.diagnostic) { (chart.title.take(), chart.subtitle.take(), chart.frame.take()) } else { (None, None, None) };
        // A table the draw fails (a freeze past its columns) keeps what it bound: the engine hugged its slot before the error.
        let mut failure = failure;
        if let (Ok(Family::Table(table)), None) = (&chart.family, &failure.table) {
            if !crate::board::refuses_the_chart(&failure.diagnostic) && !crate::checks::raised_at_table_resolve(&failure.diagnostic) {
                failure.table = Some(Box::new(table.clone()));
            }
        }
        *chart = Chart { title, subtitle, frame, family: Err(failure) };
        Ok(())
    }
}

/// What a board draws, as facts over its board-model layout: the items whose `visible:`
/// came out false, the open tab of each tabs layout and the state of each details
/// board, by their owning body. Layout walks board-model's own tree
/// ([`board_model::board::items`]) and looks each item up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawnSet {
    hidden: BTreeSet<ItemId>,
    active_tab: BTreeMap<BoardId, usize>,
    details_open: BTreeMap<BoardId, bool>,
}

impl DrawnSet {
    pub fn new(
        hidden: BTreeSet<ItemId>,
        active_tab: BTreeMap<BoardId, usize>,
        details_open: BTreeMap<BoardId, bool>,
    ) -> Self {
        Self { hidden, active_tab, details_open }
    }

    /// Whether the item at `id` takes no space: nothing of it is bound or measured.
    pub fn is_hidden(&self, id: &ItemId) -> bool {
        self.hidden.contains(id)
    }

    /// The open tab of the tabs layout `owner` arranges: a body's own, or a tab pane's
    /// (`BoardId::pane`) when a tabs layout is written directly in that pane.
    pub fn active_tab(&self, owner: &BoardId) -> Option<usize> {
        self.active_tab.get(owner).copied()
    }

    /// Whether an item under the tab panes `pane` of the layouts `body` arranges (outermost tab first)
    /// sits in the open tab of each of them: an item outside every tab always does.
    pub fn in_open_tab(&self, body: &BoardId, pane: &[usize]) -> bool {
        in_open_tab(&self.active_tab, body, pane)
    }

    /// Whether the details board `body` is expanded.
    pub fn details_open(&self, body: &BoardId) -> Option<bool> {
        self.details_open.get(body).copied()
    }

    /// Every drawn placement on `board` with the chart it shows, in layout order; a chart placed
    /// twice is listed twice. An item in a tab pane draws only in its body's open tab,
    /// and a details board's items only while it is open.
    pub fn charts<'a>(&self, board: &'a SourceBoard) -> Vec<(ItemId, &'a ChartId)> {
        let mut out = Vec::new();
        self.collect(&board.body, &ItemId::root(), &mut out);
        out
    }

    fn collect<'a>(&self, body: &'a BoardBody, at: &ItemId, out: &mut Vec<(ItemId, &'a ChartId)>) {
        if body.details.is_some() && self.details_open(&body.id) != Some(true) {
            return;
        }
        for placement in items(body, at) {
            if !self.in_open_tab(&body.id, &placement.pane) || self.is_hidden(&placement.id) {
                continue;
            }
            match placement.item {
                LayoutItem::Chart { id, .. } => out.push((placement.id, id)),
                LayoutItem::Board(nested) => self.collect(&nested.body, &placement.id, out),
            }
        }
    }
}

/// [`DrawnSet::in_open_tab`] over the open tabs `active` records by the id of the board or pane that arranges each tabs layout.
pub(crate) fn in_open_tab(active: &BTreeMap<BoardId, usize>, body: &BoardId, pane: &[usize]) -> bool {
    let mut owner = body.clone();
    pane.iter().all(|&tab| {
        let open = active.get(&owner) == Some(&tab);
        owner = owner.pane(tab);
        open
    })
}

/// A chart as bound: the title text and frame facts its drawn body sits in.
#[derive(Debug)]
pub struct Chart {
    /// The authored title as drawn; a failed chart's is filled from the variables alone
    /// ([`crate::failed::title`]).
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// At bind, `Some` for a [`Family::Cartesian`] or a [`Family::Heatmap`], `None` otherwise: a KPI or
    /// callout card draws from the style its caller resolves, not from a chart frame. [`Board::new`]
    /// checks it. A plot that fails while it draws ([`Board::fail`]) keeps its frame, which bands its
    /// error card's title; the card itself draws from the error tile.
    pub frame: Option<Frame>,
    /// What the family bound, or the error card the chart draws instead.
    pub family: Result<Family, Failure>,
}

/// A card fill: its color and the text it was authored in, which the engine hands to the marks root's
/// background rect untouched.
#[derive(Debug, Clone, PartialEq)]
pub struct CardFill {
    pub rgba: Rgba,
    pub text: String,
}

/// A chart's canvas, walked frame style and the sizing facts its natural height is computed from.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The chart's background composited over the board's: the ground label ink is judged on.
    pub canvas: Rgba,
    /// The card fill the chart's marks root paints (`ChartStyleContext.background`): clear where the
    /// chart has no card of its own, else the chart's own fill or the scope's card.
    pub card: CardFill,
    /// `style.charts.plot.background`: the databox fill as authored, `None` where the board sets none.
    pub plot_fill: Option<String>,
    pub padding: PaddingStyle,
    /// Title and subtitle styles; the width-tier offsets are part of it, layout picks the tier.
    pub title: ChartTitleStyle,
    pub sizing: Sizing,
}

/// The authored and styled height facts of a chart: the height when authored, else
/// `clamp(width / aspect_ratio, min_height, max_height)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizing {
    pub height: Option<f64>,
    pub aspect_ratio: f64,
    pub min_height: f64,
    pub max_height: f64,
    /// The `max_height` the chart itself wrote, which `max_height` takes over the board's.
    pub own_max_height: Option<f64>,
    /// `charts.default_chart_height`: the content height where the card leaves the chart no width.
    pub default_height: f64,
}

impl Sizing {
    /// The chart's content height at `width` (`get_chart_content_height`): the authored height, else the
    /// aspect ratio's, clamped to the chart's height range.
    pub fn content_height(&self, width: f64) -> Result<f64, Diagnostic> {
        if let Some(height) = self.height {
            return Ok(height);
        }
        if width <= 0.0 {
            return Ok(self.default_height);
        }
        if self.aspect_ratio <= 0.0 {
            return Err(diag::err_internal("a plot's aspect ratio is positive"));
        }
        Ok(self.min_height.max(self.max_height.min(width / self.aspect_ratio)))
    }
}

/// What a chart's family bound.
#[derive(Debug)]
pub enum Family {
    /// bar, line, area, scatter, histogram.
    Cartesian(Cartesian),
    Heatmap(Box<Heatmap>),
    Kpi(Box<Kpi>),
    Table(Table),
    Pie(Box<Pie>),
    Geoshape(Box<Geoshape>),
    PointMap(Box<PointMap>),
    SparkBar(SparkBar),
    Callout(Callout),
    Custom(Box<Custom>),
}

/// What a textured diverging heatmap needs to pick each cell's step (`color_scale::diverging_step`): the hinge, whether the arms
/// share one width, and the canvas a cell at the hinge is.
#[derive(Debug)]
pub struct DivergingTexture {
    pub hinge: f64,
    pub shared_arm: bool,
    pub canvas: String,
}

/// A heatmap: a grid of cells over a nominal x and y, each filled by its row's color: a number on a gradient, or a
/// category's palette slot.
#[derive(Debug)]
pub struct Heatmap {
    pub x: Dimension,
    pub y: Dimension,
    /// A faceted heatmap's y axis draws its labels and ticks whatever `visible` says; this is an axis whose title, ticks,
    /// domain line and labels are all authored off, which Vega-Lite drops, so its labels stand outside any axis group.
    pub y_axis_bare: bool,
    pub coloring: HeatColoring,
    /// The `color:` channel paints a quantitative value, which a date color does not.
    pub magnitude_colored: bool,
    /// The palette slot of each [`HeatColoring::Categories`] entry, which a patterned cell takes its motif from; empty over a numeric or date color.
    pub slots: Vec<usize>,
    /// The `pattern:` channel, resolved.
    pub pattern: Option<PlanePattern>,
    /// `style.tints`: each cell and legend rung paints its pattern step's flat tint, never the tile.
    pub tints: bool,
    /// A `tints` heatmap whose color scale is diverging draws its steps as textures about the scale's hinge.
    pub texture: Option<DivergingTexture>,
    /// `style.label_divides`: each x label and its tick stand on the divide where its column starts.
    pub label_divides: bool,
    /// `style.gap`: the widest canvas gap between two neighboring cells, half of it inset on each side of every cell.
    pub gap: f64,
    /// `style.strip_key`: the two ends of the strip key that stands over the cells in place of the legend, in the color bar's format, spelled as a horizontal axis spells them ([`crate::legend_numerals`]).
    pub strip_ends: Option<[String; 2]>,
    /// The calendar grain of a date x: its bands are ISO dates in date order, which layout's label ladder reads.
    pub x_grain: Option<TimeUnit>,
    /// The month a fiscal year opens in over a date x (`axis_x.fiscal_year_start_month`), which its year row follows; `None` for a calendar year.
    pub x_fiscal: Option<Month>,
    /// The calendar grain of a date y: its bands are ISO dates in query order.
    pub y_grain: Option<TimeUnit>,
    /// An authored `labels.format` that is a time format (validated at bind), which prints every label of a date x
    /// (`x_grain`) or date y axis.
    pub x_format: Option<String>,
    pub y_format: Option<String>,
    /// One per row whose color is drawn (a finite number, or any category), in row order.
    pub cells: Vec<HeatCell>,
    /// How `multiples:` splits the cells into panels on the shared bands and color scale: a [`HeatCell::panel`]
    /// is an index into it.
    pub panels: Panels,
    /// The bands each panel's own rows hold, where `multiples:` lets the panels narrow them (`narrowing`).
    pub narrowing: Narrowing,
    /// The gradient legend's tick label, one per tick of [`HeatColoring::Gradient`]; empty over categories.
    pub gradient_labels: Vec<LegendNumeral>,
    /// The legend's title, none for a wide fold's synthetic color: layout shows it unless [`crate::legend::hides_title`] drops it for the edge the legend stands on.
    pub legend_title: Option<String>,
    /// How many rows the query returned, those whose color is not drawn included.
    pub rows: usize,
    /// The rect mark's walked style: opacity and stroke.
    pub rect: RectMarkStyle,
    /// The color of each x band's label a `style.conditional` rule colors, in domain order.
    pub x_label_fills: Vec<Option<String>>,
    /// How a cell's link opens; read only where a cell carries an href.
    pub link_open: LinkOpen,
    /// The walked axis slots: `x`, and the one `y`.
    pub axes: AxisStyles,
    /// The walked legend; its `auto` leaves are layout's to decide.
    pub legend: AuthoredLegend,
    /// Whether the author left the key visible, which a flat heatmap (no color or pattern field) draws no legend for;
    /// the width-fallback warning reads this one, as the engine's resolve does.
    pub key_visible: bool,
    /// The strip the legend stands on and where it sits along it, decided from the walked position.
    pub placement: Placement,
    /// The color domain's indices the category legend lists, in order: the whole domain, or those an authored `legend.values`
    /// picks. Empty over a numeric or date color.
    pub legend_order: Vec<usize>,
    /// The distinct color texts a horizontal category legend wraps its columns over (`color_legend_entries`): the domain less a
    /// real null cell's entry. Empty over a numeric or date color, which the engine never wraps.
    pub wrap_entries: Vec<String>,
    /// The face the cells' value labels paint in, none where `marks.rect.labels` draws none; a cell's own text and ink are
    /// [`HeatCell::label`].
    pub labels: Option<CellLabelFace>,
    /// `Some(on_hover)` where the cells' value labels are the x-ray's: hidden until the card is hovered on a page that ships
    /// the hover runtime, else drawn at rest. `None` where the labels are the chart's own or the theme keeps the x-ray off.
    pub labels_xray: Option<bool>,
    /// The warnings the chart's own style raised at its bind.
    pub diagnostics: Vec<Diagnostic>,
}

impl Heatmap {
    /// The canvas gap between two cells whose shorter side is `short`: `gap`, narrowed to a whole pixel for every eight
    /// the cell spans, so smaller cells stand closer and cells under eight pixels touch.
    pub fn cell_gap(&self, short: f64) -> f64 {
        self.gap.min((short / 8.0).floor())
    }
}

/// The face a heatmap's cell value labels paint in, and where they sit against the cell's center.
#[derive(Debug, Clone, PartialEq)]
pub struct CellLabelFace {
    pub family: String,
    pub size: f64,
    /// The CSS weight (`font-weight`) the labels paint at, which a conditional rule's weight overrides per cell.
    pub weight: String,
    pub slant: Option<String>,
    pub dx: f64,
    pub dy: f64,
    /// The text ink an unauthored label weighs against the canvas color on its cell (`Placed::label_ink`).
    pub neutral: String,
}

/// What a cell's label prints.
#[derive(Debug, Clone, PartialEq)]
pub enum LabelText {
    /// The color measure in the labels' format, a category's own name, or the `labels.field` column's cell.
    Text(String),
    /// A date color's day, which layout prints as the legend spells its dates; `aware` reads it on the board's zone.
    Day { day: f64, aware: bool },
}

/// A cell's value label as bind decides it: its text, which layout fits into the cell or omits.
#[derive(Debug, Clone, PartialEq)]
pub struct CellLabel {
    pub text: LabelText,
    /// The text is the cell's category: a series' name, not a value.
    pub names_series: bool,
    /// The text is the value the cell's hover states, not a `labels.field` column's.
    pub states_value: bool,
    /// The matched rule's font color, else the labels' own; none leaves layout to pick the ink that reads on the cell's paint.
    pub ink: Option<String>,
    /// A conditional rule's weight, over the labels' own.
    pub weight: Option<String>,
}

/// The bands each panel of a faceted heatmap holds, in first-appearance order, for a dimension its panels may narrow:
/// every panel's list, or none where that dimension stays shared. A y a panel
/// narrows draws an axis of its own in its cell, which costs the card width, so layout decides whether it does; the
/// cells keep their indices into the chart's own bands either way.
#[derive(Debug, Default)]
pub struct Narrowing {
    pub x: Vec<Vec<String>>,
    pub y: Vec<Vec<String>>,
}

/// One band dimension of a heatmap.
#[derive(Debug)]
pub struct Dimension {
    /// The bands in drawn order: each distinct value of the field in first-appearance order, a null
    /// as the empty band.
    pub domain: Vec<String>,
    /// The axis title; none where the walked `title.visible` hides it or its text is blank.
    pub title: Option<String>,
}

/// What a heatmap's color channel paints.
#[derive(Debug)]
pub enum HeatColoring {
    /// A measure on `colors` over `[min, max]`, the legend ticked at `ticks`.
    Gradient { min: f64, max: f64, ticks: Vec<f64>, colors: crate::color_scale::ContinuousColor },
    /// A text column's categories in Vega's ascending order, each with the hex fill its palette slot paints.
    Categories { domain: Vec<String>, fills: Vec<String> },
    /// A date column on a time scale; a cell hovers its day as epoch milliseconds. An authored `legend.values` are the days
    /// the bar labels (a date JS cannot parse is `NaN`, as `Date.parse` leaves it), else the scale's own time ladder.
    Dates { scale: crate::color_scale::ContinuousColor, ends: Option<Vec<f64>> },
}

/// A heatmap cell: its bands as indexes into [`Dimension::domain`], its fill and its hover. The fill is the color
/// text the engine paints as it is: the gradient's text at the cell's value (`rgba(..)` where a stop is translucent),
/// or the category's palette entry.
#[derive(Debug)]
pub struct HeatCell {
    pub x: usize,
    pub y: usize,
    /// The panel the cell's row falls in: [`PanelId`]`(0)` of a heatmap with one.
    pub panel: PanelId,
    /// `None` paints no fill: a null and the text `null` share one category entry, and the cell of the other kind
    /// matches none.
    pub fill: Option<String>,
    /// The number a gradient cell paints, which a pattern ramp bins into a step.
    pub value: Option<f64>,
    /// The palette slot a category cell paints, which a patterned cell takes its motif from.
    pub slot: Option<usize>,
    /// The cell's hover; none on a heatmap with no color, which describes no cell.
    pub tooltip: Option<Tooltip>,
    /// A wide fold's cell has no hover; Vega describes it by its x column and measure, each `field: value`.
    pub native_aria: Option<String>,
    /// The chart's `link` expanded over the row's own cells, resolved against the host.
    pub href: Option<Href>,
    /// What the matched `style.conditional` rules set on the cell's rect.
    pub patch: crate::mark_conditional::MarkPatch,
    /// The cell's value label; none where the heatmap draws none, or where the cell has no value to print.
    pub label: Option<CellLabel>,
}

/// A family that draws marks: its bound [`Plane`], or no rows, which have no domain to draw.
#[derive(Debug)]
pub enum Cartesian {
    Plane(Box<Plane>),
    /// Bound over no rows: its title and frame around the "No results" card in the plot box. It has
    /// no scales, series or legend, so a family never invents a domain for nothing. `headline` is the
    /// legend label font the card's text is set in (`no_results::render`); the filters line, when the
    /// chart has one, is set in the title's subtitle font.
    NoData { empty: Empty, headline: FontStyle },
}

/// What any family says over no rows: the filters that reach the chart and hold a value, as one
/// line (`no_results::context_line`), when it has any. Each family sets it in its own faces.
#[derive(Debug, Clone, PartialEq)]
pub struct Empty {
    pub filters: Option<String>,
}

/// A KPI card's data: the headline in the faces it draws in, its label and its support row.
#[derive(Debug, Clone, PartialEq)]
pub struct Kpi {
    /// The glyph drawn before the headline, in the glyph face; empty for none.
    pub glyph: String,
    /// The glyph is the one a `good` sign draws, which takes the arrow face rather than the glyph's.
    pub arrow: bool,
    /// The ink of the whole headline run (glyph, prefix, number, suffix): a matched rule's value color,
    /// else the tone a `good` sign gives it.
    pub ink: Option<String>,
    /// The weight a matched rule gives the value slot, and the color and weight it gives the label.
    pub value_weight: Option<FontWeightValue>,
    pub label_color: Option<String>,
    pub label_weight: Option<FontWeightValue>,
    /// The weight a matched rule gives the support row and its glyph.
    pub support_weight: Option<FontWeightValue>,
    /// The sign and currency symbol ahead of the number, set in the affix face; empty for none.
    pub prefix: String,
    /// The number, its sign included when there is no prefix for it to move to.
    pub number: String,
    /// The magnitude word or percent sign set beside the number in the affix face; empty for an
    /// exact number.
    pub suffix: String,
    /// The headline as one string, its affixes keeping the gaps the author wrote: what a host that draws no lanes prints.
    pub text: String,
    /// The headline is text, not a number or a date: a card too narrow for it may cut it at a letter.
    pub headline_is_text: bool,
    /// The label text; an empty label is `None`.
    pub label: Option<String>,
    /// The label as authored and filled, before the slot's case transform: what the card's wrapper names the chart.
    pub title: Option<String>,
    pub support: Option<KpiSupport>,
    /// The card's own `style.background` color, when it differs from the board's: painted over the
    /// card and the padding around it.
    pub fill: Option<String>,
    /// Where a click on the card goes.
    pub link: Option<Href>,
    /// How the card's `link` opens; the implied text link always opens as a page.
    pub link_open: LinkOpen,
    /// The color scale on the card's background reads its hinge off the data or palette: the column it reads
    /// and what is wrong, for `WARN-GRADIENT-HINGE-MISMATCH`.
    pub hinge_mismatch: Option<(String, String)>,
    /// The value column, when the query's one row holds NULL there and the card draws the empty state: `WARN-KPI-VALUE-NULL`.
    pub null_value: Option<String>,
}

/// A KPI's support row: a glyph, the support value as one string, and an explainer, each with the
/// ink it paints in.
#[derive(Debug, Clone, PartialEq)]
pub struct KpiSupport {
    pub glyph: String,
    /// The glyph is the one a `good` sign draws, which takes the arrow face rather than the author's.
    pub arrow: bool,
    pub value: String,
    pub explainer: String,
    pub value_fill: String,
    pub glyph_fill: String,
    /// The explainer's ink, the board's secondary text color.
    pub explainer_fill: String,
}

/// A spark_bar: the rows it draws (those within `max_bars`), each with its label and magnitude, the
/// scale they share and how many more rows were cut.
#[derive(Debug, Clone, PartialEq)]
pub struct SparkBar {
    pub rows: Vec<SparkBarRow>,
    /// The largest finite magnitude, or 1 when every magnitude is zero.
    pub max_value: f64,
    /// A negative magnitude anywhere puts every bar on a shared midline.
    pub signed: bool,
    pub more: usize,
    /// The chart's title and subtitle as authored; the engine tests `not title`, so an empty one is none.
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// The host asked for placeholders (`RenderEnv::is_placeholder`): the card draws faded under the overlay.
    pub faded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SparkBarRow {
    pub label: String,
    pub value: f64,
    /// The count text; `None` when the count column is hidden.
    pub count: Option<String>,
}

/// A pie or donut: a wedge per row, in row order, over the canvas its label ink was judged on.
#[derive(Debug, Clone, PartialEq)]
pub struct Pie {
    /// The chart's opaque canvas: the ground the wedge stroke knocks out to and the label ink is
    /// judged on.
    pub canvas: String,
    /// The chart's own background, which its card paints (`ResolvedPieChart.background`).
    pub background: String,
    /// The chart's title as authored; the engine tests `not title`, so an empty one is untitled.
    pub title: Option<String>,
    /// The chart's subtitle as authored, under a title; an empty one is none.
    pub subtitle: Option<String>,
    /// Hole to disk ratio of the wheel.
    pub hole: f64,
    /// The `pattern:` channel's resolved motifs and inks, when the chart authors one.
    pub pattern: Option<ResolvedPattern>,
    pub slices: Vec<PieSlice>,
    /// How the slices' links open.
    pub link_open: LinkOpen,
    /// The variable the chart's link writes from its slices, when it writes one.
    pub link: Option<SetterLink>,
    /// The sum of the slice values.
    pub total: f64,
    /// The donut's center total, when drawn.
    pub center: Option<PieCenter>,
    /// What the data alone allows (`labeled_mode`); whether the box lets it stand is layout's call.
    pub labeled: PieLabeled,
    /// The heading of the table that lists the slices the wheel does not label.
    pub listing_heading: String,
    /// The table of every slice, which stands in for the labels when the box cannot hold them.
    pub full: Listed,
    /// The color column names more categories than a reader can tell apart (`WARN-TOO-MANY-COLOR-CATEGORIES`).
    pub excess_categories: Option<CategoryExcess>,
    pub dominant: Option<Dominant>,
    /// The generated screen-reader summary ([`crate::summary`]); none for a pie with no named slices or fewer than two.
    pub summary: Option<String>,
    /// The color column reads as a magnitude (`vega_infers_quantitative`: its first ten rows are numbers or
    /// bools, nulls aside), which the chart's wrapper flags so hover never recedes a slice.
    pub magnitude_colored: bool,
    /// The chart's own view param and its JSON value, when the board holds one: the chart carries it
    /// (`data-dbt-legend-view`) whether or not it draws a way to change it.
    pub held_view: Option<HeldView>,
    /// The authored `key.legend.position`: where it puts the table of a pie drawn with one.
    pub table_position: TablePosition,
    /// The query returned no row: the card draws "No results" in place of a wheel, and `slices` is empty.
    pub empty: Option<EmptyCard>,
    /// The host asked for placeholders (`RenderEnv::is_placeholder`): a wheel with no table attached draws
    /// faded under the overlay.
    pub faded: bool,
}

/// The authored `key.legend.position` edge and align of a pie (`merge_authored_position`), which place its
/// attached table (`choose_table_placement`, `decide_table_align`); none where the board names none.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TablePosition {
    pub edge: Option<LegendEdge>,
    pub align: Option<LegendAlign>,
}

/// A pie over no rows (`no_results::render`): what any family says, and the face its headline paints
/// in, the pie's walked legend label font.
#[derive(Debug, Clone, PartialEq)]
pub struct EmptyCard {
    pub empty: Empty,
    pub headline: FontStyle,
}

/// A color channel's distinct values past `max(palette length, 8)`, the count a reader can tell apart.
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryExcess {
    pub field: String,
    pub count: usize,
    pub max_categories: usize,
}

/// A pie one slice dominates: that slice holds `share` of the positive total, so the chart conveys a single value.
#[derive(Debug, Clone, PartialEq)]
pub struct Dominant {
    pub field: String,
    pub share: f64,
}

impl Dominant {
    /// `WARN-PIE-DOMINANT-SEGMENT`, anchored on the chart's `type` and naming the theta column.
    pub fn warning(&self, chart_id: &str) -> diagnostic::Diagnostic {
        diagnostic::diag::warn_pie_dominant_segment(chart_id, self.field.as_str(), self.share)
            .at_path(diagnostic::ModelPath(["charts", chart_id, "type"].map(String::from).to_vec()))
            .with_field(self.field.as_str())
    }
}

/// A pie's table, or why it cannot be drawn. A pie drawn with no table never reads it, so the
/// refusal is layout's to raise, only when the size stage chooses the table.
pub type Listed = Result<PieTable, diagnostic::Diagnostic>;

/// `labeled_mode`: how a pie's slices may be labeled, from its shares alone.
#[derive(Debug, Clone, PartialEq)]
pub enum PieLabeled {
    /// Every slice is drawn: the big ones carry their label on the wheel.
    Direct,
    /// A slice is under `INVISIBLE_SLICE_SHARE`: the small slices are listed, under "Too small to
    /// label", in this table.
    Hybrid(Box<Listed>),
    /// No slice clears the label floor: only the table of every slice labels the pie.
    None,
    /// The key is hidden: the bare wheel, whatever the box holds, never a table.
    Bare,
}

/// A pie's attached table (`PieAttachment.table`): swatch, share, name and value columns over the
/// slices it lists, with no header drawn and no widths (layout measures them).
#[derive(Debug, Clone, PartialEq)]
pub struct PieTable {
    pub heading: Option<String>,
    pub table: Table,
    /// Per listed slice, the text the value column is measured at, which
    /// is not the text it prints.
    pub value_widths: Vec<String>,
    /// Per row, the index of the slice it lists.
    pub slices: Vec<usize>,
}

/// A chart's view param and its value as JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldView {
    pub param: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PieSlice {
    pub value: f64,
    pub fill: String,
    /// The palette slot the wedge paints, which a patterned wedge takes its motif from (`category_paint`).
    pub slot: usize,
    /// The slice's category as text, which a board `category_patterns` pin names.
    pub category: String,
    /// The slice's tooltip description: its wedge's and its label's `aria-label`.
    pub aria: String,
    /// The text and ink of its label; none for a slice too small to label.
    pub label: Option<PieLabel>,
    /// The slice's percent alone, which a slice of 2% or more with an on-fill ink shows on its wedge where its label has no room.
    pub short: Option<PieShort>,
    /// Where a click on its wedge or label goes (the center total takes the first slice's).
    pub href: Option<Href>,
    /// What the chart's `style.conditional` rules set on its wedge, over `fill` and the slice style.
    pub patch: SlicePatch,
}

/// The board variable a pie's or a bar's `?name={{ color }}` link, or a plain bar's `?name={{ x }}` link, writes: what layout needs to draw the sticky selection
/// that variable makes (`layout::selected`).
#[derive(Debug, Clone, PartialEq)]
pub struct SetterLink {
    /// The link template, the one law every slice's href and legend entry's href are made by.
    pub template: String,
    /// The variable's held value as a link writes it, `None` when it holds nothing.
    pub held: Option<String>,
    /// The WCAG contrast a receded mark keeps against the canvas; `None` when the theme's hover emphasis
    /// is not visible, so nothing recedes.
    pub recede_contrast: Option<f64>,
    /// The chart's canvas (`#rrggbb`), which a receded mark's paint is mixed toward.
    pub canvas: String,
}

/// The wedge paint a slice's matched `style.conditional` rules set, the later match winning per key
/// (`MarkPatch`); an unset key keeps the static style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlicePatch {
    pub fill: Option<String>,
    pub opacity: Option<f64>,
    pub stroke: Option<String>,
    pub stroke_width: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PieShort {
    pub text: String,
    pub on_fill: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PieLabel {
    pub lines: Vec<String>,
    pub ink: String,
    /// The ink the label takes drawn on its wedge, reading on the wedge's flat fill; none when the label may only
    /// be drawn outside (a donut, a patterned pie, a wedge painted below full opacity, a slice at or under the label floor).
    pub on_fill: Option<String>,
    /// The CSS `font-weight` a matched rule paints the label at, over the label font's.
    pub weight: Option<String>,
    /// While its wedge is hovered, where the x-ray adds the value a default label leaves out: the lines the label shows, and
    /// the hover rows it does not say: the value row, which a box holds where those lines cannot seat, then any tooltip fields.
    pub hovered: Option<(Vec<String>, Vec<String>)>,
}

/// A pie's center total: the formatted sum and its caption, which a pie-typed chart over a board's
/// hole has none of.
#[derive(Debug, Clone, PartialEq)]
pub struct PieCenter {
    pub value: String,
    pub caption: Option<String>,
}

/// A geoshape's base map: the features of its source and the neutral paint they draw with.
#[derive(Debug, Clone)]
pub struct Geoshape {
    /// The chart's opaque canvas.
    pub canvas: String,
    /// The chart's own background, which its card paints.
    pub background: String,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// The neutral fill of every region.
    pub fill: String,
    /// The boundary stroke, none when the theme sets none.
    pub stroke: Option<GeoStroke>,
    pub features: std::sync::Arc<crate::geo_source::Decoded>,
    /// The projection the chart authors, else the one its source registers.
    pub projection: board_model::chart::projection::ProjectionChoice,
    /// The regions a `lookup:` column's rows matched and how each is painted; none for a base map.
    pub choropleth: Option<Choropleth>,
    /// The `color:` channel paints a quantitative value: the card's wrapper says so for the page runtime
    /// (`data-dbt-magnitude-colored`).
    pub magnitude_colored: bool,
    /// The chart's link, which wraps each region of a base map; a choropleth's layers carry none.
    pub href: Option<Href>,
    pub link_open: LinkOpen,
    /// `style.tints`: each region paints the flat tint of its ramp step.
    pub tints: Option<Tints>,
    /// The x-ray's look, where the theme turns it on: each region's value, shown on card hover.
    pub xray: Option<Box<Xray>>,
}

/// A map's `style.tints`: the sequential pattern ramp a region's value steps through, drawn as flat tints.
#[derive(Debug, Clone)]
pub struct Tints {
    pub pattern: PlanePattern,
    /// `no_data_dash` as the `stroke-dasharray` of the outline a region with no value draws in the ramp's ink, with no fill.
    pub no_data_dash: Option<String>,
}

/// What a tinted choropleth's values span, which the ramp's steps divide and the strip key labels.
#[derive(Debug, Clone, PartialEq)]
pub struct TintSpan {
    /// The lowest and highest drawn value; none when no region has a finite one, and then nothing is keyed.
    pub extent: Option<(f64, f64)>,
    pub strip: Option<StripKey>,
}

/// `style.strip_key`: the labels of the strip's two ends, in the value column's datum format, the value's name, which the strip prints
/// after the last end, and the walked legend style whose label face sets them.
#[derive(Debug, Clone, PartialEq)]
pub struct StripKey {
    pub ends: [String; 2],
    pub title: String,
    pub base: LegendStyleBase,
}

/// A point map: circles at longitude and latitude over an optional basemap, with the legends its color and size
/// channels draw.
#[derive(Debug, Clone)]
pub struct PointMap {
    /// The chart's opaque canvas.
    pub canvas: String,
    /// The chart's own background, which its card paints.
    pub background: String,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// The projection the chart authors, else the one its basemap source registers.
    pub projection: board_model::chart::projection::ProjectionChoice,
    pub basemap: Option<Basemap>,
    /// Where the projection is fitted besides the basemap: every coordinate the engine hands Vega-Lite, drawn or not.
    pub fit_points: Vec<(f64, f64)>,
    /// The circles, in draw order.
    pub points: Vec<Point>,
    pub opacity: f64,
    pub link_open: LinkOpen,
    /// The color channel's legend: its symbols, or its color bar.
    pub color_key: Option<MapKey>,
    pub size_key: Option<SizeKey>,
    /// `style.size_key: baseline`: the size key stands as open circles in this ink on one baseline above the map, in place of the
    /// size legend.
    pub baseline_key: Option<String>,
    /// `key.visible`: false hides the color and size legends and the baseline key; `named` sizes still print.
    pub key_visible: bool,
    /// `style.marks.point.halo`: the width of the ring a dot that touches another draws outside its edge, in `land`.
    pub halo: Option<f64>,
    /// `style.basemap.fill`: the land's color. Every dot's ring wears it, or the basemap's tint when one paints the land.
    pub land: String,
    /// `style.named`: how many of the largest circles name their size beside them.
    pub named: usize,
    /// The author asked for `named` (`Placed::asks_labels`), so a name left out is told.
    pub named_asked: bool,
    /// `style.tints`: the ramp whose lightest tint fills the basemap.
    pub tints: Option<PlanePattern>,
    /// What the rows the engine drops warn of.
    pub diagnostics: Vec<Diagnostic>,
    /// The `color:` channel paints a quantitative value: the card's wrapper says so for the page runtime.
    pub magnitude_colored: bool,
    /// The query returned no row: the card says so in place of the map.
    pub empty: Option<EmptyCard>,
    /// The rows of a map that authors one of latitude and longitude: no circle has a place, so the card raises
    /// `ERR-CHART-PAINTED-NO-MARKS` at its width.
    pub no_marks: Option<usize>,
    /// A categorical color channel with more values than a reader tells apart.
    pub excess_categories: Option<CategoryExcess>,
}

/// A point map's background layer: the features of its source and the paint they draw with.
#[derive(Debug, Clone)]
pub struct Basemap {
    pub features: std::sync::Arc<crate::geo_source::Decoded>,
    pub fill: String,
    /// The authored boundary stroke; none draws no stroke.
    pub stroke: Option<String>,
}

/// One circle: where it sits, how big, what paints it and what it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// Longitude and latitude; `None` for a map with no coordinate fields, drawn at the view's center.
    pub at: Option<(f64, f64)>,
    /// Vega's mark `size`: the circle's area; `None` is an `auto` point, which layout sizes by the scatter rule.
    pub area: Option<f64>,
    /// None where the color scale gives the cell no color.
    pub fill: Option<String>,
    /// The mark's hover: its name behind `ROLE_HEADER`, then the values of the channels it encodes.
    pub label: String,
    pub href: Option<Href>,
    pub look: Look,
    /// The `size:` value, or a collapsed pile's count, which ranks the circle for `named`; none without one.
    pub value: Option<f64>,
    /// The value in the `named` format, where the map names its largest circles.
    pub name: Option<String>,
}

/// How a circle is stroked and shaped: the map's own look, or what the conditional rules its row matched set.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub shape: VegaSymbol,
    /// The ring's ink, set only on a circle a rule unfills (its `fill` is then the interior).
    pub stroke: Option<String>,
    pub stroke_width: f64,
    pub opacity: f64,
}

impl Look {
    /// A circle no rule restyles, at the map's own `opacity`.
    pub fn plain(opacity: f64) -> Self {
        Look { shape: VegaSymbol::Circle, stroke: None, stroke_width: 2.0, opacity }
    }
}

/// A point map's size legend: one circle per labeled value, laid out in Vega's own legend faces (`base`).
#[derive(Debug, Clone, PartialEq)]
pub struct SizeKey {
    pub title: String,
    pub labels: Vec<LegendNumeral>,
    /// The mark area each circle draws, bottom of the domain first.
    pub areas: Vec<f64>,
    pub base: LegendStyleBase,
    pub paint: SizePaint,
    pub footnote: Option<SizeFootnote>,
}

/// How a size legend's circles are painted (`legend/encode.ts` `symbols()`).
#[derive(Debug, Clone, PartialEq)]
pub enum SizePaint {
    /// The marks' own constant fill, at their opacity.
    Fill(String),
    /// Black beside a color channel.
    Black,
    /// An unfilled mark: the interior under a ring in `stroke`.
    Ring { interior: String, stroke: String },
}

/// A choropleth over a base map: the regions its rows paint and the color scale that paints them.
#[derive(Debug, Clone)]
pub struct Choropleth {
    /// The values the tints' ramp divides; none without `tints` or over a categorical value.
    pub tint: Option<TintSpan>,
    /// The overlay's regions in source order: a categorical map holds every feature (one no row matched has no
    /// fill), a gradient map the features whose row has a finite value.
    pub regions: Vec<Region>,
    pub coloring: Coloring,
    /// The legend a map draws on the left or right strip; none when the author hid it.
    pub key: Option<MapKey>,
    /// A category value drawn in fill patterns, which tell the categories apart where one ink does not.
    pub pattern: Option<MapPattern>,
    /// The `legend.values` entries the legend dropped for naming no entry (`WARN-LEGEND-VALUES-UNRESOLVED`).
    pub unresolved: Option<Diagnostic>,
    /// A categorical map's text cells past what a reader can tell apart (`WARN-TOO-MANY-COLOR-CATEGORIES`).
    pub excess_categories: Option<Diagnostic>,
}

/// A category map's identity pattern and the pattern slot of each domain entry. A patterned key's fills are domain indexes,
/// which layout paints from the plan.
#[derive(Debug, Clone)]
pub struct MapPattern {
    pub plane: PlanePattern,
    pub slots: Vec<usize>,
    /// `no_data_dash` as the `stroke-dasharray` of the outline a region with no row draws in the pattern's ink.
    pub no_data_dash: Option<String>,
    /// `canvas_borders`: two touching solid regions part with a canvas border.
    pub canvas_borders: bool,
}

/// A choropleth's legend: a categorical map's symbols, or a gradient map's color bar.
#[derive(Debug, Clone)]
pub enum MapKey {
    Symbols(Box<SymbolKey>),
    Gradient(Box<GradientKey>),
}

/// Which way a symbol legend's entries run along its strip.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyRun {
    /// One column down the strip (`decide_legend_direction`: vertical).
    Column,
    /// A row along the strip. `domain` is the whole color domain, which a row too wide for its card wraps its columns
    /// by, whatever the symbol limit keeps (`legend_wrap_columns`).
    Row { domain: Vec<String> },
}

/// A categorical map's symbol legend: its entries over the color domain, the title it draws and the walked
/// style that fonts it. Layout limits the text and lays it out.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolKey {
    /// `(label, fill)` per entry, in domain order.
    pub entries: Vec<(String, String)>,
    /// The `(label, fill)` of the entries past the symbol limit, empty when none fold. The last of `entries` is then the
    /// "+N more" note that stands for them: it draws no swatch, and its hover lists these.
    pub folded: Vec<(String, String)>,
    /// The cased field name; none when the title is hidden.
    pub title: Option<String>,
    pub base: LegendStyleBase,
    /// The edge the strip stands on, where it sits along it and whether it floats (`decide_legend_position`).
    pub placement: Placement,
    pub run: KeyRun,
    /// The swatch ring's ink as the style spells it: a stroke naming `theme.background` is the card's own
    /// `charts.background`, spelled as authored, where the map's regions take the composited canvas.
    pub stroke: Option<String>,
    /// Vega's own legend faces: no `font-style`, a bold title written as the word.
    pub plain: bool,
}

/// A gradient map's color bar: the scale it runs through, the ends it labels in place of the scale's ticks, the title
/// it draws and the walked style that fonts it. Layout sizes the bar to its plot and lays it out.
#[derive(Debug, Clone)]
pub struct GradientKey {
    pub scale: crate::color_scale::ContinuousColor,
    /// The values the bar labels instead of the scale's own ticks: the authored `legend.values`, else the scale's two ends when
    /// the chart authors both bounds or `nice: false`.
    pub ends: Option<Vec<f64>>,
    /// The cased field name; none when the title is hidden.
    pub title: Option<String>,
    pub base: LegendStyleBase,
    /// Vega's own legend faces, as [`SymbolKey::plain`].
    pub plain: bool,
    pub placement: Placement,
    /// The format a number scale's labeled values print in (`column_key_format`); `None` on a dated scale.
    pub format: Option<crate::formats::ResolvedFormat>,
    pub tick: crate::legend::KeyTick,
}

/// How a choropleth is colored.
#[derive(Debug, Clone)]
pub enum Coloring {
    /// A nominal value: each distinct text cell in first-seen order with its fill.
    Categories { domain: Vec<String>, fills: Vec<String> },
    /// A quantitative value: the scale over the matched values.
    Gradient { scale: crate::color_scale::ContinuousColor },
}

/// A feature of a choropleth: its fill, none for a feature no row matched or whose cell is not text, and
/// Vega-Lite's description of the mark.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub feature: usize,
    pub fill: Option<String>,
    /// Under `tints`: the value whose ramp step paints the region, unless a conditional rule set its `fill`.
    pub tint: Option<f64>,
    /// Under a category `pattern`: the region's domain entry, whose pattern paints it unless a conditional rule set its `fill`.
    pub category: Option<usize>,
    pub label: String,
    /// What a `style.conditional` rule sets of this region's stroke, over the map's own: a color alone draws no width, a width alone
    /// the map's color.
    pub stroke: StrokePatch,
    /// The value the x-ray prints in the region; none where the x-ray is off or the map paints categories.
    pub value: Option<String>,
}

/// The stroke color and width a conditional rule sets on one region.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StrokePatch {
    pub color: Option<String>,
    pub width: Option<f64>,
}

/// A geoshape's boundary stroke.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoStroke {
    pub color: String,
    /// `None` is Vega's: no `stroke-width` attribute, and a reach of 1.
    pub width: Option<f64>,
}

/// A table of text, boolean and numeric columns: what each column heads with and each of its cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// In paint order, each with a cell per row; at least one, and at least one row, unless `empty`.
    pub columns: Vec<TableColumn>,
    /// The query returned no row: the table draws "No results" and the filters that reach it in
    /// place of its columns (`table/layout.rs::lay_out_empty`), and `columns` is empty.
    pub empty: Option<Empty>,
    /// The header bands above the column headers, outermost first: a pivot's column-dimension groups, or the
    /// authored `spanners`. Empty for a table that has none.
    pub header_spans: Vec<Vec<HeaderSpan>>,
    /// The links the table's `link:` keys draw; none for a table that authors none.
    pub links: Option<TableLinks>,
    /// The 1-based page the board's `{chart_id}_page` variable names (1 when it holds none), which a paged table opens on
    /// once clamped to its last page.
    pub page: usize,
    /// The host ships the page runtime (`RenderEnv::page_runtime`): the table pools its rows for it. False for the
    /// table a pie attaches, which the engine draws static.
    pub page_runtime: bool,
    /// Each row's role, from the column `row_role` names; a table that names none has only `Value` rows.
    pub row_roles: Vec<RowRole>,
    /// Each row's indent level, from the column `row_level` names; empty for a table that names none.
    pub row_levels: Vec<u32>,
    /// What the chart's own `style:` and its data pin about the faces.
    pub pins: FacePins,
    /// The limit that cut the query's result short, which the pager says: its total reads with a trailing `+`.
    pub truncation: Option<column_types::Truncation>,
    /// The chart's own `style.columns` keys in their authored order and the columns as drawn, where the keys name drawn
    /// columns in another order: `WARN-TABLE-STYLE-COLUMN-ORDER`.
    pub column_order: Option<(Vec<String>, Vec<String>)>,
}

/// The faces' leaves that read off the chart rather than the resolved style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FacePins {
    /// The column defaults' font color names a query column: per-row paint, so the faces' ink is the table font's own.
    pub column_ink: bool,
    /// The body's and the header's font stacks as they paint. The chart's authored leaves merge over the
    /// board's resolved style, which carries the emoji family and the header's family inherited from the board's table font:
    /// an authored family takes no emoji family, and a body family authored alone leaves the header's the board's.
    pub body_family: Option<String>,
    pub header_family: Option<String>,
}

/// A label over a run of adjacent columns of a table's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderSpan {
    pub label: String,
    /// Index of the run's first column in `Table::columns`.
    pub first: usize,
    /// How many columns the run covers.
    pub columns: usize,
}

/// A row's role: `summary` and `total` rows are drawn apart
/// from the value rows (`is_summary_role` holds for both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRole {
    Value,
    Summary,
    Total,
}

impl RowRole {
    /// A summary or a total row.
    pub fn is_summary(self) -> bool {
        self != RowRole::Value
    }
}

/// Where a table's rows and cells link.
#[derive(Debug, Clone, PartialEq)]
pub struct TableLinks {
    /// The chart's `link:`, one entry per row (none for a row a null placeholder drops); `None` when the
    /// chart authors no `link:`.
    pub rows: Option<Vec<Option<RowLink>>>,
    /// A column's own `link:`, by column then row.
    pub cells: Vec<Vec<Option<CellLink>>>,
}

/// A row's link: its target and how it opens, and the `aria-label` its hover band carries.
#[derive(Debug, Clone, PartialEq)]
pub struct RowLink {
    pub link: CellLink,
    pub label: String,
}

/// A link's checked target and how it opens.
#[derive(Debug, Clone, PartialEq)]
pub struct CellLink {
    pub href: Href,
    pub open: LinkOpen,
}

impl Table {
    pub fn rows(&self) -> usize {
        self.columns.first().map_or(0, |column| column.cells.len())
    }
}

/// A column's pinned width: pixels, or (a transposed table's `Metric` column) a percent of the table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnWidth {
    Pixels(f64),
    Percent(f64),
}

impl ColumnWidth {
    /// An authored width string: a plain number pins that many pixels when it is above 0, `N%` that percent when it is
    /// above 0, and an empty string, a `px` suffix (which Python's `float()` cannot read) or a value of 0 or below no width.
    /// Any other text, an infinite number among it (no layout can place one), is the engine's error, worded.
    pub fn parse(text: &str) -> Result<Option<ColumnWidth>, String> {
        let text = text.trim();
        let number = |s: &str| s.trim().parse::<f64>().ok().filter(|n| !n.is_infinite()).ok_or_else(|| format!("table: invalid column width {text:?}"));
        if text.is_empty() {
            return Ok(None);
        }
        if let Some(percent) = text.strip_suffix('%') {
            let percent = number(percent)?;
            return Ok((percent > 0.0).then_some(ColumnWidth::Percent(percent)));
        }
        let suffix = text.len() > 2 && text.is_char_boundary(text.len() - 2) && text[text.len() - 2..].eq_ignore_ascii_case("px");
        if suffix && number(&text[..text.len() - 2]).is_ok() {
            return Ok(None);
        }
        let px = number(text)?;
        Ok((px > 0.0).then_some(ColumnWidth::Pixels(px)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableColumn {
    /// The source column the table draws (`Drawn.name`): the key the engine orders its width allocation by.
    pub key: String,
    pub header: String,
    /// Plain-text explanation of this output column, independent of its cell tooltips.
    pub description: Option<String>,
    pub cells: Vec<TableCell>,
    pub lane: ColumnLane,
    /// `style.columns.<name>.align`; a column that authors none starts its text, and a number column ends it on its lane.
    pub align: CellAlign,
    /// `style.columns.<name>.width`: the column's own width, which the table does not size.
    pub width: Option<ColumnWidth>,
    /// `style.columns.<name>.swatch`: each cell is a color the column paints as a small rounded square
    /// (the cell holds the color as drawn: a hex as written, `transparent` for `none`).
    pub swatch: bool,
    /// `style.columns.<name>.max_width`, which caps what a text column takes of the budget: a percent one is that share of
    /// the budget the columns are allocated in.
    pub max_width: Option<ColumnWidth>,
    /// What paints each cell beside its text, by row.
    pub paint: Vec<CellPaint>,
    /// What the column's `scale` paints over the rows each page draws; none for a column with no scale.
    pub scale: Option<crate::table_conditional::ColumnScale>,
    /// `style.columns.<name>.header_max_lines`; a column that authors none takes the table's
    /// (`layout.rs:header_max_lines`).
    pub header_max_lines: Option<LineLimit>,
    /// `style.columns.<name>.header_link`: the anchor around the header, drawn as authored.
    pub header_link: Option<CellLink>,
    /// What the page runtime sorts and filters the column by; none for a column of a table that never pools.
    pub sort: Option<SortFacts>,
    /// `style.columns.<name>.spark`: each cell draws a miniature chart in place of its text.
    pub spark: Option<Spark>,
    /// `style.columns.<name>.list`: each cell holds a list the column draws one value per line, so the table keeps a gutter
    /// left of its first column for each opening row's chevron, whether or not any cell has a list to open.
    pub list: bool,
    /// The column can paint a glyph: its own `glyph`, or a rule of its own or of the row's that sets one
    /// (`glyph_possible`), which measures every cell's word floor with its glyph run in the body face.
    pub glyphs: bool,
    /// The error the engine raises where it paints each cell (a swatch that is no color, a spark cell its mark cannot
    /// draw), by row; empty when no cell has one. Layout raises the first one it paints, row by row.
    pub flaws: Vec<Option<Diagnostic>>,
    /// The format the column's own style or the table's column defaults name (a text host lists it beside the column's label); none where neither does.
    pub format: Option<String>,
    /// `style.columns.<name>.tooltip`: by row, the hover rows (`ROLE_EXTRA label: value`) the cell adds to its card; a row no
    /// query row filled has none. Empty for a column that authors no tooltip.
    pub tips: Vec<Option<Vec<String>>>,
}

/// One cell's fill and text paint, the column's own `style.columns` paint under the rules that matched it
/// (`resolve_cell_style`, `column_font_lanes`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellPaint {
    /// The cell fill: a hex color as written, or `transparent`; none paints no rect.
    pub background: Option<String>,
    /// The cell text's color, in place of the table's.
    pub ink: Option<String>,
    /// The cell text's CSS `font-weight`.
    pub weight: Option<String>,
    /// The cell text's CSS `font-style`.
    pub slant: Option<String>,
    /// The cell text's CSS `text-decoration`.
    pub decoration: Option<String>,
    /// The text painted before the cell's value.
    pub glyph: Option<String>,
    /// The glyph's own `fill`, in place of the cell's ink.
    pub glyph_color: Option<String>,
    /// A column rule set the fill, which a scale never paints over.
    pub own_background: bool,
    /// A column rule set the ink, which a scale never paints over.
    pub own_ink: bool,
    /// The column authors a font color, so a linked cell with no ink takes the table's, not the link's.
    pub ink_authored: bool,
    /// A folded diverging scale's texture over the fill: its step of the diverging ramp and the color it is drawn in.
    pub texture: Option<(usize, String)>,
}

impl CellPaint {
    /// The paint with a scale's `fill` and `ink` under the column's own rules.
    pub fn scaled(&self, (fill, ink, texture): &crate::table_conditional::ScaledPaint) -> CellPaint {
        let under = |own: bool, scaled: &Option<String>, kept: &Option<String>| if own { kept.clone() } else { scaled.clone().or_else(|| kept.clone()) };
        let texture = if self.own_background { None } else { texture.clone() };
        CellPaint { background: under(self.own_background, fill, &self.background), ink: under(self.own_ink, ink, &self.ink), texture, ..self.clone() }
    }
}

/// A column's sparks: what each row's mark
/// reads of its cell, the colors and scales resolved. The marks' geometry is layout's.
#[derive(Debug, Clone, PartialEq)]
pub struct Spark {
    /// `spark.width` and `spark.height` in pixels; none sizes the mark to its cell.
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// `type: column`, the narrow mark that has a width of its own.
    pub column: bool,
    /// `type: bar` or `bar_normalize`: the column asks for the mark's width (`spark.width`, else the theme's bar width) on top of its padding.
    pub bar: bool,
    /// `spark.value`: the cell's value in its own lane beside the mark.
    pub value_lane: Option<ValueLane>,
    /// One per row; `None` is a cell with no mark, which draws its text (a null, or a `bar` over a non-number).
    pub marks: Vec<Option<SparkMark>>,
}

/// A spark's value lane: the side of the mark it sits on and the gap between them (`SparkConfig.value_lane`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueLane {
    pub right: bool,
    pub gap: f64,
}

/// One cell's mark.
#[derive(Debug, Clone, PartialEq)]
pub enum SparkMark {
    /// `bar` and `bar_normalize`: a horizontal fill of `value` against `max`; `normalize` draws the track under it,
    /// `signed` grows it from the midline of a column holding a negative.
    Bar { value: f64, max: f64, color: String, background: String, radius: f64, normalize: bool, signed: bool },
    /// `column`: one vertical fill.
    Column { value: f64, max: f64, color: String, radius: f64, signed: bool },
    /// `columns`: one bar per element, a missing one NaN.
    Columns { values: Vec<f64>, color: String, negative: Option<String> },
    /// A `line` or `columns` cell over no value: the dashed placeholder.
    Empty,
    /// A `line` or `area` cell over one value.
    Single { color: String },
    Line { values: Vec<f64>, color: String, last_visible: bool, min_max_visible: bool },
    Area { values: Vec<f64>, color: String, fill_opacity: f64, last_visible: bool },
}

/// What the page runtime reads off a column's cells to sort and filter them: the raw values (`table/layout.rs`'s
/// `sort_key`) and, for a column of ISO dates, each cell's day (`table/bind.rs`'s `iso_day`).
#[derive(Debug, Clone, PartialEq)]
pub struct SortFacts {
    pub kind: SortKind,
    /// Each cell's raw value; none for a null, and for a blank cell of a day column.
    pub keys: Vec<Option<String>>,
    /// Each cell's wall day as `YYYY-MM-DD`; empty unless the column is a day column.
    pub days: Vec<Option<String>>,
}

/// How the page runtime's header menu sorts a column (`data-dbt-sort-type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKind {
    Number,
    /// Every non-blank cell is an ISO date or timestamp (`ColMeta.is_day`).
    Date,
    Text,
}

/// Where a column's cells are placed: at its alignment, or in a lane they end at (a number's or a date's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnLane {
    Text,
    /// Its numbers (and nulls) paint in a numeral lane (`ColMeta.is_numeric`).
    Number,
    /// A right-aligned date column (`ColMeta.is_date`): its dates end at one lane edge, in the numeral face, and its nulls
    /// paint apart from the lane.
    Date,
}

impl TableColumn {
    pub fn is_number_lane(&self) -> bool {
        self.lane == ColumnLane::Number
    }

    pub fn is_date_lane(&self) -> bool {
        self.lane == ColumnLane::Date
    }

    pub fn has_lane(&self) -> bool {
        self.lane != ColumnLane::Text
    }

    /// A number column's own `align: left` leaves its lane: each cell is one start-anchored run (a date lane never is).
    pub fn is_left_run(&self) -> bool {
        self.is_number_lane() && self.align == CellAlign::Left
    }
}

/// One table cell. A text cell paints its text at the column's alignment; a null or blank value paints
/// `NULL_DISPLAY` centered whatever the alignment; a number paints in its column's numeral lane; a date
/// paints end-anchored at its column's date lane, in the numeral face.
#[derive(Debug, Clone, PartialEq)]
pub enum TableCell {
    Text(String),
    Null,
    Number(NumberCell),
    Date(String),
    /// A text cell of a column that authors a `format`, or a date of a column with no date lane: it paints in the
    /// numeral face, one run at the column's alignment, and is cut rather than wrapped
    /// (`table/bind.rs`: `wants_tabular_font`).
    Tabular(String),
    /// A null in a column that authors a `format`: the dash paints in the numeral face (`is_numeric_cell`).
    TabularNull,
    /// A `list: true` cell holding values: each paints as text on a line of its own, the row growing to open them. Never
    /// empty: an empty list is a blank `Text`, a null list a `Null`.
    List(Vec<String>),
}

/// A number cut into the lanes it paints in:
/// the prefix (a currency symbol), the digits (with their sign) and the suffix (a unit or magnitude
/// word). Under `symbol_mode: anchors` only the anchor rows paint every symbol.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberCell {
    pub prefix: Option<String>,
    pub number: String,
    pub suffix: Option<String>,
    /// What the width allocation measures the cell as, around its digits (`measured_cell_text`'s `full_prefix` and
    /// `full_suffix`): the unanchored affixes, whitespace kept.
    pub measured_prefix: String,
    pub measured_suffix: String,
    /// The reservation that aligns a trimmed value's decimals with the column's deepest cell.
    pub pad: DecimalPad,
    /// The raw value as the engine's `data-value` prints it (a float's Rust `{:?}`, an int's digits).
    pub value: String,
    /// The suffix is a magnitude word, which sits `SUFFIX_GAP` off the digits (a unit touches them).
    pub magnitude_suffix: bool,
    /// Under `symbol_mode: anchors`, the (prefix, suffix) the cell paints as a row that is not an anchor and as one
    /// (`Cell::by_anchor`): a pooled row can land on either, so the page runtime shows the variant its slot names.
    pub by_anchor: Option<Box<[Affixes; 2]>>,
    /// A shared-scale cell's (prefix, suffix) as the fit cascade reads it (`Cell::fit_affixes`, `unpadded_cell_text`): the
    /// painted lanes, anchored under `symbol_mode: anchors`, where the width demand reads the unanchored ones.
    pub fit_affixes: Option<(String, String)>,
}

/// A number's (prefix, suffix) as one row paints them.
pub type Affixes = (Option<String>, Option<String>);

/// A trimmed number's trailing reservation (`decimal_reservation_pad`): the digits and the
/// decimal mark it lacks beside the column's deepest cell. The units are measured from the numeral face at
/// layout (`compose_decimal_units`), which bind cannot measure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecimalPad {
    /// `missing_len`: the characters the trim removed, the mark included.
    pub missing: usize,
    /// `has_dot`: the decimal mark survived the trim.
    pub dot_kept: bool,
}

impl NumberCell {
    /// The cell as an anchor row paints it (`symbol_mode: anchors` paints a currency prefix and a unit suffix on the
    /// first value's row only, and the engine's pages each anchor on their own first).
    pub fn anchored(&self) -> NumberCell {
        // Only `symbol_mode: anchors` cells carry both paints; any other cell paints every symbol on every row.
        let Some([_, (prefix, suffix)]) = self.by_anchor.as_deref().cloned() else { return self.clone() };
        NumberCell { prefix, suffix, ..self.clone() }
    }

    /// `measured_cell_text`'s string around digits `number` (padded or not).
    pub fn measured_around(&self, number: &str) -> String {
        format!("{}{number}{}", self.measured_prefix, self.measured_suffix)
    }
}

impl TableCell {
    /// The cell's text without its pad, or the null dash: what the fit cascade measures (`unpadded_cell_text`),
    /// a text cell paints, and a swatch cell fills with. A list cell's values are joined by `LINE_SEP`, which a measure
    /// reads as its widest.
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            TableCell::Text(text) | TableCell::Date(text) | TableCell::Tabular(text) => text.as_str().into(),
            TableCell::Null | TableCell::TabularNull => d3rs::native::NULL_DISPLAY.into(),
            TableCell::Number(NumberCell { fit_affixes: Some((prefix, suffix)), number, .. }) => format!("{prefix}{number}{suffix}").into(),
            TableCell::Number(n) => n.measured_around(&n.number).into(),
            TableCell::List(items) => items.join(&d3rs::native::LINE_SEP.to_string()).into(),
        }
    }
}

/// A callout card's text, as authored markdown.
#[derive(Debug, Clone, PartialEq)]
pub struct Callout {
    /// The title; an empty title is `None`.
    pub title: Option<String>,
    pub message: String,
    /// The sign the chart's own `tone` asks for: a theme's tone draws none.
    pub sign: Option<CalloutSign>,
    /// The markdown as authored, before its templates filled: a project image path the template builds is the engine's error
    /// (`check_images_written_out`), which only layout's markdown parse can decide.
    pub authored: AuthoredText,
}

/// The tone a callout's author marked it with that draws a sign before its first text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutSign {
    Warning,
    Info,
    Negative,
}

/// A callout's text before its templates filled.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthoredText {
    pub title: Option<String>,
    pub message: String,
}

/// A custom chart: what its template renders from (`template::Chart`) and the rows it reads, the
/// resolved chart less the facts only layout can decide (the
/// width-tiered title font and style, padding, and the chart's authored `aspect_ratio` and heights,
/// which come from the style and `slot.chart` as a KPI's do).
#[derive(Debug, Clone)]
pub struct Custom {
    /// The chart's `Chart.id`.
    pub id: String,
    /// The chart-root `link:` as authored (a template that may name channels) and how it opens.
    pub link: Option<CustomLink>,
    /// The template's name, or `inline svg:`.
    pub template_name: String,
    pub template_source: String,
    /// Each declared channel to its column (a list for a `multiple` one) or `null`.
    pub channels: IndexMap<String, serde_json::Value>,
    /// Each declared option, header defaults filled, color tokens resolved.
    pub options: IndexMap<String, serde_json::Value>,
    /// The options that name query columns.
    pub column_options: Vec<String>,
    /// Every returned column to the number format a built-in chart would print it with.
    pub column_formats: BTreeMap<String, ResolvedFormat>,
    /// The board's category color pins: column to value to color.
    pub category_pins: BTreeMap<String, BTreeMap<String, String>>,
    /// The color the board's category plan paints each value of each column it seats, in this chart's palette.
    pub board_colors: BTreeMap<String, BTreeMap<String, String>>,
    /// The scope's categorical palette.
    pub palette: Vec<String>,
    /// The pattern a theme that binds `palettes.fill_category` tells series apart by, as bars do; `pattern_for` paints
    /// with it. None where hue tells them apart.
    pub pattern: Option<crate::pattern::ResolvedPattern>,
    /// The chart's opaque composited canvas, which `label_ink` reads against.
    pub canvas: String,
    /// The card fill the chart's marks root paints.
    pub card: CardFill,
    /// The template's `style`: the cascaded style as plain data.
    pub style: serde_json::Value,
    /// The chart's query result, which the template reads as `rows`.
    pub rows: column_types::SharedRows,
}

/// A chart-root `link:`: the template as authored and how it opens.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomLink {
    pub template: String,
    pub open: board_model::primitives::LinkOpen,
}

/// Execute error, bind refusal or no data: the card's text is the diagnostic's message.
#[derive(Debug, Clone)]
pub struct Failure {
    /// The chart the error belongs to.
    pub chart: ChartId,
    pub diagnostic: Diagnostic,
    /// A table whose error only the draw raises: the engine hugs its slot to the table's natural width before the card, so the
    /// bound table (without the failing cell, link or color) rides with the failure (`slot::table_hug`).
    pub table: Option<Box<Table>>,
}

/// The bar orientation law's verdict (RL §1d); every other family is vertical.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orient {
    Vertical,
    Horizontal,
}

/// The x axis a cartesian chart draws, as its bind decided it (`resolve_filled_x`'s verdict over the rows the gap fill
/// leaves): the scale type, the calendar grain after the gap fill, and whether the fill ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XVerdict {
    /// `temporal`, `quantitative`, `ordinal` or `nominal`.
    pub vl_type: &'static str,
    pub time_unit: Option<&'static str>,
    pub gap_filled: bool,
    /// The gap fill returned its own rows: the scaffold when `gap_filled`, else the same rows sorted and with their x cells
    /// canonicalized (a continuous time scale under `fill: null`).
    pub rows_rewritten: bool,
}

/// A bar's measure axis as resolve bakes it where that differs from the plane's own pins.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum YBaked {
    #[default]
    Plane,
    /// A normalized stack: the unit domain stands as authored, and nothing else is baked.
    Normalized,
    /// A bar torn at an outlier: the break tops the axis (a stack's, its flush top), `domain_min` is the plan's, the authored
    /// domain is the author's own, and the floor rung reads zero.
    Torn {
        break_value: f64,
        domain_min: Option<f64>,
        authored: Option<(f64, f64)>,
        stacked: bool,
    },
}

/// A measure axis's pins as the bind baked them: everything `effective_measure_domain` reads of the axis, but the data extent.
#[derive(Debug, Clone, PartialEq)]
pub struct YAxis {
    /// `linear`, `log`, `pow`, `sqrt` or `symlog`.
    pub continuous_scale: &'static str,
    /// The authored numeric `scale.continuous.domain`, in authored order.
    pub authored_domain: Option<(f64, f64)>,
    pub domain_min: Option<f64>,
    pub domain_max: Option<f64>,
    /// A zero stack's top flush with its tallest total: a bar's `stacked_domain_max`, which resolve keeps beside `axis_y.domain_max`.
    pub stacked_domain_max: Option<f64>,
    pub zero_anchored: bool,
    /// The `domainMin` a zero-anchored axis pins (`zero_anchor_pinned_floor`): the baked ladder's lowest rung, none for an authored `scale.values`.
    pub pinned_floor: Option<f64>,
}

/// What a host reads of a chart's bind beside its picture, per chart (`Report::chart_exports`): the facts it judges
/// the chart by that only the bind decides.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Export {
    /// The first panel's measure axis as the ladder baked it; `None` for a chart whose measure axis is no value scale.
    pub y_axis: Option<YAxis>,
    /// The smart-zero law abstained on the axis's values (`zero::abstains`): resolve then bakes no `zero` flag, though the verdict still anchors.
    pub y_zero_unbaked: bool,
    /// The zero verdict the measure axis was built with; a stack's domain carries its own `Anchored` instead. `None` for a bar, whose domain's is the verdict.
    pub y_zero: Option<Zero>,
    /// Where resolve bakes a bar's measure axis other than the bound plane draws it.
    pub y_axis_baked: YBaked,
    /// The baked `marks.line.connect`; `None` for a family with no line mark.
    pub line_mark_connect: Option<bool>,
    /// The chart piles several series (an area with a stack mode and a `color:` or a list `y:`): a missing row draws as zero.
    pub stacks_series: bool,
    /// The plane draws its categories down the y axis (a horizontal bar): its x scale is the measure.
    pub horizontal: bool,
    /// The small-multiples partition axes the rows split on (`PartitionAxis`): the facet field and the canonical form of each value its
    /// rows hold, in panel order; empty without `multiples:`.
    pub panel_axes: Vec<PanelAxis>,
}

/// One small-multiples partition axis: a facet field and the canonical strings of its distinct values, in panel order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelAxis {
    pub field: String,
    pub values: Vec<String>,
}

/// The six cartesian families' shared frame: scales, panels, the one series list and the
/// mark layers drawn over them.
#[derive(Debug, Clone)]
pub struct Plane {
    export: Export,
    orient: Orient,
    x: Scale,
    panel_x: Vec<Scale>,
    cell_axes: bool,
    y: Vec<Scale>,
    panels: Panels,
    series: Vec<Series>,
    layers: Vec<MarkLayer>,
    naming: Naming,
    legends: Vec<Legend>,
    retired_legends: Vec<Legend>,
    strip_names_series: bool,
    support: Option<SupportStrip>,
    baselines: Baselines,
    axis_styles: AxisStyles,
    mark_style: MarkStyle,
    diagnostics: Vec<Diagnostic>,
    annotations: Vec<Vec<Annotation>>,
    gradient: Option<GradientKey>,
    magnitude_colored: bool,
    layer_gradients: Vec<LayerGradient>,
    pattern: Option<PlanePattern>,
    rows: usize,
    /// The context the plot was bound under: its weekly buckets, ticks and labels stand on its week start, and layout
    /// draws and prints under it.
    context: Context,
    view: Option<Box<PlaneView>>,
    held: Option<HeldView>,
    /// The width a one-panel plot takes in a card that leaves it none (a grid's is [`Grid::view`]); unset where the family never asks.
    view_width: Option<ViewWidth>,
    /// `charts.preferred_width`: the width the engine's resolver reads its width tier off where the card leaves the plot none.
    preferred_width: f64,
    tiny: Option<Box<Result<Plane, Diagnostic>>>,
    /// The plane as it draws a horizontal bar's names above their bars, and the largest share of the card's width the names may take
    /// beside the bars (`style.charts.bar.labels_above.max_share`) before layout draws it.
    names_above: Option<Box<(f64, Result<Plane, Diagnostic>)>>,
    wide: Option<Diagnostic>,
    summary: Option<String>,
    direct: DirectPlacement,
    attempt: Option<Box<Result<Plane, Diagnostic>>>,
    names_in_plot: Option<InPlotNames>,
    /// `key.direct.overlay_x`: the x each named series prefers its name at inside the plot, by series name.
    overlay_x: Vec<(String, AnnotationAnchor)>,
    /// The series a key lists beside the plot (`with_key`): the plot names none of them.
    keyed: Vec<String>,
    /// The stroke styles of the theme's line palette (`palettes.line_category`), in slot order, when the plane draws its lines in them;
    /// empty otherwise. Layout picks each series' slot.
    line_palette: Vec<board_model::palette::LineStyle>,
    /// `style.frame: range`: each axis a line from its least to its greatest value, with an end label, and the y title above the plot.
    frame: Option<Box<RangeFrame>>,
}

/// What the x-ray says of one framed point under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePoint {
    /// Its x and y in full, as printed on the frame lines.
    pub x: String,
    pub y: String,
    /// The rest of its hover (series, `tooltip:` fields), as a mark's `aria-label` spells it: empty when the frame says it all.
    pub unsaid: String,
}

/// What a range-framed scatter draws beyond its [`Plane`]: where each axis' frame stands and what its two ends say.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeFrame {
    pub x: FrameEnds,
    pub y: FrameEnds,
    /// The canvas-colored ring around every point: its width past the symbol.
    pub halo: f64,
    /// Several series draw an open glyph each, the one `series_symbols` gives their palette slot, in [`Plane::series`] order;
    /// one series draws solid circles and holds none.
    pub symbols: Vec<board_model::style::scatter::ScatterSeriesSymbol>,
    /// The key above the plot that names the series by their glyphs; `None` for one series or a hidden legend.
    pub key: Option<FrameKey>,
    /// The authored cap on a key name's width, which a wider name is refused for.
    pub key_max_width: Option<f64>,
    /// Each point's hover, in the layer's datum order. Empty where the x-ray is off or nothing is hovered (a static render).
    pub points: Vec<FramePoint>,
    /// The x-ray's scale on the x and y frames. Empty where the x-ray is off.
    pub scale: (FrameTicks, FrameTicks),
    /// The face the frame names each point beside it in, drawing no key: a chart whose series hold one point each, laid out
    /// so only where every name finds a clear seat (`Plane::overlay_attempt`).
    pub names: Option<Face>,
}

/// A frame's x-ray scale: each tick's value and its text, spelled as the frame spells its ends.
pub type FrameTicks = Vec<(f64, String)>;

/// A range frame's key: one row of glyph and name, left aligned over the y title.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameKey {
    /// The entries' series (an index into [`Plane::series`]) and names, in the legend's order.
    pub entries: Vec<(usize, String)>,
    /// The face the names paint in.
    pub face: Face,
}

/// One framed axis: its scale's domain (`nice` over the values, joined to zero), the extent of the values it frames, and the
/// text at the extent's two ends.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameEnds {
    pub domain: (f64, f64),
    pub extent: (f64, f64),
    pub labels: [String; 2],
    /// The rules behind the domain's ends; the frame draws no ladder.
    pub decided: crate::plot::domain::Decided,
}

/// Where a line's or area's direct names go (`direct_placement`): beside the plot, inside it, or inside it only where every
/// name finds a clear spot (`auto`, which the engine decides by laying the plot out with the names inside it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectPlacement {
    End,
    Overlay,
    Auto,
}

/// What the board's view of a plot's legend adds to it: the param it holds, and the plot as it draws with no view,
/// whose plot box the viewed one keeps (`unviewed` is `None` where the view hides no row).
#[derive(Debug, Clone)]
pub struct PlaneView {
    pub held: HeldView,
    pub unviewed: Option<Plane>,
    /// The plot is being laid out inside the unviewed twin's box ([`Plane::viewed_alone`]): the twin stays, for what the view
    /// leaves where the whole chart draws it, and the layout does not pin to it again.
    pub pinned: bool,
}

/// A plot's `pattern:` channel as resolved, and the opaque canvas a `background` ground lies on.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanePattern {
    pub resolved: ResolvedPattern,
    pub canvas: String,
    /// A single-series bar's pattern, by dataset row: where the row's bar stands on the scale, the same for every row of one x. Empty where a `color:` splits the series; `None` for a row that draws no bar.
    pub rows: Vec<Option<PatternAt>>,
}

/// Where a single-series bar's pattern stands on its scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PatternAt {
    /// The motif of category slot `slot` of the `count` categories.
    Slot { slot: usize, count: usize },
    /// The ramp step of `value` over the pattern field's extent `lo..=hi`.
    Ramp { value: f64, lo: f64, hi: f64 },
}

/// A [`Plane`] before its invariants are checked.
#[derive(Debug)]
pub struct PlaneParts {
    pub orient: Orient,
    pub x: Scale,
    /// Each panel's own band scale where the panels narrow their position axis to the categories they hold, in panel
    /// order; empty where every panel reads `x`.
    pub panel_x: Vec<Scale>,
    /// Each panel draws its own category axis in its cell although its band may hold every category: the engine narrows over the
    /// rows it draws, and a row with no number keeps its category in its panel's band.
    pub cell_axes: bool,
    /// `y[0]` is the shared measure scale; more only for pinned layer axes.
    pub y: Vec<Scale>,
    pub panels: Panels,
    pub series: Vec<Series>,
    /// Base layer first, then authored order: paint order.
    pub layers: Vec<MarkLayer>,
    pub naming: Naming,
    pub legends: Vec<Legend>,
    /// The series legend bind dropped for a strip whose rows name the series: the plot draws it again when that strip is hidden.
    pub retired_legends: Vec<Legend>,
    /// Bind retired or dropped the series legend because the support strip's rows name the series: layout draws no strip of its own.
    pub strip_names_series: bool,
    pub support: Option<SupportStrip>,
    pub baselines: Baselines,
    pub axis_styles: AxisStyles,
    pub mark_style: MarkStyle,
    /// The warnings the chart's own style raises, read off the ladders its bind walked.
    pub diagnostics: Vec<Diagnostic>,
    /// The annotations each panel draws over its marks, baked, in panel order; empty where the chart has none.
    pub annotations: Vec<Vec<Annotation>>,
    /// The color bar of a continuous `color:` whose legend is drawn, in place of a symbol legend.
    pub gradient: Option<GradientKey>,
    /// The `color:` channel paints a quantitative value, whether or not its color bar is drawn: the card's wrapper says so
    /// for the page runtime (`data-dbt-magnitude-colored`).
    pub magnitude_colored: bool,
    /// The legends of the layers colored by a number, one per layer in layer order.
    pub layer_gradients: Vec<LayerGradient>,
    /// The chart's `pattern:` channel, which a series paints its motif from.
    pub pattern: Option<PlanePattern>,
    /// How many rows the query returned: what the engine's `ERR-CHART-PAINTED-NO-MARKS` reports, whichever of them are drawn.
    pub rows: usize,
    /// The board's view of the plot's legend, when it holds one.
    pub view: Option<Box<PlaneView>>,
    /// The view the board holds on a plot that draws no view of it (`view` is `None`): the chart still carries its param and value.
    pub held: Option<HeldView>,
}

impl Plane {
    /// The annotations the plot's panels draw, each tagged with the panel it draws on (a computed anchor reads that panel's rows
    /// alone); every panel is handed the same list.
    pub fn annotations(&self, panel: usize) -> &[Annotation] {
        self.annotations.get(panel).map_or(&[], Vec::as_slice)
    }

    /// The warnings the chart's own style raised at its bind.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// How many rows the query returned.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The context the plot was bound under; its week start is the day (0 = Sunday) this plot's weeks start on.
    pub fn context(&self) -> &Context {
        &self.context
    }

    /// Every layer reads a scale in `y`, holds one datum list per panel, and every datum
    /// names a series and sits, at finite numbers, where the x scale can place it; the rail and top legend name
    /// series the plot holds. A plot with no datum is [`Cartesian::NoData`], not a `Plane`, and every
    /// panel is drawn in by some layer. A row whose value is null is still a datum (`defined:
    /// false`): "empty" means no rows.
    pub fn new(context: &Context, parts: PlaneParts) -> Result<Self, Invalid> {
        let PlaneParts {
            orient,
            x,
            panel_x,
            cell_axes,
            y,
            panels,
            series,
            layers,
            naming,
            legends,
            retired_legends,
            strip_names_series,
            support,
            baselines,
            axis_styles,
            mark_style,
            diagnostics,
            annotations,
            gradient,
            magnitude_colored,
            layer_gradients,
            pattern,
            rows,
            view,
            held,
        } = parts;
        if y.is_empty() {
            return Err(Invalid::NoMeasureScale);
        }
        if axis_styles.y.len() != y.len() {
            return Err(Invalid::AxisStyles { styles: axis_styles.y.len(), scales: y.len() });
        }
        let panel_count = panels.count();
        if matches!(&panels, Panels::Grid(grid) if grid.y() != Sharing::Shared) && (y.len() != panel_count) {
            return Err(Invalid::PanelScales { scales: y.len(), panels: panel_count, layers: layers.len() });
        }
        if !panel_x.is_empty() && (panel_x.len() != panel_count || !panel_x.iter().all(|scale| matches!(scale.kind, ScaleKind::Band(_)))) {
            return Err(Invalid::PanelBands { scales: panel_x.len(), panels: panel_count });
        }
        if !annotations.is_empty() && annotations.len() != panel_count {
            return Err(Invalid::PanelAnnotations { lists: annotations.len(), panels: panel_count });
        }
        // The engine hands every panel one list: each panel's computed annotations, then the literal ones once (in
        // panel order), so what a rule's hover names (the first annotation of its index) is the first panel's.
        let annotations: Vec<Vec<Annotation>> = {
            let shared: Vec<Annotation> = annotations.iter().enumerate().flat_map(|(at, own)| own.iter().filter(move |ann| ann.panel.is_some() || at == 0)).cloned().collect();
            annotations.iter().map(|_| shared.clone()).collect()
        };
        for (layer, mark_layer) in layers.iter().enumerate() {
            if mark_layer.y_scale >= y.len() {
                return Err(Invalid::LayerYScale {
                    layer,
                    y_scale: mark_layer.y_scale,
                    scales: y.len(),
                });
            }
            if matches!(mark_layer.mark, Mark::Points { .. }) && mark_style.points.is_none() {
                return Err(Invalid::PointsUnstyled { layer });
            }
            if matches!(mark_layer.mark, Mark::Bars) && mark_style.bars.is_none() {
                return Err(Invalid::BarsUnstyled { layer });
            }
            if matches!(mark_layer.mark, Mark::Bins) && mark_style.bins.is_none() {
                return Err(Invalid::BinsUnstyled { layer });
            }
            if mark_layer.panels.len() != panel_count {
                return Err(Invalid::LayerPanels {
                    layer,
                    expected: panel_count,
                    got: mark_layer.panels.len(),
                });
            }
            for (index, (panel, datum)) in mark_layer.panels.iter().enumerate().flat_map(|(panel, datums)| datums.iter().map(move |datum| (panel, datum))).enumerate() {
                let x_finite = match datum.x {
                    Pos::Num(x) => x.is_finite(),
                    Pos::Span(start, end) => start.is_finite() && end.is_finite(),
                    _ => true,
                };
                if !(x_finite && datum.y0.is_finite() && datum.y1.is_finite()) {
                    return Err(Invalid::NonFinite { layer, datum: index });
                }
                if datum.series >= series.len() {
                    return Err(Invalid::DatumSeries {
                        layer,
                        series: datum.series,
                        series_len: series.len(),
                    });
                }
                panel_x.get(panel).unwrap_or(&x).kind.place(&datum.x, layer)?;
                // A panel that owns its measure scale reads the one at its own index.
                let own = matches!(&panels, Panels::Grid(grid) if grid.y() != Sharing::Shared);
                if let ScaleKind::Point { domain, .. } = &y[if own { panel } else { mark_layer.y_scale }].kind {
                    let slot = datum.y1;
                    if slot.fract() != 0.0 || slot < 0.0 || slot >= domain.keys.len() as f64 {
                        return Err(Invalid::PosOutside { layer, index: slot as usize, len: domain.keys.len() });
                    }
                }
            }
        }
        // A scale no datum feeds has no value to place: the plot is its empty axes alone.
        let unfed = matches!(&x.kind, ScaleKind::NoNumbers) || matches!(&x.kind, ScaleKind::Point { domain, .. } if domain.keys().is_empty());
        // A bar or a scatter a held legend view leaves no row keeps its axes.
        let bars = layers.iter().any(|layer| matches!(layer.mark, Mark::Bars | Mark::Points { .. }));
        if !unfed && !bars && layers.iter().all(|layer| layer.panels.iter().all(Vec::is_empty)) {
            return Err(Invalid::EmptyPlot);
        }
        // A scatter's panel whose rows draw no point is an empty cell; a bar's panel whose rows hold
        // no date or number keeps its header and the shared axes with no bar (`Mark::Bars`); no other mark has one.
        let points = layers.iter().any(|layer| matches!(layer.mark, Mark::Points { .. } | Mark::Bars));
        if let Some(panel) = (0..panel_count).filter(|_| !unfed && !points).find(|panel| layers.iter().all(|layer| layer.panels[*panel].is_empty())) {
            return Err(Invalid::EmptyPanel { panel });
        }
        let in_legends = legends.iter().flat_map(|legend| &legend.entries);
        let named = naming.entries.iter().chain(in_legends).map(|entry| entry.series).chain(
            naming
                .rail
                .iter()
                .flat_map(|rail| rail.ends.iter().chain(&rail.early).map(|end| end.series)),
        );
        if let Some(outside) = named.into_iter().find(|index| *index >= series.len()) {
            return Err(Invalid::NamingSeries {
                series: outside,
                series_len: series.len(),
            });
        }
        for (layer, drawn) in layers.iter().enumerate() {
            if let Mark::Lines(LineStyle { dash: Dash::PerSeries(lists), .. }) = &drawn.mark {
                if lists.len() != series.len() {
                    return Err(Invalid::SeriesDashes { layer, dashes: lists.len(), series_len: series.len() });
                }
            }
        }
        for (layer, drawn) in layers.iter().enumerate() {
            let Mark::Points { size: Some(size), .. } = &drawn.mark else { continue };
            let (lo, hi) = size.domain.bounds();
            // A `linear` or `sqrt` domain holds zero by construction ([`SizeDomain::of`]).
            if size.style.r#type == SizeScaleType::Log && !(0.0 < lo && lo <= hi) {
                return Err(Invalid::SizeDomain { layer });
            }
            if let Some(datum) = drawn.panels.iter().flatten().find(|datum| !size.by_row.contains_key(&datum.row.0)) {
                return Err(Invalid::SizeRow { layer, row: datum.row.0 });
            }
        }
        for (layer, drawn) in layers.iter().enumerate() {
            let Mark::Points { shape: Shape::Channel(shapes), .. } = &drawn.mark else { continue };
            let row_of = |datum: &Datum| shapes.by_row.get(&datum.row.0).filter(|category| **category < shapes.domain.len());
            if let Some(datum) = drawn.panels.iter().flatten().find(|datum| row_of(datum).is_none()) {
                return Err(Invalid::ShapeRow { layer, row: datum.row.0 });
            }
        }
        for (legend, entry) in legends.iter().enumerate() {
            let Some(toggle) = &entry.toggle else { continue };
            let named = toggle.keys.len() == entry.entries.len() && toggle.keys.iter().all(|key| toggle.domain.contains(key));
            if !named || (toggle.domain.len() < 2 && toggle.declared.is_none()) {
                return Err(Invalid::LegendToggle { legend });
            }
        }
        Ok(Self {
            orient,
            x,
            panel_x,
            cell_axes,
            y,
            panels,
            series,
            layers,
            naming,
            legends,
            retired_legends,
            strip_names_series,
            support,
            baselines,
            axis_styles,
            mark_style,
            diagnostics,
            annotations,
            gradient,
            magnitude_colored,
            layer_gradients,
            pattern,
            rows,
            context: context.clone(),
            view,
            held,
            view_width: None,
            preferred_width: 0.0,
            tiny: None,
            names_above: None,
            wide: None,
            summary: None,
            export: Export::default(),
            direct: DirectPlacement::End,
            attempt: None,
            names_in_plot: None,
            overlay_x: Vec::new(),
            keyed: Vec::new(),
            line_palette: Vec::new(),
            frame: None,
        })
    }

    /// The plane carrying its generated screen-reader summary ([`crate::summary`]).
    pub fn with_summary(self, summary: Option<String>) -> Self {
        Plane { summary, ..self }
    }

    pub fn summary(&self) -> Option<&str> {
        self.summary.as_deref()
    }

    /// The plane carrying what its bind decided for the host ([`Export`]).
    pub fn with_export(self, export: Export) -> Self {
        Plane {
            export: Export {
                horizontal: self.orient == Orient::Horizontal,
                ..export
            },
            ..self
        }
    }

    /// What the bind decided for the host.
    pub fn export(&self) -> &Export {
        &self.export
    }

    /// The first panel's measure axis ([`YAxis`]); a value scale only. A bar never bakes `zero` (resolve decides it there), so only an authored `zero: true` reads anchored on one.
    pub fn y_axis(&self) -> Option<YAxis> {
        let ScaleKind::Linear(axis) = &self.y.first()?.kind else {
            return None;
        };
        let domain = &axis.domain;
        let authored = domain.authored.as_ref().map(|authored| {
            let (lo, hi) = (authored.extent.lo(), authored.extent.hi());
            if authored.reversed {
                (hi, lo)
            } else {
                (lo, hi)
            }
        });
        let pinned_floor = match &domain.ladder {
            Ladder::Fixed(ladder) => ladder.rungs().first().map(|rung| rung.value),
            _ => None,
        };
        let pinned_floor = if self.panels_own_scales() {
            None
        } else {
            pinned_floor
        };
        let verdict = self.export.y_zero.unwrap_or(domain.zero);
        let mut y = YAxis {
            continuous_scale: domain.scale.name(),
            authored_domain: authored,
            domain_min: domain
                .min
                .filter(|pin| pin.reason == PinReason::Headroom)
                .map(|pin| pin.value),
            domain_max: domain
                .max
                .filter(|pin| pin.reason != PinReason::FlushTop)
                .map(|pin| pin.value),
            stacked_domain_max: domain
                .max
                .filter(|pin| pin.reason == PinReason::FlushTop)
                .map(|pin| pin.value),
            zero_anchored: matches!(verdict, Zero::Pinned(true))
                || (verdict == Zero::Anchored
                    && self.mark_style.bars.is_none()
                    && !self.export.y_zero_unbaked),
            pinned_floor,
        };
        match self.export.y_axis_baked {
            YBaked::Plane => {}
            YBaked::Normalized => {
                y = YAxis {
                    authored_domain: Some((0.0, 1.0)),
                    domain_min: None,
                    domain_max: None,
                    stacked_domain_max: None,
                    pinned_floor: None,
                    ..y
                }
            }
            YBaked::Torn {
                break_value,
                domain_min,
                authored,
                stacked,
            } => {
                y = YAxis {
                    authored_domain: authored,
                    domain_min,
                    domain_max: (!stacked).then_some(break_value),
                    stacked_domain_max: stacked.then_some(break_value),
                    pinned_floor: Some(0.0),
                    ..y
                }
            }
        }
        Some(y)
    }

    /// The plane drawn as a range frame.
    pub fn with_frame(self, frame: RangeFrame) -> Self {
        Plane { frame: Some(Box::new(frame)), ..self }
    }

    pub fn frame(&self) -> Option<&RangeFrame> {
        self.frame.as_deref()
    }

    /// Where the plane's direct names go and, for `auto`, the plane as it draws with them inside the plot (`overlay_attempt`):
    /// its rail gone, its last values labeled, or what refuses it.
    pub fn with_direct(self, direct: DirectPlacement, attempt: Option<Result<Plane, Diagnostic>>) -> Self {
        Plane { direct, attempt: attempt.map(Box::new), ..self }
    }

    /// The plane with `found` raised beside the warnings its bind raised.
    pub fn with_diagnostics(mut self, found: impl IntoIterator<Item = Diagnostic>) -> Self {
        self.diagnostics.extend(found);
        self
    }

    /// The plane drawing its lines in `styles`, a line palette's strokes in slot order.
    pub fn with_line_palette(self, styles: Vec<board_model::palette::LineStyle>) -> Self {
        Plane { line_palette: styles, ..self }
    }

    /// The plane with the width its plot takes where the card leaves it none.
    pub fn with_view_width(self, view_width: ViewWidth, preferred_width: f64) -> Self {
        Plane { view_width: Some(view_width), preferred_width, ..self }
    }

    /// The width the plot takes where the card leaves it none: the grid's, or the one a single-panel line set.
    pub fn view_width(&self) -> Option<ViewWidth> {
        match &self.panels {
            Panels::Grid(grid) => Some(grid.view()),
            Panels::Single => self.view_width,
        }
    }

    /// The width a card of `card` px leaves the plot to be sized at: the card's, or the theme's view width where the card leaves a
    /// line none (a railed one's rail concat keeps its `uncorrected_w` with no target, `rail_concat`).
    pub fn sized_width(&self, card: f64) -> f64 {
        match self.view_width().and_then(|view| view.width) {
            Some(view) if card <= 0.0 => view,
            _ => card,
        }
    }

    /// The width a card of `card` px takes its width tier from: the card's, or `charts.preferred_width` where the card leaves a
    /// plot none (`effective_width`).
    pub fn tier_width(&self, card: f64) -> f64 {
        if card <= 0.0 && self.view_width.is_some() { self.preferred_width } else { card }
    }

    /// The line palette's strokes in slot order; empty where the plane draws its lines as the theme's mark does.
    pub fn line_palette(&self) -> &[board_model::palette::LineStyle] {
        &self.line_palette
    }

    /// The plane as it names its series inside the plot, in the key's `font`: the attempt, which has no rail.
    pub fn named_in_plot(self, names: InPlotNames) -> Self {
        // The names stand where a legend would: the plot draws none and reserves no strip for it.
        let naming = Naming { authored: AuthoredLegend { visible: false, ..self.naming.authored.clone() }, ..self.naming.clone() };
        Plane { names_in_plot: Some(names), naming, ..self }
    }

    /// The plane with `key`'s series listed in a legend of only those series, above the plot or, at `edge` `Right`, beside it, and
    /// named by nothing inside the plot (`_keyed`: the series an in-plot attempt could not name).
    pub fn with_key(self, key: &[String], edge: LegendEdge) -> Self {
        use board_model::style::legend::LegendDirection;
        let mut naming = self.naming.clone();
        naming.authored.visible = true;
        let style = &mut naming.authored.style;
        style.position.edge = Engine::Value(edge);
        style.position.leaves.align = Engine::Value(LegendAlign::Start);
        style.position.leaves.overlay = Engine::Value(false);
        style.base.direction = Engine::Value(if edge == LegendEdge::Top { LegendDirection::Horizontal } else { LegendDirection::Vertical });
        style.base.columns = 0;
        style.base.title.visible = Engine::Value(false);
        let mut legends = self.legends.clone();
        for legend in &mut legends {
            legend.entries.retain(|entry| key.contains(&entry.label));
        }
        Plane { naming, legends, keyed: key.to_vec(), ..self }
    }

    /// This plane with every series named in a top legend and its rail printing the values alone, for a rail of one
    /// ink whose ends stand too close to match to their lines. `None` where the ink tells the series apart, the author
    /// asked for the rail, or there is no legend to name them in.
    pub fn with_names_in_legend(&self) -> Option<Plane> {
        let rail = self.naming.rail.as_ref().filter(|rail| !self.naming.asked_endpoints && !rail.values_only)?;
        if !rail.shows_values || rail.ends.len() < 2 || !rail.ends.windows(2).all(|pair| pair[0].ink == pair[1].ink) {
            return None;
        }
        let tiny = self.without_rail().ok()?;
        let legends = tiny.legends.clone();
        if legends.is_empty() {
            return None;
        }
        let mut plane = Plane { legends, ..self.clone() }.with_key(&self.series.iter().map(|series| series.display.clone()).collect::<Vec<_>>(), LegendEdge::Top);
        plane.naming.rail = Some(Rail { values_only: true, early: Vec::new(), ..rail.clone() });
        // The rail moved the value axis left. Start values take the side they have with no rail: left of their dots.
        for (layer, bare) in plane.layers.iter_mut().zip(&tiny.layers) {
            if let (Some(labels), Some(bare)) = (layer.mark.line_labels_mut(), bare.mark.line_labels()) {
                labels.right = bare.right;
            }
        }
        Some(plane)
    }

    /// The series a key lists instead of the plot naming them.
    pub fn keyed(&self) -> &[String] {
        &self.keyed
    }

    /// How it names its series inside the plot (their font and the neutral text ink); `None` for a plane that names them on a rail or a legend.
    pub fn names_in_plot(&self) -> Option<&InPlotNames> {
        self.names_in_plot.as_ref()
    }

    /// Whether every series is painted one ink, so color tells none apart.
    pub fn one_ink(&self) -> bool {
        self.series.windows(2).all(|pair| pair[0].paint.css() == pair[1].paint.css())
    }

    pub fn direct_placement(&self) -> DirectPlacement {
        self.direct
    }

    /// The plane with each series' preferred x for its name inside the plot (`key.direct.overlay_x`).
    pub fn with_overlay_x(self, overlay_x: Vec<(String, AnnotationAnchor)>) -> Self {
        Plane { overlay_x, ..self }
    }

    /// Whether the chart sets any series' preferred x for its name (`key.direct.overlay_x`).
    pub fn has_overlay_x(&self) -> bool {
        !self.overlay_x.is_empty()
    }

    /// The x a series prefers its name at inside the plot, where the chart sets one.
    pub fn overlay_x(&self, series: &str) -> Option<&AnnotationAnchor> {
        self.overlay_x.iter().find(|(name, _)| name == series).map(|(_, anchor)| anchor)
    }

    /// The plane with its y title standing flat over the plot (`title.angle: 0`), where its theme's range frame would have set it.
    pub fn with_flat_y_title(mut self) -> Self {
        for title in self.axis_styles.y.iter_mut().filter_map(|axis| axis.title.as_mut()) {
            title.angle = Engine::Value(0.0);
        }
        self
    }

    /// The plane naming each point instead of keying its series: its legend hidden and its points labeled `labels`.
    pub fn named_points(self, labels: LineLabels) -> Self {
        let naming = Naming { authored: AuthoredLegend { visible: false, ..self.naming.authored.clone() }, ..self.naming.clone() };
        let points = self.mark_style.points.clone().map(|points| PointStyle { labels: Some(labels), ..points });
        Plane { naming, mark_style: MarkStyle { points, ..self.mark_style.clone() }, ..self }
    }

    pub fn overlay_attempt(&self) -> Option<&Result<Plane, Diagnostic>> {
        self.attempt.as_deref()
    }

    /// The plane as a tiny card draws it where that is another plane, its rail gone and its series named in a compact top legend,
    /// or what refuses it.
    pub fn with_tiny(self, tiny: Result<Plane, Diagnostic>) -> Self {
        Plane { tiny: Some(Box::new(tiny)), ..self }
    }

    /// The plane as it draws a horizontal bar's names above their bars, with the share of the card's width the names beside may take
    /// before layout draws it.
    pub fn with_names_above(self, share: f64, above: Result<Plane, Diagnostic>) -> Self {
        Plane { names_above: Some(Box::new((share, above))), ..self }
    }

    /// The share of the card's width a horizontal bar's names may take beside the bars, and the plane that draws them above instead.
    pub fn names_above(&self) -> Option<(f64, Result<&Plane, Diagnostic>)> {
        self.names_above.as_deref().map(|(share, plane)| (*share, plane.as_ref().map_err(Clone::clone)))
    }

    /// The plane under the view the board holds on its legend, with the plane as it draws with no view beside it where the view
    /// hides rows (`PlaneView`).
    pub fn with_view(self, view: PlaneView) -> Self {
        Plane { view: Some(Box::new(view)), ..self }
    }

    /// The error a card wider than the tiny tier raises where this plane is the one a tiny card draws.
    pub fn with_wide_error(self, error: Diagnostic) -> Self {
        Plane { wide: Some(error), ..self }
    }

    /// The error a card wider than the tiny tier raises instead of drawing this plane.
    pub fn wide_error(&self) -> Option<&Diagnostic> {
        self.wide.as_ref()
    }

    /// The plane that names its series without the rail, which a tiny card draws and a horizontal stack's colliding rail gives
    /// way to: its own unless the chart binds another for it.
    pub fn without_rail(&self) -> Result<&Plane, Diagnostic> {
        match self.tiny.as_deref() {
            Some(tiny) => tiny.as_ref().map_err(Clone::clone),
            None => Ok(self),
        }
    }

    /// Whether a measure scale's domain waits on the plot's height ([`ScaleKind::Padded`]).
    pub fn pads_y(&self) -> bool {
        self.y.iter().any(|scale| matches!(scale.kind, ScaleKind::Padded(_)))
    }

    /// This plane with each padded measure scale resolved on a plot `height` px tall, the plane layout draws and its marks stand
    /// on, with the warnings of the points its padded authored domain cuts; `None` where no y scale is padded.
    pub fn y_at(&self, context: &Context, height: f64) -> Result<Option<(Plane, Vec<Diagnostic>)>, Diagnostic> {
        if !self.pads_y() {
            return Ok(None);
        }
        let mut plane = self.clone();
        let mut cuts = Vec::new();
        for (at, scale) in plane.y.iter_mut().enumerate() {
            if let ScaleKind::Padded(padded) = &scale.kind {
                let axis = padded.at(context, height)?;
                if let Some(cut) = &padded.cut {
                    cuts.push((at, (**cut).clone(), axis.domain.bounds.extent));
                }
                scale.kind = ScaleKind::Linear(axis);
            }
        }
        let mut found = Vec::new();
        for (at, cut, extent) in cuts {
            for (panel, data) in &cut.panels {
                if plane.y_scale(&plane.layers[0], *panel) == at && plane.cut_points(*panel, extent) {
                    found.push(crate::layer_axis::cut_warning(&cut.chart_id, &cut.column, *data, (extent.lo(), extent.hi()), None));
                }
            }
        }
        crate::layer_axis::merge_cuts(&mut found);
        Ok(Some((plane, found)))
    }

    /// Drops the base layer's datums of `panel` that stand outside `extent`, and the labels on them: whether any went.
    fn cut_points(&mut self, panel: usize, extent: Extent) -> bool {
        let Some(layer) = self.layers.first_mut() else { return false };
        let datums = &mut layer.panels[panel];
        let mut next = 0;
        let moved: Vec<Option<usize>> = datums
            .iter()
            .map(|datum| {
                (extent.lo()..=extent.hi()).contains(&datum.y1).then(|| {
                    next += 1;
                    next - 1
                })
            })
            .collect();
        if moved.iter().all(Option::is_some) {
            return false;
        }
        let mut at = 0;
        datums.retain(|_| {
            at += 1;
            moved[at - 1].is_some()
        });
        if let Some(labels) = self.mark_style.points.as_mut().and_then(|points| points.labels.as_mut()) {
            labels.sites.retain_mut(|site| match (site.panel == panel).then(|| moved[site.datum]) {
                Some(Some(to)) => {
                    site.datum = to;
                    true
                }
                Some(None) => false,
                None => true,
            });
            if let Some(anchored) = labels.anchored_only.as_mut() {
                *anchored = anchored.iter().filter_map(|&(on, datum)| if on == panel { moved[datum].map(|to| (on, to)) } else { Some((on, datum)) }).collect();
            }
        }
        true
    }

    /// The plot taken apart, for a test to change what a family never binds and build it again.
    #[cfg(feature = "test-support")]
    pub fn into_parts(self) -> PlaneParts {
        PlaneParts {
            orient: self.orient,
            x: self.x,
            panel_x: self.panel_x,
            cell_axes: self.cell_axes,
            y: self.y,
            panels: self.panels,
            series: self.series,
            layers: self.layers,
            naming: self.naming,
            legends: self.legends,
            retired_legends: self.retired_legends,
            strip_names_series: self.strip_names_series,
            support: self.support,
            baselines: self.baselines,
            axis_styles: self.axis_styles,
            mark_style: self.mark_style,
            diagnostics: self.diagnostics,
            annotations: self.annotations,
            gradient: self.gradient,
            magnitude_colored: self.magnitude_colored,
            layer_gradients: self.layer_gradients,
            pattern: self.pattern,
            rows: self.rows,
            view: self.view,
            held: self.held,
        }
    }

    /// The board's view of the plot's legend, when it holds one.
    pub fn view(&self) -> Option<&PlaneView> {
        self.view.as_deref()
    }

    /// The view the board holds on the legend whether or not the plot draws it (`PlaneParts::held`): what the chart carries for the host.
    pub fn held_view(&self) -> Option<&HeldView> {
        self.view.as_ref().map(|view| &view.held).or(self.held.as_ref())
    }

    /// The plane carrying the view the board holds where it draws none.
    pub fn with_held(self, held: Option<HeldView>) -> Self {
        Plane { held, ..self }
    }

    /// This plot marked as pinned to its unviewed twin's box, which a layout draws it in.
    pub fn viewed_alone(&self) -> Self {
        let mut plane = self.clone();
        if let Some(view) = plane.view.as_mut() {
            view.pinned = true;
        }
        plane
    }

    pub fn orient(&self) -> Orient {
        self.orient
    }

    /// The position (category) axis.
    pub fn x(&self) -> &Scale {
        &self.x
    }

    /// The position scale `panel` reads: its own band where the panels narrow to the categories they hold, else the
    /// shared one.
    pub fn x_scale(&self, panel: usize) -> &Scale {
        self.panel_x.get(panel).unwrap_or(&self.x)
    }

    /// This plot with every panel on the chart's one band: each datum's position indexes the shared domain instead of its
    /// panel's own panels whose own category axes the card cannot afford.
    pub fn on_shared_band(&self) -> Self {
        let (ScaleKind::Band(shared), false) = (&self.x.kind, self.panel_x.is_empty()) else { return self.clone() };
        let mut plane = self.clone();
        for layer in &mut plane.layers {
            for (panel, datums) in layer.panels.iter_mut().enumerate() {
                let ScaleKind::Band(own) = &self.panel_x[panel].kind else { continue };
                for datum in datums.iter_mut() {
                    if let Pos::Band(at) = &mut datum.x {
                        *at = shared.keys().iter().position(|key| *key == own.keys()[*at]).expect("a panel's category is the chart's");
                    }
                }
                // One series on the shared band paints category by category in the band's order, whichever order the panel's rows came in.
                if datums.iter().all(|datum| datum.series == 0) {
                    datums.sort_by_key(|datum| match datum.x {
                        Pos::Band(at) => at,
                        _ => usize::MAX,
                    });
                }
            }
        }
        plane.panel_x.clear();
        plane.cell_axes = false;
        plane
    }

    /// This plot with every panel on the one category y of every panel's categories: each datum's index in its panel's point
    /// scale becomes its index in the shared one.
    pub fn on_shared_y(&self) -> Result<Self, Diagnostic> {
        let mut seen: Vec<Option<&str>> = Vec::new();
        let mut template = None;
        for scale in &self.y {
            let ScaleKind::Point { domain, padding, field, as_band, round, inset } = &scale.kind else { return Ok(self.clone()) };
            template.get_or_insert((*padding, field, *as_band, *round, *inset));
            for key in domain.keys() {
                let text = match key {
                    Key::Text(text) => Some(text.as_str()),
                    _ => None,
                };
                if !seen.contains(&text) {
                    seen.push(text);
                }
            }
        }
        let Some((padding, field, as_band, round, inset)) = template else { return Ok(self.clone()) };
        let shared = crate::plot::band::ascending_domain(&seen)?;
        let mut plane = self.clone();
        for layer in &mut plane.layers {
            for (panel, datums) in layer.panels.iter_mut().enumerate() {
                let ScaleKind::Point { domain: own, .. } = &self.y[panel].kind else { continue };
                for datum in datums {
                    datum.y1 = shared.text().iter().position(|text| *text == own.text()[datum.y1 as usize]).expect("a panel's category is the chart's") as f64;
                }
            }
            layer.y_scale = 0;
        }
        plane.y = vec![Scale { kind: ScaleKind::Point { domain: shared, padding, field: field.clone(), as_band, round, inset }, title: self.y[0].title.clone() }];
        plane.axis_styles.y.truncate(1);
        plane.panels = match &self.panels {
            Panels::Grid(grid) => Panels::Grid(grid.clone().with_y(Sharing::Shared)),
            single => single.clone(),
        };
        Ok(plane)
    }

    /// Whether some panel reads a band narrower than the chart's ([`Plane::x_scale`]), with a position axis of its own in its cell;
    /// panels that only reorder the chart's categories share the one footer axis.
    pub fn panels_narrow_x(&self) -> bool {
        self.cell_axes || self.panel_x.iter().any(|scale| matches!((&scale.kind, &self.x.kind), (ScaleKind::Band(own), ScaleKind::Band(shared)) if own.keys().len() != shared.keys().len()))
    }

    pub fn y(&self) -> &[Scale] {
        &self.y
    }

    /// Whether each panel owns its measure scale (`multiples.scale: independent`): [`Plane::y`] then holds one per
    /// panel, in panel order, for the plot's one layer.
    pub fn panels_own_scales(&self) -> bool {
        matches!(&self.panels, Panels::Grid(grid) if grid.y() != Sharing::Shared)
    }

    /// The index in [`Plane::y`] of the measure scale `layer` reads in `panel`.
    pub fn y_scale(&self, layer: &MarkLayer, panel: usize) -> usize {
        if self.panels_own_scales() { panel } else { layer.y_scale }
    }

    /// The measure scale layer `index` of `panel` reads: the base's, shared, or the one the layer pins on its own axis, whose
    /// position in [`Plane::y`] is also its axis style's.
    pub fn layer_scale(&self, index: usize, panel: usize) -> Option<LayerScale<'_>> {
        let at = self.y_scale(self.layers.get(index)?, panel);
        Some(if at < self.layer_scales_from() { LayerScale::Shared(&self.y[at]) } else { LayerScale::Own { at, scale: &self.y[at] } })
    }

    /// Where the scales the layers pin on their own sides begin in [`Plane::y`] and the axis styles: past the base's,
    /// or nowhere when the scales are the panels'.
    pub fn layer_scales_from(&self) -> usize {
        if self.panels_own_scales() { self.y.len() } else { 1 }
    }

    pub fn panels(&self) -> &Panels {
        &self.panels
    }

    pub fn series(&self) -> &[Series] {
        &self.series
    }

    /// The series the rows hold: [`Self::series`] less the options a linked legend lists that no row holds, which stand last.
    pub fn plotted_series(&self) -> &[Series] {
        let absent = self.legends.first().and_then(|legend| legend.toggle.as_ref()).and_then(|toggle| toggle.declared.as_ref()).map_or(0, crate::legend_view::Variable::absent_count);
        &self.series[..self.series.len() - absent]
    }

    pub fn layers(&self) -> &[MarkLayer] {
        &self.layers
    }

    pub fn naming(&self) -> &Naming {
        &self.naming
    }

    /// The key a series' rail label is stamped with: a list `y:` measure (a rail over the fold's synthetic label field) by its
    /// raw column, where the label's text, the legend and the hover name it by its label; any other series by its display text.
    pub fn rail_key(&self, series: usize) -> &str {
        let series = &self.series[series];
        match (&series.key, self.naming.rail.as_ref().is_some_and(|rail| rail.field.as_deref() == Some(crate::wide::WIDE_LABEL_FIELD))) {
            (SeriesKey::Value(Key::Text(raw)), true) => raw,
            _ => &series.display,
        }
    }

    pub fn legends(&self) -> &[Legend] {
        &self.legends
    }

    /// The color bar a continuous `color:` draws in place of a symbol legend.
    pub fn gradient(&self) -> Option<&GradientKey> {
        self.gradient.as_ref()
    }

    /// Whether the `color:` channel paints a quantitative value.
    pub fn magnitude_colored(&self) -> bool {
        self.magnitude_colored
    }

    /// The legends of the layers colored by a number.
    pub fn layer_gradients(&self) -> &[LayerGradient] {
        &self.layer_gradients
    }

    /// The `pattern:` channel's motifs and inks, when the chart authors one.
    pub fn pattern(&self) -> Option<&PlanePattern> {
        self.pattern.as_ref()
    }

    pub fn support(&self) -> Option<&SupportStrip> {
        self.support.as_ref()
    }

    /// Whether bind left the series legend to the support strip's rows, which name the series.
    pub fn strip_names_series(&self) -> bool {
        self.strip_names_series
    }

    /// The plot as authored with no strip: the series legend a strip naming the series retired is drawn again.
    pub fn with_retired_legends(&self) -> Plane {
        let tiny = self.tiny.as_deref().map(|tiny| Box::new(tiny.as_ref().map(Plane::with_retired_legends).map_err(Clone::clone)));
        Plane { legends: self.legends.iter().chain(&self.retired_legends).cloned().collect(), retired_legends: Vec::new(), tiny, ..self.clone() }
    }

    pub fn baselines(&self) -> &Baselines {
        &self.baselines
    }

    pub fn axis_styles(&self) -> &AxisStyles {
        &self.axis_styles
    }

    pub fn mark_style(&self) -> &MarkStyle {
        &self.mark_style
    }
}

/// One mark kind drawn over the plot's scales, with its datums per panel.
#[derive(Debug, Clone)]
pub struct MarkLayer {
    pub mark: Mark,
    /// Index into [`Plane::y`].
    pub y_scale: usize,
    /// Per panel (in [`PanelId`] order, one for [`Panels::Single`]), the drawn datums in paint order.
    pub panels: Vec<Vec<Datum>>,
    /// The layer's own value labels (`layers.rs`: `layer_value_labels`): a layer inherits the chart's `marks.line.labels`
    /// and prints each caption at its fixed spot, with no collision, after its marks. `None` on the base.
    pub labels: Option<LayerLabels>,
    /// The layer's legend name where its entry stands without a datum of the layer's own (a layer none of whose rows place still
    /// names its entry): empty on the base and on a layer that draws its own series.
    pub name: String,
    /// Each panel holds that panel's own rows' datums (a layer on the chart's query), not the layer's own query whole; only a line facet reads it.
    pub sliced: bool,
}

/// The measure scale a layer reads ([`Plane::layer_scale`]).
#[derive(Debug, Clone, Copy)]
pub enum LayerScale<'a> {
    /// The base's scale: a datum stands where the base's do.
    Shared(&'a Scale),
    /// A scale of the layer's own, at `at` in [`Plane::y`] and the axis styles (the style holds the side).
    Own { at: usize, scale: &'a Scale },
}

/// What a layer's captions are inked in.
#[derive(Debug, Clone, PartialEq)]
pub enum LabelInk {
    /// The neutral text ink.
    Neutral,
    /// `font.color: series`: the ink the layer's marks paint.
    Series,
    Fixed(String),
}

/// A layer's value labels: the face and the fixed spot every caption sits at, and the captions themselves.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerLabels {
    /// `top`, `bottom`, `left`, `right` or `middle`: the authored position, `top` where none is.
    pub position: String,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    pub family: String,
    /// The face's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    pub ink: LabelInk,
    /// Set where `ink` is [`LabelInk::Series`] only because the line lies over other marks: the ink its captions take
    /// instead over bars the line stays clear of.
    pub untied: Option<LabelInk>,
    /// The ink of a [`LabelInk::Neutral`] caption (`Placed::label_ink`).
    pub neutral: String,
    /// The board's hex `style.roles.ink`, which a `series` caption keeps as written.
    pub board_ink: Option<String>,
    pub weight: Option<FontWeightValue>,
    pub slant: Option<board_model::style::font::FontSlant>,
    /// The captions in the layer's datum order.
    pub sites: Vec<LayerLabelSite>,
    /// The author asked for the labels (`Placed::asks_labels`, or the layer's own `style`), so one left out is told.
    pub asked: bool,
    /// The labels name a constant line, unasked: one caption, at the line's left end, beside or above it.
    pub constant: bool,
    /// The area of the dot a printed value's point takes on a line that draws no points of its own over bars: a scatter
    /// point's (`charts.scatter.marks.point.size`, [`AUTO_POINT_MAX_AREA`] where that is `auto`).
    pub dot: f64,
    /// The width of the canvas-colored ring that dot draws under itself (`charts.scatter.marks.point.halo`).
    pub halo: Option<f64>,
}

/// One caption of a layer: the datum it sits on (its place among its panel's datums) and what it prints, which is blank
/// where `labels.field` holds no value. `aria` is the datum's description, where tooltips are on.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerLabelSite {
    pub panel: usize,
    pub datum: usize,
    /// Where the caption stands across when its x is not its datum's: a scatter layer's captions stand on the base's own x field
    /// whatever x the layer's marks sit at.
    pub x: Option<Pos>,
    pub text: String,
    /// Where the digits stand in `text` when a number format painted it; `None` for any other text, which is never shifted.
    pub digits: Option<crate::formats::DigitRun>,
    pub aria: Option<String>,
}

/// A family contributes its variant and the laws that fill it.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Points {
        shape: Shape,
        size: Option<SizeScale>,
    },
    /// One bar per datum, from `y0` to `y1` at its band position.
    Bars,
    /// One bar per datum over its `Pos::Span` bin, from `y0` to `y1`: a histogram's.
    Bins,
    /// One path per series through its datums in x order; a `defined: false` datum breaks the path.
    Lines(LineStyle),
    /// One dot per datum at its band's center, in its series' paint: a bar's scatter layer.
    Dots(DotStyle),
    /// One segment per datum, centered on its band, from `y0` to `y1` in its series' paint: a bar's `type: bar` layer.
    /// Boxed: the bar style is far larger than any other mark's.
    BarLayer(Box<BarLayerMark>),
    /// One filled region per series under its datums in x order, `y0` to `y1`; a `defined: false` datum
    /// breaks it. The edge is the line mark of the same series.
    Areas(AreaStyle),
}

impl Mark {
    fn line_labels(&self) -> Option<&LineLabels> {
        match self {
            Mark::Lines(line) => line.labels.as_ref(),
            Mark::Areas(area) => area.edge.labels.as_ref(),
            _ => None,
        }
    }

    fn line_labels_mut(&mut self) -> Option<&mut LineLabels> {
        match self {
            Mark::Lines(line) => line.labels.as_mut(),
            Mark::Areas(area) => area.edge.labels.as_mut(),
            _ => None,
        }
    }
}

/// An area mark's walked leaves for one series: a
/// single series always takes the `stacked` recipe, whose opacity, stroke and halo replace the
/// overlap recipe's.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaStyle {
    /// Whether the series pile (`style.stack` is not `none`): each datum spans `[y0, y1]` on the pile, and a
    /// band is one fill with its edge as its perimeter, where an overlapping series is a fill under a line.
    pub stacked: bool,
    /// The fill's opacity, 0 to 1.
    pub opacity: f64,
    /// Whether an opaque canvas-colored fill is painted behind the area.
    pub backdrop: bool,
    /// The edge line's curve, stroke, ink and halo; the curve also shapes the fill.
    pub edge: LineStyle,
    /// A bar's area layer split by `color:`: each series' paths are scope groups whose stroke-expanded bounds join the
    /// view's (`scope_group_top`), which layout checks against the plot's top.
    pub scoped: bool,
    /// A bar's area layer whose scale leaves its zero baseline out of the domain (`layer_clip`): the fill, placed unclamped,
    /// is cut at the plot where it leaves it, instead of growing the view.
    pub clip: bool,
    /// A stack's `total_label`, where it prints (`None` where `visible` draws none): bind turns it into the edge's labels.
    pub total: Option<Box<board_model::style::marks::AreaTotalLabelStyle>>,
    /// Set on a lone area whose theme prints its totals: its first and last values stand beside their points, each with a
    /// line's end dot, or not at all.
    pub flank_dot: Option<EndDot>,
}

/// What sizes a line's end dot: its stroke width (`None`: the density's) and its halo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndDot {
    pub width: Option<f64>,
    pub halo_pad: f64,
    /// The high and low print too, each only where its seat touches nothing.
    pub extremes: bool,
}

/// The color of a line's stroke where it is not the series' own.
#[derive(Debug, Clone, PartialEq)]
pub enum EdgeInk {
    /// `auto`: the series' own ink.
    Series,
    /// An authored opaque color, in the spelling the author wrote it.
    Fixed(String),
}

/// A point layer's glyph: one Vega symbol for every datum (the point mark's authored `shape`, a circle
/// unless authored), or one per datum from a shape channel.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Symbol(VegaSymbol),
    Channel(ShapeScale),
}

/// Vega's default `range.symbol`, the named range a Vega-Lite shape scale takes (`compile/scale/range.ts`
/// in vega-lite; `vega-parser/src/config.js` `range.symbol`; `scatter_shape.rs`: `RANGE_SYMBOL`).
const SHAPE_RANGE: [VegaSymbol; 8] = [
    VegaSymbol::Circle,
    VegaSymbol::Square,
    VegaSymbol::TriangleUp,
    VegaSymbol::Cross,
    VegaSymbol::Diamond,
    VegaSymbol::TriangleRight,
    VegaSymbol::TriangleDown,
    VegaSymbol::TriangleLeft,
];

/// A point mark's shape channel: Vega's ordinal scale from the categories of the rows that draw a point,
/// ascending, onto [`SHAPE_RANGE`], which a d3 ordinal scale cycles (`range[i % range.length]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeScale {
    /// The channel's column as authored, the shape legend's title: the engine's shape legend is
    /// Vega-Lite's unconfigured one, which names the field, not its label.
    pub title: String,
    pub domain: Vec<String>,
    /// The channel is the chart's `color:` field: the engine merges its legend into the color legend, whose
    /// entry for the `index`-th category draws [`ShapeScale::symbol`] (`index`), and draws none of its own. The engine splits the two
    /// when a mirrored facet's ghost rule carries the shape.
    pub on_color: bool,
    /// The index in `domain` of each dataset row that draws a point, by [`RowRef`] index.
    pub by_row: BTreeMap<usize, usize>,
    /// The board's root font family (Vega's `config.font`), the shape legend's face.
    pub font: String,
    /// The root font's OpenType features, which the shape legend paints and measures with.
    pub font_features: Vec<String>,
}

impl ShapeScale {
    /// The symbol the scale gives the `index`-th category of its domain.
    pub fn symbol(&self, index: usize) -> VegaSymbol {
        SHAPE_RANGE[index % SHAPE_RANGE.len()]
    }

    /// The symbol of a datum's `row`.
    pub fn of_row(&self, row: RowRef) -> VegaSymbol {
        self.symbol(self.by_row[&row.0])
    }
}

/// A point mark's size channel: its `style.size` scale over the `domain` of the rows that draw a point,
/// onto the mark-area range. The domain is zero-anchored for `linear` and `sqrt` (it always holds 0) and
/// the extent of the values for `log`. `by_row` is the value of each dataset row that draws a point, by
/// [`RowRef`] index; a row with no size draws none.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeScale {
    /// The size field's title, as its legend reads it.
    pub title: String,
    pub domain: SizeDomain,
    /// The size column's number format, which prints the key's labels.
    pub format: crate::formats::ResolvedFormat,
    pub style: SizeScaleStyle,
    pub by_row: BTreeMap<usize, f64>,
    pub footnote: Option<SizeFootnote>,
}

/// The domain of a size scale, which only [`SizeDomain::of`] makes: the extent of the values for `log`, else that extent
/// widened to hold zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeDomain((f64, f64));

impl SizeDomain {
    pub fn of(values: impl IntoIterator<Item = f64>, scale: SizeScaleType) -> Self {
        let empty = match scale {
            SizeScaleType::Log => (f64::INFINITY, f64::NEG_INFINITY),
            SizeScaleType::Linear | SizeScaleType::Sqrt => (0.0, 0.0),
        };
        Self(values.into_iter().fold(empty, |(lo, hi), v| (lo.min(v), hi.max(v))))
    }

    pub fn bounds(self) -> (f64, f64) {
        self.0
    }
}

/// The note under a size legend naming a scale whose circles are not proportional to the value, in the board's secondary ink.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeFootnote {
    pub text: String,
    pub ink: String,
}

impl SizeFootnote {
    /// The note a `log` or `sqrt` scale draws; a `linear` one draws none.
    pub fn of(scale: SizeScaleType, style: &Style) -> Result<Option<Self>, Diagnostic> {
        let id = match scale {
            SizeScaleType::Linear => return Ok(None),
            SizeScaleType::Sqrt => "legend.size_scale_sqrt",
            SizeScaleType::Log => "legend.size_scale_log",
        };
        let text = display_text::language::tr(id, None, &[]).map_err(diag::err_internal)?;
        Ok(Some(Self { text, ink: crate::derived::secondary_ink(style)? }))
    }
}

impl SizeScale {
    /// The area a sized point of value `v` draws: its place in the transformed domain, then linear onto the `style.size`
    /// range. A zero-width domain maps every value to the middle of
    /// the range, as d3's `normalize` does.
    pub fn area(&self, v: f64) -> f64 {
        let (lo, hi) = self.domain.bounds();
        let transform = match self.style.r#type {
            SizeScaleType::Linear => d3rs::scale::Transform::Identity,
            SizeScaleType::Sqrt => d3rs::scale::Transform::Pow(0.5),
            SizeScaleType::Log => d3rs::scale::Transform::Log { base: 10.0 },
        };
        let at = |x: f64| transform.apply(false, x);
        let unit = if hi == lo { 0.5 } else { (at(v) - at(lo)) / (at(hi) - at(lo)) };
        let range = self.style.range;
        range.low + unit * (range.high - range.low)
    }

    /// The values the size key lists and their labels: d3's five ticks of the domain, less zero, whose circle names no
    /// size, unless the domain is zero alone, and less any tick whose circle has no area. `min_step` floors the step: a count
    /// keys whole numbers.
    #[allow(clippy::disallowed_methods, reason = "the size key's rungs (SizeScale::ladder)")]
    pub fn ladder(&self, context: &Context, min_step: Option<f64>) -> Result<(Vec<f64>, Vec<LegendNumeral>), Diagnostic> {
        let (low, high) = self.domain.bounds();
        let ticks = d3rs::ticks::legend_ticks(low, high, 5, min_step);
        let values: Vec<f64> = ticks.into_iter().filter(|&tick| (tick != 0.0 || high == 0.0) && self.area(tick) > 0.0).collect();
        let labels = legend_numerals(context, &self.format, &values, true)?;
        Ok((values, labels))
    }
}

/// The area of the largest dot a point layer draws: the size scale's, else the point mark's `constant` size.
pub fn largest_area(constant: f64, sizes: Option<&SizeScale>) -> f64 {
    sizes.map_or(constant, |sizes| sizes.area(sizes.domain.bounds().1))
}

/// The largest area of an automatically sized point, which the room kept around the points is read off before the plot's size is known.
pub const AUTO_POINT_MAX_AREA: f64 = 60.0;

/// The gap a continuous x range keeps between its end marks and the plot edge (`common.rs`: `x_edge_pad`).
const X_EDGE_GAP_PX: f64 = 2.0;

/// The pixels a continuous x range keeps off each plot edge around a mark of area `point_size`: its radius and
/// two, so the gap holds whether or not the mark draws (`common.rs`: `x_edge_pad`, shared by scatter, line and area).
pub fn x_edge_pad(point_size: f64) -> f64 {
    VegaSymbol::radius(point_size) + X_EDGE_GAP_PX
}

/// One drawn mark in data space.
#[derive(Debug, Clone)]
pub struct Datum {
    pub x: Pos,
    /// The base of a stacked or spanned mark; 0 for plain marks.
    pub y0: f64,
    /// The mark's value on its layer's measure scale; on a point scale, the index of its band in
    /// the domain.
    pub y1: f64,
    /// Index into [`Plane::series`].
    pub series: usize,
    /// The bar of a `group:` the datum is a segment of, by place among the group's bars; `None` without `group:`.
    pub group: Option<usize>,
    pub row: RowRef,
    /// The row's x is null: a point of the empty-text category, which the engine's density count skips (`max_points_per_series`).
    pub x_null: bool,
    pub tooltip: Tooltip,
    pub href: Option<Href>,
    /// A null row breaks a line run; an absent row does not.
    pub defined: bool,
    /// An area layer's fill span on its column's pile, `(below, end)`, where `y1` is the row's own value, which its
    /// edge line stays on; `None` for every other mark.
    pub pile: Option<(f64, f64)>,
    /// A pile's row's own value, `None` where its series holds none: the line a pile's halo traces, while `y0` and `y1` span the
    /// segment. `None` for every other mark.
    pub own: Option<f64>,
}

impl Datum {
    /// The sub-band of its band the datum stands in: its group's bar, else its series' column.
    pub fn column(&self) -> usize {
        self.group.unwrap_or(self.series)
    }
}

/// A link target that passed the engine's scheme check; the only way to build one is [`Href::new`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Href(String);

impl Href {
    pub fn new(href: &str) -> Result<Self, Diagnostic> {
        checked_href(href)?;
        Ok(Self(href.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A datum's position on the x scale.
#[derive(Debug, Clone, PartialEq)]
pub enum Pos {
    /// Index into a band or point scale's domain.
    Band(usize),
    Num(f64),
    /// The `[start, end)` extent of a bin on a linear scale.
    Span(f64, f64),
    Time(Instant),
}

/// The row of the chart's dataset a datum draws, by index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RowRef(pub usize);

/// Brackets a hover row's swatch color: `SWATCH #hex SWATCH` leads its title (`SWATCH`).
pub const SWATCH: char = '\u{200B}';

/// A hover's heading row and the invisible code point the front end tells its role by.
#[derive(Debug, Clone, PartialEq)]
pub struct TooltipHeader {
    pub marker: char,
    pub text: String,
}

/// The mark that opens a hover's plain header, a temporal x's date or a category: FUNCTION APPLICATION.
pub const ROLE_HEADER: char = '\u{2061}';

/// The one part of an imputed slot's hover that is not identity: COMBINING GRAPHEME JOINER.
pub const ROLE_IMPUTED: char = '\u{034F}';

impl TooltipHeader {
    /// A header that names no series: a temporal x's date or a dot plot's category. U+2061 (function
    /// application) is what the engine stamps on that row.
    pub fn plain(text: String) -> Self {
        Self { marker: ROLE_HEADER, text }
    }

    /// The series name of a dot plot, a row of its own with no title: U+2062 (invisible times).
    pub fn series(text: String) -> Self {
        Self { marker: '\u{2062}', text }
    }

    /// A series name a hover brackets with its paint (`SWATCH`, the color and `SWATCH`): the series a colorless ranged bar
    /// borrows from its layer's color split.
    pub fn swatched_series(color: &str, name: &str) -> Self {
        Self { marker: '\u{2062}', text: format!("{SWATCH}{color}{SWATCH}{name}") }
    }

    /// The mark of a hover over a pair the data has no row for (`ROLE_IMPUTED`).
    pub fn imputed() -> Self {
        Self { marker: ROLE_IMPUTED, text: String::new() }
    }

    /// A series' rank in the board's color plan: U+200C (zero width non-joiner).
    pub fn rank(rank: usize) -> Self {
        Self { marker: '\u{200C}', text: rank.to_string() }
    }

    /// The series name that is the color dimension, which the runtime draws swatched
    /// (`ROLE_HEADER_SWATCHED`).
    pub fn swatched(text: String) -> Self {
        Self { marker: crate::pie::ROLE_HEADER_SWATCHED, text }
    }
}

impl TooltipEntry {
    /// The row that closes a hover on its group's total: `Σ` under U+2063 (`ROLE_TOTAL`).
    pub fn total(value: String) -> Self {
        Self { title: format!("{}Σ", crate::pie::ROLE_TOTAL), value }
    }
}

/// A datum's hover entries, formatted. A datum with neither a head nor an entry has no hover, and its mark carries no
/// description.
#[derive(Debug, Clone, PartialEq)]
pub struct Tooltip {
    /// The rows that head the hover, ahead of the entries: a temporal x's date or a dot plot's
    /// category, the series name (swatched when the header is the color dimension) and its rank.
    pub heads: Vec<TooltipHeader>,
    pub entries: Vec<TooltipEntry>,
}

impl Tooltip {
    /// The hover text a mark carries as its `aria-label`: the header behind its role marker, then each
    /// row's `title: value`, joined `; `.
    pub fn text(&self) -> String {
        let heads = self.heads.iter().map(|head| format!("{}{}", head.marker, head.text));
        heads.chain(self.entries.iter().map(|entry| format!("{}: {}", entry.title, entry.value))).collect::<Vec<_>>().join("; ")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TooltipEntry {
    pub title: String,
    pub value: String,
}

/// How a plane names its series inside the plot.
#[derive(Debug, Clone, PartialEq)]
pub struct InPlotNames {
    pub font: board_model::style::marks::SeriesLabelFontStyle,
    /// The text ink a name held on a dark tile takes where it reads better there than the canvas.
    pub neutral: String,
}

/// The ways a chart can name its series on or around the plot; layout chooses among them.
#[derive(Debug, Clone, PartialEq)]
pub struct Naming {
    /// The last value per series with its text, after the data disqualifiers.
    pub rail: Option<Rail>,
    /// The top-legend entries.
    pub entries: Vec<LegendEntry>,
    /// The family's rule: it wants a top strip of entries.
    pub asks_top_strip: bool,
    /// The chart authors `style.color.gradient`: its color channel is a gradient whatever the column holds, and a gradient never takes
    /// the top-legend ladder's rows (`cartesian_series_naming`), a categorical column's series included.
    pub authored_gradient: bool,
    /// The walked legend style; its `auto` leaves are layout's to decide.
    pub authored: AuthoredLegend,
    /// The author wrote `key.type: direct`, hidden key or not: a faceted chart with a visible key has no panel to hold the rail,
    /// and a card of the tiny tier folds it into a top legend.
    pub asked_endpoints: bool,
    /// The facts the top-legend ladder reads; `None` for a family that never asks whether a row or a wrapped strip fits
    /// (`top_legend_series` is none).
    pub top_fit: Option<TopFit>,
    /// A horizontal stack's facts for whether its rail's labels would collide on the card,
    /// which only layout's measure can answer: the rail then stands only where they do not.
    pub crowd: Option<RailCrowd>,
}

/// A series' segment in a horizontal stack's top row.
#[derive(Debug, Clone, PartialEq)]
pub struct RailMark {
    pub text: String,
    /// The segment's midpoint on the span's scale (a share when normalized).
    pub mid: f64,
    /// The segment's value: a series with none there is named by no label.
    pub pile: f64,
}

/// What a horizontal stack's top rail names and where, for the rail's label collision check.
#[derive(Debug, Clone, PartialEq)]
pub struct RailCrowd {
    /// Each series in the top row, baseline first.
    pub marks: Vec<RailMark>,
    /// The value axis' `(lo, hi)` the labels' pixels divide by: `None` where it has no width, which is a collision.
    pub span: Option<(f64, f64)>,
    /// The type the series are named in.
    pub font: board_model::style::marks::SeriesLabelFontStyle,
    /// The category texts the left axis' gutter is measured over: as the axis would paint them, a number-like one through
    /// its `labels.format` and cased, unless a `labels.expr` rewrites them (then raw).
    pub gutter: Vec<String>,
}

/// What a top legend's fit rungs read beyond the entries themselves (`cartesian_series_naming`).
#[derive(Debug, Clone, PartialEq)]
pub struct TopFit {
    /// The chart's height facts, which rung 2's plot-height estimate is computed from.
    pub sizing: Sizing,
    /// The subtitle's font size when the chart has a subtitle.
    pub subtitle: Option<f64>,
    /// A horizontal bar's distinct category texts, whose widest the left axis reserves room for; empty otherwise.
    pub dimension: Vec<String>,
    /// A faceted chart's one legend over the panels stays a top row whatever its fit.
    pub multiples: bool,
}

/// The endpoint rail: each series named beside the plot at the value it ends on.
#[derive(Debug, Clone, PartialEq)]
pub struct Rail {
    /// A horizontal stack's strip stands below the last row, not above the first.
    pub below: bool,
    /// Whether a label leads with its series' last value (`{value} {name}`) or names the series alone (a layered
    /// chart's, a stack's).
    pub shows_values: bool,
    /// A legend names the series, so each label is the value alone.
    pub values_only: bool,
    /// Whether each label carries its series' `data-dbt-series` join key: a `color:` or list `y:` series does, a
    /// layered colorless line's names do not.
    pub keyed: bool,
    /// The range the labels cascade over where it is not the drawn values': a stacked rail's `[0, tallest total]`,
    /// `[0, 1]` normalized.
    pub cascade: Option<(f64, f64)>,
    /// The `color:` field whose values the rail names (the hover's `field: value` label); `None` for a list `y:`'s
    /// measures, which no description names.
    pub field: Option<String>,
    /// What a click on a label does, when the chart can hide series: the legend's toggle, which the rail replaces.
    pub toggle: Option<Toggle>,
    /// The gap in pixels between the plot's pane and the rail (`style.endpoint_labels.label_offset`).
    pub label_offset: f64,
    /// The height of the strip a horizontal stack's rail stands in above the plot (`endpoint_labels.height`).
    pub strip_height: f64,
    /// The series names' type; layout takes the compact size and weight on a narrow card.
    pub font: board_model::style::marks::SeriesLabelFontStyle,
    /// The ink of the "+N more" entry a rail with no room for every label closes on: the theme's secondary text.
    pub more_ink: String,
    /// The host ships the page runtime (`RenderEnv::page_runtime`), whose hover lists what "+N more" folds. Without it a
    /// folding rail gives way to a legend.
    pub page_runtime: bool,
    /// One per series, in [`Plane::series`] order (first appearance of its `color:` value); an above rail's, the series with a
    /// segment in the top row, baseline first.
    pub ends: Vec<RailEnd>,
    /// The series that stop before the last x, off the rail: each is named at its own last point.
    pub early: Vec<RailEnd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RailEnd {
    /// Index into [`Plane::series`]; the label's text is that series' `display`.
    pub series: usize,
    /// The series' last non-null value on the measure scale: where the label anchors, and the number it prints.
    pub anchor: f64,
    /// The anchor printed as the y axis prints a sole tick, the label's leading value.
    pub value: String,
    /// The value as it prints where a legend takes the name: one of the set of end values.
    pub alone: String,
    /// The label's ink: the dark companion of the series' paint, readable on the chart's canvas.
    pub ink: Rgba,
}

/// The legend style a family walked, and whether its key shows at all (`key.visible`).
#[derive(Debug, Clone, PartialEq)]
pub struct AuthoredLegend {
    pub style: LegendStyle,
    pub visible: bool,
    /// Whether the engine paints a box behind it: a border, or a background other than the chart's canvas.
    pub boxed: bool,
    pub tick: crate::legend::KeyTick,
}

/// A legend: its entries ordered and labeled.
#[derive(Debug, Clone, PartialEq)]
pub struct Legend {
    /// Whether the family folds entries past `symbolLimit` into a "+N more" note, which layout does not draw
    /// (a histogram does; a bar or a scatter draws every entry).
    pub folds: bool,
    pub title: Option<String>,
    pub entries: Vec<LegendEntry>,
    /// A grouped bar's headings, each over the next `len` of `entries`; the entries past the last section (a layer's) have none.
    /// Empty for a legend that draws flat.
    pub sections: Vec<LegendSection>,
    /// The series the entries list from the top of a pile down, as a column reads beside it; a row lists them from the
    /// baseline up. Empty where no pile orders them, and under an authored `legend.values`.
    pub top_down: Vec<usize>,
    /// The series whose entries a scatter layer turns into circles, where the legend beside a bar would draw its
    /// square (the engine's `circle_datums`). A stroke outranks one: layout draws a line layer's series as a stroke.
    pub circles: Vec<usize>,
    /// What a click on an entry does; `None` when the chart's legend hides no series.
    pub toggle: Option<Toggle>,
    /// Each entry's label carries the series name as its join key (`data-dbt-series`) where the hover
    /// names a series row of its own and ranks it by no board plan: a dot plot's.
    pub stamps_series: bool,
}

/// A run of a legend's entries under the heading of the group their bars stand in.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendSection {
    pub heading: String,
    pub len: usize,
}

/// The legend of a layer colored by a number: a circle per tick of the layer's own color scale, or for a scatter or bar layer a
/// color bar over it, drawn beside the shared legend (Vega draws one legend per scale).
#[derive(Debug, Clone)]
pub struct LayerGradient {
    /// `(label, fill)` per tick, low to high.
    pub entries: Vec<(LegendNumeral, String)>,
    /// The layer's color field as authored.
    pub title: String,
    /// The layer is a line, which lists no entry of its own beside the shared legend yet collapses its cells.
    pub unlisted_line: bool,
    /// A scatter or bar layer's legend is a color bar over this scale, not the discs of `entries`.
    pub bar: Option<crate::color_scale::ContinuousColor>,
    /// The bar is the base's own, painted by an authored `style.color.gradient`: it stands on the side the cascade decides, where a
    /// bar's numeric color without one rides the top row.
    pub authored: bool,
    /// How the query declares the color column prints, which the color bar's labels wear.
    pub format: Option<crate::formats::ResolvedFormat>,
}

/// A legend whose entries are buttons: a click sets the board param `param` to the series it names,
/// narrowing the chart to it, or to the series it leaves shown once the board holds a view. Bind builds it
/// only for a chart that can hide series (a color channel of series, no layers, support table or wide fold, and a visible
/// hover emphasis; panels and a link only where the link sets a declared variable).
#[derive(Debug, Clone, PartialEq)]
pub struct Toggle {
    /// The board param a click sets, `_dct_legend_<chart id>`.
    pub param: String,
    /// The chart's series in row order: what the click rules choose among.
    pub domain: Vec<String>,
    /// The series each entry names, in the entries' order.
    pub keys: Vec<String>,
    /// The series the board's view of the chart leaves shown (`bind::legend_view::Variable::view`); `None` shows
    /// every series.
    pub held: Option<Vec<String>>,
    /// How far an entry of a series the view hides recedes: toward the chart's canvas (`#rrggbb`), to the hover emphasis's
    /// contrast.
    pub recede: (String, f64),
    /// The declared select, radio or multiselect the chart's link sets from its color: a click writes it instead of `param`, and its
    /// options seat the entries (`bind::pie`'s `legend_variable`).
    pub declared: Option<crate::legend_view::Variable>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LegendEntry {
    /// Index into [`Plane::series`].
    pub series: usize,
    pub label: String,
}

/// Which reference lines fire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Baselines {
    pub zero: bool,
    pub unity: bool,
    pub x_threshold: bool,
    pub x_unity: bool,
}

/// The walked axis slots: one [`AxisStyle`] per drawn axis, the x axis and one per measure scale
/// (`y` is parallel to [`Plane::y`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AxisStyles {
    pub x: AxisStyle,
    pub y: Vec<AxisStyle>,
    /// The value scale shown while the pointer is over the card (`style.charts.hover_emphasis.details`), `None` where the theme keeps it off.
    /// Boxed: every frame that carries a plane carries its axis styles, and the x-ray is large.
    pub xray: Option<Box<Xray>>,
    /// A bar chart's: how far past its bars the zero rule runs where no value scale is drawn beside it
    /// (`hover_emphasis.details.overhang`, whether or not the x-ray is on).
    pub bar_overhang: Option<f64>,
}

/// The x-ray: a chart's value scale over its marks, gridlines and the scale labels beside them.
#[derive(Debug, Clone, PartialEq)]
pub struct Xray {
    pub grid: Line,
    /// The gridline at zero.
    pub zero_width: f64,
    /// How far every gridline runs past the marks at both ends.
    pub overhang: f64,
    /// The most gridlines drawn.
    pub lines: usize,
    /// The gap between a scale label and the end of its gridline.
    pub inset: f64,
    pub face: Face,
    /// Hidden at rest and shown while the card is hovered: the page ships the hover runtime. A static render draws it.
    pub on_hover: bool,
    /// A 100% stack's value axis prints zero and the whole at rest, and the numbers between with the x-ray.
    pub ends_at_rest: bool,
    /// A scatter point's drops to its frame: the hover drop line's ink, width and dash (`hover_emphasis.drop_line_*`).
    pub drop: (String, f64, Vec<f64>),
}

/// One axis's parts. A part is `None` where the engine draws nothing for it and reserves no
/// space: a hidden grid, domain line, tick set, label set or title.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisStyle {
    pub side: Side,
    /// How far the axis hangs off the plot edge (`ticks.offset`), whether or not its tick marks
    /// draw; `auto` is none.
    pub offset: f64,
    pub grid: Option<Line>,
    /// The grid's look whether or not it draws: a torn baseline is inked in the x grid's.
    pub grid_ink: Line,
    /// The heavy rule at the value axis's crossing point (`grid.threshold`), where it is shown;
    /// whether it draws is [`Baselines`]'s.
    pub threshold: Option<Line>,
    /// The tear of a value axis whose domain excludes zero (`grid.torn_baseline`); `None` where it is
    /// not enabled. Whether the family tears at all is its own law.
    pub torn_baseline: Option<TornBaseline>,
    pub domain: Option<Line>,
    pub ticks: Option<Ticks>,
    /// The tick marks' look whether or not they draw: a time axis whose labels stand between period
    /// boundaries draws them whatever `ticks.visible` says.
    pub tick_look: Ticks,
    pub labels: Option<Labels>,
    /// A value axis whose labels stand above their gridlines (`labels.position: above_gridline`): the gridlines run under them,
    /// their baseline lifts clear of the rule and no tick marks paint. Only a y axis with gridlines and upright labels, never a horizontal ruler.
    pub labels_above: bool,
    /// The labels the style walked while it hides them: a faceted heatmap's y axis paints its labels whatever `labels.visible` says.
    pub hidden_labels: Option<Labels>,
    pub title: Option<Title>,
    /// The title the style walked while it hides it, and the chart's text for it: the engine wraps a hidden title too and warns of one it cuts.
    pub hidden_title: Option<Title>,
    pub hidden_title_text: Option<String>,
    /// What only an x axis whose labels lie along its width reads; `Some` exactly on the x axis of a
    /// temporal, band or point scale.
    pub crowding: Option<LabelCrowding>,
    /// A y axis whose `mirror: true` repeats its labels on the plot's other edge; always `false` on an x
    /// axis and on a family that does not draw the ghost.
    pub mirror: bool,
    /// What the mirrored edge says in place of the primary's labels (`mirror: { format, expr }`).
    pub mirror_relabel: Option<MirrorRelabel>,
    /// A value axis that stood on the left and a layer's own scale moved to the right: its labels
    /// start past the padding as Vega places a right axis's, where an axis authored on the right flips them.
    pub moved: bool,
}

/// An authored `mirror: { format, expr }`: the ghost's own number format and the expression it speaks its labels through.
#[derive(Debug, Clone, PartialEq)]
pub struct MirrorRelabel {
    pub format: Option<ResolvedFormat>,
    pub expr: Option<String>,
}

/// An enabled `grid.torn_baseline`: the deepest bite of the paper tear into the plot, in px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TornBaseline {
    pub amplitude: f64,
    /// A bar's tear: it rests at its edge's exact scale position and unlabels that rung, where a line's squeezes the axis clear of it.
    pub bar: bool,
}

/// How an x axis crowds its labels, as the board's theme sets it (`labels.overlap`,
/// `labels.tilt_increments`, `charts.label_usable_ratio`), and how many ticks the chart asks it for.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelCrowding {
    /// `labels.overlap.skip`: a time axis' cadence ladder may step to a coarser grain.
    pub skip: bool,
    /// The tilt angles, shallowest first, when `labels.overlap.tilt` is on; `None` never tilts.
    pub tilt: Option<Vec<f64>>,
    /// The fraction of the chart's width its labels may use before they crowd.
    pub usable_ratio: f64,
    /// An authored `ticks.count`: how many ticks a time axis asks for.
    pub ticks_count: Option<usize>,
    /// `labels.clock` is 24: a sub-day axis words its clock in 24-hour numerals.
    pub hours24: bool,
    /// An authored `ticks.time_unit` with its `ticks.step`: the calendar cadence the ticks follow.
    pub tick_cadence: Option<TickCadence>,
    /// The authored `labels.time_unit`, by name (`auto` included): the grain the labels name.
    pub label_unit: Option<String>,
    /// The authored `labels.values`: the dates a label keeps, every other tick keeping its mark and gridline.
    pub values: Option<Vec<serde_json::Value>>,
}

/// An authored `ticks.time_unit`, by name, and `ticks.step`.
#[derive(Debug, Clone, PartialEq)]
pub struct TickCadence {
    pub unit: String,
    pub step: Option<f64>,
}

/// The edge of the plot an axis sits on: an x axis bottom or top, a y axis left or right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub color: String,
    pub width: f64,
    pub opacity: f64,
    pub dash: Option<Vec<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ticks {
    pub line: Line,
    pub length: f64,
}

/// A text face as the resolved style carries it: the CSS family stack, size, weight and ink.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub family: String,
    /// The slot's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    pub weight: FontWeightValue,
    pub color: String,
    /// The engine writes `font-style: italic` on the text; a decoration is never written.
    pub italic: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Labels {
    pub face: Face,
    /// `labels.font.case`; only a line's or a scatter's time x axis and a bar's band axis carry one other than `None`.
    pub case: board_model::style::font::LetterCase,
    /// `labels.expr`, as the tiers walk: the Vega expression that rewrites each label's text.
    pub expr: Option<String>,
    /// `labels.format`'s number spec on a bar's band axis, which lists the categories in its caption.
    pub format: Option<String>,
    pub padding: f64,
    pub min_gap: f64,
    pub max_width: Engine<f64, Auto>,
    pub angle: Engine<f64, Auto>,
    pub align: Engine<TextAlign, Auto>,
    /// The distance from a range end within which an end label anchors on it (`labels.flush`: `true`
    /// is a pixel, a number its own); `None` centers every label, as the theme's `auto` does.
    pub flush: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Title {
    pub face: Face,
    pub padding: f64,
    pub angle: Engine<f64, Auto>,
    pub align: Engine<TextAlign, Auto>,
}

/// The walked mark, label and legend slots; only the point, line and histogram-bar marks have leaves
/// yet. A plot with a point layer always carries its point mark; a line mark is walked by the line
/// family alone and a bin's by the histogram's.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkStyle {
    pub points: Option<PointStyle>,
    pub bars: Option<BarStyle>,
    pub bins: Option<BinStyle>,
    /// A link that sets a variable from the category of a colorless bar or from the color: a bar recedes unless it links the held value,
    /// and each legend entry links as its series' marks do.
    pub link: Option<SetterLink>,
}

/// The share of the plot under which a bar is too short to hover, which the engine's hover band layer
/// (`BarHoverBandFeature`, `HOVER_BAND_TRIGGER_FRACTION` in `constants/bar.py`) answers with a target.
pub const HOVER_BAND_TRIGGER_FRACTION: f64 = 0.02;

/// A bar mark's walked leaves: the chart's total `marks.bar` and the
/// grouped band padding. A plot with a bar layer always carries its bar mark.
#[derive(Debug, Clone, PartialEq)]
pub struct BarStyle {
    /// The bar's thickness as a share of its band.
    pub band_width: f64,
    /// The narrowest gap a patterned band bar keeps from its neighbor, in pixels: a narrower one closes to a shared edge.
    pub gap: f64,
    /// The authored `size`: a band bar's thickness outright (`band_thickness`), whatever `max_size` caps; a horizontal bar's
    /// height floor reads it too.
    pub size: Option<f64>,
    /// The thickest a bar may be, in pixels.
    pub max_size: Option<f64>,
    /// The end corner radius in pixels.
    pub radius: f64,
    /// The outline `border.color` and `border.width`; `None` draws none.
    pub outline: Option<(String, f64)>,
    /// The fill opacity; `None` leaves it to the renderer's default (opaque).
    pub opacity: Option<f64>,
    /// The band scale's padding between and around bands, as shares of the step: the grouped
    /// style's when the band is split into columns, else none.
    pub padding_inner: f64,
    pub padding_outer: f64,
    /// Each column's width in sub-steps (`1 + overlap`, floored) where a band holds one column per
    /// series; `None` where a band holds one bar (one series, or a color with one value per category).
    pub column_steps: Option<f64>,
    /// The author set columns apart (`overlap` below zero, or `none`), so patterned ones do not close up to touch.
    pub gapped: bool,
    /// The bars a `group:` sets side by side in each band, each a pile of the color series; `None` without `group:`.
    pub groups: Option<usize>,
    /// A bar layer over grouped bars on a bucketed time scale: the engine's offset scale leaves it no column, so it stands at its
    /// column's center, no wide (an engine quirk, mirrored).
    pub collapsed: bool,
    /// The series, by index, that take a grouped band's columns once a legend view hides some, in series order
    ///; `None` where every series has its own.
    pub columns_among: Option<Vec<usize>>,
    /// The ink that strokes a legend swatch: the bar border's color, `none` for no stroke.
    pub swatch_stroke: String,
    /// What the matched `style.conditional` rules set on the bar of each row, by [`Datum::row`]: a row no rule matched has no entry.
    pub patches: std::collections::HashMap<usize, crate::mark_conditional::MarkPatch>,
    /// A color split holding both signs is painted as two layers, the non-negative bars first (the datums
    /// come in that order), so each rounds its own tip and the baseline rule is numbered past both.
    pub sign_layers: bool,
    /// A `y_start:` bar: each datum spans `y0` (its start) to `y1` (its end), rounds both ends when it rises and
    /// its far pair when it falls, and `sign_layers` splits rises from falls.
    pub ranged: bool,
    /// The series pile up in one column per category, each segment drawn from its datum's `y0` to `y1`.
    pub stack: Option<Box<BarStack>>,
    /// Whether the outline strokes twice, the clipped group's fill pass and its stroke-only pass (`marks.rs`: `double_stroke`);
    /// a stack, a ranged bar, a bar on a numeric x and a bar on a time scale that dropped its grain stroke once.
    pub double_stroke: bool,
    /// A list `y:`'s bars: the engine declares no hover band over them (`hover_band_for` with `wide_measures`).
    pub folded: bool,
    /// The text layers the engine paints over the bars, in paint order: the value labels, then the stack totals.
    pub labels: Vec<BarLabels>,
    /// The x-ray's values a hover page reads in its bars (stacked segments, and a single series' values left off at rest),
    /// hidden until its column is hovered; held apart from `labels` so nothing that places or sizes by the resting labels
    /// reads it. `None` on a static render, where the x-ray is off, or where no bar has one.
    pub xray_values: Option<Box<BarLabels>>,
    /// The stacked segment values that show with the whole chart: on a page while it is hovered, on a static render at
    /// rest. A 100% stack's are its shares.
    pub xray_shown: Option<Box<BarLabels>>,
    /// Some on a 100% stack with an x-ray: each column's total, standing over it while it is hovered; empty off a page that
    /// ships the hover runtime.
    pub xray_totals: Option<Vec<BarLabels>>,
    /// How a linked bar's `<a>` opens; read only where a datum carries an `href`.
    pub link_open: LinkOpen,
    /// A bar on a time scale: how it is sized and how far the scale's range stands off the plot's edges.
    pub time: Option<TimeBars>,
    /// A bar on a numeric x (`bar/continuous.rs`): how it is sized. The x scale is [`ScaleKind::Padded`].
    pub numeric: Option<NumericBars>,
    /// A bar on dates a point scale spaces (`bar/time_x.rs`: `Indexed::Point`): the dates are bands of padding 1 whose centers
    /// the bars stand on, each as wide as the law gives at one step.
    pub point: Option<PointBars>,
    /// The engine's plot of this bar has no height, so every bar is flat and it raises `ERR-CHART-PAINTED-NO-MARKS`
    /// (`collapsed_bars`): a `normalize` stack that labels its totals, or a `center` stack of negatives alone (it piles
    /// magnitudes upward from 0, so its domain tops out at 0 unless an authored domain reaches above it), over a measure that is not all zero.
    pub flat: bool,
    /// A bar torn at an outlier (`style.outliers.variant: torn_with_cap`); `None` draws every bar whole.
    pub torn: Option<Box<TornOutlier>>,
    /// A bar past its value-axis maximum (`style.outliers.variant: torn`); `None` draws every bar to its value.
    pub off_chart: Option<Box<OffChart>>,
    /// What the engine's plot-height estimates read of this bar; `None` on a layer's bar mark, which has none.
    pub height: Option<Box<PlotHeight>>,
    /// The ribbons joining the bars of adjacent categories; `None` where `ribbons.visible` is off.
    pub ribbons: Option<Box<Ribbons>>,
    /// A horizontal bar's names stand one line above their bars, the plane's rows a name row tall (`style.charts.bar.labels_above`).
    pub names_above: bool,
    /// The theme's ceiling on a category bar's thickness; `None` where none is authored or the bar's own `size` or `max_size`, or a
    /// facet, sets the thickness (the engine reads it only for a lone plot of bars it sizes itself).
    pub max_thickness: Option<MaxThickness>,
}

/// A ceiling on the thickness of a category bar, in pixels or as a percent of the plot's extent across the bars (`style.charts.bar.max_thickness`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cap {
    Px(f64),
    Percent(f64),
}

impl Cap {
    /// The cap in pixels on a plot whose extent across the bars is `plot_extent`.
    pub fn px(self, plot_extent: f64) -> f64 {
        match self {
            Self::Px(px) => px,
            Self::Percent(percent) => percent / 100.0 * plot_extent,
        }
    }
}

/// The plot shrinks along the category axis until a bar is this thick (`style.charts.bar.max_thickness`): a horizontal bar's cap is a
/// share of the plot's width, a column's of its height, and `None` leaves columns uncapped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaxThickness {
    pub horizontal: Cap,
    pub vertical: Option<Cap>,
}

/// The facts of a bar `bar.py` reads for its plot-height floor (`WARN-PLOT-HEIGHT-BELOW-MINIMUM`) and for
/// the stacked legend's yield check; the estimates themselves are layout's, over the card's width.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotHeight {
    /// The color field's distinct values; 0 with no `color:`.
    pub series: usize,
    /// The legend's entries the floor charges, before the legend's symbol limit.
    pub floor_entries: usize,
    /// The subtitle's font size, when the chart has a subtitle (`subtitle_cost_px` adds Vega's padding).
    pub subtitle: Option<f64>,
    /// `axis_title_cost_px` of the axis on the horizontal rail: its font size and padding, 0 when it is hidden.
    pub axis_title: f64,
    /// The bar stacks (`stack` is not `none`): its legend never counts as a top legend toward the floor, and a vertical one's can yield.
    pub stacked: bool,
    /// The card's sizing, which `estimate_cartesian_plot_height` reads at the card's width.
    pub sizing: Sizing,
}

/// A bar's size on a numeric x: the law over the pixels the closest pair of x values stands apart, which the
/// plot's width and the padded domain it settles decide (`bar_width::bar_px`).
#[derive(Debug, Clone, PartialEq)]
pub struct NumericBars {
    pub width: crate::plot::bar_width::ContinuousWidth,
    /// The closest pair of distinct x values' gap, in x units.
    pub min_step: f64,
}

/// A bar's width on a point scale of dates: the law over the pixels one step spans (the closest pair is the first two dates, so
/// adjacent), or its ceiling where a lone date has no pair.
#[derive(Debug, Clone, PartialEq)]
pub struct PointBars {
    pub width: crate::plot::bar_width::ContinuousWidth,
    pub paired: bool,
    /// A grouped `color:`: the bands are not padded between (a band scale of the dates), every series' bar stands on the one extent of
    /// the law's width over a band, and each value label sits in its series' sub-band.
    pub grouped: bool,
    /// The outer padding of the point scale, in steps: the scale's pixel padding capped at one step.
    pub padding: f64,
    /// The dates are instants, not calendar buckets: their bars take no second stroke pass.
    pub instants: bool,
}

/// A bar chart torn at `break_value`: the value axis ends there, each bar crossing it is torn, and each end above it
/// floats as a labeled cap in a band beyond the plot (`torn_break`).
#[derive(Debug, Clone, PartialEq)]
pub struct TornOutlier {
    pub break_value: f64,
    /// The fraction of the plot's value-axis length the cap band takes beyond the tear.
    pub band: f64,
    /// A cap's length along the value axis, as a multiple of the bar's thickness.
    pub cap: f64,
    /// What each segment end's cap prints, keyed by the end's value: the bars' own format, never a template or `field:`.
    pub texts: Vec<(f64, String)>,
    /// The texts are a run beside a house SI value axis, which layout repaints with the value labels' (`LabelRun`).
    pub run: Option<LabelRun>,
    /// The caps' labels' face: the value labels', drawn or not.
    pub family: String,
    /// The face's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    pub color: Option<String>,
    /// The ink of a cap label with no color of its own: the board's text color as is, as main's cap labels take it.
    pub ink: String,
    pub weight: Option<FontWeightValue>,
}

/// A bar chart whose bars run past the value axis' maximum (`bar/off_chart.rs`): each such bar is cut at its card's top edge (a
/// horizontal bar's, the right one), ends in a torn edge, and names its value in a label inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct OffChart {
    /// The scale's larger bound: a bar whose value is past it is cut.
    pub max: f64,
    /// What hover redraws at true length (`style.outliers.reveal`).
    pub reveal: Reveal,
    /// What each cut bar's label prints, keyed by the bar's value: the bars' own format, never a template or `field:`.
    pub texts: Vec<(f64, String)>,
    /// The texts are a run beside a house SI value axis, which layout repaints with the value labels' (`LabelRun`).
    pub run: Option<LabelRun>,
    /// The labels' face: the value labels', drawn or not.
    pub family: String,
    /// The face's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    pub color: Option<String>,
    /// The ink of a label with no color of its own: the board's text color.
    pub ink: String,
    /// The board's hex `style.roles.ink`, which no label ink moves.
    pub board_ink: Option<String>,
}

/// What hover redraws of a torn bar at true length (`style.outliers.reveal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reveal {
    Bar,
    Chart,
}

/// A bar's size on a time scale (`bar/time_x.rs`: `Sizing`).
#[derive(Debug, Clone, PartialEq)]
pub struct TimeBars {
    pub sizing: TimeSizing,
    /// The pixels the scale keeps off each plot edge (`continuous_pad_px`, or the axis's `scale.padding`). A bar layer over a
    /// line's time scale carries 0: its scale's inset is the line's own, which layout measures.
    pub pad: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TimeSizing {
    /// A bar that kept its `timeUnit` spans its bucket, `band_width` of it, centered; an authored `size`
    /// centers on the bucket instead.
    Bucket,
    /// As wide as its bucket's bar, centered on its instant: a bar layer under a scatter's points.
    Centered,
    /// A bar centered on its instant (`Sizing::Instant`): as wide as the law's step over the closest pair of
    /// distinct instants' pixel gap, or its ceiling when there is no pair. `closest` is that pair, in days.
    Instant { width: crate::plot::bar_width::ContinuousWidth, closest: Option<(f64, f64)> },
}

/// What layout needs of a stack beyond each segment's span: a `center` span carries a magnitude,
/// so the raw sign that picks a segment's sign layer and its rounded end rides here, and so do the rows the
/// stack's hover band extends for.
#[derive(Debug, Clone, PartialEq)]
pub struct BarStack {
    /// The rows whose value is negative; each category's outermost segment of either sign layer rounds its end.
    pub negative: std::collections::HashSet<RowRef>,
    /// The one row of each near-zero pile that the engine's hover band extends (`HoverBand::stacked`): the band
    /// layer is drawn only when there is one, and never over a `center` stack.
    pub carriers: std::collections::HashSet<RowRef>,
    /// Each valued row's place in its pile, baseline first: the order the hover band lists a pile's rows in.
    pub slots: std::collections::HashMap<RowRef, usize>,
    /// The (bucket, series) pairs of a dated stack with no valued row, which the hover band draws a target for all the same.
    pub imputed: Vec<ImputedCell>,
    /// A colorless stack: one bar per pile, which the engine still strokes twice and rounds like a plain bar's sign layers.
    pub colorless: bool,
}

/// A dated stack's pair with no valued row: its bucket, its place in the pile and its hover text.
#[derive(Debug, Clone, PartialEq)]
pub struct ImputedCell {
    pub band: usize,
    pub slot: usize,
    pub label: String,
}
/// A bar's `type: bar` layer's mark: its own bar mark (the chart's `marks.bar` with the layer's over it), which
/// the engine draws centered on the whole band at its own width, uncapped and never split into columns; its segments pile
/// on their band.
#[derive(Debug, Clone, PartialEq)]
pub struct BarLayerMark {
    pub bars: BarStyle,
    /// The layer's `color:` splits its rows: each segment's mark names its color value.
    pub split: bool,
    /// The layer paints under the plot's clip: the shared scale leaves the bars' zero baseline out of its domain
    /// (`layer_clip`), where a segment may run past the plot.
    pub clip: bool,
}

/// What a value-label layer is to the engine (`value_label_layers`): the authored or anchored labels, the
/// genuine-zero labels of bars too short to see, or a stack's totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    /// The authored labels: one per labeled bar or stacked segment, stamped as value labels.
    Values,
    /// Unauthored (`labels.visible: auto`) labels of a plain bar, which print only where a bar is too short to
    /// see; layout decides which (`layout::plot::bar_labels::zero_layer_drawn`).
    Zero,
    /// A stack's totals above its piles (`total_label`, or anchored labels on a stack): never flipped or hidden, and
    /// not stamped as value labels.
    Total,
}

/// One text layer over a bar: how its labels sit and read, and the labels themselves. The face is what the engine
/// sets on the text mark: the family and size `render/engine.py` resolves, and the color, weight and slant the
/// labels' own font authors (a stack total's font is whole, so all three are set).
#[derive(Debug, Clone, PartialEq)]
pub struct BarLabels {
    pub kind: LabelKind,
    /// Where against its bar each label sits; a stack's `above` reads as `top` (`layout`'s `resolved_position`).
    pub position: board_model::style::marks::BarLabelPosition,
    /// The authored `dx` and `dy`; `None` leaves the position's own offset.
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    pub family: String,
    /// The face's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    /// `None` takes the position's own ink (the canvas inside the bar, the series or neutral ink outside).
    pub color: Option<String>,
    /// The ink of a label outside its bar with no series color to take (`Placed::label_ink`).
    pub neutral: String,
    /// The ink a value off its bar reads in, unless it takes its own color or its series'.
    pub rest: String,
    /// The board's hex `style.roles.ink`, which an outside label's series ink keeps as written.
    pub board_ink: Option<String>,
    /// `None` paints at weight 400.
    pub weight: Option<FontWeightValue>,
    /// The `font-style` the text mark carries; `None` writes none.
    pub slant: Option<board_model::style::font::FontSlant>,
    /// Each segment reads its own span: a stacked layer.
    pub stacked: bool,
    /// The labels are a funnel's stages': a `middle` label centers on its bar's span and, where it does not fit the bar's
    /// drawn length or thickness, sits just past the bar's far end.
    pub funnel: bool,
    /// The labels in the order the engine paints them.
    pub sites: Vec<LabelSite>,
    /// The labels are a run beside a house SI value axis, which layout repaints once it draws the axis's ladder.
    pub run: Option<LabelRun>,
    /// The rows whose labels may stay, past their bars' ends, when the labels do not fit their columns, each with its rank: the
    /// place in the theme's anchor list of the first anchor that picks it. Labels that still collide drop from the last rank up.
    /// The third names a row only a turn picks, by its place in its series' prominence (0 the most): the label budget takes
    /// those in that order. `None` keeps every label where it is.
    pub kept: Option<Vec<(RowRef, usize, Option<usize>)>>,
    /// On a hover page, an ordered axis (time, a sequence, numbers on a band) rests on the `kept` labels alone, fitting or not;
    /// named categories keep every label.
    pub anchors_only: bool,
    /// A labeled line layer is drawn over these stack totals: a total whose end it crosses only repeats the line's value.
    pub restated: bool,
    /// The author asked for the labels (`Placed::asks_labels`), so one left out is told.
    pub asked: bool,
    /// Beside another series' values, a layer's bar values past their bar take their series' ink.
    pub series_ink: bool,
}

/// A run of value labels on every mark, with no format of their own, beside a value axis whose house SI format declares
/// the unit: once layout draws the axis's ladder, a ruler on it decides whether the run joins its magnitude
/// (`run_label_format`). Until then the labels print in `format`, the axis's own.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelRun {
    pub format: crate::formats::ResolvedFormat,
    /// What every label of the run prints, which votes its digits.
    pub values: Vec<f64>,
}

/// The ribbons joining each bar to the next category's (`style.marks.bar.ribbons`), which paint under the bars.
#[derive(Debug, Clone, PartialEq)]
pub struct Ribbons {
    /// Per panel: the color is 1:1 with the category, so a ribbon joins a category's bar to the next category's, whatever its series.
    pub by_category: Vec<bool>,
    /// Each ribbon as the two bars it joins, which layout pairs the same way (`RibbonDraft::paint`), with its label's text.
    pub links: Vec<RibbonLink>,
    /// The ribbons' labels where `ribbons.labels.visible`.
    pub face: Option<RibbonFace>,
}

/// One ribbon: the bar it leaves and the bar it flows into, by their rows, and its label's text (`None` when the ribbons
/// carry no labels).
#[derive(Debug, Clone, PartialEq)]
pub struct RibbonLink {
    pub from: RowRef,
    pub to: RowRef,
    pub text: Option<String>,
}

impl Ribbons {
    /// The label text of the ribbon from the bar at row `from` to the one at row `to`.
    pub fn text(&self, from: usize, to: usize) -> Option<&str> {
        self.links.iter().find(|link| link.from.0 == from && link.to.0 == to)?.text.as_deref()
    }
}

/// The font of a ribbon's label: the bar value labels' (`style.marks.bar.labels.font`), whether or not those are drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct RibbonFace {
    pub family: String,
    /// The face's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    /// `None` takes the ink the label's place gives it.
    pub color: Option<String>,
    /// The ink a label inside its ribbon takes when `color` names none (`Placed::label_ink`).
    pub neutral: String,
    /// The board's hex `style.roles.ink`, which a ribbon's label keeps as written.
    pub board_ink: Option<String>,
    pub weight: Option<FontWeightValue>,
}

/// A ranged bar's label under `top`. A row that
/// starts at zero is a plain bar (a waterfall's totals): its value at the tip,
/// which sits inside the bar for a rise and below the baseline for a fall. Any
/// other row prints its signed change, centered on the span, since the label
/// measures the whole bar (`from_zero ? end : (end + start) / 2`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpanLabel {
    FromZero { rises: bool },
    Change { rises: bool },
}

impl SpanLabel {
    /// The sign a change leads with, `+` for a rise and U+2212 for a fall; a bar from zero prints its end bare.
    pub fn lead(self) -> Option<char> {
        match self {
            Self::Change { rises } => Some(if rises { '+' } else { '\u{2212}' }),
            Self::FromZero { .. } => None,
        }
    }

    pub fn rises(self) -> bool {
        let (Self::FromZero { rises } | Self::Change { rises }) = self;
        rises
    }

    /// The value a span label anchors at: `above`
    /// at the tip, `bottom` at the start, `middle` halfway, and `top` at the tip of a
    /// row from zero, else halfway.
    pub fn anchor(self, position: &str, start: f64, end: f64) -> f64 {
        match (position, self) {
            ("above", _) | ("top", Self::FromZero { .. }) => end,
            ("bottom", _) => start,
            _ => (start + end) / 2.0,
        }
    }

    /// `(magnitude, label)` of a bar from `start` to `end`: the number it
    /// prints (the change's size, or the end itself from zero) and how it
    /// reads it.
    pub fn of(start: f64, end: f64) -> (f64, Self) {
        let rises = end >= start;
        if start == 0.0 {
            (end, Self::FromZero { rises })
        } else {
            ((end - start).abs(), Self::Change { rises })
        }
    }
}

/// A ranged bar's span as its label reads it: where the bar starts and ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanReading {
    pub start: f64,
    pub end: f64,
}

impl SpanReading {
    /// How the label reads the span (`SpanLabel::of`).
    pub fn label(self) -> SpanLabel {
        SpanLabel::of(self.start, self.end).1
    }
}

/// One label: the bar it stands on, the value it reads and the text it prints.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelSite {
    /// The row of the bar (or, for a stack total, of the pile's baseline segment) whose band, column and description
    /// the label takes.
    pub row: RowRef,
    /// The value the label prints and its fit reads: the row's measure, or the pile's total.
    pub value: f64,
    /// A stacked segment's `(start, end)`, which its label must fit inside; `None` off a stack.
    pub segment: Option<(f64, f64)>,
    /// The measure value the label anchors at where that is not its value's own place: a colorless centered bar's drawn span.
    pub anchor: Option<f64>,
    /// A ranged bar's span, which anchors and shapes its label (`value` is then the span's magnitude).
    pub span: Option<SpanReading>,
    /// `None` prints a blank mark that still stands for its bar.
    pub text: Option<String>,
    /// The label of a bar cut off the chart (`OffChart`): blank, and it adds no ink to the fit, which the cut bar names itself.
    pub off_chart: bool,
    pub aria: LabelAria,
    /// The mean of the measures of the rows the label's panel holds, which `middle_aligned` halves (a `joinaggregate`
    /// over the rows its panel's subplot reads).
    pub mean: f64,
}

/// How a bar's value label is described.
#[derive(Debug, Clone, PartialEq)]
pub enum LabelAria {
    /// As its bar's hover.
    Bar,
    /// By its own text: beside bar layers the base's labels are described by their x alone.
    Own(String),
    /// Not at all: beside a bar layer and a scatter layer.
    Bare,
}

/// How a line is dashed: solid, by its authored `dasharray` (the series line's alone, never its halo), or by `style.dashes`'
/// strokeDash encoding, one list per series in series order (an empty list is a solid line), which draws the series line, its
/// halo and the legend's swatch and outranks the authored one.
#[derive(Debug, Clone, PartialEq)]
pub enum Dash {
    Solid,
    Authored(Vec<f64>),
    PerSeries(Vec<Vec<f64>>),
}

impl Dash {
    /// The authored `dasharray`, solid where there is none.
    pub fn authored(lengths: Option<Vec<f64>>) -> Dash {
        lengths.map_or(Dash::Solid, Dash::Authored)
    }
}

/// A line mark's walked leaves. Its stroke width, unless authored, and point size are the
/// density-adaptive law's, which layout derives from the cell.
#[derive(Debug, Clone, PartialEq)]
pub struct LineStyle {
    /// Pixels the canvas-colored halo adds to the stroke's width, half on each side; 0 draws no halo.
    pub halo_pad: f64,
    /// The curve through the points of each run.
    pub curve: d3rs::shape::Curve,
    /// The authored stroke width in pixels, over the adaptive one. Zero is the engine's "no stroke": no halo and no
    /// point companions.
    pub width: Option<f64>,
    /// How the series line is dashed.
    pub dash: Dash,
    /// The authored `marks.point.size`, the point's area in square pixels whatever the density (0 draws none); `None` is the
    /// density-adaptive law's.
    pub point_size: Option<f64>,
    /// The `stroke-linecap` of the series line and its halo.
    pub cap: board_model::primitives::LineCap,
    /// The `stroke-linejoin` of the series line and its halo.
    pub join: board_model::primitives::LineJoin,
    /// What the series line is stroked in. A line chart's is always [`EdgeInk::Series`]: its authored stroke
    /// color is the series' own paint. An area edge and a bar's line layer read it.
    pub ink: EdgeInk,
    /// The authored `marks.point.color`, which the points paint in over the series' own.
    pub point_color: Option<String>,
    /// Hollow points (`marks.point.filled: false`): the interior inside a ring in the series' color.
    pub ring: Option<String>,
    /// The authored `marks.point.opacity` (`None` when opaque) and ring `stroke_width` of the chart's own points. A layer's points
    /// are opaque, ringed as wide as its stroke.
    pub point_opacity: Option<f64>,
    pub point_stroke_width: Option<f64>,
    /// `marks.line.connect: true` joins the points across a large gap in x, which the line breaks at otherwise.
    pub connect: bool,
    /// The authored `axis_x.scale.padding` of a continuous x, in pixels: it replaces the edge pad the x range keeps off each plot
    /// edge (0 keeps the edge law).
    pub x_padding: f64,
    /// The value labels over the series' points; only a single-series line binds them.
    pub labels: Option<LineLabels>,
    /// A bar's layer paints under the plot clip (`AreaFrame::clip`): a line's marks as one group, an area's fill where it
    /// leaves the plot.
    pub clip: bool,
    /// The value pair a clipped layer is cut at (`cut_pair`, `layers.rs`): its line keeps its true vertices for the clip to trim, and a
    /// datum outside the pair draws no point, hover or caption.
    pub cut: Option<(f64, f64)>,
    /// How a datum's link opens; the datums' own `href`s are the links.
    pub link_open: LinkOpen,
    /// What the matched `style.conditional` rules set on the point of each row, by [`Datum::series`] and [`Datum::row`]: a row no rule
    /// matched has no entry, and neither has the stand-in a pile gives a series at a column it lacks (another series' row).
    /// A layer's marks are never patched.
    pub patches: std::collections::HashMap<(usize, usize), crate::mark_conditional::MarkPatch>,
    /// The largest point `size` any resolved rule sets, matched or not: the reach the fit reserves for the biggest point a datum can draw
    /// (`point_size_ceiling`), and what draws points on a chart whose density draws none.
    pub point_ceiling: Option<f64>,
    /// The error the engine's plateau fit raises for the authored `dasharray` of a `connect: false` line, which bind raises once the
    /// x bands as a step (the fit exists only there).
    pub unfit_dash: Option<String>,
    /// A step line (a bar's line layer, or a base line over a band x) on a literal `curve: step`: over the band x each row doubles onto its band's two edges
    /// (`step_band.apply_step_band`), drawn `StepAfter`.
    pub band_step: Option<BandStep>,
    /// `style.fill_between`: the fill between the chart's two series, under the lines.
    pub fill_between: Option<FillBetween>,
}

/// What a fill between series is painted in.
#[derive(Debug, Clone, PartialEq)]
pub enum FillBetweenInk {
    /// The canvas's opposite ink: black on a light canvas, white on a dark one.
    Neutral,
    /// The color of the series on top.
    Series,
    /// One color for every stretch.
    One(String),
    /// The first series' stretches, then the second's.
    Two(String, String),
}

/// A fill between a line chart's two series, cut where they cross.
#[derive(Debug, Clone, PartialEq)]
pub struct FillBetween {
    pub ink: FillBetweenInk,
    pub opacity: f64,
}

/// How a step line draws over a band x (a bar's line layer, or a base line) (`line_layer_marks`' `band_step`): `connect: false` makes each band a
/// plateau of its own, `share` wide across the band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandStep {
    /// A bar's layer over a date x: the engine draws only the first run of a connected step, dropping what follows a null.
    pub dated: bool,
    pub disconnected: bool,
    /// The share of its band a plateau spans: the whole band when connected, else `marks.line.disconnected_width`.
    pub share: f64,
    /// The `stroke-linecap` of the plateaus: `disconnected_cap` when disconnected, else the layer's own.
    pub cap: board_model::primitives::LineCap,
}

/// A line's value labels: how they sit and read, and the labels themselves. The face is what the engine sets on the text
/// mark: the family and size of the board's text-mark font unless the labels' own font sets them, and the color, weight and
/// slant the labels' font authors.
#[derive(Debug, Clone, PartialEq)]
pub struct LineLabels {
    /// `top`, `bottom`, `left`, `right` or `middle`: the authored position, `top` where none is.
    pub position: String,
    /// The authored `dx` and `dy`; `None` leaves the position's own offset.
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    /// Nothing positioned the labels (no position, `dx` or `dy`): they start at `top` and may step to a clearer spot.
    pub auto: bool,
    /// The author asked for the labels (`Placed::asks_labels`), so one left out is told.
    pub asked: bool,
    /// The labels print a `labels.field`, which names the points.
    pub names: bool,
    /// The y axis stands on the plot's right, where the last label may take the axis' label channel.
    pub right: bool,
    pub family: String,
    /// The face's OpenType features, painted as `font-feature-settings` and measured with.
    pub features: Vec<String>,
    pub size: f64,
    /// `None` takes the neutral ink, or each series' own where `series_ink` is set.
    pub color: Option<String>,
    /// The ink of a label with no color and no series ink (`Placed::label_ink`).
    pub neutral: String,
    /// A scatter's labels with no authored color take the point's series ink (`series`, or a `color:` channel); a line
    /// derives that from its series count.
    pub series_ink: bool,
    pub weight: Option<FontWeightValue>,
    pub slant: Option<board_model::style::font::FontSlant>,
    /// The labels in the engine's order, each on a datum of the layer.
    pub sites: Vec<LineLabelSite>,
    /// The labels are a run beside a house SI value axis, which layout repaints once it draws the axis's ladder.
    pub run: Option<LabelRun>,
    /// Labels on anchors draw the line's points at the anchored datums alone, sized by the stroke (`anchored_only`): the
    /// layer's datums that keep one.
    pub anchored_only: Option<std::collections::HashSet<(usize, usize)>>,
    /// The `anchored_only` dots draw only where the line's density draws no point.
    pub dense_only: bool,
}

/// One value label of a line: the datum it sits on (an index into its panel's datums) and what it prints; `None` prints a blank mark.
#[derive(Debug, Clone, PartialEq)]
pub struct LineLabelSite {
    /// The panel the label sits in, and its datum's place among that panel's datums.
    pub panel: usize,
    pub datum: usize,
    pub text: Option<String>,
    /// Where the digits stand in `text` when a number format painted it; `None` for any other text, which is never shifted.
    pub digits: Option<crate::formats::DigitRun>,
    /// The datum's own measure value, which orders the labels' placement: an area pile's datum stands at its segment's end.
    pub value: f64,
    /// Its rank by prominence among its series' turns that no other anchor picks (`value_labels::Anchored::turn_rank`), 0 the
    /// most prominent: layout keeps as many as the series' label budget leaves room for.
    pub turn: Option<usize>,
}

/// A scatter layer's point over a bar's bands, as the engine's layer painter draws it (`layer_point`): a circle
/// whatever the point mark's `shape`, at the point mark's size, opaque whatever its `opacity`.
#[derive(Debug, Clone, PartialEq)]
pub struct DotStyle {
    /// The circle's area in square pixels.
    pub size: f64,
    /// `filled: false`: the dot is a ring in its series' paint over this interior fill, drawn at this width.
    pub ring: Option<DotRing>,
    /// How a linked dot's `<a>` opens; a layer over bars takes the chart's.
    pub link_open: LinkOpen,
    /// The layer's own axis cuts the dots where they leave the plot: they stand where the scale puts them, under the plot clip.
    pub clip: bool,
    /// `charts.scatter.marks.point.halo`: the width of the canvas-colored ring each dot draws under itself.
    pub halo: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DotRing {
    pub interior: String,
    pub stroke_width: f64,
}

/// A histogram bar's walked leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct BinStyle {
    /// The top corners' authored radius in pixels.
    pub radius: f64,
    /// The share of a bin's pixel span a bar fills.
    pub band_width: f64,
    /// The color a bin outlines in, and its `color:` legend's square swatches stroke in: the bar's border color as the style settled it.
    pub border: String,
    /// The bin outline's width in pixels; `0` draws none.
    pub border_width: f64,
    /// How a linked bin's `<a>` opens; read only where a datum carries an `href`.
    pub link_open: LinkOpen,
    /// Every segment is unpainted (a one-color scale or null colors alone): the engine raises `ERR-CHART-PAINTED-NO-MARKS`
    /// at the card's width, which layout holds.
    pub paints_nothing: bool,
}

/// A point mark's walked leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct PointStyle {
    /// The authored symbol area in square pixels; `None` is `auto`, which layout sizes by the distinct positions per plot area, up to
    /// [`AUTO_POINT_MAX_AREA`].
    pub size: Option<f64>,
    pub opacity: f64,
    /// The outline width; 0 draws none, as an `auto` width does.
    pub stroke_width: f64,
    /// `filled: false`: the points are rings over the interior fill.
    pub unfilled: Option<Unfilled>,
    /// How a linked point's target opens.
    pub link_open: LinkOpen,
    /// The ring a `style.conditional` rule that unfills a point draws: the mark's interior fill and ring ink, whether or not
    /// the mark is unfilled itself.
    pub hollow: Unfilled,
    /// What the matched `style.conditional` rules set on the point of each row, by [`Datum::row`]: a row no rule matched has no entry.
    pub patches: std::collections::HashMap<usize, crate::mark_conditional::MarkPatch>,
    /// The points' value labels: one per drawn point, placed against what the plot drew (`line_labels`).
    pub labels: Option<LineLabels>,
    /// `style.marks.point.halo`: the width of the canvas-colored ring each solid, opaque point stands on.
    pub halo: Option<f64>,
}

/// How an unfilled point mark paints: an interior fill under a ring in the series color, or in `stroke`.
#[derive(Debug, Clone, PartialEq)]
pub struct Unfilled {
    /// `style.marks.point.fill`, the interior.
    pub interior: String,
    /// The ring's color when the chart has no `color:` channel: the mark's own, Vega-Lite's default.
    /// With a channel the ring takes each series' color.
    pub stroke: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Scale {
    pub kind: ScaleKind,
    pub title: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ScaleKind {
    /// Bars, heatmap rows and columns.
    Band(BandDomain),
    /// A nominal axis of a scatter, one band center per category: d3's point scale, a band scale with
    /// every inner gap, over `padding` of a step outside the first and last band. `field` is the column
    /// the axis reads, which a collision warning names. `as_band` is the engine's `mirror_wants_band`: a line's
    /// mirrored text x compiles as a band scale, laid out with no padding (its centers, floor-snapped ticks and exact
    /// labels are a band's), where every other point scale is d3's point formula.
    /// `inset` is a line's authored `scale.padding`, pixels the range keeps off each end (Vega's point `range` `[pad, width - pad]`); 0 for every other point scale.
    Point { domain: BandDomain, padding: f64, field: String, as_band: bool, round: bool, inset: f64 },
    /// A step line's band axis (`step_band.apply_step_band`): one unpadded band per category or calendar bucket,
    /// each datum standing as a plateau across its band, so layout draws it as the pair of points on the band's
    /// two edges. `field` is the column the axis reads.
    Plateau { domain: BandDomain, field: String, padding: f64 },
    /// A value scale: a number axis on any [`ValueScale`] its domain names.
    Linear(ValueAxis),
    /// A numeric x whose domain depends on the plot's width: Vega pads its range by `pad` px each side, so the
    /// domain is the data widened to stand that far inside, niced. Layout settles the width and resolves it
    /// ([`PaddedAxis::at`]); no domain is known before.
    Padded(PaddedAxis),
    Time(TimeDomain),
    /// A histogram's x axis over a column holding no number: Vega's linear scale over a NaN domain, which bins nothing and ticks nothing.
    /// It has no extent; its description reads "values from NaN to NaN".
    NoNumbers,
}

impl ScaleKind {
    /// Whether `pos` is a position this scale places.
    fn place(&self, pos: &Pos, layer: usize) -> Result<(), Invalid> {
        match (self, pos) {
            (ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. }, Pos::Band(index)) => {
                if *index < domain.keys.len() {
                    Ok(())
                } else {
                    Err(Invalid::PosOutside {
                        layer,
                        index: *index,
                        len: domain.keys.len(),
                    })
                }
            }
            (ScaleKind::Linear(_) | ScaleKind::Padded(_), Pos::Num(_) | Pos::Span(..))
            | (ScaleKind::Time(_), Pos::Time(_)) => Ok(()),
            _ => Err(Invalid::PosKind { layer }),
        }
    }
}

/// Distinct keys in their final order (the band order law), each with its display text.
#[derive(Debug, Clone, PartialEq)]
pub struct BandDomain {
    keys: Vec<Key>,
    text: Vec<String>,
    grain: Option<TimeUnit>,
    /// The month a fiscal year opens in over a dated band; `None` for a calendar year.
    fiscal_start: Option<Month>,
    /// The ink a `style.conditional` rule gives each band's label; empty where none does.
    label_inks: Vec<Option<String>>,
    /// An authored `labels.format` that is a time format, validated: it prints every label of a dated band.
    label_format: Option<String>,
    /// The texts are date labels of the keys, which are the ISO dates a caption lists (a horizontal bar's dates).
    keyed_dates: bool,
    /// The texts are numbers a quantitative channel stands on a band, which a caption speaks in SI form.
    numbers: bool,
}

impl BandDomain {
    pub fn new(keys: Vec<Key>, text: Vec<String>) -> Result<Self, Invalid> {
        if keys.len() != text.len() {
            return Err(Invalid::BandLength { keys: keys.len(), text: text.len() });
        }
        if let Some(key) = duplicate(&keys) {
            return Err(Invalid::BandDuplicate(key));
        }
        Ok(Self { keys, text, grain: None, fiscal_start: None, label_inks: Vec::new(), label_format: None, keyed_dates: false, numbers: false })
    }

    /// The domain with its bands taken in `order`, each a band of this one (an authored `sort:` over dated bands).
    pub fn reordered(&self, order: &[usize]) -> Self {
        let pick = |at: &usize| *at;
        let label_inks = if self.label_inks.is_empty() { Vec::new() } else { order.iter().map(|at| self.label_inks[pick(at)].clone()).collect() };
        Self { keys: order.iter().map(|at| self.keys[*at].clone()).collect(), text: order.iter().map(|at| self.text[*at].clone()).collect(), label_inks, ..self.clone() }
    }

    /// A dated band domain: one band per calendar bucket of `grain` in date order, `buckets` the ISO
    /// date each starts at. Layout speaks the labels (`plot::cartesian::band_axis`).
    pub fn dated(buckets: Vec<String>, grain: TimeUnit, fiscal_start: Option<Month>) -> Result<Self, Invalid> {
        let keys = buckets.iter().cloned().map(Key::Text).collect();
        Ok(Self { grain: Some(grain), fiscal_start, ..Self::new(keys, buckets)? })
    }

    /// This dated domain whose bands speak `text`, one per band: the dates the rows carry, which the engine's calendar ladder
    /// labels (a week's bucket starts on a Monday its rows' dates never name), in place of the buckets' starts.
    pub fn speaking(self, text: Vec<String>) -> Result<Self, Invalid> {
        if text.len() != self.keys.len() {
            return Err(Invalid::BandLength { keys: self.keys.len(), text: text.len() });
        }
        Ok(Self { text, ..self })
    }

    /// This domain narrowed to `keys`, which it holds: the same calendar grain, fiscal start and label format over the
    /// bands a panel's own rows hold.
    pub fn narrowed(&self, keys: Vec<Key>) -> Result<Self, Invalid> {
        let text = keys.iter().map(|key| self.text[self.keys.iter().position(|shared| shared == key).expect("a narrowed band is one of the domain's")].clone()).collect();
        Ok(Self { grain: self.grain, fiscal_start: self.fiscal_start, label_format: self.label_format.clone(), keyed_dates: self.keyed_dates, numbers: self.numbers, ..Self::new(keys, text)? })
    }

    /// This domain whose texts are date labels of its keys.
    pub fn with_keyed_dates(self) -> Self {
        Self { keyed_dates: true, ..self }
    }

    /// The values an axis caption lists: the keys' own dates under date labels, else the texts.
    pub fn listed(&self) -> Vec<String> {
        match self.keyed_dates {
            true => self.keys.iter().map(|key| match key { Key::Text(text) => text.clone(), other => unreachable!("a date label stands over a text key: {other:?}") }).collect(),
            false => self.text.clone(),
        }
    }

    /// The month a fiscal year opens in over a dated band, `None` for a calendar year.
    pub fn fiscal_start(&self) -> Option<Month> {
        self.fiscal_start
    }

    /// This domain whose dated labels print through the validated time format `spec`.
    pub fn with_label_format(self, spec: Option<String>) -> Self {
        Self { label_format: spec, ..self }
    }

    /// The authored time format a dated band's labels print through, if any.
    pub fn label_format(&self) -> Option<&str> {
        self.label_format.as_deref()
    }

    /// This domain whose texts are numbers a quantitative channel stands on a band.
    pub fn with_numbers(self) -> Self {
        Self { numbers: true, ..self }
    }

    /// Whether the texts are numbers a quantitative channel stands on a band.
    pub fn numbers(&self) -> bool {
        self.numbers
    }

    /// This domain whose band labels take `inks`, one per band in domain order.
    pub fn with_label_inks(self, inks: Vec<Option<String>>) -> Self {
        Self { label_inks: inks, ..self }
    }

    /// The ink a rule gives each band's label, in domain order; empty where none does.
    pub fn label_inks(&self) -> &[Option<String>] {
        &self.label_inks
    }

    /// The calendar grain of a dated band: its texts are ISO bucket starts.
    pub fn grain(&self) -> Option<TimeUnit> {
        self.grain
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// Whether every key leads with an ISO calendar date: the engine routes such a band axis to the temporal label layout, which
    /// tilts only at an authored angle (`vertical.rs`: `leading_dates`).
    pub fn all_dates(&self, context: &Context) -> bool {
        self.keys.iter().all(|key| matches!(key, Key::Text(text) if crate::time_axis::TimeAxis::leading_date(&context.zone, text).is_some()))
    }

    pub fn text(&self) -> &[String] {
        &self.text
    }
}

fn duplicate(keys: &[Key]) -> Option<Key> {
    let mut sorted: Vec<&Key> = keys.iter().collect();
    sorted.sort();
    sorted.windows(2).find(|pair| pair[0] == pair[1]).map(|pair| pair[0].clone())
}

/// A value scale: its domain and the format its rungs, ticks and labels print through. Band and
/// point scales print their domain text and a time scale its grain's format, so only these carry one.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueAxis {
    pub domain: ValueDomain,
    pub format: ResolvedFormat,
    /// The engine paints the labels through a ruler, a `tick_label` or a `labelExpr`
    /// (`cartesian::value_axis` decides), which leaves the format's spec as the Vega axis `format`.
    pub composed: bool,
    /// A stacked area's gutter estimate, where it is not the one the domain and format give.
    pub estimate: Option<Box<GutterEstimate>>,
    pub labeling: AxisLabeling,
    /// The axis is an ordinal number x's: its rows stand at the positions `0..n` of the range's ends (a point scale with no padding), where every other
    /// number x keeps its marks a pad inside its edges.
    pub ordinal: bool,
    /// What printed the rungs' texts, which an axis description prints its ends with (`cartesian::axis_text`).
    pub printer: RungPrinter,
}

/// The function that prints a value axis's rungs. A counted ladder prints by its own law whatever this says.
#[derive(Debug, Clone, PartialEq)]
pub enum RungPrinter {
    /// `cartesian::rung_text`. `whole` is the ladder the labels are decided over where it is authored or draws fewer than two rungs; `drawn`
    /// its rungs a ruler is read off, which on a stack include those past the top.
    Baked { whole: Vec<f64>, drawn: Vec<f64> },
    /// [`ResolvedFormat::label_unbaked`].
    Unbaked,
    /// [`ResolvedFormat::paint_tick`] of this format: a log ladder's, whose unformatted x prints in d3's `,` and not the axis's empty format.
    Log(Box<ResolvedFormat>),
    /// `cartesian::layer_text`.
    Layer(LayerPrinter),
}

/// How a layer's own axis prints a rung.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayerPrinter {
    /// Through the format the layer authors.
    Own,
    /// Through the bare spec of the base's format, where the base axis composes its labels ([`ValueAxis::composed`]).
    BaseSpec,
    /// Through the base's format, with no ruler.
    Base,
}

/// A value axis whose domain layout resolves at the plot's width ([`ScaleKind::Padded`]). `axis`'s bounds are the
/// data's own extent, not a drawn domain, and its ladder is a count target, never baked rungs.
#[derive(Debug, Clone, PartialEq)]
pub struct PaddedAxis {
    pub axis: ValueAxis,
    /// The pixels the range keeps off each plot edge.
    pub pad: f64,
    pub rounding: PaddedRounding,
    /// The deepest bite of a torn baseline over this axis: the domain's end nearest zero, if the domain leaves zero out, is
    /// widened past by the bite and its clearance so that end draws as a rung of its own above the paper.
    pub tear: Option<f64>,
    /// A measure axis under an authored domain draws no point outside its padded pair, which the plot's height decides.
    pub cut: Option<Box<PadCut>>,
}

/// What the cut of a padded authored domain warns by: the chart and column it names and, per panel, the range of the rows it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct PadCut {
    pub chart_id: String,
    pub column: String,
    pub panels: Vec<(usize, (f64, f64))>,
}

/// What a padded domain does after Vega's `padLinear` has widened it.
#[derive(Debug, Clone, PartialEq)]
pub enum PaddedRounding {
    /// d3's nice at count 10 (a bar's numeric x): the ladder stays a count target.
    Niced,
    /// The same widening and nice, its ladder re-picked over the result (a scatter's x, which the engine leaves unbaked), at an
    /// authored `count`.
    NicedAt { count: Option<usize>, min_step: Option<f64> },
    /// No rounding (a scatter x with `scale.nice: false`): the domain is the widened extent and its ladder re-picked over it.
    Unrounded { count: Option<usize>, min_step: Option<f64> },
    /// `axis`'s domain and ladder as bound: a torn scatter x, which only the tear widens.
    Fitted,
    /// A measure axis' pad over its [`ValueDomain::unrounded`] extent (`unauthored_measure_domain`): the pad alone, the ladder as bound.
    Widened,
    /// [`PaddedRounding::Widened`], then d3's nice at count 10.
    Rounded,
    /// [`PaddedRounding::Widened`], then rounded clear of the data's own ends (`nice_clear_of_data`).
    Cleared,
    /// A log axis: the domain and ladder of its own law over the data, the pair widened by the pad first (`LogAxis::new`).
    Logged(Box<LogSpec>),
}

/// What a log axis' domain is made of, which a padded one makes again at each plot length.
#[derive(Debug, Clone, PartialEq)]
pub struct LogSpec {
    pub base: f64,
    pub count: usize,
    pub authored: Option<(f64, f64)>,
    pub nice: Option<bool>,
    pub rungs: Option<Vec<f64>>,
    pub format: ResolvedFormat,
}

impl PaddedAxis {
    /// The domain on a plot `width` px across, the tear's widening included: what places a value on the plot.
    pub fn domain_at(&self, context: &Context, width: f64) -> Result<ValueDomain, diagnostic::Diagnostic> {
        let raw = self.axis.domain.bounds.extent;
        let (lo, hi, reason) = match &self.rounding {
            PaddedRounding::Niced | PaddedRounding::NicedAt { .. } => {
                let (lo, hi) = crate::plot::bar_width::padded_domain((raw.lo(), raw.hi()), self.pad, width);
                (lo, hi, BoundsReason::Niced)
            }
            PaddedRounding::Unrounded { .. } => {
                let (lo, hi) = d3rs::zoom::pad_domain((raw.lo(), raw.hi()), width, self.pad, self.axis.domain.scale.transform());
                (lo, hi, BoundsReason::Fitted)
            }
            PaddedRounding::Fitted => (raw.lo(), raw.hi(), self.axis.domain.bounds.reason),
            PaddedRounding::Logged(spec) => {
                let data = self.axis.domain.extent;
                let mut domain = crate::families::cartesian::log_domain(context, spec.base, spec.count, spec.authored, crate::families::cartesian::LogLaw { nice: spec.nice, rungs: spec.rungs.clone(), pad: Some((self.pad, width)) }, &[data.lo(), data.hi()], &spec.format, "padded log domain")?;
                domain.gutter = self.axis.domain.gutter.clone();
                return Ok(domain);
            }
            PaddedRounding::Widened | PaddedRounding::Rounded | PaddedRounding::Cleared => {
                let raw = self.axis.domain.unrounded().map_err(|invalid| diagnostic::diag::err_internal(format!("a padded x resolved to {invalid:?}")))?;
                let (lo, hi) = d3rs::zoom::pad_domain((raw.lo(), raw.hi()), width, self.pad, self.axis.domain.scale.transform());
                // A flat or unreadable pair has nothing to round.
                let rounds = lo < hi;
                match &self.rounding {
                    PaddedRounding::Rounded if rounds => {
                        let (lo, hi) = crate::plot::domain::nice_ends(lo, hi);
                        (lo, hi, BoundsReason::Niced)
                    }
                    PaddedRounding::Cleared if rounds => {
                        let data = self.axis.domain.extent;
                        let (lo, hi) = crate::plot::domain::nice_clear_of_data(lo, hi, (data.lo(), data.hi()), 10, None);
                        (lo, hi, BoundsReason::ClearOfData)
                    }
                    _ => (lo, hi, self.axis.domain.bounds.reason),
                }
            }
        };
        let (lo, hi) = match self.tear.zip(crate::plot::tear::torn_edge_value(lo, hi)) {
            Some((amplitude, edge)) => crate::plot::tear::widen_past(self.axis.domain.scale.transform(), (lo, hi), edge, crate::plot::tear::pad(amplitude) / width),
            None => (lo, hi),
        };
        let extent = Extent::new(lo, hi).map_err(|invalid| diagnostic::diag::err_internal(format!("a padded x resolved to {invalid:?}")))?;
        Ok(ValueDomain { bounds: Bounds { extent, reason }, ..self.axis.domain.clone() })
    }

    /// [`PaddedAxis::domain_at`] before a tear widens it: the domain the ladder is chosen over.
    pub fn fitted_at(&self, context: &Context, width: f64) -> Result<ValueDomain, diagnostic::Diagnostic> {
        Self { tear: None, ..self.clone() }.domain_at(context, width)
    }

    /// The axis on a plot `width` px across. The ladder is the fitted domain's: a tear adds room, not rungs.
    pub fn at(&self, context: &Context, width: f64) -> Result<ValueAxis, diagnostic::Diagnostic> {
        let mut domain = self.domain_at(context, width)?;
        if let PaddedRounding::Unrounded { count, min_step } | PaddedRounding::NicedAt { count, min_step } = &self.rounding {
            domain.ladder = crate::families::scatter::x_ladder(context, (*count, *min_step), &self.fitted_at(context, width)?, &self.axis.format, &self.axis.labeling)?;
        }
        Ok(ValueAxis { domain, ..self.axis.clone() })
    }
}

/// What decides how the engine labels an axis's ladder beyond the ladder itself: whether its ticks
/// stack in a column, an authored `labels.expr`, the label font and whether it is tabular, whether
/// the digits are start-anchored and whether a literal SI spec is only right-aligned
/// (`build_resolved_axis`), and the chart the errors it raises name.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisLabeling {
    pub chart_id: String,
    pub family: String,
    pub column_forming: bool,
    /// The value axis runs from its high end (`y_reverse`, or a descending authored domain).
    pub reversed: bool,
    pub label_expr: bool,
    pub tabular: bool,
    pub start_anchored: bool,
    /// The align the engine bakes (`labels.align` of the resolved axis): `force_right` or the authored one, its
    /// `inward` and `outward` resolved against the edge.
    pub align: Option<&'static str>,
    /// A raw d3 spec that is only right-aligned prints each tick literally: it takes no ruler.
    pub literal_forced_right: bool,
    /// The style key the axis is authored under, which an error names (`axis_x`, `axis_y`).
    pub axis_key: &'static str,
}

/// What the engine's `estimated_gutter` measures on a stacked area: the raw rows' extent (not the pile's totals), painted
/// through the resolved format a `normalize` pile's `.0%` pin has not yet replaced.
#[derive(Debug, Clone, PartialEq)]
pub struct GutterEstimate {
    pub rows: Extent,
    pub format: Option<ResolvedFormat>,
    /// The engine bakes no tick values on the axis though the ladder is fixed (a normalized bar draws its
    /// quartiles, never bakes them), so the estimate sizes a right gutter over it too.
    pub unbaked: bool,
    /// The base of a log axis: the engine sizes a log axis's gutter by this estimate too, over the powers of the base
    /// across the raw extent rather than the zero-extended linear ladder.
    pub log_base: Option<f64>,
    /// The engine bakes the gutter as the labels' own `labelPadding`, so they anchor on its near edge (a histogram's count axis
    /// whose authored `labels.align` names its own side over an authored domain).
    pub measured: bool,
}

impl ValueAxis {
    /// Whether this is an independent panel that holds no value: its lone `0` tick, which a bar's axis starts
    /// past the padding where every other family ends it at the gutter.
    pub fn holds_no_value(&self) -> bool {
        self.domain.bounds.reason == BoundsReason::Empty
    }

    /// Whether no value feeds this independent panel's axis, which Vega draws over an infinite domain with no tick.
    pub fn is_unfed(&self) -> bool {
        self.domain.bounds.reason == BoundsReason::Unfed
    }
}

/// The continuous scale type a value axis is authored on (`scale.continuous.type`), its parameters
/// read, the one place the type lives: layout positions every mark through [`Self::transform`] and
/// the axis description names the scale by [`Self::name`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueScale {
    Linear,
    Log { base: f64 },
    Pow { exponent: f64 },
    Sqrt,
    Symlog { constant: f64 },
}

impl ValueScale {
    /// The d3 transform the scale maps through (`scaleSqrt` is `scalePow` at 0.5).
    pub fn transform(self) -> d3rs::scale::Transform {
        use d3rs::scale::Transform;
        match self {
            ValueScale::Linear => Transform::Identity,
            ValueScale::Log { base } => Transform::Log { base },
            ValueScale::Pow { exponent } => Transform::Pow(exponent),
            ValueScale::Sqrt => Transform::Pow(0.5),
            ValueScale::Symlog { constant } => Transform::Symlog(constant),
        }
    }

    pub fn is_log(self) -> bool {
        matches!(self, ValueScale::Log { .. })
    }

    /// Vega's name for the scale type, as an axis description speaks it (`domainCaption`).
    pub fn name(self) -> &'static str {
        match self {
            ValueScale::Linear => "linear",
            ValueScale::Log { .. } => "log",
            ValueScale::Pow { .. } => "pow",
            ValueScale::Sqrt => "sqrt",
            ValueScale::Symlog { .. } => "symlog",
        }
    }
}

/// A value axis as data: layout reads one domain, with the exact bounds the axis pins.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueDomain {
    pub scale: ValueScale,
    /// The shared-scale union: base, unpinned layers, annotations.
    pub extent: Extent,
    pub zero: Zero,
    /// The headroom the pins apply; a log axis applies none, so it is 0.
    pub headroom: f64,
    pub authored: Option<Authored>,
    pub ladder: Ladder,
    /// Exact lower bound the scale takes instead of rounding; `None` leaves it to the scale.
    pub min: Option<Pin>,
    /// Exact upper bound, likewise.
    pub max: Option<Pin>,
    /// The scale's final bounds, as layout uses them: niced, pinned or authored. Layout
    /// picks `BySize` rungs inside them and never nices.
    pub bounds: Bounds,
    /// Where they differ from `bounds`, the rungs that size a right axis's gutter: resolve's exact ladder of a shared
    /// scale a layer re-nices after the gutter was measured.
    pub gutter: Option<Gutter>,
}

/// What a right axis's gutter is measured over: the rungs of the ladder inside `bounds`. `rungs` is the scale as resolve baked
/// it before a layer re-niced it, labeled as that ladder labels them (the affix an anchor wears sits on its own end rung);
/// `None` reads the axis's own ladder.
#[derive(Debug, Clone, PartialEq)]
pub struct Gutter {
    pub bounds: Extent,
    pub rungs: Option<Vec<Rung>>,
}

impl ValueDomain {
    /// Runs the scale from its high end to its low end, as an authored descending `domain` does: its extent stays the
    /// one it drew.
    pub fn reverse(&mut self) {
        let extent = self.authored.map_or(self.bounds.extent, |authored| authored.extent);
        self.authored = Some(Authored { extent, reversed: true });
    }

    /// The extent the scale rounds outward from: the authored domain, else the data's with zero joined when the axis anchors it,
    /// each end a pin overwrites (`unauthored_measure_domain`).
    pub fn unrounded(&self) -> Result<Extent, Invalid> {
        if let Some(authored) = self.authored {
            return Ok(authored.extent);
        }
        let (lo, hi) = (self.extent.lo, self.extent.hi);
        let (near, far) = if matches!(self.zero, Zero::Anchored | Zero::Pinned(true)) { (lo.min(0.0), hi.max(0.0)) } else { (lo, hi) };
        Extent::new(self.min.map_or(near, |pin| pin.value), self.max.map_or(far, |pin| pin.value))
    }

    /// The gutter ladder of this domain when `exact`, the same scale before its layers re-niced it, ends elsewhere.
    pub fn gutter_of(&self, exact: &ValueDomain) -> Result<Option<Gutter>, Diagnostic> {
        let bounds = exact.bounds.extent;
        if bounds == self.bounds.extent {
            return Ok(None);
        }
        let Ladder::Fixed(ladder) = &exact.ladder else {
            return Err(diag::err_internal("the exact ladder a gutter measures over is fixed"));
        };
        Ok(Some(Gutter { bounds, rungs: Some(ladder.rungs().to_vec()) }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub extent: Extent,
    pub reason: BoundsReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundsReason {
    /// d3's nice at count 10 over the extent below: the default with no pin, no authored
    /// domain, no stack and no vertical bar, or an authored `scale.nice: true` over any.
    Niced,
    /// [`Self::Niced`] by a layer's shared scale from a zero floor over an authored ladder: the ladder keeps every rung below the
    /// floor, which Vega never draws but the fit counts as ink (`nice_shared_scale`, `bar/domain.rs`).
    LayerNiced,
    /// The data's own extent (zero included when anchored), not niced: a vertical bar,
    /// or an authored `scale.nice: false`.
    Fitted,
    /// A pinned end stands as is; the other end is the data's (or zero), not niced.
    Pinned,
    /// `scale.domain`, as authored.
    Authored,
    /// A stack's own extent, not niced.
    Stacked,
    /// A data-fitted extent clear of zero, niced at the axis's tick count and pushed one step
    /// past a data value on a non-zero edge (`plot::domain::nice_clear_of_data`).
    ClearOfData,
    /// An independent panel that holds no value: Vega's zero-span domain widened one unit each way
    /// (`plot::domain::empty_panel`).
    Empty,
    /// An independent scatter panel no value feeds: Vega leaves its scale at `[Infinity, -Infinity]`, which ticks nothing. `extent`
    /// holds the zero-span stand-in, since an [`Extent`] is finite.
    Unfed,
}

/// An authored `scale.domain`. `extent` is sorted; `reversed` keeps the author's direction.
/// A line's held view of one negative value off zero also sets it: the engine's scale descends from the value to its headroom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Authored {
    pub extent: Extent,
    pub reversed: bool,
}

/// An exact domain bound and why it is pinned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pin {
    pub value: f64,
    pub reason: PinReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinReason {
    /// The data edge expanded by `scale.headroom` (0 pins the data edge itself).
    Headroom,
    /// A mixed-sign axis whose format step floor would round the bottom rung below the data.
    FormatFloor,
    /// A zero stack's top, flush with its tallest total.
    FlushTop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zero {
    Anchored,
    Free,
    /// `scale.zero` authored: `true` includes zero, `false` excludes it.
    Pinned(bool),
}

/// The data half of the tick ladder; layout prints nothing the ladder does not name.
#[derive(Debug, Clone, PartialEq)]
pub enum Ladder {
    /// `scale.values`, verbatim.
    Authored(Vec<Rung>),
    /// `ticks.count` set (or `"auto"` = 6): size-free, except that an `auto` ladder carries the ladder of every step it may draw at, for layout to
    /// pick from by the plot's length (`FixedLadder::at_length`).
    Fixed(FixedLadder),
    /// A ladder layout picks over the domain it settles: the step picker's at the authored `ticks.count`, else by the plot's
    /// length (`d3rs::ticks::spacing_ticks`), never finer than `min_step` (a count axis's is 1).
    BySize { min_step: Option<f64>, count: Option<usize> },
    /// A bar's numeric x: [`Ladder::BySize`]'s rungs, each spelled on its own.
    Counted(Option<usize>),
    /// A log axis's rungs: d3's loggish ticks at the count Vega ticks it at, each carrying its text. Not
    /// size-dependent, and (the engine bakes no ladder for it) no floor to read. `cadence` is set when the
    /// rungs are d3's own, so layout picks which print by mantissa cadence; clear when the author chose the
    /// values, where every rung is a candidate under the plain overlap rule.
    Log { rungs: Vec<Rung>, cadence: bool },
    /// A date measure's time axis (a `y_start:` span over dates, in day numbers): d3's calendar ticks at the count Vega
    /// ticks it (`count`, where `ticks.count` is set; else by the axis length), each labeled by its coarsest calendar boundary.
    /// The bounds are the data's exact extent.
    Dates { count: Option<usize> },
    /// No data-chosen ticks: independent multiples.
    None,
}

/// A fixed tick ladder: every rung inside its bounds.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedLadder {
    rungs: Vec<Rung>,
    bounds: Extent,
    undrawn: Vec<Rung>,
    /// The whole baked ladder spelled as one column, its ruler's anchor on its own top rung: what the engine sizes a right gutter
    /// over, where the drawn ladder stops short of that top.
    baked: Vec<Rung>,
    /// `ticks.count: auto` only: each step the axis may draw at (`d3rs::ticks::candidate_steps`), with its ladder.
    by_step: Vec<(f64, FixedLadder)>,
}

impl FixedLadder {
    pub fn new(rungs: Vec<Rung>, bounds: Extent) -> Result<Self, Invalid> {
        if let Some(rung) = rungs.iter().find(|rung| !(bounds.lo..=bounds.hi).contains(&rung.value)) {
            return Err(Invalid::RungOutside { value: rung.value });
        }
        Ok(Self { baked: rungs.clone(), rungs, bounds, undrawn: Vec::new(), by_step: Vec::new() })
    }

    /// Rungs the engine baked and sized the gutter over but never draws (`nice_shared_scale`'s filter).
    pub fn with_undrawn(mut self, undrawn: Vec<Rung>) -> Self {
        self.undrawn = undrawn;
        self
    }

    pub fn with_steps(mut self, by_step: Vec<(f64, FixedLadder)>) -> Self {
        self.by_step = by_step;
        self
    }

    /// Every step an `auto` axis may draw at, with its ladder; none for a count the author set.
    pub fn steps(&self) -> &[(f64, FixedLadder)] {
        &self.by_step
    }

    /// The ladder an axis `length` px long draws over the domain `lo..=hi`: of the steps baked, the one whose gridlines sit nearest
    /// `target` px apart (`d3rs::ticks::pick_by_spacing`). This ladder where none was baked (a count the author set).
    #[allow(clippy::disallowed_methods, reason = "the pick by plot length among baked steps")]
    pub fn at_length(&self, length: f64, (lo, hi): (f64, f64), spacing: d3rs::ticks::Spacing) -> &FixedLadder {
        let slack = (hi - lo) * 1e-9;
        let choices: Vec<(f64, usize, f64)> = self
            .by_step
            .iter()
            .map(|(step, ladder)| {
                let inside: Vec<f64> = ladder.rungs.iter().map(|rung| rung.value).filter(|value| lo - slack <= *value && *value <= hi + slack).collect();
                (*step, inside.len(), (inside.iter().copied().fold(lo, f64::max) - lo) / (hi - lo))
            })
            .collect();
        d3rs::ticks::pick_by_spacing(&choices, length, hi - lo, spacing).and_then(|at| self.by_step.get(at)).map_or(self, |(_, ladder)| ladder)
    }

    pub fn undrawn(&self) -> &[Rung] {
        &self.undrawn
    }

    pub fn with_baked(mut self, baked: Vec<Rung>) -> Self {
        self.baked = baked;
        self
    }

    pub fn baked(&self) -> &[Rung] {
        &self.baked
    }

    pub fn rungs(&self) -> &[Rung] {
        &self.rungs
    }

    pub fn bounds(&self) -> Extent {
        self.bounds
    }
}

/// A tick value and its text, printed by the ruler law (RL §3f).
#[derive(Debug, Clone, PartialEq)]
pub struct Rung {
    pub value: f64,
    pub text: String,
    /// The invisible padding a rung wears; layout measures it.
    pub pad: Option<Pad>,
}

/// The invisible padding a rung's `text` wears at byte `at`, where its digits end and any suffix starts, so a column
/// stands its digits on one decimal mark and its suffixes in one lane. It is measured in the labels' face, so bind cannot
/// spell it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pad {
    pub at: usize,
    /// The deepest fraction in the column, whose width a shallower number pads to; 0 where every depth agrees.
    pub precision: usize,
    /// The magnitude word whose width the rung reserves (`compose_suffix_reservation`): a ruler's tick that does not wear it.
    pub reserve: Option<String>,
}

/// A rung's printed text and its padding, before it meets its tick value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spelling {
    pub text: String,
    pub pad: Option<Pad>,
}

impl Spelling {
    pub fn plain(text: String) -> Self {
        Self { text, pad: None }
    }
}

impl Rung {
    pub fn spelled(value: f64, spelling: Spelling) -> Self {
        Self { value, text: spelling.text, pad: spelling.pad }
    }
}

/// A closed, finite numeric range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    lo: f64,
    hi: f64,
}

impl Extent {
    pub fn new(lo: f64, hi: f64) -> Result<Self, Invalid> {
        if lo.is_finite() && hi.is_finite() && lo <= hi {
            Ok(Self { lo, hi })
        } else {
            Err(Invalid::Extent { lo, hi })
        }
    }

    pub fn lo(self) -> f64 {
        self.lo
    }

    pub fn hi(self) -> f64 {
        self.hi
    }
}

/// How an authored time domain holds its ends, (low, high): `open` follows the data (the pinned day there is the data's own, which the
/// axis widens to annotations as it does with no pin).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PinEnds {
    pub open: [bool; 2],
}

#[derive(Debug, Clone)]
pub struct TimeDomain {
    /// The x column the axis reads, which a collision warning names.
    pub field: String,
    /// Each x parsed once.
    pub axis: TimeAxis,
    /// The detected grain, or the authored one. `None` is the engine's continuous temporal
    /// axis: no grain detected (fewer than two distinct dates, or no calendar cadence).
    pub unit: Option<TimeUnit>,
    /// Why the x-type law dropped `unit`'s grain, when it did: the engine then draws its own ticks
    /// (`keeps_dropped_grain_ladder` picks the curated ladder or d3's). `unit` still names the
    /// grain; `Some` implies `unit` is `Some`: an axis with no grain has none to drop.
    pub grain_drop: Option<GrainDrop>,
    /// After the calendar gap fill (`axis_x.fill`).
    pub buckets: Vec<Instant>,
    pub fiscal_start: Option<Month>,
    /// An authored `labels.format` that is a time format: it prints every label of a grained axis.
    pub label_format: Option<String>,
    /// The board's redefinition of the header grain's `date_<grain>` name: it prints every datum's date in place of the grain's own text.
    pub header_format: Option<String>,
    /// `style.conditional`'s rules on the x column, each testing a tick label's own date and, where it sets one,
    /// painting the label in its color.
    pub label_rules: Option<TimeLabelRules>,
    /// The days annotations place at a point on x, and the end of the last bucket a bar layer spans: the axis spans them as it
    /// spans data (`widen`).
    pub anchored: Vec<f64>,
    /// The days a grained axis spans exactly, past the data's own: where a layer's date puts an end of the engine's extent (the
    /// floored start of its bucket, and the bucket's end for a bar layer), which the span's own one-bucket step does not reach.
    pub reach: Vec<f64>,
    /// The grain a hover header names where the engine's own tooltip detects it over the rows' dates, whatever the axis's authored
    /// `time_unit` (a bar on a time scale); `None` leaves the axis's grain to name it.
    pub header_unit: Option<Option<TimeUnit>>,
    /// The extent in days the axis is pinned to instead of the data's own: an authored `scale.continuous.domain` sets it, and
    /// any other law that fixes the ends can.
    pub pinned: Option<(f64, f64)>,
    /// What `pinned` leaves to the data and to a variable (`TimeDomain::pin`).
    pub ends: PinEnds,
    /// The pixels an authored `scale.padding` keeps off each plot edge (a scatter's), in place of the points' own edge pad.
    pub pad: Option<f64>,
}

type LabelRule = (board_model::chart::conditional_formatting::Predicate, Option<String>);

/// The conditional rules that color a time axis' labels: a rule on the x column tests a label's own date, a rule on any other column
/// tests the rows the label names. The later match's color wins, columns in name order.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeLabelRules {
    pub x_field: String,
    pub family: &'static str,
    pub columns: Vec<TimeLabelColumn>,
    /// The day each source row stands on, `NaN` where its x reads no date.
    pub row_days: Vec<f64>,
    /// The detected grain of the data's own buckets.
    pub data_unit: Option<TimeUnit>,
}

/// One column's rules and the cell each source row holds of it (`None` for a row of another measure's series).
#[derive(Debug, Clone, PartialEq)]
pub struct TimeLabelColumn {
    pub column: String,
    pub rules: Vec<LabelRule>,
    pub cells: Vec<Option<Option<serde_json::Value>>>,
}

impl TimeLabelRules {
    /// Rules on the x column alone, each testing a label's own date.
    pub fn on_x(family: &'static str, column: &str, rules: Vec<LabelRule>) -> Self {
        Self { x_field: column.to_string(), family, columns: vec![TimeLabelColumn { column: column.to_string(), rules, cells: Vec::new() }], row_days: Vec::new(), data_unit: None }
    }

    /// Whether a rule on a column other than x colors the labels: such a rule reads the rows a label names.
    pub fn reads_rows(&self) -> bool {
        self.columns.iter().any(|column| column.column != self.x_field)
    }

    /// The color of the label `text` at `day` (days since the epoch). A rule on x tests the label's `YYYY-MM-DD` text; a rule on
    /// another column tests the rows the label names: those on its own bucket, or, when the labels are coarser than the data
    /// (`coarse`), those from its day up to `next`, the day the following label starts.
    pub fn fill(&self, context: &Context, text: &str, day: f64, (next, coarse): (f64, bool)) -> Result<Option<&str>, Diagnostic> {
        let (year, month, date) = d3rs::calendar::civil_from_days(day.floor() as i64);
        let tick = serde_json::Value::String(format!("{year:04}-{month:02}-{date:02}"));
        let named: Vec<usize> = if !self.reads_rows() {
            Vec::new()
        } else if coarse {
            (0..self.row_days.len()).filter(|&row| day <= self.row_days[row] && self.row_days[row] < next).collect()
        } else {
            let bucket = day.floor();
            let named: Vec<usize> = (0..self.row_days.len()).filter(|&row| bucket <= self.row_days[row] && self.row_days[row] < bucket + 1.0).collect();
            // With no cadence no phase check can excuse a missing row, so a label without one is refused.
            let first = self.row_days.iter().copied().find(|day| !day.is_nan());
            let phase = |unit, day: f64| day - crate::temporal::floor_day(context.week_start, day as i64, unit) as f64;
            let off_buckets = match (self.data_unit, first) {
                (Some(unit), Some(first)) => phase(unit, first) != phase(unit, bucket),
                (None, _) => true,
                (Some(_), None) => false,
            };
            if named.is_empty() && off_buckets {
                let column = self.columns.iter().find(|column| column.column != self.x_field).map_or("", |column| column.column.as_str());
                return Err(diag::err_conditional_axis_label_rule(column, format!("the label {text:?} sits between two of the data's buckets; key the rule on the x column instead")));
            }
            named
        };
        let mut fill = None;
        for entry in &self.columns {
            let column = entry.column.as_str();
            let value: Option<&serde_json::Value> = if column == self.x_field {
                Some(&tick)
            } else {
                // A label reads its rows' value of the column only when they all agree: several rows that disagree would need
                // combining, which a label never does.
                let mut values = named.iter().filter_map(|&row| entry.cells[row].as_ref()).map(Option::as_ref);
                let Some(first) = values.next() else { continue };
                if values.any(|value| value != first) {
                    return Err(diag::err_conditional_axis_label_rule(
                        column,
                        format!("the label {text:?} names several rows whose {column} differs (its period spans several x values, or several series share it); key the rule on the x column instead"),
                    ));
                }
                first
            };
            let hits = crate::conditional::matching(&entry.rules, |(predicate, _)| predicate, column, value, self.family)?;
            fill = hits.into_iter().fold(fill, |fill, (_, color)| color.as_deref().or(fill));
        }
        Ok(fill)
    }
}

/// Why a time axis's calendar grain is dropped from its labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrainDrop {
    /// The x-type law drops the grain: banding at it would synthesize more empty buckets than
    /// the ordinal scaffold budget allows (`ordinal_scaffold_within_budget`). The engine labels
    /// such an axis by its curated ladder when `fill_grain` stays a calendar grain, else by d3's ticks.
    ScaffoldBudget,
    /// The author set `axis_x.time_unit: none`: the law's `fill_grain` is `Grain::None`, so
    /// the engine draws d3's ticks, not the curated ladder.
    AuthoredNone,
    /// The author set `axis_x.type: nominal` over dates: the same d3 ticks as [`Self::AuthoredNone`], but Vega's `labelOverlap: parity`
    /// stays on, thinning crowded labels.
    AuthoredNominal,
}

/// A calendar month, 1 through 12.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month(u8);

impl Month {
    pub fn new(month: u8) -> Result<Self, Invalid> {
        if (1..=12).contains(&month) {
            Ok(Self(month))
        } else {
            Err(Invalid::Month(month))
        }
    }

    pub fn get(self) -> u8 {
        self.0
    }
}

/// One decoded cell, the value a category, band or panel is keyed by.
///
/// Equality and order are by value within a variant; across variants the order is
/// the declaration order and nothing is equal (the declared column type picks one
/// variant per column, so `Int(1)` and `Num(1.0)` never meet). A float or decimal and a
/// date are their wire text, the engine's partition identity (a value's canonical JSON):
/// `2` and `2.0` are two keys, as are two spellings of one instant (`2024-01-01T00:00:00Z`
/// and `2024-01-01T00:00:00+00:00`). They order by value, then text.
#[derive(Debug, Clone)]
pub enum Key {
    Null,
    Bool(bool),
    Int(i64),
    Num { value: f64, text: String },
    Text(String),
    Date { instant: Instant, text: String },
}

impl Key {
    fn rank(&self) -> u8 {
        match self {
            Key::Null => 0,
            Key::Bool(_) => 1,
            Key::Int(_) => 2,
            Key::Num { .. } => 3,
            Key::Text(_) => 4,
            Key::Date { .. } => 5,
        }
    }
}

fn cmp_num(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan()))
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Key::Bool(a), Key::Bool(b)) => a.cmp(b),
            (Key::Int(a), Key::Int(b)) => a.cmp(b),
            (Key::Num { value: a, text: x }, Key::Num { value: b, text: y }) => cmp_num(*a, *b).then_with(|| x.cmp(y)),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            (Key::Date { instant: a, text: x }, Key::Date { instant: b, text: y }) => {
                cmp_num(a.at, b.at).then_with(|| x.cmp(y))
            }
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.rank().hash(state);
        match self {
            Key::Null => {}
            Key::Bool(b) => b.hash(state),
            Key::Int(i) => i.hash(state),
            Key::Num { text, .. } => text.hash(state),
            Key::Text(s) => s.hash(state),
            Key::Date { text, .. } => text.hash(state),
        }
    }
}

/// The place each series takes among its plot's, in the order of the palette slot its color takes (ties in series order). A line
/// palette's styles and a dash pattern's lists go out in it, so a series wears the style of its color's slot whichever carries it.
pub fn style_ranks(slots: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let slots: Vec<usize> = slots.into_iter().collect();
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&series| slots[series]);
    let mut ranks = vec![0; slots.len()];
    for (rank, series) in order.into_iter().enumerate() {
        ranks[series] = rank;
    }
    ranks
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub key: SeriesKey,
    /// `field_labels`, humanized wide labels.
    pub display: String,
    /// The palette slot the series paints: the plan's seat for its value, or its position among the field's values. A
    /// patterned series takes its motif from it (`category_paint`).
    pub slot: usize,
    /// The series' `(step, span)` on a pattern ladder or line palette when a `category[N]` pin seats its field: its slot and the
    /// board scale's span of slots. `None` keeps the series' own position among the chart's.
    pub rung: Option<(usize, usize)>,
    pub paint: Paint,
    /// The label ink companion of `paint`, readable on the chart's canvas.
    pub ink: Rgba,
    /// The color string as the palette spelled it: a layer caption in the series' color keeps its spelling.
    pub authored: Option<String>,
    /// The color is a chrome token the theme paints in the ink (`gray_series: light_ink`): `paint` is that ink, and a bar or area draws it as
    /// the canvas under an ink outline.
    pub gray: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Solid(Rgba),
    /// A color painted as its own CSS text on a mark and its swatch: a translucent one as the author spelled it, or a continuous scale's `rgb(r, g, b)`.
    Verbatim { rgba: Rgba, css: String },
}

impl Paint {
    pub fn rgba(&self) -> Rgba {
        match self {
            Paint::Solid(rgba) | Paint::Verbatim { rgba, .. } => *rgba,
        }
    }

    /// The paint as SVG writes it: a translucent color in its authored spelling, `none` for the clear paint of a series whose color is
    /// null (Vega paints it with no stroke or fill), else the opaque hex.
    pub fn css(&self) -> String {
        match self {
            Paint::Verbatim { css, .. } => css.clone(),
            Paint::Solid(rgba) if rgba.3 == 0.0 => "none".to_string(),
            Paint::Solid(rgba) => color::rgb01_to_hex(rgba.0, rgba.1, rgba.2),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SeriesKey {
    /// A color column's raw value.
    Value(Key),
    /// A wide `y` measure's column.
    Measure(String),
    /// A layer's name.
    Layer(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Panels {
    Single,
    Grid(Grid),
}

impl Panels {
    /// How many panels a layer holds datums for.
    pub fn count(&self) -> usize {
        match self {
            Panels::Single => 1,
            Panels::Grid(grid) => grid.panel_count(),
        }
    }
}

/// An index into a layer's per-panel lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    Shared,
    Independent,
    /// Each panel holds its own category axis because it holds fewer categories than the chart; where the card cannot afford
    /// the extra axes the engine keeps the one shared axis ([`Plane::on_shared_y`]).
    Narrowed,
}

/// The width a panel takes when the facet chrome leaves the card none: the theme's default view width for the x scale
/// (`multiples::panel_width`, `view_width`). `key` names the theme's setting, which is unset when `width` is `None`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewWidth {
    pub width: Option<f64>,
    pub key: &'static str,
}

/// The product of row and column values, row-major; an empty combination's cell is `None`.
/// An axis the chart does not facet on is `None`, so a real null facet value (`Key::Null`)
/// never stands for an absent axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    rows: Option<Vec<Key>>,
    cols: Option<Vec<Key>>,
    cells: Vec<Option<PanelId>>,
    x: Sharing,
    y: Sharing,
    mirror: bool,
    view: ViewWidth,
}

impl Grid {
    /// At least one axis is faceted; row and column keys are distinct; the drawn cells' panel
    /// ids must run `0, 1, 2, …` in cell order.
    pub fn new(
        rows: Option<Vec<Key>>,
        cols: Option<Vec<Key>>,
        cells: Vec<Option<PanelId>>,
        x: Sharing,
        y: Sharing,
        mirror: bool,
        view: ViewWidth,
    ) -> Result<Self, Invalid> {
        if rows.is_none() && cols.is_none() {
            return Err(Invalid::GridNoAxis);
        }
        let (row_keys, col_keys) = (rows.as_deref().unwrap_or_default(), cols.as_deref().unwrap_or_default());
        if let Some(key) = duplicate(row_keys).or_else(|| duplicate(col_keys)) {
            return Err(Invalid::GridDuplicate(key));
        }
        let span = |axis: &Option<Vec<Key>>| axis.as_ref().map_or(1, Vec::len);
        let expected = span(&rows) * span(&cols);
        if cells.len() != expected {
            return Err(Invalid::GridCells { expected, got: cells.len() });
        }
        if !cells.iter().flatten().enumerate().all(|(i, id)| id.0 == i) {
            return Err(Invalid::GridPanels);
        }
        Ok(Self { rows, cols, cells, x, y, mirror, view })
    }

    /// The row axis's values, then the column axis's, each `None` when that axis is not faceted.
    pub fn tracks(&self) -> (Option<&[Key]>, Option<&[Key]>) {
        (self.rows.as_deref(), self.cols.as_deref())
    }

    /// The grid with its panels' measure scales shared or their own.
    pub fn with_y(self, y: Sharing) -> Self {
        Self { y, ..self }
    }

    pub fn rows(&self) -> Option<&[Key]> {
        self.rows.as_deref()
    }

    pub fn cols(&self) -> Option<&[Key]> {
        self.cols.as_deref()
    }

    pub fn cells(&self) -> &[Option<PanelId>] {
        &self.cells
    }

    pub fn panel_count(&self) -> usize {
        self.cells.iter().flatten().count()
    }

    pub fn x(&self) -> Sharing {
        self.x
    }

    pub fn y(&self) -> Sharing {
        self.y
    }

    pub fn mirror(&self) -> bool {
        self.mirror
    }

    pub fn view(&self) -> ViewWidth {
        self.view
    }
}

/// A resolved annotation anchor value: a number, or an ISO date (`YYYY-MM-DD[THH:MM[:SS]]`).
/// `Text` is a category a mark prints
/// (`{{ value }}`) and is never an anchor's scalar: a category anchors as [`AnnotationAnchor::Category`].
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(untagged)]
pub enum AnnotationScalar {
    Number(f64),
    Date(String),
    Text(String),
}

/// Where a rule or band sits on an axis.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnotationAnchor {
    Value { value: AnnotationScalar },
    /// A slot of a category axis.
    Category { value: String },
    /// A `None` bound runs to the domain edge.
    Range { from: Option<AnnotationScalar>, to: Option<AnnotationScalar> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Rule,
    Band,
    Note,
    Trend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationPlane {
    Background,
    Foreground,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationStroke {
    /// `auto` is picked from the rule's `ladder` at layout.
    pub color: String,
    pub width: f64,
    pub dasharray: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationRule {
    pub opacity: f64,
    pub stroke: AnnotationStroke,
    /// Grays an `auto` stroke and label pick from, canvas end first; empty on a fixed stroke.
    pub ladder: Vec<String>,
    /// Gridline colors an `auto` pick keeps clear of; empty on a fixed stroke.
    pub avoid: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationRect {
    pub opacity: f64,
    pub fill: String,
    pub stroke: Option<AnnotationStroke>,
    /// A note's enclosure inset around its text box, px; a band has none.
    pub padding: Option<f64>,
    /// Whether the fill paints as a halftone.
    pub halftone: bool,
}

/// A length that is a pixel count or the engine's to pick at layout (`auto`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnnotationSize {
    Auto,
    Px(f64),
}

impl serde::Serialize for AnnotationSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            AnnotationSize::Auto => serializer.serialize_str("auto"),
            AnnotationSize::Px(px) => serializer.serialize_f64(*px),
        }
    }
}

/// A note's connector or a trend's curve.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationLine {
    pub opacity: f64,
    pub curve: &'static str,
    pub stroke: AnnotationStroke,
    /// A connected note's anchor-to-text distance, px; a trend has none.
    pub length: Option<f64>,
}

/// A trend's interval band.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationArea {
    pub opacity: f64,
    pub fill: String,
}

/// The circle around a note's anchor. `auto` clears the chart's point marks by the text gap, which
/// layout knows (`max(point_radius + 4, 6)`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationCircle {
    pub opacity: f64,
    pub radius: AnnotationSize,
    pub stroke: AnnotationStroke,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationFont {
    pub family: Vec<String>,
    /// The slot's OpenType features; an empty list is left off the wire.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    pub size: f64,
    pub weight: f64,
    pub style: &'static str,
    pub line_height: f64,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationBoxStroke {
    pub color: String,
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationBox {
    pub visible: bool,
    pub fill: String,
    pub opacity: f64,
    pub padding: f64,
    pub radius: f64,
    pub stroke: Option<AnnotationBoxStroke>,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct AnnotationPosition {
    pub edge: &'static str,
    pub align: &'static str,
    pub overlay: bool,
    /// The edge came from `auto`: placement may move the text to another side.
    pub auto_edge: bool,
    /// The align came from `auto`: placement may move the text along an edge's spots.
    pub auto_align: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationText {
    pub font: AnnotationFont,
    /// Canvas-colored stroke width behind the text, px; 0 draws none.
    pub halo: f64,
    pub halo_opacity: f64,
    /// Draw the halo only on text that overlaps a bar, point or area fill.
    pub halo_over_marks: bool,
    #[serde(rename = "box")]
    pub frame: AnnotationBox,
    pub position: AnnotationPosition,
    pub dx: f64,
    pub dy: f64,
    /// The wrap measure of a frame note's or a trend's text; `auto` is measured at layout.
    pub max_width: Option<AnnotationSize>,
    /// A trend's text takes at most this share of the plot's width beside the plot.
    pub max_share: Option<f64>,
}

/// The marks an annotation draws: a rule's `rule`, a band's `rect`, a note's `rect`, `line` and
/// `circle`, a trend's `line` and `area`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationStyle {
    pub rule: Option<AnnotationRule>,
    pub rect: Option<AnnotationRect>,
    pub line: Option<AnnotationLine>,
    pub area: Option<AnnotationArea>,
    pub circle: Option<AnnotationCircle>,
    pub text: AnnotationText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationConnector {
    None,
    Line,
    Arrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationEnclose {
    Circle,
    Rect,
}

/// A trend's fitted samples, x ascending.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnnotationTrend {
    pub line: Vec<(AnnotationScalar, f64)>,
    /// `(x, low, high)` at the same x values as `line`.
    pub interval: Option<Vec<(AnnotationScalar, f64, f64)>>,
}

/// An annotation over a single-series chart on its base y scale, with every value resolved: the
/// payload (Python's `ResolvedAnnotation`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Annotation {
    /// Position in the authored list.
    pub index: usize,
    #[serde(rename = "type")]
    pub kind: AnnotationKind,
    pub plane: AnnotationPlane,
    pub x: Option<AnnotationAnchor>,
    pub y: Option<AnnotationAnchor>,
    pub text: Option<String>,
    /// What `text` was rendered from, so the axis' own format can print its `{{ value | format }}` once the ladder is known.
    #[serde(skip)]
    pub text_source: Option<AnnotationTextSource>,
    pub connector: AnnotationConnector,
    pub enclose: Option<AnnotationEnclose>,
    pub trend: Option<AnnotationTrend>,
    pub style: AnnotationStyle,
    /// The `layers:` entry whose own y axis the annotation's y sits on; `None` for the base axis.
    #[serde(skip)]
    pub layer: Option<usize>,
    /// The anchors (x, y) its hover tip names when they are another's than its own: a rule's tip reads the chart's first annotation of its
    /// index, so a computed anchor (`max()`) tips every panel with the first panel's value.
    #[serde(skip)]
    pub tip: Option<(Option<AnnotationAnchor>, Option<AnnotationAnchor>)>,
    /// The panel a computed anchor resolved over, the only one that draws it; `None` draws on every panel (`_Draft`'s panel).
    #[serde(skip)]
    pub panel: Option<usize>,
    /// Set when a layout must reserve the numbered-rules key from the start.
    #[serde(skip)]
    pub numbered: std::sync::OnceLock<()>,
}

/// An annotation's text template with the value and series it renders over.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationTextSource {
    pub template: String,
    pub value: Option<AnnotationScalar>,
    pub series: Option<String>,
    pub colored: bool,
    /// The value sits on the y axis, whose ladder prints it; an x value's own axis is not ported.
    pub on_y: bool,
}
