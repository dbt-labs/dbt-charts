//! The family-generic small-multiples composer — hoisted out of `bar.rs`'s
//! original `render_facet` so a second family (line, area) can compose N
//! per-panel renders into one faceted card without a
//! second reading of Vega's own `gridLayout`/`layoutHeaders`
//! closed-form reduction. `bar.rs::render_facet` and `line.rs::render_facet`
//! now do exactly two things: refuse
//! the shapes their own arm doesn't
//! model, then hand this module a `render_pass` closure (their own
//! per-panel renderer, called once per `(panel_w, panel_h)` probe) plus a
//! `FacetSpec` describing the facet's own shape (row/column axis counts,
//! which baked `panel_axes` index is the row vs the column, whether a
//! mirror ghost is active, the shared x/y axis style, the header font).
//! Everything from the panel-width probe-and-correct through the final SVG
//! assembly (row/column headers, the mirror ghost, panel splicing, the
//! shared footer axis) lives here, once — "one law, one function," the
//! same rule this crate's `AGENTS.md` states for `wrap_title_block`/
//! `legend_grid`/`symbol_radius`.
//!
//! `PanelGeometry`/[`FacetXAxis`] are the minimal per-panel shape ANY facet
//! arm normalizes into — bar's own `BandXAxis`/`ContinuousXAxis` and line's
//! `LineXAxis` are three different axis painters behind one `paint`
//! dispatch, so this module never needs to know which family/arm drew a
//! panel.
//!
//! Byte identity: hoisting this body verbatim out of `bar.rs` changed
//! nothing about ITS OWN laws — `the retired per-chart sweep --group multiples` and
//! the board sweep both diff byte-identical on bar's own rungs 01-05
//! before/after this move (see `docs/laws-shared.md`'s facet ledger).
//!
//! **This composer's own height-correction law**: `layout::facet::compose::correct_facet_child_extent` —
//! the single-pass facet-overshoot correction
//! — replaces a closed-form `child_height` subtraction with a render-first probe:
//! one render at the naive `at.height / panel_rows_n`, then the
//! composite's own measured overshoot past `at.height` divided evenly
//! across every row, `Err` on a non-positive result rather than silently
//! skipped (this composer's every
//! other collapse guard already refuses instead). The composite's own outer
//! top margin is now real Vega's `ceil(-viewBounds.y1)` (`ViewLayout.js:
//! 165`'s `viewSizeLayout`), where `viewBounds` UNIONS every row-header/
//! row-footer/column-header/column-footer role's bounds — never sums them —
//! so `margin_top` is `header_band.max(topmost_row.top_axis_overhang).ceil()`,
//! measured TWICE at two different heights (the naive probe, folded into
//! the height-correction pass alone; the corrected final height, for the
//! real canvas/translate/paint) and never shared between them (a probe render, then the real one). The column header now
//! anchors at `pad_t + margin_top - COLUMN_HEADER_BAND_HEIGHT` rather than
//! flush `pad_t`, so a large value-axis label font that makes the axis
//! overhang win the union rides the view origin down with the panels
//! (`ViewLayout.js`'s `layoutGroup`) instead of staying pinned at `pad_t`.
//! `canvas_for` takes `margin_top` as an explicit parameter (not a captured
//! variable) since it is evaluated at the two different margin values above.
//! `PanelGeometry.top_axis_overhang` is the new field this all reads —
//! each arm's own `fit`/`ink` closure tracks it via a `std::cell::Cell`
//! (bar's `render_vertical_continuous_x_panel`/`render_vertical_panel`,
//! line's `line::layout::fit`), reset at the start of every `fit()` call
//! since an unbaked ladder's own retry loop must not let a stale call's
//! overhang survive into the next one's measurement.
//!
//! Every panel's own canvas starts `left_mark_overhang` LEFT of its own
//! plot (`canvas_x`'s own doc comment): the splice and the mirror ghost's
//! anchor both land at that canvas edge, while the shared footer axis and
//! the column header's own center are Vega roles that sit at the CELL's
//! own declared origin instead — `left_mark_overhang` to the right of the
//! canvas edge — so those two call sites add it back. The canvas's own
//! width reserves `left_mark_overhang` exactly ONCE (`canvas_for`'s
//! content origin is the same `canvas_x(0)` the splice uses, never
//! `margin_left` alone, which already reserves it under a different name
//! for the row-header column). Row spacing (`layout::facet::frame::Placed`) and the shared
//! x-axis's own y (`footer_y`) read `layoutHeaders`'s real law (`grid.js`)
//! directly — every panel's own REAL `ink.y2`, never a canonicalized
//! reading off panel 0, and the shared footer's own y is `Math.ceil` of
//! the MAX real `ink.y2` across the LAST ROW's cells (`grid.js:13`'s `agg`
//! callback for `layoutHeaders`'s column-footer pass, `grid.js:268`) —
//! never a per-column value, despite painting once per column.

//!
//! Also its pure helpers: how far a probed axis reaches, the single-pass height correction of an
//! overshooting facet, and what the composer asks of a panel's x axis ([`FacetXAxis`]).

use bind::context::Context;
use ::bind::multiples::Panel;
use diagnostic::Diagnostic;
use scene::{Attrs, Node, Role};

use crate::chrome::axis_style::{AxisGrid, AxisTicks, AxisTitleStyle, AXIS_TRANSLATE};
use crate::chrome::font::ShapedWidth;
use crate::chrome::frame::ChartFrame;
use crate::facet::budget;
use crate::plot::rail::RailFonts;
use crate::facet::chrome::{far_corner, stack_chrome_above, FacetChrome, LegendOrient};
use crate::facet::frame::{header_node, Frame, PanelInk as GridInk, Placed, Tracks, COLUMN_HEADER_BAND_HEIGHT, HEADER_FONT_SIZE, HEADER_TITLE_OFFSET};
use crate::facet::panel::{facet_value_label, ghost_rows, FacetLegend, LeftEdges, RowAxisSpec, ValueAxisInk};
use crate::facet::solve::solve_to_box;
use crate::geom::Insets;
use crate::legend_view::Inset;
use crate::vega_bounds::Bounds;

/// A panel's x axis as the composer reads it, whichever family and arm drew the panel: each
/// axis is resolved once by its panel, and the composer draws the same axis again at the
/// shared footer band's geometry.
pub trait FacetXAxis {
    /// The axis style [`FacetXAxis::nodes`] paints with: the payload axis the panel's x axis paints.
    type Style;
    /// The book the axis measures its labels with.
    type Fonts: ShapedWidth + RailFonts;

    /// How far the shared x axis's labels reach left of the cell's plot origin
    /// (the `column-footer` role's `bounds.x1`, which `layoutGroup` unions into
    /// the view's left extent, `ViewLayout.js:72-82`). A point scale puts its
    /// first label's center ON the plot origin, so the reach is half that
    /// label's width. Every other arm's first label sits inside the cell: a band
    /// axis centers it half a step in, and a continuous or temporal axis anchors
    /// it flush to the origin.
    fn label_left_reach(&self, plot_w: f64, fonts: &Self::Fonts) -> Result<f64, String>;

    /// How far the shared x axis's labels reach right of the last cell's plot end (`viewBounds.x2`
    /// unions the `column-footer` role): only the horizontal value axis measures it.
    fn label_right_reach(&self) -> f64;

    /// The reach of a rotated label column below the plot, which [`axis_reach`] leaves out: a
    /// rotated label's anchor is not where its ink ends.
    fn rotated_footer_reach(&self, plot_w: f64, fonts: &Self::Fonts) -> Result<Option<f64>, String>;

    /// How far a facet's shared top axis hangs off the first row's plot: Vega offsets a point,
    /// continuous or temporal x axis one pixel there, a band or heatmap axis not at all.
    fn top_offset(&self) -> f64;

    /// The axis at the caller's own `plot_left`/`plot_w`/`plot_bottom`: the panel's own, or the
    /// facet composite's footer-band geometry.
    fn nodes(&self, style: &Self::Style, plot_left: f64, plot_w: f64, edge: (f64, f64), fonts: &Self::Fonts) -> Result<Vec<Node>, String>;

    /// The first and last drawn labels of a plot `plot_w` across; `None` for an axis whose edge labels never turn inward.
    fn end_labels(&self, _plot_w: f64) -> Result<Option<EdgeLabels>, String> {
        Ok(None)
    }

    /// [`Self::nodes`] with the first and the last label turned inward where `flush` says a neighbor stands too close.
    fn nodes_flushed(&self, _flush: (bool, bool), style: &Self::Style, plot_left: f64, plot_w: f64, edge: (f64, f64), fonts: &Self::Fonts) -> Result<Vec<Node>, String> {
        self.nodes(style, plot_left, plot_w, edge, fonts)
    }
}

/// One edge label of a panel's axis.
pub struct EdgeLabel {
    /// How far each of its rows, top first, hangs past the plot.
    pub hang: Vec<f64>,
    /// The room its rows would keep to the next label inside the plot, were it turned inward.
    pub room: f64,
}

pub struct EdgeLabels {
    pub first: EdgeLabel,
    pub last: EdgeLabel,
    /// The gap the axis keeps between its labels.
    pub min_gap: f64,
}

/// The card a facet composes into.
#[derive(Clone, Copy)]
pub struct FacetBox<'a> {
    pub width: f64,
    /// The box the composite solves to; a card with no height (`0.0`) stacks panels of
    /// `continuous_height`.
    pub height: f64,
    pub padding: Insets,
    /// The board's `continuous_height`.
    pub continuous_height: Option<f64>,
    pub measuring: bool,
    pub chart_id: &'a str,
}

/// How far a probed axis reaches `(below, above)` the frame it was drawn in: the deepest line end or
/// text baseline (a wrapped title's later lines sit a `dy` lower each), and the highest line end or
/// text ink top (`y - round(0.8 * font_size)`), both floored at the frame's origin. A rotated label
/// is left out: its anchor is not where its ink ends, and `rotated_footer_reach` measures it.
pub fn axis_reach(nodes: &[Node]) -> (f64, f64) {
    use scene::Shape;
    fn dy_sum(runs: &[scene::Run]) -> f64 {
        runs.iter()
            .map(|run| match run {
                scene::Run::Tspan { dy, runs, .. } => dy.unwrap_or(0.0) + dy_sum(runs),
                _ => 0.0,
            })
            .sum()
    }
    let (mut below, mut above) = (0.0_f64, 0.0_f64);
    for (node, map) in scene::walk(nodes) {
        match &node.shape {
            Shape::Line { x1, y1, x2, y2 } => {
                for (x, y) in [(*x1, *y1), (*x2, *y2)] {
                    let y = map.apply((x, y)).1;
                    below = below.max(y);
                    above = above.min(y);
                }
            }
            Shape::Text { at, runs, .. } if map.b == 0.0 && map.c == 0.0 => {
                let y = map.apply(*at).1;
                below = below.max(y + dy_sum(runs));
                if let Some(size) = node.attrs.get_num("font-size") {
                    above = above.min(y - (0.8 * size).round());
                }
            }
            _ => {}
        }
    }
    (below, above)
}

