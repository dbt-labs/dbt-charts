//! `Placed` items to nodes: one plane's marks (clipped); all text, connectors and enclosures (unclipped) in the foreground, above the data.

use crate::scene_path::scene_path;
use d3rs::shape::{line_path, Curve as D3Curve};
use scene::{Attrs, Node, PathCommand, PathData, Role, Shape, Transform};

use super::model::{Curve, Stroke, Style};
use super::crowd::BADGE_R;
use super::place::{Mark, Placed, TextAnchor, TextBox};
use super::geometry::Connector;
use super::{rule_gray, text, AnnotationCtx, DataMark, Plane};
use crate::labels_expr::colors::Color;
use crate::contract::{aria_attrs, ItemRole, MUTED, ROLE_HEADER};
use bind::tooltip::SEMICOLON_ESCAPE;
use diagnostic::Diagnostic;
use crate::vega_bounds::Bounds;
use crate::pattern::{Clearance, Dot, DotShape, Lattice};

/// Width of a rule's invisible hover target, px: a 1.5px line is too thin to aim at.
const HIT_WIDTH: f64 = 12.0;
/// A halftone's tile: square dots `HALFTONE_DOT` px wide on a diagonal grid `HALFTONE_PITCH` px apart, in whole pixels so
/// no dot smears across two.
const HALFTONE_PITCH: f64 = 4.0;
const HALFTONE_DOT: f64 = 1.0;
/// The canvas a halftone keeps between its dots and the chart's ink or its own text, px.
const HALFTONE_CLEAR: f64 = 1.0;

fn d3_curve(curve: Curve) -> D3Curve {
    match curve {
        Curve::Linear => D3Curve::Linear,
        Curve::Natural => D3Curve::Natural,
    }
}

/// `attrs` stroked in `stroke`, its dash fitted to the `length` of the outline it strokes (`closed`
/// when that outline is a loop).
fn stroked(attrs: Attrs, stroke: &Stroke, length: f64, closed: bool) -> Attrs {
    let attrs = attrs.set("stroke", stroke.color.as_str()).num("stroke-width", stroke.width);
    match &stroke.dasharray {
        Some(dash) => attrs.set("stroke-dasharray", crate::dash::fit_pattern(dash, length, closed)),
        None => attrs,
    }
}

fn rule_line(a: (f64, f64), b: (f64, f64), opacity: f64, stroke: &Stroke) -> Node {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    Node::line(Role::Annotation, a, b, stroked(Attrs::new().set("fill", "none").num("opacity", opacity), stroke, length, false))
}

/// The gray an `auto` rule draws its line and label in; `None` on a fixed
/// stroke. A rule behind the data crosses none of it, so it sees the canvas only.
fn auto_ink(ctx: &AnnotationCtx, p: &Placed) -> Result<Option<String>, Diagnostic> {
    let Some(rule) = p.style.rule.as_ref().filter(|r| r.stroke.color == "auto") else { return Ok(None) };
    let Some(Mark::Segment { a, b }) = p.mark else {
        return Err(Diagnostic::refused("annotation rule gray: an `auto` rule has no line to measure"));
    };
    let canvas = Color::parse(ctx.canvas).ok_or_else(|| Diagnostic::refused(format!("annotation rule gray: canvas `{}` is not a color", ctx.canvas)))?;
    let marks: &[DataMark] = if p.plane == Plane::Foreground { &ctx.occupied } else { &[] };
    let under = rule_gray::crossed(marks, canvas, a, b, rule.stroke.width)?;
    rule_gray::pick(&rule.ladder, &rule.avoid, canvas, &under).map(|g| Some(g.to_string()))
}

/// The stroke a rule is drawn in: its own, or the gray an `auto` rule picks.
fn rule_stroke(ctx: &AnnotationCtx, p: &Placed) -> Result<Stroke, Diagnostic> {
    let rule = p.style.rule();
    Ok(match auto_ink(ctx, p)? {
        Some(color) => Stroke { color, ..rule.stroke.clone() },
        None => rule.stroke.clone(),
    })
}

