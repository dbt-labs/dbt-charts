//! Anchor geometry to plot-relative pixel geometry, and text placement
//! against it. Everything here is computed in channel space `(a, b)` (x
//! channel, y channel) and swapped to screen space once.

use bind::context::Context;
use super::axis_map::{AxisMap, Site};
use super::model::{Align, Anchor, Annotation, Connector as ConnectorKind, Curve, Edge, Enclose, Kind, Position, Style, YAxis};
use super::text::{self, Block};
use super::geometry::{self, connector, cut_curve, Connector};
use super::{AnnotationCtx, Orientation, Plane};
use diagnostic::Diagnostic;
use super::spot::{best_spot, overlap, EPS};
use crate::vega_bounds::Bounds;

/// Text-to-geometry gap, px.
pub(crate) const GAP: f64 = geometry::GAP;
/// How far text that moves keeps off what it moved off, px.
pub(crate) const CLEAR: f64 = 2.0 * GAP;
/// How far text keeps off tick labels beside the plot.
const AXIS_GAP: f64 = 8.0;
/// How many connector lengths off its point a note's text may move to find a clear spot.
const NEAR_LENGTHS: f64 = 4.0;

#[derive(Debug, Clone)]
pub(crate) struct Placed<'a> {
    pub index: usize,
    pub plane: Plane,
    /// The accessible name.
    pub label: String,
    pub style: &'a Style,
    /// `None` for a note.
    pub mark: Option<Mark>,
    /// A trend's interval area, painted under its line.
    pub interval: Option<Mark>,
    /// The circle or rect around a note's anchor.
    pub enclosure: Option<Mark>,
    pub text: Option<TextBox>,
    pub connector: Option<Connector>,
    /// The axis the collision pass slides the text along.
    pub slide: Slide,
    /// The padding of the rect enclosing the text, which moves with it.
    pub inset: Option<f64>,
    /// The note anchor its connector runs from.
    pub tether: Option<Tether>,
    /// What the text was placed against, to place it again elsewhere.
    pub spot: Option<Spot>,
    /// A note's text left its edge for another side and has no connector.
    pub strayed: bool,
    /// A band's text found no spot clear of the chart and other text, so it draws none.
    pub left_out: bool,
    /// A rule label placed by `crowd`: later passes keep it where it is.
    pub settled: bool,
    /// A rule's solid run from its end to its own label, which the plot clip does not cut.
    pub stem: Option<[(f64, f64); 2]>,
    /// The circled rule number, then its entry in the key, when crowded labels were numbered.
    pub badges: Vec<(f64, f64)>,
    /// The tear a band's unset value span ends on, in place of its flat rect edge, and the flat
    /// edge's coordinate.
    pub torn: Option<(Vec<crate::plot::tear::Cubic>, f64)>,
    /// The rule's number, one-based, when crowded labels were numbered.
    pub number: Option<usize>,
}

/// A text's placement inputs: its geometry, the position it took there, its
/// size and its authored nudge.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Spot {
    pub geom: Geom,
    pub pos: Position,
    pub size: (f64, f64),
    pub nudge: (f64, f64),
    /// A band label overlaid along an edge stays centered on its band but never crosses the plot's side edges.
    pub in_plot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slide {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tether {
    pub point: (f64, f64),
    /// How far off `point` the connector starts: an enclosing circle's radius, else the point marker's.
    pub reach: f64,
    pub arrow: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    Segment { a: (f64, f64), b: (f64, f64) },
    Rect { x: f64, y: f64, w: f64, h: f64 },
    Polyline(Vec<(f64, f64)>),
    Area { hi: Vec<(f64, f64)>, lo: Vec<(f64, f64)> },
    Circle { c: (f64, f64), r: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextAnchor {
    Start,
    Middle,
    End,
}

/// A placed text box in screen px: the box, its inner padding, the run's
/// ascent and which box edge the text is anchored to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub pad: f64,
    pub ascent: f64,
    pub anchor: TextAnchor,
    pub lines: Vec<String>,
    pub line_h: f64,
}

/// What text is placed against, in screen px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Geom {
    HSeg { y: f64, x0: f64, x1: f64 },
    VSeg { x: f64, y0: f64, y1: f64 },
    Rect { x0: f64, y0: f64, x1: f64, y1: f64 },
    /// `reach` is the extra gap past the point (an enclosing circle's radius).
    Point { x: f64, y: f64, reach: f64 },
}

impl Geom {
    fn extent(self) -> (f64, f64, f64, f64) {
        match self {
            Geom::HSeg { y, x0, x1 } => (x0, y, x1, y),
            Geom::VSeg { x, y0, y1 } => (x, y0, x, y1),
            Geom::Rect { x0, y0, x1, y1 } => (x0, y0, x1, y1),
            Geom::Point { x, y, .. } => (x, y, x, y),
        }
    }
}

#[derive(Clone, Copy)]
enum Pin {
    Lo,
    Mid,
    Hi,
}

/// The box's leading coordinate along `[a0, a1]`. Along a side with length
/// the box sits within it; at a point, before (start), on (center) or after
/// (end) it.
fn along(a0: f64, a1: f64, size: f64, align: Align) -> (f64, Pin) {
    if a1 > a0 {
        match align {
            Align::Start => (a0, Pin::Lo),
            Align::Center => ((a0 + a1) / 2.0 - size / 2.0, Pin::Mid),
            Align::End => (a1 - size, Pin::Hi),
        }
    } else {
        match align {
            Align::Start => (a0 - size, Pin::Hi),
            Align::Center => (a0 - size / 2.0, Pin::Mid),
            Align::End => (a0, Pin::Lo),
        }
    }
}

fn anchor_of(pin: Pin) -> TextAnchor {
    match pin {
        Pin::Lo => TextAnchor::Start,
        Pin::Mid => TextAnchor::Middle,
        Pin::Hi => TextAnchor::End,
    }
}

/// The box origin and text-anchor for a `(w, h)` box against `g`, before
/// `dx`/`dy`.
pub(crate) fn place_box(g: Geom, (w, h): (f64, f64), pos: Position) -> (f64, f64, TextAnchor) {
    let (gx0, gy0, gx1, gy1) = g.extent();
    let reach = match g {
        Geom::Point { reach, .. } => reach,
        _ => 0.0,
    };
    let gap = GAP + reach;
    if !pos.overlay {
        return match pos.edge {
            Edge::Top | Edge::Bottom => {
                let (x, pin) = along(gx0, gx1, w, pos.align);
                let y = if pos.edge == Edge::Top { gy0 - gap - h } else { gy1 + gap };
                (x, y, anchor_of(pin))
            }
            Edge::Left => (gx0 - gap - w, along(gy0, gy1, h, pos.align).0, TextAnchor::End),
            Edge::Right => (gx1 + gap, along(gy0, gy1, h, pos.align).0, TextAnchor::Start),
        };
    }
    match g {
        Geom::Point { x, y, .. } => (x - w / 2.0, y - h / 2.0, TextAnchor::Middle),
        Geom::HSeg { y, x0, x1 } => {
            let (x, pin) = along(x0, x1, w, pos.align);
            (x, y - h / 2.0, anchor_of(pin))
        }
        Geom::VSeg { x, y0, y1 } => (x - w / 2.0, along(y0, y1, h, pos.align).0, TextAnchor::Middle),
        Geom::Rect { x0, y0, x1, y1 } => match pos.edge {
            Edge::Top | Edge::Bottom => {
                let (x, pin) = along(x0, x1, w, pos.align);
                let y = if pos.edge == Edge::Top { y0 + GAP } else { y1 - GAP - h };
                (x, y, anchor_of(pin))
            }
            Edge::Left => (x0 + GAP, along(y0, y1, h, pos.align).0, TextAnchor::Start),
            Edge::Right => (x1 - GAP - w, along(y0, y1, h, pos.align).0, TextAnchor::End),
        },
    }
}

fn screen(o: Orientation, a: f64, b: f64) -> (f64, f64) {
    match o {
        Orientation::Vertical => (a, b),
        Orientation::Horizontal => (b, a),
    }
}

/// An unset span runs the plot's full extent, not the scale's range: a torn baseline pads the
/// value scale's range short of the plot edge where the tear is drawn.
fn span_or_full(map: &AxisMap, anchor: &Option<Anchor>, full: (f64, f64), site: &Site) -> Result<Option<(f64, f64)>, Diagnostic> {
    match anchor {
        Some(a) => map.span(a, site),
        None => Ok(Some(full)),
    }
}

/// The plot's full extent along the value channel.
fn value_extent(ctx: &AnnotationCtx) -> (f64, f64) {
    match ctx.orientation {
        Orientation::Vertical => (0.0, ctx.plot.h),
        Orientation::Horizontal => (0.0, ctx.plot.w),
    }
}

fn point_of(anchor: &Option<Anchor>) -> &Anchor {
    anchor.as_ref().expect("validate guarantees a point anchor")
}

/// Clips `(lo, hi)` to `[0, max]`; `None` when nothing is left.
fn clip(lo: f64, hi: f64, max: f64) -> Option<(f64, f64)> {
    let (lo, hi) = (lo.max(0.0), hi.min(max));
    (hi > lo).then_some((lo, hi))
}

/// The mark and the geometry its text is placed against.
type Shape = (Option<Mark>, Option<Geom>);

fn rule_shape(ann: &Annotation, ctx: &AnnotationCtx, b_map: &AxisMap, site: &Site) -> Result<Option<Shape>, Diagnostic> {
    let (w, h) = (ctx.plot.w, ctx.plot.h);
    let on_y = ann.y.as_ref().is_some_and(Anchor::is_point);
    // `at` is the rule's coordinate on the channel it is anchored to; `span`
    // runs along the other channel.
    let (at, span) = if on_y {
        let Some(at) = b_map.at(point_of(&ann.y), site)? else { return Ok(None) };
        let Some(span) = span_or_full(&ctx.x, &ann.x, ctx.x.range_px(), site)? else { return Ok(None) };
        (at, span)
    } else {
        let Some(at) = ctx.x.at(point_of(&ann.x), site)? else { return Ok(None) };
        let full = match &ctx.tear {
            Some(tear) => {
                let across = crate::plot::tear::torn_across_at(&tear.cubics, at);
                if tear.inward < 0.0 { (0.0, across) } else { (across, ctx.plot.h) }
            }
            None => value_extent(ctx),
        };
        let Some(span) = span_or_full(b_map, &ann.y, full, site)? else { return Ok(None) };
        (at, span)
    };
    // A y rule on a vertical chart, or an x rule on a horizontal one, runs across.
    let horizontal = on_y == (ctx.orientation == Orientation::Vertical);
    let (cross_max, along_max) = if horizontal { (h, w) } else { (w, h) };
    let clipped = (0.0..=cross_max).contains(&at).then(|| clip(span.0, span.1, along_max)).flatten();
    let Some((lo, hi)) = clipped else {
        site.nothing_drawn("the rule falls outside the plot");
        return Ok(None);
    };
    Ok(Some(if horizontal {
        (Some(Mark::Segment { a: (lo, at), b: (hi, at) }), Some(Geom::HSeg { y: at, x0: lo, x1: hi }))
    } else {
        (Some(Mark::Segment { a: (at, lo), b: (at, hi) }), Some(Geom::VSeg { x: at, y0: lo, y1: hi }))
    }))
}

fn band_shape(context: &Context, ann: &Annotation, ctx: &AnnotationCtx, b_map: &AxisMap, site: &Site) -> Result<Option<Shape>, Diagnostic> {
    let sa = match &ann.x {
        Some(a) => ctx.x.band_span(context, a, site)?,
        None => Some(ctx.x.range_px()),
    };
    let Some(sa) = sa else { return Ok(None) };
    let Some(sb) = span_or_full(b_map, &ann.y, value_extent(ctx), site)? else { return Ok(None) };
    let (x0, y0) = screen(ctx.orientation, sa.0, sb.0);
    let (x1, y1) = screen(ctx.orientation, sa.1, sb.1);
    let (Some((x0, x1)), Some((y0, y1))) = (clip(x0, x1, ctx.plot.w), clip(y0, y1, ctx.plot.h)) else {
        site.nothing_drawn("the band falls outside the plot");
        return Ok(None);
    };
    Ok(Some((
        Some(Mark::Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }),
        Some(Geom::Rect { x0, y0, x1, y1 }),
    )))
}

/// The note's anchor point in screen px; `None` for a frame note or an
/// anchor that names no slot.
fn note_point(ann: &Annotation, ctx: &AnnotationCtx, b_map: &AxisMap, site: &Site) -> Result<Option<(f64, f64)>, Diagnostic> {
    let Some(a) = ctx.x.at(point_of(&ann.x), site)? else { return Ok(None) };
    let Some(b) = b_map.at(point_of(&ann.y), site)? else { return Ok(None) };
    Ok(Some(screen(ctx.orientation, a, b)))
}

/// A trend's line, its interval area, and where its text sits (the curve's end).
type TrendShape = (Mark, Option<Mark>, (f64, f64));

fn trend_shape(ann: &Annotation, ctx: &AnnotationCtx, b_map: &AxisMap, site: &Site) -> Result<Option<TrendShape>, Diagnostic> {
    let trend = ann.trend.as_ref().expect("validate guarantees trend samples");
    // On bars the authored range cuts the curve at the outer edges of the
    // bands it covers; the family hands over samples past both edges.
    let cut = match (&ctx.x, &ann.x) {
        (AxisMap::Band { .. }, Some(range @ Anchor::Range { .. })) => match ctx.x.span(range, site)? {
            Some(span) => Some(span),
            None => return Ok(None),
        },
        _ => None,
    };
    let point = |x: &super::model::Scalar, y: f64| -> Result<Option<(f64, f64)>, Diagnostic> {
        let Some(a) = ctx.x.curve_position(x, site)? else { return Ok(None) };
        let b = b_map.position(&super::model::Scalar::Number(y), site)?.expect("a continuous y");
        Ok(Some((a, b)))
    };
    let mut line = Vec::with_capacity(trend.line.len());
    for (x, y) in &trend.line {
        let Some(p) = point(x, *y)? else { return Ok(None) };
        line.push(p);
    }
    let area = match &trend.interval {
        None => None,
        Some(samples) => {
            let (mut hi, mut lo) = (Vec::new(), Vec::new());
            for (x, l, h) in samples {
                let (Some(ph), Some(pl)) = (point(x, *h)?, point(x, *l)?) else { return Ok(None) };
                hi.push(ph);
                lo.push(pl);
            }
            Some((hi, lo))
        }
    };
    let (line, area) = match cut {
        Some(span) => (cut_curve(&line, span), area.map(|(hi, lo)| (cut_curve(&hi, span), cut_curve(&lo, span)))),
        None => (line, area),
    };
    if line.len() < 2 {
        site.nothing_drawn("its curve lies outside the range's bands");
        return Ok(None);
    }
    let to_screen = |p: &(f64, f64)| screen(ctx.orientation, p.0, p.1);
    let line: Vec<(f64, f64)> = line.iter().map(to_screen).collect();
    let area = area.map(|(hi, lo)| Mark::Area { hi: hi.iter().map(to_screen).collect(), lo: lo.iter().map(to_screen).collect() });
    let end = *line.last().expect("at least two samples");
    Ok(Some((Mark::Polyline(line), area, end)))
}

/// The text slides along the edge it sits on.
fn along_edge(edge: Edge) -> Slide {
    match edge {
        Edge::Top | Edge::Bottom => Slide::X,
        Edge::Left | Edge::Right => Slide::Y,
    }
}

/// A box's leading coordinate along one screen axis of a `max` long plot,
/// clear of the chart's own ink reaching `lo`/`hi` past either end: a box
/// crossing into that ink moves out beyond it when its center is outside the
/// plot, else back inside.
fn clear(at: f64, size: f64, max: f64, lo: f64, hi: f64, gap: f64) -> f64 {
    const EPS: f64 = 1e-9;
    let center = at + size / 2.0;
    if lo > 0.0 && at < -EPS {
        if center < 0.0 { at.min(-lo - gap - size) } else { 0.0 }
    } else if hi > 0.0 && at + size > max + EPS {
        if center > max { at.max(max + hi + gap) } else { max - size }
    } else {
        at
    }
}

/// Rebuilds what follows the text: its enclosing rect and its connector.
fn relink(p: &mut Placed) {
    let Some(b) = &p.text else { return };
    let i = p.inset.unwrap_or(0.0);
    if p.inset.is_some() {
        p.enclosure = Some(Mark::Rect { x: b.x - i, y: b.y - i, w: b.w + 2.0 * i, h: b.h + 2.0 * i });
    }
    if let Some(t) = p.tether {
        let line = p.style.line();
        let bounds = (b.x - i, b.y - i, b.x + b.w + i, b.y + b.h + i);
        p.connector = connector(t.point, t.reach, bounds, line.curve == Curve::Natural, line.stroke.width, t.arrow);
    }
}

