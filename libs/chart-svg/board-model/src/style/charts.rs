//! The per-chart-type style map and the shared chart configuration.
//!
//! `PieChartStylePatch` and `BarChartStylePatch` are not models: the donut slot is
//! `Patch<PieChartStyle>` and the funnel slot `Patch<BarChartStyle>`. The `title` slot
//! is the total [`ChartTitleStyle`]: Python's sparse patch only meant "copy `Style.title`". The root
//! redeclares `padding` and `background` and takes `key` as the total model, where a family
//! holds a sparse override, so it lists the painted fields itself instead of flattening them.
//! The legacy mark keys are refused in parse: `label` and `map` are unknown keys here,
//! and the migration registry tells their story.

use crate::facet::Color;
use crate::primitives::{BorderStyle, ColorStyle};
use crate::style::area::AreaChartStyle;
use crate::style::axis::{
    AxisXStyle, AxisYStyle, BandAxisStyle, BaseAxisStyle, QuantitativeAxisStyle, TooltipStyle,
};
use crate::style::bar::BarChartStyle;
use crate::style::board::{ChartTitleStyle, PaddingStyle};
use crate::style::callout::CalloutChartStyle;
use crate::style::category_colors::CategoryColorBinding;
use crate::style::category_patterns::CategoryPatternBinding;
use crate::style::font::FontStyle;
use crate::style::geoshape::GeoshapeChartStyle;
use crate::style::heatmap::HeatmapChartStyle;
use crate::style::histogram::HistogramChartStyle;
use crate::style::key::ChartsKeyStyle;
use crate::style::kpi::KpiChartStyle;
use crate::style::layout::PlotStyle;
use crate::style::line::LineChartStyle;
use crate::style::marks::GlobalMarksStyle;
use crate::style::pie::PieChartStyle;
use crate::style::point_map::PointMapChartStyle;
use crate::style::scatter::ScatterChartStyle;
use crate::style::spark_bar::SparkBarChartStyle;
use crate::style::table::{SupportTableStyle, TableChartStyle};
use indexmap::IndexMap;
use model_core::{Patch, Shared};
use model_derive::Model;

/// Whether a chart visually answers "what am I pointing at", beyond the tooltip.
///
/// Hovering a mark recedes the others so the one under the cursor stands out. Bar, histogram,
/// pie/donut, and heatmap charts recede their other marks; line, area, and scatter instead draw
/// a datum marker plus a drop line down to the axis, since receding a stroke reads as an
/// interruption rather than emphasis. A family that does not yet answer the question ignores the
/// switch rather than half-answering it.
///
/// The drop lines' color, width and dash: each theme draws them in its own annotation rule color,
/// 1 px wide and dotted, so they read apart from data series and gridlines.
///
/// The browser runtime reads `visible` and `recede_contrast`, and the engine reads the same pair
/// to bake the receded look of a mark a board variable does not select, so changing either
/// changes the rendered SVG of a board that holds one. The drop line's paint stays runtime-only.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(recede_contrast, gt = 1)))]
pub struct HoverEmphasisStyle {
    /// Whether hovering a mark visually emphasizes it; theme always provides this.
    pub visible: bool,
    /// WCAG contrast ratio against the chart's canvas that a receded bar/arc is mixed down to while another mark is hovered. A mark already at or below it stays as it is.
    pub recede_contrast: f64,
    /// Color of the vertical drop line from a hovered line/area datum down to its axis.
    pub drop_line_color: Color,
    /// Width, in pixels, of the vertical drop line from a hovered line/area datum down to its axis.
    pub drop_line_width: f64,
    /// Dash pattern, in pixels, of the drop lines a hovered datum draws to its axes. Lines are round-capped, so a short dash such as [0.1, 2.5] draws dots.
    pub drop_line_dash: Vec<f64>,
    /// The value scale a chart draws over its marks: on a page a person can hover, shown while the pointer is over the card.
    pub details: HoverDetailsStyle,
}

/// A chart's value scale drawn over its marks: gridlines and the scale labels beside them. On a page a person can hover it
/// is hidden until the pointer is over the card; a static render (an SVG file, a PNG or a PDF) draws it at rest. Nothing
/// else drawn moves for it.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct HoverDetailsStyle {
    /// Whether a chart draws its value scale details.
    pub visible: bool,
    /// Color of the details' gridlines.
    pub color: Color,
    /// How far, in pixels, every gridline runs past the marks at both ends.
    pub overhang: f64,
    /// The details' gridlines.
    pub grid: HoverDetailsGridStyle,
    /// The details' scale labels.
    pub labels: HoverDetailsLabelsStyle,
}

/// The details' gridlines.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct HoverDetailsGridStyle {
    /// Width, in pixels, of a gridline.
    pub width: f64,
    /// Width, in pixels, of the gridline at zero.
    pub zero_width: f64,
    /// The most gridlines the details draw.
    pub count: u32,
}

/// The details' scale labels, set beside their gridline.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct HoverDetailsLabelsStyle {
    /// Gap, in pixels, between a scale label and the end of its gridline.
    pub inset: f64,
    /// Scale label font overrides.
    #[model(inherit_slot = "Style.charts.font")]
    pub font: FontStyle,
}