/// The single-pass facet-overshoot correction, the height branch: probe once at the naive
/// per-panel extent, measure the composite's own real total ink, then divide the OVERSHOOT (never
/// the shortfall) evenly across every panel. One-directional and single-pass: `if overshoot > 0`
/// (a probe that comes back no taller than `target` is not spare room to grow into, it means the
/// naive guess already fits, so `naive` returns unchanged) and no second probe-and-recheck loop.
/// `compose_facet` calls this once, feeding it its own `panel_h_guess`, the probed composite
/// canvas height, `at.height` and `panel_rows_n`.
///
/// Pinned directly against the recorded numbers for two fixtures (this module's tests):
/// `dbt-charts/tests/visual/fixtures/facet-panel-axis-title.yml` (naive `802.0/7.0`, probed
/// `993.0`, target `802.0`, 7 rows → `87.28571428571428`) and `fixtures/multiples/
/// 01-rows-only.yml` (naive `216.0`, probed `506.0`, target `432.0`, 2 rows → `179.0`).
///
/// A shrink that would leave the panel non-positive is skipped rather than raised: the naive
/// extent stays and the card boundary still wins.
pub fn correct_facet_child_extent(naive: f64, probed_composite: f64, target: f64, panel_count: usize) -> f64 {
    let overshoot = probed_composite - target;
    // A shrink that would leave the panel non-positive is skipped, not raised
// the card boundary still wins.
    let corrected = naive - overshoot / panel_count as f64;
    if overshoot > 0.0 && corrected > 0.0 { corrected } else { naive }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded numbers for `dbt-charts/tests/visual/fixtures/facet-panel-axis-title.yml` at
    /// its real slot (600×802, 7-row facet, `axis_y.position: right`, baked `tick_values`,
    /// authored x-label format): `orig_h=802.0/7.0=114.57142857142857`, `probe["height"]=993.0`,
    /// `target_height=802.0`, `panel_rows=7`, corrected `unit["height"]=87.28571428571428`.
    /// Applying the SAME formula by hand: `overshoot = 993.0 - 802.0 = 191.0`,
    /// `corrected = 114.57142857142857 - 191.0 / 7.0 = 87.28571428571428`, matching the
    /// recorded `unit["height"]` exactly.
    #[test]
    fn matches_the_recording_on_facet_panel_axis_title() {
        let naive = 802.0 / 7.0;
        let corrected = correct_facet_child_extent(naive, 993.0, 802.0, 7);
        assert!(
            (corrected - 87.28571428571428).abs() < 1e-9,
            "expected 114.57142857142857 - 191.0/7.0 = 87.28571428571428, got {corrected}"
        );
    }

    /// The recorded numbers for `libs/chart-svg/fixtures/multiples/01-rows-only.yml`
    /// at its real slot (600×432, 2-row facet, unauthored
    /// `axis_y.position` — the unlayered-bar default is
    /// `"right"`, the same default this composer's
    /// own hardcoded right-side math assumes throughout): `orig_h=216.0`, `probe["height"]=506.0`, `target_height=432.0`,
    /// `panel_rows=2`, corrected `unit["height"]=179.0`. By hand:
    /// `overshoot = 506.0 - 432.0 = 74.0`, `corrected = 216.0 - 74.0/2.0
    /// = 179.0` — a real, non-trivial correction (not a no-op) on this
    /// rung too.
    #[test]
    fn matches_the_recording_on_01_rows_only() {
        let corrected = correct_facet_child_extent(216.0, 506.0, 432.0, 2);
        assert_eq!(corrected, 179.0, "expected 216.0 - 74.0/2.0 = 179.0");
    }

    /// The one-directional guard (`if overshoot > 0`): a probe that lands AT or BELOW the
    /// target is not spare room to grow into — it means the naive guess
    /// already fits, so the naive value returns unchanged, never grown.
    #[test]
    fn is_a_noop_when_the_probe_already_fits() {
        assert_eq!(correct_facet_child_extent(100.0, 90.0, 802.0, 7), 100.0);
        assert_eq!(correct_facet_child_extent(100.0, 802.0, 802.0, 7), 100.0);
    }
}

/// The primary value axis's own resolved label paint attributes — a
/// facet's `axis_y.mirror` ghost copy paints with these EXACT values,
/// never a second, independent read of `axis_y.labels.font` (which would
/// drift from the primary the moment a theme or board sets a non-default
/// label style; `mirror_axis.py`'s own contract is `dict(primary_axis)`
/// verbatim except `orient`/`grid`/`title`).
pub struct GhostStyle {
    /// The value (or shared category) axis's descriptions; `None` for an axis Vega-Lite drops.
    pub caption: Option<GhostCaption>,
    pub val_font_size: f64,
    pub val_weight: String,
    /// The label font's `style`; `None` writes no `font-style`.
    pub val_style: Option<String>,
    pub val_color: String,
    pub val_family: String,
    pub val_features: Vec<String>,
}

/// A value axis's ARIA descriptions as the composer's copies draw it: titled as the primary for the
/// shared row axis, untitled for the mirror ghost.
pub struct GhostCaption {
    pub titled: String,
    pub untitled: String,
}

/// A copy of the value axis at `origin` holding `children`, in the group `label` describes; with no
/// description (an axis Vega-Lite drops) the children stand alone.
fn copied_axis(label: Option<&str>, origin: (f64, f64), children: Vec<Node>) -> Vec<Node> {
    match label {
        Some(label) => vec![crate::contract::axis_frame("y-axis", label, origin, children)],
        None => children,
    }
}

/// The minimal per-panel geometry a facet composite needs off ANY arm —
/// `compose_facet` reads only these fields regardless of which family/arm
/// drew the panel, so each arm normalizes into this shape rather than the
/// composer knowing any one arm's own full geometry struct.
pub struct PanelGeometry<A> {
    /// The card's drawn content.
    pub content: Vec<Node>,
    pub ink: Bounds,
    /// The value-axis-gutter overhang, already folded into `ink` above and
    /// reported unfolded here too.
    pub axis_w_overhang: f64,
    /// How far past its plot the x-ray scale this panel prints reaches.
    pub scale_reach: f64,
    /// `m.left` — how far this panel's own ink (a y-axis crisp stroke on
    /// bar's band scale, a value-axis-gutter fold plus mark overhang on a
    /// line/area point scale) reaches LEFT of the panel's own PLOT origin,
    /// carried directly (never `axis_w_overhang` minus a right-only share
    /// computed elsewhere and subtracted back — that round trip served no
    /// purpose once every caller could report this term itself). Bar's own
    /// band x-scale measures a nonzero `2.0` on every rung this composer
    /// has probed (the same flat crisp-stroke allowance the retired
    /// `HEADER_ROW_OFFSET` constant used to hardcode) — NOT `0.0`, despite
    /// an earlier version of this comment claiming a band axis never
    /// overhangs left. `compose_facet` reads this to
    /// place every panel's own PLOT origin (not its canvas origin, which
    /// sits `m.left` further right) at the grid cell's own declared x —
    /// see `compose_facet`'s own `canvas_x` doc comment.
    pub left_mark_overhang: f64,
    /// The y of this panel's plot origin in its own canvas frame (`m.top`):
    /// `ink` is canvas-framed, but Vega lays a cell out in its plot frame.
    pub plot_top: f64,
    /// The mark's own RAW right overhang past `plot_w`, UNCEILED — never
    /// `left_mark_overhang` (already `(-b.x1).ceil()`, `vega_fit::
    /// pad_plot`'s own law). Real Vega's `row_footer` ceils the cell's raw
    /// `bounds.x2` ONCE (`grid.js:13`'s `agg`, `:313`); ceiling an
    /// already-ceiled `left_mark_overhang` instead agrees with that only
    /// when the raw reach is itself integral, which it usually is NOT (a
    /// line point mark's `size`-derived reach, a band axis with no
    /// zero-rule, a value-axis `scale.padding`).
    ///
    /// Real Vega's cell `bounds.x2` is the union of the group rect
    /// `[0, width]`, the mark ink, and the zero/baseline rule — the SAME
    /// quantity `vega_fit::pad_plot`'s own `ink` closure already builds to
    /// compute the LEFT margin. `vega_fit::FitMargins.raw_left` is that
    /// closure's own raw (unceiled, floored at 0) `-b.x1` — both arms read
    /// `m.raw_left` off the SAME `pad_plot`/`fit_plot` call that measures
    /// `left_mark_overhang`, rather than re-deriving a right-side term
    /// from a hand-picked subset of the marks (a mark-only formula misses
    /// the zero/baseline rule and a value-axis `scale.padding`, and floors
    /// at nothing rather than 0). See `vega_fit::FitMargins.raw_left`'s
    /// own doc comment for when that left-side reading is and is NOT the
    /// right-side reach too — a facet arm with a left value axis, title,
    /// or legend in its own `ink` closure must refuse by name rather than
    /// read `raw_left` here (bar's own `axis_y.position: "left"` refusal).
    pub raw_right_reach: f64,
    /// The PAINT font's widest DRAWN value-axis label — the ghost's own
    /// outward-ink term. `0.0` where an arm never populates it.
    pub widest_val_tick_label_width: f64,
    /// The SPEC value-axis gutter (`gutter_of`'s own return, the same
    /// quantity a single-chart right-axis fit arm reserves). `0.0` where an
    /// arm never populates it.
    pub val_gutter: f64,
    /// The primary value axis's own tick length (`0.0` when its ticks are
    /// hidden): Vega anchors an axis label at `sign * ((tickSize if ticks
    /// visible else 0) + labelPadding)`, so the primary's
    /// paint and the ghost's reserve both read it from the one panel that
    /// painted the axis. `0.0` where an arm never populates it.
    pub val_tick_size: f64,
    /// `(y position, formatted label)` for every VISIBLE value tick,
    /// captured regardless of whether THIS panel paints them — the composer
    /// repaints them on whichever panel/edge ends up drawing the axis.
    pub val_ticks: Vec<(f64, String)>,
    /// The y the primary axis paints each of `val_ticks`' labels at: its tick's own y, or on an above-gridline axis the
    /// baseline a fixed gap over the rule it sits on. A ghost's gridlines keep `val_ticks`' rows.
    pub val_label_ys: Vec<f64>,
    /// Each of `val_ticks`' labels' room before its digits (`PlacedRung::gap`).
    pub val_gaps: Vec<f64>,
    /// The indexes of the `val_ticks` whose labels wait for the x-ray (a 100% stack's value axis between its ends).
    pub val_hover_only: Vec<usize>,
    /// The mirror ghost's own label for each of `val_ticks` when its format
    /// relabels them; empty when the ghost repeats the primary's.
    pub ghost_labels: Vec<String>,
    /// The panel-frame y of every rung's tick mark (Vega's `tickRound` row
    /// plus the axis group's crisp 0.5), captured like `val_ticks` but for
    /// every rung: label overlap thins labels, never marks. Empty where an
    /// arm never mirrors or hides its ticks.
    pub val_tick_marks: Vec<f64>,
    /// Mirror-ghost paint style — `Some` on an arm whose facet shapes
    /// admit `axis_y.mirror` (bar's and line/area's columns/grid shapes),
    /// `None` on an arm that never does — an `Option`, not four sentinel
    /// `0.0`/empty-string fields, so a caller that never resolves a real
    /// mirror style cannot construct an invalid "has a style but it's all
    /// zeros" state. `compose_facet`'s own ghost-paint loop only runs
    /// `if has_mirror`, and every `has_mirror: true` caller supplies `Some`
    /// on every panel, so reading it there is an `expect`, not a fallback.
    pub mirror_style: Option<GhostStyle>,
    pub axis: A,
    /// How far the value axis's own topmost tick label overhangs above this
    /// panel's own `y=0`, unclamped — `0.0` unless a label crosses it. Real
    /// Vega's row-facet composite reserves this ONCE, unioned against the
    /// column-header band (never summed — `ViewLayout.js:72-82`), at the
    /// whole composite's own outer top margin (`ceil(-viewBounds.y1)`,
    /// `ViewLayout.js`'s `viewSizeLayout`), not per row — see
    /// `compose_facet`'s own `probe_margin_top`/`margin_top`. Each arm's
    /// own `fit`/`ink` closure tracks this via a `std::cell::Cell`, reset at
    /// the start of every `fit()` call (an unbaked ladder's own retry loop
    /// must not let a stale call's overhang survive into the next one's
    /// measurement).
    pub top_axis_overhang: f64,
    /// The widest line of the rotated value-axis title this panel paints itself; `0.0` when the
    /// composer's row axis paints it.
    pub value_title_w: f64,
    /// The widest line of the shared value axis's rotated title when this panel paints it (else
    /// `None` on an arm with no color legend; every panel of a colored bar or
    /// line facet carries the same one, and the family lifts panel 0's into the
    /// composite's `LegendChrome`.
    pub legend: Option<FacetLegend>,
    /// `Some` on a panel that paints the shared value axis (the last column).
    pub value_axis: Option<ValueAxisInk>,
}

