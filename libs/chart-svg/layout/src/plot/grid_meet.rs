//! How a finished plot's marks meet its gridlines, run over the plot's nodes once everything is placed.
//!
//! - An area's fill covers the whole of a gridline standing at its first or last x: the crisp snap stands the rule up to a
//!   pixel off the data, which would leave a sliver of canvas and a rule just outside the fill. The knockout cut along it
//!   moves with it.
//! - A value-axis tick starts at the center of the gridline the fill now covers, so it would run over the fill: it starts
//!   where the fill ends instead, as if it stood under it. A gridline [`TICK_MOVES_PX`] or more wide leaves that much of the
//!   tick under the fill, which hides too much of it, so the tick moves out by the overlap and keeps its length.
//! - A piece of gridline left between two halos that is no longer than [`SLIVER_PX`] reads as a speck, so the canvas
//!   covers it. A piece a perpendicular gridline crosses stays, so the crossing stays whole.

use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Node, PathCommand, PathData, Role, Shape};

use crate::plot::annotation::geometry::flatten;
use crate::knockout;
use crate::plot::areas;

/// The overlap, in px, from which a tick under an area fill moves out instead of starting where the fill ends.
const TICK_MOVES_PX: f64 = 1.0;

/// The longest gridline piece the canvas covers, whatever the rule's width.
const SLIVER_PX: f64 = 1.0;

/// A gridline: whether it stands vertical, the coordinate it stands on, its span along the other axis and its width.
struct Rule {
    vertical: bool,
    at: f64,
    span: (f64, f64),
    width: f64,
}

/// A halo's stroke along one segment, `radius` to each side; a dot is a segment of no length.
type Capsule = ([f64; 2], [f64; 2], f64);

pub(crate) fn finish(nodes: &mut [Node], canvas: &str) -> Result<(), Diagnostic> {
    let mut rules = Vec::new();
    gridlines(nodes, &mut rules)?;
    square_area_ends(nodes, &rules)?;
    let mut halos = Vec::new();
    halo_capsules(nodes, canvas, false, &mut halos)?;
    let mut patches: Vec<Node> = rules.iter().flat_map(|rule| slivers(rule, &rules, &halos, canvas)).collect();
    if let Some(group) = last_halo_group(nodes) {
        group.append(&mut patches);
    }
    Ok(())
}

fn width_of(width: Option<f64>) -> Result<f64, Diagnostic> {
    width.ok_or_else(|| diag::err_internal("a gridline, halo or area stroke has no width".to_string()))
}

fn painted(paint: Option<&str>, canvas: &str) -> bool {
    paint.is_some_and(|paint| paint.eq_ignore_ascii_case(canvas))
}

fn gridlines(nodes: &[Node], found: &mut Vec<Rule>) -> Result<(), Diagnostic> {
    for node in nodes {
        match &node.shape {
            Shape::Line { x1, y1, x2, y2 } if node.role == Role::Grid => {
                let width = width_of(node.attrs.get_num("stroke-width"))?;
                let vertical = x1 == x2;
                let (at, span) = if vertical { (*x1, (y1.min(*y2), y1.max(*y2))) } else { (*y1, (x1.min(*x2), x1.max(*x2))) };
                found.push(Rule { vertical, at, span, width });
            }
            Shape::Group(children) => gridlines(children, found)?,
            _ => {}
        }
    }
    Ok(())
}

/// The area family's own backdrops and fills: the opaque ground that hides a gridline inside it. A layer's wash and a fill
/// between lines let the rule show through, so they end where their data does.
fn is_area_fill(node: &Node) -> bool {
    node.attrs.get("class").is_some_and(|class| class.starts_with("mark-area") && [areas::BACKDROP_LAYER, areas::FILL_LAYER].iter().any(|layer| class.ends_with(layer)))
}

/// Visits every path inside a node `within` picks out, with that path's node.
fn each_path(nodes: &mut [Node], inside: bool, within: fn(&Node) -> bool, visit: &mut impl FnMut(&mut PathData)) {
    for node in nodes {
        let inside = inside || within(node);
        match &mut node.shape {
            Shape::Group(children) | Shape::Link(children) | Shape::Mask { children, .. } | Shape::ClipPath(children) => each_path(children, inside, within, visit),
            Shape::Path(path) if inside => visit(path),
            _ => {}
        }
    }
}