/// Registry of all chart-type styles plus shared chart configuration.
///
/// Most shared chart fields (padding, aspect_ratio, min_height, max_height, key) are
/// populated by theme YAML at the global `charts:` level and serve as the cascade source for
/// per-family defaults. `font`/`border` are declared directly here: only families with a
/// hand-drawn per-chart card render surface consume a per-family font/border. `tooltip` lives
/// here as the sole authoritative slot. `height` and `width` are not in the style cascade: they
/// live only at chart root in the authored YAML.
///
/// The `marks:` block holds global mark defaults (tier 1 of the three-tier mark cascade).
#[derive(Debug, Clone, PartialEq, Model)]
pub struct ChartsStyle {
    /// Preferred chart width in pixels.
    #[model(inherit = "Style.charts.preferred_width")]
    pub preferred_width: f64,
    /// Padding as {top, right, bottom, left} in pixels, never one number.
    #[model(local)]
    pub padding: PaddingStyle,
    /// Chart canvas background; takes the board background while unset.
    #[model(inherit = "Style.background")]
    pub background: String,
    /// Chart aspect ratio (width/height).
    #[model(inherit = "Style.charts.aspect_ratio")]
    pub aspect_ratio: f64,
    /// Minimum chart height in pixels.
    #[model(inherit = "Style.charts.min_height")]
    pub min_height: f64,
    /// Maximum chart height in pixels.
    #[model(inherit = "Style.charts.max_height")]
    pub max_height: f64,
    /// Chart color scales: categorical palette and/or gradient.
    pub color: ColorStyle,
    /// Chart-level font overrides.
    #[model(inherit_slot = "Style.font")]
    pub font: FontStyle,
    /// Border around every chart card: `{width, color, radius}` or `'1px solid #ccc'`. Omit the key for no border; callout cards keep their own.
    pub border: BorderStyle,
    /// Title style for every chart's title.
    #[model(inherit_slot = "Style.title")]
    pub title: ChartTitleStyle,
    /// Board-wide category colors as `<column>: {values: {<value>: color}}`. Pins a category to one swatch across every chart on the board.
    #[model(default_empty)]
    pub category_colors: IndexMap<String, CategoryColorBinding>,
    /// Board-wide category patterns as `<column>: {values: {<value>: motif}}`. Pins a category to one pattern motif across every chart that draws patterns; a value not listed draws flat.
    #[model(default_empty)]
    pub category_patterns: IndexMap<String, CategoryPatternBinding>,
    /// Board-wide chart tooltip style.
    pub tooltip: TooltipStyle,
    /// Board-wide switch for hover emphasis on charts.
    pub hover_emphasis: HoverEmphasisStyle,
    /// Ordered list of Vega-Lite strokeDash arrays for line-family categorical encoding; None disables dash emission.
    #[model(absent = "solid lines")]
    pub dashes: Option<Vec<Vec<u32>>>,
    /// Fallback chart height in pixels when aspect-ratio sizing is unavailable.
    pub default_chart_height: f64,
    /// Placeholder table height in pixels; replaced by data-aware row-count sizing at render time.
    pub default_table_height: f64,
    /// Fraction of chart width usable for axis labels (0–1); labels are tilted when full labels exceed this width.
    pub label_usable_ratio: f64,
    /// Shared axis style applied to all axes before per-axis overrides.
    pub axis: BaseAxisStyle,
    /// X-axis style overrides applied after the shared axis. Unset fields fall back to style.charts.axis.
    #[model(local)]
    pub axis_x: Patch<AxisXStyle>,
    /// Y-axis style overrides applied after the shared axis. Unset fields fall back to style.charts.axis.
    #[model(local)]
    pub axis_y: Patch<AxisYStyle>,
    /// Quantitative axis style overrides applied after axis_x/axis_y. Unset fields fall back to style.charts.axis.
    #[model(local)]
    pub axis_quantitative: Patch<QuantitativeAxisStyle>,
    /// Band (category) axis style overrides applied after axis_x/axis_y. Unset fields fall back to style.charts.axis.
    #[model(local, default_empty)]
    pub axis_band: Patch<BandAxisStyle>,
    /// Plot dimensions, border and fill: the databox inside the axes.
    pub plot: PlotStyle,
    /// Global mark defaults (tier-1 of the marks cascade).
    pub marks: GlobalMarksStyle,
    /// Bar chart style; histogram has its own block.
    pub bar: Shared<BarChartStyle>,
    /// Funnel recipe, applied over `bar`: a board's bar or funnel style reaches every funnel, and `funnel` styles funnels only.
    #[model(absent = "no funnel recipe: a funnel is the plain bar", local)]
    pub funnel: Option<Patch<Shared<BarChartStyle>>>,
    /// Line chart style.
    pub line: Shared<LineChartStyle>,
    /// Area chart style.
    pub area: Shared<AreaChartStyle>,
    /// Scatter chart style.
    pub scatter: Shared<ScatterChartStyle>,
    /// Histogram chart style.
    pub histogram: Shared<HistogramChartStyle>,
    /// Heatmap chart style.
    pub heatmap: Shared<HeatmapChartStyle>,
    /// Geoshape (choropleth) chart style.
    pub geoshape: Shared<GeoshapeChartStyle>,
    /// Point map chart style.
    pub point_map: Shared<PointMapChartStyle>,
    /// Pie/donut chart style.
    pub pie: Shared<PieChartStyle>,
    /// Donut overrides, applied over `pie`: a board's pie or donut style reaches every donut, and `donut` styles donuts only.
    #[model(absent = "no donut overrides: a donut is the plain pie", local)]
    pub donut: Option<Patch<Shared<PieChartStyle>>>,
    /// How every chart names its series.
    pub key: ChartsKeyStyle,
    /// KPI card chart style.
    pub kpi: Shared<KpiChartStyle>,
    /// Table chart style.
    pub table: Shared<TableChartStyle>,
    /// Spark_bar (full-chart horizontal bar) style.
    pub spark_bar: Shared<SparkBarChartStyle>,
    /// Attached support_table strip style.
    pub support_table: SupportTableStyle,
    /// Callout chart-family style for type:callout and runtime fallback cards.
    pub callout: Shared<CalloutChartStyle>,
}
