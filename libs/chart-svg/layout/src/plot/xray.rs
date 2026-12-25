//! The x-ray: a chart's value scale. On a page that ships the hover runtime it is drawn hidden and shows while the pointer
//! is over its card; a static render draws it at rest.
//!
//! One group per plot, over the marks: the gridlines cut where they would cross a bar, so each meets the bar's ink, and the
//! scale labels beside them (a line's or an area's gridlines draw in a group of their own under its marks). All of it takes [`Role::Xray`]; label placement reads its lines as gridlines.

use crate::plot::cartesian::Ink;
use crate::plot::label::{vega_baseline, Baseline};
use crate::plot::tear::snap;
use crate::plot::value_axis::PlacedRung;
use crate::text_ink;
use bind::bound::{Side, Xray};
use bind::formats::DigitRun;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Bounds, Node, Role, Shape};

/// The class the hover stylesheet shows the x-ray by.
pub(crate) const OVER: &str = "role-xray-over";
/// The class the page runtime shows a scatter point's drops by.
pub(crate) const DROP: &str = "role-xray-drop";
/// A 100% stack's hovered column total, which the page shows for the hovered column.
const TOTAL: &str = "role-xray-total";
/// The least gap between bars, edge to edge, in which a gridline shows; in a tighter one it would read as a stub between them.
const BAR_GAP: f64 = 8.0;
/// A gap laid out at exactly [`BAR_GAP`] sums a hair to either side of it.
const BAR_GAP_SLACK: f64 = 0.01;
/// A 100% stack's hovered column: each segment's share and value, and its total, hidden until the page shows the hovered one's.
const HOVERED: &str = "role-xray-hovered";
/// A wedge label's form while its wedge is hovered, hidden until the page shows it over the resting label.
pub(crate) const WEDGE: &str = "role-xray-wedge";

/// How far a bar's far edge may round from the value it ends on.
const EDGE: f64 = 0.01;