/// What takes a fill's shape: the fill itself, the undercoat and mask a stack's envelope is knocked out with, and the clip its
/// seams draw in.
fn takes_the_fill_shape(node: &Node) -> bool {
    is_area_fill(node) || knockout::is_undercoat(node) || matches!(node.shape, Shape::Mask { .. }) || areas::is_seam_clip(node)
}

/// What strokes a stack's seam: the seams and the canvas under them, both drawn in the seam clip, and the cut along them.
fn strokes_a_seam(node: &Node) -> bool {
    areas::in_seam_clip(node) || areas::is_seam_mask(node)
}

/// Every unfilled path inside a node `within` picks out, with its stroke width.
fn each_stroke(nodes: &mut [Node], inside: bool, within: fn(&Node) -> bool, visit: &mut impl FnMut(&mut PathData, f64) -> Result<(), Diagnostic>) -> Result<(), Diagnostic> {
    for node in nodes {
        let inside = inside || within(node);
        let unfilled = node.attrs.get("fill") == Some("none");
        let width = node.attrs.get_num("stroke-width");
        match &mut node.shape {
            Shape::Group(children) | Shape::Link(children) | Shape::Mask { children, .. } => each_stroke(children, inside, within, visit)?,
            Shape::Path(path) if inside && unfilled => visit(path, width_of(width)?)?,
            _ => {}
        }
    }
    Ok(())
}

/// Every area fill's edge at the first and last x any fill reaches, stepped out over the gridline there. A seam starting or ending
/// there runs on flat past the fill's edge, where the seam clip stepped out with the fill cuts it square.
fn square_area_ends(nodes: &mut [Node], rules: &[Rule]) -> Result<(), Diagnostic> {
    let (mut left, mut right, mut points) = (f64::INFINITY, f64::NEG_INFINITY, Vec::new());
    each_path(nodes, false, is_area_fill, &mut |path| {
        for (x, y) in path.commands().iter().filter_map(end_of) {
            (left, right) = (left.min(x), right.max(x));
            points.push((x, y));
        }
    });
    let outer = |edge: f64, side: f64| {
        rules
            .iter()
            .filter(|rule| rule.vertical && (rule.at - edge).abs() <= 1.0)
            .map(|rule| (rule.at, rule.at + side * rule.width / 2.0))
            .find(|(_, outer)| side * (outer - edge) > 0.0)
            .map(|(at, outer)| End { side, edge, outer, at, span: ys_at(&points, edge) })
    };
    let ends: Vec<End> = [outer(left, -1.0), outer(right, 1.0)].into_iter().flatten().collect();
    let steps: Vec<(f64, f64)> = ends.iter().map(|end| (end.edge, end.outer)).collect();
    each_path(nodes, false, takes_the_fill_shape, &mut |path| *path = stepped(path, &steps));
    for end in &ends {
        under_the_fill(nodes, end, (0.0, 0.0));
    }
    let reach = |side: f64, edge: f64| ends.iter().find(|end| end.side == side).map_or(edge, |end| end.outer);
    let (from, to) = (reach(-1.0, left), reach(1.0, right));
    each_stroke(nodes, false, strokes_a_seam, &mut |path, width| {
        *path = run_past(path, (left, right), (from - width, to + width));
        Ok(())
    })
}

/// `path` with each subpath that starts at `left` led in flat from `from`, and each that ends at `right` led out flat to `to`.
fn run_past(path: &PathData, (left, right): (f64, f64), (from, to): (f64, f64)) -> PathData {
    let mut out = Vec::with_capacity(path.commands().len() + 2);
    let mut last: Option<(f64, f64)> = None;
    let lead_out = |out: &mut Vec<PathCommand>, last: Option<(f64, f64)>| {
        if let Some((_, y)) = last.filter(|&(x, _)| x == right) {
            out.push(PathCommand::L(to, y));
        }
    };
    for command in path.commands() {
        if let PathCommand::M(x, y) = *command {
            lead_out(&mut out, last);
            if x == left {
                out.extend([PathCommand::M(from, y), PathCommand::L(x, y)]);
                last = Some((x, y));
                continue;
            }
        }
        out.push(*command);
        last = end_of(command).or(last);
    }
    lead_out(&mut out, last);
    PathData(out)
}

