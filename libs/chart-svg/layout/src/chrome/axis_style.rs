//! The resolved axis slices every plot family reads: gridlines, their baseline rule and tear, and
//! the axis title's style.

use scene::Attrs;
use serde::Deserialize;
use serde_json::Value;

use ::bind::formats::ResolvedFormat;
use ::bind::formats::locale::active_number_locale;
use ::bind::rows::js_to_number;

use super::axis_labels::AxisLabels;
use super::axis_ladder::{MirrorGhost, RulerConfig, TickLabelConfig};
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
    /// Production's `ResolvedAxisGridStyle.threshold` (renamed from `zero`
    /// by #8343, generalized to every axis, not just the measure one)
    /// — the baseline/threshold reference-line style. `Option` for the same
    /// leniency as this struct's other fields; a production payload always
    /// bakes it.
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

impl AxisGrid {
    /// The `stroke-dasharray` of an authored dash; absent or `[]` draws solid.
    pub fn dasharray(&self) -> Option<String> {
        dash_array(self.dash.as_deref())
    }

    /// A gridline's stroke attributes in this grid's dash.
    pub fn stroke(&self, color: &str, width: f64) -> Attrs {
        Attrs::new().set("stroke", color).num("stroke-width", width).quick_some("stroke-dasharray", self.dasharray())
    }

    /// [`Self::stroke`] plus an authored opacity, for the sites that draw an
    /// unset or opaque grid with no opacity attribute at all.
    pub fn faded_stroke(&self, color: &str, width: f64) -> Attrs {
        self.stroke(color, width).num_some("opacity", self.opacity.filter(|&o| o != 1.0))
    }

    /// Production's `ResolvedAxisGridThresholdStyle.visible` — the
    /// independent off-switch `_insert_zero_rule`/`_insert_top_rules`/
    /// `_apply_unity`/`_apply_x_threshold` all check (`baseline.py`): it
    /// silences the baseline rule without hiding this axis's other
    /// gridlines, which `grid.visible` alone could do before. Defaults to
    /// `true` when a threshold style is present but doesn't spell out
    /// `visible` (production's own baked theme default), `false` when no
    /// threshold style resolved onto this axis at all.
    pub fn threshold_visible(&self) -> bool {
        self.threshold.as_ref().is_some_and(|t| t.visible.unwrap_or(true))
    }
}

#[derive(Deserialize, Clone)]
pub struct AxisGridThreshold {
    pub color: Option<String>,
    pub width: Option<f64>,
    pub visible: Option<bool>,
}

impl AxisGridThreshold {
    pub fn stroke(&self) -> &str {
        self.color.as_deref().unwrap_or("#8A8C8F")
    }
}