/// The x-ray over `marks`, the base layer's extent, at `rungs` (the value axis's, thinned to the theme's most gridlines), its
/// labels on the value axis's `side`. A gridline runs the extent and the overhang past it, stopping where it would
/// cross the ink of one of `bars`, a bar plot's base layer (each bar with how far its ink reaches past its edge, less than none where its
/// outline is a knockout), or a resting
/// label's box (`resting`); an upright gridline also leaves out its stretch between two bars that both cross it closer
/// than [`BAR_GAP`]. The zero line
/// runs whole, past resting labels too, centered on the bars' base so it covers their outline there. A scale label that would meet a resting
/// label is left out, and every label where the scale is not `labeled`. A plot with a resting zero rule (`ruled`) draws none
/// of its own. When names sit above horizontal bars, `cap_top` is
/// where the first name's capitals begin, which the zero line reaches up to.
pub(crate) fn scale(xray: &Xray, side: Side, rungs: &[PlacedRung], (marks, bars): (Bounds, &[(Bounds, f64)]), resting: &[Bounds], labeled: bool, cap_top: Option<f64>, ruled: bool, share: bool, (locale, book): (&d3rs::format::Locale, &FontBook)) -> Result<Option<Node>, Diagnostic> {
    let ink = Ink::of(&xray.face)?;
    let size = ink.size;
    let (reach, gap) = (xray.overhang, xray.inset);
    let (mut lines, mut labels) = (Vec::new(), Vec::new());
    let advance = |text: &str| book.run(text, &ink.font()).map_err(diag::err_internal).map(|run| run.advance);
    let texts: Vec<&str> = rungs.iter().map(|rung| rung.text.as_str()).collect();
    let part = |part: &str| Ok(book.run(part, &ink.font())?.advance);
    // A column's symbol stands left of its widest number, and its labels stand on their decimal marks: each label's end past
    // the column's start is its shift, then its width.
    let gaps = match side {
        Side::Left | Side::Right => text_ink::prefix_gaps(&texts, part).map_err(diag::err_internal)?,
        Side::Top | Side::Bottom => vec![0.0; texts.len()],
    };
    let shifts = text_ink::decimal_shifts(&texts, &gaps, locale, part).map_err(diag::err_internal)?;
    let ends = rungs.iter().zip(&gaps).zip(&shifts).map(|((rung, gap), shift)| {
        let width = advance(&rung.text)? + gap;
        Ok((*gap, width, shift + width))
    }).collect::<Result<Vec<_>, Diagnostic>>()?;
    let widest = ends.iter().map(|(.., end)| *end).fold(0.0, f64::max);
    // A right-hand column starts clear of the plot, and of a last bar's value hanging past its edge. A line's or an area's
    // column holds its place: its end values stand in it.
    let right = resting.iter().filter(|label| !bars.is_empty() && label.x1 < marks.x2).map(|label| label.x2).fold(marks.x2 + reach, f64::max);
    // A 100% stack's full line is its bars' tops carried across the plot, so it takes their outline's width; bars with none
    // leave it a gridline.
    let outline = bars.iter().map(|(_, reach)| 2.0 * reach).fold(0.0, f64::max);
    for (rung, (text_gap, width, end)) in rungs.iter().zip(ends) {
        let zero = rung.value == 0.0;
        let full = share && rung.value == 1.0 && outline > 0.0;
        let stroke = if zero { xray.zero_width } else if full { outline } else { xray.grid.width };
        let paint = Attrs::new().set("stroke", xray.grid.color.as_str()).num("stroke-width", stroke);
        // A resting label leaves out every gridline but zero that would cross its ink; the inset sets how far the cut runs.
        let near = stroke / 2.0;
        let (segments, label, at, anchor) = match side {
            Side::Left | Side::Right => {
                // The full line stands where the bars' outline does, on their edge rather than a pixel row's middle.
                let y = if zero { rung.y.round() } else if full { rung.y } else { snap(rung.y) };
                let reaches = if full { EDGE } else { 0.0 };
                let crossed = bars.iter().filter(|(bar, _)| !zero && bar.y1 - reaches < y && y < bar.y2).map(|(bar, reach)| (bar.x1 - reach, bar.x2 + reach));
                let labeled = resting.iter().filter(|label| !zero && label.y1 - near < y && y < label.y2 + near).map(|label| (label.x1 - gap, label.x2 + gap));
                // Between bars too close to read a line, a piece shorter than the gap rule's is a fragment.
                // What the two outlines leave clear of the gap.
                let outlines = 2.0 * bars.iter().map(|(_, reach)| *reach).fold(f64::NEG_INFINITY, f64::max);
                let least = if bars.is_empty() { reach } else { BAR_GAP - outlines - BAR_GAP_SLACK };
                let segments: Vec<_> = cut((marks.x1 - reach, marks.x2 + reach), crossed.chain(labeled), least).into_iter().map(|(a, b)| ((a, y), (b, y))).collect();
                let start = match side {
                    Side::Left => marks.x1 - reach - gap - widest,
                    _ => right + gap,
                };
                let x = start + end;
                let (anchor, x1) = ("end", x - width);
                let label = Bounds { x1, y1: y - size / 2.0, x2: x1 + width, y2: y + size / 2.0 };
                (segments, label, (x, vega_baseline(y, Baseline::Middle, size)), anchor)
            }
            Side::Top | Side::Bottom => {
                let x = if zero { rung.x.round() - 0.5 } else if full { rung.x } else { snap(rung.x) };
                let reaches = if full { EDGE } else { 0.0 };
                let mut crossing: Vec<&(Bounds, f64)> = bars.iter().filter(|(bar, _)| !zero && bar.x1 < x && x < bar.x2 + reaches).collect();
                crossing.sort_by(|a, b| a.0.y1.total_cmp(&b.0.y1));
                // Two crossing bars with no other bar between them and a gap under `BAR_GAP` leave the line out of that gap:
                // it would show only as a stub.
                let between = crossing.windows(2).filter(|pair| pair[1].0.y1 - pair[0].0.y2 < BAR_GAP - BAR_GAP_SLACK && !bars.iter().any(|(bar, _)| bar.y1 >= pair[0].0.y2 && bar.y2 <= pair[1].0.y1)).map(|pair| (pair[0].0.y2 + pair[0].1, pair[1].0.y1 - pair[1].1));
                let crossed = crossing.iter().map(|(bar, reach)| (bar.y1 - reach, bar.y2 + reach));
                let labeled = resting.iter().filter(|label| !zero && label.x1 - near < x && x < label.x2 + near).map(|label| (label.y1 - gap, label.y2 + gap));
                let top = cap_top.filter(|_| zero).map_or(marks.y1 - reach, |cap| cap.min(marks.y1 - reach));
                let segments: Vec<_> = cut((top, marks.y2 + reach), crossed.chain(between).chain(labeled), reach).into_iter().map(|(a, b)| ((x, a), (x, b))).collect();
                // The gridline meets the middle of the digits; a prefix or unit hangs outside them.
                let slide = match DigitRun::of(&rung.text) {
                    Some(run) => text_ink::numeral_centered(&rung.text, run, width, |part| book.advance(part, &ink.font())).map_err(diag::err_internal)?,
                    None => 0.0,
                };
                let left = x - width / 2.0 + slide;
                let (label, at) = match side {
                    Side::Top => {
                        let bottom = marks.y1 - reach - gap;
                        (Bounds { x1: left, y1: bottom - size, x2: left + width, y2: bottom }, (x + slide, vega_baseline(bottom, Baseline::Bottom, size)))
                    }
                    _ => {
                        let top = marks.y2 + reach + gap;
                        (Bounds { x1: left, y1: top, x2: left + width, y2: top + size }, (x + slide, vega_baseline(top, Baseline::Top, size)))
                    }
                };
                (segments, label, at, "middle")
            }
        };
        // The resting zero rule stands at zero already: the scale only labels it.
        lines.extend(segments.into_iter().filter(|_| !(zero && ruled)).map(|(a, b)| Node::line(Role::Xray, a, b, paint.clone())));
        if labeled && !resting.iter().any(|other| other.x1 < label.x2 && label.x1 < other.x2 && other.y1 < label.y2 && label.y1 < other.y2) {
            labels.push(if text_gap > 0.0 {
                crate::text::gapped(book, Role::Xray, at, ink.attrs(Some(anchor)), &rung.text, text_gap).map_err(diag::err_internal)?
            } else {
                Node::text(Role::Xray, at, ink.attrs(Some(anchor)), rung.text.as_str(), label)
            });
        }
    }
    lines.extend(labels);
    Ok(Some(group(lines, xray.on_hover)))
}