/// Where an area fill ends at its first or last x: the edge, how far the step out over its gridline goes, the gridline's
/// center and the fill's vertical span there.
struct End {
    side: f64,
    edge: f64,
    outer: f64,
    at: f64,
    span: (f64, f64),
}

fn ys_at(points: &[(f64, f64)], x: f64) -> (f64, f64) {
    points.iter().filter(|point| point.0 == x).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), point| (lo.min(point.1), hi.max(point.1)))
}

/// The value-axis ticks standing on the fill's gridline within its span move off the fill, `across` being the offset of the
/// groups they stand in.
fn under_the_fill(nodes: &mut [Node], end: &End, across: (f64, f64)) {
    for node in nodes {
        let affine = node.affine();
        let across = (across.0 + affine.e, across.1 + affine.f);
        match &mut node.shape {
            Shape::Group(children) => under_the_fill(children, end, across),
            Shape::Line { x1, y1, x2, y2 } if node.role == Role::Axis && y1 == y2 && (end.span.0..=end.span.1).contains(&(*y1 + across.1)) => {
                let (inner, outward) = if end.side * (*x1 - *x2) < 0.0 { (x1, x2) } else { (x2, x1) };
                let overlap = end.side * (end.outer - (*inner + across.0));
                if (*inner + across.0 - end.at).abs() < 0.01 && overlap > 0.0 {
                    *inner += end.side * overlap;
                    if overlap >= TICK_MOVES_PX {
                        *outward += end.side * overlap;
                    }
                }
            }
            _ => {}
        }
    }
}

fn end_of(command: &PathCommand) -> Option<(f64, f64)> {
    match *command {
        PathCommand::M(x, y) | PathCommand::L(x, y) | PathCommand::C(.., x, y) | PathCommand::A { x, y, .. } => Some((x, y)),
        PathCommand::Z => None,
    }
}

/// `path` with each vertical edge standing on a step's `edge` moved out to its `outer` by a flat step, so the edge the data
/// draws does not move.
fn stepped(path: &PathData, steps: &[(f64, f64)]) -> PathData {
    let mut out = Vec::with_capacity(path.commands().len());
    let (mut at, mut start) = ((0.0, 0.0), (0.0, 0.0));
    for command in path.commands() {
        let to = end_of(command).unwrap_or(start);
        if matches!(command, PathCommand::L(..) | PathCommand::Z) && at.0 == to.0 && at.1 != to.1 {
            if let Some(&(_, outer)) = steps.iter().find(|(edge, _)| *edge == to.0) {
                out.extend([PathCommand::L(outer, at.1), PathCommand::L(outer, to.1)]);
                if matches!(command, PathCommand::Z) {
                    out.push(PathCommand::L(to.0, to.1));
                }
            }
        }
        out.push(*command);
        if matches!(command, PathCommand::M(..)) {
            start = to;
        }
        at = to;
    }
    PathData(out)
}

/// A line family's halo group. An overlay's own ink shares the layer class but is made of marks, a halo of chrome.
fn is_halo_group(node: &Node) -> bool {
    fn chrome(node: &Node) -> bool {
        match &node.shape {
            Shape::Group(children) | Shape::Link(children) => children.iter().all(chrome),
            _ => node.role == Role::Chrome,
        }
    }
    node.attrs.get("class").is_some_and(|class| !class.starts_with("mark-area") && class.ends_with("layer_1_marks")) && chrome(node)
}

