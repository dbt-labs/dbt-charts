//! The text an axis paints: the resolved label slice, its `labels.expr` and case, and Vega's
//! `labelLimit` truncation.

use serde::Deserialize;
use serde_json::Value;

use super::font::Font;
use ::bind::formats::ResolvedFormat;

/// Vega-Lite's default `labelLimit` — the width cap it truncates axis and
/// legend labels to when the theme doesn't override it.
pub const DEFAULT_VL_LABEL_LIMIT: f64 = 180.0;

#[derive(Deserialize, Clone)]
pub struct AxisLabels {
    pub font: Font,
    pub padding: Option<f64>,
    /// Authored `labels.values`: the dates whose labels the axis keeps.
    #[serde(default)]
    pub values: Option<Vec<Value>>,
    #[serde(default)]
    pub format: Option<ResolvedFormat>,
    pub visible: Option<bool>,
    /// Authored label-width cap (VL `labelLimit`); `None` means Vega-Lite's
    /// own 180px default (`DEFAULT_VL_LABEL_LIMIT`) applies.
    #[serde(default)]
    pub max_width: Option<f64>,
    /// Minimum gap between adjacent labels; used by bar height derivation.
    #[serde(default)]
    pub min_gap: Option<f64>,
    /// Authored label anchor (VL `labelAlign`); `None` is Vega-Lite's
    /// away-from-plot default.
    #[serde(default)]
    pub align: Option<String>,
    /// Authored label angle (VL `labelAngle`); wins over the tilt ladder.
    #[serde(default)]
    pub angle: Option<f64>,
    /// The crowding remedies that may
    /// apply; `None` disables both and keeps `angle`.
    #[serde(default)]
    pub overlap: Option<crate::time_labels::LabelOverlap>,
    /// The angles `overlap.tilt` walks, shallowest first (theme-baked).
    #[serde(default)]
    pub tilt_increments: Option<Vec<f64>>,
    /// Authored label cadence override (e.g. "yearmonth" on daily data).
    #[serde(default)]
    pub time_unit: Option<String>,
    /// Whether the end labels of a continuous axis are pulled inward (`true`, or a pixel threshold
    /// as a number), or centered on their ticks (`false`, and an unset `auto`). Typed as the
    /// documented union (`bool | float | None`) so a numeric `flush: 4` deserializes; every family
    /// reads it through `families::bar::axes::flush_threshold`.
    #[serde(default)]
    pub flush: Option<Value>,
    /// The clock a sub-day axis reads (`24` or `12`; `None` reads the 12-hour one).
    #[serde(default)]
    pub clock: Option<i64>,
    /// A value axis' `labels.position` (`beside_gridline` or `above_gridline`).
    #[serde(default)]
    pub position: Option<String>,
    /// Authored VL `labelExpr` (B5) — compiled from
    /// `axis_x.labels.expr`, it rewrites every category label BEFORE it is
    /// measured and drawn. Evaluated by [`layout::labels_expr`].
    #[serde(default)]
    pub expr: Option<String>,
}

/// `text` in the authored `labels.font.case`.
pub fn label_case(case: Option<&str>, text: &str) -> Result<String, String> {
    match case {
        Some(case @ ("upper" | "lower")) => display_text::case::apply_case(text, case),
        _ => Ok(text.to_string()),
    }
}

/// What Vega draws of `text` under a `labelLimit`/`titleLimit`: the text cut with an ellipsis, and the width its box holds,
/// `min(measured text, limit)`, so the box follows the limit and not the shorter drawn text.
pub fn limit_text(text: &str, limit: f64, measure: impl Fn(&str) -> Result<f64, String>) -> Result<(String, f64), String> {
    let width = measure(text)?.min(limit);
    Ok((measure::fit::truncate(text, limit, measure)?, width))
}