/// The ticks the x-ray draws, each valued by `value`: every `k`-th from zero (else from the first), `k` the least that keeps
/// at most `most`.
pub(crate) fn thinned<T>(rungs: &[T], value: impl Fn(&T) -> f64, most: usize) -> Vec<&T> {
    let origin = rungs.iter().position(|rung| value(rung) == 0.0).unwrap_or(0);
    let picked = |k: usize| rungs.iter().enumerate().filter(|(at, _)| at.abs_diff(origin) % k == 0).map(|(_, rung)| rung).collect::<Vec<_>>();
    (1..=rungs.len().max(1)).map(picked).find(|kept| kept.len() <= most).unwrap_or_default()
}

/// The span `whole` less every span `gaps` takes out of it, in order. A piece between two gaps shorter than `least` reads as a
/// stub, not a gridline, and is left out; a piece at either end is the line's overhang past the marks and stays.
fn cut(whole: (f64, f64), gaps: impl Iterator<Item = (f64, f64)>, least: f64) -> Vec<(f64, f64)> {
    let mut gaps: Vec<(f64, f64)> = gaps.filter(|(a, b)| *b > whole.0 && *a < whole.1).collect();
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept = Vec::new();
    let mut from = whole.0;
    for (a, b) in gaps {
        if a > from && (from == whole.0 || a - from >= least) {
            kept.push((from, a));
        }
        from = from.max(b);
    }
    if from < whole.1 {
        kept.push((from, whole.1));
    }
    kept
}

