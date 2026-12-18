//! The passes an area chart paints under its edge line, from the
//! `families/line/layout.rs`, which calls them back: the baseline the fills close on, the opaque
//! canvas-colored backdrop and the series' translucent fill. The edge line is a line's
//! ([`super::lines`]).
//!
//! A single series' area paints as backdrop, halo line, fill, zero rule, edge line (the
//! rule after the edge when the edge is a canvas-colored separator, so it does not notch the rule
//! where the series runs along zero). A stack paints each band as a fill with no outline, then a seam along each band's
//! top, and knocks the tops out when the seam is the canvas's.

use d3rs::shape::{area_path, line_path, line_segments, Curve};
use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Node, PathCommand, PathData, Role, Shape};

use crate::knockout::{knock_out_along, Knocked};

use crate::contract::connected_group;
use crate::scene_path::scene_path;

/// The mark group of the backdrop and of the fills.
pub const BACKDROP_LAYER: &str = "layer_0_marks";
pub const FILL_LAYER: &str = "layer_2_marks";
/// The mark group of a stack's seams, drawn over every band's fill.
pub const SEAM_LAYER: &str = "layer_3_marks";

const SEAM_CLIP: &str = "dbt-seam-clip-";

/// The name of the mask a stack's envelope is knocked out with.
const SEAM_MASK: &str = "ko-seam";

/// The `<clipPath>` a stack's seams and the canvas under them draw in, and its `url(#id)`: the bands' own x extent `left..right`
/// over the plot's `height`, `width` past it for a seam's stroke. A seam runs on past the band (`grid_meet`), and the grid meet
/// steps this clip out with the fills, so each seam ends square and flush with the band's edge.
pub fn seam_clip(scope: &str, panel: usize, (left, right): (f64, f64), height: f64, width: f64) -> (Node, String) {
    let id = format!("{SEAM_CLIP}{scope}-{panel}");
    let (top, bottom) = (-width, height + width);
    let rect = PathData(vec![PathCommand::M(left, top), PathCommand::L(right, top), PathCommand::L(right, bottom), PathCommand::L(left, bottom), PathCommand::Z]);
    let url = format!("url(#{id})");
    (Node::new(Role::Chrome, Attrs::new().set("id", &id), Shape::ClipPath(vec![Node::path(Role::Chrome, rect, Attrs::new())])), url)
}

/// The stack's lower edge, the lowest bottom of `bands` at each x, when it leaves the `floor` anywhere: there it borders the
/// canvas, as a centered stack's or one below zero does, and takes a seam as the bands' tops do. A stack on its floor has none.
/// The bands a held legend view hides are empty; every other stands on the same xs.
pub fn lower_edge(bands: &[Vec<(f64, f64, f64)>], floor: f64) -> Result<Option<Vec<(f64, f64)>>, Diagnostic> {
    let mut drawn = bands.iter().filter(|band| !band.is_empty());
    let Some(first) = drawn.next() else { return Ok(None) };
    let mut edge: Vec<(f64, f64)> = first.iter().map(|&(x, _, bottom)| (x, bottom)).collect();
    for band in drawn {
        if band.len() != edge.len() || band.iter().zip(&edge).any(|(point, low)| point.0 != low.0) {
            return Err(diag::err_internal("a stack's bands stand on different xs".to_string()));
        }
        for (low, &(_, _, bottom)) in edge.iter_mut().zip(band) {
            low.1 = low.1.max(bottom);
        }
    }
    Ok(edge.iter().any(|&(_, y)| y != floor).then_some(edge))
}

/// Whether `node` is the mask [`knock_out_envelope`] cuts.
pub fn is_seam_mask(node: &Node) -> bool {
    matches!(node.shape, Shape::Mask { .. }) && node.attrs.get("id").is_some_and(|id| id.starts_with(SEAM_MASK))
}

/// Whether `node` draws in a [`seam_clip`].
pub fn in_seam_clip(node: &Node) -> bool {
    node.attrs.get("clip-path").is_some_and(|clip| clip.strip_prefix("url(#").is_some_and(|id| id.starts_with(SEAM_CLIP)))
}

/// Whether `node` is a [`seam_clip`].
pub fn is_seam_clip(node: &Node) -> bool {
    matches!(node.shape, Shape::ClipPath(_)) && node.attrs.get("id").is_some_and(|id| id.starts_with(SEAM_CLIP))
}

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

/// The area of `runs` down to `floor`, as the group it is wrapped in: the shape every fill and
/// the backdrop share. `anchor` wraps the path when the series links.
pub fn area(role: Role, runs: &[Vec<(f64, f64)>], floor: f64, curve: Curve, attrs: Attrs, layer: &str, anchor: impl FnOnce(Node) -> Node) -> Node {
    connected_group("area", layer, vec![anchor(Node::path(role, scene_path(&area_path(runs, floor, curve)), attrs))])
}

/// The backdrop behind a series' fill: the same shape in the canvas color, opaque, so the fill's
/// translucency shows the canvas and not the grid or the neighbors under it.
pub fn backdrop(runs: &[Vec<(f64, f64)>], floor: f64, curve: Curve, canvas: &str, anchor: impl FnOnce(Node) -> Node) -> Node {
    area(Role::Chrome, runs, floor, curve, fill_attrs(canvas, 1.0, None), BACKDROP_LAYER, anchor)
}

/// Whether a stack's seams are a halo: stroked in the canvas, so that along the bands' tops they knock out the grid and
/// tints under them.
pub fn edge_is_halo(stroke: &str, canvas: &str, width: f64) -> bool {
    stroke.eq_ignore_ascii_case(canvas) && width > 0.0
}

/// `bands` with their seams knocked out (`knockout::knock_out_along`): every one of `edges`, stroked `width` wide as the seams
/// are, cuts the seam mask in the chart's id `scope` over the `plot` box. The undercoat goes in before the annotations that
/// tint over it.
pub fn knock_out_envelope(
    bands: Vec<Node>,
    edges: &[Vec<(f64, f64)>],
    curve: Curve,
    canvas: &str,
    scope: &str,
    plot: (f64, f64),
    (cap, join): (&str, &str),
    width: f64,
) -> Knocked {
    let outline = Node::path(
        Role::Chrome,
        scene_path(&line_path(edges, curve)),
        Attrs::new()
            .set("fill", "none")
            .set("stroke-linecap", cap)
            .set("stroke-linejoin", join),
    );
    knock_out_along(
        bands,
        canvas,
        SEAM_MASK,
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