/// A dash pattern as an SVG `stroke-dasharray`; absent or empty is solid.
pub fn dash_array(dash: Option<&[f64]>) -> Option<String> {
    match dash {
        None | Some([]) => None,
        Some(dash) => Some(dash.iter().map(f64::to_string).collect::<Vec<_>>().join(",")),
    }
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
            .shaped_width(line, title.font.family_or("sans-serif"), title.font.size_or(11.0))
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
    /// apart and no ladder is baked (`axis_cascade.py` `tick_step`,
    /// `bake_tick_ladder` in `vl_field_maps.py`). Read by the unbaked
    /// measure-axis ladders, through `cartesian::unbaked_ticks`, and, beside
    /// `time_unit`, as the authored calendar step of a temporal x axis.
    #[serde(default)]
    pub step: Option<f64>,
    /// The authored x-axis `ticks.time_unit`: a calendar-bucketing grain that
    /// names the d3 interval Vega draws ticks at (with `step`), production's
    /// `axis.tickCount: {interval, step}` (`type_inference.py:1026-1052`).
    /// Read by every family that draws a temporal x axis; a quantitative or
    /// band x ignores it, as production's paths that skip
    /// `build_cartesian_x_encoding` do.
    #[serde(default)]
    pub time_unit: Option<String>,
    /// Axis-group offset from the plot edge — production emits this as the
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

impl XEdge {
    /// `+1` below the plot, `-1` above it.
    pub fn sign(self) -> f64 {
        match self {
            XEdge::Bottom => 1.0,
            XEdge::Top => -1.0,
        }
    }

    /// The baseline a flat label anchors on.
    pub fn baseline(self) -> &'static str {
        match self {
            XEdge::Bottom => "top",
            XEdge::Top => "bottom",
        }
    }

    /// The y of the plot edge the axis hangs from, in a plot of height `plot_h`.
    pub fn edge_y(self, plot_h: f64) -> f64 {
        match self {
            XEdge::Bottom => plot_h,
            XEdge::Top => 0.0,
        }
    }

    /// The y of a distance `away` from the plot edge, in a plot of height `plot_h`.
    pub fn at(self, plot_h: f64, away: f64) -> f64 {
        self.edge_y(plot_h) + self.sign() * away
    }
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
    /// A legend view cleared the baked ladder, so the ruler and `tick_label` resolve baked for the
    /// whole chart's ladder no longer describe the one drawn: see [`AxisStyle::labeling`].
    #[serde(skip)]
    pub refit: bool,
    /// The ticks of this axis stack into a column: every axis but a horizontal bar's measure axis.
    /// Set with `refit`, which is where the renderer re-decides how the ticks are labeled.
    #[serde(skip)]
    pub column_forming: bool,
    /// Temporal cadence field — unsupported in Rust renderer.
    #[serde(default)]
    pub time_unit: Option<Value>,
    /// Authored `axis_x.type` (`resolve_authored_x_type`, `type_inference.
    /// py`) — deserialize-only, read through `resolved_authored_type()`
    /// below, never directly: `"ordinal"` forces `resolve_cartesian_x_type`
    /// ordinal (and `pin_sorted_domain` sorts) on a shape this port's own
    /// categorical gate would otherwise treat as production-temporal and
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
    /// How production fills a synthesized (missing) time bucket's measures
    /// (`axis_x.fill`: `"null"`, `"zero"`, an interpolation); the band
    /// axis's bucket completion keys off it.
    #[serde(default)]
    pub fill: Option<String>,
    /// `false`/`null`, a bare `true`, or production's `ResolvedMirrorAxis`
    /// object (`{format, expr, ruler, tick_label}`) — read through
    /// [`AxisStyle::mirror_ghost`] (or its [`AxisStyle::mirror_requested`]
    /// form), never directly.
    #[serde(default)]
    pub mirror: Option<Value>,
    /// Whether this axis's channel is quantitative (numeric) rather than
    /// categorical — production's `ResolvedAxisStyle.is_quantitative`,
    /// baked once at resolve time from the same channel classification
    /// that decides format/label handling. Required, no default: always
    /// present on the resolved axis, the same way its non-defaulted
    /// neighbors (`grid`, `ticks`, `labels`, `position`) are.
    pub is_quantitative: bool,
    /// Whether this axis's floor is anchored at 0 — production's
    /// `ResolvedAxisStyle.zero_anchored`, resolve's own anchor DECISION
    /// (an explicit author pin, or unpinned data close enough to 0 for the
    /// axis to reach it on its own). Distinct from `is_zero_anchored()`
    /// above, which reads the AUTHORED `scale.continuous.zero: true`
    /// literal only — `zero_anchored` is the resolved outcome, `true` on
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

impl LabelSide {
    /// A value axis' side: `away` (labels start past the tick) implies `on_right`.
    pub fn of(on_right: bool, away: bool) -> Self {
        match (on_right, away) {
            (false, _) => Self::Left,
            (true, false) => Self::Right,
            (true, true) => Self::Away,
        }
    }
}

/// `text-anchor` for a label aligned `left` or `right` of its x.
pub fn text_anchor(align: &str) -> &'static str {
    if align == "left" { "start" } else { "end" }
}

