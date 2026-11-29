//! Shared across families: serde types (fonts, strokes, axis style slices —
//! fields mirror the corresponding Resolved* pydantic models; each family
//! deserializes only the slice it consumes), measured layout constants
//! (AXIS_FREE_EDGE_PAD, VALUE_AXIS_BREATHING_ROOM), and the tabular-numeric
//! machinery (TAB_FONT/TAB_STYLE/SUFFIX_GAP).

pub(crate) use ::layout::chrome::axis_labels::{label_case, limit_text, truncate_label, truncate_label_with, AxisLabels};
pub(crate) use ::layout::chrome::axis_ladder::{
    drawn_tick_values, format_y_label, sub_unit_guarded_format, Labeling, MirrorGhost, TickLabelConfig,
};
pub(crate) use ::layout::chrome::axis_style::{AxisStyle, AxisTicks, XEdge};
pub(crate) use ::layout::chrome::axis_ticks::{above_label_y, required_ink, tick_look, value_ticks, ThresholdRule};
pub use ::layout::chrome::axis_ticks::{join_rule_to_edges, rule_reaches};
pub use ::layout::chrome::vega_title::{
    painted_title_size, prepare_title_lines, subtitle_lines_from, subtitle_nodes, title_block_nodes, title_node, title_truncations,
    warn_title_truncations, wrap_title_block, TitleBlock,
};
pub(crate) use ::layout::chrome::axis_title::{
    axis_title_at, axis_title_band, axis_title_bottom, axis_title_flat, axis_title_rotated,
    x_title_extra, y_title_extra,
};
use ::layout::chrome::divider::Divider;
use ::layout::chrome::font::Font;
use ::layout::chrome::title_style::TitleStyle;
use diagnostic::codes;
use diagnostic::Diagnostic;
use ::bind::formats::locale::active_number_locale;
use print::xml_escape_attr;
use measure::fit::{fit_lines, FittedText};
use measure::FontBook;
use board_model::primitives::LineLimit;
use scene::{Attrs, Node, Role};
use serde::Deserialize;
use serde_json::{json, Value};

// Axis-free-edge fixed inset — the small, fixed padding Vega-Lite's own
// `autosize: fit` reserves on the edge with no label gutter to size (no
// antialiasing/edge breathing room beyond this). Measured against production
// goldens (charts/bar-charts_1's `product_revenue_columns`, playground/
// temporal-label-cadence-transitions' `dy_14`): plot origin sits at exactly
// `card_padding + 2.0`. Shared by bar.rs (both orientations) and line.rs
// (right-axis left pad) — same measured fact, not two coincidences.
pub const AXIS_FREE_EDGE_PAD: f64 = 2.0;
// Breathing room between a value-axis label's near edge and the tick, for the
// own-side-aligned value axis (the default: right-oriented with labels
// flipped inward, `labelAlign == orient`). Matches `_BREATHING_ROOM_PX` in
// `_measured_label_padding.py` — Vega-Lite's `autosize: fit` doesn't reserve
// gutter for this flipped direction on its own, so dbt charts measures the
// real label width and bakes the result straight into `labelPadding`,
// replacing the themed `axis.labels.padding` (6.0) entirely for this case.
// Confirmed empirically: production's baked `labelPadding` for value ticks
// always equals `max_label_width + 4.0`, never `max_label_width + 6.0`.
// Shared by bar.rs and line.rs.
pub const VALUE_AXIS_BREATHING_ROOM: f64 = 4.0;

/// `(x, y, width, height)` of a card rect for content rendered at the inner
/// `width` × `height`: with `inset`, the rect reaches back out over the
/// padding the caller shrank its render box by, so the card fills the outer
/// box the way a Vega chart's spec-baked background does. Port of
/// `svg_utils.card_box` (`render/svg_utils.py:173`) — the SVG-family
/// (kpi/table) card-fill law, `docs/laws-shared.md#background`.
pub fn card_box(width: f64, height: f64, inset: Option<&crate::Padding>) -> (f64, f64, f64, f64) {
    match inset {
        None => (0.0, 0.0, width, height),
        Some(p) => (-p.left, -p.top, width + p.left + p.right, height + p.top + p.bottom),
    }
}

/// `_layers.py::HOVER_TARGET_SIZE` -- the invisible large-target point
/// overlay's own Vega symbol AREA (radius = `sqrt(size)/2`, ~8.944px). Its
/// ink is deliberately excluded from a family's point reach: the overlay is
/// unclipped-but-invisible and carries no more layout weight than the halo
/// and foreground points already reserve.
pub const HOVER_TARGET_SIZE: f64 = 320.0;

/// Vega's `circle` symbol radius for a mark of area `size`.
///
/// Vega-scenegraph redefines d3-shape's `circle` so that `size` is the area of
/// the mark's BOUNDING SQUARE rather than of the disc, making the radius
/// `√size / 2` — d3-shape's own `√(size/π)` is 2/√π = 1.128× too big. One law
/// for every drawn marker, every halo, and the ink they join a fit with;
/// shared by line.rs (point overlay + halo) and scatter.rs (data marks).
pub fn symbol_radius(size: f64) -> f64 {
    size.sqrt() / 2.0
}

/// The visible gap a continuous x range keeps between its end marks and the plot edge.
const X_EDGE_GAP_PX: f64 = 2.0;

/// Pixels a continuous x range keeps between its end data and the plot edge: a mark of
/// area `point_size`'s radius plus `X_EDGE_GAP_PX`, so the gap holds at every mark size.
/// Only the pixel range shrinks; the scale's domain, ticks and labels still bound the
/// data. The edge law scatter, line and area share (scatter reads it for a domain that is
/// neither authored nor niced, line and area for any unauthored continuous x); an authored
/// `scale.padding` replaces it.
pub fn x_edge_pad(point_size: f64) -> f64 {
    symbol_radius(point_size) + X_EDGE_GAP_PX
}

/// The largest share of a bar's thickness one corner may take.
const BAR_CORNER_THICKNESS_SHARE: f64 = 0.25;

/// A bar's effective corner radius: never more than a quarter of its
/// `thickness` (cross-axis size), so a thin bar never reads as a dome, nor
/// half its `length` (extent along the value axis), so the corners never overlap.
pub(crate) fn bar_corner_radius(authored: f64, thickness: f64, length: f64) -> f64 {
    authored.min(BAR_CORNER_THICKNESS_SHARE * thickness).min(length / 2.0)
}

/// How far an unfilled symbol's ring grows its ink: `boundStroke` adds the
/// full stroke width, a filled symbol nothing. Shared by scatter.rs's data
/// marks and bar.rs's right-pinned scatter layer.
pub fn symbol_stroke_ink(filled: Option<bool>, stroke_width: f64) -> f64 {
    if filled == Some(false) { stroke_width } else { 0.0 }
}

/// A tilted category label's own ink: the flat text box (extended one
/// extra line height for a two-row temporal label), rotated about its own
/// anchor when `angle != 0.0` (vega-scenegraph's `text.js bound()` →
/// `Bounds.rotate` — the axis's own side then reads the rotated extent
/// exactly). This is vega-scenegraph's raw text bound with no expand —
/// `text.js bound()` in vega-scenegraph 5.3 adds none. A BAND-scale axis
/// (bar's own ordinal category axis) draws its labels inside the axis
/// group's own `+0.5` crisp translate, which the band axis itself bakes
/// back OUT of its label ink (a term specific to that shape, not this
/// law) — callers on a band scale add their own `±0.5` at the call site;
/// a POINT-scale axis (scatter's nominal x) carries no such bake-out and
/// must not add it. The crowding ladder itself
/// (`vega_fit::category_label_layout`) and the anchor it implies
/// (`vega_fit::vl_x_label_anchor`) already live in `vega_fit.rs` as bare
/// functions every cartesian family can call directly; this is the one
/// remaining piece of the law bar's own ordinal category axis
/// (`bar.rs`'s vertical fit-arm ink closure) and scatter's nominal-x arm
/// both need — one function, not a second reading of it.
pub fn rotated_category_label_ink(
    cx: f64,
    row_y: f64,
    label_w: f64,
    font_size: f64,
    align: &str,
    baseline: &str,
    angle: f64,
    extra_rows: usize,
) -> crate::vega_fit::Bounds {
    let mut ink = crate::vega_fit::text_ink(cx, row_y, label_w, font_size, align, baseline);
    ink.y2 += extra_rows as f64 * crate::text::line_height(font_size);
    if angle != 0.0 {
        ink = ink.rotate(angle, cx, row_y);
    }
    ink
}

/// The drawn `stroke-linecap` for a line: the authored `stroke.cap`
/// (default `"round"`), replaced by `disconnected_cap` (default `"butt"`)
/// whenever the caller draws separate, disconnected sub-paths for a
/// `curve: step`, `connect: false` band-step — the default round cap would
/// otherwise overhang each plateau's own flush band edge by half the
/// stroke width and visually re-weld neighboring plateaus together
/// (`emitters/_layers.py`'s `fg_props["strokeCap"] = line_mark.
/// disconnected_cap` guarded by `line_mark.connect is False`). One law,
/// shared by `line.rs`'s own band-step arm and `layers.rs`'s disconnected
/// step-layer overlay (`docs/laws-layers.md`) — never re-derived per arm.
pub fn resolve_stroke_cap<'a>(cap: Option<&'a str>, disconnected: bool, disconnected_cap: Option<&'a str>) -> &'a str {
    let cap = cap.unwrap_or("round");
    if disconnected {
        disconnected_cap.unwrap_or(cap)
    } else {
        cap
    }
}

/// The baked rungs inside the baked domain — production's
// Tabular numeric font used for all number cells (table.rs body cells, pie.rs
// attached-table value column).
pub const TAB_FONT: &str = "'dbt Sans Tabular', Inter, system-ui, sans-serif";
pub const TAB_STYLE: &str = "font-variant-numeric: tabular-nums lining-nums; \
    font-feature-settings: 'tnum' 1, 'lnum' 1;";
// Gap (px) between a formatted number and its scale suffix (K, M, …).
pub const SUFFIX_GAP: f64 = 3.0;

/// `PredefinedTextFormat` (`text/predefined_formats.py`): names that print a
/// value unchanged and mark it for a link.
const TEXT_FORMATS: [&str; 2] = ["email", "url"];

pub(crate) fn is_text_format(spec: &str) -> bool {
    TEXT_FORMATS.contains(&spec)
}

#[derive(Deserialize, Clone)]
pub struct Stroke {
    pub color: Option<String>,
    pub width: Option<f64>,
    pub join: Option<String>,
    pub cap: Option<String>,
    pub dasharray: Option<Value>,
}

/// What stands past a plot's top and bottom edges in the value axis's gutter. A y tick label whose
/// tick sits on an edge moves off what stands there: it rises above a bottom gridline when the
/// x axis hangs below, and hangs below a top gridline when a strip or an x axis stands above. The
/// verdict depends on the chart's structure alone, never on whether the labels would collide.
/// An above-gridline label already sits clear of its rule, so `base` other than `middle` wins.
#[derive(Clone, Copy, Debug)]
pub struct YEdges {
    pub below: bool,
    pub above: bool,
    /// The axis's [`AxisStyle::value_label_baseline`].
    pub base: &'static str,
}

impl YEdges {
    /// The baseline of the y tick label at row `y` of a plot `plot_h` tall.
    pub fn baseline(self, y: f64, plot_h: f64) -> &'static str {
        if self.base != "middle" {
            self.base
        } else if self.below && (y - plot_h).abs() <= 0.5 {
            "bottom"
        } else if self.above && y.abs() <= 0.5 {
            "top"
        } else {
            self.base
        }
    }
}

/// JS `+text`: what d3 formats for a category tick that reads as a number. A category
/// that does not is NaN, which `gate_label_format` has already refused for a number spec.
pub fn js_number(text: &str) -> f64 {
    match text.trim() {
        "" | "false" => 0.0,
        "true" => 1.0,
        other => other.parse().unwrap_or(f64::NAN),
    }
}


/// The lines a title or subtitle takes when its payload carries no `max_lines`.
const DEFAULT_TITLE_WRAP: LineLimit = LineLimit::Lines(std::num::NonZeroU32::new(2).unwrap());

#[cfg(test)]
mod fit_lines_tests {
    use measure::fit::fit_lines;
    use measure::FontBook;

    /// `fit_lines` in `family`'s face: the lines and whether the cap cut text.
    fn fit(
        text: &str,
        width: f64,
        size: f64,
        family: &str,
        fonts: &FontBook,
        max_lines: Option<usize>,
    ) -> Result<(Vec<String>, bool), String> {
        let fitted = fit_lines(text, width, &|t| fonts.measure(t, family, size), max_lines)?;
        Ok((fitted.lines, fitted.cut))
    }

    fn fonts() -> FontBook {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        );
        FontBook::load_dir(dir).expect("shipped fonts load")
    }

    const FAM: &str = "'Inter Variable', Inter, sans-serif";

    #[test]
    fn fitting_text_stays_one_line_and_normalizes_whitespace() {
        let f = fonts();
        let lines = fit("hello   world", 500.0, 11.0, FAM, &f, Some(2)).unwrap().0;
        assert_eq!(lines, vec!["hello world"]);
    }

    /// The engine's table wraps its titles through `layout::title::fit` and its headers through
    /// `measure::fit::fit_with`, under a line limit: each draws the lines `prepare_title_lines` does, over every limit,
    /// text and width, a word that splits included.
    #[test]
    fn the_engine_tables_title_and_header_wraps_draw_the_lines_production_draws() {
        use super::prepare_title_lines;
        use board_model::primitives::LineLimit;
        use layout::title::{fit, TitleText};
        use measure::shaped::Font;
        let f = fonts();
        let texts = [
            "Expected renewal date",
            "Expected renewal date for the account owner",
            "People who joined the company during the last fiscal year People who joined the company during the last fiscal year",
            "Supercalifragilisticexpialidocious_and/then.some-more words",
            "a",
            "Quarterly   revenue \t forecast",
        ];
        let family = measure::stand_in_family(FAM);
        let shaped = measure::shaped::FontBook::load_dir(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../src/dbt_charts/core/render/fonts"))).expect("shipped fonts load");
        let measurer = shaped.production_measurer(FAM);
        for max_lines in [LineLimit::ONE, LineLimit::lines(2).unwrap(), LineLimit::All] {
            for text in texts {
                for (limit, size) in [(30.0, 11.0), (46.0, 11.0), (74.0, 11.0), (120.0, 14.0), (200.0, 11.0), (456.0, 14.0), (900.0, 11.0)] {
                    let produced = prepare_title_lines(text, Some(max_lines), limit, size, FAM, &f).map(|fitted| (fitted.lines, fitted.cut)).unwrap();
                    let font = Font { family, size, weight: Some(400.0), italic: false };
                    assert_eq!(fit(&TitleText { text, font, max_lines }, limit, &shaped).unwrap(), produced, "title {max_lines:?} {text:?} in {limit}");
                    let fitted = measure::fit::fit_with(text, limit, size, &measurer, max_lines.max_lines());
                    let lines = if fitted.lines.is_empty() { vec![text.to_string()] } else { fitted.lines };
                    assert_eq!((lines, fitted.cut), produced, "header {max_lines:?} {text:?} in {limit}");
                }
            }
        }
    }

    #[test]
    fn wrap_two_splits_at_the_measured_width_and_ellipsizes_overflow() {
        let f = fonts();
        // Narrow enough that four words need three lines — the two-line cap
        // keeps two, ellipsizing the second.
        let all = fit("alpha beta gamma delta", 60.0, 11.0, FAM, &f, None).unwrap().0;
        assert!(all.len() >= 3, "uncapped wrap uses the width: {all:?}");
        let two = fit("alpha beta gamma delta", 60.0, 11.0, FAM, &f, Some(2)).unwrap().0;
        assert_eq!(two.len(), 2);
        assert!(two[1].ends_with('\u{2026}'), "cut line carries the ellipsis: {two:?}");
        let w = f.measure(&two[1], FAM, 11.0).unwrap();
        assert!(w <= 60.0, "ellipsized line fits the limit: {w}");
    }

    #[test]
    fn truncate_mode_yields_one_ellipsized_line() {
        let f = fonts();
        let lines = fit("a very long chart title indeed", 80.0, 14.0, FAM, &f, Some(1)).unwrap().0;
        assert_eq!(lines.len(), 1);
        assert!(lines[0].ends_with('\u{2026}'), "{lines:?}");
    }

    #[test]
    fn matches_production_on_the_reviewer_reproduced_divergences() {
        // The three cases review round 1 executed against mdsvg's own
        // wrap_text_precise with the Inter measurer — the port must land
        // the identical lines.
        let f = fonts();
        const INTER: &str = "Inter";
        let a = fit("Revenue share by product line", 200.0, 18.0, INTER, &f, Some(1)).unwrap().0;
        assert_eq!(a, vec!["Revenue share by pr\u{2026}"]);
        let b1 = fit("Revenue by product category", 160.0, 14.0, INTER, &f, Some(1)).unwrap().0;
        assert_eq!(b1, vec!["Revenue by product c\u{2026}"]);
        let b2 = fit("Share of total spend by vendor and contract type", 180.0, 14.0, INTER, &f, Some(1)).unwrap().0;
        assert_eq!(b2, vec!["Share of total spend by v\u{2026}"]);
        let c = fit("https://example.com/very/long/path/segment/here", 120.0, 11.0, INTER, &f, Some(2)).unwrap().0;
        assert_eq!(c, vec!["https://example.com/", "very/long/path/segm\u{2026}"]);
    }

    #[test]
    fn over_wide_single_word_splits_at_char_granularity() {
        let f = fonts();
        let lines = fit("Antidisestablishmentarianism", 40.0, 11.0, FAM, &f, None).unwrap().0;
        assert!(lines.len() > 1, "long word must split: {lines:?}");
        for l in &lines[..lines.len() - 1] {
            assert!(f.measure(l, FAM, 11.0).unwrap() <= 40.0, "chunk fits: {l}");
        }
    }
}