fn halo_capsules(nodes: &[Node], canvas: &str, in_halo: bool, found: &mut Vec<Capsule>) -> Result<(), Diagnostic> {
    for node in nodes {
        let in_halo = in_halo || is_halo_group(node);
        match &node.shape {
            Shape::Group(children) | Shape::Link(children) => halo_capsules(children, canvas, in_halo, found)?,
            Shape::Path(path) if in_halo && painted(node.attrs.get("stroke"), canvas) => {
                let radius = width_of(node.attrs.get_num("stroke-width"))? / 2.0;
                for run in flatten(path, &node.affine())? {
                    found.extend(run.windows(2).map(|pair| (pair[0].into(), pair[1].into(), radius)));
                }
            }
            // A point's halo, a circle or another symbol: the disc inside its box.
            _ if in_halo && painted(node.attrs.get("fill"), canvas) => {
                if let Some(bounds) = node.bounds().map(|bounds| bounds.transformed(&node.affine())) {
                    let center = [(bounds.x1 + bounds.x2) / 2.0, (bounds.y1 + bounds.y2) / 2.0];
                    found.push((center, center, bounds.width().min(bounds.height()) / 2.0));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The stretch of the line `across = at` the capsule covers, `along` naming the axis the line runs on.
fn covered((from, to, radius): &Capsule, along: usize, at: f64) -> Option<(f64, f64)> {
    let across = 1 - along;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut reach = |x: f64| (lo, hi) = (lo.min(x), hi.max(x));
    for end in [from, to] {
        let half = radius * radius - (end[across] - at).powi(2);
        if half >= 0.0 {
            reach(end[along] - half.sqrt());
            reach(end[along] + half.sqrt());
        }
    }
    let step = [to[0] - from[0], to[1] - from[1]];
    let length = step[0].hypot(step[1]);
    if step[across] != 0.0 {
        let normal = [-step[1] / length, step[0] / length];
        for side in [-*radius, *radius] {
            let t = (at - from[across] - side * normal[across]) / step[across];
            if (0.0..=1.0).contains(&t) {
                reach(from[along] + t * step[along] + side * normal[along]);
            }
        }
    }
    (lo <= hi).then_some((lo, hi))
}

/// Whether a gridline perpendicular to `rule` paints across its piece from `from` to `to`.
fn crossed(rule: &Rule, rules: &[Rule], from: f64, to: f64) -> bool {
    rules.iter().any(|other| {
        other.vertical != rule.vertical
            && other.at + other.width / 2.0 > from
            && other.at - other.width / 2.0 < to
            && (other.span.0..=other.span.1).contains(&rule.at)
    })
}

/// Canvas strokes over the pieces of `rule` between two halos that are too short to read as a rule.
fn slivers(rule: &Rule, rules: &[Rule], halos: &[Capsule], canvas: &str) -> Vec<Node> {
    let along = usize::from(rule.vertical);
    let mut spans: Vec<(f64, f64)> = halos.iter().filter_map(|halo| covered(halo, along, rule.at)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut patches = Vec::new();
    let mut reached: Option<f64> = None;
    for (lo, hi) in spans {
        if let Some(end) = reached {
            let piece = lo - end;
            if piece > 0.0 && piece <= SLIVER_PX && end >= rule.span.0 && lo <= rule.span.1 && !crossed(rule, rules, end, lo) {
                // A pixel into each halo, which is canvas already, so no antialiased speck is left at either end.
                let point = |along_at: f64| if rule.vertical { (rule.at, along_at) } else { (along_at, rule.at) };
                let attrs = Attrs::new().set("stroke", canvas).num("stroke-width", rule.width + 1.0);
                patches.push(Node::line(Role::Chrome, point(end - 1.0), point(lo + 1.0), attrs));
            }
        }
        reached = Some(reached.map_or(hi, |end| end.max(hi)));
    }
    patches
}

fn last_halo_group(nodes: &mut [Node]) -> Option<&mut Vec<Node>> {
    for node in nodes.iter_mut().rev() {
        let halo = is_halo_group(node);
        if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
            if halo {
                return Some(children);
            }
            if let Some(found) = last_halo_group(children) {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halo_dot(x: f64) -> Node {
        Node::circle(Role::Chrome, (0.0, 0.0), 5.0, Attrs::new().set("fill", "#ffffff")).translate(x, 20.0)
    }

    fn grid(from: (f64, f64), to: (f64, f64), width: f64) -> Node {
        Node::line(Role::Grid, from, to, Attrs::new().set("stroke", "#ddd").num("stroke-width", width))
    }

    fn across(width: f64) -> Node {
        grid((0.0, 20.0), (100.0, 20.0), width)
    }

    /// The patches of `rules` crossed by `dots` in one halo layer.
    fn patches(mut rules: Vec<Node>, dots: Vec<Node>) -> Vec<(f64, f64)> {
        rules.push(Node::group(Role::Chrome, Attrs::new().set("class", "mark-symbol role-mark layer_1_marks"), dots));
        finish(&mut rules, "#FFFFFF").unwrap();
        let Some(Shape::Group(children)) = rules.last().map(|node| &node.shape) else { panic!("the halo group stays a group") };
        children.iter().filter_map(|node| match node.shape { Shape::Line { x1, x2, .. } => Some((x1, x2)), _ => None }).collect()
    }

    fn halos(xs: &[f64]) -> Vec<Node> {
        xs.iter().map(|&x| halo_dot(x)).collect()
    }

    #[test]
    fn a_gridline_piece_of_a_pixel_or_less_between_halos_is_covered() {
        // Dots 5 px in radius, 11 px apart, leave 1 px of rule; 11.5 px apart they leave 1.5 px.
        assert_eq!(patches(vec![across(1.0)], halos(&[20.0, 31.0])), [(24.0, 27.0)]);
        assert!(patches(vec![across(1.0)], halos(&[20.0, 31.5])).is_empty());
        // A heavier rule raises no threshold.
        assert!(patches(vec![across(1.5)], halos(&[20.0, 31.5])).is_empty());
        // A piece a perpendicular gridline crosses stays, so the crossing stays whole; a rule stopping short does not count.
        let upright = |top| grid((25.5, top), (25.5, 40.0), 1.0);
        assert!(patches(vec![across(1.0), upright(0.0)], halos(&[20.0, 31.0])).is_empty());
        assert_eq!(patches(vec![across(1.0), upright(30.0)], halos(&[20.0, 31.0])), [(24.0, 27.0)]);
        // The rule's own ends are no sliver: only a piece with a halo on both sides is.
        assert!(patches(vec![across(1.0)], halos(&[6.0])).is_empty());
        // An overlay's hollow points share the halo's layer class and canvas fill, but are marks, not a halo.
        let hollow = |x| Node { role: Role::Mark { layer: 1, series: None, datum: None }, ..halo_dot(x) };
        assert!(patches(vec![across(1.0)], vec![hollow(20.0), hollow(31.0)]).is_empty());
    }

    /// The x-extent of the value-axis ticks at `ys`, in plot coordinates, of a plot whose area fill ends at x = 100 over a
    /// vertical gridline `width` wide at 100.5, its ticks standing in a group moved to the gridline.
    fn ticks(width: f64, ys: &[f64]) -> Vec<(f64, f64)> {
        let fill = Node::path(
            Role::Mark { layer: 2, series: None, datum: None },
            PathData(vec![PathCommand::M(0.0, 100.0), PathCommand::L(100.0, 60.0), PathCommand::L(100.0, 200.0), PathCommand::L(0.0, 200.0), PathCommand::Z]),
            Attrs::new().set("fill", "#40639c"),
        );
        let area = Node::group(Role::Chrome, Attrs::new().set("class", "mark-area role-mark layer_2_marks"), vec![fill]);
        let rule = grid((100.5, 0.0), (100.5, 220.0), width);
        let stubs = ys.iter().map(|&y| Node::line(Role::Axis, (0.0, y), (4.0, y), Attrs::new().set("stroke", "#888").num("stroke-width", 1.0))).collect();
        let axis = Node::group(Role::Axis, Attrs::new(), stubs).translate(100.5, 0.0);
        let mut nodes = vec![rule, area, axis];
        finish(&mut nodes, "#FFFFFF").unwrap();
        let Shape::Group(stubs) = &nodes[2].shape else { panic!("the axis stays a group") };
        stubs.iter().filter_map(|node| match node.shape { Shape::Line { x1, x2, .. } => Some((100.5 + x1, 100.5 + x2)), _ => None }).collect()
    }

    #[test]
    fn a_tick_starts_where_the_fill_that_covers_its_gridline_ends() {
        // The fill covers the 1 px gridline out to x = 101, a half pixel past the tick's start at the rule's center: the tick
        // sits under the fill, so it starts where the fill ends. A tick beside no fill stays.
        assert_eq!(ticks(1.0, &[150.0, 30.0]), [(101.0, 104.5), (100.5, 104.5)]);
        // A gridline 2.5 wide leaves 1.25 px of the tick under the fill, which is significant: the tick moves out by it.
        assert_eq!(ticks(2.5, &[150.0, 30.0]), [(101.75, 105.75), (100.5, 104.5)]);
    }
}
