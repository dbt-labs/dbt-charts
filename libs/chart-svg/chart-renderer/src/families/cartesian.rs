//! Shared cartesian scaffold — band/linear scales used by bar, line, area,
//! scatter, and heatmap.
//!
//! All computation is pure math: no SVG emission here. Families import these
//! types, compute their own margins (by measuring label text with FontBook), and
//! call the scale structs to place marks and axis decorations.

use diagnostic::codes;
use diagnostic::Diagnostic;
use d3rs::scale::Band;
use serde_json::json;

pub(crate) use ::layout::plot::rail::{place_rail_labels, plan_rail_labels, rail_label_node, rail_pane_width, rail_reserved_lines, rail_value_text, two_line_label, warn_rail_plan, RailPlan};

/// Ordinal band scale: maps string values to pixel bands.
///
/// Follows the d3-scale band formula exactly:
/// ```text
/// step      = range_width / (n − padding_inner + 2 × padding_outer)
/// bandwidth = step × (1 − padding_inner)
/// origin    = range_start + step × padding_outer
/// position[i] = origin + step × i
/// ```
///
/// `padding_inner` is the fraction of `step` consumed by the gap between
/// adjacent bands; `padding_outer` is the fraction consumed by the half-gap at
/// each range end (matching d3's convention, where `paddingOuter = 0` means the
/// first band starts exactly at `range_start`).
#[derive(Clone)]
pub struct BandScale {
    domain: Vec<String>,
    geometry: Bands,
}

#[derive(Clone)]
enum Bands {
    Uniform(Band),
    /// Bands that sit where their data does (a time axis): one leading edge and one point-mark position per
    /// domain entry, no shared width.
    Anchored { starts: Vec<f64>, anchors: Vec<f64> },
}

impl BandScale {
    /// Construct from a domain, a pixel range, and d3-style padding fractions.
    pub fn new(
        domain: Vec<String>,
        range_start: f64,
        range_end: f64,
        padding_inner: f64,
        padding_outer: f64,
    ) -> Self {
        let geometry = Bands::Uniform(Band::new(domain.len(), [range_start, range_end], padding_inner, padding_outer, 0.5, false));
        BandScale { domain, geometry }
    }

    /// A band scale whose entry `i` leads at `starts[i]` pixels and whose point marks sit at `anchors[i]`.
    pub fn anchored(domain: Vec<String>, starts: Vec<f64>, anchors: Vec<f64>) -> Self {
        assert!(domain.len() == starts.len() && domain.len() == anchors.len(), "an anchored band scale places every domain entry");
        BandScale { domain, geometry: Bands::Anchored { starts, anchors } }
    }

    /// Leading-edge pixel position of the band for `value`.
    ///
    /// Returns `None` when `value` is not in the domain.
    pub fn position(&self, value: &str) -> Option<f64> {
        Some(self.position_at(self.domain.iter().position(|d| d == value)?))
    }

    /// The bands, in order.
    pub fn domain(&self) -> &[String] {
        &self.domain
    }

    /// Leading-edge pixel position of band `at`.
    pub fn position_at(&self, at: usize) -> f64 {
        match &self.geometry {
            Bands::Uniform(g) => g.position(at),
            Bands::Anchored { starts, .. } => starts[at],
        }
    }

    /// Where a point mark of `value`'s datum sits: its band's center, or on an anchored scale where its data
    /// does.
    pub fn center(&self, value: &str) -> Option<f64> {
        let at = self.domain.iter().position(|d| d == value)?;
        Some(match &self.geometry {
            Bands::Uniform(g) => ::layout::plot::annotation::axis_map::band_edge(g, at, 0.5),
            Bands::Anchored { anchors, .. } => anchors[at],
        })
    }

    /// Whether the bands own their extents (a dated x), so no shared bandwidth exists.
    pub fn is_anchored(&self) -> bool {
        matches!(self.geometry, Bands::Anchored { .. })
    }

    /// Bandwidth: the pixel extent available to a mark within its band.
    ///
    /// Equals `step × (1 − padding_inner)`. An anchored scale has none, its bands own their extents.
    pub fn bandwidth(&self) -> f64 {
        match &self.geometry {
            Bands::Uniform(g) => g.bandwidth,
            Bands::Anchored { .. } => unreachable!("an anchored band scale has no shared bandwidth"),
        }
    }
}