/// Production's `_ESTIMATE_TARGET_COUNTS`.
const ESTIMATE_TARGET_COUNTS: [usize; 7] = [3, 4, 5, 6, 8, 10, 12];

/// Production's `_linear_tick_candidates` (`_measured_label_padding.py:341-
/// 345`): the bounds plus `nice_tick_values` at every estimate count.
fn linear_tick_candidates(lo: f64, hi: f64) -> Vec<f64> {
    let mut candidates = vec![lo, hi];
    for count in ESTIMATE_TARGET_COUNTS {
        candidates.extend(d3rs::ticks::nice_tick_values(lo, hi, count, None));
    }
    candidates
}

/// Production's `_log_tick_candidates` (`_measured_label_padding.py:357-
/// 366`): `k * step^n` for `k` in `1..int(base)` (just `1` for a fractional
/// base) over every exponent from `floor(log_step(lo))` to `ceil(log_step(hi))`,
/// `step` being the base, or its reciprocal below 1 (d3 draws no log ticks
/// for such a base, so the reciprocal's powers stand in), united with the
/// positive members of the linear ladder over the raw `(lo, hi)` (no zero
/// extension) that d3 falls back to when a domain spans too few decades. The
/// exponents use `log(x) / log(step)`, production's `math.log(x, step)`, not
/// `log10`: the two differ in the last ulp at exact powers
/// (`math.log(1000, 10)` is 2.9999999999999996), which moves the floor.
fn log_tick_candidates(axis: &AxisStyle, lo: f64, hi: f64) -> Result<Vec<f64>, String> {
    if lo <= 0.0 {
        return Err(format!("log scale requires positive values, got a minimum of {lo}"));
    }
    let base = axis.log_base();
    let step = if base < 1.0 { 1.0 / base } else { base };
    let multipliers = if base % 1.0 == 0.0 { 1..base as i32 } else { 1..2 };
    let log_step = |v: f64| v.ln() / step.ln();
    let (lo_exp, hi_exp) = (log_step(lo).floor() as i32, log_step(hi).ceil() as i32);
    let mut candidates: Vec<f64> = (lo_exp..=hi_exp)
        .flat_map(|n| multipliers.clone().map(move |k| f64::from(k) * step.powf(f64::from(n))))
        .collect();
    candidates.extend(linear_tick_candidates(lo, hi).into_iter().filter(|&v| v > 0.0));
    Ok(candidates)
}

/// Cover-ladder gutter estimate for an UNBAKED value axis — production's
/// `estimated_quantitative_tick_labels` (`_measured_label_padding.py:274-
/// 337`), called once per chart over the whole dataset from
/// `vl_field_maps.py:298-401`. Shared by `bar.rs` and `line.rs`: both
/// families reach this only when the axis has no baked `tick_values` (a
/// log axis, or — for bar — an independent-scale facet panel, where
/// production's own single per-chart call is the same reserve every panel
/// shares, sized off every row's value across every panel, not this
/// panel's own subset).
///
/// Candidates are `nice_tick_values` at `(3,4,5,6,8,10,12)` — mirroring
/// `_ESTIMATE_TARGET_COUNTS` — over the domain: the AUTHORED
/// `scale.continuous.domain` bounds when the axis pins one ("raw data
/// values outside that range can't produce ticks there"), else the data's
/// own `(data_min, data_max)` extent, always unioned with zero (a
/// zero-anchored scale is common and cheap to cover).
///
/// A log axis (`scale.continuous.type: log`) takes production's
/// `_log_tick_candidates` instead (`:348-361`, selected at `:314-318`):
/// d3's log ticks over the un-extended `(lo, hi)`, see [`log_tick_candidates`].
///
/// Either set is formatted with the SAME per-tick
/// `si_format`/`scientific_format` guard the baked ladder uses (`sub_unit_guarded_format`) but never a ruler's compaction or an
/// anchor-index currency prefix — only the baked sibling
/// `quantitative_tick_labels` takes those. A plain axis (`tick_label` unset)
/// paints `labels_format`'s affix like the drawn ladder ([`ResolvedFormat::paint_tick`]).
#[allow(clippy::too_many_arguments)]
pub fn estimated_tick_label_gutter(
    fonts: &FontBook,
    family: &str,
    font_size: f64,
    limit: f64,
    tick_label: Option<&TickLabelConfig>,
    labels_format: Option<&ResolvedFormat>,
    axis: &AxisStyle,
    data_min: f64,
    data_max: f64,
) -> Result<f64, String> {
    let (lo, hi) =
        axis.authored_continuous_domain().map_or((data_min, data_max), |(a, b)| (a.min(b), a.max(b)));
    let candidates = if axis.is_log_scale() {
        log_tick_candidates(axis, lo, hi)?
    } else {
        linear_tick_candidates(lo.min(0.0), hi.max(0.0))
    };
    let measure_family = measure::stand_in_family(family);
    let mut max_w = 0.0_f64;
    for &v in &candidates {
        let lbl = match (tick_label.filter(|tl| tl.si_format.is_some()), labels_format) {
            (Some(tl), _) => {
                let si = tl.si_format.as_deref().expect("filtered on si_format");
                sub_unit_guarded_format(v, &tl.format, si, tl.scientific_format.as_deref(), labels_format, Some(tl.anchor_at_start.is_some()))?
            }
            (None, Some(slot)) => slot.paint_tick(&active_number_locale(), v).map_err(|e| format!("estimated tick label: {e}"))?,
            (None, None) => ::bind::formats::locale::d3_format(",.0~f", v)
                .map_err(|e| format!("estimated tick label \",.0~f\": {e}"))?,
        };
        max_w = max_w.max(fonts.measure(&lbl, measure_family, font_size)?);
    }
    Ok(max_w.min(limit) + VALUE_AXIS_BREATHING_ROOM)
}

/// Where Vega draws a tick or gridline at scale `position`: `tickRound` snaps it to a whole pixel (`Math.round`), and
/// the axis group's crisp `translate` of 0.5 puts the 1px stroke on that pixel's center.
pub fn tick_round(position: f64) -> f64 {
    d3rs::js_math::js_round(position) + 0.5
}

/// The row a value-axis tick mark sits on: Vega's `tickRound` snaps the rung's
/// scale `position` to a whole pixel inside the axis group's crisp +0.5
/// translate, the same row the gridline takes. `origin` is the plot top in the
/// frame the mark is emitted in.
pub fn tick_row(origin: f64, position: f64) -> f64 {
    origin + tick_round(position)
}

/// The rows of a value axis's tick marks: one per rung inside the plot (a
/// pixel of slack), none when the ticks have no length. `origin` is the plot
/// top in the frame the marks are emitted in.
pub fn value_tick_rows(origin: f64, plot_h: f64, tick_len: f64, positions: impl IntoIterator<Item = f64>) -> Vec<f64> {
    if tick_len <= 0.0 {
        return Vec::new();
    }
    positions
        .into_iter()
        .map(|position| tick_row(origin, position))
        .filter(|&row| row >= origin - 1.0 && row <= origin + plot_h + 1.0)
        .collect()
}

/// The rules continued by the value-axis ticks at `positions` (scale positions of each painted rule's datum) on an axis whose
/// plot top is `origin`, all stroked in `stroke` at `width`.
pub fn value_axis_rules(origin: f64, positions: impl IntoIterator<Item = f64>, stroke: &str, width: f64) -> Vec<PaintedRule> {
    positions
        .into_iter()
        .map(|position| PaintedRule { at: origin + position, tick_at: tick_row(origin, position), stroke: stroke.to_string(), width })
        .collect()
}

/// A gridline or threshold rule's extent `(x1, x2)` run out to every value-axis label `edge`, so it passes under
/// above-gridline labels to their outer edge.
pub fn reach_label_edges(span: (f64, f64), edges: &[f64]) -> (f64, f64) {
    edges.iter().fold(span, |(lo, hi), &edge| (lo.min(edge), hi.max(edge)))
}

/// A [`ThresholdRule`] a panel carries to the composite that paints its axis.
#[derive(Clone)]
pub struct PaintedRule {
    pub at: f64,
    pub tick_at: f64,
    pub stroke: String,
    pub width: f64,
}

impl PaintedRule {
    pub fn rule(&self) -> ThresholdRule<'_> {
        ThresholdRule { at: self.at, tick_at: self.tick_at, stroke: &self.stroke, width: self.width }
    }
}

/// The [`ThresholdRule`]s of painted `rules`.
pub fn thresholds(rules: &[PaintedRule]) -> Vec<ThresholdRule<'_>> {
    rules.iter().map(PaintedRule::rule).collect()
}

/// Whether a baseline rule painted at any of `rule_ys` lies on the plot edge `edge_y` the x axis
/// hangs from (within half a pixel of it).
pub fn rule_on_edge(rule_ys: impl IntoIterator<Item = f64>, edge_y: f64) -> bool {
    rule_ys.into_iter().any(|y| (y - edge_y).abs() < 0.5)
}

/// The horizontal extent a floor rule paints so it covers the outermost stroke of every drawn x
/// tick and vertical gridline at `xs` (the axis's snapped positions): never shorter than
/// `[0, plot_w]`.
pub fn floor_rule_span(plot_w: f64, ax_x: &AxisStyle, ticks_drawn: bool, xs: impl IntoIterator<Item = f64>) -> (f64, f64) {
    let ticks = ticks_drawn.then(|| ax_x.ticks.width.unwrap_or(1.0));
    let grid = ax_x.grid.visible.unwrap_or(false).then(|| ax_x.grid.width.unwrap_or(1.0));
    let Some(stroke_w) = ticks.into_iter().chain(grid).reduce(f64::max) else { return (0.0, plot_w) };
    xs.into_iter().fold((0.0, plot_w), |(lo, hi), x| (lo.min(x - stroke_w / 2.0), hi.max(x + stroke_w / 2.0)))
}

/// One x tick per center in `xs`, drawn exactly there (callers pass the axis's snapped positions,
/// the ones its vertical gridlines use), from `floor_y` to `end_y`, stroked in `floor_rule` when a
/// baseline rule sits on the floor and in the themed tick color otherwise. A tick at the value of a
/// vertical threshold rule in `rules` is that rule continued instead.
pub fn x_tick_marks(
    ticks: &AxisTicks,
    floor_rule: Option<&str>,
    rules: &[ThresholdRule],
    xs: impl IntoIterator<Item = f64>,
    (floor_y, end_y): (f64, f64),
) -> Result<Vec<Node>, String> {
    let themed = required_ink(ticks.color.as_deref(), "axis", "ticks.color")?;
    let stroke = floor_rule.unwrap_or(themed);
    let width = ticks.width.unwrap_or(1.0);
    Ok(xs
        .into_iter()
        .map(|x| {
            let (x, stroke, width) = tick_look(rules, x, stroke, width);
            crate::contract::rule(Role::Axis, (x, floor_y), (x, end_y), stroke, width)
        })
        .collect())
}

/// The `domainMin` a zero-anchored measure scale pins (`zero_anchor_pinned_floor`,
/// `type_inference.py`): its baked ladder's lowest rung, never an authored
/// `scale.values` (a statement about tick positions, not the domain). `None` pins
/// nothing: a literal 0 would sit at the bottom of an all-negative domain.
pub fn zero_anchor_pinned_floor(axis: &AxisStyle) -> Option<f64> {
    let authored_values = axis.scale.get("values").is_some_and(|v| !v.is_null());
    if authored_values { None } else { axis.tick_values.first().copied() }
}

/// `scale`'s position for `v`. A log scale with a zero floor (an area's fill baseline
/// joining the domain) puts every value at -Infinity / -Infinity, which Vega's SVG
/// prints as 0.
pub fn zero_floor_position(scale: &d3rs::scale::Continuous, v: f64) -> f64 {
    if matches!(scale.transform, d3rs::scale::Transform::Log { .. }) && scale.domain[0] == 0.0 {
        0.0
    } else {
        scale.scale(v)
    }
}

/// Production's `effective_measure_domain` (`emitters/_cartesian.py`): the
/// `(lo, hi)` a measure axis actually renders, in the SAME branch order —
/// the one function `unity_rule_fires` and `x_threshold_fires` both call,
/// so the two gates cannot drift on where an axis starts and ends:
///
/// 1. **Authored domain** wins outright, regardless of `data_extent`. Strict
///    numeric: the line and bar y scales read this same pair. `x_threshold_fires`
///    coerces string ends itself, as the scatter x scale does.
/// 2. **Baked `domain_min`/`domain_max`** — the headroom-expanded edges,
///    read per-edge (resolve bakes only the top on a zero-anchored axis).
/// 3. **The zero-anchor floor**, for a low edge resolve left unbaked: an
///    axis whose AUTHORED `scale.continuous.zero: true` pin
///    (`is_zero_anchored`) reads the baked ladder's own first rung
///    (`tick_values.first()`) — but never when `scale.values` is set (an
///    authored tick list states positions, not a domain bound,
///    `zero_anchor_domain_floor`'s own provenance rule) — else
///    `0.0.min(data_lo)`, never a bare `0.0`: that literal is a floor only
///    while the data stays non-negative.
/// 4. **The data extent**, what Vega-Lite auto-fits an unpinned axis to.
///
/// On an unauthored x-axis branch 2 never engages (resolve bakes no
/// `domain_min`/`domain_max` for x). Branch 3 engages when resolve baked
/// `scale.continuous.zero: true`: scatter's percent-formatted quantitative x
/// does (`_bake_x_zero`). Any other x reduces to "authored domain,
/// else the data extent".
///
/// `data_extent` is `None` when the measure column carried no numeric
/// rows — mirrors production's `data_extent is None` early return, which
/// bails out even when `domain_max` IS baked (nothing to pair it with).
pub fn effective_measure_domain(
    axis: &AxisStyle,
    data_extent: Option<(f64, f64)>,
) -> Option<(f64, f64)> {
    let zero_anchored = axis.is_zero_anchored();
    ::bind::plot::domain::effective_domain(
        axis.authored_continuous_domain(),
        (axis.domain_min, axis.domain_max),
        zero_anchored,
        zero_anchored.then(|| axis.zero_anchor_floor()).flatten(),
        data_extent,
    )
}

/// Production's `_resolved_percent_format` (`baseline.py:119`): whether the
/// resolved axis label format is percent-shaped.
pub fn measure_is_percent(ax_y: &AxisStyle) -> bool {
    ax_y.labels.spec().is_some_and(|f| f.contains('%'))
}

/// Production's `_apply_unity` gate (`baseline.py`): whether a `datum: 1`
/// rule fires on a percent-formatted measure axis — `_y_carries_the_
/// measure` (`ax_y.is_quantitative`) folded in here, not left to the
/// caller, since production's own gate owns that check. `data_min`/`data_max`
/// are the measure column's raw extent (`f64::INFINITY`/`NEG_INFINITY` when
/// nothing parsed) — `effective_measure_domain`'s last-resort edge.
pub fn unity_rule_fires(ax_y: &AxisStyle, data_min: f64, data_max: f64) -> bool {
    if !ax_y.is_quantitative {
        return false;
    }
    if !(measure_is_percent(ax_y) && ax_y.grid.visible.unwrap_or(false) && ax_y.grid.threshold_visible()) {
        return false;
    }
    let data_extent = data_min.is_finite().then_some((data_min, data_max));
    match effective_measure_domain(ax_y, data_extent) {
        Some((lo, hi)) => lo <= 1.0 && 1.0 <= hi,
        None => false,
    }
}

/// Production's `BaselineFeature._apply_x_threshold` gate (`baseline.py`):
/// whether a `datum: 0` (`require_percent: false`) or `datum: 1`
/// (`require_percent: true`) rule fires on a quantitative x axis —
/// independent of the measure-axis zero/unity rules above, since a chart
/// can carry both a quantitative x AND a quantitative y (an ordinary x-y
/// scatter). `axis_x.is_quantitative` folded in here, mirroring
/// production's own gate. `require_percent` reads `ax_x`'s OWN resolved
/// label format (`_resolved_percent_format(axis_x)`). `data_min`/`data_max`
/// are the x column's raw extent — `effective_measure_domain`'s last-resort edge, same law
/// the unity gate above shares, never re-derived.
pub fn x_threshold_fires(
    ax_x: &AxisStyle,
    require_percent: bool,
    datum: f64,
    data_min: f64,
    data_max: f64,
) -> bool {
    if !ax_x.is_quantitative || ax_x.is_log_scale() {
        return false;
    }
    if require_percent && !ax_x.labels.spec().is_some_and(|f| f.contains('%')) {
        return false;
    }
    if !ax_x.grid.visible.unwrap_or(false) || !ax_x.grid.threshold_visible() {
        return false;
    }
    let data_extent = data_min.is_finite().then_some((data_min, data_max));
    // The scatter x scale renders the coerced pair, so the gate reads it too.
    let domain = match ax_x.coerced_continuous_domain() {
        Some((a, b)) => Some((a.min(b), a.max(b))),
        None => effective_measure_domain(ax_x, data_extent),
    };
    match domain {
        Some((lo, hi)) => lo <= datum && datum <= hi,
        None => false,
    }
}

// ── Title (shared shape across families) ──────────────────────────────────

