//! The x-ray: a chart's value scale. On a page that ships the hover runtime it is drawn hidden and shows while the pointer
//! is over its card; a static render draws it at rest.
//!
//! One group per plot, over the marks: the gridlines cut where they would cross a bar, so each meets the bar's ink, and the
//! scale labels beside them. It takes [`Role::Xray`], which no placement reads, so nothing else drawn moves.

use crate::plot::band_axis::CRISP;
use crate::plot::cartesian::Ink;
use crate::plot::label::{vega_baseline, Baseline};
use crate::plot::value_axis::PlacedRung;
use bind::bound::{Side, Xray};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Bounds, Node, Role, Shape};

/// The class the hover stylesheet shows the x-ray by.
const OVER: &str = "role-xray-over";

/// The x-ray over `bars`, the base layer's bars, at the value axis's rungs thinned to the theme's most gridlines, its
/// labels on the value axis's `side`. A gridline runs the bars' extent and the overhang past it, stopping where it would
/// cross a bar's ink (each bar less `edge`, the half of its outline its knockout takes inside its edge) or a resting
/// label's box (`resting`); an upright gridline also leaves out its stretch between two bars that both cross it closer
/// than half a scale label's height. The zero line
/// runs whole, past resting labels too, centered on the bars' base so it covers their outline there; a plot with a resting zero
/// rule (`ruled`) draws none of its own. A scale label that would meet a resting
/// label is left out. When names sit above horizontal bars, `cap_top` is where the first name's capitals begin, which the zero line reaches up to.
pub(crate) fn scale(xray: &Xray, side: Side, rungs: &[PlacedRung], bars: &[Bounds], edge: f64, resting: &[Bounds], cap_top: Option<f64>, ruled: bool, book: &FontBook) -> Result<Option<Node>, Diagnostic> {
    let Some(marks) = bars.iter().copied().reduce(Bounds::union) else { return Ok(None) };
    let ink = Ink::of(&xray.face)?;
    let size = ink.size;
    let (reach, gap) = (xray.overhang, xray.inset);
    let (mut lines, mut labels) = (Vec::new(), Vec::new());
    let drawn = thinned(rungs, xray.lines);
    let widths = drawn.iter().map(|rung| book.run(&rung.text, &ink.font()).map(|run| run.advance).map_err(diag::err_internal)).collect::<Result<Vec<_>, _>>()?;
    // A column of labels aligns on its right edge, as an axis's do, wherever it stands.
    let column = widths.iter().copied().fold(0.0, f64::max);
    for (rung, width) in drawn.into_iter().zip(widths) {
        let zero = rung.value == 0.0;
        let stroke = if zero { xray.zero_width } else { xray.grid.width };
        let paint = Attrs::new().set("stroke", xray.grid.color.as_str()).num("stroke-width", stroke);
        // A resting label leaves out every gridline but zero whose ink would come within the inset of it.
        let near = gap + stroke / 2.0;
        let (segments, label, at, anchor) = match side {
            Side::Left | Side::Right => {
                let y = if zero { rung.y.round() } else { rung.y.round() + CRISP };
                let crossed = bars.iter().filter(|bar| !zero && bar.y1 < y && y < bar.y2).map(|bar| (bar.x1 + edge, bar.x2 - edge));
                let labeled = resting.iter().filter(|label| !zero && label.y1 - near < y && y < label.y2 + near).map(|label| (label.x1 - gap, label.x2 + gap));
                let segments: Vec<_> = cut((marks.x1 - reach, marks.x2 + reach), crossed.chain(labeled)).into_iter().map(|(a, b)| ((a, y), (b, y))).collect();
                let x = match side {
                    Side::Left => marks.x1 - reach - gap,
                    _ => marks.x2 + reach + gap + column,
                };
                let (anchor, x1) = ("end", x - width);
                let label = Bounds { x1, y1: y - size / 2.0, x2: x1 + width, y2: y + size / 2.0 };
                (segments, label, (x, vega_baseline(y, Baseline::Middle, size)), anchor)
            }
            Side::Top | Side::Bottom => {
                let x = if zero { rung.x.round() - 0.5 } else { rung.x.round() + CRISP };
                let mut crossing: Vec<&Bounds> = bars.iter().filter(|bar| !zero && bar.x1 < x && x < bar.x2).collect();
                crossing.sort_by(|a, b| a.y1.total_cmp(&b.y1));
                // Two crossing bars with no other bar between them and a gap under half a scale label's height leave the line
                // out of that gap: it would show only as a stub.
                let between = crossing.windows(2).filter(|pair| pair[1].y1 - pair[0].y2 < size / 2.0 && !bars.iter().any(|bar| bar.y1 >= pair[0].y2 && bar.y2 <= pair[1].y1)).map(|pair| (pair[0].y2 - edge, pair[1].y1 + edge));
                let crossed = crossing.iter().map(|bar| (bar.y1 + edge, bar.y2 - edge));
                let labeled = resting.iter().filter(|label| !zero && label.x1 - near < x && x < label.x2 + near).map(|label| (label.y1 - gap, label.y2 + gap));
                let top = cap_top.filter(|_| zero).map_or(marks.y1 - reach, |cap| cap.min(marks.y1 - reach));
                let segments: Vec<_> = cut((top, marks.y2 + reach), crossed.chain(between).chain(labeled)).into_iter().map(|(a, b)| ((x, a), (x, b))).collect();
                let (label, at) = match side {
                    Side::Top => {
                        let bottom = marks.y1 - reach - gap;
                        (Bounds { x1: x - width / 2.0, y1: bottom - size, x2: x + width / 2.0, y2: bottom }, (x, vega_baseline(bottom, Baseline::Bottom, size)))
                    }
                    _ => {
                        let top = marks.y2 + reach + gap;
                        (Bounds { x1: x - width / 2.0, y1: top, x2: x + width / 2.0, y2: top + size }, (x, vega_baseline(top, Baseline::Top, size)))
                    }
                };
                (segments, label, at, "middle")
            }
        };
        // The resting zero rule stands at zero already: the scale only labels it.
        lines.extend(segments.into_iter().filter(|_| !(zero && ruled)).map(|(a, b)| Node::line(Role::Xray, a, b, paint.clone())));
        if !resting.iter().any(|other| other.x1 < label.x2 && label.x1 < other.x2 && other.y1 < label.y2 && label.y1 < other.y2) {
            labels.push(Node::text(Role::Xray, at, ink.attrs(Some(anchor)), rung.text.as_str(), label));
        }
    }
    lines.extend(labels);
    Ok(Some(group(lines, xray.on_hover)))
}