/// The values the x-ray prints on the marks, painted by the marks' own label law over the marks, and taken by nothing
/// that places a resting label.
pub(crate) fn values(nodes: Vec<Node>, on_hover: bool) -> Node {
    group(nodes.into_iter().map(|node| xray_role(if on_hover { on_mark(node) } else { node })).collect(), on_hover)
}

/// A stack's segment values: on a page each is hidden on its own, for the page to show its column's alone.
pub(crate) fn segment_values(nodes: Vec<Node>, on_hover: bool) -> Node {
    group(nodes.into_iter().map(|node| xray_role(if on_hover { per_value(node) } else { node })).collect(), on_hover)
}

/// On a page, each value with the ground and dot covers drawn just ahead of it, as one group hidden until the page shows its
/// mark's column, named for its mark (`data-dbt-on`).
fn per_value(mut node: Node) -> Node {
    let Shape::Group(children) = &mut node.shape else {
        return on_mark(node);
    };
    let mut kept = Vec::new();
    let mut ahead = Vec::new();
    for child in std::mem::take(children) {
        match mark_of(&child) {
            Some(label) => {
                ahead.push(unnamed(child));
                let attrs = Attrs::new().set("data-dbt-on", label).set("visibility", "hidden");
                kept.push(Node::group(Role::Xray, attrs, std::mem::take(&mut ahead)));
            }
            None => ahead.push(child),
        }
    }
    kept.extend(ahead);
    *children = kept;
    node
}

/// `node` with no `data-dbt-on` of its own or within: its group names its mark.
fn unnamed(mut node: Node) -> Node {
    node.attrs = std::mem::take(&mut node.attrs).without(&["data-dbt-on"]);
    if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
        *children = std::mem::take(children).into_iter().map(unnamed).collect();
    }
    node
}

/// The mark a value names: the key it already carries, else its description, on it or on the text inside its link.
fn mark_of(node: &Node) -> Option<String> {
    let own = node.attrs.get("data-dbt-on").or_else(|| node.attrs.get("aria-label")).map(str::to_string);
    own.or_else(|| match &node.shape {
        Shape::Group(children) | Shape::Link(children) => children.iter().find_map(mark_of),
        _ => None,
    })
}

/// A 100% stack's column totals, hidden until the page shows the hovered column's. Each carries its column's first segment's
/// description, so the page reads it as a total (`role-xray-total`), never that segment's value.
pub(crate) fn hovered(totals: Vec<Node>) -> Node {
    let tied = totals.into_iter().map(|node| xray_role(on_mark(node))).collect();
    Node::group(Role::Xray, Attrs::new().set("class", HOVERED).set("visibility", "hidden"), vec![Node::group(Role::Xray, Attrs::new().set("class", TOTAL), tied)])
}

/// A value the page shows on hover keeps its mark's description as `data-dbt-on`, so the page can ink it for the mark's
/// receded fill, unless it already names its mark's key.
fn on_mark(mut node: Node) -> Node {
    if let Some(label) = node.attrs.get("aria-label").filter(|_| node.attrs.get("data-dbt-on").is_none()).map(str::to_string) {
        node.attrs = std::mem::take(&mut node.attrs).set("data-dbt-on", label);
    }
    if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
        *children = std::mem::take(children).into_iter().map(on_mark).collect();
    }
    node
}

/// One scatter point's drops: where it stands, how far its glyph and halo reach, and its values as the frame spells them.
pub(crate) struct Drop<'a> {
    pub(crate) at: (f64, f64),
    pub(crate) reach: f64,
    pub(crate) x: &'a str,
    pub(crate) y: &'a str,
}