impl<A> PanelGeometry<A> {
    /// `(reserve, label_x, title_x)` of a shared row axis beside this panel.
    fn row_axis_placed(&self, axis: &RowAxisSpec) -> (f64, f64, f64) {
        axis.placed(self.val_tick_size, self.val_gutter, self.widest_val_tick_label_width)
    }

    pub fn ink_box(&self) -> GridInk {
        GridInk { ink: self.ink, left_mark_overhang: self.left_mark_overhang, plot_top: self.plot_top }
    }
}

/// A value-axis label in the primary's own paint style: the mirror ghost's and the shared row axis's.
pub(crate) fn ghost_label(fonts: &impl RailFonts, style: &GhostStyle, anchor: &str, at: (f64, f64), (label, gap): (&str, f64)) -> Result<Node, String> {
    let attrs = Attrs::new()
            .set("text-anchor", anchor)
            .vega("font-family", style.val_family.as_str())
            .font_features(&style.val_features)
            .num("font-size", style.val_font_size)
            .quick_some("font-style", style.val_style.as_deref())
            .set("font-weight", style.val_weight.as_str())
            .set("fill", style.val_color.as_str());
    if gap > 0.0 {
        return crate::text::gapped(fonts, Role::Axis, at, attrs, label, gap);
    }
    crate::text::label(fonts, Role::Axis, at, attrs, label)
}

/// The gridlines a mirror ghost's above-gridline labels sit on, running from the plot edge `plot_x` out to
/// the labels' outer edge `outer_x`: the panels' own rules stop at their plot.
fn ghost_gridlines(grid: &AxisGrid, rows: &[f64], plot_x: f64, outer_x: f64) -> Result<Node, String> {
    let color = crate::chrome::axis_ticks::required_ink(grid.color.as_deref(), "facet", "axis_y.grid.color")?;
    let width = grid.width.unwrap_or(1.5);
    Ok(crate::contract::grid_group(rows.iter().map(|&row| crate::contract::rule(Role::Grid, (outer_x, row), (plot_x, row), color, width)).collect()))
}

/// The y a mirror ghost label paints at for the tick whose unlifted label y is `y`: above its gridline's row, a fixed
/// gap over the gridline's top edge, else `y`.
fn ghost_label_y(above: bool, row: f64, y: f64, style: &GhostStyle) -> f64 {
    if above { crate::chrome::axis_ticks::above_label_y(&[], row, 0.0, style.val_font_size) } else { y }
}

impl<A> PanelGeometry<A> {
    /// `node`, the label at `at` of the value ticks, as the shared value axis paints it.
    fn value_label(&self, at: usize, node: Node) -> Result<Node, String> {
        Ok(if self.val_hover_only.contains(&at) { crate::plot::xray::until_hover(node) } else { node })
    }
}

/// The labels a panel's mirror ghost paints: its own relabeling, else the primary's.
fn ghost_texts<A>(geom: &PanelGeometry<A>) -> Vec<(&str, f64)> {
    if geom.ghost_labels.is_empty() {
        tick_texts(geom)
    } else {
        // A relabeling forms no anchored column: every nonzero label of it wears its affix.
        geom.ghost_labels.iter().map(|label| (label.as_str(), 0.0)).collect()
    }
}

/// The primary's labels, each with its gap.
fn tick_texts<A>(geom: &PanelGeometry<A>) -> Vec<(&str, f64)> {
    geom.val_ticks.iter().zip(&geom.val_gaps).map(|((_, label), &gap)| (label.as_str(), gap)).collect()
}

/// The shared x axis's labels, which end its bounds below the grid.
#[derive(Debug, Clone, Copy)]
pub enum XLabels {
    Shown { size: f64 },
    /// `axis_x.labels.visible: false`: the axis bounds end at the tick rule's stroke edge.
    Hidden { tick_width: f64 },
}

/// What the composer reads of the two axes' styles, beyond what each panel's x axis paints.
#[derive(Clone, Copy)]
pub struct FacetAxes<'a> {
    /// The x axis stands above the grid (`axis_x.position: top`).
    pub x_top: bool,
    pub x_labels: XLabels,
    pub y_label_size: f64,
    /// The value labels sit above their gridlines.
    pub y_labels_above: bool,
    /// An authored `labels.align: left` starts a left axis's above-gridline labels at the gutter's outer edge.
    pub y_labels_start_outer: bool,
    /// The value axis's grid and tick style, which the mirror ghost and the shared row axis copy
    /// (`mirror_axis.py` keeps `ticks`/`tickSize`).
    pub y_grid: &'a AxisGrid,
    pub y_ticks: &'a AxisTicks,
}

/// A facet's own shape — everything `compose_facet` needs beyond the
/// `render_pass` closure's own per-panel output. `panels` is read only for
/// the row/column header labels (`render_pass` already captured its own
/// copy for the per-panel render loop).
pub struct FacetSpec<'a, A: FacetXAxis> {
    /// The caller's own family name (`"bar"`/`"line"`/`"area"`) — every
    /// collapse-guard error this composer raises carries it, so a family-
    /// generic error message still reads as that family's own (matching
    /// the family-scoped prefix every refusal ahead of `compose_facet`
    /// already uses).
    pub family: &'a str,
    pub panels: &'a [Panel],
    pub axes: &'a [::bind::multiples::PartitionAxis],
    pub panel_rows_n: usize,
    pub panel_cols_n: usize,
    pub row_axis_idx: Option<usize>,
    pub col_axis_idx: Option<usize>,
    pub has_mirror: bool,
    /// The value axis stands on the left edge (`axis_y.position: left`), so the composer's left copy is that axis itself.
    pub left_primary: bool,
    /// A left value axis that no mirror pairs: the composer paints the row's
    /// `row_header` copy and the panels paint no right axis.
    pub left_axis_only: bool,
    /// The left value axis's title, painted in the `row_header` beside the ghost labels.
    pub left_title: Option<(&'a str, &'a AxisTitleStyle)>,
    /// The panels paint the mirrored axis themselves, on the edge opposite
    /// the shared row axis (heatmap's `row_footer` copy), so the composer
    /// reserves and paints no left ghost.
    pub mirror_in_panel: bool,
    /// Every panel paints its own value axis inside its cell and folds it into
    /// the cell's ink (an independent measure scale), so no shared
    /// `row_footer` reserve follows the grid.
    pub own_value_axes: bool,
    /// Each panel draws its own y axis inside its cell, so no shared value axis
    /// leaves its panel.
    pub y_axes_in_cells: bool,
    /// Every panel draws its own x axis inside its cell and no shared
    /// `column-footer` exists (a narrowed x domain): `gridLayout` then runs
    /// `align: none` across the columns.
    pub cell_x_axis: bool,
    /// What each panel's own y axis costs the flat per-panel width guess
    /// (`facet_extra_axis_width_px`): `0.0` while the value axis is shared.
    pub extra_axis_px: f64,
    /// The style the panels' x axis paints with.
    pub x_style: &'a A::Style,
    pub axis_facts: FacetAxes<'a>,
    pub header_font_family: &'a str,
    /// The composite canvas's own background fill — every caller now
    /// passes the chart's OWN resolved `background` (`r.background.
    /// as_str()`; line: `LineResolved::background`, bar:
    /// `BarResolved::background`), never `payload.background` (the
    /// board-level default only).
    pub background: &'a str,
    /// The naive per-panel width the first probe renders at: the card's width split across
    /// the columns, else the board's default view width.
    pub panel_w_guess: f64,
}

/// Composes N panels (one `render_pass(pw, ph, row_footer_overhang)` call
/// per probe/final pass) into one faceted card — hoisted verbatim out of
/// bar's original `render_facet` (see `docs/laws-shared.md`'s
/// facet ledger for the probe evidence behind every law below). The caller
/// (`bar.rs::render_facet`, `line.rs::render_facet`) has already refused
/// every shape this composer doesn't model — see each caller's own doc
/// comment for its own refusal list.
///
/// `row_footer_overhang` is real Vega's `row_footer` law
/// (`vega-view-transforms/src/layout/grid.js:262`, `ceil` from `grid.js
/// :13`'s own `agg` callback): the shared value axis anchors at
/// `ceil(cell x2)` — the CELL's own RAW real ink, which reaches `raw_
/// right_reach` past `plot_w` for a mark whose own stroke/halo overhangs
/// the plot symmetrically (the SAME `expand()` a point scale with `axis_x.
/// scale.padding: 0` or a band scale's crisp-stroke allowance already
/// reserves on the LEFT, via `left_mark_overhang`'s own already-ceiled
/// reading of that SAME raw quantity) — never `plot_w` alone, never
/// `left_mark_overhang` itself (ceiling an already-ceiled reach only
/// agrees with Vega's single `ceil` when the raw reach is integral — see
/// `PanelGeometry.raw_right_reach`'s own doc comment), and never
/// conditioned on column count: `layoutHeaders`'s own `start = ncols-1,
/// stride = ncols` reaches the LAST column of every row the same way
/// whether there is one column or several. `0.0` on the probe call
/// (`raw_right_reach` isn't measured yet); `ceil(plot_w + raw_right_
/// reach) - plot_w` on the final call of EVERY facet shape — each
/// caller's own per-panel paint code adds this to its value-axis
/// tick/label anchor, and, on a rows-only facet only (`fold_axis_gutter`),
/// to the ink fold that reserves canvas width for it; a multi-column
/// facet's `composite_axis_reserve` already reserves that width at the
/// composer level, so it takes no ink change — only the anchor moves.
pub type RenderPass<'a, A> = dyn Fn(f64, f64, f64) -> Result<Vec<PanelGeometry<A>>, Diagnostic> + 'a;

/// Composes the facet against `at.height` as the box the chart must fill (see
/// [`solve_to_box`]), with a title and/or legends around the grid and an optional shared `row_header`
/// category axis.
pub fn compose_facet_full<A: FacetXAxis>(context: &Context,
    at: &FacetBox,
    fonts: &A::Fonts,
    spec: &FacetSpec<A>,
    chrome: Option<&FacetChrome>,
    row_axis: Option<&RowAxisSpec<'_>>,
    render_pass: &RenderPass<A>,
) -> Result<Node, Diagnostic> {
    solve_to_box(spec.family, at.height, at.measuring, |height| {
        compose_facet_at(context, &FacetBox { height, ..*at }, fonts, spec, chrome, row_axis, render_pass)
    })
}