/// A circled rule number: the digit in the rule's ink on the canvas, outlined in it.
fn badge(ctx: &AnnotationCtx, p: &Placed, center: (f64, f64), stroke: &Stroke) -> Result<Node, Diagnostic> {
    let number = p.number.expect("a badge numbers its rule").to_string();
    let mut style = p.style.text.clone();
    style.font.color = stroke.color.clone();
    let m = text::measure(ctx.fonts, &number, &style)?;
    let digit = TextBox {
        x: center.0 - m.w / 2.0,
        y: center.1 - m.h / 2.0,
        w: m.w,
        h: m.h,
        pad: 0.0,
        ascent: m.ascent,
        anchor: TextAnchor::Middle,
        lines: vec![number],
        line_h: m.h,
    };
    let ring = Node::circle(
        Role::Annotation,
        center,
        BADGE_R,
        stroked(Attrs::new().set("fill", ctx.canvas).num("opacity", p.style.rule().opacity), stroke, std::f64::consts::TAU * BADGE_R, true),
    );
    let children = [vec![ring], text::nodes(&digit, &style, None)].concat();
    Ok(Node::group(Role::Annotation, Attrs::new().set("data-dbt-annotation-rule-tip", rule_tip(ctx, p)), children))
}

/// The front-end tooltip wire for a rule: its full label as the header, its anchor value beneath
/// (`chart_interactivity.js` parses it as it does a mark's `aria-label`).
fn rule_tip(ctx: &AnnotationCtx, p: &Placed) -> String {
    let ann = ctx.annotations.iter().find(|a| a.index == p.index).expect("a placed item comes from an annotation");
    let label = p.label.replace(';', &SEMICOLON_ESCAPE.to_string());
    format!("{ROLE_HEADER}{label};{MUTED}: {}", ann.tip_text())
}

/// What a rule's hover emphasis finds its pieces by: one id per rule per chart panel.
fn rule_id(ctx: &AnnotationCtx, p: &Placed) -> String {
    format!("{}-{}", ctx.clip_id, p.index)
}

/// The invisible hit lines of every rule, along its drawn line and its extension to its label.
fn hits(ctx: &AnnotationCtx, items: &[Placed]) -> Option<Node> {
    let lines: Vec<Node> = items
        .iter()
        .flat_map(|p| {
            let Some(Mark::Segment { a, b }) = p.mark else { return Vec::new() };
            let attrs = Attrs::new()
                .set("stroke", "#000")
                .num("stroke-width", HIT_WIDTH)
                .num("opacity", 0.0)
                .set("data-dbt-annotation-rule", rule_id(ctx, p))
                .set("data-dbt-annotation-rule-tip", rule_tip(ctx, p));
            [[a, b]].into_iter().chain(p.stem).map(|[a, b]| Node::line(Role::Annotation, a, b, attrs.clone())).collect()
        })
        .collect();
    (!lines.is_empty()).then(|| Node::group(Role::Annotation, Attrs::new().set("class", "annotations-hits").set("aria-hidden", "true"), lines).translate(ctx.plot.x, ctx.plot.y))
}

/// A band whose value span runs to the tear: the rect's fill with its torn edge.
fn torn_band(cubics: &[crate::plot::tear::Cubic], far: f64, style: &Style) -> Node {
    let d = crate::plot::tear::torn_fill(cubics, far, false);
    let attrs = Attrs::new().set("fill", style.rect().fill.as_str()).num("opacity", style.rect().opacity);
    let attrs = match &style.rect().stroke {
        Some(stroke) => stroked(attrs, stroke, d.length(), true),
        None => attrs,
    };
    Node::path(Role::Annotation, d, attrs)
}