/// A scatter's range frame as its x-ray scale stands on it: the x frame line's y and the y frame line's x, where the frame
/// prints its values (the x value's baseline under the x line, the y value's right edge left of the y line and its baseline
/// drop), and the boxes of the frame's end labels.
pub(crate) struct Frame {
    pub(crate) x_line: f64,
    pub(crate) y_line: f64,
    pub(crate) tick: f64,
    pub(crate) x_label_y: f64,
    pub(crate) y_label_x: f64,
    pub(crate) y_label_dy: f64,
    pub(crate) ends: Vec<Bounds>,
}

/// A scatter's x-ray scale on its range frame, over the plot's box `plot` (`x1..x2`, `y1..y2`): a gridline at each of the
/// y ticks (`y`, each tick's row and text) from the y frame line across the plot, and at each of the x ticks from the x
/// frame line up it; a gridline that would lie on a frame line is the frame line itself and is not drawn again, the one exception
/// being the two axis lines, drawn whole over the frame's; and a line
/// stops short of each point's glyph and halo (`points`). The zero line is the heavy one. Each tick's label stands where the frame prints its ends, and gives way to an end label it meets.
/// Its gridlines come first, to draw under the points, its labels second, over them, and last the boxes of the labels it drew.
pub(crate) fn frame_scale(xray: &Xray, (x, y): (&[(f64, &str)], &[(f64, &str)]), (zero_x, zero_y): (Option<f64>, Option<f64>), frame: &Frame, (plot, points): (Bounds, &[Bounds]), book: &FontBook) -> Result<(Node, Node, Vec<Bounds>), Diagnostic> {
    let ink = Ink::of(&xray.face)?;
    let paint = |heavy: bool| Attrs::new().set("stroke", xray.grid.color.as_str()).num("stroke-width", if heavy { xray.zero_width } else { xray.grid.width });
    let clear = |b: &Bounds| !frame.ends.iter().any(|end| overlaps(b, end));
    let (mut lines, mut labels, mut boxes) = (Vec::new(), Vec::new(), Vec::new());
    // A gridline stands on the pixel grid: a 1 px one on a row's middle, the 2 px zero line between two rows.
    let crisp = |at: f64, zero: bool| if zero { at.round() } else { snap(at) };
    // Each axis line shows whole, to the corner where the two meet, past the data's ends the frame's own line stops at.
    let crossed = points.iter().filter(|point| point.y1 <= frame.x_line && frame.x_line <= point.y2).map(|point| (point.x1, point.x2));
    lines.extend(cut((frame.y_line, plot.x2), crossed, 0.0).into_iter().map(|(a, b)| Node::line(Role::Xray, (a, frame.x_line), (b, frame.x_line), paint(false))));
    let crossed = points.iter().filter(|point| point.x1 <= frame.y_line && frame.y_line <= point.x2).map(|point| (point.y1, point.y2));
    lines.extend(cut((plot.y1, frame.x_line), crossed, 0.0).into_iter().map(|(a, b)| Node::line(Role::Xray, (frame.y_line, b), (frame.y_line, a), paint(false))));
    for (row, text) in y {
        if (crisp(*row, false) - frame.x_line).abs() >= 0.5 {
            let zero = zero_y.is_some_and(|zero| (zero - row).abs() < 0.5);
            let crossed = points.iter().filter(|point| point.y1 <= *row && *row <= point.y2).map(|point| (point.x1, point.x2));
            for (a, b) in cut((frame.y_line, plot.x2), crossed, 0.0) {
                lines.push(Node::line(Role::Xray, (a, crisp(*row, zero)), (b, crisp(*row, zero)), paint(zero)));
            }
        }
        let width = book.advance(text, &ink.font()).map_err(diag::err_internal)?;
        let baseline = row + frame.y_label_dy;
        let b = Bounds { x1: frame.y_label_x - width, y1: baseline - ink.size, x2: frame.y_label_x, y2: baseline + ink.size / 4.0 };
        if clear(&b) {
            labels.push(Node::text(Role::Xray, (frame.y_label_x, baseline), ink.attrs(Some("end")), *text, b));
            boxes.push(b);
        }
    }
    for (at, text) in x {
        if (crisp(*at, false) - frame.y_line).abs() >= 0.5 {
            let zero = zero_x.is_some_and(|zero| (zero - at).abs() < 0.5);
            let crossed = points.iter().filter(|point| point.x1 <= *at && *at <= point.x2).map(|point| (point.y1, point.y2));
            for (a, b) in cut((plot.y1, frame.x_line), crossed, 0.0) {
                lines.push(Node::line(Role::Xray, (crisp(*at, zero), b), (crisp(*at, zero), a), paint(zero)));
            }
        }
        let width = book.advance(text, &ink.font()).map_err(diag::err_internal)?;
        let b = Bounds { x1: at - width / 2.0, y1: frame.x_label_y - ink.size, x2: at + width / 2.0, y2: frame.x_label_y + ink.size / 4.0 };
        if clear(&b) {
            labels.push(Node::text(Role::Xray, (*at, frame.x_label_y), ink.attrs(Some("middle")), *text, b));
            boxes.push(b);
        }
    }
    Ok((group(lines, xray.on_hover), group(labels, xray.on_hover), boxes))
}

