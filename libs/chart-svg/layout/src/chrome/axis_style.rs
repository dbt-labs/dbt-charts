//! The resolved axis slices every plot family reads: gridlines, their baseline rule and tear, and
//! the axis title's style.

use serde::Deserialize;
use serde_json::Value;


use super::axis_labels::AxisLabels;
use super::axis_ladder::{RulerConfig, TickLabelConfig};
use super::font::Font;

/// Vega's `config.axis.translate`: every axis group is drawn half a pixel in
/// from its anchor so 1px strokes land on a pixel boundary.
pub const AXIS_TRANSLATE: f64 = 0.5;

#[derive(Deserialize, Clone)]
pub struct AxisGrid {
    pub visible: Option<bool>,
    pub opacity: Option<f64>,
    /// Authored gridline dash pattern (VL `gridDash`).
    #[serde(default)]
    pub dash: Option<Vec<f64>>,
    pub width: Option<f64>,
    pub color: Option<String>,
    /// The baseline/threshold reference-line style, on every axis, not just the measure one.
    /// `Option` for the same leniency as this struct's other fields; a payload always bakes it.
    #[serde(default)]
    pub threshold: Option<AxisGridThreshold>,
    /// `None` draws no tear.
    #[serde(default)]
    pub torn_baseline: Option<TornBaselineStyle>,
}

/// RJ Andrews' "tear up your baseline": when a value domain excludes zero,
/// the edge nearest the off-screen zero is torn like paper so it cannot be
/// read as a floor at zero. Line charts tear the y-axis and ranged bars their
/// value axis; every other family ignores it.
#[derive(Deserialize, Clone)]
pub struct TornBaselineStyle {
    pub enabled: bool,
    /// The deepest bite into the plot, in px.
    pub amplitude: f64,
}

#[derive(Deserialize, Clone)]
pub struct AxisGridThreshold {
    pub color: Option<String>,
    pub width: Option<f64>,
    pub visible: Option<bool>,
}

/// An axis title's resolved style. The title as placed, text and all, is
/// [`crate::plot::value_axis::AxisTitle`].
#[derive(Deserialize, Clone)]
pub struct AxisTitleStyle {
    pub font: Font,
    pub padding: Option<f64>,
    pub visible: Option<bool>,
}

/// The widest line of a (possibly wrapped) axis title as Vega measures it
/// (shaped), for the extent it reaches past the plot.
pub fn widest_title_line(title: &AxisTitleStyle, text: &str, fonts: &impl crate::chrome::font::ShapedWidth) -> Result<f64, String> {
    text.split('\n').try_fold(0.0_f64, |widest, line| {
        fonts
            .shaped_width(line, measure::Typeface::plain(title.font.family_or("sans-serif")), title.font.size_or(11.0))
            .map(|w| widest.max(w))
    })
}

/// The axis domain line (VL `domain`), hidden by the theme.
#[derive(Deserialize, Clone)]
pub struct AxisLine {
    pub visible: Option<bool>,
    pub width: Option<f64>,
    pub color: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct AxisTicks {
    pub visible: Option<bool>,
    pub color: Option<String>,
    pub width: Option<f64>,
    pub length: Option<f64>,
    pub count: Option<f64>,
    /// The resolved measure-axis `ticks.step`: Vega-Lite's `tickMinStep`,
    /// set where the axis's fixed-decimal format cannot tell closer ticks
    /// apart and no ladder is baked (`tick_step`,
    /// `bake_tick_ladder`). Read by the unbaked
    /// measure-axis ladders, through `cartesian::unbaked_ticks`, and, beside
    /// `time_unit`, as the authored calendar step of a temporal x axis.
    #[serde(default)]
    pub step: Option<f64>,
    /// The authored x-axis `ticks.time_unit`: a calendar-bucketing grain that
    /// names the d3 interval Vega draws ticks at (with `step`),
    /// `axis.tickCount: {interval, step}`.
    /// Read by every family that draws a temporal x axis; a quantitative or
    /// band x ignores it.
    #[serde(default)]
    pub time_unit: Option<String>,
    /// Axis-group offset from the plot edge — emitted as the
    /// VL `axis.offset` (1.0 on the themed category axis, absent on value
    /// axes), so it shifts the whole label gutter outward.
    #[serde(default)]
    pub offset: Option<f64>,
}

/// The edge an x axis hangs from (`axis_x.position`). Every distance away from the plot,
/// the tick, the label row and the title, flips sign on the top edge; the labels anchor
/// on their `bottom` baseline there instead of `top`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum XEdge {
    Bottom,
    Top,
}

