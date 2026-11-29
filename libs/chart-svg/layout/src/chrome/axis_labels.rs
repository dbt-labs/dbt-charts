//! The text an axis paints: the resolved label slice, its `labels.expr` and case, and Vega's
//! `labelLimit` truncation. Moved from chart-renderer (D-45); it imports them back.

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
    /// The crowding remedies production's `resolve_axis_x_overlap` may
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
    /// A value axis' `labels.position` (`beside_gridline` or `above_gridline`); read through [`AxisStyle::labels_above`].
    #[serde(default)]
    pub position: Option<String>,
    /// Authored VL `labelExpr` (B5) — production compiles it from
    /// `axis_x.labels.expr` and rewrites every category label BEFORE it is
    /// measured and drawn. Evaluated by [`layout::labels_expr`].
    #[serde(default)]
    pub expr: Option<String>,
}

impl AxisLabels {
    /// Whether the labels stand upright, the one layout a family that paints no tilt has.
    pub fn upright(&self) -> bool {
        self.angle.unwrap_or(0.0) == 0.0
    }

    /// What Vega's label mark fixes for these labels, which a `labels.expr` reads off `item`.
    pub fn item_style(&self) -> Result<crate::labels_expr::view::ItemStyle, String> {
        use crate::labels_expr::Val;
        let styled_text = |s: String| crate::labels_expr::Text::new(s.clone()).map_err(|e| crate::labels_expr::describe(&e, "axis labels.font", &s));
        let font = &self.font;
        let weight = match font.weight.as_ref().ok_or("axis labels.font.weight absent (theme required)")? {
            Value::Number(n) => Val::Num(n.as_f64().ok_or("axis labels.font.weight is not a number")?),
            Value::String(w) => match w.parse() {
                Ok(n) => Val::Num(n),
                Err(_) => Val::string(w.clone()).map_err(|e| crate::labels_expr::describe(&e, "axis labels.font.weight", &w))?,
            },
            other => return Err(format!("axis labels.font.weight {other} is neither a number nor a string")),
        };
        Ok(crate::labels_expr::view::ItemStyle {
            font: styled_text(font.family.clone().ok_or("axis labels.font.family absent (theme required)")?)?,
            size: font.size.ok_or("axis labels.font.size absent (theme required)")?,
            fill: styled_text(font.color.clone().ok_or("axis labels.font.color absent (theme required)")?)?,
            weight,
            limit: self.max_width.unwrap_or(DEFAULT_VL_LABEL_LIMIT),
        })
    }

    /// The authored `labels.align` production still sends to Vega: an authored
    /// `labels.expr` cannot be measured, so `measure_axis_to_vl` drops an own-side
    /// or centered align and the labels take Vega-Lite's away-from-plot default.
    pub fn align_kept(&self, own_side: &str) -> Option<&str> {
        match self.align.as_deref() {
            Some(a) if self.expr.is_some() && (a == own_side || a == "center") => None,
            a => a,
        }
    }

    /// A value tick's text: `label` (the axis's own formatted text) unless an
    /// authored `labels.expr` rewrites it, with `datum.value` the tick's number.
    /// The expr wins over the composed label, so an authored format keeps only its
    /// d3 digits as `datum.label` (`compose_axis_format`): its affix is dropped.
    pub fn apply_expr(&self, scale: &'static str, value: f64, label: String, index: usize, count: usize) -> Result<String, String> {
        self.cased(&self.apply_expr_uncased(scale, value, label, index, count)?)
    }

    /// [`Self::apply_expr`] before the case: what an expression reading the tick's text sees.
    pub fn apply_expr_uncased(&self, scale: &'static str, value: f64, label: String, index: usize, count: usize) -> Result<String, String> {
        let Some(src) = self.expr.as_deref() else { return Ok(label) };
        crate::labels_expr::speak_tick(scale, src, self.spec(), value, label, index, count)
    }

    /// `labels.font.case` over text an axis paints. Only `upper` and `lower` change the paint
    /// (Vega's `upper`/`lower` over the label expression); every other value leaves the text as
    /// authored. Axis label text is cased here, or through [`label_case`] by a painter that holds the authored case itself.
    pub fn cased(&self, text: &str) -> Result<String, String> {
        label_case(self.font.case.as_deref(), text)
    }

    /// The advance of axis-label text as painted: the cased text at the labels' weight.
    pub fn measure(&self, fonts: &measure::FontBook, text: &str, size: f64) -> Result<f64, String> {
        self.font.measure_weighted(fonts, &self.cased(text)?, size)
    }