/// One probe-correct-render pass against `at.height`; returns the
/// composite and its canvas height.
fn compose_facet_at<A: FacetXAxis>(context: &Context,
    at: &FacetBox,
    fonts: &A::Fonts,
    spec: &FacetSpec<A>,
    chrome: Option<&FacetChrome>,
    row_axis: Option<&RowAxisSpec<'_>>,
    render_pass: &RenderPass<A>,
) -> Result<(Node, f64), Diagnostic> {
    let panel_cols_n = spec.panel_cols_n;
    let panel_rows_n = spec.panel_rows_n;
    let has_mirror = spec.has_mirror;
    // A mirror's ghost sits opposite the primary axis: left of a right axis, right of the
    // composer's own left `row_header`.
    let ghost_left = (has_mirror || spec.left_axis_only) && !spec.mirror_in_panel && row_axis.is_none();
    let ghost_right = has_mirror && !spec.mirror_in_panel && row_axis.is_some();
    let bg = spec.background;
    let missing = ::bind::multiples::empty_leading_cells(spec.panels.len(), panel_rows_n, panel_cols_n)?;

    // `extra_axis_px` (facet_extra_axis_width_px) budgets a narrowed per-panel
    // axis forced by `facet_independent_channels`. This is only an INITIAL
    // guess for the probe below —
    // `facet_panel_width`'s own flat `FACET_CHROME_PX` doesn't know whether
    // the shared value axis carries a title, so it is replaced with a
    // measured value before any panel is drawn for real.
    let panel_w_guess = spec.panel_w_guess;
    let panel_h_guess = if at.height > 0.0 {
        at.height / panel_rows_n as f64
    } else {
        at.continuous_height.ok_or("a facet with no height needs board_style.continuous_height")?
    };
    budget::warn_panel_below_minimum(at.chart_id, panel_cols_n, panel_w_guess);

    // `multiples.scale: "shared"` computes the measure domain off the
    // WHOLE chart's rows; `render_pass` itself already closed over that
    // as an explicit override. An independent-scale rows-only facet also
    // reaches this composer (bar's own `render_facet` admits it), each
    // panel computing its own per-panel domain instead — the `probe[0]`
    // uniformity argument below is a "shared"-scale-specific law, not a
    // gate on which modes reach `compose_facet` at all. `row_footer_
    // overhang` is `0.0` here — `raw_right_reach` isn't measured until
    // this very probe returns.
    let unanchored_probe = render_pass(panel_w_guess, panel_h_guess, 0.0)?;
    // The probe is a real Vega layout too, so its value axis is anchored at
    // `ceil(cell x2)` like the final render's: the marks' own right reach
    // (unknown until a first render measures it) is part of the width the
    // width correction reads.
    // A panel that draws its own x axis reaches right as far as that axis's
    // ink, the last label's overhang included, not just its marks.
    // The anchor is `ceil` of the widest cell bound in the last column
    // (`grid.js` `agg`): a size channel makes the marks' reach differ per panel.
    let right_reach = |panels: &[PanelGeometry<A>], plot_w: f64| -> f64 {
        panels
            .iter()
            .skip(panel_cols_n - 1)
            .step_by(panel_cols_n)
            .map(|g| {
                if spec.cell_x_axis { (g.ink.x2 - g.left_mark_overhang - plot_w).max(0.0) } else { g.raw_right_reach }
            })
            .fold(0.0, f64::max)
    };
    let probe_row_footer_overhang = (panel_w_guess + right_reach(&unanchored_probe, panel_w_guess)).ceil() - panel_w_guess;
    let probe = render_pass(panel_w_guess, panel_h_guess, probe_row_footer_overhang)?;

    // Real Vega's `gridLayout` (`grid.js`) feeds each cell's own REAL,
    // per-panel `bbox` (`item.bounds`, `boundFull`) into row spacing —
    // never a single canonicalized value substituted for every row: a
    // `multiples.scale: "shared"` facet's panels usually carry the same
    // ladder, but which bar within EACH panel touches the domain max
    // (and so which panel's own ink reaches furthest) can still differ
    // panel to panel, and an independent-scale facet's panels have no
    // shared ladder to begin with. Defined here, early, rather than at
    // its own former call site below: `margin_top`/`probe_margin_top`
    // (just below) need this SAME grid union too, to read the topmost
    // row's own upward-reaching ink from every column, not just column 0.
    // VL compiles a rows-only facet with independent scales to `align: none`.
    let align_none = spec.cell_x_axis || (spec.own_value_axes && panel_cols_n == 1);
    let tracks = Tracks { rows: panel_rows_n, cols: panel_cols_n, missing };
    let probe_placed = Placed::new(tracks, probe.iter().map(PanelGeometry::ink_box), (panel_w_guess, panel_h_guess), align_none);
    let (probe_offsets, mut probe_bounds) = (&probe_placed.offsets, probe_placed.bounds);

// A facet header is a VL `title`-role mark under the
    // spec's shared "guide-label" text style — Vega's own hardwired
    // `guide-label` defaults, `fontSize: 10`/`fill: #000` (probed against
    // `fixtures/facet-panel-axis-title` and `fixtures/multiples/01-rows-
    // only`'s own reference SVGs); the font FAMILY is the caller's own
    // `header_font_family` (the theme's base `font_sans` cascade, NOT
    // either channel axis' own — see each caller's own doc comment).
    let header_font_family = spec.header_font_family;
    // Row headers (once per ROW) and column headers (once per COLUMN) are
    // independent bands — probe-verified against `03-grid`'s own reference
    // SVG.
    let header_labels = |axis_idx: Option<usize>, expected: usize| -> Result<Vec<String>, Diagnostic> {
        let Some(idx) = axis_idx else { return Ok(Vec::new()) };
        let values = ::bind::multiples::axis_header_values(&spec.axes[idx], idx, spec.panels);
        if values.len() != expected {
            return Err(format!(
                "{}: multiples axis {:?} has {} populated values for a {expected}-track grid",
                spec.family,
                spec.axes[idx].field,
                values.len()
            )
            .into());
        }
        Ok(values.into_iter().map(facet_value_label).collect())
    };
    let row_labels = header_labels(spec.row_axis_idx, panel_rows_n)?;
    let row_label_widths: Vec<f64> = row_labels
        .iter()
        .map(|l| fonts.shaped_width(l, measure::Typeface::plain(header_font_family), HEADER_FONT_SIZE))
        .collect::<Result<Vec<f64>, String>>()
        .map_err(|e| format!("{}: {e}", spec.family))?;
    let max_row_label_w = row_label_widths.iter().copied().fold(0.0_f64, f64::max);

    let col_labels = header_labels(spec.col_axis_idx, panel_cols_n)?;
    // The column-header band's own reach above y=0 — one of the two terms
    // `margin_top` below unions against the topmost row's own value-axis
    // overhang (`ViewLayout.js:72-82`: `RowFooter`/`RowHeader`/`ColHeader`/
    // `ColFooter`/a `ScopeRole` cell all union into the SAME `xBounds`/
    // `yBounds`, never a per-role sum).
    let header_band = if spec.col_axis_idx.is_some() { COLUMN_HEADER_BAND_HEIGHT } else { 0.0 };

    let pad_l = at.padding.left;
    let pad_r = at.padding.right;
    let pad_t = at.padding.top;
    let pad_b = at.padding.bottom;

    // Real Vega's `viewSizeLayout` (`ViewLayout.js:165`) reserves the
    // composite's own outer top margin as `ceil(-viewBounds.y1)`, where
    // `viewBounds` UNIONS every row-header/row-footer/column-header/
    // column-footer role's own bounds — and every `ScopeRole` cell's own
    // ink too (`layoutGroup`, `ViewLayout.js:48-84`) — never sums them: a
    // column facet's header band and the topmost row's own value-axis
    // overhang share the SAME origin (both reach upward from local `y=0`),
    // so the true reserve is whichever term reaches FURTHER, not their
    // total. Real Vega repeats the value axis (`row_footer`/`row_header`)
    // once per row, but only the TOPMOST row's own copy sits unshifted at
    // `y=0`, so only ITS topmost tick label's own overhang can contribute
    // the axis side of that union (`PanelGeometry.top_axis_overhang`'s own
    // doc comment carries the scenegraph evidence). On a `multiples.scale:
    // "shared"` facet, every panel's value axis has the identical ladder,
    // so `probe[0]`'s own measurement is correct for whichever row
    // actually lands on top — for THIS
    // (naive-height) probe pass only; the topmost tick's own y-position
    // scales with panel height whenever it sits below the domain max (the
    // common baked-headroom case), so the height-correction probe below
    // must use this naive-height reading (the naive-height
    // scenegraph probe) while the REAL final canvas/paint
    // re-measures it at the corrected `child_height` instead (below,
    // after `final_panels` — never this same `probe[0]` value, which
    // would carry the wrong height's own tick position). `probe_bounds.
    // y1` folds in the WHOLE topmost row's own CELL ink — every column's
    // own mark bounds (`bar_ink`), unioned by `grid_layout` above, not
    // just column 0's — the SAME union, never a second, separately-
    // computed term: reading it here is the ONLY place that ink is
    // counted toward the composite's own top margin.
    // A rotated value-axis title is centered on each row's plot, so one longer than the plot
    // reaches above the first row and grows the view's top margin past the column headers it
    // shares that space with; the footer absorbs its reach below the last row. A title the
    // composer's row axis paints starts inside the panel's own top margin.
    let row_title_w = match row_axis {
        Some(axis) if !axis.title.is_empty() => crate::chrome::axis_style::widest_title_line(axis.title_style, axis.title, fonts)?,
        _ => 0.0,
    };
    let panel_title_w = probe.last().map_or(0.0, |g| g.value_title_w);
    let overshoot = |title_w: f64, plot_h: f64| ((title_w - plot_h) / 2.0).max(0.0).ceil();
    let title_top = |plot_h: f64, plot_top: f64| overshoot(panel_title_w, plot_h).max(overshoot(row_title_w, plot_h) - plot_top);
    // A top x axis hangs in the `column-header` role above the first row, reserving nothing
    // below the grid; how far it reaches above the plot is measured off a painted axis.
    let top_axis = spec.axis_facts.x_top && !spec.cell_x_axis;
    let top_reach_at = |plot_w: f64| -> Result<f64, String> {
        if !top_axis {
            return Ok(0.0);
        }
        let axis = &probe.last().expect("panels is non-empty (checked by the caller)").axis;
        let painted = axis.nodes(spec.x_style, 0.0, plot_w, (-axis.top_offset(), -axis.top_offset()), fonts)?;
        Ok((AXIS_TRANSLATE - axis_reach(&painted).1).max(probe[0].axis.rotated_footer_reach(plot_w, fonts)?.unwrap_or(0.0)))
    };
    let probe_top_reach = top_reach_at(panel_w_guess)?;
    let probe_ink_top = |y1: f64| if top_axis { y1.min(-probe_top_reach) } else { y1 };
    let probe_stack = stack_chrome_above(
        (header_band + (-probe_ink_top(probe_bounds.y1) - probe[0].plot_top).max(0.0)).max(title_top(panel_h_guess, probe[0].plot_top)).max(probe[0].top_axis_overhang - probe[0].plot_top),
        chrome,
        panel_h_guess,
    );
    let probe_margin_top = probe_stack.margin_top;
    // `axis_y.mirror`'s ghost copy: `packages/vega-view-transforms`'
    // axis-label encoder positions BOTH the primary and the ghost's own
    // anchor at `sign*(tickSize + labelPadding)`, identical config on both
    // edges — see `docs/laws-shared.md`'s facet ledger for the probe
    // evidence this reserve formula is built from. `label_padding` is
    // `probe[0].val_gutter` — the SAME `gutter_of` call a single-chart
    // right-axis fit arm already makes, never a reconstruction from
    // `widest_val_tick_label_width` (the PAINT font's widest DRAWN label, a
    // different quantity, correct only for the ghost's own OUTWARD ink
    // below).
    // The labels drawn at a pass's own height: a log ladder's overlap thinning
    // drops rungs as the panel shrinks, so the left edge is re-derived from the
    // final pass's labels (`left_edges`, below) once it renders.
    let above = spec.axis_facts.y_labels_above;
    // A left ghost starts its above-gridline labels at the outer edge; a left axis does only when authored `align: left`, else it ends them where its beside labels end.
    let left_starts = above && (!spec.left_primary || spec.axis_facts.y_labels_start_outer);
    let slides = |style: &GhostStyle, labels: &[(&str, f64)]| -> Result<Vec<f64>, String> {
        let (texts, gaps): (Vec<&str>, Vec<f64>) = labels.iter().copied().unzip();
        crate::text_ink::decimal_shifts(&texts, &gaps, &context.number_locale.locale, |part| fonts.shaped_width(part, measure::Typeface { family: &style.val_family, features: &style.val_features }, style.val_font_size))
    };
    // The widest of a ghost column's labels, each past its slide where the column starts at its x.
    let reach = |style: &GhostStyle, labels: &[(&str, f64)], starts: bool| -> Result<f64, String> {
        let slid = if starts { slides(style, labels)? } else { vec![0.0; labels.len()] };
        labels.iter().zip(slid).try_fold(0.0_f64, |acc, (&(label, gap), slide)| fonts.shaped_width(label, measure::Typeface { family: &style.val_family, features: &style.val_features }, style.val_font_size).map(|w| acc.max(w + gap + slide)))
    };
    let widest_of = |g: &PanelGeometry<A>| -> Result<f64, String> {
        match &g.mirror_style {
            Some(style) if ghost_left => reach(style, &ghost_texts(g), left_starts),
            _ => Ok(g.widest_val_tick_label_width),
        }
    };
    let label_padding = probe[0].val_gutter;
    let primary_reserve = probe[0].val_tick_size + label_padding;

    // `left_mark_overhang` (`m.left`) is the cell's own ink overhang past
    // its LEFT edge — a real Vega `row_header` shifts by exactly this much
    // (`layoutHeaders`'s real algorithm, unported here; this is the
    // closed-form reduction). On bar's own band x-scale this is the flat
    // 2px crisp-stroke allowance the ORIGINAL `HEADER_ROW_OFFSET` constant
    // named (every bar rung measures `m.left == 2.0` — the SAME crisp
    // overhang `CELL_INK_OVERFLOW`/`HEADER_ROW_OFFSET` already assumed as
    // a flat guess); a line/area point scale with `axis_x.scale.padding: 0`
    // and a nonzero mark reach measures a real, larger value instead — one
    // law, not a family-specific flat constant. This reserve depends only
    // on the shared band x-scale (never the per-panel value domain), so
    // it is uniform across every panel regardless of `multiples.scale`,
    // and `probe[0]`'s own measurement stands for the composite.
    // The widest left ink over the column-0 panels: each row's plot sits at
    // the shared origin, so the row header clears the widest of them.
    let widest_left_ink = |panels: &[PanelGeometry<A>]| -> f64 {
        (0..panel_rows_n)
            .filter_map(|row_i| (row_i * panel_cols_n).checked_sub(missing))
            .filter_map(|panel_i| panels.get(panel_i))
            .map(|g| g.left_mark_overhang)
            .fold(0.0_f64, f64::max)
    };
    // A log ladder's labels thin as the plot resizes, so the final pass re-reads it.
    let left_mark_overhang = std::cell::Cell::new(widest_left_ink(&probe));
    // See `PanelGeometry.raw_right_reach`'s own doc comment — the UNCEILED
    // twin of `left_mark_overhang`, read the same way (uniform across
    // every panel for the same band-x-scale reason, so `probe[0]`'s own
    // measurement stands for the composite).
    let raw_right_reach = right_reach(&probe, panel_w_guess);
    // A row facet's own row-header role holds the row's own facet-value
    // title (e.g. "East"/"West"), the ghost axis when mirrored, and
    // `left_mark_overhang` — every panel's own plot-origin gap from its
    // canvas edge (`canvas_x`'s own doc comment) — as ADDITIVE sibling bands:
    // `[title][HEADER_TITLE_OFFSET][ghost][left_mark_overhang][cell]`,
    // never overlapping. `left_mark_overhang` is present EITHER WAY —
    // mirrored or not — since it reserves room for the cell's own ink, a
    // fact independent of whether a ghost sits beside it; the pre-fix
    // formula dropped it whenever mirrored (`ghost_reserve` replacing it
    // outright, not adding to it), landing the ghost/header/footer
    // `left_mark_overhang` too close to the cell — probed on `fixtures/
    // multiples/02-columns-only`/`03-grid` (both mirrored): 1.73px per
    // panel, matching `left_mark_overhang`'s own measured value (2.0) to
    // within the accepted font-measurement epsilon.
    // The view's left margin is `ceil(-viewBounds.x1)` (`viewSizeLayout`,
    // `ViewLayout.js:163`), where `viewBounds` UNIONS every role's bounds
    // (`layoutGroup`, `ViewLayout.js:72-82`) — never sums them: the row header
    // band (title, ghost axis and `left_mark_overhang`, additive siblings) and the
    // shared x axis's leftmost label (`column-footer`) both reach left from the
    // same origin, so the margin is whichever reaches further. A columns-only
    // facet has no row title; its band alone can be narrower than the first
    // footer label's half width. The shared x is uniform across panels, so
    // `probe[0]` stands for the composite.
    let footer_left_reach = probe[0].axis.label_left_reach(panel_w_guess, fonts)?;
    // The frame's leftmost ink in frame coordinates: a title anchors here, and
    // its own text can be the widest thing in the view (`viewSizeLayout`'s
    // `right`).
    // A side legend sits `legend::OFFSET` outside the view's bounds
    // (`layout/legend.js`), widening the view on its own side.
    let side_w = |edge: LegendOrient| -> f64 {
        chrome
            .into_iter()
            .flat_map(|c| c.legends.iter())
            .filter(|l| l.edge == edge)
            .map(|l| crate::plot::legend::OFFSET + (l.width)(panel_w_guess, panel_h_guess).ceil())
            .fold(0.0, f64::max)
    };
    let left_legend_w = side_w(LegendOrient::Left);
    let right_legend_w = side_w(LegendOrient::Right);
    let corner_left = [LegendOrient::TopRight, LegendOrient::BottomRight]
        .into_iter()
        .filter_map(|edge| chrome.filter(|c| c.legends.iter().any(|l| l.edge == edge)).map(|c| (c, edge)))
        .map(|(c, edge)| -far_corner(c.stack(edge, panel_w_guess, panel_h_guess).1 .0))
        .fold(0.0, f64::max);
    let left_edges = |widest: f64, geom: &PanelGeometry<A>| -> LeftEdges {
        let title_band = spec.left_title.map_or(0.0, |(text, style)| crate::chrome::axis_title::y_title_extra(style, text));
        let ghost_reserve = if ghost_left { primary_reserve + widest + title_band } else { row_axis.map_or(0.0, |a| geom.row_axis_placed(a).0) };
        let row_header_offset = ghost_reserve + left_mark_overhang.get();
        let frame_left_extent = if spec.row_axis_idx.is_some() {
            HEADER_TITLE_OFFSET + max_row_label_w + row_header_offset
        } else {
            row_header_offset
        }
        .max(footer_left_reach);
        let view_left = (frame_left_extent + left_legend_w).max(corner_left);
        let margin_left = view_left.ceil();
        LeftEdges { row_header_offset, view_left, margin_left, frame_origin_x: pad_l + margin_left }
    };
    let left = std::cell::Cell::new(left_edges(widest_of(&probe[0])?, &probe[0]));
    // A multi-column row's own axis gutter is NOT folded into any column's
    // own ink — it is reserved here instead, once, past the whole grid's
    // own ink, mirroring where real Vega's `row_footer` role actually sits.
    // A rows-only facet (`panel_cols_n == 1`) needs no such addition: the
    // fold already carries it inside `bounds`. Reads the measured
    // `axis_w_overhang`, the same ink the fold uses: the primary paints at
    // `val_tick_size + val_gutter` past the plot, exactly the `primary_reserve`
    // the ghost mirrors on the opposite edge.
    let composite_axis_reserve =
        if panel_cols_n > 1 && !spec.own_value_axes && !ghost_right { probe[0].axis_w_overhang - left_mark_overhang.get() } else { 0.0 };
    // A right legend also clears the x-ray scale the last column prints past the grid; the card's edge has its own law
    // (`Plot::laid`).
    let composite_axis_reserve = if right_legend_w > 0.0 && panel_cols_n > 1 && !spec.own_value_axes { probe.iter().map(|panel| panel.scale_reach).fold(composite_axis_reserve, f64::max) } else { composite_axis_reserve };
    // The view's right extent: the last column's cell, the shared axis's last label, and a left
    // axis's mirror hung off `row_footer`'s anchor, `ceil(cell x2)`.
    let ghost_right_reach = match &probe[0].mirror_style {
        Some(style) if ghost_right && !above => primary_reserve + 0.5 + reach(style, &tick_texts(&probe[0]), true)?.max(probe[0].widest_val_tick_label_width),
        _ if ghost_right => primary_reserve + 0.5 + probe[0].widest_val_tick_label_width,
        _ => 0.0,
    };
    let view_right = |bounds_x2: f64, offsets: &[(f64, f64)], plot_w: f64, row_footer_overhang: f64, axis: &A| -> f64 {
        let last_dx = offsets.iter().map(|o| o.0).fold(0.0, f64::max);
        let ghost_x2 = if ghost_right { last_dx + plot_w + row_footer_overhang + ghost_right_reach } else { 0.0 };
        bounds_x2.max(last_dx + plot_w + axis.label_right_reach()).max(ghost_x2)
    };
    probe_bounds.x2 = view_right(probe_bounds.x2, probe_offsets, panel_w_guess, probe_row_footer_overhang, &probe[0].axis);
    // The view is as wide as the widest of the grid, the legend and the
    // title (`viewSizeLayout`'s `right` is the union of every role's bounds).
    let widen_for_chrome = |grid_canvas_w: f64, panel_w: f64| -> f64 {
        let grid_canvas_w = grid_canvas_w.ceil();
        match chrome {
            None => grid_canvas_w,
            Some(chrome) => {
                let title_right = chrome.title.as_ref().map_or(0.0, |t| (t.ink.width - left.get().view_left).ceil());
                let legend_right = [
                    (LegendOrient::Top, 0.0),
                    (LegendOrient::Bottom, 0.0),
                    (LegendOrient::TopLeft, crate::plot::legend::OFFSET),
                    (LegendOrient::BottomLeft, crate::plot::legend::OFFSET),
                ]
                .into_iter()
                .filter(|(edge, _)| chrome.legends.iter().any(|l| l.edge == *edge))
                .map(|(edge, start)| (start + chrome.stack(edge, panel_w, panel_h_guess).1 .0).ceil())
                .fold(0.0, f64::max);
                grid_canvas_w.max(left.get().frame_origin_x + title_right.max(legend_right) + pad_r)
            }
        }
    };
    // The width law is the same single-pass overshoot correction
    // the height gets:
    // the probe render at the flat `facet_panel_width` guess measures the
    // composite's real width, and the overshoot past the card comes off
    // every column evenly. The flat guess budgets a fixed chrome gutter; the
    // marks' own reach, a tilted axis or a wide title paint past it.
    let panel_w = {
        let probed_canvas_w = widen_for_chrome(
            pad_l + left.get().margin_left - left_mark_overhang.get()
                + (probe_bounds.x2 - probe_bounds.x1 + composite_axis_reserve)
                + right_legend_w
                + pad_r,
            panel_w_guess,
        );
        // The correction shrinks the width the spec declared; a panel whose
        // declared width was zero (or absent) has nothing to shrink and keeps
        // the default one.
        let declared = budget::facet_panel_width(at.width, panel_cols_n, has_mirror, spec.extra_axis_px);
        if at.width > 0.0 && declared > 0.0 {
            correct_facet_child_extent(declared, probed_canvas_w, at.width, panel_cols_n)
        } else {
            panel_w_guess
        }
    };

    // How far below its own `plot_bottom` the shared footer axis paints
    // (tick + label + title) — measured from a real render rather than
    // re-deriving Vega's own ink formula a second time; `canvas_h` must
    // reserve this or the footer's own labels paint past the declared card
    // height.
    let footer_probe = if spec.cell_x_axis {
        Vec::new()
    } else {
        probe.last().expect("panels is non-empty (checked by the caller)").axis.nodes(spec.x_style, 0.0, panel_w, (0.0, 0.0), fonts)?
    };
    // `axis_reach` reads the label text's own baseline, which is its "top"-anchored BASELINE, not
    // the bottom of its own glyph box —
    // `crate::text_ink::text_ink`'s box law puts that box's own bottom edge
    // `fs - round(0.8*fs)` past the baseline (see `docs/laws-shared.md`'s
    // facet ledger for the live scenegraph probe this correction is built
    // from).
    // Without labels the axis bounds end at the tick rule's own stroke edge.
    let label_descent = match spec.axis_facts.x_labels {
        XLabels::Hidden { tick_width } => tick_width / 2.0,
        XLabels::Shown { size } => size - (0.8 * size).round(),
    };
    // The axis group is drawn `AXIS_TRANSLATE` past its layout position, but its
    // bounds are translated by `x`/`y` alone (`vega-view-transforms/src/layout/
    // axis.js:77`), so the measured reach drops that half pixel for every arm.
    let footer_reach = if spec.cell_x_axis || top_axis {
        0.0
    } else {
        (axis_reach(&footer_probe).0 + label_descent - AXIS_TRANSLATE)
            .max(probe[0].axis.rotated_footer_reach(panel_w, fonts)?.unwrap_or(0.0))
    };
    let top_axis_reach = top_reach_at(panel_w)?;
    // The cell ink above a plot, widened by the top axis's reach.
    let ink_top = |y1: f64| if top_axis { y1.min(-top_axis_reach) } else { y1 };
    // With the x axis above, nothing lies below the grid but the shared value axis's lowest label,
    // which hangs past the last row's plot (`row_footer` bounds union into the view).
    let value_label_overflow = |g: &PanelGeometry<A>, last_row_dy: f64, base: f64| -> f64 {
        let fs = spec.axis_facts.y_label_size;
        let hang = g.val_ticks.iter().map(|(y, _)| crate::text_ink::text_ink(0.0, y - g.plot_top, 0.0, fs, "right", "alphabetic").y2).fold(0.0_f64, f64::max);
        if top_axis { (last_row_dy + hang - AXIS_TRANSLATE - base).max(0.0).ceil() } else { 0.0 }
    };

    // Vega's own view-level `autosize: {type: "pad"}` arithmetic
    // (`vega_fit::pad_plot`'s law, ported here for the facet composite):
    // canvas = padding + ink margins + declared content, on both axes.
    // `margin_top` is an explicit parameter, not a captured variable: this
    // formula must be evaluated at TWO different `margin_top` values (the
    // naive-height probe's own union, then the corrected final height's
    // own union, below) — a captured `margin_top` would need interior
    // mutability or re-definition for no benefit over just passing the
    // value the caller already has in hand. The content's own left edge is
    // `canvas_x(0)` (below) — the SAME point the splice uses, `left_mark_
    // overhang` left of `margin_left` — never `margin_left` itself:
    // `margin_left` already reserves `left_mark_overhang` for the row-
    // header column (`row_header_offset`), and `content_w` (`bounds.x2 -
    // bounds.x1` of cells whose own `ink` starts at the panel-canvas
    // frame's `pad_l == 0`, i.e. `left_mark_overhang` left of the plot)
    // carries that same term a second time — reserving it under BOTH names
    // widened every rows-only canvas by exactly `left_mark_overhang` (03:
    // 597 vs the reference's 595; 02: 564 vs 561, the extra pixel there the
    // ledger's own pre-existing font-measurement epsilon).
    // The shared footer sits at `ceil` of the last row's ink bottom
    // (`grid.js:13`'s `agg`), so its own reach starts from a whole pixel.
    let footer_bottom = |y2: f64| if footer_reach > 0.0 { y2.ceil() } else { y2 };
    // The view stretches down to the lowest legend.
    let legend_bottom = |panel_h: f64, frame_top: f64, y2: f64| -> f64 {
        chrome.map_or(0.0, |c| {
            [
                LegendOrient::Left,
                LegendOrient::Right,
                LegendOrient::Bottom,
                LegendOrient::TopLeft,
                LegendOrient::TopRight,
            ]
            .into_iter()
            .filter(|&edge| c.legends.iter().any(|l| l.edge == edge))
            .map(|edge| {
                let height = c.stack(edge, panel_w_guess, panel_h).1 .1;
                match edge {
                    LegendOrient::Bottom => y2.ceil() + crate::plot::legend::OFFSET + height,
                    LegendOrient::TopLeft | LegendOrient::TopRight => crate::plot::legend::OFFSET + height,
                    _ => height - frame_top,
                }
            })
            .fold(0.0, f64::max)
        })
    };
    let canvas_for = |content_w: f64, content_h: f64, margin_top: f64, legend_bottom: f64| -> (f64, f64) {
        (
            pad_l + left.get().margin_left - left_mark_overhang.get() + content_w + right_legend_w + pad_r,
            pad_t + margin_top + content_h.max(legend_bottom) + pad_b,
        )
    };
    // A panel's own SVG canvas starts `left_mark_overhang` LEFT of its own
    // plot — `render_pass`'s per-panel callee bakes that margin in (`pad:
    // None`, so the panel's own internal `plot_left == m.left`), the same
    // way a real Vega cell group's origin sits at the PLOT'S OWN origin
    // while its ink (`GridCell.bounds`) extends `m.left` further left —
    // `layoutHeaders` (`grid.js`) places `row_header` at that ink edge
    // (`bounds.x1`), never at the group's own declared `x`. `canvas_x`
    // returns that CANVAS edge, not the plot origin: correct for the
    // splice (a panel's own content already carries its `m.left` as an
    // inner translate) and for the mirror ghost's own anchor (real Vega's
    // `row_header` sits at exactly this ink edge too) — but the SHARED
    // x-axis footer and the column-header center are real Vega roles that
    // sit at the CELL's own declared origin, `left_mark_overhang` to the
    // RIGHT of the canvas edge (`layoutHeaders` places `column_footer`/the
    // header band at the cell's own `x`, never its ink's left overhang) —
    // each call site below adds `left_mark_overhang` back for those two
    // roles. Splicing a panel's own canvas at the RAW grid offset `dx`
    // (this composer's previous law) put the canvas's own left edge — not
    // its plot origin — at the cell's declared x, so every panel's own
    // plot painted `left_mark_overhang` too far right: probed on
    // `fixtures/multiples/06-line-rows` (a line point scale's own `left_
    // mark_overhang` reaches 7px, `axis_x.scale.padding: 0` plus a nonzero
    // stroke), the shared x axis's Jan gridline landed at 64.5 against the
    // reference's 57.5 — every x label 7px right of the point/gridline it
    // names. `header_right_edge` needs no matching
    // change, since it reads no `dx` (a row header's own reserve is already a
    // fixed offset from `pad_l`, independent of any panel).
    // `layoutHeaders`'s own `column-footer` law (`grid.js`'s `trellisLayout`
    // → `layoutHeaders(..., agg=max, isX=1, bound=boundFull, bf='y2',
    // start=cells-ncols, stride=1, ...)`): EVERY column-footer instance
    // shares ONE y (`y = init`, computed once, before the per-header loop
    // ever runs) — the `agg` callback IS `Math.ceil(Math.max(a, b))`
    // (`grid.js:13`'s own `max` definition, the callback `layoutHeaders`
    // passes for every column-footer pass, `grid.js:268`), so this is
    // `ceil` of the MAX of `bounds.y2` across every cell in the LAST row,
    // never panel 0's, and never a per-column value despite a footer
    // painting once per column. Probed live against `fixtures/multiples/
    // 06-line-rows`'s own compiled spec (`vega@6.2.0`, `node_modules/
    // vega-view-transforms/src/layout/grid.js` read directly, not
    // decompiled): `column-footer`'s own computed `y` matches `ceil` of
    // the rows-only case's single last-row cell exactly (`groups[1].
    // bounds.y2`).

    // The facet child-height law is NOT a closed-form
    // subtraction:
    // (`crate::facet::compose::correct_facet_child_extent`) compiles the naive
    // per-panel height (`panel_h_guess`), probes ONE real render for the
    // composite's own actual total ink, then divides the overshoot evenly
    // across every row before the real, corrected render — the SAME
    // "measure real ink, then correct" shape `panel_w` above already gets
    // from `axis_w_overhang`, just applied to the WHOLE composite instead
    // of one named term. `probe` (rendered at `panel_h_guess`, before this
    // correction) already IS that naive-height first pass; folding its own
    // panels through the SAME grid math the real render below uses gives
    // this composite's own real total height at the naive guess, exactly
    // what the scenegraph probe reads off `probe["height"]`.
    //
    // `probe_bounds` (computed early, above) mirrors the real render's own
    // `cells`/`bounds` below — identical math, fed the naive-height probe
    // panels instead of the corrected-height final ones: a
    // probe pass, then the real pass, rather than a
    // second, hand-derived formula.
    let probe_last_dy = probe_offsets[tracks.last_row_start()].1;
    let probe_cell_bottom = footer_bottom(probe_bounds.y2 + probe[0].plot_top) + footer_reach;
    let probe_ink_bottom = probe_cell_bottom + value_label_overflow(&probe[0], probe_last_dy, probe_cell_bottom - probe[0].plot_top);
    let (_, probed_canvas_h) = canvas_for(
        probe_bounds.x2 - probe_bounds.x1 + composite_axis_reserve,
        probe_ink_bottom - (probe_ink_top(probe_bounds.y1) + probe[0].plot_top).max(0.0),
        probe_margin_top,
        legend_bottom(panel_h_guess, probe_stack.frame_top, probe_ink_bottom),
    );
// The probe height (`probe["height"]`, `vlc.
    // vegalite_to_scenegraph`) is Vega's own integer VIEW height —
    // `viewSizeLayout`'s `top`/`bottom` (and `left`/`right`) are each
    // `Math.ceil`'d before `viewHeight = height + top + bottom` sums them
    // (`ViewLayout.js:165,200`), so the whole sum is already integral by
    // construction. `canvas_for` above sums un-ceiled `content_h`/
    // `margin_top`/padding terms, so this composer must ceil the SUM once
    // here to reproduce that same integer quantity, mirroring the `.ceil()`
    // the real final canvas already applies below.
    let child_height = if at.height > 0.0 {
        correct_facet_child_extent(panel_h_guess, probed_canvas_h.ceil(), at.height, panel_rows_n)
    } else {
        panel_h_guess
    };

    // `row_footer`'s own `ceil(cell x2)` anchor (`grid.js:262`, `:13`)
    // applies at every column count — `layoutHeaders`'s `start = ncols-1,
    // stride = ncols` reaches the LAST column of every row, not just a
    // rows-only facet's sole column — so this is never gated on
    // `panel_cols_n`. The last column's own grid offset (`dx`) never
    // enters the `ceil`: `grid_layout`'s own `align: "all"` law builds
    // every non-first column's `dx` from already-integer terms alone
    // (`grid.js:13`'s `x_max = max(bounds.x2.ceil())` and `offset_value`,
    // both ceiled; `opt.padding`, a whole-number constant), so `ceil(dx +
    // panel_w + raw_right_reach) == dx + ceil(panel_w + raw_right_reach)`
    // for every column, and the `dx` term cancels out of the overhang this
    // composer actually needs (the anchor's reach PAST `plot_w`, not the
    // anchor's own absolute position). A multi-column facet's
    // `composite_axis_reserve` only widens the canvas for this reach — it
    // never moves the anchor itself, so both still need the SAME ceil
    // here. `raw_right_reach`, never `left_mark_overhang`: real Vega ceils
    // the cell's own RAW `bounds.x2` once (`grid.js:13`'s `agg`), and
    // `left_mark_overhang` is already a ceiled reach (`vega_fit::pad_
    // plot`'s own `(-b.x1).ceil()`) — ceiling it a second time only agrees
    // with the real law when the raw reach is itself integral (see
    // `PanelGeometry.raw_right_reach`'s own doc comment).
    let row_footer_overhang = (panel_w + raw_right_reach).ceil() - panel_w;
    let final_panels = render_pass(panel_w, child_height, row_footer_overhang)?;
    left_mark_overhang.set(widest_left_ink(&final_panels));
    left.set(left_edges(widest_of(&final_panels[0])?, &final_panels[0]));
    let top0 = final_panels[0].plot_top;
    let placed = Placed::new(tracks, final_panels.iter().map(PanelGeometry::ink_box), (panel_w, child_height), align_none);
    let (offsets, mut bounds) = (&placed.offsets, placed.bounds);
    bounds.x2 = view_right(bounds.x2, offsets, panel_w, row_footer_overhang, &final_panels[0].axis);
    // The topmost tick's own y-position scales with panel height whenever
    // it sits below the domain max, so the SAME `probe[0]` reading above
    // (measured at the naive `panel_h_guess`) is the WRONG term for the
    // real, corrected-height render — Vega's real render
    // re-lays-out fresh at `child_height` and its own top margin reflects
    // THAT height, never the probe pass's. Re-measured here, off `bounds`
    // (the grid union at the real, corrected `child_height`), for the
    // final canvas, every panel's own `dy` translate, and the footer/
    // ghost paint below — all of which read `margin_top` from this point
    // on, never `probe_margin_top`. `bounds.y1` re-measures the SAME
    // topmost-row cell-ink union `probe_margin_top` folds in above.
    let chrome_stack = stack_chrome_above(
        (header_band + (-ink_top(bounds.y1) - top0).max(0.0)).max(title_top(child_height, top0)).max(final_panels[0].top_axis_overhang - top0),
        chrome,
        child_height,
    );
    let margin_top = chrome_stack.margin_top;
    let frame = Frame { pad_l, pad_t, margin_left: left.get().margin_left, margin_top, top0, panel_w, panel_h: child_height, row_header_offset: left.get().row_header_offset };
    let plot_x = |dx: f64| frame.plot_x(dx);
    let canvas_x = |dx: f64, g: &PanelGeometry<A>| frame.canvas_x(dx, g.left_mark_overhang);
    let canvas_y = |dy: f64, g: &PanelGeometry<A>| frame.canvas_y(dy, g.plot_top);
    let cell_bottom = (footer_bottom(bounds.y2 + top0) + footer_reach).max(bounds.y2 + top0 + overshoot(row_title_w.max(panel_title_w), child_height));
    let ink_bottom = cell_bottom + value_label_overflow(&final_panels[0], offsets[tracks.last_row_start()].1, cell_bottom - top0);
    let (canvas_w, canvas_h) = canvas_for(
        bounds.x2 - bounds.x1 + composite_axis_reserve,
        ink_bottom - (ink_top(bounds.y1) + top0).max(0.0),
        margin_top,
        legend_bottom(child_height, chrome_stack.frame_top, ink_bottom),
    );
    // A side legend anchors to the grid, not to a canvas a wide title widened.
    let grid_canvas_w = canvas_w;
    let canvas_w = widen_for_chrome(canvas_w, panel_w);
    let canvas_h = canvas_h.ceil();

    let mut body: Vec<Node> = Vec::new();
    // A column header centers horizontally on its own column's declared
    // `panel_w` and top-anchors to `[pad_t + margin_top -
    // COLUMN_HEADER_BAND_HEIGHT, pad_t + margin_top]` (`baseline_shift
    // ("top", ...)`), never centered in its own `COLUMN_HEADER_BAND_HEIGHT`
    // band the way a row header centers on `child_height`. When the header
    // band wins the union (`margin_top == COLUMN_HEADER_BAND_HEIGHT`, the
    // common case) that anchor reduces to `pad_t`, flush to the padded
    // canvas edge; when a large value-axis label font makes the axis
    // overhang win instead, Vega's own header group rides the view origin
    // down with the panels rather than staying pinned at `pad_t`.
    if spec.col_axis_idx.is_some() {
        // The header band sits above the first row's topmost cell ink
        // (`layoutHeaders`), which may reach above its plot.
        let first_row_top = ink_top(placed.first_row_top(tracks));
        for col_i in 0..panel_cols_n {
            let at = frame.column_header_at(offsets[col_i].0, first_row_top);
            body.push(header_node(fonts, &col_labels[col_i], at, "middle", header_font_family)?);
        }
    }
    // `axis_y.mirror`'s ghost copy (rows-only, columns-only, or a full
    // grid): the SAME `(y, label)` pairs the primary axis painted, at the
    // LEFT edge of column 0 in each row, sign-flipped the way a single-
    // chart's own ghost mirrors. The ANCHOR sits at `primary_reserve` from
    // the cell's own left edge, `end` then carries the text outward by
    // `widest` on top of that (already how `ghost_reserve` was derived).
    // The paint itself reads the SAME resolved style the primary painted
    // with, carried on `PanelGeometry`, rather than a second, independent
    // read of the axis style.
    // Every shared axis paints after the cells, over every panel's marks.
    let mut shared_axes = Vec::new();
    if ghost_left {
        for row_i in 0..panel_rows_n {
            let slot = row_i * panel_cols_n;
            let (dx, dy) = offsets[slot];
            // An empty leading slot borrows panel 0's geometry: sound while the x scale and the mirror ghost are shared by every panel.
            let geom = &final_panels[slot.saturating_sub(missing)];
            let ghost_x = canvas_x(dx, geom) + AXIS_TRANSLATE - primary_reserve;
            let style = geom
                .mirror_style
                .as_ref()
                .expect("has_mirror: true requires every panel to supply its own mirror_style");
            let outer_x = ghost_x - widest_of(geom)?;
            let (anchor, label_x) = if left_starts { ("start", outer_x) } else { ("end", ghost_x) };
            let ys: Vec<f64> = geom.val_ticks.iter().map(|(abs_y, _)| canvas_y(dy, geom) + abs_y).collect();
            let rows = ghost_rows(ys.iter().copied(), style.val_font_size);
            let texts = ghost_texts(geom);
            let slid = if left_starts { slides(style, &texts)? } else { vec![0.0; texts.len()] };
            let mut ink: Vec<Node> = ys
                .iter()
                .zip(&rows)
                .zip(texts)
                .zip(slid)
                .enumerate()
                .map(|(at, (((&y, &row), label), slide))| geom.value_label(at, ghost_label(fonts, style, anchor, (label_x + slide, ghost_label_y(above, row, y, style)), label)?))
                .collect::<Result<_, String>>()?;
            if above {
                body.push(ghost_gridlines(spec.axis_facts.y_grid, &rows, plot_x(dx) + 0.5, outer_x)?);
            } else {
                ink.extend(crate::chrome::axis_ticks::value_ticks(
                    spec.axis_facts.y_ticks,
                    geom.val_tick_marks.iter().map(|mark_y| canvas_y(dy, geom) + mark_y),
                    canvas_x(dx, geom) + 0.5,
                    -1.0,
                    geom.val_tick_size,
                    &[],
                )?);
            }
            if let Some((text, title_style)) = spec.left_title {
                ink.extend(crate::chrome::axis_title::axis_title_rotated(
                    fonts,
                    text,
                    title_style,
                    outer_x,
                    canvas_y(dy, geom) + geom.plot_top + child_height / 2.0,
                    -1.0,
                    None,
                )?);
            }
            shared_axes.extend(copied_axis(style.caption.as_ref().map(|c| c.untitled.as_str()), (canvas_x(dx, geom) + 0.5, canvas_y(dy, geom)), ink));
        }
    }
    // A shared category axis: the labels of column 0's panel in every grid
    // row, anchored `label_anchor` at `label_x` from the cell's ink edge (`bounds.x1`).
    if let Some(axis) = row_axis {
        for row_i in 0..panel_rows_n {
            let slot = row_i * panel_cols_n;
            let (dx, dy) = offsets[slot];
            let geom = &final_panels[slot.saturating_sub(missing)];
            let style = geom
                .mirror_style
                .as_ref()
                .expect("a shared row axis requires every panel to supply its own label style");
            let mut ink: Vec<Node> = crate::chrome::axis_ticks::value_ticks(
                spec.axis_facts.y_ticks,
                geom.val_tick_marks.iter().map(|mark_y| canvas_y(dy, geom) + mark_y),
                canvas_x(dx, geom) + 0.5,
                -1.0,
                geom.val_tick_size,
                &[],
            )?;
            ink.extend(
                tick_texts(geom)
                    .into_iter()
                    .zip(&geom.val_label_ys)
                    .map(|(label, label_y)| ghost_label(fonts, style, axis.label_anchor, (canvas_x(dx, geom) + geom.row_axis_placed(axis).1, canvas_y(dy, geom) + label_y), label))
                    .collect::<Result<Vec<_>, _>>()?,
            );
            ink.extend(crate::chrome::axis_title::axis_title_rotated(
                fonts,
                axis.title,
                axis.title_style,
                canvas_x(dx, geom) + geom.row_axis_placed(axis).2,
                canvas_y(dy, geom) + geom.plot_top + child_height / 2.0,
                -1.0,
                None,
            )?);
            shared_axes.extend(copied_axis(style.caption.as_ref().map(|c| c.titled.as_str()), (canvas_x(dx, geom), canvas_y(dy, geom)), ink));
        }
    }
    // Real Vega's row-header LABEL centers on the row's own COMPILED
    // `child_height` signal — a declared quantity, NEVER an ink
    // measurement — while `Placed`'s own per-panel `ink.y2` is what
    // `GridCell` row-spacing correctly uses. The panels collect into the
    // facet's ONE `role-scope cell` group below, so a header run painted
    // here never lands among them: `chart_interactivity.js` reads every
    // child of that group as a panel.
    if spec.row_axis_idx.is_some() {
        for row_i in 0..panel_rows_n {
            let (_, dy) = offsets[row_i * panel_cols_n];
            let at = frame.row_header_at(dy, row_label_widths[row_i]);
            body.push(header_node(fonts, &row_labels[row_i], at, "start", header_font_family)?);
        }
    }
    let last_row_start = tracks.last_row_start();
    let footer_bottom = frame.plot_y(placed.footer_y(tracks));
    // The panel whose x axis stands over or under a column: what the crowding check measures is what gets drawn.
    let axis_of = |col_i: usize| {
        let slot = if top_axis { col_i } else { last_row_start + col_i };
        &final_panels[slot.saturating_sub(missing)].axis
    };
    // Neighboring columns' edge labels keep the gap one axis keeps between its own, row against row. They stay where
    // turning them would leave less room inside a panel than there is between the two.
    let ends = (0..panel_cols_n)
        .map(|col_i| if spec.cell_x_axis { Ok(None) } else { axis_of(col_i).end_labels(panel_w) })
        .collect::<Result<Vec<_>, String>>()?;
    let crowded: Vec<bool> = (1..panel_cols_n)
        .map(|right| {
            let (Some(before), Some(after)) = (&ends[right - 1], &ends[right]) else { return false };
            let gap = offsets[right].0 - offsets[right - 1].0 - panel_w;
            let between = before.last.hang.iter().zip(&after.first.hang).map(|(over, under)| gap - over - under).fold(f64::INFINITY, f64::min);
            between < before.min_gap && before.last.room >= between && after.first.room >= between
        })
        .collect();
    let flush = |col_i: usize| (col_i > 0 && crowded[col_i - 1], crowded.get(col_i).copied().unwrap_or(false));
    let footer_nodes = || -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        for col_i in 0..panel_cols_n {
            if spec.cell_x_axis {
                break;
            }
            if top_axis {
                let (dx, dy) = offsets[col_i];
                let axis = axis_of(col_i);
                let plot_top_y = frame.plot_y(dy);
                nodes.extend(axis.nodes_flushed(flush(col_i), spec.x_style, plot_x(dx), panel_w, (plot_top_y - axis.top_offset(), plot_top_y), fonts)?);
                continue;
            }
            let slot = last_row_start + col_i;
            let (dx, dy) = offsets[slot];
            let footer_left = plot_x(dx);
            // The footer hangs below the cell's ink; its ticks still start on the panel's own plot floor.
            let plot_floor = frame.plot_y(dy) + child_height;
            nodes.extend(axis_of(col_i).nodes_flushed(flush(col_i), spec.x_style, footer_left, panel_w, (footer_bottom, plot_floor), fonts)?);
        }
        Ok(nodes)
    };
    let mut cell = Vec::new();
    // With an x axis in every cell, the shared value axis (`row_footer`) leaves its panel here.
    let mut row_footers = Vec::new();
    for (i, geom) in final_panels.iter().enumerate() {
        let (dx, dy) = placed.panel_offset(i);
        let hoisted = geom.value_axis.as_ref().filter(|_| spec.cell_x_axis && !spec.y_axes_in_cells);
        let content = match hoisted {
            Some(axis) => {
                row_footers.push(
                    Node::group(Role::Axis, Attrs::new(), axis.axis.clone())
                        .translate(canvas_x(dx, geom) + axis.origin.0, canvas_y(dy, geom) + axis.origin.1),
                );
                axis.without.clone()
            }
            None => geom.content.clone(),
        };
        cell.push(Node::group(Role::Chrome, Attrs::new(), content).translate(canvas_x(dx, geom), canvas_y(dy, geom)));
    }
    let cell_label = display_text::language::tr("aria.container_group", None, &[])?;
    body.push(Node::group(
        Role::Chrome,
        Attrs::new()
            .set("class", "mark-group role-scope cell")
            .set("role", "graphics-object")
            .set("aria-roledescription", cell_label),
        cell,
    ));
    body.extend(row_footers);
    body.extend(shared_axes);
    // Vega draws a row's shared value axis (`row_footer`) whether or not the
    // row's last cell holds a panel. The grid's last slot always does: its
    // axis, when it paints one, is repainted at each row whose last slot is
    // empty.
    let last_geom = final_panels.last().expect("panels is non-empty (checked by the caller)");
    if let Some(axis) = last_geom.value_axis.as_ref().filter(|_| !spec.own_value_axes) {
        for row_i in (0..panel_rows_n).filter(|row_i| (row_i + 1) * panel_cols_n <= missing) {
            let (dx, dy) = offsets[row_i * panel_cols_n + panel_cols_n - 1];
            body.push(
                Node::group(Role::Axis, Attrs::new(), axis.axis.clone())
                    .translate(canvas_x(dx, last_geom) + axis.origin.0, canvas_y(dy, last_geom) + axis.origin.1),
            );
        }
    }

    // A left axis's mirror: the SAME labels at `row_footer`'s anchor, `ceil(cell x2)`, past the
    // last column of every row.
    if ghost_right {
        for row_i in 0..panel_rows_n {
            let slot = row_i * panel_cols_n + panel_cols_n - 1;
            let (dx, dy) = offsets[slot];
            let geom = &final_panels[slot.saturating_sub(missing)];
            let style = geom
                .mirror_style
                .as_ref()
                .expect("has_mirror: true requires every panel to supply its own mirror_style");
            let anchor_x = plot_x(dx) + panel_w + row_footer_overhang;
            let (anchor, label_x) = if above {
                ("end", anchor_x + 0.5 + primary_reserve + geom.widest_val_tick_label_width)
            } else {
                ("start", anchor_x + 0.5 + primary_reserve)
            };
            let ys: Vec<f64> = geom.val_ticks.iter().map(|(abs_y, _)| canvas_y(dy, geom) + abs_y).collect();
            let rows = ghost_rows(ys.iter().copied(), style.val_font_size);
            let texts = tick_texts(geom);
            let slid = if above { vec![0.0; texts.len()] } else { slides(style, &texts)? };
            let mut ink: Vec<Node> = ys
                .iter()
                .zip(&rows)
                .zip(texts)
                .zip(slid)
                .enumerate()
                .map(|(at, (((&y, &row), label), slide))| geom.value_label(at, ghost_label(fonts, style, anchor, (label_x + slide, ghost_label_y(above, row, y, style)), label)?))
                .collect::<Result<_, String>>()?;
            if above {
                body.push(ghost_gridlines(spec.axis_facts.y_grid, &rows, plot_x(dx) + panel_w + 0.5, label_x)?);
            } else {
                ink.extend(crate::chrome::axis_ticks::value_ticks(
                    spec.axis_facts.y_ticks,
                    geom.val_tick_marks.iter().map(|mark_y| canvas_y(dy, geom) + mark_y),
                    anchor_x + 0.5,
                    1.0,
                    geom.val_tick_size,
                    &[],
                )?);
            }
            body.extend(copied_axis(style.caption.as_ref().map(|c| c.untitled.as_str()), (anchor_x + 0.5, canvas_y(dy, geom)), ink));
        }
    }

    // The shared x-axis (`column_footer` in real Vega's own trellisLayout
    // — a role structurally separate from every row's own `cell`, never
    // squeezed into the last row's own canvas) is painted ONCE PER COLUMN,
    // all at the SAME y (`footer_y`'s own doc comment — `layoutHeaders`
    // computes this union once, before its own per-header loop runs), at
    // the CELL's own declared x (`canvas_x(dx) + left_mark_overhang`) — the
    // same plot-origin correction the column header above applies, never
    // the panel's own canvas edge `canvas_x` alone returns.
    body.extend(footer_nodes()?);

    if let Some(chrome) = chrome {
        let origin_y = pad_t + margin_top;
        let inset = Inset {
            top: chrome.title.as_ref().map_or(pad_t, |title| origin_y + chrome_stack.title_y + title.ink.ink_h),
            right: canvas_w - pad_r,
            bottom: canvas_h - pad_b,
        };
        let mut stacks: Vec<(LegendOrient, std::vec::IntoIter<f64>, (f64, f64))> = [
            LegendOrient::Top,
            LegendOrient::Bottom,
            LegendOrient::TopLeft,
            LegendOrient::TopRight,
            LegendOrient::BottomLeft,
            LegendOrient::BottomRight,
            LegendOrient::Left,
            LegendOrient::Right,
        ]
        .into_iter()
        .map(|edge| {
            let (offsets, size) = chrome.stack(edge, panel_w, child_height);
            (edge, offsets.into_iter(), size)
        })
        .collect();
        for legend in &chrome.legends {
            let (_, offsets, (stack_w, stack_h)) =
                stacks.iter_mut().find(|(edge, ..)| *edge == legend.edge).expect("every edge has a stack");
            let (along, stack_w, stack_h) = (offsets.next().unwrap_or(0.0), *stack_w, *stack_h);
            let (x, y) = match legend.edge {
                LegendOrient::Top => (left.get().frame_origin_x + along, origin_y + chrome_stack.legend_y),
                LegendOrient::Bottom => (left.get().frame_origin_x + along, origin_y + ink_bottom.ceil() + crate::plot::legend::OFFSET),
                LegendOrient::TopLeft => (left.get().frame_origin_x + crate::plot::legend::OFFSET + along, origin_y + crate::plot::legend::OFFSET),
                LegendOrient::TopRight => (left.get().frame_origin_x + far_corner(stack_w) + along, origin_y + crate::plot::legend::OFFSET),
                LegendOrient::BottomLeft => (left.get().frame_origin_x + crate::plot::legend::OFFSET + along, origin_y + far_corner(stack_h)),
                LegendOrient::BottomRight => (left.get().frame_origin_x + far_corner(stack_w) + along, origin_y + far_corner(stack_h)),
                LegendOrient::Left => (left.get().frame_origin_x - left.get().view_left, origin_y - chrome_stack.frame_top + along),
                LegendOrient::Right => (
                    grid_canvas_w - pad_r - right_legend_w + crate::plot::legend::OFFSET,
                    origin_y - chrome_stack.frame_top + along,
                ),
            };
            body.extend((legend.paint)(x, y, panel_w, child_height, inset)?);
        }
        if let Some(title) = &chrome.title {
            body.extend((title.paint)(left.get().frame_origin_x - left.get().view_left, pad_t + margin_top + chrome_stack.title_y));
        }
    }

    Ok((ChartFrame::new(canvas_w, canvas_h, (pad_l, pad_r, pad_t, pad_b), bg).svg(crate::contract::tick_stubs_under_marks(body)), canvas_h))
}