/// An authored `scale.continuous.domain` pair as Vega draws it. The pair
/// reaches Vega verbatim (`vl_field_maps.py:114-119`) and resolve bakes no
/// `domain_min`/`domain_max` beside it, so `nice` is the one term that still
/// applies, only when the author set `scale.nice: true`: `configureDomain`
/// (`vega.js:21556-21559`) runs `scale.nice(null)`, d3's count 10.
pub fn authored_domain_pair(ax: &crate::common::AxisStyle, lo: f64, hi: f64) -> (f64, f64) {
    if ax.scale.get("nice").and_then(serde_json::Value::as_bool) == Some(true) {
        // d3's `nice` rounds a descending domain outward in its own order.
        if lo > hi {
            let (nice_hi, nice_lo) = d3rs::ticks::d3_nice(hi, lo, 10);
            (nice_lo, nice_hi)
        } else {
            d3rs::ticks::d3_nice(lo, hi, 10)
        }
    } else {
        (lo, hi)
    }
}

/// Vega-Lite's default `tickCount` for a quantitative or temporal axis with no
/// authored count: the signal `ceil(<extent>/40)` over the axis's pixel extent
/// (`compile/axis/properties.ts` `tickCount`; observable as `tickCount:
/// {signal: "ceil(height/40)"}` in `vegalite_to_vega` output, pinned by
/// `test_log_axis_compiles_no_tickcount_signal_unlike_linear`).
pub fn vl_default_tick_count(extent: f64) -> usize {
    (extent / 40.0).ceil() as usize
}

/// The d3 ticks Vega draws on a measure axis with no baked ladder, at
/// `count`, capped by the axis's resolved `tickMinStep` (`ticks.step`,
/// `d3rs::ticks::vega_tick_count`).
pub fn unbaked_ticks(ax: &crate::common::AxisStyle, start: f64, stop: f64, count: usize) -> Vec<f64> {
    d3rs::ticks::d3_ticks(start, stop, d3rs::ticks::vega_tick_count(start, stop, count, ax.ticks.step))
}

/// The rungs of a baked ladder a Vega axis draws over the domain `(a, b)`:
/// `validTicks` (`vega.js:14547-14572`, v6.2.0) drops every `axis.values`
/// entry whose scale position falls outside the range, so a rung past either
/// end of the domain (a ladder rounded outward to cover it) never paints. The
/// bounds may arrive in either order — an authored descending pair inverts
/// the axis but keeps the same rungs — and the ladder keeps its own order.
pub fn ladder_within_domain(ticks: &[f64], a: f64, b: f64) -> Vec<f64> {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let eps = (hi - lo) * 1e-9;
    ticks.iter().copied().filter(|&tv| tv >= lo - eps && tv <= hi + eps).collect()
}

#[cfg(test)]
mod ladder_within_domain_tests {
    use super::*;

    #[test]
    fn drops_rungs_past_either_end_and_keeps_both_endpoints() {
        let ladder = [-500.0, 0.0, 500.0, 1000.0, 1500.0];
        assert_eq!(ladder_within_domain(&ladder, -150.0, 1000.0), [0.0, 500.0, 1000.0]);
        assert_eq!(ladder_within_domain(&ladder, -500.0, 1500.0), ladder);
    }

    #[test]
    fn a_descending_pair_filters_the_same_rungs_in_ladder_order() {
        let ladder = [1000.0, 500.0, 0.0, -500.0];
        assert_eq!(ladder_within_domain(&ladder, 1000.0, -150.0), [1000.0, 500.0, 0.0]);
    }
}

/// Resolve a measure (value) axis's rendered `(min, max)` domain.
///
/// Callers pass `raw_data_min`/`raw_data_max` already zero-unioned. A baked
/// `domain_min`/`domain_max` (the headroom bake in
/// `compile/resolve/chart/_domain.py`, the only way headroom reaches the
/// scale) wins verbatim: the top data point sits `headroom` below the plot's
/// top edge and no clean tick is required there. Endpoint labels change
/// nothing: their column shares this domain.
///
/// With nothing baked, the zoomed leaf (`ticks.count` unset, `zero: false`)
/// keeps the raw extent, and every other leaf nices the data extent with d3
/// (count 10). A flat (zero-span) extent defeats `nice()`'s span math, so
/// both fall back to the plain headroom expansion rather than surfacing a
/// degenerate-domain error for a constant series. `nice_off` (an authored
/// `scale.nice: false`) keeps the raw extent on the unbaked arm too.
pub fn resolve_measure_domain(
    raw_data_min: f64,
    raw_data_max: f64,
    baked_domain_min: Option<f64>,
    baked_domain_max: Option<f64>,
    ticks_count: Option<f64>,
    headroom: f64,
    zero_false: bool,
    nice_off: bool,
) -> (f64, f64) {
    if baked_domain_min.is_some() || baked_domain_max.is_some() {
        let lo = baked_domain_min.unwrap_or(raw_data_min);
        let hi = baked_domain_max.unwrap_or(raw_data_max * (1.0 + headroom));
        return (lo, hi);
    }
    if raw_data_max <= raw_data_min {
        return (raw_data_min, raw_data_max * (1.0 + headroom));
    }
    if nice_off || (ticks_count.is_none() && zero_false) {
        (raw_data_min, raw_data_max)
    } else {
        d3rs::ticks::d3_nice(raw_data_min, raw_data_max, 10)
    }
}