/// How far a text keeps others off its box: its enclosing rect's padding, else its halo, never under `GAP`.
pub(crate) fn text_gap(p: &Placed) -> f64 {
    p.inset.unwrap_or(p.style.text.halo).max(GAP)
}

/// The text's own box.
pub(crate) fn text_box(p: &Placed) -> Option<(f64, f64, f64, f64)> {
    let b = p.text.as_ref()?;
    Some((b.x, b.y, b.x + b.w, b.y + b.h))
}

/// What others keep off: an item's text, and the circles and run a settled rule label drew with it.
fn keep_off(p: &Placed) -> Vec<(f64, f64, f64, f64)> {
    let mut boxes: Vec<_> = text_box(p).into_iter().collect();
    if p.settled {
        let r = super::crowd::BADGE_R;
        boxes.extend(p.badges.iter().map(|&(x, y)| (x - r, y - r, x + r, y + r)));
        boxes.extend(p.stem.iter().map(|[a, b]| (a.0.min(b.0) - 0.5, a.1.min(b.1) - 0.5, a.0.max(b.0) + 0.5, a.1.max(b.1) + 0.5)));
    }
    boxes
}

/// Slides each text, in list order, the least distance along its free axis
/// that clears every earlier text, staying within the plot along that axis
/// (or no further outside it than it was). Two texts clear each other when
/// their boxes are `text_gap` apart, so halos may touch. A tie goes away from
/// the first text it overlaps. Connectors and enclosing rects follow.
pub(crate) fn separate(items: &mut [Placed], ctx: &AnnotationCtx) {
    for i in 0..items.len() {
        let Some(me) = text_box(&items[i]).filter(|_| !items[i].settled) else { continue };
        let slide = items[i].slide;
        // (lo, hi) along the slide axis, (lo, hi) across it.
        let split = |(x0, y0, x1, y1): (f64, f64, f64, f64)| match slide {
            Slide::X => ((x0, x1), (y0, y1)),
            Slide::Y => ((y0, y1), (x0, x1)),
        };
        let ((lo, hi), (c0, c1)) = split(me);
        let size = hi - lo;
        let mine = text_gap(&items[i]);
        // Leading coordinates `lo` may not take: one open interval per text in the way.
        let blocked: Vec<(f64, f64)> = items
            .iter()
            .enumerate()
            .filter(|&(j, o)| j < i || (j != i && o.settled))
            .map(|(_, o)| o)
            .flat_map(|o| keep_off(o).into_iter().map(move |b| (b, mine.max(text_gap(o)))))
            .map(|(b, gap)| (split(b), gap))
            .filter(|&((_, (o0, o1)), gap)| o0 - gap < c1 && c0 < o1 + gap)
            .map(|(((o0, o1), _), gap)| (o0 - gap - size, o1 + gap))
            .collect();
        let hit = |at: f64| blocked.iter().copied().find(|&(a, b)| a < at && at < b);
        let Some(first) = hit(lo) else { continue };
        let walk = |up: bool| {
            let mut at = lo;
            while let Some((a, b)) = hit(at) {
                at = if up { b } else { a };
            }
            at
        };
        let max = match slide {
            Slide::X => ctx.plot.w,
            Slide::Y => ctx.plot.h,
        };
        let fits = |at: f64| at >= lo.min(0.0) && at + size <= hi.max(max);
        let (up, down) = (walk(true), walk(false));
        let away_up = lo + size / 2.0 >= (first.0 + size + first.1) / 2.0;
        let pick = match (fits(up), fits(down)) {
            (true, false) => up,
            (false, true) => down,
            _ if (up - lo).abs() == (lo - down).abs() => if away_up { up } else { down },
            _ => if up - lo < lo - down { up } else { down },
        };
        let shift = pick - lo;
        let b = items[i].text.as_mut().expect("text_box found a text");
        match slide {
            Slide::X => b.x += shift,
            Slide::Y => b.y += shift,
        }
        relink(&mut items[i]);
    }
}

/// The box origin and text-anchor for `spot`'s text at `pos`, `extra` further
/// off its edge (into the geometry when overlaid), nudged, then clear of the
/// chart's ink past the plot.
pub(crate) fn put(spot: &Spot, pos: Position, extra: f64, ctx: &AnnotationCtx) -> (f64, f64, TextAnchor) {
    let (x, y, anchor) = place_box(spot.geom, spot.size, pos);
    let x = if spot.in_plot && pos.overlay && matches!(pos.edge, Edge::Top | Edge::Bottom) { x.min(ctx.plot.w - spot.size.0).max(0.0) } else { x };
    let out = if pos.overlay { -extra } else { extra };
    let (ox, oy) = match pos.edge {
        Edge::Top => (0.0, -out),
        Edge::Bottom => (0.0, out),
        Edge::Left => (-out, 0.0),
        Edge::Right => (out, 0.0),
    };
    let (x, y) = settle(x + ox + spot.nudge.0, y + oy + spot.nudge.1, spot.size, ctx);
    (x, y, anchor)
}

/// A `(w, h)` box at `(x, y)` moved clear of the chart's ink past the plot.
pub(crate) fn settle(x: f64, y: f64, (w, h): (f64, f64), ctx: &AnnotationCtx) -> (f64, f64) {
    let r = ctx.reach;
    let y = clear(y, h, ctx.plot.h, r.top, r.bottom, GAP);
    // Past a side edge, the axis ink there spans the plot's rows; a box
    // above or below them keeps its x.
    let beside = y + h > -r.top && y < ctx.plot.h + r.bottom;
    let x = if beside { clear(x, w, ctx.plot.w, r.left, r.right, AXIS_GAP) } else { x };
    (x, y)
}

/// The eight compass spots around a geometry, clockwise from north. A side
/// edge takes only its center, so an explicit left or right edge leaves an
/// `auto` align nowhere else to go.
const COMPASS: [(Edge, Align); 8] = [
    (Edge::Top, Align::Center),
    (Edge::Top, Align::End),
    (Edge::Right, Align::Center),
    (Edge::Bottom, Align::End),
    (Edge::Bottom, Align::Center),
    (Edge::Bottom, Align::Start),
    (Edge::Left, Align::Center),
    (Edge::Top, Align::Start),
];

/// A spot `arrange` may take: its group, its box, and the anchor and edge it brings, if any.
type Candidate = (u8, Bounds, Option<(TextAnchor, Edge)>);

/// The point of a note whose side, align and connector are all left to placement, which moves
/// off it in any direction, and how far off it its enclosure reaches.
fn free_point(p: &Placed) -> Option<((f64, f64), f64)> {
    match p.spot? {
        Spot { geom: Geom::Point { x, y, reach }, pos, nudge: (0.0, 0.0), .. } if pos.auto_edge && pos.auto_align && p.tether.is_none() => {
            Some(((x, y), reach))
        }
        _ => None,
    }
}

/// The nearest leading coordinates to `at` outside every open interval of `blocked`, one each way.
fn nearest_free(at: f64, blocked: &[(f64, f64)]) -> [f64; 2] {
    [true, false].map(|up| {
        let mut to = at;
        while let Some(&(a, b)) = blocked.iter().find(|&&(a, b)| a < to && to < b) {
            to = if up { b } else { a };
        }
        to
    })
}

/// How far `b` is from the point `(x, y)`.
fn distance((x, y): (f64, f64), b: &Bounds) -> f64 {
    (b.x1 - x).max(x - b.x2).max(0.0).hypot((b.y1 - y).max(y - b.y2).max(0.0))
}

/// Moves each text, in list order, off `occupied` (the chart's ink as boxes)
/// and every other text. Candidates: where it is; the compass spots at `GAP`
/// and `2 * GAP` off its geometry that its `auto` edge and align allow; then
/// the nearest slides along its edge that clear everything by `CLEAR`. The
/// least overlap wins, then the earlier group, then the least move. A text
/// stays within the plot (inside text within its rect) or no further outside
/// than it was, so the fit's reserve still holds. A mark under a note's
/// anchor is what it annotates and never pushes it.
///
/// A `free_point` note does not slide: it takes the nearest clear spot within
/// `NEAR_LENGTHS` connector lengths of its point, in any direction, or stays by
/// its point, `strayed` if a slide would have cleared it. One that ends more than its line height off its
/// point draws a connector back to it.
pub(crate) fn arrange(items: &mut [Placed], ctx: &AnnotationCtx, occupied: &[Bounds]) {
    for i in 0..items.len() {
        let Some((x0, y0, x1, y1)) = text_box(&items[i]).filter(|_| !items[i].settled) else { continue };
        let start = Bounds::new(x0, y0, x1, y1);
        let mine = text_gap(&items[i]);
        let point = match items[i].spot.map(|s| s.geom) {
            Some(Geom::Point { x, y, .. }) => Some((x, y)),
            _ => None,
        };
        let marks = occupied
            .iter()
            .filter(|m| !point.is_some_and(|(x, y)| m.x1 <= x && x <= m.x2 && m.y1 <= y && y <= m.y2));
        let grow = |b: &Bounds, g: f64| Bounds::new(b.x1 - g, b.y1 - g, b.x2 + g, b.y2 + g);
        let texts: Vec<(Bounds, f64)> = items
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != i)
            .flat_map(|(_, o)| keep_off(o).into_iter().map(move |(a0, b0, a1, b1)| (Bounds::new(a0, b0, a1, b1), mine.max(text_gap(o)))))
            .collect();
        let marks: Vec<Bounds> = marks.copied().collect();
        let obstacles: Vec<Bounds> = marks.iter().copied().chain(texts.iter().map(|(b, g)| grow(b, *g))).collect();
        let clearances: Vec<Bounds> =
            marks.iter().map(|m| grow(m, CLEAR)).chain(texts.iter().map(|(b, g)| grow(b, g.max(CLEAR)))).collect();
        if overlap(&start, &obstacles) < EPS {
            continue;
        }
        let (w, h) = (start.x2 - start.x1, start.y2 - start.y1);
        // Text inside a rect stays in it; other text stays in the plot.
        let (r0, r1) = match items[i].spot.map(|s| (s.geom, s.pos.overlay)) {
            Some((Geom::Rect { x0, y0, x1, y1 }, true)) => ((x0.max(0.0), y0.max(0.0)), (x1.min(ctx.plot.w), y1.min(ctx.plot.h))),
            _ => ((0.0, 0.0), (ctx.plot.w, ctx.plot.h)),
        };
        let room = Bounds::new(start.x1.min(r0.0), start.y1.min(r0.1), start.x2.max(r1.0), start.y2.max(r1.1));
        let at = |x: f64, y: f64| Bounds::new(x, y, x + w, y + h);
        // (group, box, anchor and edge) per candidate; `None` keeps the text's own.
        let mut candidates: Vec<Candidate> = vec![(0, start, None)];
        // Text inside a band keeps its place across the band and moves only along its long
        // side, down a column or across a row: a column's label stays centered, never pinned to
        // a side. Its first move is to the band's middle, where it cannot be read as the label
        // of a line at the band's end.
        let band_axis = match (items[i].mark.as_ref(), items[i].spot) {
            (Some(Mark::Rect { .. }), Some(spot)) if spot.pos.overlay => match spot.geom {
                Geom::Rect { x0, y0, x1, y1 } => Some(if y1 - y0 >= x1 - x0 { Slide::Y } else { Slide::X }),
                _ => None,
            },
            _ => None,
        };
        let in_band = band_axis.is_some();
        let band_label = matches!((items[i].mark.as_ref(), items[i].spot.map(|s| s.geom)), (Some(Mark::Rect { .. }), Some(Geom::Rect { .. })));
        if let Some(spot) = items[i].spot.filter(|s| s.pos.auto_edge || s.pos.auto_align) {
            if let (Some(axis), Geom::Rect { x0, y0, x1, y1 }) = (band_axis, spot.geom) {
                let (x, y, anchor) = put(&spot, spot.pos, 0.0, ctx);
                let middle = match axis {
                    Slide::Y => at(x, (y0 + y1 - h) / 2.0),
                    Slide::X => at((x0 + x1 - w) / 2.0, y),
                };
                candidates.push((1, middle, Some((anchor, spot.pos.edge))));
            }
            for (group, extra) in [(1, 0.0), (2, GAP)] {
                for (edge, align) in COMPASS {
                    if (!spot.pos.auto_edge && edge != spot.pos.edge) || (!spot.pos.auto_align && align != spot.pos.align) {
                        continue;
                    }
                    if in_band && (along_edge(edge) != along_edge(spot.pos.edge) || align != spot.pos.align) {
                        continue;
                    }
                    // A band's label stays on the band's own axis: flipping to its other end, never beside it.
                    if band_label && matches!(edge, Edge::Top | Edge::Bottom) != matches!(spot.pos.edge, Edge::Top | Edge::Bottom) {
                        continue;
                    }
                    let (x, y, anchor) = put(&spot, Position { edge, align, ..spot.pos }, extra, ctx);
                    candidates.push((group, at(x, y), Some((anchor, edge))));
                }
            }
        }
        // Along the edge the text sits on, so it never crosses what it labels; along the band
        // for text inside one.
        let slide = band_axis.or(items[i].spot.map(|s| along_edge(s.pos.edge))).unwrap_or(items[i].slide);
        let (lo, size, c0, c1) = match slide {
            Slide::X => (start.x1, w, start.y1, start.y2),
            Slide::Y => (start.y1, h, start.x1, start.x2),
        };
        let blocked: Vec<(f64, f64)> = clearances
            .iter()
            .map(|o| match slide {
                Slide::X => ((o.x1, o.x2), (o.y1, o.y2)),
                Slide::Y => ((o.y1, o.y2), (o.x1, o.x2)),
            })
            .filter(|&(_, (o0, o1))| o0 < c1 && c0 < o1)
            .map(|((o0, o1), _)| (o0 - size, o1))
            .collect();
        let slides = nearest_free(lo, &blocked).map(|to| {
            let b = match slide {
                Slide::X => at(to, start.y1),
                Slide::Y => at(start.x1, to),
            };
            (3, b, None)
        });
        // A free note that a slide would clear, farther off than it may go.
        let mut held_back = false;
        if let Some((point, reach)) = free_point(&items[i]) {
            let slid: Vec<(u8, Bounds)> = [(0, start)].into_iter().chain(slides.iter().map(|&(group, b, _)| (group, b))).collect();
            held_back = overlap(&slid[best_spot(&slid, &room, &obstacles)].1, &obstacles) < EPS;
            let near = NEAR_LENGTHS * items[i].style.line().length.expect("validate requires a note length") + reach;
            let off = reach.max(items[i].style.circle().point_radius) + GAP;
            let own = Bounds::new(point.0, point.1, point.0, point.1).expand(off);
            // The box origins that reach the point by `near`, then what stands among them.
            let (x0, x1) = (point.0 - near - w, point.0 + near);
            let (y0, y1) = (point.1 - near - h, point.1 + near);
            let blocked: Vec<Bounds> = clearances
                .iter()
                .chain([&own])
                .filter(|o| o.x1 < x1 + w && o.x2 > x0 && o.y1 < y1 + h && o.y2 > y0)
                .copied()
                .collect();
            let mut rows: Vec<f64> = blocked.iter().flat_map(|o| [o.y1 - h, o.y2]).chain([start.y1]).filter(|y| (y0..=y1).contains(y)).collect();
            rows.sort_by(f64::total_cmp);
            rows.dedup();
            for y in rows {
                let row: Vec<(f64, f64)> = blocked.iter().filter(|o| o.y1 < y + h && y < o.y2).map(|o| (o.x1 - w, o.x2)).collect();
                candidates.extend(
                    nearest_free(start.x1, &row).map(|x| at(x, y)).into_iter().filter(|b| distance(point, b) <= near).map(|b| (3, b, None)),
                );
            }
        } else {
            candidates.extend(slides);
        }
        let scored: Vec<(u8, Bounds)> = candidates.iter().map(|&(group, b, _)| (group, b)).collect();
        let k = best_spot(&scored, &room, &obstacles);
        if band_label && overlap(&candidates[k].1, &obstacles) >= EPS {
            items[i].text = None;
            items[i].left_out = true;
            continue;
        }
        items[i].strayed = held_back && overlap(&candidates[k].1, &obstacles) >= EPS;
        if k == 0 {
            continue;
        }
        let (_, b, side) = candidates[k];
        let p = &mut items[i];
        let t = p.text.as_mut().expect("text_box found a text");
        (t.x, t.y) = (b.x1, b.y1);
        if let Some((anchor, edge)) = side {
            t.anchor = anchor;
            let own = p.spot.expect("a compass candidate has a spot").pos.edge;
            p.strayed |= edge != own && point.is_some() && p.tether.is_none();
        }
        relink(p);
    }
    for p in items.iter_mut() {
        tie(p);
    }
}

/// Draws the connector of a `free_point` note whose text left its point: more than a line height off it.
fn tie(p: &mut Placed) {
    let (Some((point, reach)), Some(b)) = (free_point(p), &p.text) else { return };
    if distance(point, &Bounds::new(b.x, b.y, b.x + b.w, b.y + b.h)) - reach <= b.line_h {
        return;
    }
    let style = p.style;
    let reach = if matches!(p.enclosure, Some(Mark::Circle { .. })) { reach } else { style.circle().point_radius };
    p.tether = Some(Tether { point, reach, arrow: false });
    p.strayed = false;
    relink(p);
}