// ── Axis style (the slice of ResolvedAxisStyle the scaffold reads) ────────

#[derive(Deserialize, Clone)]
pub struct AxisStyle {
    pub grid: AxisGrid,
    #[serde(default)]
    pub line: Option<AxisLine>,
    pub ticks: AxisTicks,
    pub labels: AxisLabels,
    pub title: AxisTitleStyle,
    pub position: Option<String>,
    #[serde(default)]
    pub scale: Value,
    /// Pre-baked tick positions from the Python resolver (may be empty).
    #[serde(default)]
    pub tick_values: Vec<f64>,
    pub domain_max: Option<f64>,
    pub domain_min: Option<f64>,
    /// Ruler overlay: when present, overrides labels.format for this axis.
    #[serde(default)]
    pub ruler: Option<RulerConfig>,
    /// Non-compacting sibling of `ruler` — set when the tick ladder does not
    /// abbreviate. Mutually exclusive with `ruler`.
    #[serde(default)]
    pub tick_label: Option<TickLabelConfig>,
    /// Temporal cadence field — unsupported in Rust renderer.
    #[serde(default)]
    pub time_unit: Option<Value>,
    /// Authored `axis_x.type` (`resolve_authored_x_type`) — deserialize-only: `"ordinal"` forces `resolve_cartesian_x_type`
    /// ordinal (and `pin_sorted_domain` sorts) on a shape this port's own
    /// categorical gate would otherwise treat as temporal and
    /// leave unsorted; `"temporal"` forces the OPPOSITE — `pin_sorted_
    /// domain` no-ops — on a shape this port's own gate would otherwise
    /// treat as categorical and sort.
    #[serde(default)]
    pub r#type: Option<String>,
    /// Fiscal-year-start month (1=Jan..12=Dec) for year/yearquarter bucket
    /// anchoring. Required: always present on the resolved axis (1 =
    /// calendar convention, the default for every axis except an authored
    /// x-axis override), the same way its non-defaulted neighbors
    /// (`grid`, `ticks`, `labels`, `position`) are — a fixture stale enough
    /// to lack it fails to deserialize loudly, matching every other
    /// always-baked theme value on this struct.
    pub fiscal_year_start_month: u8,
    /// Calendar unit (`year`, `yearquarter`, `yearmonth`, `yearweek`) to the
    /// strftime spec the board redefined that grain's `date_<grain>` name to
    /// (`ResolvedAxisStyle.grain_formats`); an unredefined grain is absent.
    #[serde(default)]
    pub grain_formats: std::collections::BTreeMap<String, String>,
    /// How the axis fills a synthesized (missing) time bucket's measures
    /// (`axis_x.fill`: `"null"`, `"zero"`, an interpolation); the band
    /// axis's bucket completion keys off it.
    #[serde(default)]
    pub fill: Option<String>,
    /// `false`/`null`, a bare `true`, or the mirror axis
    /// object (`{format, expr, ruler, tick_label}`).
    #[serde(default)]
    pub mirror: Option<Value>,
    /// Whether this axis's channel is quantitative (numeric) rather than
    /// categorical — baked once at resolve time from the same channel classification
    /// that decides format/label handling. Required, no default: always
    /// present on the resolved axis, the same way its non-defaulted
    /// neighbors (`grid`, `ticks`, `labels`, `position`) are.
    pub is_quantitative: bool,
    /// Whether this axis's floor is anchored at 0 —
    /// resolve's own anchor DECISION
    /// (an explicit author pin, or unpinned data close enough to 0 for the
    /// axis to reach it on its own). Distinct from the AUTHORED
    /// `scale.continuous.zero: true` literal — `zero_anchored` is the resolved outcome, `true` on
    /// strictly more axes (e.g. one that abstained on `zero` but still
    /// data-fit to 0). Required, no default, same rationale as
    /// `is_quantitative`.
    pub zero_anchored: bool,
}

/// Which edge a value axis stands on, as its labels are anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelSide {
    Left,
    /// A right axis whose labels end at the far side of its gutter.
    Right,
    /// A base axis re-pinned onto the right: its labels start `pad` past the tick, or end at the gutter when they sit
    /// above their gridlines.
    Away,
}