/// A rect whose fill paints as a halftone: its fill color in dots on a tile whose origin sits on a whole pixel of the chart, and
/// a mask that shows the rect snapped in to the tile's pixels and hides, whole, every dot within [`HALFTONE_CLEAR`] of the
/// chart's ink or the item's own text, so no dot touches a mark or a letter and none is cut.
fn halftone(ctx: &AnnotationCtx, p: &Placed, (x, y, w, h): (f64, f64, f64, f64)) -> Node {
    let rect = p.style.rect();
    let id = format!("{}-{}-halftone", ctx.clip_id, p.index);
    let mask_id = format!("{id}-clear");
    let dot = |at: f64| Node::rect(Role::Chrome, (at, at, HALFTONE_DOT, HALFTONE_DOT), Attrs::new().set("fill", rect.fill.as_str()));
    let snap_in = |at: f64, offset: f64, round: fn(f64) -> f64| round(offset + at) - offset;
    let origin = (snap_in(x, ctx.plot.x, f64::ceil), snap_in(y, ctx.plot.y, f64::ceil));
    let shown = scene::Bounds { x1: origin.0, y1: origin.1, x2: snap_in(x + w, ctx.plot.x, f64::floor), y2: snap_in(y + h, ctx.plot.y, f64::floor) };
    let tile = Shape::Pattern { w: HALFTONE_PITCH, h: HALFTONE_PITCH, transform: Some(Transform::Translate { x: origin.0, y: origin.1 }), children: vec![dot(0.0), dot(HALFTONE_PITCH / 2.0)] };
    let tile = Node::new(Role::Chrome, Attrs::new().set("id", id.as_str()).set("patternUnits", "userSpaceOnUse"), tile);
    let lattice = Lattice { tile: (HALFTONE_PITCH, HALFTONE_PITCH), dots: [0.0, HALFTONE_PITCH / 2.0].map(|at| Dot { center: (at + HALFTONE_DOT / 2.0, at + HALFTONE_DOT / 2.0), shape: DotShape::Square(HALFTONE_DOT) }).to_vec() };
    let region = Bounds::new(x - HALFTONE_CLEAR, y - HALFTONE_CLEAR, x + w + HALFTONE_CLEAR, y + h + HALFTONE_CLEAR);
    let own_text = p.text.iter().map(|b| label_strip((x, y, w, h), b));
    let clear: Vec<Clearance> = ctx.inked.iter().cloned().chain(own_text).filter(|m| m.touches(&region)).flat_map(|m| clearances(&m)).collect();
    let mut kept = vec![Node::rect(Role::Chrome, (shown.x1, shown.y1, shown.x2 - shown.x1, shown.y2 - shown.y1), Attrs::new().set("fill", "#fff"))];
    let half = HALFTONE_DOT / 2.0;
    kept.extend(lattice.touched(origin, &shown, &clear).iter().map(|d| Node::rect(Role::Chrome, (d.center.0 - half, d.center.1 - half, HALFTONE_DOT, HALFTONE_DOT), Attrs::new().set("fill", "#000"))));
    let mask = Node::new(Role::Chrome, Attrs::new().set("id", mask_id.as_str()), Shape::Mask { region: (x, y, w, h), children: kept });
    let attrs = Attrs::new().set("fill", format!("url(#{id})")).set("mask", format!("url(#{mask_id})"));
    let attrs = if rect.opacity < 1.0 { attrs.num("opacity", rect.opacity) } else { attrs };
    let attrs = match &rect.stroke {
        Some(stroke) => stroked(attrs, stroke, crate::dash::rect_perimeter(w, h, 0.0), true),
        None => attrs,
    };
    let defs = Node::new(Role::Chrome, Attrs::new(), Shape::Defs(vec![tile, mask]));
    Node::group(Role::Annotation, Attrs::new(), vec![defs, Node::rect(Role::Annotation, (x, y, w, h), attrs)])
}

/// What a halftone keeps clear for its own text: a label inside the rect clears a strip across it, from the edge nearest the
/// label to the label's far side, so no dots frame the letters; a label outside clears its own box.
fn label_strip((x, y, w, h): (f64, f64, f64, f64), b: &TextBox) -> DataMark {
    let inside = b.x < x + w && b.x + b.w > x && b.y < y + h && b.y + b.h > y;
    if !inside {
        return DataMark::rect(b.x, b.y, b.w, b.h);
    }
    let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    let nearest = [cy - y, y + h - cy, cx - x, x + w - cx];
    let edge = (0..4).min_by(|&i, &j| nearest[i].total_cmp(&nearest[j])).expect("four edges");
    match edge {
        0 => DataMark::rect(x, y, w, b.y + b.h - y),
        1 => DataMark::rect(x, b.y, w, y + h - b.y),
        2 => DataMark::rect(x, y, b.x + b.w - x, h),
        _ => DataMark::rect(b.x, y, x + w - b.x, h),
    }
}

