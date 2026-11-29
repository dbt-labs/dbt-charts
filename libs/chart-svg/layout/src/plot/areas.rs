//! The passes an area chart paints under its edge line, moved from chart-renderer's
//! `families/line/layout.rs`, which calls them back: the baseline the fills close on, the opaque
//! canvas-colored backdrop and the series' translucent fill. The edge line is a line's
//! ([`super::lines`]).
//!
//! Production paints a single series' area as backdrop, halo line, fill, zero rule, edge line (the
//! rule after the edge when the edge is a canvas-colored separator, so it does not notch the rule
//! where the series runs along zero). A stack paints each band as one path, the fill outlined by the
//! perimeter stroke, and knocks the stack's outer edge out when that stroke is the canvas's.

use d3rs::shape::{area_path, line_segments, stacked_area_path, Curve};
use scene::{Attrs, Node, PathData, Role};

use crate::knockout::{knock_out_along, Knocked};

use crate::contract::connected_group;
use crate::scene_path::scene_path;

/// The mark group of the backdrop and of the fills.
pub const BACKDROP_LAYER: &str = "layer_0_marks";
pub const FILL_LAYER: &str = "layer_2_marks";

/// Vega-Lite's area baseline (`zeroOrMin`): the scale's own zero when the domain `[lo, hi]` includes it,
/// else the plot's bottom edge. A log scale has no zero, and an explicit `zero: false` yields to an
/// authored domain alone (`zero_dropped`: the axis drops zero and no domain is authored).
pub fn floor_y(lo: f64, hi: f64, log: bool, zero_dropped: bool, y_at_zero: f64, plot_height: f64) -> f64 {
    if !log && lo <= 0.0 && 0.0 <= hi && !zero_dropped { y_at_zero } else { plot_height }
}

/// The fill's attributes: its ink, its opacity and, for a patterned fill, the pattern's ink.
pub fn fill_attrs(fill: &str, opacity: f64, pattern_ink: Option<&str>) -> Attrs {
    Attrs::new().set("fill", fill).num("fill-opacity", opacity).quick_some("data-dbt-ink", pattern_ink)
}

/// The area of `runs` down to `floor`, as the group production wraps it in: the shape every fill and
/// the backdrop share. `anchor` wraps the path when the series links.
pub fn area(role: Role, runs: &[Vec<(f64, f64)>], floor: f64, curve: Curve, attrs: Attrs, layer: &str, anchor: impl FnOnce(Node) -> Node) -> Node {
    connected_group("area", layer, vec![anchor(Node::path(role, scene_path(&area_path(runs, floor, curve)), attrs))])
}

/// The backdrop behind a series' fill: the same shape in the canvas color, opaque, so the fill's
/// translucency shows the canvas and not the grid or the neighbors under it.
pub fn backdrop(runs: &[Vec<(f64, f64)>], floor: f64, curve: Curve, canvas: &str, anchor: impl FnOnce(Node) -> Node) -> Node {
    area(Role::Chrome, runs, floor, curve, fill_attrs(canvas, 1.0, None), BACKDROP_LAYER, anchor)
}

/// `fill` outlined by a stacked band's perimeter stroke: one path is both, so no separate edge line draws over it.
pub fn band_attrs(fill: Attrs, stroke: &str, width: f64, cap: &str, join: &str) -> Attrs {
    fill.set("stroke", stroke)
        .num("stroke-width", width)
        .set("stroke-linecap", cap)
        .set("stroke-linejoin", join)
}

/// The outline of a drawn stack as runs of `(x, top, bottom)`: at each x the highest top and the lowest bottom of
/// any series, one run per stretch of x that some series covers. Its edge is the part of the stack that borders
/// nothing else. `runs` are every run of every series.
pub fn stack_envelope<'a>(
    runs: impl Iterator<Item = &'a Vec<(f64, f64, f64)>> + Clone,
) -> Vec<Vec<(f64, f64, f64)>> {
    let mut spans: Vec<(f64, f64)> = runs
        .clone()
        .filter_map(|run| Some((run.first()?.0, run.last()?.0)))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut columns: Vec<(f64, f64, f64)> = runs
        .flatten()
        .map(|&(x, top, bottom)| (x, top.min(bottom), top.max(bottom)))
        .collect();
    columns.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut by_x: Vec<(f64, f64, f64)> = Vec::new();
    for (x, top, bottom) in columns {
        match by_x.last_mut() {
            Some(last) if last.0 == x => (last.1, last.2) = (last.1.min(top), last.2.max(bottom)),
            _ => by_x.push((x, top, bottom)),
        }
    }
    merged
        .iter()
        .map(|&(start, end)| {
            by_x.iter()
                .filter(|c| start <= c.0 && c.0 <= end)
                .copied()
                .collect()
        })
        .collect()
}