/// The x a value axis' labels anchor at off the plot's left edge, and the `text-anchor` side they align to, for a
/// plot `plot_w` wide with `tick` marks, `pad` between tick and label and `gutter` reserved for the labels. A left
/// axis authored `labels.align: left` above its gridlines (`start_outer`) starts at the gutter's outer edge.
pub fn value_label_x(side: LabelSide, above: bool, start_outer: bool, plot_w: f64, tick: f64, pad: f64, gutter: f64) -> (f64, &'static str) {
    match side {
        LabelSide::Left if start_outer => (-(tick + gutter), "left"),
        LabelSide::Left => (-(tick + pad), "right"),
        LabelSide::Right => (plot_w + tick + gutter, "right"),
        LabelSide::Away if above => (plot_w + tick + gutter, "right"),
        LabelSide::Away => (plot_w + tick + pad, "left"),
    }
}

impl AxisStyle {
    /// The tick length of a value axis: `ticks.length` while its ticks are
    /// visible, else 0, and the value axis reserves it in its width. An x
    /// axis does not: its ticks hang into the label gap and add no height, so
    /// read `ticks.length` directly to draw them.
    pub fn tick_len(&self) -> f64 {
        if self.ticks.visible.unwrap_or(true) { self.ticks.length.unwrap_or(6.0) } else { 0.0 }
    }

    /// Whether this value axis sets its labels above their gridlines, the gridlines running under them.
    /// Resolve gives only a quantitative value axis a `position`, so a band axis never answers yes; an
    /// axis with hidden gridlines or rotated labels keeps its labels centered on the tick.
    pub fn labels_above(&self) -> bool {
        self.labels.position.as_deref() == Some("above_gridline") && self.grid.visible.unwrap_or(false) && self.labels.upright()
    }

    /// Whether a left value axis starts its above-gridline labels at the gutter's outer edge: an authored `labels.align: left`.
    pub fn labels_start_outer(&self, on_right: bool) -> bool {
        self.labels_above() && !on_right && self.labels.align.as_deref() == Some("left")
    }