/// The shapes a halftone hides the dots of for one piece of ink: the ink grown by [`HALFTONE_CLEAR`] on every side.
fn clearances(m: &DataMark) -> Vec<Clearance> {
    let edges = |points: &[(f64, f64)], width: f64| points.windows(2).map(|pair| Clearance::Capsule { from: pair[0], to: pair[1], width }).collect::<Vec<_>>();
    match m {
        DataMark::Box(b) => vec![Clearance::Box(scene::Bounds { x1: b.x1 - HALFTONE_CLEAR, y1: b.y1 - HALFTONE_CLEAR, x2: b.x2 + HALFTONE_CLEAR, y2: b.y2 + HALFTONE_CLEAR })],
        DataMark::Line { points, width } => edges(points, width + 2.0 * HALFTONE_CLEAR),
        DataMark::Polygon(ring) => {
            let closed: Vec<(f64, f64)> = ring.iter().chain(ring.first()).copied().collect();
            [vec![Clearance::Polygon(ring.clone())], edges(&closed, 2.0 * HALFTONE_CLEAR)].concat()
        }
        DataMark::Tinted(inner, ..) => clearances(inner),
    }
}

/// One mark in the style slot its kind reads: a segment is the rule, a rect
/// the band or enclosure rect, a polyline the trend line, an area its
/// interval, a circle the enclosure.
fn mark(m: &Mark, style: &Style) -> Node {
    match m {
        Mark::Segment { a, b } => rule_line(*a, *b, style.rule().opacity, &style.rule().stroke),
        Mark::Rect { x, y, w, h } => {
            let attrs = Attrs::new().set("fill", style.rect().fill.as_str()).num("opacity", style.rect().opacity);
            let attrs = match &style.rect().stroke {
                Some(stroke) => stroked(attrs, stroke, crate::dash::rect_perimeter(*w, *h, 0.0), true),
                None => attrs,
            };
            Node::rect(Role::Annotation, (*x, *y, *w, *h), attrs)
        }
        Mark::Polyline(points) => {
            let d = scene_path(&line_path(std::slice::from_ref(points), d3_curve(style.line().curve)));
            let attrs = stroked(Attrs::new().set("fill", "none").num("opacity", style.line().opacity), &style.line().stroke, d.length(), false);
            Node::path(Role::Annotation, d, attrs)
        }
        Mark::Area { hi, lo } => {
            let curve = d3_curve(style.line().curve);
            let back: Vec<(f64, f64)> = lo.iter().rev().copied().collect();
            let mut d = scene_path(&line_path(std::slice::from_ref(hi), curve)).0;
            let mut back_commands = scene_path(&line_path(&[back], curve)).0.into_iter();
            let Some(PathCommand::M(x, y)) = back_commands.next() else { panic!("an area's lower edge starts with a moveto") };
            d.push(PathCommand::L(x, y));
            d.extend(back_commands);
            d.push(PathCommand::Z);
            let attrs = Attrs::new().set("fill", style.area().fill.as_str()).num("opacity", style.area().opacity);
            Node::path(Role::Annotation, PathData(d), attrs)
        }
        Mark::Circle { c, r } => Node::circle(
            Role::Annotation,
            *c,
            *r,
            stroked(Attrs::new().set("fill", "none").num("opacity", style.circle().opacity), &style.circle().stroke, std::f64::consts::TAU * *r, true),
        ),
    }
}

fn connector(c: &Connector, style: &Style) -> Vec<Node> {
    let start = PathData::new().move_to(c.from.0, c.from.1);
    let d = match c.control {
        // d3-path's compact form has no quadratic: elevate it to the cubic that draws the same curve.
        Some(q) => {
            let toward = |p: (f64, f64)| (p.0 + 2.0 / 3.0 * (q.0 - p.0), p.1 + 2.0 / 3.0 * (q.1 - p.1));
            let (c1, c2) = (toward(c.from), toward(c.to));
            PathData(vec![PathCommand::M(c.from.0, c.from.1), PathCommand::C(c1.0, c1.1, c2.0, c2.1, c.to.0, c.to.1)])
        }
        None => start.line_to(c.to.0, c.to.1),
    };
    let line = stroked(Attrs::new().set("fill", "none").num("opacity", style.line().opacity), &style.line().stroke, d.length(), false)
        .set("aria-hidden", "true");
    let mut nodes = vec![Node::path(Role::Annotation, d, line)];
    if let Some([a, b, t]) = c.arrow {
        let d = PathData::new().move_to(a.0, a.1).line_to(b.0, b.1).line_to(t.0, t.1).close();
        nodes.push(Node::path(
            Role::Annotation,
            d,
            Attrs::new().set("fill", style.line().stroke.color.as_str()).num("opacity", style.line().opacity).set("aria-hidden", "true"),
        ));
    }
    nodes
}