#[cfg(test)]
mod resolve_measure_domain_tests {
    use super::*;

    #[test]
    fn an_authored_nice_false_keeps_the_raw_extent_of_an_unbaked_domain() {
        // A `scale.values` ladder bakes no bound, so the domain reaches the final arm, which nices it
        // however `scale.nice` reads: the authored `false` must hold there as it does with no ladder.
        let (lo, hi) = resolve_measure_domain(41.0, 62.0, None, None, Some(6.0), 0.08, false, true);
        assert_eq!((lo, hi), (41.0, 62.0));
    }

    #[test]
    fn unauthored_ticks_count_and_zero_false_uses_raw_extent() {
        let (lo, hi) = resolve_measure_domain(42.5, 97.3, None, None, None, 0.05, true, false);
        assert_eq!((lo, hi), (42.5, 97.3));
    }

    #[test]
    fn flat_data_falls_back_to_headroom() {
        // Flat positive data (raw_min == raw_max) collapses nice()'s
        // span-preserving math to a no-op; headroom keeps y_max > y_min so the
        // chart draws a flat line instead of a "domain is degenerate" error.
        let (lo, hi) = resolve_measure_domain(120.0, 120.0, None, None, None, 0.08, true, false);
        assert_eq!((lo, hi), (120.0, 120.0 * 1.08));
        let (lo, hi) = resolve_measure_domain(120.0, 120.0, None, None, Some(6.0), 0.08, false, false);
        assert_eq!((lo, hi), (120.0, 120.0 * 1.08));
    }

    #[test]
    fn unbaked_domain_nices_without_headroom() {
        // Headroom only reaches the scale as a baked domainMax: with no baked
        // bound the scale sees nice(data extent, 10). Oracle:
        // dashes-palette-lab's six_series_six_dashes (unbaked ladder, data max
        // 60) tops at 60 flush, not 60 × 1.08; and
        // `measured-label-alignment-estimated-lab/right_orient_numeric_unbaked`
        // (data max 1.5M) tops at nice's 1.6M, not 1.62M.
        let (_lo, hi) = resolve_measure_domain(0.0, 100.0, None, None, None, 0.05, false, false);
        assert_eq!(hi, 100.0);
        let (_lo, hi) = resolve_measure_domain(0.0, 60.0, None, None, Some(6.0), 0.08, false, false);
        assert_eq!(hi, 60.0);
        let (lo, hi) = resolve_measure_domain(0.0, 1_500_000.0, None, None, None, 0.08, false, false);
        assert_eq!((lo, hi), (0.0, 1_600_000.0));
        let (lo, hi) = resolve_measure_domain(42.5, 97.3, None, None, Some(6.0), 0.05, true, false);
        assert_eq!((lo, hi), d3rs::ticks::d3_nice(42.5, 97.3, 10));
    }

    #[test]
    fn baked_bounds_win_verbatim() {
        // The settled headroom rule: a baked bound is the domain, never
        // rounded out to a clean tick.
        let (lo, hi) = resolve_measure_domain(10.0, 90.0, Some(5.0), Some(95.0), None, 0.05, true, false);
        assert_eq!((lo, hi), (5.0, 95.0));
        let (lo, hi) = resolve_measure_domain(0.0, 22130.0, None, Some(23900.4), Some(6.0), 0.08, false, false);
        assert_eq!((lo, hi), (0.0, 23900.4));
    }
}

/// `WARN-AXIS-LABEL-COLLISION`: every enabled skip/tilt strategy was tried
/// and the `label_count` labels measured still collide on the x axis.
pub(crate) fn warn_axis_label_collision(chart_id: &str, field: &str, label_count: usize) {
    diagnostic::warn(Diagnostic::new(
        &codes::WARN_AXIS_LABEL_COLLISION,
        [("chart_id", json!(chart_id)), ("field", json!(field)), ("label_count", json!(label_count))],
    ));
}

/// `WARN-LAYER-X-DOMAIN-PAINT-ORDER`: a layer contributed `layer_only` x values the base states no order to place.
pub(crate) fn warn_x_domain_paint_order(chart_id: &str, x_field: &str, layer_only: &[serde_json::Value]) {
    diagnostic::warn(::bind::layer_x::paint_order_warning(chart_id, x_field, layer_only));
}