/// `ResolvedChart.canvas`: the chart's opaque composited canvas, always the
/// 6-digit `#rrggbb` hex `rgb01_to_hex` emits (`compile/resolve/style/palette.py:
/// 1383` `ink_canvas`, `colors.py:441`). Anything else is a payload that was
/// never composited, and knockout ink read from it would be a guess.
pub(crate) fn de_canvas<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    let canvas = Option::<String>::deserialize(d)?.ok_or_else(|| {
        serde::de::Error::custom("canvas is null, not an opaque #rrggbb color")
    })?;
    let is_hex = canvas.len() == 7
        && canvas.starts_with('#')
        && canvas[1..].bytes().all(|b| b.is_ascii_hexdigit());
    if is_hex {
        Ok(canvas)
    } else {
        Err(serde::de::Error::custom(format!(
            "canvas {canvas:?} is not an opaque #rrggbb color"
        )))
    }
}

/// Deserialize a title/subtitle: an EMPTY string is no title.
///
/// The envelope carries `""` for an unauthored title — production's title
/// block is then absent from the spec entirely (VL emits `"title": null`
/// for `text: ""`), so nothing paints and no band is reserved. Normalizing
/// here rather than at each use site is the point: the guard was
/// previously applied at two of the four bar/scatter title reads, and the
/// two that missed it reserved a phantom 28px band under an empty `<text>`
/// element on eight corpus cases.
///
/// EXACTLY empty, never whitespace-trimmed: production gates on Python
/// truthiness (`set_chart_title`), and `"   "` is truthy, so a
/// whitespace title survives into the spec and reserves its full band —
/// measured, scenegraph origin `[30, 19]` for `"   "` against `[30, 2]`
/// for `""`. Trimming here shifted such a chart 28px off the reference.
pub fn de_nonempty_string<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.is_empty()))
}

/// Authored value labels (`style.marks.<mark>.labels` → the resolved
/// `labels` slice) — production's one `value_labels` feature emits these as
/// a text layer for bar, line, area and scatter alike, so the payload slice
/// is one shape whatever family reads it. The position VOCABULARY differs
/// per family (`BAR_POS_MAP_VERTICAL` vs `_LINE_POS_MAP`), and stays with
/// the family that draws it.
#[derive(Deserialize, Clone)]
#[serde(from = "MarkLabelsWire")]
pub struct MarkLabels {
    /// On for `true`, `"last"` and an anchor list.
    pub visible: bool,
    /// Compile resolved `"auto"`: no label is authored, but a bar too short to
    /// see keeps its zero label. An authored `false` hides that label too.
    pub visible_auto: bool,
    /// The marks of each series `labels.visible` names; empty labels every mark.
    /// Only point, line and bar labels author these; every other reader of these
    /// labels calls `refuse_anchors`.
    pub anchors: Vec<LabelAnchor>,
    /// Label a different column than the measure.
    pub field: Option<String>,
    pub format: Option<ResolvedFormat>,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    pub font: Option<Font>,
    pub position: Option<String>,
    /// Compile resolved no `position`, `dx` or `dy`: the label starts at `top`
    /// and may step to a clearer spot. Anything authored pins it. Only line,
    /// area and scatter point labels read it.
    pub auto: bool,
    /// `false` leaves the segments of a stacked bar unlabeled (the total
    /// label is its own layer); see `families/bar/bind.rs`.
    pub stacked: Option<bool>,
    /// A bar's label template, which prints instead of the formatted value.
    pub template: Option<String>,
}

#[derive(Deserialize)]
struct MarkLabelsWire {
    visible: LabelsVisible,
    /// Label a different column than the measure.
    #[serde(default)]
    field: Option<String>,
    #[serde(default)]
    format: Option<ResolvedFormat>,
    #[serde(default)]
    dx: Option<f64>,
    #[serde(default)]
    dy: Option<f64>,
    #[serde(default)]
    font: Option<Font>,
    #[serde(default)]
    position: Option<String>,
    #[serde(default)]
    auto: bool,
    #[serde(default)]
    stacked: Option<bool>,
    #[serde(default)]
    template: Option<String>,
}

/// `labels.visible` on the wire: `true`, `false`, `"auto"`, `"last"`, or a list of anchors.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum LabelsVisible {
    Flag(bool),
    Auto(AutoTag),
    Last(LastTag),
    Anchors(Vec<AnchorWire>),
}

use board_model::style::marks::LabelAnchor;

/// One `labels.visible` anchor on the wire.
#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct AnchorWire(LabelAnchor);

impl TryFrom<String> for AnchorWire {
    type Error = String;
    fn try_from(name: String) -> Result<Self, String> {
        LabelAnchor::try_from(name.as_str()).map(AnchorWire)
    }
}

#[derive(Deserialize)]
enum AutoTag {
    #[serde(rename = "auto")]
    Auto,
}

#[derive(Deserialize)]
enum LastTag {
    #[serde(rename = "last")]
    Last,
}

impl LabelsVisible {
    /// Any labels at all: everything but `false` and `"auto"` draws some.
    pub(crate) fn on(&self) -> bool {
        !matches!(self, Self::Flag(false) | Self::Auto(_))
    }

    fn anchors(self) -> Vec<LabelAnchor> {
        match self {
            Self::Flag(_) | Self::Auto(_) => Vec::new(),
            Self::Last(_) => vec![LabelAnchor::Last],
            Self::Anchors(anchors) => anchors.into_iter().map(|AnchorWire(anchor)| anchor).collect(),
        }
    }
}

impl From<MarkLabelsWire> for MarkLabels {
    fn from(w: MarkLabelsWire) -> Self {
        MarkLabels {
            visible: w.visible.on(),
            visible_auto: matches!(w.visible, LabelsVisible::Auto(_)),
            anchors: w.visible.anchors(),
            field: w.field,
            format: w.format,
            dx: w.dx,
            dy: w.dy,
            font: w.font,
            position: w.position,
            auto: w.auto,
            stacked: w.stacked,
            template: w.template,
        }
    }
}

impl MarkLabels {
    /// Backstop for `ERR-LABELS-ANCHOR-UNSUPPORTED` (compile): a reader with no notion of
    /// a series' own marks refuses anchors by name.
    pub fn refuse_anchors(&self, family: &str) -> Result<(), String> {
        if !self.anchors.is_empty() {
            return Err(format!("{family}: labels.visible anchors need a line or bar chart; use true to label every mark"));
        }
        Ok(())
    }

    /// `labels_draw_text`: whether `labels.field` names a column holding a
    /// non-number, so every value prints verbatim. An unset field labels the
    /// numeric measure; a column with no value anywhere stays on the number path.
    pub fn field_is_text(&self, rows: &[serde_json::Map<String, Value>]) -> bool {
        self.field.as_deref().is_some_and(|field| ::bind::value_labels::field_is_text(rows, field))
    }

    /// `(text, blank)` of one row's label: `labels.field`'s cell ([`::bind::value_labels::field_text`]), or
    /// the formatted measure `value` where no field is set. The error carries no family prefix.
    pub fn field_text(
        &self,
        is_house: bool,
        field_is_text: bool,
        row: Option<&serde_json::Map<String, Value>>,
        value: f64,
    ) -> Result<(String, bool), String> {
        let Some(field) = self.field.as_deref() else {
            return Ok((format_mark_label(self.format.as_ref(), value, is_house)?, false));
        };
        let text = ::bind::value_labels::field_text(row.and_then(|row| row.get(field)), field, field_is_text, |number| format_mark_label(self.format.as_ref(), number, is_house))?;
        Ok(text.map_or((String::new(), true), |text| (text, false)))
    }
}

pub use ::bind::value_labels::format_mark_label;


/// A value label's `font.color` that stands for its mark's series color.
pub const SERIES_INK: &str = "series";

pub use ::bind::derived::OUTSIDE_INK_CONTRAST;

/// The board's text color: the ink a value label takes before the ground it sits on moves it,
/// when nothing authored or inherited names one.
pub(crate) fn board_text_ink(board: Option<&crate::BoardStyle>) -> Result<String, String> {
    board
        .and_then(|b| b.font_color.clone())
        .ok_or_else(|| "value labels: the payload carries no board_style.font_color to ink them".into())
}

/// An unauthored value label's ink on `canvas`: the board's text color, lifted until it keeps
/// [`OUTSIDE_INK_CONTRAST`] against a canvas it would vanish into.
pub(crate) fn canvas_label_ink(board: Option<&crate::BoardStyle>, canvas: &str) -> Result<String, String> {
    let ink = board.and_then(|b| b.ink.as_deref());
    dbt_charts_color::ensure_readable_ink(&board_text_ink(board)?, canvas, OUTSIDE_INK_CONTRAST, ink)
}

/// The face a value label paints in: its own font, else the theme's text-mark
/// font, per field. Errors when the payload carries neither, rather than
/// painting in a guessed face.
pub fn value_label_face(
    own: Option<&Font>,
    board: Option<&crate::BoardStyle>,
) -> Result<(String, f64), String> {
    let text_mark = board.map(|b| &b.text_mark_font);
    let family = own.and_then(|f| f.family.clone()).or_else(|| text_mark.map(|t| t.family.clone()));
    let size = own.and_then(|f| f.size).or_else(|| text_mark.map(|t| t.size));
    family.zip(size).ok_or_else(|| {
        "value labels: no labels.font, and the payload carries no board_style to name the text-mark face".into()
    })
}

/// `WARN-VALUE-LABELS-CROWD-WIDTH`: one painted label set's placed inks, each
/// with the painted width of the bar it is drawn over (`None` for a label that
/// is not over a vertical bar). Raises once, for the worst offender, when two
/// labels' inks overlap or a label is wider than its own bar. `layer` names the
/// authored layer whose labels these are, `None` for the chart's own.
pub fn warn_value_labels_crowd(
    chart_id: &str,
    layer: Option<usize>,
    labels: impl IntoIterator<Item = (crate::vega_fit::Bounds, Option<f64>)>,
) {
    let inks = labels.into_iter().map(|(ink, room)| (scene::Bounds { x1: ink.x1, y1: ink.y1, x2: ink.x2, y2: ink.y2 }, room));
    let worst = ::layout::plot::bar_labels::crowded_worst(inks);
    if let Some((label_width, slot_width)) = worst {
        diagnostic::warn(
            Diagnostic::new(
                &codes::WARN_VALUE_LABELS_CROWD_WIDTH,
                [
                    ("chart_id", json!(chart_id)),
                    ("label_width", json!(label_width)),
                    ("slot_width", json!(slot_width)),
                ],
            )
            .with_sink_param("layer", json!(layer)),
        );
    }
}

#[cfg(test)]
mod title_block_tests {
    use super::*;
    use measure::FontBook;