/// Each scatter point's drops, hidden until the page shows the point's under the pointer: a dashed line from the point to
/// each frame line, starting past its glyph and halo so none shows inside a hollow glyph and stopping short of every other
/// point's (a drop adapts to the marks, never runs through one), a tick on the frame line where it
/// lands, and the point's value on each frame, in the scale labels' face where the frame prints its ends, the point's low
/// ends included. Its canvas ground grows over every label it meets, the frame's end labels and the x-ray's own scale labels
/// (`scale_labels`), so while the point is shown its values stand alone on the frame.
pub(crate) fn drops(xray: &Xray, points: &[Drop], frame: &Frame, scale_labels: &[Bounds], canvas: &str, book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
    let ink = Ink::of(&xray.face)?;
    let (color, width, dash) = &xray.drop;
    let dashed = Attrs::new().set("stroke", color.as_str()).num("stroke-width", *width).set("stroke-dasharray", dash.iter().map(f64::to_string).collect::<Vec<_>>().join(" "));
    let solid = Attrs::new().set("stroke", color.as_str()).num("stroke-width", *width);
    let pad = xray.inset;
    let padded = |b: &Bounds| Bounds { x1: b.x1 - pad, y1: b.y1 - pad, x2: b.x2 + pad, y2: b.y2 + pad };
    let value = |text: &str, (x1, baseline): (f64, f64), w: f64, anchor: (f64, &str)| -> [Node; 2] {
        let b = Bounds { x1, y1: baseline - ink.size, x2: x1 + w, y2: baseline + ink.size / 4.0 };
        // Grown until no label it meets shows past it: a label it takes in can reach the next.
        let mut ground = padded(&b);
        while let Some(met) = frame.ends.iter().chain(scale_labels).map(padded).find(|label| overlaps(&ground, label) && !(ground.x1 <= label.x1 && ground.y1 <= label.y1 && label.x2 <= ground.x2 && label.y2 <= ground.y2)) {
            ground = Bounds { x1: ground.x1.min(met.x1), y1: ground.y1.min(met.y1), x2: ground.x2.max(met.x2), y2: ground.y2.max(met.y2) };
        }
        [
            Node::rect(Role::Xray, (ground.x1, ground.y1, ground.x2 - ground.x1, ground.y2 - ground.y1), Attrs::new().set("fill", canvas)),
            Node::text(Role::Xray, (anchor.0, baseline), ink.attrs(Some(anchor.1)), text, b),
        ]
    };
    points
        .iter()
        .enumerate()
        .map(|(own, point)| {
            let (x, y) = point.at;
            let x_width = book.advance(point.x, &ink.font()).map_err(diag::err_internal)?;
            let y_width = book.advance(point.y, &ink.font()).map_err(diag::err_internal)?;
            let y_baseline = y + frame.y_label_dy;
            let others = || points.iter().enumerate().filter(move |(other, _)| *other != own).map(|(_, other)| other);
            let below = others().filter(|o| (o.at.0 - x).abs() < o.reach).map(|o| (o.at.1 - o.reach, o.at.1 + o.reach));
            let left = others().filter(|o| (o.at.1 - y).abs() < o.reach).map(|o| (o.at.0 - o.reach, o.at.0 + o.reach));
            let mut children: Vec<Node> = cut((y + point.reach, frame.x_line), below, 0.0).into_iter().map(|(a, b)| Node::line(Role::Xray, (x, a), (x, b), dashed.clone())).collect();
            children.extend(cut((frame.y_line, x - point.reach), left, 0.0).into_iter().rev().map(|(a, b)| Node::line(Role::Xray, (b, y), (a, y), dashed.clone())));
            children.extend([
                Node::line(Role::Xray, (x, frame.x_line), (x, frame.x_line + frame.tick), solid.clone()),
                Node::line(Role::Xray, (frame.y_line - frame.tick, y), (frame.y_line, y), solid.clone()),
            ]);
            children.extend(value(point.x, (x - x_width / 2.0, frame.x_label_y), x_width, (x, "middle")));
            children.extend(value(point.y, (frame.y_label_x - y_width, y_baseline), y_width, (frame.y_label_x, "end")));
            Ok(Node::group(Role::Xray, Attrs::new().set("class", DROP).set("visibility", "hidden").set("pointer-events", "none"), children))
        })
        .collect()
}