fn plane_name(plane: Plane) -> &'static str {
    match plane {
        Plane::Background => "background",
        Plane::Foreground => "foreground",
    }
}

/// The item's one accessible node goes on its text when it has text, else
/// on its marks; whatever does not carry it is hidden. A rule's pieces name their rule so hover
/// can lift them together, and its `hover` piece (its label) answers with the rule's tooltip.
fn item(ctx: &AnnotationCtx, p: &Placed, accessible: bool, hover: bool, children: Vec<Node>) -> Result<Node, Diagnostic> {
    let attrs = if accessible {
        aria_attrs(Some(&p.label), ItemRole::Annotation)?
    } else {
        Attrs::new().set("aria-hidden", "true")
    };
    let attrs = if matches!(p.mark, Some(Mark::Segment { .. })) {
        let attrs = attrs.set("data-dbt-annotation-rule", rule_id(ctx, p));
        if hover { attrs.set("data-dbt-annotation-rule-tip", rule_tip(ctx, p)) } else { attrs }
    } else {
        attrs
    };
    Ok(Node::group(Role::Annotation, attrs, children))
}

/// Records `WARN-ANNOTATION-NOTE-MOVED` for a note whose text left its side
/// with no connector back to its anchor.
fn warn_strayed(ctx: &AnnotationCtx, p: &Placed) {
    diagnostic::warn(Diagnostic::new(
        &diagnostic::codes::WARN_ANNOTATION_NOTE_MOVED,
        [("chart_id", serde_json::Value::String(ctx.chart_id.to_string())), ("index", serde_json::Value::from(p.index))],
    ));
}