    fn fonts() -> FontBook {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        );
        FontBook::load_dir(dir).expect("test fonts load")
    }

    #[test]
    fn a_titled_chart_without_a_painted_size_is_refused() {
        let style: TitleStyle =
            serde_json::from_value(serde_json::json!({"font": {"family": "Inter"}})).expect("style");
        let err = painted_title_size(true, Some(&style)).unwrap_err();
        assert!(err.contains("carries no size"), "{err}");
        assert_eq!(painted_title_size(false, None), Ok(0.0));
    }

    /// The pre-pass measures at the size the title paints at: a title that
    /// fits at its 14px paint size must not be truncated as if it were 18px.
    #[test]
    fn wrap_measures_at_the_paint_size() {
        let fonts = fonts();
        let text = "Stacked Area — Vertical Grid Behind the Mark";
        let limit = 350.0;
        assert!(fonts.measure(text, "Inter", 14.0).expect("measures") < limit);
        assert!(fonts.measure(text, "Inter", 18.0).expect("measures") > limit);

        let style: TitleStyle = serde_json::from_value(serde_json::json!({
            "font": {"family": "Inter"},
            "max_lines": 1
        }))
        .expect("title style");

        let at_paint = wrap_title_block(Some(text), None, Some(&style), 14.0, limit, &fonts)
            .expect("title block");
        assert_eq!(at_paint.title_lines, vec![text.to_string()]);
        let larger = wrap_title_block(Some(text), None, Some(&style), 18.0, limit, &fonts)
            .expect("title block");
        assert_ne!(larger.title_lines[0], text, "at 18px the title must truncate");
    }

    /// Vega bounds an over-long text mark at its `limit` itself — the limit
    /// production compiles onto the title (`compute_title_limit`: the padded
    /// card width, the same number this helper wraps against), not the
    /// ellipsized string it draws (probe: limit 320, drawn string 314,
    /// reserved 320.0). The wrap measures in Inter while the ink measures
    /// in the title's own family, so a family wider than Inter can keep one
    /// line and still measure past the limit — the ink contributes the
    /// limit, never the overflow.
    #[test]
    fn a_title_wider_than_its_limit_contributes_only_the_limit() {
        let fonts = fonts();
        let text = "Same Chart with the Feature OFF and a Side Legend Beside It";
        let style: TitleStyle = serde_json::from_value(serde_json::json!({
            "font": {"family": "'Source Code Pro', monospace", "size": 18.0}
        }))
        .expect("title style");
        let limit = 560.0;
        assert!(
            fonts.measure(text, "Inter", 18.0).expect("measures") < limit,
            "fixture must survive the wrap on one line"
        );
        let measured = fonts
            .measure(text, "'Source Code Pro', monospace", 18.0)
            .expect("measures");
        assert!(measured > limit, "fixture must overflow the limit: {measured}");

        let block = wrap_title_block(Some(text), None, Some(&style), 18.0, limit, &fonts)
            .expect("title block");
        assert_eq!(block.title_lines.len(), 1, "fixture wrapped: {:?}", block.title_lines);
        assert_eq!(block.ink.expect("titled").width, limit);

        // The subtitle row carries the same limit, and `TitleInk` takes the
        // wider of the two — so an overflowing subtitle under a short title
        // must cap as well.
        let subtitled: TitleStyle = serde_json::from_value(serde_json::json!({
            "font": {"family": "'Source Code Pro', monospace", "size": 18.0},
            "subtitle": {"font": {"family": "'Source Code Pro', monospace", "size": 18.0}}
        }))
        .expect("title style");
        let block =
            wrap_title_block(Some("Short"), Some(text), Some(&subtitled), 18.0, limit, &fonts)
                .expect("title block");
        assert_eq!(block.sub_lines.len(), 1, "fixture wrapped: {:?}", block.sub_lines);
        assert_eq!(block.ink.expect("titled").width, limit);
    }

    /// A subtitle with no title reserves the band a title of the subtitle's own
    /// size and line count would, and draws from the title row's top.
    #[test]
    fn a_subtitle_without_a_title_is_the_blocks_only_row() {
        let fonts = fonts();
        let style: TitleStyle = serde_json::from_value(serde_json::json!({
            "font": {"family": "Inter", "size": 18.0},
            "subtitle": {"font": {"family": "Inter", "size": 11.0}}
        }))
        .expect("title style");
        let block = wrap_title_block(None, Some("by region"), Some(&style), 18.0, 300.0, &fonts)
            .expect("title block");
        assert!(block.title_lines.is_empty());
        let width = fonts.measure("by region", "Inter", 11.0).expect("measures");
        let ink = block.ink.clone().expect("a subtitle reserves a band");
        let alone = crate::vega_fit::TitleInk::with_lines(11.0, 1, 10.0, width);
        assert_eq!((ink.ink_h, ink.dy_quirk, ink.offset), (alone.ink_h, alone.dy_quirk, alone.offset));
        let nodes = title_block_nodes(&block, Some(&style), 0.0, 40.0, 18.0);
        assert_eq!(nodes.len(), 1);
        let printed = print::print(&nodes);
        assert!(printed.contains(r#"data-authored-kind="subtitle""#), "{printed}");
        let y = 40.0 + measure::baseline_shift("top", 11.0);
        assert!(printed.contains(&format!(r#"y="{}""#, y)), "{printed}");
    }

    /// The wrap pass above (Inter-measured, mirroring production's own
    /// `prepare_title_text` pre-pass) decides this title needs no
    /// truncation — it fits on one line under Inter's estimate. But Vega
    /// draws EVERY title/subtitle text mark with `limit` set, and enforces
    /// it natively at render time using its OWN measurement (the row's own
    /// paint family) — a SEPARATE mechanism from the Python pre-pass, which
    /// clips with an ellipsis regardless of what the pre-pass decided.
    /// Probed on the real corpus row this fixture mirrors
    /// (`dual-y-axis-lab/revenue_vs_conversion_auto_split`): the compiled
    /// spec carries `limit: 568` with the FULL, untruncated title text
    /// (`prepare_title_text` measured ~550px in Inter and left it alone),
    /// yet the rendered reference SVG draws "...Only …" — ellipsized by
    /// Vega itself, not by Python. `common::truncate_label` already ports
    /// Vega's own `truncate` rule; this reuses it here.
    #[test]
    fn a_title_that_fits_under_inters_estimate_still_clips_in_its_own_wider_family() {
        let fonts = fonts();
        let text = "Same Chart with the Feature OFF and a Side Legend Beside It";
        let style: TitleStyle = serde_json::from_value(serde_json::json!({
            "font": {"family": "'Source Code Pro', monospace", "size": 18.0},
            "max_lines": 1
        }))
        .expect("title style");
        let limit = 560.0;
        assert!(
            fonts.measure(text, "Inter", 18.0).expect("measures") < limit,
            "fixture must survive the Inter-measured wrap pass on one line"
        );
        let family = "'Source Code Pro', monospace";
        let shaped = fonts.measure_shaped(text, family, 18.0).expect("measures");
        assert!(shaped > limit, "fixture must overflow the limit in its own family: {shaped}");

        let block = wrap_title_block(Some(text), None, Some(&style), 18.0, limit, &fonts)
            .expect("title block");
        assert_eq!(block.title_lines.len(), 1, "still one row: {:?}", block.title_lines);
        assert_ne!(block.title_lines[0], text, "the drawn row is shortened, not the full string");
        assert!(
            block.title_lines[0].ends_with('\u{2026}'),
            "Vega's own limit clip ellipsizes the drawn row: {:?}",
            block.title_lines
        );
        let drawn_w = fonts.measure_shaped(&block.title_lines[0], family, 18.0).expect("measures");
        assert!(drawn_w <= limit, "the ellipsized row itself fits the limit: {drawn_w}");
        assert_eq!(block.ink.expect("titled").width, limit, "ink still reserves exactly the limit");
    }
}

#[cfg(test)]
mod truncate_label_tests {
    use super::*;
    use measure::FontBook;

    fn fonts() -> FontBook {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        );
        FontBook::load_dir(dir).expect("test fonts load")
    }

    const FAMILY: &str = "'Inter Variable', 'Noto Emoji', Inter, system-ui, sans-serif";

    #[test]
    fn fits_within_limit_is_unchanged() {
        let fonts = fonts();
        assert_eq!(truncate_label("Alpha", 180.0, FAMILY, 11.0, &fonts, false).unwrap(), "Alpha");
    }

    #[test]
    fn over_limit_truncates_to_the_reference_prefix() {
        // Oracle: bar_review's reference y label — "Emerging Product and
        // Innovation Bets" (199.4px) over the 180px labelLimit truncates
        // to "Emerging Product and Innovatio…" (176.3px); one more
        // character, "…Innovation…", measures 182.8px, over the limit.
        let fonts = fonts();
        let got = truncate_label(
            "Emerging Product and Innovation Bets",
            180.0,
            FAMILY,
            11.0,
            &fonts,
            false,
        )
        .unwrap();
        assert_eq!(got, "Emerging Product and Innovatio\u{2026}");
    }

    #[test]
    fn word_boundary_limit_draws_no_space_before_the_ellipsis() {
        // Probed against vl_convert over "Emerging Product and Innovation
        // Bets" at 11px Inter: limit 59.0 is the first word-boundary
        // transition in the sweep, where Vega draws "Emerging …".
        let fonts = fonts();
        let got = truncate_label(
            "Emerging Product and Innovation Bets",
            59.0,
            FAMILY,
            11.0,
            &fonts,
            false,
        )
        .unwrap();
        assert_eq!(got, "Emerging\u{2026}");
    }
}

/// The band a [`plain_title_node`] reserves above the plot.
pub fn plain_title_height(style: Option<&TitleStyle>) -> f64 {
    style.and_then(|t| t.font.size).unwrap_or(18.0) + 10.0
}

/// The standard chart title as a node: the title with `font.case` applied, anchored start at `x`.
///
/// `pad_t` is the top padding; the baseline is `pad_t + baseline_shift("top", size)`, Vega's own
/// top-baseline shift (the law `emit_title_vega` uses).
pub fn plain_title_node(title: &str, style: Option<&TitleStyle>, x: f64, pad_t: f64) -> Node {
    let f = style.map(|t| &t.font);
    let family = f.and_then(|f| f.family.as_deref()).unwrap_or("serif");
    let size = f.and_then(|f| f.size).unwrap_or(18.0);
    let color = f.and_then(|f| f.color.as_deref()).unwrap_or("#1a1a1a");
    let weight = f.map(|f| f.weight_str()).unwrap_or_else(|| "600".into());
    let y_baseline = pad_t + measure::baseline_shift("top", size);
    // Production applies title_style.font.case at render time
    // (translate.py -> spec_builders.set_chart_title -> text/case.py
    // apply_case); subtitle stays raw (case is never applied there).
    let font_case = f.and_then(|f| f.case.as_deref()).unwrap_or("none");
    // An unsupported case value (slug/camel; never emitted for a title by production
    // themes) is a payload bug, so it fails loudly here rather than silently falling
    // back to the raw title.
    let cased_title = display_text::case::apply_case(title, font_case)
        .unwrap_or_else(|e| panic!("plain_title_node: {e}"));
    Node::text(Role::Title, (x, y_baseline), Attrs::new().set("class", "role-title-text").vega("font-family", family).num("font-size", size).quick_some("font-style", f.and_then(|f| f.style.as_deref())).set("font-weight", weight).set("fill", color).set("data-authored-kind", "title"), cased_title)
}


/// A chart's authored `field_labels`: column -> display text, painted verbatim.
pub type FieldLabels = std::collections::HashMap<String, String>;

/// `core/text/case.py::field_display_text`: the authored `field_labels` entry
/// verbatim, else `display_text::slug_to_display` (derived text takes the slot's case).
pub fn field_display_text(
    field: &str,
    field_labels: &FieldLabels,
    font_case: &str,
) -> Result<String, String> {
    match field_labels.get(field) {
        Some(label) => Ok(label.clone()),
        None => display_text::slug_to_display(field, font_case),
    }
}

/// Axis title text: an authored `x_label`/`y_label` wins (production never
/// case-transforms it either, see `resolve_xy_titles`), else `field_title`
/// (the `field_labels` entry, else `slug_to_text`). A newline in authored text
/// reads as a space: only [`wrapped_axis_title`] puts line breaks in a title.
pub fn axis_title_text(
    field: &str,
    label: Option<&str>,
    field_labels: &FieldLabels,
) -> Result<String, String> {
    match label {
        Some(label) => Ok(display_text::collapse_title_newlines(label)),
        None => display_text::field_title(field, field_labels),
    }
}


pub use ::layout::chrome::wrap::axis_title_truncated;

/// The axis title as it paints: `text` wrapped by [`::layout::chrome::wrap::wrap_axis_title`] and joined
/// by newlines, with `WARN-AXIS-TITLE-TRUNCATED` when authored text was cut.
/// `extent` is the chart size along the title's direction and `authored_field`
/// the YAML key the text came from; `panels` is how many facet panels share the extent. A hidden title still wraps and warns, as
/// production's `resolve_xy_titles` does.
pub fn wrapped_axis_title(
    chart_id: &str,
    authored_field: &str,
    text: &str,
    font: &Font,
    extent: f64,
    panels: f64,
    fonts: &measure::FontBook,
) -> Result<String, String> {
    let (title, cut) = axis_title_lines(chart_id, authored_field, text, font, extent, panels, fonts)?;
    cut.into_iter().for_each(diagnostic::warn);
    Ok(title)
}

/// [`wrapped_axis_title`] with the truncation finding returned rather than recorded.
pub fn axis_title_lines(
    chart_id: &str,
    authored_field: &str,
    text: &str,
    font: &Font,
    extent: f64,
    panels: f64,
    fonts: &measure::FontBook,
) -> Result<(String, Option<Diagnostic>), String> {
    if text.is_empty() {
        return Ok((String::new(), None));
    }
    let size = font.size_or(11.0);
    let (lines, truncated) = ::layout::chrome::wrap::wrap_axis_title(text, extent, panels, &|t| font.measure_weighted(fonts, t, size))?;
    Ok((lines.join("\n"), truncated.then(|| axis_title_truncated(chart_id, authored_field, text))))
}

/// One point value label's `<text>`: `baseline_y` already carries the anchor's
/// dy and the baseline's own font shift; `align` is `vega_fit::text_ink`'s
/// vocabulary; `font_style` is `Font::style`; `aria` the mark's label attributes.
#[allow(clippy::too_many_arguments)]
pub fn value_label(
    x: f64,
    baseline_y: f64,
    align: &str,
    family: &str,
    size: f64,
    weight: &str,
    font_style: Option<&str>,
    color: &str,
    aria: Attrs,
    text: &str,
) -> Node {
    let text_anchor = match align {
        "left" => "start",
        "right" => "end",
        _ => "middle",
    };
    let attrs = Attrs::new()
        .set("text-anchor", text_anchor)
        .vega("font-family", family)
        .num("font-size", size)
        .set("font-weight", weight);
    let attrs = match font_style {
        Some(style) => attrs.set("font-style", style),
        None => attrs,
    };
    Node::text(Role::Label, (x, baseline_y), attrs.set("fill", color).extend(aria), text)
}

#[cfg(test)]
mod axis_title_text_tests {
    use super::*;

    /// Vega draws a wrapped title's rows one `lineHeight` (font size plus 2)
    /// apart: 13px at the theme's 11px.
    #[test]
    fn a_wrapped_title_steps_by_vegas_line_height() {
        let style: ::layout::chrome::axis_style::AxisTitleStyle = serde_json::from_value(serde_json::json!({
            "font": {"family": "sans-serif", "size": 11.0, "weight": "600"}, "padding": 10.0, "visible": true
        }))
        .unwrap();
        let out = print::print(&axis_title_at("first\nsecond", &style, 50.0, 30.0, None).into_iter().collect::<Vec<_>>());
        assert!(out.contains("dy=\"13\""), "{out}");
        assert_eq!(::layout::chrome::axis_title::extra_title_lines("first\nsecond", 11.0), 13.0);
    }

    #[test]
    fn an_authored_newline_reads_as_a_space() {
        let labels = FieldLabels::new();
        assert_eq!(axis_title_text("revenue", Some("Net\nrevenue"), &labels).unwrap(), "Net revenue");
    }
}

// ── Wide-measures fold ───────────────────────────────────────────────────────
//
// A wide (`y: [a, b]`) cartesian chart unfolds into one row per (source row,
// measure) — production's VL `fold` transform, mirrored host-side by
// `unfold_wide_rows` (`compile/resolve/chart/_wide_fields.py`) so
// non-render code can reason about the long rows the same way an authored
// `color:` chart's rows already are. The fold is the ONE substitution a
// wide-capable family needs: replace `payload.rows` with its unfolded form
// and the chart's `color` field with `WIDE_LABEL_FIELD`, once, before any
// other law runs — `y` is already `WIDE_VALUE_FIELD` by construction, since
// the resolver bakes it onto the payload's own `y` (`bake_wide_measures_kwargs`).

pub use display_text::wide_measures_title;

/// The value axis's title: the authored `y_label`, else the measure's own
/// title, which on a folded multi-measure chart (`field` is then the synthetic
/// value field) is the joined measure names.
pub fn measure_title(
    field: &str,
    label: Option<&str>,
    wide_measures: &[String],
    field_labels: &FieldLabels,
) -> Result<String, String> {
    match (label, wide_measures.is_empty()) {
        (_, true) => axis_title_text(field, label, field_labels),
        (Some(label), false) => Ok(display_text::collapse_title_newlines(label)),
        (None, false) => wide_measures_title(wide_measures, field_labels),
    }
}

/// The authored axis label a hover names its value by. A blank `x_label` or
/// `y_label` only hides the axis title, so the hover then reads the field's
/// own title, as with no label authored.
pub fn hover_label(label: Option<&str>) -> Option<&str> {
    label.filter(|label| !label.trim().is_empty())
}

// Named engine format → d3 spec (`PREDEFINED_SPECS`). Shared by kpi.rs and
// table.rs — the only two families with a `format:` column that can name a
// predefined number format. The SI members carry an explicit `.3` because d3's
// `s` type defaults to six significant digits and `~` only trims trailing zeros:
// a bare `~s` renders 50752.9 as `50.7529 K`, six significant figures under a name
// that promises brevity. `compact` and `currency_compact` are the deliberate
// two-figure exception (`1.2M`, `45K`).
pub use ::bind::formats::{
    check_percent_range, format_kpi_parts, py_lstrip, py_rstrip, suffix_at_register, FormatParts,
    KpiParts, Notation, PartsOptions, Repeat, ResolvedFormat, ScaledColumn, SignPlacement,
};

pub fn predefined_number_spec(name: &str) -> Option<&'static str> {
    d3rs::format::predefined_spec(name).map(|spec| spec.d3)
}

#[cfg(test)]
mod axis_title_tests {
    use super::*;

    #[test]
    fn axis_title_text_prefers_axis_label_then_field_label() {
        let labels = FieldLabels::from([("category".to_string(), "Product line".to_string())]);
        assert_eq!(axis_title_text("category", Some("Category Label"), &labels).unwrap(), "Category Label");
        assert_eq!(axis_title_text("category", None, &labels).unwrap(), "Product line");
        assert_eq!(axis_title_text("order_month", None, &FieldLabels::new()).unwrap(), "Order month");
    }

    #[test]
    fn field_display_text_cases_derived_text_but_not_authored_labels() {
        let labels = FieldLabels::from([("seg".to_string(), "customer SEG".to_string())]);
        assert_eq!(field_display_text("seg", &labels, "title").unwrap(), "customer SEG");
        assert_eq!(field_display_text("revenue_usd", &labels, "title").unwrap(), "Revenue ($)");
    }
}

#[cfg(test)]
mod format_y_label_tests {
    use super::*;

    /// `inject_axis_numeral_expr`'s tick_label arm, traced on
    /// `playground/number-format-affixes`: an anchored affix paints on the
    /// anchor tick alone and leads the sign ("US$−500" over bare "−400"); with
    /// `anchor_at_start: None` it repeats on every non-zero tick at the
    /// format's own placement ("−US$500"); a suffix rides the digits; the
    /// zero tick stays bare.
    #[test]
    fn a_tick_label_ladder_paints_its_affix_on_the_anchor_or_every_tick() {
        let tl = |anchor: Option<bool>| TickLabelConfig {
            format: ",.0f".into(),
            prefix: String::new(),
            anchor_at_start: anchor,
            decimal_pad_table: vec![],
            si_format: None,
            scientific_format: None,
            column_forming: None,
        };
        let slot = |json: &str| serde_json::from_str::<ResolvedFormat>(json).unwrap();
        let usd = slot(r#"{"spec": ",.0f", "prefix": "US$"}"#);
        let chf = slot(r#"{"spec": ",.0f", "suffix": " CHF"}"#);
        let label = |tl: &TickLabelConfig, slot: &ResolvedFormat, v: f64, idx: usize| {
            format_y_label(v, None, Some(tl), Some(slot), idx, 4).unwrap()
        };
        let last = tl(Some(false));
        assert_eq!(label(&last, &usd, 1500.0, 3), "US$1,500");
        assert_eq!(label(&last, &usd, 1000.0, 2), "1,000");
        assert_eq!(label(&last, &usd, -500.0, 3), "US$\u{2212}500");
        assert_eq!(label(&last, &chf, 1500.0, 3), "1,500 CHF");
        assert_eq!(label(&last, &chf, 1000.0, 2), "1,000");
        let first = tl(Some(true));
        assert_eq!(label(&first, &usd, -1500.0, 0), "US$\u{2212}1,500");
        assert_eq!(label(&first, &usd, -500.0, 2), "\u{2212}500");
        let every = tl(None);
        assert_eq!(label(&every, &usd, 1500.0, 3), "US$1,500");
        assert_eq!(label(&every, &usd, 500.0, 1), "US$500");
        assert_eq!(label(&every, &usd, -500.0, 0), "\u{2212}US$500");
        assert_eq!(label(&every, &usd, 0.0, 1), "0");
        assert_eq!(label(&every, &chf, 500.0, 1), "500 CHF");
        // The baked currency symbol alone repeats the same way, the sign
        // leading it as d3's own symbol spec paints ("−$500").
        let dollar = TickLabelConfig { prefix: "$".into(), ..tl(None) };
        assert_eq!(format_y_label(-500.0, None, Some(&dollar), None, 1, 4).unwrap(), "\u{2212}$500");
        assert_eq!(format_y_label(0.0, None, Some(&dollar), None, 1, 4).unwrap(), "0");
    }

    // Measured against production's default (no ruler, no explicit format)
    // quantitative y-axis labelExpr: `format(datum.value, ",.0~f")` —
    // charts/line-graphs_0's revenue_trend_minimal renders ticks
    // 0/10000/20000/30000 as "0"/"10,000"/"20,000"/"30,000": thousands
    // grouping, no SI abbreviation, and always zero decimals regardless of
    // magnitude — a fixed spec, not a step-dependent precision choice.
    // The default ladder always arrives as a baked `tick_label` — resolve
    // never produces the no-ruler/no-tick_label/no-labels.format state from
    // a real payload (`_base.yaml:220-232` populates one or the other for
    // every quantitative axis).
    fn default_tick_label() -> TickLabelConfig {
        TickLabelConfig {
            format: ",.0~f".to_string(),
            prefix: String::new(),
            anchor_at_start: None,
            decimal_pad_table: vec![],
            si_format: None,
            scientific_format: None,
            column_forming: None,
        }
    }

    #[test]
    fn no_ruler_uses_thousands_grouped_integer_format() {
        let tl = default_tick_label();
        assert_eq!(format_y_label(0.0, None, Some(&tl), None, 0, 4).unwrap(), "0");
        assert_eq!(format_y_label(10000.0, None, Some(&tl), None, 1, 4).unwrap(), "10,000");
        assert_eq!(format_y_label(20000.0, None, Some(&tl), None, 2, 4).unwrap(), "20,000");
        assert_eq!(format_y_label(30000.0, None, Some(&tl), None, 3, 4).unwrap(), "30,000");
    }

    #[test]
    fn no_ruler_rounds_fractional_values_to_zero_decimals() {
        // ",.0~f" always rounds to an integer — no decimal digits at any
        // magnitude (measured: production never emits a fractional default
        // tick label).
        let tl = default_tick_label();
        assert_eq!(format_y_label(1234.6, None, Some(&tl), None, 0, 1).unwrap(), "1,235");
        // d3rs::format renders the minus sign as U+2212 (MINUS SIGN), not the
        // ASCII hyphen — the real tick_label formatting path, unlike the
        // removed ASCII-hyphen fallback.
        assert_eq!(format_y_label(-1234.6, None, Some(&tl), None, 0, 1).unwrap(), "\u{2212}1,235");
    }

    #[test]
    fn no_ruler_groups_large_magnitudes_without_si_abbreviation() {
        // playground/xaxis-cadence-ladder's `half_bar` renders "100K" only
        // because it carries a baked ruler; the no-ruler default never
        // abbreviates, however large the value.
        let tl = default_tick_label();
        assert_eq!(format_y_label(1_240_000.0, None, Some(&tl), None, 0, 1).unwrap(), "1,240,000");
    }

    #[test]
    fn no_ruler_no_tick_label_no_labels_format_uses_the_plain_vl_default() {
        // Real, reachable state for scatter (measured: charts/point-charts_2's
        // team_response_dots resolves with none of the three baked) — not a
        // resolve-time bug, so this must format, not error.
        assert_eq!(format_y_label(30000.0, None, None, None, 0, 1).unwrap(), "30,000");
        // The discriminating half: ",.0~f" emits U+2212, not ASCII '-'.
        // Reverting this arm to an ASCII-hyphen formatter fails here —
        // the glyphs differ and so does the measured label advance.
        assert_eq!(
            format_y_label(-1234.9, None, None, None, 0, 1).unwrap(),
            "\u{2212}1,235"
        );
    }

    #[test]
    fn no_ruler_no_tick_label_falls_back_to_authored_labels_format() {
        // Measured against charts/line-graphs_2's revenue_formatted
        // (`axis_y.labels.format: currency_whole`): resolve bakes no `tick_label`
        // for an author-written non-SI format — production's VL spec reads
        // `labels.format` ("$,.0f") directly, with no labelExpr override.
        assert_eq!(format_y_label(30000.0, None, None, Some(&ResolvedFormat::from("$,.0f")), 0, 1).unwrap(), "$30,000");
    }

    #[test]
    fn tick_label_wins_over_authored_labels_format_when_both_present() {
        // Should not co-occur in real payloads (ResolvedTickLabel's bake
        // gate is mutually exclusive with an authored format), but tick_label
        // is the more specific/authoritative signal when it does.
        let tl = TickLabelConfig { format: ",.1f".to_string(), ..default_tick_label() };
        assert_eq!(
            format_y_label(30000.0, None, Some(&tl), Some(&ResolvedFormat::from("$,.0f")), 0, 1).unwrap(),
            "30,000.0"
        );
    }

    fn si_tick_label() -> TickLabelConfig {
        // playground/measured-label-alignment-estimated-lab's own
        // right_orient_numeric_unbaked resolves tick_label {format: ".3~r",
        // si_format: ".3~s", scientific_format: ".3~e"} — a ladder-less axis
        // (no baked tick_values, `axis_quantitative.ticks.count` cleared).
        TickLabelConfig {
            format: ".3~r".to_string(),
            prefix: String::new(),
            anchor_at_start: None,
            decimal_pad_table: vec![],
            si_format: Some(".3~s".to_string()),
            scientific_format: Some(".3~e".to_string()),
            column_forming: None,
        }
    }

    #[test]
    fn si_format_compacts_at_or_above_unit_magnitude() {
        // Oracle: right_orient_numeric_unbaked's own reference ladder reads
        // "0" … "200k" … "1.6M", never the plain digit strings tl.format
        // alone would produce ("200000", "1600000").
        let tl = si_tick_label();
        assert_eq!(format_y_label(200_000.0, None, Some(&tl), None, 1, 9).unwrap(), "200k");
        assert_eq!(format_y_label(1_600_000.0, None, Some(&tl), None, 8, 9).unwrap(), "1.6M");
    }

    #[test]
    fn si_format_leaves_zero_on_the_plain_register() {
        // abs(0) < 1 routes to the sub-one branch, but datum.value !== 0
        // fails there too, so zero falls all the way through to plain
        // tl.format — never scientific's "0e+0".
        let tl = si_tick_label();
        assert_eq!(format_y_label(0.0, None, Some(&tl), None, 0, 9).unwrap(), "0");
    }

    #[test]
    fn si_format_below_one_uses_plain_format_above_the_scientific_floor() {
        let tl = si_tick_label();
        assert_eq!(format_y_label(0.5, None, Some(&tl), None, 0, 1).unwrap(), "0.5");
    }

    #[test]
    fn si_format_below_the_scientific_floor_takes_the_scientific_register() {
        let tl = si_tick_label();
        assert_eq!(format_y_label(1e-12, None, Some(&tl), None, 0, 1).unwrap(), "1e-12");
    }

    #[test]
    fn si_format_skips_the_prefix_and_decimal_pad_machinery() {
        // inject_axis_numeral_expr's own docstring: "Neither arm has a
        // prefix/decimal-pad device of its own" — a prefix/pad table set
        // alongside si_format is simply never consulted.
        let mut tl = si_tick_label();
        tl.prefix = "$".to_string();
        tl.anchor_at_start = Some(true);
        tl.decimal_pad_table = vec!["".into(), "X".into()];
        assert_eq!(format_y_label(200_000.0, None, Some(&tl), None, 0, 1).unwrap(), "200k");
    }

    fn currency_tick_label() -> TickLabelConfig {
        // playground/dundersign-commercial-finance's hero_bookings: resolve
        // bakes tick_label {format: ",.0~f", prefix: "$",
        // anchor_at_start: false} and inject_axis_numeral_expr compiles
        // `(datum.index === 1 ? format(datum.value, "$,.0~f") :
        // format(datum.value, ",.0~f"))`.
        TickLabelConfig {
            format: ",.0~f".to_string(),
            prefix: "$".to_string(),
            anchor_at_start: Some(false),
            decimal_pad_table: vec![],
            si_format: None,
            scientific_format: None,
            column_forming: None,
        }
    }

    #[test]
    fn tick_label_prefix_lands_on_the_last_tick_when_anchor_at_end() {
        // Oracle: hero_bookings' rendered ladder — the top rung alone reads
        // "$8,000" (the anchor-only prefix gate; anchor_at_start=false picks
        // the last drawn tick, datum.index === 1 in the compiled expr).
        let tl = currency_tick_label();
        assert_eq!(format_y_label(8000.0, None, Some(&tl), None, 4, 5).unwrap(), "$8,000");
        assert_eq!(format_y_label(6000.0, None, Some(&tl), None, 3, 5).unwrap(), "6,000");
        assert_eq!(format_y_label(0.0, None, Some(&tl), None, 0, 5).unwrap(), "0");
    }

    #[test]
    fn tick_label_zero_valued_anchor_takes_no_prefix() {
        // The ruler branch's own `carries_prefix` gate is `value != 0.0 &&
        // (prefix_repeats || is_anchor)` (#8803) -- production's tick_label
        // sibling gates the same way (`vl_field_maps.py`'s
        // `prefix_present`, ALWAYS "datum.value !== 0 && ..." whether
        // `anchor_at_start` is `Some` or `None`). A zero-valued anchor tick
        // must paint the bare digits, never the symbol.
        let tl = currency_tick_label();
        assert_eq!(format_y_label(0.0, None, Some(&tl), None, 4, 5).unwrap(), "0");
    }

    #[test]
    fn tick_label_negative_anchor_puts_the_sign_before_the_symbol() {
        // with_symbol embeds the "$" INSIDE the d3 spec, so d3's
        // sign-before-symbol ordering holds: format("$,.0~f")(-500) renders
        // "−$500", never "$−500".
        let mut tl = currency_tick_label();
        tl.anchor_at_start = Some(true);
        assert_eq!(
            format_y_label(-500.0, None, Some(&tl), None, 0, 5).unwrap(),
            "\u{2212}$500"
        );
    }

    #[test]
    fn tick_label_decimal_pad_appends_the_missing_length_entry() {
        // _apply_decimal_pad: missing = length(format(v, untilded spec)) −
        // length(painted text); the compiled ternary chain matches exact
        // indices 0..len−2 and every other value takes the LAST entry.
        let tl = TickLabelConfig {
            format: ",.2~f".to_string(),
            decimal_pad_table: vec!["".into(), "A".into(), "BB".into(), "CCC".into()],
            ..default_tick_label()
        };
        // "2.51" trims nothing → missing 0 → entry "".
        assert_eq!(format_y_label(2.51, None, Some(&tl), None, 0, 3).unwrap(), "2.51");
        // "2.5" vs full "2.50" → missing 1 → entry "A".
        assert_eq!(format_y_label(2.5, None, Some(&tl), None, 1, 3).unwrap(), "2.5A");
        // "2" vs full "2.00" → missing 3 → past the exact tests → last "CCC".
        assert_eq!(format_y_label(2.0, None, Some(&tl), None, 2, 3).unwrap(), "2CCC");
    }

    fn currency_ruler() -> ::layout::chrome::axis_ladder::RulerConfig {
        // playground/chart-lab-import-review's line_multi_2_review: the
        // compiled labelExpr is `(datum.index === 1 ?
        // format(v/1000, "$,.1~f") : format(v/1000, ",.1~f")) +
        // (v !== 0 && datum.index === 1 ? " K" : "<pad>")`.
        ::layout::chrome::axis_ladder::RulerConfig {
            exponent: 3,
            mode: "anchor".to_string(),
            digit_spec: ",.1~f".to_string(),
            anchor_at_start: false,
            reservation: "\u{2004}\u{2004}\u{2008}\u{200b}".to_string(),
            prefix: "$".to_string(),
            prefix_repeats: false,
            register: "analytic".to_string(),
        }
    }

    #[test]
    fn anchor_tick_carries_the_currency_prefix() {
        // Oracle: line_multi_2_review's scenegraph — top tick "$180K",
        // the rest "100<pad>"…"160<pad>" with no prefix.
        let r = currency_ruler();
        assert_eq!(format_y_label(180000.0, Some(&r), None, None, 4, 5).unwrap(), "$180K");
        assert_eq!(
            format_y_label(100000.0, Some(&r), None, None, 0, 5).unwrap(),
            "100\u{2004}\u{2004}\u{2008}\u{200b}"
        );
    }

    fn affixed_slot(prefix: &str, suffix: &str) -> ResolvedFormat {
        ResolvedFormat { spec: ",.0f".to_string(), prefix: prefix.to_string(), suffix: suffix.to_string(), ..ResolvedFormat::default() }
    }

    /// `inject_axis_numeral_expr`'s ruler arm: an authored prefix leads the
    /// anchor's digits and an authored suffix trails the magnitude word, on the
    /// anchor tick alone.
    #[test]
    fn a_ruler_wears_an_authored_affix_on_its_anchor_tick() {
        let r = currency_ruler();
        let slot = affixed_slot("", " CHF");
        assert_eq!(format_y_label(180000.0, Some(&r), None, Some(&slot), 4, 5).unwrap(), "$180K CHF");
        assert_eq!(
            format_y_label(100000.0, Some(&r), None, Some(&slot), 0, 5).unwrap(),
            "100\u{2004}\u{2004}\u{2008}\u{200b}"
        );
        let slot = affixed_slot("EUR ", "");
        assert_eq!(format_y_label(180000.0, Some(&r), None, Some(&slot), 4, 5).unwrap(), "EUR $180K");
    }

    /// A ladder-less SI `tick_label` wraps each magnitude band's digits in the
    /// authored affix on every tick but zero, which stays the bare digits.
    #[test]
    fn a_ladderless_si_tick_label_wears_the_authored_affix() {
        let tl = TickLabelConfig {
            format: "$.3~r".to_string(),
            prefix: String::new(),
            anchor_at_start: None,
            decimal_pad_table: Vec::new(),
            si_format: Some("$.3~s".to_string()),
            scientific_format: Some("$.3~e".to_string()),
            column_forming: None,
        };
        let slot = affixed_slot("", " x");
        let label = |v: f64| format_y_label(v, None, Some(&tl), Some(&slot), 1, 4).unwrap();
        assert_eq!(label(1500.0), "$1.5k x");
        assert_eq!(label(0.5), "$0.5 x");
        assert_eq!(label(0.0), "$0");
    }

    /// The decimal pad follows the fractional digits of the text actually
    /// painted (`_decimal_pad_missing_len_expr`), authored suffix included.
    #[test]
    fn a_decimal_pad_reads_the_affixed_text() {
        let tl = TickLabelConfig {
            format: ",.1~f".to_string(),
            prefix: String::new(),
            anchor_at_start: None,
            decimal_pad_table: ["P0", "P1", "P2", "P3"].map(String::from).to_vec(),
            si_format: None,
            scientific_format: None,
            column_forming: None,
        };
        let slot = affixed_slot("", " x");
        assert_eq!(format_y_label(2.5, None, Some(&tl), Some(&slot), 1, 4).unwrap(), "2.5 xP1");
        assert_eq!(format_y_label(2.0, None, Some(&tl), Some(&slot), 1, 4).unwrap(), "2 xP3");
    }

    /// An axis keeps d3's log `tickFormat` blanking unless production composes
    /// a `labelExpr` over `datum.value`.
    #[test]
    fn only_a_numeral_labelexpr_defeats_the_log_blanking() {
        let axis = |format: serde_json::Value| -> AxisStyle {
            serde_json::from_value(serde_json::json!({
                "grid": {"visible": true, "threshold": null, "width": 1.5, "color": "#D0D3D9", "opacity": 1.0},
                "ticks": {"color": "#D0D3D9", "visible": false, "count": 6.0, "length": 6.0, "offset": 1.0},
                "labels": {
                    "font": {"family": "Inter", "color": "#626366", "size": 11.0, "weight": "400"},
                    "padding": 6.0, "min_gap": null, "format": format, "visible": true
                },
                "title": {"font": {"family": "Inter", "size": 11.0, "weight": "600", "color": "#8A8C8F"}, "padding": 10.0, "visible": false},
                "position": null, "mirror": null, "band_position": 0.5, "scale": {},
                "tick_values": [], "domain_max": null, "domain_min": null,
                "ruler": null, "tick_label": null,
                "time_unit": null, "fiscal_year_start_month": 1, "fill": null, "line": null,
                "is_quantitative": true, "zero_anchored": false
            }))
            .unwrap()
        };
        assert!(!axis(serde_json::json!({"spec": ".3~s"})).composes_numeral_expr());
        assert!(!axis(serde_json::json!({"spec": ",.0f"})).composes_numeral_expr());
        assert!(axis(serde_json::json!({"spec": ",.0f", "suffix": " pts"})).composes_numeral_expr());
        assert!(axis(serde_json::json!({"spec": "$,.0f"})).composes_numeral_expr());
        assert!(axis(serde_json::json!({"spec": ",.2s", "notation": "narrative"})).composes_numeral_expr());
        assert!(axis(serde_json::json!({"spec": "bytes"})).composes_numeral_expr());
    }

    #[test]
    fn negative_anchor_puts_the_sign_before_the_currency_symbol() {
        // d3's "$" spec flag places the symbol INSIDE the sign —
        // format("$,.1~f")(-1.5) is "−$1.5" — so an all-negative currency
        // ladder's anchor must not render "$−1.5".
        let mut r = currency_ruler();
        r.anchor_at_start = true;
        assert_eq!(
            format_y_label(-1500.0, Some(&r), None, None, 0, 5).unwrap(),
            "\u{2212}$1.5K"
        );
    }

    #[test]
    fn zero_valued_anchor_takes_reservation_not_unit_suffix() {
        // Both the labelExpr's suffix ternary AND its prefix ternary gate
        // on `datum.value !== 0` (`vl_field_maps.py`'s `suffix_present` and
        // `prefix_present`, the latter regardless of `prefix_repeats`,
        // #8803) — a zero anchor takes neither the "$" prefix nor the
        // analytic-word suffix, only the pad reservation.
        let r = currency_ruler();
        assert_eq!(
            format_y_label(0.0, Some(&r), None, None, 4, 5).unwrap(),
            "0\u{2004}\u{2004}\u{2008}\u{200b}"
        );
    }

    fn repeat_currency_ruler() -> ::layout::chrome::axis_ladder::RulerConfig {
        // playground/chart-lab-import-review's bar_review (B7): the resolved
        // payload's axis_y.ruler carries `mode: "repeat"`, `reserve: false`
        // (so `reservation` bakes to ""), a `$` prefix, and `prefix_repeats:
        // true` (#8803 -- "Plain-digit currency axis prefix ignores
        // column_forming on horizontal bar measure axis"): production's own
        // `prefix_present` (`vl_field_maps.py:722-726`) is `datum.value !==
        // 0` when `prefix_repeats`, independent of `mode`/`suffix_present` --
        // every non-zero tick carries "$", not just the anchor. Bar
        // semantics pin `ruler` to `axis_y` even when the measure axis
        // renders on a horizontal bar's visual x — this ladder is the one
        // `format_tick_labels` reads for both orientations.
        ::layout::chrome::axis_ladder::RulerConfig {
            exponent: 3,
            mode: "repeat".to_string(),
            digit_spec: ",.1~f".to_string(),
            anchor_at_start: false,
            reservation: String::new(),
            prefix: "$".to_string(),
            prefix_repeats: true,
            register: "narrative".to_string(),
        }
    }

    #[test]
    fn repeat_mode_prefix_repeats_on_every_non_zero_tick_when_prefix_repeats() {
        // Oracle: bar_review's reference x labels — `0, $50k, $100k, $150k,
        // $200k`.
        let r = repeat_currency_ruler();
        assert_eq!(format_y_label(0.0, Some(&r), None, None, 0, 5).unwrap(), "0");
        assert_eq!(format_y_label(50000.0, Some(&r), None, None, 1, 5).unwrap(), "$50k");
        assert_eq!(format_y_label(100000.0, Some(&r), None, None, 2, 5).unwrap(), "$100k");
        assert_eq!(format_y_label(150000.0, Some(&r), None, None, 3, 5).unwrap(), "$150k");
        assert_eq!(format_y_label(200000.0, Some(&r), None, None, 4, 5).unwrap(), "$200k");
    }

    /// An authored `notation: analytic` on a REPEAT ladder (`scale.py:149-151`
    /// bakes `register` from the notation first) spells the word on every
    /// non-zero tick in the analytic register, glued to the digits for en-US
    /// (`display-text/locale/magnitude_words.json`).
    #[test]
    fn repeat_mode_speaks_the_baked_register() {
        let mut r = repeat_currency_ruler();
        r.register = "analytic".to_string();
        assert_eq!(format_y_label(0.0, Some(&r), None, None, 0, 5).unwrap(), "0");
        assert_eq!(format_y_label(50000.0, Some(&r), None, None, 1, 5).unwrap(), "$50K");
        assert_eq!(format_y_label(200000.0, Some(&r), None, None, 4, 5).unwrap(), "$200K");
    }

    #[test]
    fn an_unknown_register_refuses_by_name() {
        let mut r = currency_ruler();
        r.register = "spoken".to_string();
        let err = format_y_label(180000.0, Some(&r), None, None, 4, 5).unwrap_err();
        assert!(err.contains("register"), "{err}");
    }

    /// `prefix_repeats: false` (a column-forming ladder, per `scale.py`'s
    /// `prefix_repeats=not column_forming`) keeps the OLD anchor-only law:
    /// only the anchor tick — Vega's own normalized `datum.index` of `0`
    /// (`anchor_at_start`) or `1` (the LAST drawn tick, a 0-to-1 axis
    /// position, never a literal array index — `vl_field_maps.py`'s own
    /// comment on `anchor_index`) — carries "$".
    #[test]
    fn repeat_mode_prefix_stays_anchor_only_when_not_prefix_repeats() {
        let mut r = repeat_currency_ruler();
        r.prefix_repeats = false;
        assert_eq!(format_y_label(0.0, Some(&r), None, None, 0, 5).unwrap(), "0");
        assert_eq!(format_y_label(50000.0, Some(&r), None, None, 1, 5).unwrap(), "50k");
        assert_eq!(format_y_label(100000.0, Some(&r), None, None, 2, 5).unwrap(), "100k");
        assert_eq!(format_y_label(150000.0, Some(&r), None, None, 3, 5).unwrap(), "150k");
        assert_eq!(format_y_label(200000.0, Some(&r), None, None, 4, 5).unwrap(), "$200k");
    }
}

impl StyleChannel {
    /// A series color over numeric data that no category scale binds: a continuous scale.
    pub fn is_continuous(&self) -> bool {
        self.quantitative_data == Some(true) && !self.categorical
    }
}

/// `resolved_channels.<name>`: the resolver's style channel. `mode` is the
/// only field every family's rejection guard reads (`"conditional"` is
/// retired from every family's own paint path — the table reads a column's
/// `conditional` rules and kpi reads `conditional_formatting` directly
/// instead, never through this struct);
/// `data_field` backs the series/gradient paint paths.
#[derive(Deserialize)]
pub struct StyleChannel {
    pub mode: String,
    pub data_field: Option<String>,
    /// `_flag_quantitative_color`: a series-mode color over numeric data paints
    /// a gradient, over anything else a nominal palette. Absent on a payload
    /// that predates the flag, which then says neither.
    #[serde(default)]
    pub quantitative_data: Option<bool>,
    /// A board category-color scale binds the field: its values are categories
    /// whatever their type, so no continuous scale reads them.
    #[serde(default)]
    pub categorical: bool,
    /// A gradient-mode channel's scale (`ResolvedScaleTarget`).
    #[serde(default)]
    pub scale: Option<ScaleTarget>,
}

/// A gradient's authored `domain`: either end absent fits the data on that side.
#[derive(Deserialize, Clone, Copy, Default)]
pub struct DomainBounds {
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

/// `ResolvedScaleTarget` (`resolve_hinge`/`compute_scale_domain`/
/// `interpolate_scale_color` all take this as `target`): the palette (a Vega
/// scheme name, or color stops: a named palette's already baked into
/// `resolved_stops`, or an inline list in `palette`), its authored bounds and
/// diverging pivot. `nice` unset follows the legend ([`ScaleTarget::nice_on`]).
#[derive(Deserialize, Clone)]
pub struct ScaleTarget {
    pub palette: Value,
    #[serde(default)]
    pub resolved_stops: Option<Vec<String>>,
    #[serde(default)]
    pub domain: Option<DomainBounds>,
    #[serde(default)]
    pub nice: Option<bool>,
    #[serde(default)]
    pub null_color: Option<String>,
    /// A number, or `"auto"`.
    #[serde(default)]
    pub hinge: Option<Value>,
    pub arm_mode: String,
}

/// Board-wide value→palette-slot binding for one categorical field, deserialized straight off the
/// resolved chart's `category_colors` list. Bind owns it and the laws that read it.
pub use ::bind::category_colors::{category_scale_for, color_at as category_color, CategoryColorScale};

/// [`category_color`] as a [`::layout::pattern::Paint`]: the tile of the value's palette slot when
/// `plan` patterns it. A pinned value of an unpatterned chart needs no slot.
pub fn category_paint(
    scale: &CategoryColorScale,
    value: &str,
    palette: &[String],
    plan: &::layout::pattern::PatternPlan,
) -> Result<::layout::pattern::Paint, String> {
    let hue = category_color(scale, value, palette)?;
    if !plan.is_active() {
        return Ok(::layout::pattern::Paint::Color(hue));
    }
    let rung = scale.slots.get_index_of(value).ok_or_else(|| format!("`{value}` has no place in the board's `{}` category-color scale.", scale.field))?;
    plan.category(::bind::category_colors::slot_for(scale, value, palette.len())?, rung, scale.slots.len(), &hue)
}

/// The INK `value`'s fill pairs with: the palette slot's companion, except a
/// value pinned to a color outside the palette, which takes that pinned
/// color's own ink from `pin_companions` (`(pinned color, ink)` pairs,
/// `series_label.pin_companions`). A pin the pairs do not cover refuses.
pub fn category_ink(
    scale: &CategoryColorScale,
    value: &str,
    companions: &[String],
    pin_companions: &[(String, String)],
) -> Result<String, String> {
    if let Some(pinned) = scale.overrides.get(value) {
        return pin_companions
            .iter()
            .find_map(|(color, ink)| (color == pinned).then(|| ink.clone()))
            .ok_or_else(|| {
                format!("`{value}` is pinned to {pinned}, which has no entry in pin_companions.")
            });
    }
    let slot = ::bind::category_colors::slot_for(scale, value, companions.len())?;
    Ok(companions[slot].clone())
}

/// One value's fill, mirroring `spatial_color_scale`'s two branches: the
/// board scale's slot when `value`'s field is bound, else this chart's own
/// positional assignment over `palette_domain` (its chart-local order —
/// alphabetical, dash-cycle, whatever the family already builds). Every
/// family's series-fill lookup routes through this one function so the
/// precedence lives in exactly one place. `plan` swaps in the value's pattern tile; a family with
/// no pattern channel passes the default plan and takes [`Paint::color`](::layout::pattern::Paint::color). A `value` absent from
/// `palette_domain` refuses — the same guarantee bar.rs's pre-#7167 "series
/// {s} not in palette domain" error made, since every wired caller's domain
/// is built from the same rows the value comes from. `palette` is a
/// [`Payload::series_palette`], which is never empty.
pub fn series_color(
    value: &str,
    palette_domain: &[String],
    palette: &[String],
    scale: Option<&CategoryColorScale>,
    plan: &::layout::pattern::PatternPlan,
) -> Result<::layout::pattern::Paint, String> {
    if let Some(scale) = scale {
        return category_paint(scale, value, palette, plan);
    }
    let idx = palette_domain
        .iter()
        .position(|s| s == value)
        .ok_or_else(|| format!("internal error — {value:?} not in this chart's own color domain"))?;
    let hue = ::bind::category_colors::position_fill(palette, idx)?;
    if !plan.is_active() {
        return Ok(::layout::pattern::Paint::Color(hue.to_string()));
    }
    plan.category(idx, idx, palette_domain.len(), hue)
}

/// The companion ink `value`'s fill pairs with, mirroring
/// `companion_color_for_fill`/`ink_at`'s pair: the board scale's slot when
/// bound (or the pinned color's own ink, see [`category_ink`]), else
/// this chart's own positional companion at the same index `series_color`
/// used for the fill — and, past the companion list's end, the FILL itself,
/// exactly as `companion_color_for_fill` returns `fill` when `index >=
/// len(companions)`.
pub fn series_ink(
    value: &str,
    palette_domain: &[String],
    palette: &[String],
    companions: &[String],
    pin_companions: &[(String, String)],
    scale: Option<&CategoryColorScale>,
    ladder_ink: Option<&str>,
) -> Result<String, String> {
    if let Some(ink) = ladder_ink {
        return Ok(ink.to_string());
    }
    if let Some(scale) = scale {
        return category_ink(scale, value, companions, pin_companions);
    }
    let idx = palette_domain
        .iter()
        .position(|s| s == value)
        .ok_or_else(|| format!("internal error — {value:?} not in this chart's own color domain"))?;
    // The companion ink pairs with the palette slot the series' fill cycles onto.
    let slot = idx.checked_rem(palette.len()).unwrap_or(idx);
    match companions.get(slot) {
        Some(ink) => Ok(ink.clone()),
        None => ::bind::category_colors::position_fill(palette, idx).map(str::to_string),
    }
}

pub use ::bind::layers::companion_for_fill;

/// A non-stacked per_series cell's ink: the companion at the series' rank in
/// the sorted series list, wrapping past the list's end
/// (`support_table_attachment.py`'s `alpha_index`). No board scale is read.
pub fn alphabetical_companion_ink(
    value: &str,
    series_order: &[String],
    companions: &[String],
) -> Result<String, String> {
    if companions.is_empty() {
        return Err("internal error - empty dark companion palette".to_string());
    }
    let rank = series_order
        .iter()
        .filter(|s| s.as_str() < value)
        .count();
    Ok(companions[rank % companions.len()].clone())
}

#[cfg(test)]
mod category_color_tests {
    use super::*;
    use serde_json::json;

    fn scale(v: serde_json::Value) -> CategoryColorScale {
        serde_json::from_value(v).unwrap()
    }

    fn pal(hexes: &[&str]) -> Vec<String> {
        hexes.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn alphabetical_companion_ink_ranks_sorted_and_wraps() {
        let order: Vec<String> = ["b", "c", "a"].iter().map(|s| s.to_string()).collect();
        let comp = pal(&["#1", "#2"]);
        assert_eq!(alphabetical_companion_ink("a", &order, &comp).unwrap(), "#1");
        assert_eq!(alphabetical_companion_ink("b", &order, &comp).unwrap(), "#2");
        assert_eq!(alphabetical_companion_ink("c", &order, &comp).unwrap(), "#1");
    }

    /// A value's board slot wins over its chart-local (e.g. alphabetical)
    /// position — the whole point of the board-wide plan: "East" is second
    /// alphabetically but owns slot 3 on the board.
    #[test]
    fn board_slot_wins_over_chart_local_order() {
        let s = scale(json!({
            "field": "region",
            "slots": {"North": 0, "South": 1, "East": 3, "West": 2},
            "overrides": {}
        }));
        let palette = pal(&["#a", "#b", "#c", "#d"]);
        let domain = vec!["East".to_string(), "North".to_string()]; // chart-local order
        assert_eq!(
            series_color("East", &domain, &palette, Some(&s), &Default::default()).unwrap().color(),
            "#d"
        );
        assert_eq!(
            series_color("North", &domain, &palette, Some(&s), &Default::default()).unwrap().color(),
            "#a"
        );
    }

    /// A chart with no pattern paints exactly `series_color`; a patterned one takes the tile of the
    /// slot the board's scale seats the value in.
    #[test]
    fn series_color_is_the_plain_color_without_a_pattern_and_the_slot_tile_with_one() {
        use ::layout::pattern::{Paint, PatternPlan};
        let s = scale(json!({"field": "region", "slots": {"North": 0, "East": 1}, "overrides": {}}));
        let palette = pal(&["#aa0000", "#00aa00"]);
        let domain = vec!["East".to_string(), "North".to_string()];
        let plain = PatternPlan::default();
        assert_eq!(series_color("East", &domain, &palette, Some(&s), &plain).unwrap(), Paint::Color("#00aa00".into()));
        let resolved = json!({"id": "c", "pattern": {"field": "region", "scale": "category", "motifs": ["hatch-45", "crosshatch"], "ground": "background", "inverse": false}, "canvas": "#ffffff"});
        let plan = crate::pattern::plan(&resolved).unwrap();
        let east = series_color("East", &domain, &palette, Some(&s), &plan).unwrap();
        assert!(east.for_mark(100.0, "none", 0.0).fill.contains("crosshatch-00aa00-ffffff"), "East is slot 1");
        let north = series_color("North", &domain, &palette, None, &plan).unwrap();
        assert!(north.for_mark(100.0, "none", 0.0).fill.contains("crosshatch-00aa00-ffffff"), "no scale: North is domain position 1");
    }

    /// A ladder is indexed by a value's place among the board scale's values, not by its palette
    /// slot: a pin gives slot 5 to the first of three values, which is still the first rung.
    #[test]
    fn a_ladder_follows_the_scale_s_value_order_not_the_palette_slot() {
        let s = scale(json!({"field": "region", "slots": {"C": 5, "A": 0, "B": 1}, "overrides": {}}));
        let palette = pal(&["#222222"; 10]);
        let domain = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let resolved = json!({"id": "c", "pattern": {"field": "region", "scale": "category", "ladder": "one-ink", "color": "#222222", "ground": "background", "inverse": false}, "canvas": "#ffffff"});
        let plan = crate::pattern::plan(&resolved).unwrap();
        let fill = |value: &str| series_color(value, &domain, &palette, Some(&s), &plan).unwrap().for_mark(100.0, "none", 0.0).fill;
        assert_eq!(fill("C"), "#222222", "the first value is solid");
        assert!(fill("A").starts_with("url(#"), "the second is the loose dots");
        assert_eq!(fill("B"), "#ffffff", "the third is open");
    }

    /// An authored override wins outright, even over a value that also owns
    /// a slot for its companion ink — mirrors `color_at`.
    #[test]
    fn override_wins_over_slot() {
        let s = scale(json!({
            "field": "region",
            "slots": {"North": 0},
            "overrides": {"North": "#custom"}
        }));
        let palette = pal(&["#a", "#b"]);
        assert_eq!(category_color(&s, "North", &palette).unwrap(), "#custom");
    }

    /// A pinned value takes its pinned color's own ink, never the slot's
    /// companion; an unpinned value indexes its slot; a pin with no baked ink
    /// refuses.
    #[test]
    fn a_pinned_value_takes_its_pinned_colors_ink() {
        let s = scale(json!({
            "field": "region",
            "slots": {"North": 1, "South": 0},
            "overrides": {"North": "#custom"}
        }));
        let companions = pal(&["#dark0", "#dark1"]);
        let pins = vec![("#custom".to_string(), "#darkcustom".to_string())];
        assert_eq!(category_ink(&s, "North", &companions, &pins).unwrap(), "#darkcustom");
        assert_eq!(category_ink(&s, "South", &companions, &pins).unwrap(), "#dark0");
        let err = category_ink(&s, "North", &companions, &[]).unwrap_err();
        assert!(err.contains("North") && err.contains("#custom"), "{err}");
    }

    /// No board scale for the field: falls back to this chart's own
    /// positional assignment over `palette_domain` — mirrors
    /// `spatial_color_scale`'s `scale is None` branch.
    #[test]
    fn no_scale_falls_back_to_chart_local_position() {
        let palette = pal(&["#a", "#b", "#c"]);
        let domain = vec!["East".to_string(), "North".to_string()];
        assert_eq!(series_color("East", &domain, &palette, None, &Default::default()).unwrap().color(), "#a");
        assert_eq!(series_color("North", &domain, &palette, None, &Default::default()).unwrap().color(), "#b");
    }

    /// A value missing from the chart's own local domain (unbound case) is
    /// a real bug upstream — `series_color`/`series_ink` refuse rather than
    /// silently defaulting to index 0, the guarantee bar.rs's pre-#7167
    /// "series {s} not in palette domain" error made before this resolver
    /// existed.
    #[test]
    fn a_value_outside_the_local_domain_refuses_even_without_a_scale() {
        let palette = pal(&["#a", "#b"]);
        let domain = vec!["East".to_string()];
        let err = series_color("Ghost", &domain, &palette, None, &Default::default()).unwrap_err();
        assert!(err.contains("Ghost"), "{err}");
        let err = series_ink("Ghost", &domain, &palette, &palette, &[], None, None).unwrap_err();
        assert!(err.contains("Ghost"), "{err}");
    }

    /// A value the board plan never saw is a real bug upstream — refuses,
    /// never guesses a slot.
    #[test]
    fn a_value_outside_the_plan_refuses() {
        let s = scale(json!({"field": "region", "slots": {"North": 0}, "overrides": {}}));
        let err = category_color(&s, "Ghost", &pal(&["#a"])).unwrap_err();
        assert!(err.contains("Ghost") && err.contains("no palette slot"), "{err}");
    }

    /// This chart's palette is shorter than the board plan needs — refuses
    /// rather than wrapping the slot onto a different swatch (the exact
    /// failure `_slot_for` guards).
    #[test]
    fn a_palette_too_short_for_the_planned_slot_refuses() {
        let s = scale(json!({"field": "region", "slots": {"North": 2}, "overrides": {}}));
        let err = category_color(&s, "North", &pal(&["#a", "#b"])).unwrap_err();
        assert!(err.contains("slot 2") && err.contains("only 2"), "{err}");
    }

    /// A one-color palette cycles every series onto its slot 0, so each series' ink is that slot's companion.
    #[test]
    fn a_short_palette_cycles_the_companion_ink_with_the_fill() {
        let domain: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let palette = vec!["#1f77b4".to_string()];
        let companions = vec!["#00588c".to_string()];
        for series in &domain {
            assert_eq!(series_ink(series, &domain, &palette, &companions, &[], None, None).unwrap(), "#00588c");
        }
    }

    /// The ink refuses an unseated value and a palette too short for its slot, as the fill does.
    #[test]
    fn the_ink_refuses_an_unseated_value_and_a_short_companion_palette() {
        let s = scale(json!({"field": "cat", "slots": {"A": 0, "D": 3}, "overrides": {}}));
        let err = category_ink(&s, "Z", &pal(&["#1"]), &[]).unwrap_err();
        assert!(err.contains("Z") && err.contains("no palette slot"), "{err}");
        let err = category_ink(&s, "D", &pal(&["#1", "#2", "#3"]), &[]).unwrap_err();
        assert!(err.contains("slot 3") && err.contains("only 3"), "{err}");
    }

    /// The companion ink follows the board slot, not the chart-local order.
    #[test]
    fn series_ink_follows_the_board_slot_not_the_local_order() {
        let s = scale(json!({"field": "region", "slots": {"East": 3}, "overrides": {}}));
        let companions = pal(&["#d0", "#d1", "#d2", "#d3"]);
        let domain = vec!["East".to_string()]; // local index 0, board slot 3
        assert_eq!(
            series_ink("East", &domain, &companions, &companions, &[], Some(&s), None).unwrap(),
            "#d3"
        );
    }

    /// Unbound, past the companion list's end, the ink is the fill itself —
    /// `companion_color_for_fill` returns `fill` when `index >= len(companions)`.
    #[test]
    fn series_ink_past_the_companion_list_is_the_fill_itself() {
        let domain = pal(&["a", "b", "c"]);
        let palette = pal(&["#111", "#222", "#333"]);
        let companions = pal(&["#aaa"]);
        assert_eq!(series_ink("a", &domain, &palette, &companions, &[], None, None).unwrap(), "#aaa");
        assert_eq!(series_ink("c", &domain, &palette, &companions, &[], None, None).unwrap(), "#333");
    }
}

#[cfg(test)]
mod format_slot_tests {
    use super::*;
    use serde_json::json;

    fn slot(v: Value) -> ResolvedFormat {
        serde_json::from_value(v).unwrap()
    }

    fn slot_err(v: Value) -> String {
        serde_json::from_value::<ResolvedFormat>(v).unwrap_err().to_string()
    }

    #[test]
    fn a_bare_string_and_a_raw_carrying_object_read_as_the_same_spec() {
        assert_eq!(slot(json!(",.2~f")), ResolvedFormat::from(",.2~f"));
        let named = slot(json!({"spec": ".3~s", "raw": "number"}));
        assert_eq!((named.spec.as_str(), named.raw.as_deref()), (".3~s", Some("number")));
        assert!(!named.has_affix());
    }

    /// A ladder-less axis's SI arm takes the format's notation
    /// (`numeral_vega_expr(datum.value, tick_label.si_format, fmt.notation)`):
    /// the SI letter is respelled, a sub-unit tick and the no-slot case are not.
    #[test]
    fn the_si_arm_of_a_baked_tick_label_takes_the_slots_notation() {
        let tick_label: TickLabelConfig = serde_json::from_value(json!({
            "format": "$.2~r", "si_format": "$.2~s", "scientific_format": "$.2~e",
        }))
        .unwrap();
        let notated = slot(json!({"spec": "$.3~s", "notation": "analytic", "raw": "currency_compact"}));
        let paint = |value: f64, format: Option<&ResolvedFormat>| {
            format_y_label(value, None, Some(&tick_label), format, 0, 1).unwrap()
        };
        assert_eq!(paint(2000.0, None), "$2k");
        assert_eq!(paint(2000.0, Some(&notated)), "$2K");
        assert_eq!(paint(0.5, Some(&notated)), paint(0.5, None), "below 1 the notation never applies");
    }

    #[test]
    fn an_object_carries_every_resolved_format_field() {
        let full = slot(json!({
            "spec": ".3~s", "prefix": "CHF ", "suffix": " net", "notation": "analytic",
            "sign_placement": "before_prefix", "repeat": "every", "raw": "number",
        }));
        assert_eq!(
            full,
            ResolvedFormat {
                spec: ".3~s".into(),
                prefix: "CHF ".into(),
                suffix: " net".into(),
                notation: Some(Notation::Analytic),
                sign_placement: Some(SignPlacement::BeforePrefix),
                repeat: Some(Repeat::Every),
                raw: Some("number".into()),
                ..ResolvedFormat::default()
            }
        );
        // `FormatConfig` dumps unset fields as null.
        let nulls = slot(json!({
            "spec": "integer", "prefix": "CHF ", "suffix": null, "notation": null,
            "sign_placement": null, "repeat": null,
        }));
        assert_eq!((nulls.suffix.as_str(), nulls.notation, nulls.repeat), ("", None, None));
    }

    #[test]
    fn a_slot_is_house_only_when_its_raw_names_a_predefined_format() {
        let named = slot(json!({"spec": "$,.0f", "raw": "currency_whole"}));
        assert_eq!(named.spec, "$,.0f");
        assert!(named.is_house());
        assert!(!slot(json!({"spec": "$,.2f", "raw": "my_money"})).is_house());
        assert!(!slot(json!("$,.0f")).is_house());
    }

    /// `ResolvedFormat.spec` defaults to `""` and `_from_wire` reads a null as
    /// `""`: a KPI headline under the compact threshold arrives as
    /// `{prefix, notation}` with no spec (`finalize_kpi_value_format`). The
    /// parse accepts it; a painter that needs digits refuses it by name.
    #[test]
    fn a_spec_less_slot_parses_and_refuses_to_paint_its_affix() {
        for wire in [
            json!({"prefix": "US$", "notation": "narrative"}),
            json!({"spec": null, "prefix": "US$"}),
        ] {
            let parsed = slot(wire);
            assert_eq!((parsed.spec.as_str(), parsed.prefix.as_str()), ("", "US$"));
            assert!(parsed.paint(&active_number_locale(), 5.0).unwrap_err().contains("needs a d3 spec"));
        }
    }

    #[test]
    fn a_malformed_slot_refuses_by_name() {
        assert!(slot_err(json!(7)).starts_with("format must be a string or object"));
        assert!(slot_err(json!({"spec": ",.0f", "bogus": 1})).contains("unknown format key \"bogus\""));
        assert!(slot_err(json!({"spec": ",.0f", "prefix": 3})).contains("\"prefix\" must be a string"));
        assert!(slot_err(json!({"spec": ",.0f", "repeat": "twice"})).contains("neither anchor nor every"));
        assert!(slot_err(json!({"spec": ",.0f", "notation": "loud"})).contains("neither analytic nor narrative"));
        assert!(slot_err(json!({"spec": ",.0f", "sign_placement": "beside"})).contains("beside"));
    }

    /// Oracle: `quantitative_tick_labels((-1000, 0, 1000), fmt, None, None)`
    /// (`_measured_label_padding.py:109`) over the same `ResolvedFormat`s:
    /// the zero tick bare, a sign placed per the placement.
    #[test]
    fn a_plain_axis_tick_leaves_zero_bare_and_places_the_sign() {
        for (fmt, expected) in [
            (json!({"spec": ",.0f", "prefix": "US$"}), ["\u{2212}US$1,000", "0", "US$1,000"]),
            (json!({"spec": ",.0f", "prefix": "CHF "}), ["CHF \u{2212}1,000", "0", "CHF 1,000"]),
            (json!({"spec": ",.0f", "prefix": "US$", "sign_placement": "after_prefix"}), ["US$\u{2212}1,000", "0", "US$1,000"]),
            (json!({"spec": ",.0f", "prefix": "CHF ", "sign_placement": "before_prefix"}), ["\u{2212}CHF 1,000", "0", "CHF 1,000"]),
            (json!({"spec": ",.0f", "suffix": " CHF"}), ["\u{2212}1,000 CHF", "0", "1,000 CHF"]),
        ] {
            let slot = slot(fmt.clone());
            let ticks: Vec<String> = [-1000.0, 0.0, 1000.0].iter().map(|&v| slot.paint_tick(&active_number_locale(), v).unwrap()).collect();
            assert_eq!(ticks, expected, "{fmt}");
        }
    }

    #[test]
    fn a_plain_axis_si_tick_spells_billions_b_never_g() {
        let slot = slot(json!({"spec": ".3~s"}));
        let ticks: Vec<String> = [0.0, 1.0e6, 1.0e9, 1.0e10].iter().map(|&v| slot.paint_tick(&active_number_locale(), v).unwrap()).collect();
        assert_eq!(ticks, ["0", "1M", "1B", "10B"]);
    }

    #[test]
    fn a_plain_axis_si_tick_speaks_the_active_locales_billion_word() {
        let es = ::bind::formats::locale::en_us_with_words(["K", "M", "\u{a0}mil M", "\u{a0}B"], ["k", "m", "bn", "trn"]);
        let ticks = ::bind::formats::locale::with_number_locale(&es, || {
            let slot = slot(json!({"spec": ".3~s"}));
            [1.0e3, 1.0e9, 1.0e12].map(|v| slot.paint_tick(&active_number_locale(), v).unwrap())
        });
        assert_eq!(ticks, ["1k", "1\u{a0}mil M", "1T"]);
    }

    /// Oracle: `quantitative_tick_labels` over `ResolvedFormat(spec="$,.0f")`:
    /// the currency symbol in the spec leaves the zero tick like an affix does.
    #[test]
    fn a_plain_axis_zero_tick_drops_the_spec_currency_symbol() {
        let slot = slot(json!({"spec": "$,.0f"}));
        let ticks: Vec<String> = [-1000.0, 0.0, 1000.0].iter().map(|&v| slot.paint_tick(&active_number_locale(), v).unwrap()).collect();
        assert_eq!(ticks, ["\u{2212}$1,000", "0", "$1,000"]);
    }

    /// Oracle: `sign_affixed_expr` (`vl_field_maps.py:208`) over the same
    /// `ResolvedFormat`s: the sign against the prefix, the suffix kept.
    #[test]
    fn a_signed_magnitude_places_its_sign_against_the_prefix() {
        let glued = slot(json!({"spec": ",.0f", "prefix": "US$", "suffix": "/mo"}));
        assert_eq!(glued.paint_signed(&active_number_locale(), '+', 500.0).unwrap(), "+US$500/mo");
        let after = slot(json!({"spec": ",.0f", "prefix": "US$", "sign_placement": "after_prefix"}));
        assert_eq!(after.paint_signed(&active_number_locale(), '\u{2212}', 500.0).unwrap(), "US$\u{2212}500");
        let bare = slot(json!({"spec": ",.0f", "suffix": " CHF"}));
        assert_eq!(bare.paint_signed(&active_number_locale(), '+', 500.0).unwrap(), "+500 CHF");
    }

    /// Oracle: `format_d3(value, spec, prefix, suffix, notation, placement)`
    /// (`text/format_d3.py`) over `ResolvedFormat`, run on the same literals;
    /// `ResolvedFormat.placement` supplies the default.
    #[test]
    fn a_prefix_leads_a_sign_by_default_only_when_glued() {
        let glued = slot(json!({"spec": ",.0f", "prefix": "US$", "raw": "integer"}));
        assert_eq!(glued.paint(&active_number_locale(), 1200.0).unwrap(), "US$1,200");
        assert_eq!(glued.paint(&active_number_locale(), -500.0).unwrap(), "\u{2212}US$500");
        assert_eq!(glued.paint(&active_number_locale(), 0.0).unwrap(), "US$0");
        let spaced = slot(json!({"spec": ",.0f", "prefix": "CHF ", "raw": "integer"}));
        assert_eq!(spaced.paint(&active_number_locale(), 1200.0).unwrap(), "CHF 1,200");
        assert_eq!(spaced.paint(&active_number_locale(), -500.0).unwrap(), "CHF \u{2212}500");
    }

    #[test]
    fn an_authored_sign_placement_wins_over_the_prefix_default() {
        let after = slot(json!({"spec": ",.0f", "prefix": "US$", "sign_placement": "after_prefix"}));
        assert_eq!(after.paint(&active_number_locale(), -500.0).unwrap(), "US$\u{2212}500");
        let before = slot(json!({"spec": ",.0f", "prefix": "CHF ", "sign_placement": "before_prefix"}));
        assert_eq!(before.paint(&active_number_locale(), -500.0).unwrap(), "\u{2212}CHF 500");
    }

    #[test]
    fn a_suffix_trails_the_digits() {
        let suffix = slot(json!({"spec": ",.0f", "suffix": " CHF", "raw": "integer"}));
        assert_eq!(suffix.paint(&active_number_locale(), 1200.0).unwrap(), "1,200 CHF");
        assert_eq!(suffix.paint(&active_number_locale(), -500.0).unwrap(), "\u{2212}500 CHF");
        let pct = slot(json!({"spec": ".1%", "suffix": " YoY", "raw": ".1%"}));
        assert_eq!(pct.paint(&active_number_locale(), 0.123).unwrap(), "12.3% YoY");
        assert_eq!(pct.paint(&active_number_locale(), -0.05).unwrap(), "\u{2212}5.0% YoY");
    }

    #[test]
    fn a_notation_respells_the_si_letter_and_only_an_si_spec() {
        let analytic = slot(json!({"spec": ".3~s", "prefix": "US$", "notation": "analytic"}));
        assert_eq!(analytic.paint(&active_number_locale(), 1_234_567.0).unwrap(), "US$1.23M");
        assert_eq!(analytic.paint(&active_number_locale(), 2500.0).unwrap(), "US$2.5K");
        let narrative = slot(json!({"spec": ".3~s", "prefix": "US$", "notation": "narrative"}));
        assert_eq!(narrative.paint(&active_number_locale(), 1_234_567.0).unwrap(), "US$1.23m");
        assert_eq!(narrative.paint(&active_number_locale(), 2500.0).unwrap(), "US$2.5k");
        let bare = slot(json!({"spec": ".3~s", "notation": "analytic", "raw": ".3~s"}));
        assert_eq!(bare.paint(&active_number_locale(), 1_234_567.0).unwrap(), "1.23M");
        let fixed = slot(json!({"spec": ",.0f", "notation": "analytic"}));
        assert_eq!(fixed.paint(&active_number_locale(), 1_234_567.0).unwrap(), "1,234,567");
        // d3's milli letter has no house word and stays as d3 wrote it.
        assert_eq!(analytic.paint(&active_number_locale(), 0.67).unwrap(), "US$670m");
    }

    /// The letters past trillions (`_SI_PAST_TRILLIONS`, `format_d3.py:141`)
    /// are d3's own letter, glued to the digits at both registers. Oracle:
    /// `format_d3(v, ".3~s", "US$", "", n, "before_prefix")` for
    /// `n` in `analytic`, `narrative` gives `US$2.5P` (v = 2.5e15),
    /// `\u2212US$1.5E` (v = -1.5e18), `US$3Z` (3e21), `US$4Y` (4e24).
    #[test]
    fn the_letters_past_trillions_glue_to_the_digits_at_both_registers() {
        for notation in ["analytic", "narrative"] {
            let slot = slot(json!({"spec": ".3~s", "prefix": "US$", "notation": notation}));
            assert_eq!(slot.paint(&active_number_locale(), 2.5e15).unwrap(), "US$2.5P", "{notation}");
            assert_eq!(slot.paint(&active_number_locale(), -1.5e18).unwrap(), "\u{2212}US$1.5E", "{notation}");
            assert_eq!(slot.paint(&active_number_locale(), 3e21).unwrap(), "US$3Z", "{notation}");
            assert_eq!(slot.paint(&active_number_locale(), 4e24).unwrap(), "US$4Y", "{notation}");
        }
        let house = slot(json!({"spec": ".3~s", "prefix": "US$", "raw": "number"}));
        assert_eq!(format_mark_label(Some(&house), 2.5e15, true).unwrap(), "US$2.5P");
    }

    #[test]
    fn a_literal_spec_without_notation_keeps_d3s_letters() {
        let literal = slot(json!({"spec": ".3~s", "prefix": "CHF ", "raw": ".3~s"}));
        assert_eq!(literal.paint(&active_number_locale(), 1_234_567.0).unwrap(), "CHF 1.23M");
        assert_eq!(literal.paint(&active_number_locale(), 2500.0).unwrap(), "CHF 2.5k");
        assert_eq!(literal.paint(&active_number_locale(), 0.67).unwrap(), "CHF 670m");
    }

    #[test]
    fn an_affixed_slot_with_no_spec_refuses_by_name() {
        let err = slot(json!({"spec": "", "prefix": "CHF "})).paint(&active_number_locale(), 5.0).unwrap_err();
        assert!(err.contains("needs a d3 spec"), "{err}");
    }

    /// Oracle: `painted_label_text` (`features/value_labels.py`).
    #[test]
    fn a_house_value_label_spells_its_register_inside_the_affix() {
        let label = |v: Value, value: f64| format_mark_label(Some(&slot(v)), value, true).unwrap();
        let chf = json!({"spec": ".3~s", "prefix": "CHF ", "raw": "number"});
        assert_eq!(label(chf.clone(), 1_234_567.0), "CHF 1.23m");
        assert_eq!(label(chf.clone(), -1_234_567.0), "CHF \u{2212}1.23m");
        assert_eq!(label(chf, 0.67), "CHF 0.67");
        let analytic = json!({"spec": ".3~s", "prefix": "US$", "notation": "analytic", "raw": "number"});
        assert_eq!(label(analytic.clone(), 2500.0), "US$2.5K");
        assert_eq!(label(analytic.clone(), 0.67), "US$0.67");
        assert_eq!(label(analytic, 0.0), "US$0");
        assert_eq!(label(json!({"spec": ".3~s", "raw": "number"}), 1_234_567.0), "1.23m");
    }

    #[test]
    fn a_non_house_value_label_keeps_d3_unless_a_notation_is_authored() {
        let label = |v: Value, value: f64| format_mark_label(Some(&slot(v)), value, false).unwrap();
        assert_eq!(label(json!({"spec": ".3~s", "prefix": "US$", "raw": "number"}), 1_234_567.0), "US$1.23M");
        assert_eq!(
            label(json!({"spec": ".3~s", "notation": "analytic", "raw": ".3~s"}), 2500.0),
            "2.5K"
        );
        assert_eq!(label(json!({"spec": "$,.0f", "raw": "currency_whole"}), -500.0), "\u{2212}$500");
    }
}

#[cfg(test)]
mod estimated_gutter_tests {
    use super::*;
    use measure::FontBook;
    use serde_json::json;

    const FAMILY: &str = "'dbt Sans Tabular', 'Noto Emoji', Inter, system-ui, sans-serif";

    fn fonts() -> FontBook {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        );
        FontBook::load_dir(dir).expect("test fonts load")
    }

    fn axis(continuous: Value) -> AxisStyle {
        let fixture: Value = serde_json::from_str(include_str!("../../fixtures/line_single.json"))
            .expect("fixture parses");
        let mut axis: AxisStyle =
            Deserialize::deserialize(&fixture["resolved"]["style"]["axis_y"]).expect("axis_y");
        axis.scale = json!({ "continuous": continuous });
        axis
    }

    #[test]
    fn a_hidden_or_zero_length_tick_has_no_length() {
        let mut axis = axis(json!({}));
        for (visible, length, expected) in [
            (Some(true), None, 6.0),
            (Some(true), Some(9.0), 9.0),
            (Some(false), Some(9.0), 0.0),
            (Some(true), Some(0.0), 0.0),
        ] {
            axis.ticks.visible = visible;
            axis.ticks.length = length;
            assert_eq!(axis.tick_len(), expected, "{visible:?} {length:?}");
        }
    }

    fn gutter(axis: &AxisStyle, format: &str, lo: f64, hi: f64) -> Result<f64, String> {
        estimated_tick_label_gutter(&fonts(), FAMILY, 11.0, 180.0, None, Some(&ResolvedFormat::from(format)), axis, lo, hi)
    }

    /// Production bakes `labelPadding = 56.02978515625` for `revenue_log`
    /// (extent 18837..75739): the widest of d3's log candidates is
    /// `$400,000`, wider than the linear ladder's `$100,000`.
    #[test]
    fn a_log_axis_is_sized_from_the_log_candidates_not_the_linear_ladder() {
        let log = axis(json!({"type": "log"}));
        assert_eq!(gutter(&log, "$,.0f", 18837.0, 75739.0).unwrap(), 56.02978515625);
    }

    /// The candidates are the authored base's powers, not base ten's.
    #[test]
    fn a_log_axis_is_sized_from_the_authored_base() {
        let base_two = axis(json!({"type": "log", "log": {"base": 2.0}}));
        let base_ten = axis(json!({"type": "log"}));
        assert_ne!(
            gutter(&base_two, "$,.0f", 18837.0, 75739.0).unwrap(),
            gutter(&base_ten, "$,.0f", 18837.0, 75739.0).unwrap()
        );
    }

    #[test]
    fn a_log_axis_over_billions_widens_to_the_four_hundred_million_label() {
        let log = axis(json!({"type": "log"}));
        assert_eq!(gutter(&log, ".3~s", 990_000_000.0, 8_200_000_000.0).unwrap(), 34.92138671875);
    }

    /// An authored affix widens a ladder-less tick-label axis's gutter in every arm
    /// (`_measured_label_padding.estimated_quantitative_tick_labels`).
    #[test]
    fn an_authored_affix_widens_a_ladder_less_tick_label_gutter() {
        let tick_label: TickLabelConfig = serde_json::from_value(json!({
            "format": ",.0f", "si_format": ".3~s", "scientific_format": ".2e"
        }))
        .unwrap();
        let bare = ResolvedFormat::from(",.0f");
        let affixed = ResolvedFormat { prefix: "USD ".to_string(), ..ResolvedFormat::from(",.0f") };
        let linear = axis(json!({"type": null}));
        let measure = |slot: &ResolvedFormat| {
            estimated_tick_label_gutter(&fonts(), FAMILY, 11.0, 180.0, Some(&tick_label), Some(slot), &linear, 0.0, 75739.0).unwrap()
        };
        assert!(measure(&affixed) > measure(&bare) + 20.0, "{} vs {}", measure(&affixed), measure(&bare));
    }

    #[test]
    fn a_linear_axis_keeps_the_zero_extended_linear_ladder() {
        let linear = axis(json!({"type": null}));
        assert_eq!(gutter(&linear, "$,.0f", 18837.0, 75739.0).unwrap(), 53.39794921875);
    }

    #[test]
    fn a_log_axis_over_non_positive_data_is_refused() {
        let log = axis(json!({"type": "log"}));
        let err = gutter(&log, "$,.0f", 0.0, 75739.0).unwrap_err();
        assert!(err.contains("positive"), "{err}");
    }
}

/// [`::layout::dash::border_dash_pairs`] as attribute text for hand-written markup, each
/// pair with a leading space so the string follows a rect's `stroke-width`.
pub fn border_dash_attrs(dash_array: Option<&[f64]>, line_cap: Option<&str>, dash_offset: Option<f64>, perimeter: Option<f64>) -> String {
    ::layout::dash::border_dash_pairs(dash_array, line_cap, dash_offset, perimeter)
        .into_iter()
        .map(|(name, value)| format!(r#" {name}="{}""#, print::xml_escape_attr(&value)))
        .collect()
}

#[cfg(test)]
mod predefined_native_tests {
    use super::*;

    #[test]
    fn every_engine_native_name_has_a_formatter_and_no_spec() {
        for name in d3rs::predefined_formats::PREDEFINED_NATIVE {
            assert!(d3rs::native::predefined_native(name, 1.0).unwrap().is_some(), "{name}: no native arm");
            assert_eq!(predefined_number_spec(name), None, "{name} is native, not a d3 spec");
        }
    }

    #[test]
    fn a_spec_name_is_not_a_native() {
        for spec in d3rs::predefined_formats::PREDEFINED_SPECS {
            assert_eq!(d3rs::native::predefined_native(spec.name, 1.0), Ok(None), "{}", spec.name);
        }
    }
}

/// A value that reaches a live `style="color: ..."` declaration must be nothing
/// but one color. Python validates authored colors with `core/colors.py`
/// (`check_table_link_colors`, `BOX_SHADOW_PATTERN`); this is the attribute-safety backstop, so
/// `red; background-image:url(//evil)` can never open a declaration.
pub fn css_color(color: &str) -> Result<&str, Diagnostic> {
    let hex = color.strip_prefix('#').is_some_and(|h| {
        matches!(h.len(), 3 | 4 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit())
    });
    let token = !color.is_empty()
        && color
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " (),.%/+-".contains(c))
        && !color.to_ascii_lowercase().contains("url");
    if hex || token {
        return Ok(color);
    }
    Err(Diagnostic::new(
        &codes::ERR_CSS_COLOR_INVALID_AT_RENDER,
        [("value", json!(color)), ("detail", json!("not a single CSS color"))],
    ))
}

#[cfg(test)]
mod css_color_tests {
    use super::*;

    #[test]
    fn a_value_that_opens_a_declaration_is_not_a_color() {
        assert!(css_color("red; background-image:url(//evil)").is_err());
        assert!(css_color("#12").is_err());
        for ok in ["#123456", "#fff", "red", "rgb(1, 2, 3)", "hsl(120 50% 40%)"] {
            assert_eq!(css_color(ok).unwrap(), ok);
        }
    }
}

#[cfg(test)]
mod axis_labels_expr_tests {
    use super::*;

    fn labels(align: Option<&str>, expr: Option<&str>) -> AxisLabels {
        serde_json::from_value(serde_json::json!({"font": {}, "align": align, "expr": expr})).unwrap()
    }

    #[test]
    fn a_value_tick_speaks_the_expression_over_its_own_text() {
        let spoken = labels(None, Some("datum.label + 'k' + (datum.value > 100 ? '!' : '')"));
        assert_eq!(spoken.apply_expr("x", 150.0, "150".into(), 0, 1).unwrap(), "150k!");
        assert_eq!(spoken.apply_expr("x", 50.0, "50".into(), 0, 1).unwrap(), "50k");
        assert_eq!(labels(None, None).apply_expr("x", 50.0, "50".into(), 0, 1).unwrap(), "50");
        assert!(labels(None, Some("nope(1)")).apply_expr("x", 1.0, "1".into(), 0, 1).is_err());
    }

    #[test]
    fn an_authored_expression_keeps_only_the_formats_digits_as_the_label() {
        let affixed: AxisLabels = serde_json::from_value(serde_json::json!({
            "font": {}, "expr": "datum.label + '!'", "format": {"spec": ",.0f", "prefix": "$", "suffix": "k"},
        }))
        .unwrap();
        assert_eq!(affixed.apply_expr("x", 5000.0, "$5,000k".into(), 0, 1).unwrap(), "5,000!");
    }

    #[test]
    fn an_authored_expression_drops_an_own_side_or_centered_align_only() {
        assert_eq!(labels(Some("right"), None).align_kept("right"), Some("right"));
        assert_eq!(labels(Some("right"), Some("datum.label")).align_kept("right"), None);
        assert_eq!(labels(Some("center"), Some("datum.label")).align_kept("right"), None);
        assert_eq!(labels(Some("left"), Some("datum.label")).align_kept("right"), Some("left"));
    }
}

#[cfg(test)]
mod tick_round_tests {
    use super::tick_round;

    /// `Math.round` breaks a tie toward +infinity, where `f64::round` breaks it away from zero.
    #[test]
    fn a_tick_snaps_to_a_pixel_center_as_math_round_does() {
        assert_eq!(tick_round(2.4), 2.5);
        assert_eq!(tick_round(2.5), 3.5);
        assert_eq!(tick_round(-2.5), -1.5);
    }
}

#[cfg(test)]
mod wide_title_tests {
    use super::*;

    #[test]
    fn wide_measures_title_joins_measure_labels() {
        let measures = vec!["revenue".to_string(), "fix-linked".to_string()];
        assert_eq!(wide_measures_title(&measures, &FieldLabels::new()).unwrap(), "Revenue, Fix linked");
        let labels = FieldLabels::from([("fix-linked".to_string(), "fix-linked".to_string())]);
        assert_eq!(wide_measures_title(&measures, &labels).unwrap(), "Revenue, fix-linked");
    }
}

#[cfg(test)]
mod y_edges_tests {
    use super::YEdges;

    #[test]
    fn corners_move_only_centered_labels() {
        let centered = YEdges { below: true, above: true, base: "middle" };
        assert_eq!((centered.baseline(100.0, 100.0), centered.baseline(0.0, 100.0), centered.baseline(50.0, 100.0)), ("bottom", "top", "middle"));
        let above_gridline = YEdges { base: "bottom", ..centered };
        assert_eq!((above_gridline.baseline(100.0, 100.0), above_gridline.baseline(0.0, 100.0)), ("bottom", "bottom"));
    }
}

#[cfg(test)]
mod ladderless_labeling_tests {
    use super::*;
    use serde_json::json;

    fn labels(column_forming: bool, ticks: &[f64]) -> Vec<String> {
        let fixture: Value = serde_json::from_str(include_str!("../../fixtures/line_single.json")).expect("fixture parses");
        let mut axis: AxisStyle = Deserialize::deserialize(&fixture["resolved"]["style"]["axis_y"]).expect("axis_y");
        axis.ruler = None;
        axis.tick_values = Vec::new();
        axis.domain_min = None;
        axis.domain_max = None;
        axis.labels.format = Some(ResolvedFormat { raw: Some("number".to_string()), ..ResolvedFormat::from(",.2~s") });
        axis.tick_label = Some(
            serde_json::from_value(json!({
                "format": ",.0f", "si_format": ",.2~s", "scientific_format": ",.2~e", "column_forming": column_forming
            }))
            .unwrap(),
        );
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../src/dbt_charts/core/render/fonts");
        let fonts = measure::FontBook::load_dir(dir).expect("test fonts load");
        let labeling = axis.labeling(ticks, &fonts).unwrap();
        ticks
            .iter()
            .enumerate()
            .map(|(i, &tv)| {
                format_y_label(tv, labeling.ruler.as_ref(), labeling.tick_label.as_ref(), axis.labels.format.as_ref(), i, ticks.len()).unwrap()
            })
            .collect()
    }

    fn bare(labels: Vec<String>) -> Vec<String> {
        labels.into_iter().map(|label| label.trim_end_matches(|c: char| c.is_whitespace() || "\u{2004}\u{2005}\u{200a}\u{200b}\u{2006}\u{2007}".contains(c)).to_string()).collect()
    }

    const MILLIONS: [f64; 4] = [0.0, 500_000.0, 1_000_000.0, 1_500_000.0];
    const THOUSANDS: [f64; 5] = [0.0, 500.0, 1000.0, 1500.0, 2000.0];

    #[test]
    fn a_vertical_ladder_drawn_at_render_anchors_its_unit_on_the_top_tick() {
        assert_eq!(bare(labels(true, &MILLIONS)), ["0", "0.5", "1", "1.5M"]);
    }

    #[test]
    fn a_horizontal_ladder_drawn_at_render_repeats_its_unit_on_every_tick() {
        assert_eq!(labels(false, &MILLIONS), ["0", "0.5m", "1m", "1.5m"]);
    }

    #[test]
    fn a_ladder_that_does_not_compact_prints_plain_digits_at_either_orientation() {
        let plain = ["0", "500", "1,000", "1,500", "2,000"];
        assert_eq!(labels(true, &THOUSANDS), plain);
        assert_eq!(labels(false, &THOUSANDS), plain);
    }
}

#[cfg(test)]
mod role_token_tests {
    use super::*;

    /// A role token is how the equivalence comparator's quirk classes find a primitive
    /// (`equivalence/src/drawn.rs`): the title and its subtitle must carry theirs.
    #[test]
    fn title_and_subtitle_text_carry_their_role_tokens() {
        let printed = |nodes: &[Node]| print::print(nodes);
        let plain = printed(&[plain_title_node("Sales", None, 0.0, 0.0)]);
        let row = printed(&[title_node("Sales", None, 0.0, 0.0, true)]);
        for title in [&plain, &row] {
            assert!(title.contains(r#"class="role-title-text""#), "{title}");
        }
        let subs = printed(&subtitle_nodes(&["by region".to_string(), "and year".to_string()], None, 0.0, 0.0, 18.0));
        assert_eq!(subs.matches(r#"class="role-title-subtitle""#).count(), 2, "{subs}");
    }

    /// Production's baselines under the block's top, at sizes where Vega's `round(0.79 * size)` text
    /// baseline and `round(0.8 * size)` ascent part: the title row sits at `-dy_quirk`, so the
    /// subtitle stacks `-dy_quirk` of its title lower than the title's pitch alone puts it.
    /// `layout/tests/it/chart_title.rs` pins these values for the engine's `ChartTitle`.
    #[test]
    fn title_and_subtitle_baselines_under_the_block_top_at_quirky_sizes() {
        let style = |title: f64, sub: f64| -> TitleStyle {
            serde_json::from_value(serde_json::json!({
                "font": {"family": "Inter", "size": title},
                "subtitle": {"font": {"family": "Inter", "size": sub}}
            }))
            .expect("title style")
        };
        let baselines = |title: &[&str], sub: &[&str], t: f64, s: f64| -> Vec<f64> {
            let block = TitleBlock {
                title_lines: title.iter().map(|l| l.to_string()).collect(),
                sub_lines: sub.iter().map(|l| l.to_string()).collect(),
                ink: Some(if title.is_empty() {
                    crate::vega_fit::TitleInk::with_lines(s, sub.len(), 10.0, 50.0)
                } else {
                    crate::vega_fit::TitleInk::with_subtitle_lines(t, title.len(), s, sub.len(), 10.0, 100.0, 50.0)
                }),
                title_truncated: false,
                subtitle_truncated: false,
            };
            let top = -block.ink.as_ref().expect("ink").dy_quirk;
            let printed = print::print(&title_block_nodes(&block, Some(&style(t, s)), 0.0, top, t));
            printed.split(r#" y=""#).skip(1).map(|rest| rest.split('"').next().unwrap().parse().unwrap()).collect()
        };
        assert_eq!(baselines(&["a"], &["c"], 12.0, 11.0), [10.0, 25.0]);
        assert_eq!(baselines(&["a", "b"], &["c", "d"], 12.0, 11.0), [10.0, 24.0, 39.0, 52.0]);
        assert_eq!(baselines(&["a"], &["c"], 17.0, 12.0), [14.0, 30.0]);
        assert_eq!(baselines(&["a", "b"], &["c"], 17.0, 12.0), [14.0, 33.0, 49.0]);
        assert_eq!(baselines(&["a"], &["c"], 14.0, 12.0), [11.0, 26.0]);
        assert_eq!(baselines(&[], &["c", "d"], 18.0, 12.0), [10.0, 24.0]);
    }
}