/// The scale's gridlines apart from its labels, each in an x-ray group of its own.
pub(crate) fn gridlines_apart(scale: Node, on_hover: bool) -> (Node, Node) {
    let Shape::Group(children) = scale.shape else { return (group(Vec::new(), on_hover), scale) };
    let (lines, rest): (Vec<Node>, Vec<Node>) = children.into_iter().partition(|child| matches!(child.shape, Shape::Line { .. }));
    (group(lines, on_hover), group(rest, on_hover))
}

fn overlaps(a: &Bounds, b: &Bounds) -> bool {
    a.x1 < b.x2 && b.x1 < a.x2 && a.y1 < b.y2 && b.y1 < a.y2
}

/// The x-ray's group: hidden until the card is hovered `on_hover`, else drawn at rest.
fn group(children: Vec<Node>, on_hover: bool) -> Node {
    Node::group(Role::Xray, Attrs::new().set("class", OVER).set_if(on_hover, "visibility", "hidden"), children)
}

/// `node` as x-ray content: no longer a data mark the page's hover could find.
fn xray_role(mut node: Node) -> Node {
    node.role = Role::Xray;
    node.attrs = std::mem::take(&mut node.attrs).without(&["aria-label", "aria-roledescription", "role", "data-dct-role"]);
    if node.attrs.get("class").is_some_and(|class| class.contains("role-mark")) {
        node.attrs = std::mem::take(&mut node.attrs).without(&["class"]);
    }
    if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
        *children = std::mem::take(children).into_iter().map(xray_role).collect();
    }
    node
}

#[cfg(test)]
mod tests {
    use super::cut;

    #[test]
    fn a_gridline_stops_at_each_label_it_would_cross() {
        assert_eq!(cut((0.0, 100.0), [(40.0, 60.0)].into_iter(), 0.0), vec![(0.0, 40.0), (60.0, 100.0)]);
        assert_eq!(cut((0.0, 100.0), [(70.0, 90.0), (-5.0, 10.0), (80.0, 120.0)].into_iter(), 0.0), vec![(10.0, 70.0)]);
        assert_eq!(cut((0.0, 100.0), [(150.0, 160.0)].into_iter(), 0.0), vec![(0.0, 100.0)]);
        // A short piece between two gaps is a stub; the overhang at either end stays.
        assert_eq!(cut((0.0, 100.0), [(3.0, 40.0), (42.0, 97.0)].into_iter(), 5.0), vec![(0.0, 3.0), (97.0, 100.0)]);
    }
}