    /// The Vega baseline of a value label: `bottom` lifts an above-gridline label clear of its rule.
    pub fn value_label_baseline(&self) -> &'static str {
        if self.labels_above() { "bottom" } else { "middle" }
    }

    /// Half the stroke of the rule under an x label at a plot edge: the label reaches to the rule's outer edge,
    /// so its advance box ends where the rule does. `ticks_drawn` says whether the axis draws its tick marks.
    pub fn edge_rule_half_width(&self, ticks_drawn: bool) -> f64 {
        let grid = if self.grid.visible.unwrap_or(false) { self.grid.width.unwrap_or(1.0) } else { 0.0 };
        let tick = if ticks_drawn { self.ticks.width.unwrap_or(1.0) } else { 0.0 };
        grid.max(tick) / 2.0
    }

    /// Whether the axis' domain line is authored visible (hidden by the theme).
    pub fn line_visible(&self) -> bool {
        self.line.as_ref().and_then(|l| l.visible) == Some(true)
    }

    /// The edge `axis_x.position` hangs the x axis from; Vega-Lite's default is the bottom.
    pub fn x_edge(&self) -> XEdge {
        match self.position.as_deref() {
            Some("top") => XEdge::Top,
            _ => XEdge::Bottom,
        }
    }

    /// Whether production's axis carries a `labelExpr` that reads `datum.value`
    /// (`inject_axis_numeral_expr`, `compose_axis_format`): a baked ruler or
    /// `tick_label`, an affix, a currency symbol, an SI notation, or one of the
    /// two natives with a Vega arm. Such an axis paints every tick itself, so a
    /// log axis keeps the labels d3's `tickFormat` would have blanked.
    pub fn composes_numeral_expr(&self) -> bool {
        if self.ruler.is_some() || self.tick_label.is_some() {
            return true;
        }
        self.labels.format.as_ref().is_some_and(|slot| slot.composes_numeral_expr())
    }

    /// A quantitative tick of an axis whose emitter hands `labels.format` to
    /// Vega as `format` and composes no numeral expression (a vertical bar's
    /// continuous x): an axis with a baked ruler or `tick_label` ladder paints
    /// the bare spec (`axis_to_vl`), every other the zero-bare affixed digits
    /// (`compose_axis_format`).
    pub fn format_only_label(&self, slot: &ResolvedFormat, value: f64) -> Result<String, String> {
        if self.ruler.is_some() || self.tick_label.is_some() {
            ::bind::formats::locale::d3_format(&slot.spec, value)
        } else {
            slot.paint_tick(&active_number_locale(), value).map_err(|e| e.to_string())
        }
    }

    /// Whether `style.axis_y.mirror` asks for a ghost axis that repaints the
    /// primary's labels; a ghost `format` refuses by name (see
    /// [`Self::mirror_ghost`] for the families that paint one).
    pub fn mirror_requested(&self, family: &str) -> Result<bool, String> {
        Ok(self.mirror_ghost(family)?.is_some())
    }

    /// The ghost axis `style.axis_y.mirror` asks for, `None` when there is none.
    ///
    /// Production bakes every truthy mirror into a `ResolvedMirrorAxis`
    /// (`resolved/_base.py`), so `mirror: true` arrives as
    /// `{format: null, expr: null, ruler, tick_label: null}` where `ruler` is
    /// built for the ghost's own edge (`axis_cascade.py:693-701`): a ruled
    /// primary gets an identical ghost ruler, while an unruled primary can still get a ruled
    /// ghost (a raw SI format or a non-tabular font). The ghost repaints the
    /// primary's labels unless it carries its own `format`, which only a
    /// family that `paints_format` accepts; an authored `expr`, the
    /// `tick_label` ladder that comes with a baked format, a ruled ghost
    /// format and a `ruler` that is not the primary's own are per-edge
    /// relabels this port has no model for. A bare `true` is the same
    /// request with nothing baked.
    pub fn mirror_ghost(&self, family: &str) -> Result<Option<MirrorGhost>, String> {
        let resolved = match self.mirror.as_ref() {
            None | Some(Value::Null) | Some(Value::Bool(false)) => return Ok(None),
            Some(Value::Bool(true)) => return Ok(Some(MirrorGhost { format: None, ruler: None, tick_label: None, expr: None, case: self.labels.font.case.clone(), primary: Box::new(self.clone()) })),
            Some(Value::Object(resolved)) => resolved,
            Some(other) => {
                return Err(format!(
                    "{family}: axis_y.mirror {other} is not a valid shape — expected true, false, null, \
                     or a resolved mirror object"
                ))
            }
        };
        if let Some(key) =
            resolved.keys().find(|k| !matches!(k.as_str(), "format" | "expr" | "ruler" | "tick_label"))
        {
            return Err(format!("{family}: axis_y.mirror carries {key:?}, which is not a ResolvedMirrorAxis field"));
        }
        let set = |key: &str| resolved.get(key).filter(|v| !v.is_null());
        let expr = set("expr")
            .map(|e| e.as_str().map(str::to_string).ok_or_else(|| format!("{family}: axis_y.mirror.expr is not a string")))
            .transpose()?;
        let ghost_ruler = match set("ruler") {
            None => None,
            Some(ruler) => Some(RulerConfig::deserialize(ruler).map_err(|e| {
                format!("{family}: axis_y.mirror.ruler is not a ResolvedRulerAxis: {e}")
            })?),
        };
        let Some(format) = set("format") else {
            if set("tick_label").is_some() {
                return Err(format!("{family}: axis_y.mirror.tick_label without a mirror.format"));
            }
            return Ok(Some(MirrorGhost {
                format: None,
                ruler: ghost_ruler.filter(|g| Some(g) != self.ruler.as_ref()),
                tick_label: None,
                expr,
                case: self.labels.font.case.clone(),
                primary: Box::new(self.clone()),
            }));
        };
        if ghost_ruler.is_some() {
            return Err(format!(
                "{family}: axis_y.mirror.format on a ruled axis is not supported (the ghost's ruler replaces \
                 its format, mirror_axis.py)"
            ));
        }
        let slot = ResolvedFormat::deserialize(format)
            .map_err(|e| format!("{family}: axis_y.mirror.format is not a ResolvedFormat: {e}"))?;
        let tick_label = set("tick_label")
            .map(|tl| TickLabelConfig::deserialize(tl))
            .transpose()
            .map_err(|e| format!("{family}: axis_y.mirror.tick_label is not a ResolvedTickLabel: {e}"))?;
        Ok(Some(MirrorGhost { format: Some(slot), ruler: None, tick_label, expr, case: self.labels.font.case.clone(), primary: Box::new(self.clone()) }))
    }

    /// The transform of `scale.continuous.type`; Vega's defaults for the
    /// exponent (1) and the symlog constant (1) when unauthored.
    pub fn transform(&self) -> d3rs::scale::Transform {
        use d3rs::scale::Transform;
        let continuous = self.scale.get("continuous");
        let param = |kind: &str, key: &str| {
            continuous.and_then(|c| c.get(kind)).and_then(|p| p.get(key)).and_then(Value::as_f64).unwrap_or(1.0)
        };
        match continuous.and_then(|c| c.get("type")).and_then(Value::as_str) {
            Some("log") => Transform::Log { base: self.log_base() },
            Some("pow") => Transform::Pow(param("pow", "exponent")),
            Some("sqrt") => Transform::Pow(0.5),
            Some("symlog") => Transform::Symlog(param("symlog", "constant")),
            _ => Transform::Identity,
        }
    }

    /// The authored `scale.values`, Vega's explicit tick positions.
    pub fn authored_scale_values(&self) -> Option<Vec<f64>> {
        self.scale.get("values")?.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect())
    }

    /// A log axis's scale over `domain` at the axis's base, onto the unit interval: the one its ticks,
    /// niced ends and label mask come from.
    pub fn log_scale(&self, (lo, hi): (f64, f64)) -> d3rs::scale::Continuous {
        d3rs::scale::Continuous::new(d3rs::scale::Transform::Log { base: self.log_base() }, [lo, hi], [0.0, 1.0])
    }

    /// `domain` rounded out to powers of the axis's base; a descending pair keeps its order.
    pub fn log_nice(&self, domain: (f64, f64)) -> (f64, f64) {
        let nice = self.log_scale(domain).nice(0).domain;
        (nice[0], nice[1])
    }

    /// The log scale's authored base, Vega's default 10 when unauthored.
    pub fn log_base(&self) -> f64 {
        self.scale
            .get("continuous")
            .and_then(|c| c.get("log"))
            .and_then(|l| l.get("base"))
            .and_then(Value::as_f64)
            .unwrap_or(10.0)
    }

    /// Returns true when the scale type is "log" (scale.continuous.type == "log").
    pub fn is_log_scale(&self) -> bool {
        self.scale
            .get("continuous")
            .and_then(|c| c.get("type"))
            .and_then(Value::as_str)
            == Some("log")
    }

    /// What the x-type law reads off this axis.
    pub fn x_axis(&self) -> ::bind::x_type::XAxis<'_> {
        ::bind::x_type::XAxis {
            time_unit: self.time_unit.as_ref().and_then(Value::as_str),
            authored_type: self.resolved_authored_type(),
            raw_type: self.r#type.as_deref(),
            fill: self.fill.as_deref(),
            fiscal_year_start_month: self.fiscal_year_start_month,
            max_ordinal_buckets: ::bind::plot::time::MAX_ORDINAL_BUCKETS,
        }
    }

    /// Production's `resolve_authored_x_type` (`type_inference.py:127-142`):
    /// the explicit `axis_x.type` when set to anything but `"auto"`, else
    /// `"temporal"` when `axis_x.scale.continuous.type: temporal` is
    /// authored as a second escape hatch for the same request — an author
    /// reaches for `scale.type`, not `type`, since that is the field VL
    /// itself calls "scale type". Only `"temporal"` participates in the
    /// scale escape hatch; there is no `scale.continuous.type: ordinal`
    /// equivalent (an author reaches for `type: ordinal` directly).
    pub fn resolved_authored_type(&self) -> Option<&str> {
        match self.r#type.as_deref() {
            None | Some("auto") => {
                let scale_temporal = self
                    .scale
                    .get("continuous")
                    .and_then(|c| c.get("type"))
                    .and_then(Value::as_str)
                    == Some("temporal");
                scale_temporal.then_some("temporal")
            }
            Some(t) => Some(t),
        }
    }

    /// True when the resolver baked either domain edge (`domain_min` /
    /// `domain_max`, production's `apply_domain_headroom_bounds`): Vega-Lite
    /// then drops `nice` from the compiled scale.
    pub fn has_baked_edge(&self) -> bool {
        self.domain_min.is_some() || self.domain_max.is_some()
    }

    /// Returns true when `scale.continuous.zero` is explicitly `false`.
    ///
    /// Narrower than production's `is_zero_anchored` inverse, which is also
    /// true for `None` and `"auto"` (`type_inference.py:952-961`) — this
    /// predicate is true only for an authored, literal `zero: false`. Correct
    /// for its one call site (`resolve_measure_domain`'s zoomed-axis gate);
    /// a second caller relying on it to cover `None`/`"auto"` would be wrong.
    pub fn is_zero_false(&self) -> bool {
        self.scale
            .get("continuous")
            .and_then(|c| c.get("zero"))
            .and_then(Value::as_bool)
            == Some(false)
    }

    /// Production's `is_zero_anchored` (`type_inference.py`): true only for
    /// a literal `scale.continuous.zero: true` — the one state whose axis
    /// pins its own `domainMin` instead of fitting the data's low edge.
    pub fn is_zero_anchored(&self) -> bool {
        self.scale
            .get("continuous")
            .and_then(|c| c.get("zero"))
            .and_then(Value::as_bool)
            == Some(true)
    }

    /// The `domainMin` a zero-anchored axis pins (`zero_anchor_pinned_floor`): its baked ladder's lowest rung.
    pub fn zero_anchor_floor(&self) -> Option<f64> {
        let authored_values = self.scale.get("values").is_some_and(|values| !values.is_null());
        bind::plot::domain::zero_anchor_floor(authored_values, &self.tick_values)
    }

    /// The authored pair as Vega's scale reads it: each end through JS
    /// `Number`, so a numeric string coerces and anything else is `NaN`
    /// (which leaves a scale with no ticks and every position at 0).
    pub fn coerced_continuous_domain(&self) -> Option<(f64, f64)> {
        let pair = self.scale.get("continuous").and_then(|c| c.get("domain")).and_then(Value::as_array)?;
        let [lo, hi] = pair.as_slice() else { return None };
        let end = |v: &Value| js_to_number(v).unwrap_or(f64::NAN);
        Some((end(lo), end(hi)))
    }

    /// How a chart sizes its series on this measure axis: smallest first when the author runs it backwards
    /// (`domain: [6, 1]`, a rank where 1 is best); `mean` for a chart whose points, not sums, carry the level.
    pub fn rank_by(&self, mean: bool) -> bind::stack::RankBy<'static> {
        bind::stack::RankBy { mean, ascending: self.authored_continuous_domain().is_some_and(|(lo, hi)| lo > hi), start: None }
    }

    /// The authored `scale.continuous.domain` `(lo, hi)`, or `None`.
    ///
    /// Production's single spelling of "did the author pin this axis's
    /// domain" (`authored_measure_domain`) — line/area's and scatter's zero
    /// rule both suppress on an authored domain excluding 0, and neither
    /// reads the baked `domain_min`/`domain_max` for that guard.
    pub fn authored_continuous_domain(&self) -> Option<(f64, f64)> {
        self.scale
            .get("continuous")
            .and_then(|c| c.get("domain"))
            .and_then(Value::as_array)
            .and_then(|a| match a.as_slice() {
                [lo, hi] => Some((lo.as_f64()?, hi.as_f64()?)),
                _ => None,
            })
    }
}