pub(crate) fn nodes(ctx: &AnnotationCtx, items: &[Placed], plane: Plane) -> Result<Vec<Node>, Diagnostic> {
    let mut out = Vec::new();
    if plane == Plane::Background && !items.is_empty() {
        // The plot clip would halve a rule drawn on the plot edge.
        let half = items
            .iter()
            .filter(|p| matches!(p.mark, Some(Mark::Segment { .. })))
            .map(|p| p.style.rule().stroke.width / 2.0)
            .fold(0.0, f64::max);
        let clip = Node::rect(Role::Chrome, (-half, -half, ctx.plot.w + 2.0 * half, ctx.plot.h + 2.0 * half), Attrs::new());
        out.push(Node::new(Role::Chrome, Attrs::new().set("id", ctx.clip_id.as_str()), Shape::ClipPath(vec![clip])));
        // Under every annotation and, by paint order, under the chart's marks, so a datum answers first.
        out.extend(hits(ctx, items));
    }
    let mine: Vec<&Placed> = items.iter().filter(|p| p.plane == plane).collect();
    // Text, connectors and enclosures follow where the text lands, which the
    // data drawn by the foreground call decides, so they all draw there.
    let fore: Vec<&Placed> = if plane == Plane::Foreground { items.iter().collect() } else { Vec::new() };
    let texts: Vec<&Placed> = fore.iter().copied().filter(|p| p.text.is_some()).collect();
    if mine.is_empty() && fore.is_empty() {
        return Ok(out);
    }
    let mut marks = Vec::new();
    // Tints first so a rule or trend line never sits under a band's fill.
    let tint = |m: &Mark| matches!(m, Mark::Rect { .. } | Mark::Area { .. });
    for p in &mine {
        let tints: Vec<&Mark> = [&p.interval, &p.mark].into_iter().flatten().filter(|m| tint(m)).collect();
        if tints.is_empty() {
            continue;
        }
        let whole = p.enclosure.is_none() && p.connector.is_none() && p.mark.as_ref().is_none_or(tint);
        let nodes = tints.into_iter().map(|m| match (&p.torn, m) {
            (Some((cubics, far)), Mark::Rect { .. }) => torn_band(cubics, *far, p.style),
            (None, Mark::Rect { x, y, w, h }) if p.style.rect().halftone => halftone(ctx, p, (*x, *y, *w, *h)),
            _ => mark(m, p.style),
        });
        marks.push(item(ctx, p, whole && p.text.is_none(), false, nodes.collect())?);
    }
    for p in &mine {
        let Some(lines) = p.mark.as_ref().filter(|m| !tint(m)) else { continue };
        let accessible = p.text.is_none() && p.enclosure.is_none() && p.connector.is_none();
        let line = match (auto_ink(ctx, p)?, lines) {
            (Some(color), Mark::Segment { a, b }) => {
                let rule = p.style.rule();
                rule_line(*a, *b, rule.opacity, &Stroke { color, ..rule.stroke.clone() })
            }
            _ => mark(lines, p.style),
        };
        marks.push(item(ctx, p, accessible, false, vec![line])?);
    }
    // Connectors and enclosures overhang the plot like text, so they are never clipped.
    let mut links = Vec::new();
    for p in &fore {
        if p.enclosure.is_none() && p.connector.is_none() && p.stem.is_none() && p.badges.is_empty() {
            continue;
        }
        let lines = p.mark.as_ref().is_some_and(|m| !tint(m));
        let mut children = Vec::new();
        if let Some(e) = &p.enclosure {
            children.push(mark(e, p.style));
        }
        if let Some(c) = &p.connector {
            children.extend(connector(c, p.style));
        }
        if p.stem.is_some() || !p.badges.is_empty() {
            let stroke = rule_stroke(ctx, p)?;
            if let Some([a, b]) = p.stem {
                children.push(rule_line(a, b, p.style.rule().opacity, &stroke));
            }
            for &center in &p.badges {
                children.push(badge(ctx, p, center, &stroke)?);
            }
        }
        links.push(item(ctx, p, p.text.is_none() && !lines, false, children)?);
    }
    // One warning per annotation: the sink keeps one of each, so the panels of a faceted chart share it.
    for p in fore.iter().filter(|p| p.left_out) {
        diagnostic::warn(diagnostic::diag::warn_annotation_text_left_out(ctx.chart_id, p.index.to_string()));
    }
    if fore.iter().any(|p| p.number.is_some()) {
        diagnostic::warn(Diagnostic::new(
            &diagnostic::codes::WARN_ANNOTATION_RULE_LABELS_NUMBERED,
            [("chart_id", serde_json::Value::String(ctx.chart_id.to_string()))],
        ));
    }
    let mut labels = Vec::new();
    for p in &texts {
        if p.strayed {
            warn_strayed(ctx, p);
        }
        if let Some(b) = &p.text {
            let halo = if matches!(p.enclosure, Some(Mark::Rect { .. })) { &p.style.rect().fill } else { ctx.canvas };
            let bounds = Bounds::new(b.x, b.y, b.x + b.w, b.y + b.h);
            let haloed = !p.style.text.halo_over_marks || ctx.occupied.iter().any(|m| m.overlaps(&bounds));
            let mut style = p.style.text.clone();
            if style.font.color == "auto" {
                style.font.color = auto_ink(ctx, p)?.ok_or_else(|| Diagnostic::refused("annotation text: `auto` color on a fixed rule"))?;
            }
            labels.push(item(ctx, p, true, true, text::nodes(b, &style, haloed.then_some(halo)))?);
        }
    }
    let layer = |name: &'static str, children| Node::group(Role::Annotation, Attrs::new().set("class", name), children);
    let marks_group = Node::group(
        Role::Annotation,
        Attrs::new().set("class", "annotations-marks").set("clip-path", format!("url(#{})", ctx.clip_id)),
        marks,
    );
    out.push(
        Node::group(
            Role::Annotation,
            Attrs::new().set("class", format!("annotations annotations-{}", plane_name(plane))),
            vec![marks_group, layer("annotations-links", links), layer("annotations-text", labels)],
        )
        .translate(ctx.plot.x, ctx.plot.y),
    );
    Ok(out)
}