/// Whether a stack's perimeter is a halo: stroked in the canvas, so that along the stack's outer edge it knocks out
/// the grid and tints under it (while the seams between bands keep their canvas stroke).
pub fn edge_is_halo(stroke: &str, canvas: &str, width: f64) -> bool {
    stroke.eq_ignore_ascii_case(canvas) && width > 0.0
}

/// `bands` with the stack's outer edge knocked out (`knockout::knock_out_along`): the envelope of `runs`, stroked `width`
/// wide as the bands' perimeters are, cuts a mask `name` in the chart's id `scope` over the `plot` box. The
/// undercoat goes in before the annotations that tint over it.
#[allow(clippy::too_many_arguments)]
pub fn knock_out_envelope<'a>(
    bands: Vec<Node>,
    runs: impl Iterator<Item = &'a Vec<(f64, f64, f64)>> + Clone,
    curve: Curve,
    canvas: &str,
    (name, scope): (&str, &str),
    plot: (f64, f64),
    (cap, join): (&str, &str),
    width: f64,
) -> Knocked {
    let envelope = stacked_area_path(&stack_envelope(runs), curve);
    let outline = Node::path(
        Role::Chrome,
        scene_path(&envelope),
        Attrs::new()
            .set("stroke-linecap", cap)
            .set("stroke-linejoin", join),
    );
    knock_out_along(
        bands,
        canvas,
        name,
        scope,
        (0.0, 0.0, plot.0, plot.1),
        outline,
        width,
    )
}

/// A patterned stacked band's outline: its top and bottom edges, the ink of its line, its width, and
/// whether its fill is ink-heavy.
pub struct BandRule {
    pub tops: Vec<(f64, f64)>,
    pub bottoms: Vec<(f64, f64)>,
    pub ink_heavy: bool,
    pub ink: String,
    pub width: f64,
}

/// The outlines of a stack's patterned bands, centered on their edges, no gap: each band's two sides,
/// its bottom where nothing is under it, and its top, which is the canvas where the band and the
/// one directly above it are both ink-heavy and its ink everywhere else, the topmost band's included.
pub fn band_rules_nodes(rules: &[BandRule], canvas: &str, curve: Curve, cap: &str, join: &str) -> Result<Vec<Node>, String> {
    let same = |a: &[(f64, f64)], b: &[(f64, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.1 - q.1).abs() < 0.01);
    // A band that is zero everywhere has no height: it is no neighbor, and draws nothing.
    let real: Vec<&BandRule> = rules.iter().filter(|rule| !same(&rule.tops, &rule.bottoms)).collect();
    let mut nodes = Vec::new();
    for rule in real.iter().copied() {
        let above = real.iter().find(|other| !std::ptr::eq(**other, rule) && same(&other.bottoms, &rule.tops));
        let below = real.iter().any(|other| !std::ptr::eq(*other, rule) && same(&other.tops, &rule.bottoms));
        let stroke = |color: &str, path: PathData| {
            let attrs = Attrs::new().set("fill", "none").set("stroke", color).num("stroke-width", rule.width).set("stroke-linecap", cap).set("stroke-linejoin", join).set("pointer-events", "none");
            Node::path(Role::Chrome, path, attrs)
        };
        let top_color = if above.is_some_and(|above| above.ink_heavy) && rule.ink_heavy { canvas } else { &rule.ink };
        let edge_path = |points: &[(f64, f64)]| -> Result<PathData, String> {
            Ok(scene_path(&line_segments(points, curve)?.path(0, points.len() - 1)?))
        };
        nodes.push(stroke(top_color, edge_path(&rule.tops)?));
        if !below {
            nodes.push(stroke(&rule.ink, edge_path(&rule.bottoms)?));
        }
        for end in [0, rule.tops.len() - 1] {
            let side = PathData::new().move_to(rule.tops[end].0, rule.tops[end].1).line_to(rule.bottoms[end].0, rule.bottoms[end].1);
            nodes.push(stroke(&rule.ink, side));
        }
    }
    Ok(nodes)
}