/// Whether a note with no authored connector needs a leader: its text, placed
/// at a bar's end, spans more of the category axis than the bar's slot, so it
/// could as well belong to a neighbor. A circled or boxed note names its own
/// target, and a note off a category band has no neighbors to confuse with.
fn leader_needed(ann: &Annotation, ctx: &AnnotationCtx, site: &Site, text: (f64, f64)) -> Result<bool, Diagnostic> {
    let (Some(anchor @ Anchor::Category { .. }), AxisMap::Band { .. }, None) = (&ann.x, &ctx.x, ann.enclose) else { return Ok(false) };
    let Some((lo, hi)) = ctx.x.span(anchor, site)? else { return Ok(false) };
    let along = if ctx.orientation == Orientation::Vertical { text.0 } else { text.1 };
    Ok(along > hi - lo)
}

/// One annotation's placed geometry; `None` when it draws nothing on this
/// panel or names nothing on the axis (the warning is recorded).
pub(crate) fn place<'a>(context: &Context, ann: &'a Annotation, ctx: &AnnotationCtx) -> Result<Option<Placed<'a>>, Diagnostic> {
    if ann.panel.as_deref().is_some_and(|p| ctx.panel != Some(p)) {
        return Ok(None);
    }
    ann.validate(ctx.chart_id)?;
    let site = Site { chart_id: ctx.chart_id, index: ann.index };
    let b_map = match ann.y_axis {
        YAxis::Base => &ctx.y,
        YAxis::Layer(i) => ctx
            .layer_y
            .get(i)
            .ok_or_else(|| site.payload(format!("y_axis names layer {i}, which the chart does not have")))?,
    };
    let style = &ann.style;
    let mut placed = Placed {
        index: ann.index,
        plane: ann.plane,
        label: ann.label(),
        style,
        mark: None,
        interval: None,
        enclosure: None,
        text: None,
        connector: None,
        slide: Slide::Y,
        inset: None,
        tether: None,
        spot: None,
        strayed: false,
        left_out: false,
        settled: false,
        stem: None,
        badges: Vec::new(),
        torn: None,
        number: None,
    };
    let mut anchor_point = None;
    let pad = if style.text.frame.visible { style.text.frame.padding } else { 0.0 };
    let cap = style.text.max_share.map_or(f64::INFINITY, |share| share * ctx.plot.w);
    // A band's label wraps to the band's own width unless the style key sets one.
    let band = (ann.kind == Kind::Band).then(|| band_shape(context, ann, ctx, b_map, &site)).transpose()?;
    let band_width = match &band {
        Some(Some((_, Some(Geom::Rect { x0, x1, .. })))) => Some(x1 - x0 - 2.0 * pad),
        _ => None,
    };
    let limit = style.text.max_width.map(|px| px.min(ctx.plot.w - 2.0 * (pad + GAP)).min(cap)).or(band_width);
    let block = ann.text.as_ref().map(|text| text::measure_block(ctx.fonts, text, &style.text, limit)).transpose()?;
    let leader = match &block {
        Some(b) if ann.connector == ConnectorKind::None => leader_needed(ann, ctx, &site, (b.w + 2.0 * pad, b.h + 2.0 * pad))?,
        _ => false,
    };
    let connector = if leader { ConnectorKind::Line } else { ann.connector };
    let connected = connector != ConnectorKind::None;
    let circle_r = if ann.enclose == Some(Enclose::Circle) { style.circle().radius } else { 0.0 };
    let rect_inset = if ann.enclose == Some(Enclose::Rect) {
        style.rect().padding.expect("validate requires a note padding")
    } else {
        0.0
    };
    let geom = match ann.kind {
        Kind::Rule | Kind::Band => {
            let shape = match band {
                Some(shape) => shape,
                None => rule_shape(ann, ctx, b_map, &site)?,
            };
            let Some((mark, geom)) = shape else { return Ok(None) };
            placed.torn = match (&mark, &ctx.tear) {
                (Some(Mark::Rect { x, w, .. }), Some(tear)) if ann.kind == Kind::Band && ann.y.is_none() => {
                    Some((crate::plot::tear::torn_slice(&tear.cubics, *x, x + w, 0.0), if tear.inward < 0.0 { 0.0 } else { ctx.plot.h }))
                }
                _ => None,
            };
            placed.mark = mark;
            placed.slide = match geom {
                Some(Geom::HSeg { .. }) => Slide::Y,
                Some(Geom::VSeg { .. }) => Slide::X,
                _ => along_edge(style.text.position.edge),
            };
            geom
        }
        Kind::Trend => {
            let Some((line, area, end)) = trend_shape(ann, ctx, b_map, &site)? else { return Ok(None) };
            placed.mark = Some(line);
            placed.interval = area;
            // A zero-length segment: overlay text then honors align (ending at the
            // curve end for `start`) instead of centering on the point. Overlay on
            // the right edge is the plot's inside of that edge: the text ends at
            // the curve end, centered on it.
            let at_end = style.text.position.overlay && style.text.position.edge == Edge::Right;
            // Outside text on the right starts at the plot edge, so `clear` moves it
            // past the axis tick-label column whether or not the curve end reaches it.
            Some(if at_end {
                Geom::Rect { x0: end.0, y0: end.1, x1: end.0, y1: end.1 }
            } else {
                let x = if style.text.position.edge == Edge::Right { end.0.max(ctx.plot.w) } else { end.0 };
                Geom::HSeg { y: end.1, x0: x, x1: x }
            })
        }
        Kind::Note if ann.x.is_none() => {
            placed.slide = along_edge(style.text.position.edge);
            Some(Geom::Rect { x0: 0.0, y0: 0.0, x1: ctx.plot.w, y1: ctx.plot.h })
        }
        Kind::Note => {
            let Some(p) = note_point(ann, ctx, b_map, &site)? else { return Ok(None) };
            anchor_point = Some(p);
            placed.slide = along_edge(style.text.position.edge);
            if ann.enclose == Some(Enclose::Circle) {
                placed.enclosure = Some(Mark::Circle { c: p, r: circle_r });
            }
            let length = if connected { style.line().length.expect("validate requires a note length") } else { 0.0 };
            Some(Geom::Point { x: p.0, y: p.1, reach: circle_r + length + rect_inset })
        }
    };
    if let (Some(Block { lines, line_h, w, h, ascent }), Some(geom)) = (block, geom) {
        let size = (w + 2.0 * pad, h + 2.0 * pad);
        // A connected note sits its line length off the anchor on its edge side;
        // `overlay` there only lets the text draw over the plot.
        let pos = if connected && anchor_point.is_some() { Position { overlay: false, ..style.text.position } } else { style.text.position };
        let spot = Spot { geom, pos, size, nudge: (style.text.dx, style.text.dy), in_plot: ann.kind == Kind::Band };
        let (x, y, anchor) = match (ann.enclose, anchor_point) {
            (Some(Enclose::Rect), Some(p)) if !connected => {
                let (x, y) = settle(p.0 - size.0 / 2.0 + style.text.dx, p.1 - size.1 / 2.0 + style.text.dy, size, ctx);
                (x, y, TextAnchor::Middle)
            }
            _ => {
                placed.spot = Some(spot);
                put(&spot, pos, 0.0, ctx)
            }
        };
        let (w, h) = size;
        placed.text = Some(TextBox {
            x,
            y,
            w,
            h,
            pad,
            ascent,
            anchor,
            lines,
            line_h,
        });
        placed.inset = (ann.enclose == Some(Enclose::Rect)).then_some(rect_inset);
        placed.tether = anchor_point
            .filter(|_| connected)
            .map(|point| {
                let reach = if ann.enclose == Some(Enclose::Circle) { circle_r } else { style.circle().point_radius };
                Tether { point, reach, arrow: connector == ConnectorKind::Arrow }
            });
        relink(&mut placed);
    }
    if placed.mark.is_none() && placed.enclosure.is_none() && placed.text.is_none() {
        site.nothing_drawn("it has no text, mark or enclosure");
        return Ok(None);
    }
    Ok(Some(placed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plot::annotation::model::tests::contract;
    use crate::plot::annotation::text::tests::fonts;
    use crate::plot::annotation::{DataMark, PlotRect, Reach};
    use diagnostic::collect;
    use crate::vega_bounds::Bounds;
    use ::bind::time_axis::testing::day;
    use measure::FontBook;

    const W: f64 = 40.0;
    const H: f64 = 12.0;

    fn pos(edge: Edge, align: Align, overlay: bool) -> Position {
        Position { edge, align, overlay, auto_edge: false, auto_align: false }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    /// Each geometry by edge, align and overlay, with the expected box origin
    /// and text-anchor for a 40x12 box.
    #[test]
    fn the_placement_matrix() {
        use Align::{Center as C, End as E, Start as S};
        use Edge::{Bottom as Bo, Left as L, Right as R, Top as T};
        use TextAnchor::{End as AE, Middle as AM, Start as AS};
        let hseg = Geom::HSeg { y: 50.0, x0: 10.0, x1: 110.0 };
        let vseg = Geom::VSeg { x: 50.0, y0: 10.0, y1: 110.0 };
        let rect = Geom::Rect { x0: 10.0, y0: 20.0, x1: 110.0, y1: 80.0 };
        let point = Geom::Point { x: 50.0, y: 50.0, reach: 0.0 };
        let frame = Geom::Rect { x0: 0.0, y0: 0.0, x1: 200.0, y1: 100.0 };
        #[rustfmt::skip]
        let rows: &[(Geom, Edge, Align, bool, f64, f64, TextAnchor)] = &[
            // Horizontal segment, outside.
            (hseg, T, S, false, 10.0, 34.0, AS), (hseg, T, C, false, 40.0, 34.0, AM), (hseg, T, E, false, 70.0, 34.0, AE),
            (hseg, Bo, S, false, 10.0, 54.0, AS), (hseg, Bo, C, false, 40.0, 54.0, AM), (hseg, Bo, E, false, 70.0, 54.0, AE),
            (hseg, L, S, false, -34.0, 38.0, AE), (hseg, L, C, false, -34.0, 44.0, AE), (hseg, L, E, false, -34.0, 50.0, AE),
            (hseg, R, S, false, 114.0, 38.0, AS), (hseg, R, C, false, 114.0, 44.0, AS), (hseg, R, E, false, 114.0, 50.0, AS),
            // Horizontal segment, on the line: edge does not matter.
            (hseg, T, S, true, 10.0, 44.0, AS), (hseg, Bo, C, true, 40.0, 44.0, AM), (hseg, L, E, true, 70.0, 44.0, AE),
            (hseg, R, S, true, 10.0, 44.0, AS),
            // Vertical segment, outside: top/bottom are its ends.
            (vseg, T, S, false, 10.0, -6.0, AE), (vseg, T, C, false, 30.0, -6.0, AM), (vseg, T, E, false, 50.0, -6.0, AS),
            (vseg, Bo, S, false, 10.0, 114.0, AE), (vseg, Bo, C, false, 30.0, 114.0, AM), (vseg, Bo, E, false, 50.0, 114.0, AS),
            (vseg, L, S, false, 6.0, 10.0, AE), (vseg, L, C, false, 6.0, 54.0, AE), (vseg, L, E, false, 6.0, 98.0, AE),
            (vseg, R, S, false, 54.0, 10.0, AS), (vseg, R, C, false, 54.0, 54.0, AS), (vseg, R, E, false, 54.0, 98.0, AS),
            // Vertical segment, on the line.
            (vseg, T, S, true, 30.0, 10.0, AM), (vseg, Bo, C, true, 30.0, 54.0, AM), (vseg, R, E, true, 30.0, 98.0, AM),
            // Rect, outside.
            (rect, T, S, false, 10.0, 4.0, AS), (rect, T, C, false, 40.0, 4.0, AM), (rect, T, E, false, 70.0, 4.0, AE),
            (rect, Bo, S, false, 10.0, 84.0, AS), (rect, Bo, C, false, 40.0, 84.0, AM), (rect, Bo, E, false, 70.0, 84.0, AE),
            (rect, L, S, false, -34.0, 20.0, AE), (rect, L, C, false, -34.0, 44.0, AE), (rect, L, E, false, -34.0, 68.0, AE),
            (rect, R, S, false, 114.0, 20.0, AS), (rect, R, C, false, 114.0, 44.0, AS), (rect, R, E, false, 114.0, 68.0, AS),
            // Rect, inside.
            (rect, T, S, true, 10.0, 24.0, AS), (rect, T, C, true, 40.0, 24.0, AM), (rect, T, E, true, 70.0, 24.0, AE),
            (rect, Bo, S, true, 10.0, 64.0, AS), (rect, Bo, C, true, 40.0, 64.0, AM), (rect, Bo, E, true, 70.0, 64.0, AE),
            (rect, L, S, true, 14.0, 20.0, AS), (rect, L, C, true, 14.0, 44.0, AS), (rect, L, E, true, 14.0, 68.0, AS),
            (rect, R, S, true, 66.0, 20.0, AE), (rect, R, C, true, 66.0, 44.0, AE), (rect, R, E, true, 66.0, 68.0, AE),
            // Point, outside: start before, end after.
            (point, T, S, false, 10.0, 34.0, AE), (point, T, C, false, 30.0, 34.0, AM), (point, T, E, false, 50.0, 34.0, AS),
            (point, Bo, S, false, 10.0, 54.0, AE), (point, Bo, C, false, 30.0, 54.0, AM), (point, Bo, E, false, 50.0, 54.0, AS),
            (point, L, S, false, 6.0, 38.0, AE), (point, L, C, false, 6.0, 44.0, AE), (point, L, E, false, 6.0, 50.0, AE),
            (point, R, S, false, 54.0, 38.0, AS), (point, R, C, false, 54.0, 44.0, AS), (point, R, E, false, 54.0, 50.0, AS),
            // Point, on it: centered whatever the edge and align.
            (point, T, S, true, 30.0, 44.0, AM), (point, R, E, true, 30.0, 44.0, AM),
            // Plot frame, as a rect.
            (frame, T, S, true, 0.0, 4.0, AS), (frame, T, C, false, 80.0, -16.0, AM), (frame, Bo, E, true, 160.0, 84.0, AE),
            (frame, R, C, false, 204.0, 44.0, AS),
        ];
        for (n, &(g, edge, align, overlay, x, y, anchor)) in rows.iter().enumerate() {
            let (gx, gy, ga) = place_box(g, (W, H), pos(edge, align, overlay));
            assert!(close(gx, x) && close(gy, y) && ga == anchor, "row {n}: {g:?} {edge:?} {align:?} {overlay}: got ({gx}, {gy}, {ga:?})");
        }
    }

    #[test]
    fn a_circle_s_radius_joins_the_gap() {
        let g = Geom::Point { x: 50.0, y: 50.0, reach: 8.0 };
        let (x, y, _) = place_box(g, (W, H), pos(Edge::Top, Align::Center, false));
        assert!(close(x, 30.0) && close(y, 50.0 - 8.0 - GAP - H));
    }

    fn circle_radius(context: &Context, radius: f64) -> f64 {
        let mut anns = contract();
        anns[7].style.circle.as_mut().unwrap().radius = radius;
        anns[7].enclose = Some(Enclose::Circle);
        let fonts = fonts();
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        let Some(Mark::Circle { r, .. }) = place(context, &anns[7], &c).unwrap().unwrap().enclosure else { panic!() };
        r
    }

    #[test]
    fn a_circle_takes_the_radius_the_payload_bakes() {
    let context = &Context::default();
        assert!(close(circle_radius(context, 8.8), 8.8));
        assert!(close(circle_radius(context, 3.0), 3.0));
    }

    fn tb(x: f64, y: f64) -> (f64, f64, f64, f64) {
        (x, y, x + W, y + H)
    }

    #[test]
    fn a_connector_aims_at_the_box_center_and_stops_gap_short_of_its_edge() {
        let c = connector((0.0, 0.0), 0.0, tb(20.0, -6.0), false, 1.0, false).unwrap();
        assert_eq!(c.from, (0.0, 0.0));
        assert!(close(c.to.0, 16.0) && close(c.to.1, 0.0));
        assert!(c.control.is_none() && c.arrow.is_none());
        // Below and left of center: it enters through the bottom edge, on the ray to (40, 6).
        let c = connector((30.0, 40.0), 0.0, tb(20.0, 0.0), false, 1.0, false).unwrap();
        let entry = (30.0 + 10.0 * 28.0 / 34.0, 12.0);
        assert!(close((c.to.0 - entry.0).hypot(c.to.1 - entry.1), GAP));
        assert!(close((c.to.0 - 30.0) * -34.0, (c.to.1 - 40.0) * 10.0));
        // `reach` starts it off the anchor.
        let c = connector((0.0, 0.0), 5.0, tb(20.0, -6.0), false, 1.0, false).unwrap();
        assert!(close(c.from.0, 5.0) && close(c.from.1, 0.0));
    }

    #[test]
    fn a_short_or_inside_connector_is_not_drawn() {
        assert!(connector((25.0, 5.0), 0.0, tb(20.0, 0.0), false, 1.0, false).is_none());
        assert!(connector((15.0, 5.0), 0.0, tb(20.0, 0.0), false, 1.0, false).is_none());
    }

    #[test]
    fn a_natural_connector_bends_and_an_arrow_points_at_the_anchor() {
        let c = connector((0.0, 0.0), 0.0, tb(24.0, -6.0), true, 1.0, true).unwrap();
        let ctrl = c.control.unwrap();
        // Chord (0,0)->(20,0): control 20% of 20px off the midpoint.
        assert!(close(ctrl.0, 10.0) && close(ctrl.1.abs(), 4.0));
        let [tip, b1, b2] = c.arrow.unwrap();
        assert_eq!(tip, c.from);
        // The base faces the box: both base corners are right of the tip.
        assert!(b1.0 > tip.0 && b2.0 > tip.0);
        let side = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1);
        assert!(close(side(tip, b1), 6.0) && close(side(tip, b2), 6.0) && close(side(b1, b2), 6.0));
        let thick = connector((0.0, 0.0), 0.0, tb(24.0, -6.0), false, 3.0, true).unwrap();
        let [t, a, _] = thick.arrow.unwrap();
        assert!(close(side(t, a), 9.0));
    }


    fn ctx<'a>(anns: &'a [Annotation], fonts: &'a FontBook, orientation: Orientation) -> AnnotationCtx<'a> {
        let (along, cross) = match orientation {
            Orientation::Vertical => (200.0, 100.0),
            Orientation::Horizontal => (100.0, 200.0),
        };
        let y_range = match orientation {
            Orientation::Vertical => (cross, 0.0),
            Orientation::Horizontal => (0.0, cross),
        };
        AnnotationCtx {
            annotations: anns,
            chart_id: "c",
            panel: None,
            plot: match orientation {
                Orientation::Vertical => PlotRect { x: 0.0, y: 0.0, w: 200.0, h: 100.0 },
                Orientation::Horizontal => PlotRect { x: 0.0, y: 0.0, w: 200.0, h: 100.0 },
            },
            reach: Reach::default(),
            x: AxisMap::Time { extent: (day("2024-01-01"), day("2024-12-31")), range: (0.0, along), grain: None },
            y: AxisMap::Linear { domain: (0.0, 40_000_000.0), range: y_range },
            layer_y: vec![AxisMap::Linear { domain: (0.0, 20.0), range: y_range }],
            orientation,
            fonts,
            canvas: "#fff",
            clip_id: "c-ann0".into(),
            occupied: Vec::new(),
            inked: Vec::new(),
            tear: None,
        }
    }

    fn placed(context: &Context, i: usize, orientation: Orientation) -> Option<Placed<'static>> {
        let anns: &'static [Annotation] = Box::leak(contract().into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let c = ctx(anns, fonts, orientation);
        place(context, &anns[i], &c).unwrap()
    }

    #[test]
    fn a_y_rule_runs_across_the_plot_and_its_text_sits_above_the_right_end() {
    let context = &Context::default();
        let p = placed(context, 0, Orientation::Vertical).unwrap();
        assert_eq!(p.mark, Some(Mark::Segment { a: (0.0, 37.5), b: (200.0, 37.5) }));
        let t = p.text.unwrap();
        assert!(close(t.x + t.w, 200.0) && close(t.y + t.h, 37.5 - GAP));
        assert_eq!(t.anchor, TextAnchor::End);
    }

    #[test]
    fn orientation_swaps_the_channels_once() {
    let context = &Context::default();
        let p = placed(context, 0, Orientation::Horizontal).unwrap();
        // The y channel runs along screen x on a horizontal chart.
        assert_eq!(p.mark, Some(Mark::Segment { a: (125.0, 0.0), b: (125.0, 100.0) }));
        let x_rule = placed(context, 1, Orientation::Horizontal).unwrap();
        let Some(Mark::Segment { a, b }) = x_rule.mark else { panic!() };
        assert_eq!(a.1, b.1);
        let v = placed(context, 1, Orientation::Vertical).unwrap();
        let Some(Mark::Segment { a, b }) = v.mark else { panic!() };
        assert_eq!(a.0, b.0);
    }

    #[test]
    fn a_rule_segment_spans_its_range_on_the_other_axis() {
    let context = &Context::default();
        let p = placed(context, 2, Orientation::Vertical).unwrap();
        let Some(Mark::Segment { a, b }) = p.mark else { panic!() };
        let start = (day("2024-10-01") - day("2024-01-01")) / (day("2024-12-31") - day("2024-01-01")) * 200.0;
        assert!(close(a.0, start) && close(b.0, 200.0));
    }

    #[test]
    fn a_band_is_the_rect_of_its_spans_with_unset_axes_full() {
    let context = &Context::default();
        let p = placed(context, 4, Orientation::Vertical).unwrap();
        // y from 0.95 up: on a 0..40M axis that is the whole plot above ~0.
        let Some(Mark::Rect { x, y, w, h }) = p.mark else { panic!() };
        assert_eq!((x, y, w), (0.0, 0.0, 200.0));
        assert!(close(h, 100.0));
    }

    /// A wave across a 200 x 100 plot, centered on y = 90.
    fn wave() -> super::super::Tear {
        let cubics = (0..4)
            .map(|i| {
                let x = f64::from(i) * 50.0;
                let (a, b) = (if i % 2 == 0 { 84.0 } else { 94.0 }, if i % 2 == 0 { 94.0 } else { 84.0 });
                [(x, a), (x + 15.0, a + 6.0), (x + 35.0, b - 6.0), (x + 50.0, b)]
            })
            .collect();
        super::super::Tear { cubics, inward: -1.0 }
    }

    /// Under a tear an unset span ends on the wave at its own x, never past it.
    #[test]
    fn an_unset_span_ends_on_the_tear() {
    let context = &Context::default();
        let mut anns = contract();
        anns[4].x = Some(Anchor::Range { from: Some(super::super::model::Scalar::Date("2024-03-01".into())), to: Some(super::super::model::Scalar::Date("2024-06-01".into())) });
        anns[4].y = None;
        let fonts = fonts();
        let mut c = ctx(&anns, &fonts, Orientation::Vertical);
        c.y = AxisMap::Linear { domain: (0.0, 40_000_000.0), range: (85.0, 0.0) };
        c.tear = Some(wave());
        let tear = c.tear.clone().unwrap();
        let Some(Mark::Segment { a, b }) = place(context, &anns[1], &c).unwrap().unwrap().mark else { panic!() };
        assert_eq!((a.1, b.1), (0.0, crate::plot::tear::torn_across_at(&tear.cubics, a.0)), "x rule ends on the wave");
        let placed = place(context, &anns[4], &c).unwrap().unwrap();
        let Some(Mark::Rect { x, w, .. }) = placed.mark else { panic!() };
        let (cubics, far) = placed.torn.expect("x band follows the tear");
        assert_eq!(cubics, crate::plot::tear::torn_slice(&tear.cubics, x, x + w, 0.0));
        assert_eq!(far, 0.0, "the band's flat edge is the plot top");
    }

    /// A torn baseline pads the y range past the domain's floor; an unset span still reaches the plot's edge.
    #[test]
    fn an_unset_span_reaches_the_plot_edge_when_the_y_range_is_padded() {
    let context = &Context::default();
        let mut anns = contract();
        anns[4].x = Some(Anchor::Range { from: Some(super::super::model::Scalar::Date("2024-03-01".into())), to: Some(super::super::model::Scalar::Date("2024-06-01".into())) });
        anns[4].y = None;
        let fonts = fonts();
        let mut c = ctx(&anns, &fonts, Orientation::Vertical);
        c.y = AxisMap::Linear { domain: (0.0, 40_000_000.0), range: (85.0, 0.0) };
        let Some(Mark::Segment { a, b }) = place(context, &anns[1], &c).unwrap().unwrap().mark else { panic!() };
        assert_eq!((a.1.min(b.1), a.1.max(b.1)), (0.0, 100.0), "x rule spans the plot");
        let Some(Mark::Rect { y, h, .. }) = place(context, &anns[4], &c).unwrap().unwrap().mark else { panic!() };
        assert_eq!((y, h), (0.0, 100.0), "x band spans the plot");
    }

    #[test]
    fn a_rule_outside_the_plot_warns_and_draws_nothing() {
    let context = &Context::default();
        let mut anns = contract();
        anns[0].y = Some(Anchor::Value { value: super::super::model::Scalar::Number(90_000_000.0) });
        let fonts = fonts();
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        let (out, warnings) = collect(|| place(context, &anns[0], &c).unwrap());
        assert!(out.is_none());
        assert_eq!(warnings[0].code, "WARN-ANNOTATION-NOTHING-DRAWN");
    }

    #[test]
    fn a_note_places_its_text_and_connector_against_its_point() {
    let context = &Context::default();
        let p = placed(context, 7, Orientation::Vertical).unwrap();
        assert!(p.mark.is_none());
        let t = p.text.as_ref().unwrap();
        let conn = p.connector.unwrap();
        let px = (day("2024-07-01T09:30") - day("2024-01-01")) / (day("2024-12-31") - day("2024-01-01")) * 200.0;
        assert!(close(conn.from.0, px) && close(conn.from.1, 100.0 - 18_400_000.0 / 40_000_000.0 * 100.0));
        // dy -46 lifts the box well above the point.
        assert!(t.y + t.h < conn.from.1);
        assert!(conn.control.is_some() && conn.arrow.is_some());
    }

    fn note(context: &Context, edit: impl FnOnce(&mut Annotation)) -> Placed<'static> {
        note_at(context, None, edit)
    }

    fn note_at(context: &Context, point_radius: Option<f64>, edit: impl FnOnce(&mut Annotation)) -> Placed<'static> {
        let mut anns = contract();
        anns[7].style.text.dx = 0.0;
        anns[7].style.text.dy = 0.0;
        anns[7].style.line.as_mut().unwrap().curve = Curve::Linear;
        anns[7].style.circle.as_mut().unwrap().point_radius = point_radius.unwrap_or(0.0);
        edit(&mut anns[7]);
        let anns: &'static [Annotation] = Box::leak(anns.into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let c = ctx(anns, fonts, Orientation::Vertical);
        place(context, &anns[7], &c).unwrap().unwrap()
    }

    fn anchor_7() -> (f64, f64) {
        let px = (day("2024-07-01T09:30") - day("2024-01-01")) / (day("2024-12-31") - day("2024-01-01")) * 200.0;
        (px, 100.0 - 18_400_000.0 / 40_000_000.0 * 100.0)
    }

    #[test]
    fn a_connected_note_sits_its_line_length_off_the_anchor_and_the_arrow_tips_the_anchor() {
    let context = &Context::default();
        let p = note(context, |_| {});
        let (px, py) = anchor_7();
        let t = p.text.unwrap();
        let length = p.style.line().length.unwrap();
        assert!(close(t.y + t.h, py - length - GAP), "box bottom {} vs anchor {py}", t.y + t.h);
        let c = p.connector.unwrap();
        assert!(close(c.from.0, px) && close(c.from.1, py));
        assert!(close(c.to.0, px) && close(c.to.1, t.y + t.h + GAP));
        let [tip, b1, b2] = c.arrow.unwrap();
        assert_eq!(tip, c.from);
        // The base sits between the tip and the text.
        assert!(b1.1 < tip.1 && b2.1 < tip.1);
    }

    #[test]
    fn the_connector_s_text_end_tracks_dx_dy() {
    let context = &Context::default();
        let base = note(context, |_| {});
        let moved = note(context, |a| {
            a.style.text.dx = 30.0;
            a.style.text.dy = -10.0;
        });
        let (b, m) = (base.text.unwrap(), moved.text.unwrap());
        assert!(close(m.x, b.x + 30.0) && close(m.y, b.y - 10.0));
        let c = moved.connector.unwrap();
        assert_eq!(c.from, base.connector.unwrap().from);
        // On the ray to the moved box's center, GAP short of its edge.
        let center = (m.x + m.w / 2.0, m.y + m.h / 2.0);
        let (ux, uy) = (center.0 - c.from.0, center.1 - c.from.1);
        let len = ux.hypot(uy);
        let edge = (c.to.0 + ux / len * GAP, c.to.1 + uy / len * GAP);
        assert!(close((c.to.0 - c.from.0) * uy, (c.to.1 - c.from.1) * ux));
        assert!(close(edge.1, m.y + m.h) && (m.x..=m.x + m.w).contains(&edge.0));
    }

    #[test]
    fn an_overlay_connected_note_sits_its_line_length_off_the_anchor_like_a_non_overlay_one() {
        let context = &Context::default();
        for kind in [ConnectorKind::Line, ConnectorKind::Arrow] {
            let set = |overlay: bool| {
                note(context, move |a| {
                    a.connector = kind;
                    a.style.text.position.overlay = overlay;
                })
            };
            let (out, over) = (set(false), set(true));
            let (o, v) = (out.text.unwrap(), over.text.unwrap());
            assert!(close(o.x, v.x) && close(o.y, v.y), "{kind:?}: {v:?} vs {o:?}");
            let c = over.connector.expect("the overlay note keeps its connector");
            assert_eq!(c.arrow.is_some(), kind == ConnectorKind::Arrow);
            assert_eq!(c.from, out.connector.unwrap().from);
        }
    }

    #[test]
    fn an_overlay_connected_note_follows_dx_and_the_connector_follows_the_text() {
        let context = &Context::default();
        let base = note(context, |a| a.style.text.position.overlay = true);
        let moved = note(context, |a| {
            a.style.text.position.overlay = true;
            a.style.text.dx = 25.0;
        });
        let (b, m) = (base.text.unwrap(), moved.text.unwrap());
        assert!(close(m.x, b.x + 25.0) && close(m.y, b.y));
        assert!(moved.connector.is_some());
        assert!(!close(moved.connector.unwrap().to.0, base.connector.unwrap().to.0));
    }

    #[test]
    fn an_overlay_note_without_a_connector_stays_centered_on_its_anchor() {
        let context = &Context::default();
        let p = note(context, |a| {
            a.connector = ConnectorKind::None;
            a.style.text.position.overlay = true;
        });
        let (px, py) = anchor_7();
        let t = p.text.unwrap();
        assert!(close(t.x + t.w / 2.0, px) && close(t.y + t.h / 2.0, py));
        assert!(p.connector.is_none());
    }

    #[test]
    fn a_note_without_a_connector_sits_gap_off_its_anchor() {
        let context = &Context::default();
        let p = note(context, |a| a.connector = ConnectorKind::None);
        let t = p.text.unwrap();
        assert!(close(t.y + t.h, anchor_7().1 - GAP));
        assert!(p.connector.is_none());
    }

    #[test]
    fn an_enclosed_note_s_connector_starts_on_the_enclosure() {
        let context = &Context::default();
        let circled = note(context, |a| a.enclose = Some(Enclose::Circle));
        let (px, py) = anchor_7();
        let Some(Mark::Circle { r, .. }) = circled.enclosure else { panic!() };
        let t = circled.text.unwrap();
        let length = circled.style.line().length.unwrap();
        assert!(close(t.y + t.h, py - r - length - GAP));
        let c = circled.connector.unwrap();
        assert!(close(c.from.0, px) && close(c.from.1, py - r));
        assert_eq!(c.arrow.unwrap()[0], c.from);
        let boxed = note(context, |a| a.enclose = Some(Enclose::Rect));
        let t = boxed.text.unwrap();
        let Some(Mark::Rect { y, h, .. }) = boxed.enclosure else { panic!() };
        assert!(close(y, t.y - 4.0) && y + h < py);
        let c = boxed.connector.unwrap();
        assert!(close(c.from.1, py) && close(c.to.1, y + h + GAP));
    }

    #[test]
    fn an_unenclosed_connector_starts_at_the_point_marker_edge_and_the_arrow_tips_it() {
    let context = &Context::default();
        let (px, py) = anchor_7();
        let bare = note(context, |_| {});
        let drawn = note_at(context, Some(5.0), |_| {});
        let c = drawn.connector.unwrap();
        assert!(close(c.from.0, px) && close(c.from.1, py - 5.0));
        assert_eq!(c.arrow.unwrap()[0], c.from);
        assert!(close(c.to.1, bare.connector.unwrap().to.1));
        let line = note_at(context, Some(5.0), |a| a.connector = ConnectorKind::Line);
        assert!(close(line.connector.unwrap().from.1, py - 5.0));
    }

    #[test]
    fn an_enclosing_circle_wins_over_the_point_marker_and_a_rect_leaves_it_at_the_point_edge() {
    let context = &Context::default();
        let (_, py) = anchor_7();
        let plain = note(context, |a| a.enclose = Some(Enclose::Circle));
        let with_point = note_at(context, Some(5.0), |a| a.enclose = Some(Enclose::Circle));
        let r = |p: &Placed| match &p.enclosure {
            Some(Mark::Circle { r, .. }) => *r,
            _ => panic!(),
        };
        assert!(close(r(&with_point), r(&plain)) && close(r(&plain), 8.0));
        let circle_r = r(&with_point);
        assert!(close(with_point.connector.unwrap().from.1, py - circle_r));
        let boxed = note_at(context, Some(5.0), |a| a.enclose = Some(Enclose::Rect));
        assert!(close(boxed.connector.unwrap().from.1, py - 5.0));
    }

    #[test]
    fn enclosures_wrap_the_point_or_the_centered_text() {
    let context = &Context::default();
        let mut anns = contract();
        for a in &mut anns {
            a.x = a.x.take().map(|x| match x {
                Anchor::Value { value: super::super::model::Scalar::Number(_) } => {
                    Anchor::Value { value: super::super::model::Scalar::Date("2024-06-01".into()) }
                }
                other => other,
            });
        }
        let fonts = fonts();
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        let circle = place(context, &anns[8], &c).unwrap().unwrap();
        let Some(Mark::Circle { r, .. }) = circle.enclosure else { panic!() };
        assert_eq!(r, 8.0);
        let mut centered = anns[9].clone();
        centered.connector = ConnectorKind::None;
        let rect = place(context, &centered, &c).unwrap().unwrap();
        let t = rect.text.unwrap();
        let Some(Mark::Rect { x, y, w, h }) = rect.enclosure else { panic!() };
        assert!(close(x, t.x - 4.0) && close(y, t.y - 4.0) && close(w, t.w + 8.0) && close(h, t.h + 8.0));
        assert_eq!(t.anchor, TextAnchor::Middle);
        // The box's own padding is in the box.
        assert!(close(t.pad, 5.0));
    }

    #[test]
    fn a_frame_note_sits_on_the_plot_frame_and_panels_filter() {
    let context = &Context::default();
        let mut anns = contract();
        anns[10].panel = None;
        let fonts = fonts();
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        let p = place(context, &anns[10], &c).unwrap().unwrap();
        let t = p.text.unwrap();
        assert!(close(t.x, 0.0) && close(t.y, GAP));
        anns[10].panel = Some("EMEA".into());
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        assert!(place(context, &anns[10], &c).unwrap().is_none());
        let mut c = ctx(&anns, &fonts, Orientation::Vertical);
        c.panel = Some("EMEA");
        assert!(place(context, &anns[10], &c).unwrap().is_some());
    }

    const LONG: &str = "Pipeline coverage fell below plan after the pricing change shipped in March, and the enterprise segment has not recovered since then";

    fn frame_box(context: &Context, text: &str, width: Option<f64>, position: Position) -> TextBox {
        let mut anns = contract();
        anns[10].panel = None;
        anns[10].text = Some(text.to_string());
        anns[10].style.text.max_width = width;
        anns[10].style.text.position = position;
        let fonts = fonts();
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        place(context, &anns[10], &c).unwrap().unwrap().text.unwrap()
    }

    /// What resolve bakes `auto` to: 28 glyph widths of "n".
    fn auto_measure() -> f64 {
        text::measure(&fonts(), &"n".repeat(28), &contract()[10].style.text).unwrap().w
    }

    fn line_width(line: &str) -> f64 {
        text::measure(&fonts(), line, &contract()[10].style.text).unwrap().w
    }

    #[test]
    fn a_long_frame_note_wraps_within_its_measure_and_stays_in_the_plot() {
    let context = &Context::default();
        let auto = Some(auto_measure());
        for position in [pos(Edge::Bottom, Align::End, true), pos(Edge::Top, Align::Start, true)] {
            let t = frame_box(context, LONG, auto, position);
            assert!(t.lines.len() > 2, "{:?}", t.lines);
            assert_eq!(t.lines.join(" "), LONG);
            let limit = auto_measure().min(200.0 - 2.0 * GAP);
            assert!(t.lines.iter().all(|l| line_width(l) <= limit + 1e-9), "{:?}", t.lines);
            let single = text::measure(&fonts(), LONG, &contract()[10].style.text).unwrap();
            assert!(close(t.h, single.h + t.line_h * (t.lines.len() - 1) as f64));
            assert!(t.x >= -1e-9 && t.x + t.w <= 200.0 + 1e-9 && t.y >= -1e-9 && t.y + t.h <= 100.0 + 1e-9, "{t:?}");
        }
        let bottom = frame_box(context, LONG, auto, pos(Edge::Bottom, Align::End, true));
        assert!(close(bottom.y + bottom.h, 100.0 - GAP) && close(bottom.x + bottom.w, 200.0));
    }

    #[test]
    fn a_short_frame_note_stays_on_one_line_and_a_narrower_measure_wraps_more() {
    let context = &Context::default();
        let auto = Some(auto_measure());
        let top = pos(Edge::Top, Align::Start, true);
        assert_eq!(frame_box(context, "Dashed = forecast", auto, top).lines, ["Dashed = forecast"]);
        let narrow = frame_box(context, LONG, Some(70.0), top);
        let wide = frame_box(context, LONG, Some(150.0), top);
        assert!(narrow.lines.len() > wide.lines.len() && wide.lines.len() > 1);
        assert!(narrow.lines.iter().all(|l| line_width(l) <= 70.0 + 1e-9), "{:?}", narrow.lines);
        assert!(wide.w > narrow.w && wide.w <= 150.0 + 1e-9);
    }

    #[test]
    fn a_measure_wider_than_the_plot_wraps_at_the_plots_room() {
    let context = &Context::default();
        let t = frame_box(context, LONG, Some(1000.0), pos(Edge::Top, Align::Start, true));
        let room = 200.0 - 2.0 * GAP;
        assert!(t.lines.len() > 1, "{:?}", t.lines);
        assert!(t.lines.iter().all(|l| line_width(l) <= room + 1e-9), "{:?}", t.lines);
    }

    #[test]
    fn a_word_wider_than_the_measure_keeps_its_own_line() {
    let context = &Context::default();
        let word = "Supercalifragilisticexpialidocious";
        let t = frame_box(context, &format!("a {word} b"), Some(40.0), pos(Edge::Top, Align::Start, true));
        assert_eq!(t.lines, ["a", word, "b"]);
    }

    #[test]
    fn a_note_without_a_measure_never_wraps_and_only_a_frame_note_may_carry_one() {
    let context = &Context::default();
        assert_eq!(frame_box(context, LONG, None, pos(Edge::Top, Align::Start, true)).lines, [LONG]);
        let mut point = contract()[7].clone();
        point.style.text.max_width = Some(60.0);
        assert!(point.validate("c").unwrap_err().params["reason"].as_str().unwrap().contains("only a frame note, a band or a trend sets its wrap width"));
    }

    #[test]
    fn a_trend_reads_its_layer_axis_and_places_text_at_its_end() {
    let context = &Context::default();
        let p = placed(context, 11, Orientation::Vertical).unwrap();
        let Some(Mark::Polyline(line)) = &p.mark else { panic!() };
        // Layer 0 is 0..20 over 100px: y 15 at 25px.
        assert!(close(line[2].1, 25.0));
        let Some(Mark::Area { hi, lo }) = &p.interval else { panic!() };
        assert_eq!((hi.len(), lo.len()), (3, 3));
        assert!(hi[0].1 < lo[0].1);
        let t = p.text.unwrap();
        assert!(close(t.x, 200.0 + GAP) && close(t.y + t.h / 2.0, line[2].1));
    }

    #[test]
    fn overlay_trend_text_ends_at_the_curve_end_instead_of_straddling_it() {
    let context = &Context::default();
        let mut anns = contract();
        let fonts = fonts();
        let text = &mut anns[11].style.text;
        text.position = Position { edge: Edge::Top, align: Align::Start, overlay: true, auto_edge: false, auto_align: false };
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        let p = place(context, &anns[11], &c).unwrap().unwrap();
        let Some(Mark::Polyline(line)) = &p.mark else { panic!() };
        let t = p.text.unwrap();
        assert!(close(t.x + t.w, line[2].0) && close(t.y + t.h / 2.0, line[2].1));
    }

    #[test]
    fn right_edge_overlay_trend_text_ends_inside_the_plot_at_the_curve_end() {
    let context = &Context::default();
        let mut anns = contract();
        let fonts = fonts();
        anns[11].style.text.position = Position { edge: Edge::Right, align: Align::Center, overlay: true, auto_edge: false, auto_align: false };
        let c = ctx(&anns, &fonts, Orientation::Vertical);
        let p = place(context, &anns[11], &c).unwrap().unwrap();
        let Some(Mark::Polyline(line)) = &p.mark else { panic!() };
        let t = p.text.unwrap();
        assert!(t.x + t.w <= line[2].0 && close(t.y + t.h / 2.0, line[2].1));
    }

    #[test]
    fn bands_and_notes_swap_on_a_horizontal_chart() {
    let context = &Context::default();
        // Horizontal: the x channel runs down screen y (0..100), y across screen x (0..200).
        let band = placed(context, 3, Orientation::Horizontal).unwrap();
        let Some(Mark::Rect { x, y, w, h }) = band.mark else { panic!() };
        let along = |d: &str| (day(d) - day("2024-01-01")) / (day("2024-12-31") - day("2024-01-01")) * 100.0;
        assert_eq!((x, w), (0.0, 200.0));
        assert!(close(y, along("2024-06-01")) && close(y + h, along("2024-08-01")));
        let note = placed(context, 7, Orientation::Horizontal).unwrap();
        let from = note.connector.unwrap().from;
        assert!(close(from.0, 18_400_000.0 / 40_000_000.0 * 200.0) && close(from.1, along("2024-07-01T09:30")));
    }

    fn resolved(context: &Context, anns: Vec<Annotation>, reach: Reach) -> Vec<Placed<'static>> {
        let anns: &'static [Annotation] = Box::leak(anns.into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let mut c = ctx(anns, fonts, Orientation::Vertical);
        c.reach = reach;
        let c: &'static AnnotationCtx = Box::leak(Box::new(c));
        super::super::resolve(context, c).unwrap()
    }

    fn date_value(s: &str) -> Option<super::super::model::Scalar> {
        Some(super::super::model::Scalar::Date(s.into()))
    }

    fn date(s: &str) -> Option<Anchor> {
        Some(Anchor::Value { value: super::super::model::Scalar::Date(s.into()) })
    }

    /// `n` copies of contract annotation `i`, indexed in order, each edited.
    fn copies(i: usize, edits: &[&dyn Fn(&mut Annotation)]) -> Vec<Annotation> {
        edits
            .iter()
            .enumerate()
            .map(|(n, edit)| {
                let mut a = contract()[i].clone();
                a.index = n;
                edit(&mut a);
                a
            })
            .collect()
    }

    fn overlap(a: &Placed, b: &Placed) -> bool {
        let gap = text_gap(a).max(text_gap(b));
        let (a, b) = (text_box(a).unwrap(), text_box(b).unwrap());
        a.0 - gap < b.2 && b.0 - gap < a.2 && a.1 - gap < b.3 && b.1 - gap < a.3
    }

    fn text_of<'a>(p: &'a Placed) -> &'a TextBox {
        p.text.as_ref().unwrap()
    }

    #[test]
    fn close_x_rules_with_fixed_aligns_take_two_lines_and_the_rule_runs_to_the_upper_label() {
    let context = &Context::default();
        let items = resolved(context,
            copies(1, &[&|a| a.x = date("2024-02-01"), &|a| {
                a.x = date("2024-02-03");
                a.text = Some("x avg".into());
            }]),
            Reach::default(),
        );
        let (first, second) = (text_of(&items[0]), text_of(&items[1]));
        assert!(!overlap(&items[0], &items[1]), "{first:?} {second:?}");
        // An explicit align keeps its side: both start at their rules, one a line up.
        assert!(close(first.x, rule_x(&items[0])) && close(second.x, rule_x(&items[1])));
        assert_eq!(items.iter().filter(|p| p.stem.is_some()).count(), 1);
    }

    #[test]
    fn crowded_labels_near_the_plot_edge_stay_inside_it() {
    let context = &Context::default();
        let items = resolved(context, auto_rules(&[("2024-12-01", "Pricing change"), ("2024-12-04", "Pricing change")], false), Reach::default());
        assert_the_law(&items);
        assert!(items.iter().all(|p| text_of(p).x >= 0.0 && text_of(p).x + text_of(p).w <= 200.0));
    }

    #[test]
    fn outside_trend_text_sits_past_the_axis_column_whatever_the_curve_end() {
    let context = &Context::default();
        let reach = Reach { left: 0.0, top: 0.0, right: 40.0, bottom: 0.0 };
        for end in ["2024-07-01", "2024-12-31"] {
            let items = resolved(context, copies(11, &[&|a| {
                let trend = a.trend.as_mut().unwrap();
                trend.line.last_mut().unwrap().0 = super::super::model::Scalar::Date(end.into());
                trend.interval = None;
            }]), reach);
            let Some(Mark::Polyline(line)) = &items[0].mark else { panic!() };
            let t = text_of(&items[0]);
            assert!(close(t.x, 200.0 + 40.0 + AXIS_GAP), "{end}: {t:?}");
            assert!(close(t.y + t.h / 2.0, line[2].1), "{end}: {t:?}");
        }
    }

    fn long_trend_text(context: &Context, share: f64) -> TextBox {
        let items = resolved(context, copies(11, &[&|a| {
            a.text = Some(LONG.into());
            a.style.text.max_share = Some(share);
        }]), Reach::default());
        text_of(&items[0]).clone()
    }

    #[test]
    fn a_long_trend_text_wraps_and_its_share_of_the_plot_caps_the_measure() {
    let context = &Context::default();
        let (open, capped) = (long_trend_text(context, 1.0), long_trend_text(context, 0.5));
        assert!(open.lines.len() > 1 && open.w < 200.0, "{open:?}");
        assert!(capped.lines.len() > open.lines.len() && capped.w <= 100.0, "{capped:?}");
        // The cap narrows the measure; a word wider than it stays whole.
        let narrow = long_trend_text(context, 0.1);
        assert!(narrow.lines.iter().all(|l| !l.contains(' ')) || narrow.w <= 20.0, "{narrow:?}");
        assert!(narrow.w < capped.w, "{narrow:?}");
    }

    #[test]
    fn trend_texts_sharing_an_end_slide_apart_along_y() {
    let context = &Context::default();
        let items = resolved(context, copies(11, &[&|_| {}, &|a| a.text = Some("pred80".into())]), Reach::default());
        let (a, b) = (text_of(&items[0]), text_of(&items[1]));
        assert!(!overlap(&items[0], &items[1]), "{a:?} {b:?}");
        assert!(close(a.x, b.x) && !close(a.y, b.y));
    }

    #[test]
    fn band_texts_on_one_edge_slide_along_it() {
    let context = &Context::default();
        let mut anns = copies(3, &[&|_| {}]);
        anns.extend(copies(4, &[&|a| {
            a.index = 1;
            a.text = Some("y above".into());
            a.style.text.position = Position { edge: Edge::Top, align: Align::Center, overlay: true, auto_edge: false, auto_align: false };
        }]));
        let items = resolved(context, anns, Reach::default());
        let (a, b) = (text_of(&items[0]), text_of(&items[1]));
        assert!(!overlap(&items[0], &items[1]), "{a:?} {b:?}");
        assert!(close(a.y, b.y));
    }

    /// The contract band over `from..to` (dates), labeled `text`, placed against the 200px test plot.
    fn labeled_band(context: &Context, from: &str, to: &str, text: &str) -> (TextBox, (f64, f64)) {
        let anns = copies(3, &[&|a| {
            a.x = Some(Anchor::Range { from: date_value(from), to: date_value(to) });
            a.y = None;
            a.text = Some(text.into());
            a.style.text.position = Position { edge: Edge::Top, align: Align::Center, overlay: true, auto_edge: false, auto_align: false };
        }]);
        let items = resolved(context, anns, Reach::default());
        let Some(Mark::Rect { x, w, .. }) = items[0].mark else { panic!() };
        (text_of(&items[0]).clone(), (x, x + w))
    }

    /// A band across the full plot width, over y 0..20M, labeled `Now` at `edge` with overlay off.
    fn outside_band_text(context: &Context, edge: Edge, dx: f64) -> TextBox {
        let anns = copies(3, &[&|a| {
            a.x = None;
            a.y = Some(Anchor::Range { from: Some(super::super::model::Scalar::Number(0.0)), to: Some(super::super::model::Scalar::Number(20_000_000.0)) });
            a.text = Some("Now".into());
            a.style.text.dx = dx;
            a.style.text.position = Position { edge, align: Align::Center, overlay: false, auto_edge: false, auto_align: false };
        }]);
        text_of(&resolved(context, anns, Reach::default())[0]).clone()
    }

    #[test]
    fn a_band_label_placed_outside_stays_outside_the_plot_edges() {
    let context = &Context::default();
        let right = outside_band_text(context, Edge::Right, 0.0);
        assert!(right.x >= 200.0, "{right:?}");
        let left = outside_band_text(context, Edge::Left, 0.0);
        assert!(left.x + left.w <= 0.0 + 1e-9, "{left:?}");
    }

    #[test]
    fn an_authored_dx_moves_a_band_label_past_the_plot_edge() {
    let context = &Context::default();
        let t = labeled_band_dx(context, "2024-12-01", "2024-12-31", 30.0);
        assert!(t.x + t.w > 200.0, "{t:?}");
    }

    fn labeled_band_dx(context: &Context, from: &str, to: &str, dx: f64) -> TextBox {
        let anns = copies(3, &[&|a| {
            a.x = Some(Anchor::Range { from: date_value(from), to: date_value(to) });
            a.y = None;
            a.text = Some("Now".into());
            a.style.text.dx = dx;
            a.style.text.position = Position { edge: Edge::Top, align: Align::Center, overlay: true, auto_edge: false, auto_align: false };
        }]);
        text_of(&resolved(context, anns, Reach::default())[0]).clone()
    }

    fn band_line_width(line: &str) -> f64 {
        text::measure(&fonts(), line, &contract()[3].style.text).unwrap().w
    }

    #[test]
    fn a_band_label_is_centered_and_wraps_to_the_band_by_words() {
    let context = &Context::default();
        let (t, (x0, x1)) = labeled_band(context, "2024-02-01", "2024-06-01", "Current month label");
        assert!(t.lines.len() > 1, "{:?}", t.lines);
        assert_eq!(t.lines.join(" "), "Current month label");
        assert!(t.lines.iter().all(|l| band_line_width(l) <= x1 - x0 + 1e-9), "{:?} in {}", t.lines, x1 - x0);
        assert_eq!(t.anchor, TextAnchor::Middle);
        assert!(close(t.x + t.w / 2.0, (x0 + x1) / 2.0), "{t:?}");
    }

    #[test]
    fn a_band_label_wraps_to_its_max_width_in_place_of_the_band() {
    let context = &Context::default();
        let band = |max_width: Option<f64>| {
            let anns = copies(3, &[&|a| {
                a.x = Some(Anchor::Range { from: date_value("2024-03-01"), to: date_value("2024-03-20") });
                a.y = None;
                a.text = Some("Current month".into());
                a.style.text.max_width = max_width;
                a.style.text.position = Position { edge: Edge::Top, align: Align::Center, overlay: true, auto_edge: false, auto_align: false };
            }]);
            anns[0].validate("c").expect("a band takes a max_width");
            text_of(&resolved(context, anns, Reach::default())[0]).clone()
        };
        assert_eq!(band(None).lines, ["Current", "month"]);
        assert_eq!(band(Some(150.0)).lines, ["Current month"]);
    }

    #[test]
    fn a_short_band_label_stays_one_line() {
    let context = &Context::default();
        let (t, (x0, x1)) = labeled_band(context, "2024-03-01", "2024-06-01", "Now");
        assert_eq!(t.lines, ["Now"]);
        assert!(close(t.x + t.w / 2.0, (x0 + x1) / 2.0));
    }

    #[test]
    fn a_word_wider_than_its_band_stays_whole_centered_and_may_pass_the_band_edges() {
    let context = &Context::default();
        let (t, (x0, x1)) = labeled_band(context, "2024-03-01", "2024-03-20", "Current month");
        assert_eq!(t.lines, ["Current", "month"]);
        assert!(t.w > x1 - x0, "{t:?}");
        assert!(close(t.x + t.w / 2.0, (x0 + x1) / 2.0), "{t:?}");
    }

    #[test]
    fn a_band_label_wider_than_its_band_shifts_inward_at_the_plot_edge() {
    let context = &Context::default();
        let (t, _) = labeled_band(context, "2024-01-01", "2024-01-10", "Current month");
        assert!(t.x >= -1e-9, "{t:?}");
        let (t, _) = labeled_band(context, "2024-12-20", "2024-12-31", "Current month");
        assert!(t.x + t.w <= 200.0 + 1e-9, "{t:?}");
    }

    #[test]
    fn a_band_label_that_must_move_off_a_mark_flips_across_the_band_staying_centered() {
    let context = &Context::default();
        let anns = copies(3, &[&|a| {
            a.x = Some(Anchor::Range { from: date_value("2024-03-01"), to: date_value("2024-07-01") });
            a.y = None;
            a.text = Some("Now".into());
            a.style.text.position = Position { edge: Edge::Top, align: Align::Center, overlay: true, auto_edge: true, auto_align: false };
        }]);
        let mark = DataMark::Box(Bounds::new(0.0, 0.0, 200.0, 25.0));
        let items = resolved_over(context, anns, vec![mark.clone()]);
        let (t, Some(Mark::Rect { x, w, .. })) = (text_of(&items[0]), &items[0].mark) else { panic!() };
        assert!(!hits(&items[0], &mark), "{t:?}");
        assert_eq!(t.anchor, TextAnchor::Middle, "{t:?}");
        assert!(close(t.x + t.w / 2.0, x + w / 2.0), "{t:?}");
    }

    /// A 543x339 plot with the right axis' ink beside it, dated so that
    /// 2025-12-01 sits at x 364.6 and 2026-10-20 at x 520.
    fn wide_resolved(context: &Context, anns: Vec<Annotation>) -> Vec<Placed<'static>> {
        let anns: &'static [Annotation] = Box::leak(anns.into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let mut c = ctx(anns, fonts, Orientation::Vertical);
        c.plot = PlotRect { x: 0.0, y: 0.0, w: 543.0, h: 339.0 };
        let per_day = (520.0 - 364.6) / (day("2026-10-20") - day("2025-12-01"));
        let start = day("2025-12-01") - 364.6 / per_day;
        c.x = AxisMap::Time { extent: (start, start + 543.0 / per_day), range: (0.0, 543.0), grain: None };
        c.y = AxisMap::Linear { domain: (0.0, 31.0), range: (339.0, 0.0) };
        c.reach = Reach { left: 0.0, top: 0.0, right: 40.0, bottom: 30.0 };
        let c: &'static AnnotationCtx = Box::leak(Box::new(c));
        super::super::resolve(context, c).unwrap()
    }

    #[test]
    fn a_displaced_band_text_stays_beside_what_it_clears() {
    let context = &Context::default();
        let mut anns = copies(7, &[&|a| {
            a.x = date("2025-12-01");
            a.y = Some(Anchor::Value { value: super::super::model::Scalar::Number(30.75) });
            a.text = Some("Dec peak".into());
            a.connector = ConnectorKind::None;
            a.enclose = Some(Enclose::Circle);
            a.style.text.dx = 0.0;
            a.style.text.dy = 24.4;
        }]);
        anns.extend(copies(3, &[&|a| {
            a.index = 1;
            a.x = Some(Anchor::Range { from: date_value("2026-10-01"), to: date_value("2026-10-31") });
            a.text = Some("current month (outside data)".into());
        }]));
        let items = wide_resolved(context, anns);
        let (note, band) = (text_of(&items[0]), text_of(&items[1]));
        // The texts share their rows and collide only by their halos: the band's
        // text slides past the note, not across the plot.
        assert!(band.x >= note.x + note.w, "{note:?} {band:?}");
        assert!(band.x + band.w <= 543.0, "{band:?}");
    }

    #[test]
    fn a_slid_note_s_connector_and_rect_follow_its_text() {
    let context = &Context::default();
        let flat = |a: &mut Annotation| {
            a.style.text.dx = 0.0;
            a.style.text.dy = 0.0;
        };
        let boxed = |a: &mut Annotation| {
            flat(a);
            a.x = date("2024-03-05");
            a.enclose = Some(Enclose::Rect);
        };
        let items = resolved(context, copies(7, &[&|a| {
            flat(a);
            a.x = date("2024-03-01");
        }, &boxed]), Reach::default());
        let alone = resolved(context, copies(7, &[&boxed]), Reach::default());
        let (moved, own) = (text_of(&items[1]), text_of(&alone[0]));
        assert!(!overlap(&items[0], &items[1]));
        assert!(close(moved.y, own.y) && !close(moved.x, own.x), "{moved:?} {own:?}");
        let Some(Mark::Rect { x, .. }) = items[1].enclosure else { panic!() };
        assert!(close(x, moved.x - items[1].inset.unwrap()));
        let (c, c0) = (items[1].connector.as_ref().unwrap(), alone[0].connector.as_ref().unwrap());
        assert_eq!(c.from, c0.from);
        assert!(c.to.0 > c0.to.0);
    }

    #[test]
    fn edge_text_outside_the_plot_clears_the_axis_ink_there() {
    let context = &Context::default();
        let reach = Reach { left: 30.0, top: 6.0, right: 40.0, bottom: 25.0 };
        let bottom = |a: &mut Annotation| a.style.text.position = Position { edge: Edge::Bottom, align: Align::Start, overlay: false, auto_edge: false, auto_align: false };
        let rule = resolved(context, copies(1, &[&bottom]), reach);
        assert!(close(text_of(&rule[0]).y, 100.0 + 25.0 + GAP));
        let frame = resolved(context, copies(10, &[&|a| {
            a.panel = None;
            bottom(a);
        }]), reach);
        assert!(close(text_of(&frame[0]).y, 100.0 + 25.0 + GAP));
        // A trend's text right of its end, past the plot: beyond the right axis.
        let trend = resolved(context, copies(11, &[&|a| {
            let trend = a.trend.as_mut().unwrap();
            trend.line.last_mut().unwrap().0 = super::super::model::Scalar::Date("2024-12-31".into());
            trend.interval = None;
        }]), reach);
        let Some(Mark::Polyline(line)) = &trend[0].mark else { panic!() };
        let t = text_of(&trend[0]);
        assert!(close(line[2].0, 200.0) && close(t.x, 200.0 + 40.0 + AXIS_GAP));
        // No ink past an edge: text there stays where it was placed.
        let bare = resolved(context, copies(1, &[&bottom]), Reach::default());
        assert!(close(text_of(&bare[0]).y, 100.0 + GAP));
    }

    #[test]
    fn text_mostly_inside_the_plot_pulls_back_off_the_axis_ink() {
    let context = &Context::default();
        let reach = Reach { left: 30.0, top: 6.0, right: 40.0, bottom: 25.0 };
        // A y rule 12px under the plot top: its text above it crosses the top edge.
        let items = resolved(context, copies(0, &[&|a| {
            a.y = Some(Anchor::Value { value: super::super::model::Scalar::Number(35_200_000.0) })
        }]), reach);
        let t = text_of(&items[0]);
        assert!(close(t.y, 0.0), "{t:?}");
        // Text in the top margin past the right edge clears the top ink and
        // stays clear of the right axis' rows, so it keeps its x.
        let x = (day("2024-12-20") - day("2024-01-01")) / (day("2024-12-31") - day("2024-01-01")) * 200.0;
        let corner = resolved(context, copies(1, &[&|a| a.x = date("2024-12-20")]), reach);
        let t = text_of(&corner[0]);
        assert!(close(t.x, x) && close(t.y + t.h, -6.0 - GAP), "{t:?}");
    }

    fn resolved_over(context: &Context, anns: Vec<Annotation>, occupied: Vec<DataMark>) -> Vec<Placed<'static>> {
        resolved_over_in(context, anns, occupied, Orientation::Vertical)
    }

    fn resolved_over_in(context: &Context, anns: Vec<Annotation>, occupied: Vec<DataMark>, orientation: Orientation) -> Vec<Placed<'static>> {
        let anns: &'static [Annotation] = Box::leak(anns.into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let mut c = ctx(anns, fonts, orientation);
        c.occupied = occupied;
        let c: &'static AnnotationCtx = Box::leak(Box::new(c));
        super::super::resolve(context, c).unwrap()
    }

    fn hits(p: &Placed, m: &DataMark) -> bool {
        let t = text_of(p);
        m.overlaps(&Bounds::new(t.x, t.y, t.x + t.w, t.y + t.h))
    }

    /// Contract note 7 at `x`, 18.4M, bare text on an `auto` top edge.
    fn auto_note(x: &'static str) -> impl Fn(&mut Annotation) {
        move |a: &mut Annotation| {
            a.x = date(x);
            a.connector = ConnectorKind::None;
            a.text = Some("Peak".into());
            a.style.text.dx = 0.0;
            a.style.text.dy = 0.0;
            a.style.text.position.auto_edge = true;
        }
    }

    #[test]
    fn neighboring_notes_clear_each_other_and_the_marks() {
    let context = &Context::default();
        let (a, b) = (auto_note("2024-03-01"), auto_note("2024-03-08"));
        let alone = resolved(context, copies(7, &[&a]), Reach::default());
        // A taller bar right of each anchor, over where its text would sit.
        let t = text_of(&alone[0]);
        let bars: Vec<DataMark> =
            [t.x + t.w / 2.0 + 2.0, t.x + t.w / 2.0 + 14.0].map(|x| DataMark::rect(x, 10.0, 8.0, 90.0)).into();
        let items = resolved_over(context, copies(7, &[&a, &b]), bars.clone());
        assert!(!overlap(&items[0], &items[1]), "{:?} {:?}", text_of(&items[0]), text_of(&items[1]));
        for p in &items {
            assert!(bars.iter().all(|m| !hits(p, m)), "{:?}", text_of(p));
        }
    }

    #[test]
    fn a_rule_label_on_a_tick_label_slides_along_its_edge() {
    let context = &Context::default();
        let alone = resolved(context, copies(0, &[&|_| {}]), Reach::default());
        let own = text_of(&alone[0]).clone();
        let tick = DataMark::rect(own.x + own.w - 12.0, own.y, 12.0, own.h);
        let items = resolved_over(context, copies(0, &[&|_| {}]), vec![tick.clone()]);
        let moved = text_of(&items[0]);
        assert!(!hits(&items[0], &tick), "{moved:?}");
        assert!(close(moved.y, own.y) && close(moved.x + moved.w, own.x + own.w - 12.0 - CLEAR), "{moved:?} {own:?}");
        assert_eq!(items[0].mark, alone[0].mark);
    }

    #[test]
    fn an_auto_rule_label_takes_another_spot_on_its_rule_before_it_slides() {
    let context = &Context::default();
        let auto = |a: &mut Annotation| {
            a.style.text.position.auto_edge = true;
            a.style.text.position.auto_align = true;
        };
        let alone = resolved(context, copies(0, &[&auto]), Reach::default());
        let own = text_of(&alone[0]).clone();
        let tick = DataMark::rect(own.x + own.w - 12.0, own.y, 12.0, own.h);
        let items = resolved_over(context, copies(0, &[&auto]), vec![tick.clone()]);
        let moved = text_of(&items[0]);
        // The nearest free spot: under the rule's right end, not a slide along the top.
        assert!(!hits(&items[0], &tick), "{moved:?}");
        assert!(close(moved.y, 37.5 + GAP) && close(moved.x, own.x), "{moved:?}");
    }

    #[test]
    fn auto_moves_a_band_s_text_never_its_rect() {
    let context = &Context::default();
        let auto = |a: &mut Annotation| a.style.text.position.auto_edge = true;
        let alone = resolved(context, copies(3, &[&auto]), Reach::default());
        let own = text_of(&alone[0]).clone();
        let mark = DataMark::rect(own.x - 20.0, own.y - 4.0, own.w + 40.0, own.h + 8.0);
        let items = resolved_over(context, copies(3, &[&auto]), vec![mark.clone()]);
        assert!(!hits(&items[0], &mark), "{:?}", text_of(&items[0]));
        assert_eq!(items[0].mark, alone[0].mark);
    }

    #[test]
    fn a_blocked_band_text_moves_to_the_middle_of_its_column_and_stays_centered() {
    let context = &Context::default();
        let current = |a: &mut Annotation| {
            a.x = Some(Anchor::Range { from: date_value("2024-05-01"), to: date_value("2024-09-01") });
            a.text = Some("Current".into());
            a.style.text.position.auto_edge = true;
            a.style.text.position.auto_align = true;
        };
        let alone = resolved(context, copies(3, &[&current]), Reach::default());
        let own = text_of(&alone[0]).clone();
        let Some(Mark::Rect { x, w, .. }) = alone[0].mark else { panic!("a band draws a rect") };
        assert!(close(own.x + own.w / 2.0, x + w / 2.0), "{own:?}");
        // A target line across the top of the band, and a short bar at its foot.
        let line = DataMark::rect(x - 10.0, own.y + own.h / 2.0 - 1.5, w + 20.0, 3.0);
        let bar = DataMark::rect(x + 4.0, 80.0, w - 8.0, 20.0);
        let items = resolved_over(context, copies(3, &[&current]), vec![line.clone(), bar.clone()]);
        let moved = text_of(&items[0]);
        assert!(!hits(&items[0], &line) && !hits(&items[0], &bar), "{moved:?}");
        assert!(close(moved.y + moved.h / 2.0, 50.0) && close(moved.x, own.x) && moved.anchor == own.anchor, "{moved:?} {own:?}");
    }

    /// A blocked band label slides along the band's long side, whichever edge it sits on: down a
    /// column, across a row.
    #[test]
    fn a_blocked_band_text_slides_along_its_band_on_any_edge() {
    let context = &Context::default();
        for (orientation, edge) in [
            (Orientation::Vertical, Edge::Right),
            (Orientation::Horizontal, Edge::Top),
            (Orientation::Horizontal, Edge::Right),
        ] {
            let band = |a: &mut Annotation| {
                a.x = Some(Anchor::Range { from: date_value("2024-05-01"), to: date_value("2024-09-01") });
                a.text = Some("Current".into());
                a.style.text.position = Position { edge, align: Align::Center, overlay: true, auto_edge: false, auto_align: false };
            };
            let alone = resolved_over_in(context, copies(3, &[&band]), Vec::new(), orientation);
            let own = text_of(&alone[0]).clone();
            let Some(Mark::Rect { x, y, w, h }) = alone[0].mark else { panic!("a band draws a rect") };
            let blocker = DataMark::rect(own.x - 1.0, own.y - 1.0, own.w + 2.0, own.h + 2.0);
            let items = resolved_over_in(context, copies(3, &[&band]), vec![blocker.clone()], orientation);
            let moved = text_of(&items[0]);
            let (cx, cy) = (moved.x + moved.w / 2.0, moved.y + moved.h / 2.0);
            assert!(!hits(&items[0], &blocker), "{orientation:?} {edge:?}: {moved:?}");
            assert!((x..=x + w).contains(&cx) && (y..=y + h).contains(&cy), "{orientation:?} {edge:?} stays in its band: {moved:?}");
        }
    }

    #[test]
    fn a_note_leaving_its_side_draws_its_connector_or_warns() {
    let context = &Context::default();
        let note = auto_note("2024-07-01");
        let alone = resolved(context, copies(7, &[&note]), Reach::default());
        let own = text_of(&alone[0]).clone();
        // Everything above the anchor is taken.
        let above = || vec![DataMark::rect(0.0, 0.0, 200.0, own.y + own.h + GAP / 2.0)];
        let bare = resolved_over(context, copies(7, &[&note]), above());
        assert!(text_of(&bare[0]).y > own.y + own.h, "{:?}", text_of(&bare[0]));
        assert!(bare[0].connector.is_none() && bare[0].strayed);
        let linked = |a: &mut Annotation| {
            note(a);
            a.connector = ConnectorKind::Line;
        };
        let items = resolved_over(context, copies(7, &[&linked]), above());
        assert!(items[0].connector.is_some() && !items[0].strayed);
    }

    /// `auto_note` with its align left to placement too, as an unstyled note is.
    fn free_note(x: &'static str) -> impl Fn(&mut Annotation) {
        move |a: &mut Annotation| {
            auto_note(x)(a);
            a.style.text.position.auto_align = true;
        }
    }

    /// Contract note 7's anchor on the `ctx` plot, and how far `p`'s text box is from it.
    fn off_point(p: &Placed) -> f64 {
        let x = (day("2024-07-01") - day("2024-01-01")) / (day("2024-12-31") - day("2024-01-01")) * 200.0;
        let t = text_of(p);
        (t.x - x).max(x - t.x - t.w).max(0.0).hypot((t.y - 54.0).max(54.0 - t.y - t.h).max(0.0))
    }

    /// A block of ink over the columns `x0..x1` and rows `y0..y1`, all round the anchor's own
    /// dot: a mark under the anchor would be what the note annotates, and push nothing.
    fn around_anchor(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<DataMark> {
        [(x0, y0, 97.0, y1), (103.0, y0, x1, y1), (97.0, y0, 103.0, 51.0), (97.0, 57.0, 103.0, y1)]
            .map(|(a, b, c, d)| DataMark::rect(a, b, c - a, d - b))
            .into()
    }

    #[test]
    fn a_note_leaving_its_point_takes_the_nearest_clear_spot_with_a_connector() {
    let context = &Context::default();
        let note = free_note("2024-07-01");
        // Ink all round the anchor, its own row open only far to the right; open ground above.
        let wall = || around_anchor(0.0, 30.0, 150.0, 100.0);
        let items = resolved_over(context, copies(7, &[&note]), wall());
        let t = text_of(&items[0]);
        assert!(wall().iter().all(|m| !hits(&items[0], m)), "{t:?}");
        assert!(t.y + t.h < 30.0 && off_point(&items[0]) < 40.0, "{t:?}");
        assert!(items[0].connector.is_some() && !items[0].strayed, "{t:?}");
        // An authored side keeps the slide along it, and no connector.
        let authored = |a: &mut Annotation| {
            note(a);
            a.style.text.position.auto_edge = false;
        };
        let slid = resolved_over(context, copies(7, &[&authored]), wall());
        assert!(text_of(&slid[0]).x >= 150.0 && slid[0].connector.is_none(), "{:?}", text_of(&slid[0]));
    }

    #[test]
    fn a_note_that_moves_within_a_line_of_its_point_draws_no_connector() {
    let context = &Context::default();
        let note = free_note("2024-07-01");
        let alone = resolved(context, copies(7, &[&note]), Reach::default());
        let own = text_of(&alone[0]).clone();
        // A dot on the text's left half.
        let dot = DataMark::rect(own.x, own.y, 4.0, 4.0);
        let items = resolved_over(context, copies(7, &[&note]), vec![dot.clone()]);
        assert!(!hits(&items[0], &dot), "{:?}", text_of(&items[0]));
        assert!(off_point(&items[0]) <= own.h && items[0].connector.is_none(), "{:?}", text_of(&items[0]));
    }

    #[test]
    fn a_note_with_no_clear_spot_near_stays_by_its_point_and_warns() {
    let context = &Context::default();
        let note = free_note("2024-07-01");
        let short = |a: &mut Annotation| {
            note(a);
            a.style.line.as_mut().unwrap().length = Some(5.0);
        };
        // A slide along the row would clear the ink, but farther off than the connector reaches.
        let items = resolved_over(context, copies(7, &[&short]), around_anchor(60.0, 0.0, 200.0, 100.0));
        let t = text_of(&items[0]);
        assert!(off_point(&items[0]) <= t.h, "{t:?}");
        assert!(items[0].connector.is_none() && items[0].strayed);
    }

    #[test]
    fn a_note_no_slide_could_clear_stays_where_it_was_without_a_warning() {
    let context = &Context::default();
        let note = free_note("2024-07-01");
        let alone = resolved(context, copies(7, &[&note]), Reach::default());
        // Ink over the whole plot, as inside a fill: the note is no worse off than anywhere else.
        let items = resolved_over(context, copies(7, &[&note]), around_anchor(0.0, 0.0, 200.0, 100.0));
        assert_eq!(text_of(&items[0]), text_of(&alone[0]));
        assert!(items[0].connector.is_none() && !items[0].strayed);
    }

    #[test]
    fn a_rule_and_a_note_sit_at_a_category_s_slot_center() {
    let context = &Context::default();
        for (o, along) in [(Orientation::Vertical, 200.0), (Orientation::Horizontal, 100.0)] {
            let mut anns = contract();
            let west = Some(Anchor::Category { value: "West".into() });
            anns[1].x = west.clone();
            anns[7].x = west;
            anns[7].enclose = Some(Enclose::Circle);
            let fonts = fonts();
            let mut c = ctx(&anns, &fonts, o);
            c.x = AxisMap::Band {
                domain: vec!["East".into(), "West".into()],
                geometry: d3rs::scale::Band::new(2, [0.0, along], 0.0, 0.0, 0.5, false),
                days: None,
                range: (0.0, along),
            };
            let center = along * 0.75;
            let Some(Mark::Segment { a, b }) = place(context, &anns[1], &c).unwrap().unwrap().mark else { panic!() };
            let note = place(context, &anns[7], &c).unwrap().unwrap();
            assert!(note.connector.is_some());
            let Some(Mark::Circle { c: at, .. }) = note.enclosure else { panic!() };
            match o {
                Orientation::Vertical => assert!(close(a.0, center) && close(b.0, center) && close(at.0, center)),
                Orientation::Horizontal => assert!(close(a.1, center) && close(b.1, center) && close(at.1, center)),
            }
        }
    }

    /// The contract's note on "West" of a band axis of `slots` slots, `along` px
    /// across, with the given connector.
    fn bar_note(context: &Context, o: Orientation, slots: usize, connector: ConnectorKind) -> Placed<'static> {
        let along = if o == Orientation::Vertical { 200.0 } else { 100.0 };
        let mut anns = contract();
        anns[7].x = Some(Anchor::Category { value: "West".into() });
        anns[7].connector = connector;
        anns[7].enclose = None;
        let anns: &'static [Annotation] = Box::leak(anns.into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let mut c = ctx(anns, fonts, o);
        let mut domain: Vec<String> = (0..slots - 1).map(|i| format!("c{i}")).collect();
        domain.push("West".into());
        c.x = AxisMap::Band {
            domain,
            geometry: d3rs::scale::Band::new(slots, [0.0, along], 0.0, 0.0, 0.5, false),
            days: None,
            range: (0.0, along),
        };
        place(context, &anns[7], &c).unwrap().unwrap()
    }

    #[test]
    fn a_bar_note_gets_a_leader_only_when_its_text_outspans_its_slot() {
    let context = &Context::default();
        for o in [Orientation::Vertical, Orientation::Horizontal] {
            assert!(bar_note(context, o, 1, ConnectorKind::None).connector.is_none(), "{o:?}: a wide slot claims its text");
            assert!(bar_note(context, o, 40, ConnectorKind::None).connector.is_some(), "{o:?}: a thin slot cannot");
        }
    }

    #[test]
    fn an_authored_connector_always_draws_on_a_bar_note() {
    let context = &Context::default();
        assert!(bar_note(context, Orientation::Vertical, 1, ConnectorKind::Line).connector.is_some());
    }

    /// Four monthly bars over 200px (step 50, centers 25..175), with a trend
    /// whose y is the day count since 2024-01-01 at the given sample days.
    type Curve2 = Vec<(f64, f64)>;

    fn monthly_trend(context: &Context, samples: &[&str], range: Option<(&str, &str)>) -> (Curve2, Curve2) {
        use super::super::model::{Scalar, Trend};
        let days = ["2024-01-01", "2024-02-01", "2024-03-01", "2024-04-01"];
        let fit = |d: &str| Scalar::Date(d.into()).days().unwrap() - Scalar::Date(days[0].into()).days().unwrap();
        let mut anns = contract();
        anns[11].x = range.map(|(f, t)| Anchor::Range { from: date_value(f), to: date_value(t) });
        anns[11].trend = Some(Trend {
            line: samples.iter().map(|d| (Scalar::Date((*d).into()), fit(d))).collect(),
            interval: Some(samples.iter().map(|d| (Scalar::Date((*d).into()), fit(d) - 1.0, fit(d) + 1.0)).collect()),
        });
        let fonts = fonts();
        let mut c = ctx(&anns, &fonts, Orientation::Vertical);
        c.x = AxisMap::Band {
            domain: days.iter().map(|d| d.to_string()).collect(),
            geometry: d3rs::scale::Band::new(4, [0.0, 200.0], 0.0, 0.0, 0.5, false),
            days: Some(days.iter().map(|d| Scalar::Date((*d).into()).days().unwrap()).collect()),
            range: (0.0, 200.0),
        };
        c.layer_y = vec![AxisMap::Linear { domain: (0.0, 200.0), range: (100.0, 0.0) }];
        let p = place(context, &anns[11], &c).unwrap().unwrap();
        let Some(Mark::Polyline(line)) = p.mark else { panic!() };
        let Some(Mark::Area { hi, .. }) = p.interval else { panic!() };
        (line, hi)
    }

    #[test]
    fn a_band_trend_runs_from_the_first_bands_left_edge_to_the_last_bands_right_edge() {
    let context = &Context::default();
        // Half a band out: 15.5 days before Jan 1 and after Apr 1.
        let (line, hi) = monthly_trend(context, &["2023-12-16T12:00:00", "2024-01-01", "2024-04-01", "2024-04-16T12:00:00"], None);
        assert!(close(line[0].0, 0.0) && close(line[3].0, 200.0), "{line:?}");
        assert!(close(line[1].0, 25.0) && close(line[2].0, 175.0), "{line:?}");
        assert!(close(hi[0].0, 0.0) && close(hi[3].0, 200.0));
        // y = days since Jan 1 (-15.5 and 106.5 at the edges), on 0..200 over 100px.
        assert!(close(line[0].1, 100.0 + 15.5 / 2.0) && close(line[3].1, 100.0 - 106.5 / 2.0), "{line:?}");
    }

    #[test]
    fn a_band_trend_range_cuts_at_the_outer_edges_of_the_bands_it_covers() {
    let context = &Context::default();
        let dense = ["2023-12-01", "2024-01-01", "2024-02-01", "2024-03-01", "2024-04-01", "2024-05-01"];
        let (line, hi) = monthly_trend(context, &dense, Some(("2024-02-01", "2024-04-01")));
        // Feb and Mar: 50..150px.
        assert!(close(line.first().unwrap().0, 50.0) && close(line.last().unwrap().0, 150.0), "{line:?}");
        assert!(close(hi.first().unwrap().0, 50.0) && close(hi.last().unwrap().0, 150.0));
        // Half a band out: day 15.5 (Feb 1 less half of January) and day 75.5.
        assert!(close(line[0].1, 100.0 - 15.5 / 2.0) && close(line.last().unwrap().1, 100.0 - 75.5 / 2.0), "{line:?}");
    }

    #[test]
    fn a_missing_layer_is_a_payload_error() {
    let context = &Context::default();
        let anns = contract();
        let fonts = fonts();
        let mut c = ctx(&anns, &fonts, Orientation::Vertical);
        c.layer_y.clear();
        assert_eq!(place(context, &anns[11], &c).unwrap_err().code, "ERR-ANNOTATION-PAYLOAD");
    }

    /// Rules at `date`s, labeled, whose position leaves edge and align to placement.
    fn auto_rules(rules: &[(&str, &str)], overlay: bool) -> Vec<Annotation> {
        rules
            .iter()
            .enumerate()
            .map(|(n, (d, text))| {
                let mut a = contract()[1].clone();
                a.index = n;
                a.x = date(d);
                a.text = Some((*text).into());
                a.style.text.position = Position { edge: Edge::Top, align: Align::End, overlay, auto_edge: true, auto_align: true };
                a
            })
            .collect()
    }

    /// `resolved` over a plot `w` wide (the dates span it).
    fn resolved_wide(context: &Context, anns: Vec<Annotation>, w: f64) -> Vec<Placed<'static>> {
        resolved_wide_over(context, anns, w, Vec::new())
    }

    /// `resolved_wide` with `occupied` data marks under the annotations.
    fn resolved_wide_over(context: &Context, anns: Vec<Annotation>, w: f64, occupied: Vec<DataMark>) -> Vec<Placed<'static>> {
        let anns: &'static [Annotation] = Box::leak(anns.into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let mut c = ctx(anns, fonts, Orientation::Vertical);
        c.plot.w = w;
        c.x = AxisMap::Time { extent: (day("2024-01-01"), day("2024-12-31")), range: (0.0, w), grain: None };
        c.occupied = occupied;
        let c: &'static AnnotationCtx = Box::leak(Box::new(c));
        super::super::resolve(context, c).unwrap()
    }

    fn rule_x(p: &Placed) -> f64 {
        let Some(Mark::Segment { a, .. }) = p.mark else { panic!("not a rule") };
        a.0
    }

    /// Where a vertical rule's line stops at the top: its extension's end, else its own end.
    fn rule_top(p: &Placed) -> f64 {
        let Some(Mark::Segment { a, b }) = p.mark else { panic!("not a rule") };
        p.stem.map_or(a.1.min(b.1), |s| s[0].1.min(s[1].1))
    }

    /// The law: each label touches its own rule, no two labels overlap, and a label covers
    /// another rule's x only where that rule stops below it.
    fn assert_the_law(items: &[Placed]) {
        for (i, p) in items.iter().enumerate() {
            let t = text_of(p);
            let at = rule_x(p);
            assert!(close(t.x, at) || close(t.x + t.w, at), "label {i} does not touch its rule: {t:?} at {at}");
            for (j, q) in items.iter().enumerate().filter(|&(j, _)| j != i) {
                assert!(!overlap(p, q), "labels {i} and {j} overlap");
                let covers = t.x - 1.0 < rule_x(q) && rule_x(q) < t.x + t.w + 1.0;
                assert!(!covers || rule_top(q) >= t.y + t.h - 0.5, "label {i} covers rule {j}, which reaches it");
            }
        }
    }

    const LAUNCHES: [(&str, &str); 3] =
        [("2024-07-27", "Removed registration gating"), ("2024-08-03", "Binary auto-install"), ("2024-08-17", "v1 Compatibility Mode")];

    #[test]
    fn crowded_rule_labels_stay_at_their_rules_and_in_order() {
    let context = &Context::default();
        let items = resolved_wide(context, auto_rules(&LAUNCHES, false), 800.0);
        assert_the_law(&items);
        // Extra lines go up into the top margin, each rule running on to its label.
        assert!(items.iter().any(|p| p.stem.is_some()));
        assert!(items.iter().all(|p| text_of(p).y < 0.0));
    }

    #[test]
    fn crowded_overlay_labels_step_down_inside_the_plot_and_no_label_covers_a_rule() {
    let context = &Context::default();
        let items = resolved_wide(context, auto_rules(&LAUNCHES, true), 800.0);
        assert_the_law(&items);
        assert!(items.iter().all(|p| text_of(p).y >= 0.0 && p.stem.is_none()));
        // A rule in the crowd stops at its own label.
        assert!(items.iter().all(|p| rule_top(p) >= text_of(p).y + text_of(p).h));
    }

    /// The items that carry a group's circle and key entry.
    fn keyed<'a>(items: &'a [Placed<'static>]) -> Vec<&'a Placed<'static>> {
        items.iter().filter(|p| !p.badges.is_empty()).collect()
    }

    #[test]
    fn four_crowded_labels_number_every_rule_and_key_them_below_the_plot() {
    let context = &Context::default();
        let mut rules = LAUNCHES.to_vec();
        rules.push(("2024-08-10", "Pricing page test"));
        rules.push(("2024-01-15", "Docs relaunch"));
        let items = resolved_wide(context, auto_rules(&rules, false), 800.0);
        let mut by_x: Vec<&Placed> = items.iter().collect();
        by_x.sort_by(|a, b| rule_x(a).total_cmp(&rule_x(b)));
        // Rules a week apart seat as one circle each, numbered in rule order, each keyed under the plot.
        assert!(by_x.iter().enumerate().all(|(k, p)| p.number == Some(k + 1) && p.stem.is_some()));
        assert!(items.iter().all(|p| p.badges.len() == 2 && text_of(p).y >= 100.0));
    }

    #[test]
    fn crowded_y_rule_labels_step_out_into_columns_beside_their_rules() {
    let context = &Context::default();
        let anns: Vec<Annotation> = [(25_000_000.0, "Q3 target"), (23_800_000.0, "Plan"), (22_600_000.0, "Last year avg")]
            .iter()
            .enumerate()
            .map(|(n, (v, text))| {
                let mut a = contract()[0].clone();
                a.index = n;
                a.y = Some(Anchor::Value { value: super::super::model::Scalar::Number(*v) });
                a.text = Some((*text).into());
                a.style.text.position = Position { edge: Edge::Top, align: Align::End, overlay: false, auto_edge: true, auto_align: true };
                a
            })
            .collect();
        let items = resolved(context, anns, Reach::default());
        for (i, p) in items.iter().enumerate() {
            let t = text_of(p);
            let Some(Mark::Segment { a, .. }) = p.mark else { panic!() };
            assert!(close(t.y + t.h, a.1) || close(t.y, a.1), "label {i} is not on top of or beneath its rule: {t:?}");
            assert!(t.x >= 200.0, "label {i} is not out in the margin: {t:?}");
            let stem = p.stem.expect("every crowded y rule runs on to its label");
            for (j, q) in items.iter().enumerate().filter(|&(j, _)| j != i) {
                assert!(!overlap(p, q), "labels {i} and {j} overlap");
                let Some(Mark::Segment { a: qa, .. }) = q.mark else { panic!() };
                let covered = t.y - 1.0 < qa.1 && qa.1 < t.y + t.h + 1.0;
                let reaches = q.stem.unwrap()[1].0.max(q.stem.unwrap()[0].0) > t.x;
                assert!(!(covered && reaches), "label {i} covers rule {j}");
            }
            assert!(stem[0].0 <= 200.0 && stem[1].1 == a.1);
        }
        // Three rules this close need two columns: the labels do not all share one.
        let columns: std::collections::BTreeSet<i64> = items.iter().map(|p| text_of(p).x.round() as i64).collect();
        assert_eq!(columns.len(), 2, "{columns:?}");
    }

    #[test]
    fn a_label_that_would_cross_the_plot_edge_ends_at_its_rule_instead() {
    let context = &Context::default();
        let long = "Hide compare for non-customers";
        let items = resolved(context, auto_rules(&[("2024-12-24", long)], false), Reach::default());
        let t = text_of(&items[0]);
        assert!(close(t.x + t.w, rule_x(&items[0])) && t.x >= 0.0 && t.anchor == TextAnchor::End, "{t:?}");
        // Nothing reaches past the plot sideways, so the fit reserves no margin there.
        let anns: &'static [Annotation] = Box::leak(auto_rules(&[("2024-12-24", long)], false).into_boxed_slice());
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let c = ctx(anns, fonts, Orientation::Vertical);
        assert!(super::super::bounds(context, &c).unwrap().x2 <= 200.0);
        // An explicit align keeps its side, and the margin grows.
        let mut anns = auto_rules(&[("2024-12-24", long)], false);
        anns[0].style.text.position.auto_align = false;
        anns[0].style.text.position.align = Align::End;
        let t = text_of(&resolved(context, anns, Reach::default())[0]).clone();
        assert!(t.x + t.w > 200.0);
    }

    fn y_rules(values: &[(f64, &str)]) -> Vec<Annotation> {
        values
            .iter()
            .enumerate()
            .map(|(n, (v, text))| {
                let mut a = contract()[0].clone();
                a.index = n;
                a.y = Some(Anchor::Value { value: super::super::model::Scalar::Number(*v) });
                a.text = Some((*text).into());
                a.style.text.position = Position { edge: Edge::Top, align: Align::End, overlay: false, auto_edge: true, auto_align: true };
                a
            })
            .collect()
    }

    fn box_of(p: &Placed) -> Bounds {
        let t = text_of(p);
        Bounds::new(t.x, t.y, t.x + t.w, t.y + t.h)
    }

    fn boxes_meet(a: &Bounds, b: &Bounds) -> bool {
        a.x1 < b.x2 && a.x2 > b.x1 && a.y1 < b.y2 && a.y2 > b.y1
    }

    #[test]
    fn an_overlay_crowd_keeps_its_labels_off_the_data_under_the_top_band() {
    let context = &Context::default();
        // The data fills the band over the first two rules' labels, so those rows are no seat.
        let data = Bounds::new(300.0, 0.0, 520.0, 20.0);
        let items = resolved_wide_over(context, auto_rules(&LAUNCHES, true), 800.0, vec![DataMark::Box(data)]);
        for (i, p) in items.iter().enumerate() {
            assert!(!boxes_meet(&box_of(p), &data), "label {i} sits on the data: {:?}", text_of(p));
            assert!(p.badges.iter().all(|&(x, y)| !boxes_meet(&Bounds::new(x - 7.0, y - 7.0, x + 7.0, y + 7.0), &data)) || p.number.is_none());
        }
        assert_the_law(&items);
        // Without the data the labels take the top row, so the data did move them.
        let free = resolved_wide(context, auto_rules(&LAUNCHES, true), 800.0);
        assert!(free.iter().any(|p| boxes_meet(&box_of(p), &data)));
    }

    #[test]
    fn y_rule_columns_start_past_the_axis_ink_beside_the_plot() {
    let context = &Context::default();
        let reach = Reach { left: 0.0, top: 0.0, right: 30.0, bottom: 0.0 };
        let rules = [(25_000_000.0, "Q3 target"), (23_800_000.0, "Plan"), (22_600_000.0, "Last year avg")];
        let items = resolved(context, y_rules(&rules), reach);
        for p in &items {
            // The tick-label column spans the plot's right edge to `reach.right`.
            assert!(text_of(p).x >= 200.0 + 30.0, "{:?}", text_of(p));
            // The rule's run starts past the labels too, so it breaks around them.
            assert!(p.stem.unwrap()[0].0 >= 230.0, "{:?}", p.stem);
        }
    }

    fn wide_ctx(anns: &'static [Annotation], w: f64, occupied: Vec<DataMark>) -> &'static AnnotationCtx<'static> {
        let fonts: &'static FontBook = Box::leak(Box::new(fonts()));
        let mut c = ctx(anns, fonts, Orientation::Vertical);
        c.plot.w = w;
        c.x = AxisMap::Time { extent: (day("2024-01-01"), day("2024-12-31")), range: (0.0, w), grain: None };
        c.occupied = occupied;
        Box::leak(Box::new(c))
    }

    #[test]
    fn numbers_forced_by_the_data_alone_reach_the_fit_through_a_second_layout() {
    let context = &Context::default();
        // The data leaves a gap only a circle fits through, so only paint (which sees the data) numbers the rules.
        let data = vec![DataMark::Box(Bounds::new(150.0, 0.0, 449.0, 60.0)), DataMark::Box(Bounds::new(520.0, 0.0, 800.0, 60.0))];
        let anns: &'static [Annotation] = Box::leak(auto_rules(&LAUNCHES, true).into_boxed_slice());
        let layout = || {
            let fit = super::super::resolve(context, wide_ctx(anns, 800.0, Vec::new()))?;
            let painted = wide_ctx(anns, 800.0, data.clone());
            super::super::nodes(context, painted, Plane::Foreground)?;
            Ok((fit, super::super::resolve(context, painted)?))
        };
        let (once_fit, _) = layout().unwrap();
        assert!(once_fit.iter().all(|p| p.number.is_none()), "the fit alone seats the labels");
        let (fit, paint) = super::super::reserve_key(layout, || {
            super::super::force_numbers(anns);
            layout()
        }, |_| &[])
        .unwrap();
        // The fit reserves the key under the plot, and paint draws it there, off the data.
        assert!(fit.iter().all(|p| p.number.is_some()) && keyed(&fit).iter().all(|p| text_of(p).y >= 100.0));
        assert!(paint.iter().all(|p| p.number.is_some()) && keyed(&paint).iter().all(|p| text_of(p).y >= 100.0 && p.badges[0].1 < 100.0));
    }

    #[test]
    fn rules_at_one_position_each_keep_a_label_or_a_circle() {
    let context = &Context::default();
        for gap in [0.0, 1.0] {
            let day2 = if gap == 0.0 { "2024-07-01" } else { "2024-07-02" };
            // A day is 2.2px on an 800px plot: a pixel apart needs a plot where a day is about one.
            let w = if gap == 0.0 { 800.0 } else { 365.0 };
            let items = resolved_wide(context, auto_rules(&[("2024-07-01", "Removed registration gating"), (day2, "Binary auto-install")], false), w);
            assert_eq!(items.len(), 2);
            for p in &items {
                assert!(p.text.is_some() && p.number.is_none(), "two rules draw as labels");
            }
            assert!(!overlap(&items[0], &items[1]));
            // Both reach their own labels; the shared line is each one's own.
            assert!(items.iter().all(|p| close(text_of(p).x, rule_x(p)) || close(text_of(p).x + text_of(p).w, rule_x(p))));
        }
    }

    const SHARED: [&str; 4] = ["Removed registration gating", "Binary auto-install", "v1 Compatibility Mode", "Pricing page test"];

    fn shared_rules(days: [&'static str; 4]) -> Vec<(&'static str, &'static str)> {
        days.into_iter().zip(SHARED).collect()
    }

    /// One circle and one key entry for the whole group, listing its labels in rule order.
    fn assert_one_shared_circle(items: &[Placed<'static>]) {
        assert!(items.iter().all(|p| p.number == Some(1)), "{:?}", items.iter().map(|p| p.number).collect::<Vec<_>>());
        let keys = keyed(items);
        assert_eq!(keys.len(), 1, "one circle for the group");
        assert_eq!(text_of(keys[0]).lines.join(" "), SHARED.join("; "));
        assert!(items.iter().filter(|p| p.text.is_none()).count() == 3 && items.iter().all(|p| p.stem.is_some()));
    }

    #[test]
    fn four_rules_on_one_date_share_one_circle_and_the_key_lists_all_four() {
    let context = &Context::default();
        let items = resolved_wide(context, auto_rules(&shared_rules(["2024-07-01"; 4]), false), 800.0);
        assert_one_shared_circle(&items);
    }

    #[test]
    fn rules_a_pixel_and_a_half_apart_that_cannot_all_seat_merge_until_they_do() {
    let context = &Context::default();
        // A day is 0.74px on a 270px plot: two days is 1.5px. Eight rules cannot seat as eight circles.
        let days = ["2024-07-01", "2024-07-03", "2024-07-05", "2024-07-07", "2024-07-09", "2024-07-11", "2024-07-13", "2024-07-15"];
        let rules: Vec<(&str, &str)> = days.into_iter().zip(SHARED.into_iter().cycle()).collect();
        let items = resolved_wide(context, auto_rules(&rules, false), 270.0);
        assert!(items.iter().all(|p| p.number.is_some() && p.stem.is_some()));
        let keys = keyed(&items);
        assert!(!keys.is_empty() && keys.len() < 8, "{} circles", keys.len());
        for (i, a) in keys.iter().enumerate() {
            let c = a.badges[0];
            for b in &keys[i + 1..] {
                let d = b.badges[0];
                assert!((c.0 - d.0).hypot(c.1 - d.1) >= 14.0 - 1e-6, "circles overlap: {c:?} {d:?}");
            }
        }
        // Every label still appears in some key entry.
        let key_text: String = keys.iter().map(|p| text_of(p).lines.join(" ")).collect::<Vec<_>>().join("; ");
        assert!(SHARED.iter().all(|l| key_text.contains(l)));
    }

    #[test]
    fn four_rules_a_pixel_and_a_half_apart_seat_as_four_circles() {
    let context = &Context::default();
        let items = resolved_wide(context, auto_rules(&shared_rules(["2024-07-01", "2024-07-03", "2024-07-05", "2024-07-07"]), false), 270.0);
        assert_eq!(keyed(&items).len(), 4);
        assert!(items.iter().enumerate().all(|(i, p)| p.number == Some(i + 1)));
    }

    #[test]
    fn two_groups_far_apart_keep_two_circles() {
    let context = &Context::default();
        let rules: Vec<(&str, &str)> = ["2024-02-01"; 4].into_iter().chain(["2024-09-01"; 4]).zip(SHARED.into_iter().cycle()).collect();
        let items = resolved_wide(context, auto_rules(&rules, false), 800.0);
        let mut numbers: Vec<usize> = keyed(&items).iter().map(|p| p.number.unwrap()).collect();
        numbers.sort_unstable();
        assert_eq!(numbers, [1, 2]);
    }

    #[test]
    fn circles_sit_over_the_data_when_every_seat_is_on_it() {
    let context = &Context::default();
        // The data fills the whole plot, so no seat clears it; a circle over a line still names its rule.
        let data = vec![DataMark::Box(Bounds::new(0.0, 0.0, 800.0, 100.0))];
        let items = resolved_wide_over(context, auto_rules(&shared_rules(["2024-07-01"; 4]), true), 800.0, data);
        let keys = keyed(&items);
        assert_eq!(keys.len(), 1);
        assert!(keys[0].badges[0].1 < 100.0, "the circle sits in the plot");
    }

    #[test]
    fn a_label_flipped_off_the_plot_edge_is_seated_with_the_crowd_it_joins() {
    let context = &Context::default();
        // 120 and 130 crowd as authored; 190's label crosses the edge and flips back over them.
        let rules = [("2024-08-07", "Pricing change"), ("2024-08-25", "Binary auto-install"), ("2024-12-10", "Pricing change")];
        let items = resolved(context, auto_rules(&rules, false), Reach::default());
        assert_the_law(&items);
        assert!(items.iter().all(|p| text_of(p).x >= 0.0 && text_of(p).x + text_of(p).w <= 200.0));
    }

    #[test]
    fn a_note_keeps_off_a_settled_circle_and_its_extension() {
    let context = &Context::default();
        let mut anns = auto_rules(&shared_rules(["2024-07-01"; 4]), false);
        let mut note = contract()[7].clone();
        note.index = 4;
        note.x = date("2024-07-01");
        note.y = Some(Anchor::Value { value: super::super::model::Scalar::Number(40_000_000.0) });
        note.connector = ConnectorKind::None;
        note.enclose = None;
        note.style.text.dx = 0.0;
        note.style.text.dy = 0.0;
        anns.push(note);
        let items = resolved_wide(context, anns, 800.0);
        let note = box_of(&items[4]);
        for p in &items[..4] {
            for &(x, y) in &p.badges {
                assert!(!boxes_meet(&note, &Bounds::new(x - 7.0, y - 7.0, x + 7.0, y + 7.0)), "the note sits on a circle: {note:?}");
            }
            if let Some([a, b]) = p.stem {
                let run = Bounds::new(a.0.min(b.0) - 0.5, a.1.min(b.1) - 0.5, a.0.max(b.0) + 0.5, a.1.max(b.1) + 0.5);
                assert!(!boxes_meet(&note, &run), "the note sits on an extension: {note:?}");
            }
        }
    }
}