    pub fn cased_labels(&self, labels: Vec<crate::time_labels::TemporalLabel>) -> Result<Vec<crate::time_labels::TemporalLabel>, String> {
        labels.into_iter().map(|label| self.cased_temporal(label)).collect()
    }

    pub fn cased_temporal(&self, label: crate::time_labels::TemporalLabel) -> Result<crate::time_labels::TemporalLabel, String> {
        Ok(crate::time_labels::TemporalLabel { row1: self.cased(&label.row1)?, row2: self.cased(&label.row2)?, ..label })
    }

    /// The text Vega draws for an axis label: each line cut to the axis's `labelLimit` with an ellipsis.
    pub fn clip(&self, text: &str, fonts: &measure::FontBook) -> Result<String, String> {
        let family = self.font.family.as_deref().unwrap_or("sans-serif");
        let size = self.font.size_or(11.0);
        let limit = self.max_width.unwrap_or(DEFAULT_VL_LABEL_LIMIT);
        text.split(measure::LINE_SEP)
            .map(|line| truncate_label(line, limit, family, size, fonts, true))
            .collect::<Result<Vec<_>, _>>()
            .map(|lines| lines.join(&measure::LINE_SEP.to_string()))
    }

    /// The d3 spec of the authored format, for a reader that paints digits
    /// alone: its affix is painted by [`format_y_label`] on a plain value
    /// axis; an authored `labels.expr` drops it.
    pub fn spec(&self) -> Option<&str> {
        self.format.as_ref().map(|f| f.spec.as_str())
    }
}

/// [`AxisLabels::cased`] for a painter that holds the authored `labels.font.case` itself.
pub fn label_case(case: Option<&str>, text: &str) -> Result<String, String> {
    match case {
        Some(case @ ("upper" | "lower")) => display_text::case::apply_case(text, case),
        _ => Ok(text.to_string()),
    }
}

/// B6 — Vega's `labelLimit` truncation (vega-scenegraph's `truncate`): the
/// longest character prefix that FITS is picked by measuring
/// `prefix.trim_end() + "…"` (Vega ignores a candidate's trailing
/// whitespace when testing the cutoff) at or under `limit`. Unlike Vega,
/// which draws the prefix untrimmed (`"Emerging …"`), the emitted string is
/// the measured candidate, so a word-boundary limit draws `"Emerging…"` and
/// the width a caller measures off it is the width drawn.
/// Returns `text` unchanged when it already fits; the bare ellipsis when
/// nothing else does.
///
/// `shaped` picks the measurer per the "which measurer" law: `false`
/// (raw advance sums) for a width PRODUCTION bakes into the spec as a
/// number (an axis's own `labelLimit`, computed and baked ahead of
/// render — the two existing callers); `true` (rustybuzz/GPOS, what
/// vl-convert's own layout measures) for a width VEGA measures itself at
/// render time — a title/subtitle text mark, whose `limit` Vega enforces
/// natively regardless of what any Python pre-pass decided.
pub fn truncate_label(
    text: &str,
    limit: f64,
    family: &str,
    size: f64,
    fonts: &impl crate::chrome::font::TitleWidths,
    shaped: bool,
) -> Result<String, String> {
    truncate_label_with(text, limit, |s| {
        if shaped { fonts.shaped_width(s, family, size) } else { fonts.raw_width(s, family, size) }
    })
}

/// What Vega draws of `text` under a `labelLimit`/`titleLimit`: the text cut with an ellipsis, and the width its box holds,
/// `min(measured text, limit)`, so the box follows the limit and not the shorter drawn text.
pub fn limit_text(text: &str, limit: f64, measure: impl Fn(&str) -> Result<f64, String>) -> Result<(String, f64), String> {
    let width = measure(text)?.min(limit);
    Ok((truncate_label_with(text, limit, measure)?, width))
}

/// [`truncate_label`] over a caller-supplied measurer, for a run measured at its
/// painted weight.
pub fn truncate_label_with(
    text: &str,
    limit: f64,
    measure: impl Fn(&str) -> Result<f64, String>,
) -> Result<String, String> {
    if measure(text)? <= limit {
        return Ok(text.to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi, mut best) = (0usize, chars.len(), None::<String>);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let prefix: String = chars[..mid].iter().collect();
        let measure_cand = format!("{}\u{2026}", prefix.trim_end());
        if measure(&measure_cand)? <= limit {
            best = Some(measure_cand);
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    Ok(best.unwrap_or_else(|| "\u{2026}".to_string()))
}