/// The rungs the x-ray draws: every `k`-th from zero (else from the first), `k` the least that keeps at most `most`.
fn thinned(rungs: &[PlacedRung], most: usize) -> Vec<&PlacedRung> {
    let origin = rungs.iter().position(|rung| rung.value == 0.0).unwrap_or(0);
    let picked = |k: usize| rungs.iter().enumerate().filter(|(at, _)| at.abs_diff(origin) % k == 0).map(|(_, rung)| rung).collect::<Vec<_>>();
    (1..=rungs.len().max(1)).map(picked).find(|kept| kept.len() <= most).unwrap_or_default()
}

/// The span `whole` less every span `gaps` takes out of it, in order.
fn cut(whole: (f64, f64), gaps: impl Iterator<Item = (f64, f64)>) -> Vec<(f64, f64)> {
    let mut gaps: Vec<(f64, f64)> = gaps.filter(|(a, b)| *b > whole.0 && *a < whole.1).collect();
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept = Vec::new();
    let mut from = whole.0;
    for (a, b) in gaps {
        if a > from {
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
    group(nodes.into_iter().map(xray_role).collect(), on_hover)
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
        assert_eq!(cut((0.0, 100.0), [(40.0, 60.0)].into_iter()), vec![(0.0, 40.0), (60.0, 100.0)]);
        assert_eq!(cut((0.0, 100.0), [(70.0, 90.0), (-5.0, 10.0), (80.0, 120.0)].into_iter()), vec![(10.0, 70.0)]);
        assert_eq!(cut((0.0, 100.0), [(150.0, 160.0)].into_iter()), vec![(0.0, 100.0)]);
    }
}
