//! Where a chart's value labels sit: `place_value_labels` ranks a label's spots on which series is nearest, fills and gridlines, and how far
//! the label moves, against what the plot drew ([`obstacles`]).

use diagnostic::{codes, diag, Diagnostic};
use scene::{Node, Role, Shape};
use serde_json::json;

pub use crate::plot::annotation::intersection;
use crate::plot::annotation::DataMark;
use crate::text_ink::{slide_within, text_ink};
use crate::vega_bounds::Bounds;

/// The WCAG contrast against the canvas at which a gridline reads as text-strength ink.
const HEAVY_GRID_CONTRAST: f64 = 4.5;

/// Overlap areas and distances closer than this tie.
pub const EPS: f64 = 1e-6;

/// The line and point position maps (identical but
/// for `middle`'s align): the (align, baseline, dx, dy) of a point value label at an authored `position`; `None` for an unknown one.
pub fn value_label_anchor(position: &str) -> Option<(&'static str, &'static str, f64, f64)> {
    Some(match position {
        "top" => ("center", "bottom", 0.0, -4.0),
        "bottom" => ("center", "top", 0.0, 4.0),
        "left" => ("right", "middle", -4.0, 0.0),
        "right" => ("left", "middle", 4.0, 0.0),
        "middle" => ("center", "middle", 0.0, 0.0),
        _ => return None,
    })
}

/// Where one value-label caption sits: `edge` is the fraction across its band
/// the caption anchors at (`None`: the datum's own position), then the text's
/// alignment, baseline and offset.
#[derive(Clone, Copy, PartialEq)]
pub struct CaptionSpot {
    pub edge: Option<f64>,
    pub align: &'static str,
    pub baseline: &'static str,
    pub dx: f64,
    pub dy: f64,
}

impl CaptionSpot {
    /// `top`'s anchor and offsets.
    pub fn top() -> CaptionSpot {
        let (align, baseline, dx, dy) = value_label_anchor("top").expect("top is a value-label position");
        CaptionSpot { edge: None, align, baseline, dx, dy }
    }

    /// The spot of a layer's captions: the authored position's anchor, an
    /// authored `dx`/`dy` replacing the anchor's own offset. On a band-width mark `band` says whether the
    /// caption's band is the domain's `(leading, trailing)` one: `left`/`right` anchor at their band's edge, and
    /// a caption whose band has no room on that side falls back to `top` at the band's center with `top`'s own
    /// offsets (`build_line_text_layers`).
    pub fn of(position: &str, (dx, dy): (Option<f64>, Option<f64>), band: Option<(bool, bool)>) -> Result<CaptionSpot, String> {
        let (align, baseline, anchor_dx, anchor_dy) = value_label_anchor(position)
            .ok_or_else(|| format!("value labels position {position:?} is none of top, bottom, left, right or middle"))?;
        let anchored = CaptionSpot { edge: None, align, baseline, dx: dx.unwrap_or(anchor_dx), dy: dy.unwrap_or(anchor_dy) };
        let Some((leading, trailing)) = band else { return Ok(anchored) };
        let (blocked, edge) = match position {
            "left" => (leading, 0.0),
            "right" => (trailing, 1.0),
            _ => return Ok(anchored),
        };
        if blocked {
            return Ok(CaptionSpot::top());
        }
        Ok(CaptionSpot { edge: Some(edge), ..anchored })
    }
}

/// The gap an `auto` value label keeps from marks and from other labels.
pub const LABEL_PAD: f64 = 3.0;
/// The gap it keeps from another value label: a word space, so two numbers never read as one.
pub const LABEL_GAP: f64 = 6.0;
/// The gap it keeps from a baseline rule.
pub const RULE_PAD: f64 = 1.0;
/// The gap it keeps from a line, which its own label necessarily passes close to.
pub const LINE_PAD: f64 = 2.0;
/// The gap a series name keeps from an annotation rule: a name closer than about a label height
/// reads as that rule's caption.
pub const ANNOTATION_RULE_PAD: f64 = 12.0;
/// A preferred spot with at least this much room to spare stays put.
const COMFORT: f64 = 2.0 * LABEL_PAD;
/// Slack past this buys nothing: a spot this open ranks by tier, so a label stays centered on its datum.
const OPEN_ENOUGH: f64 = LABEL_PAD;
/// How much further out than its default offset a label may step off a sloped line.
const STEP_OUT: [f64; 2] = [4.0, 8.0];
/// Points nearer than this read as one point.
const COINCIDENT: f64 = 6.0;
/// Scatter points nearer than this share a label's height, so their labels part sideways.
const PAIR_REACH: f64 = 12.0;
/// Both offsets of a label set off a corner of its datum.
const DIAGONAL: f64 = 4.0;
/// A label set off each corner of its datum, as `value_label_anchor` gives a side: `(align, baseline, dx, dy)`.
pub const DIAGONALS: [(&str, &str, f64, f64); 4] = [("left", "bottom", DIAGONAL, -DIAGONAL), ("right", "bottom", -DIAGONAL, -DIAGONAL), ("left", "top", DIAGONAL, DIAGONAL), ("right", "top", -DIAGONAL, DIAGONAL)];
/// The radius a label's default offset already clears; a larger marker pushes it out.
const OWN_REF_RADIUS: f64 = 3.0;
/// How much further off its point a name beside it stands than a value does: a word needs the air a numeral does not.
const NAME_SIDE_STEP: f64 = 1.5;
/// A label with no clear spot slides sideways along its row in steps this wide before it drops.
const SLIDE_STEP: f64 = 2.0;
/// How far a slid label's ink may end from its point's x and still read as that point's.
const SLIDE_REACH: f64 = 12.0;

/// Something a value label keeps off, with the gap it keeps from it: a box, or a
/// stroked segment (`stroke`: its ends and half width), which `b` bounds.
#[derive(Clone)]
pub struct Obstacle {
    pub b: Bounds,
    pub pad: f64,
    /// A fill a label may sit over; a spot clear of every soft box ranks above one over it.
    pub soft: bool,
    /// A gridline a label may cross; a spot clear of every faint box ranks above one on it.
    pub faint: bool,
    /// A gridline drawn at text contrast: it strikes through digits in either direction.
    heavy: bool,
    pub stroke: Option<([(f64, f64); 2], f64)>,
}

impl Obstacle {
    pub fn mark(b: Bounds) -> Self {
        Obstacle { b, pad: LABEL_PAD, soft: false, faint: false, heavy: false, stroke: None }
    }

    pub fn label(b: Bounds) -> Self {
        Obstacle { pad: LABEL_GAP, ..Obstacle::mark(b) }
    }

    pub fn rule(b: Bounds) -> Self {
        Obstacle { b, pad: RULE_PAD, soft: false, faint: false, heavy: false, stroke: None }
    }

    /// A rule or band drawn by an annotation, which a series name keeps `ANNOTATION_RULE_PAD` from.
    pub fn annotation(b: Bounds) -> Self {
        Obstacle { pad: ANNOTATION_RULE_PAD, ..Obstacle::rule(b) }
    }

    pub fn grid(b: Bounds, heavy: bool) -> Self {
        Obstacle { faint: true, heavy, ..Obstacle::rule(b) }
    }

    /// A chart mark as obstacles: a line is its true stroke, an area's fill soft column boxes.
    pub fn of_mark(mark: &DataMark) -> Vec<Obstacle> {
        match mark {
            DataMark::Tinted(inner, ..) => Obstacle::of_mark(inner),
            DataMark::Line { points, width } => {
                let (a, z) = (points[0], points[1]);
                let b = Bounds::new(a.0.min(z.0), a.1.min(z.1), a.0.max(z.0), a.1.max(z.1));
                vec![Obstacle { b, pad: LINE_PAD, soft: false, faint: false, heavy: false, stroke: Some(([a, z], width / 2.0)) }]
            }
            DataMark::Polygon(_) => mark.boxes().into_iter().map(|b| Obstacle { soft: true, ..Obstacle::mark(b) }).collect(),
            DataMark::Box(_) => mark.boxes().into_iter().map(Obstacle::mark).collect(),
        }
    }

    /// Whether a label keeps off this obstacle at all: a fill may be sat over, a gridline crossed.
    pub fn hard(&self) -> bool {
        !self.soft && !self.faint
    }

    /// The area `b`, padded by this obstacle's gap, shares with its box.
    pub fn overlap(&self, b: &Bounds) -> f64 {
        intersection(&b.expand(self.pad), &self.b)
    }

    /// How far `b` clears this obstacle's pad: negative where it intrudes.
    pub fn slack(&self, b: &Bounds) -> f64 {
        self.gap(b) - self.pad
    }

    /// Whether this line or rule runs between a point at `from` and its label at `to`, so the label would read
    /// across it. A line or rule through the point itself (its own line) parts nothing.
    pub fn parts(&self, from: (f64, f64), to: (f64, f64)) -> bool {
        match &self.stroke {
            Some(([a, z], _)) => path_distance(&[*a, *z], from) > EPS && segments_cross((from, to), (*a, *z)),
            None => self.pad == RULE_PAD && segment_box_distance(from, from, &self.b) > 0.0 && segment_box_distance(from, to, &self.b) == 0.0,
        }
    }

    /// The distance from `b` to this obstacle's ink (0 when they touch).
    pub fn gap(&self, b: &Bounds) -> f64 {
        let Some(([a, z], half)) = &self.stroke else { return gap(b, &self.b) };
        if gap(b, &self.b) - half > 3.0 * LABEL_PAD + 16.0 {
            return f64::INFINITY;
        }
        (segment_box_distance(*a, *z, b) - half).max(0.0)
    }
}

/// Whether segments `p` and `q` cross at a point inside both.
fn segments_cross(p: ((f64, f64), (f64, f64)), q: ((f64, f64), (f64, f64))) -> bool {
    let side = |(a, b): ((f64, f64), (f64, f64)), c: (f64, f64)| ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).signum();
    side(p, q.0) * side(p, q.1) < 0.0 && side(q, p.0) * side(q, p.1) < 0.0
}

/// The distance between segment `p`-`q` and `b`.
pub fn segment_box_distance(p: (f64, f64), q: (f64, f64), b: &Bounds) -> f64 {
    // Liang-Barsky: a segment through the box is at distance 0.
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let d = (q.0 - p.0, q.1 - p.1);
    let mut crosses = true;
    for (delta, lo, hi, start) in [(d.0, b.x1, b.x2, p.0), (d.1, b.y1, b.y2, p.1)] {
        if delta.abs() < EPS {
            crosses &= start >= lo && start <= hi;
        } else {
            let (ta, tb) = ((lo - start) / delta, (hi - start) / delta);
            t0 = t0.max(ta.min(tb));
            t1 = t1.min(ta.max(tb));
        }
    }
    if crosses && t0 <= t1 {
        return 0.0;
    }
    let to_box = |pt: (f64, f64)| (b.x1 - pt.0).max(pt.0 - b.x2).max(0.0).hypot((b.y1 - pt.1).max(pt.1 - b.y2).max(0.0));
    let corners = [(b.x1, b.y1), (b.x2, b.y1), (b.x1, b.y2), (b.x2, b.y2)];
    corners.iter().map(|c| path_distance(&[p, q], *c)).fold(to_box(p).min(to_box(q)), f64::min)
}

/// Laid-out nodes and the shift that takes their frame into the plot's.
pub type Frame<'a> = (&'a [Node], (f64, f64));

/// What a value label keeps off, read from the laid-out nodes: the marks among `plot`, and in
/// `plot` and every `beside` frame the gridlines (`Role::Grid` lines, and the x-ray's `Role::Xray` lines), reference and annotation rules
/// (`Role::Rule` and drawn `Role::Annotation` lines), axis lines and tick marks, and measured axis, label and annotation text. A line
/// is inflated by its stroke width.
/// A gridline at `HEAVY_GRID_CONTRAST` or more against `canvas` is heavy.
pub fn obstacles(plot: &[Node], beside: &[Frame], canvas: &str) -> Result<Vec<Obstacle>, Diagnostic> {
    let mut out: Vec<Obstacle> = DataMark::plot_marks(plot).iter().flat_map(Obstacle::of_mark).collect();
    // A fill may be sat over, its side line not.
    out.extend(DataMark::side_lines(plot, canvas).into_iter().map(Obstacle::rule));
    for (nodes, (dx, dy)) in std::iter::once((plot, (0.0, 0.0))).chain(beside.iter().copied()) {
        for d in scene::drawn(nodes, |role| matches!(role, Role::Grid | Role::Xray | Role::Rule | Role::Annotation | Role::Axis | Role::Label)) {
            // 1 is SVG's initial `stroke-width`: a line that sets none draws that wide.
            let (b, half) = (&d.bounds, d.paint_num("stroke-width").unwrap_or(1.0) * d.map.a.hypot(d.map.b) / 2.0);
            let shifted = |pad: f64| Bounds::new(b.x1 - pad + dx, b.y1 - pad + dy, b.x2 + pad + dx, b.y2 + pad + dy);
            // A scatter point's drops draw only under the pointer, so names ignore them; the card-hover gridlines still count.
            if d.paint("visibility") == Some("hidden") && d.paint("class") != Some(crate::plot::xray::OVER) {
                continue;
            }
            match (&d.node.role, &d.node.shape) {
                (Role::Grid | Role::Xray, Shape::Line { .. }) => out.push(grid_obstacle(&d, shifted(half), canvas)?),
                (Role::Rule, Shape::Line { .. }) => out.push(Obstacle::rule(shifted(half))),
                (Role::Axis, Shape::Line { .. }) => out.push(Obstacle::mark(shifted(half))),
                // An annotation's hover target is an invisible wide line: only its drawn rule is in the way.
                (Role::Annotation, Shape::Line { .. }) if d.paint_num("opacity").unwrap_or(1.0) > 0.0 => out.push(Obstacle::rule(shifted(half))),
                (Role::Axis | Role::Label | Role::Annotation, Shape::Text { .. }) => out.push(Obstacle::mark(shifted(0.0))),
                _ => {}
            }
        }
    }
    Ok(out)
}

/// The gridline `d`, its box `b`: heavy where its paint reaches [`HEAVY_GRID_CONTRAST`] against `canvas`.
pub fn grid_obstacle(d: &scene::Drawn<'_>, b: Bounds, canvas: &str) -> Result<Obstacle, Diagnostic> {
    let heavy = match d.paint("stroke") {
        Some(stroke) => {
            let opacity = d.paint_num("opacity").unwrap_or(1.0) * d.paint_num("stroke-opacity").unwrap_or(1.0);
            let painted = painted_on(stroke, opacity, canvas).map_err(diag::err_internal)?;
            dbt_charts_color::wcag_contrast(&painted, canvas).map_err(diag::err_internal)? >= HEAVY_GRID_CONTRAST
        }
        None => false,
    };
    Ok(Obstacle::grid(b, heavy))
}

/// The opaque color a line of `stroke` at `opacity` paints on the opaque `canvas`. A stroke
/// that does not parse paints nothing, as in [`dbt_charts_color::ink_canvas`].
fn painted_on(stroke: &str, opacity: f64, canvas: &str) -> Result<String, String> {
    let ink = dbt_charts_color::parse_css_color(&dbt_charts_color::ink_canvas(&[stroke, canvas])?)?;
    let (r, g, b, _) = dbt_charts_color::composite_over((ink.0, ink.1, ink.2, opacity), dbt_charts_color::parse_css_color(canvas)?);
    Ok(dbt_charts_color::rgb01_to_hex(r, g, b))
}

/// The gridlines among `plot` drawn at text contrast on `canvas`: a value label that cannot
/// move freely still keeps off them.
pub fn strikes(plot: &[Node], canvas: &str) -> Result<Vec<Obstacle>, Diagnostic> {
    Ok(obstacles(plot, &[], canvas)?.into_iter().filter(|o| o.heavy).collect())
}

/// The measured axis text among `frames` as `(top, bottom, text)` in the plot's frame: the drawn tick labels.
pub fn tick_labels(frames: &[Frame]) -> Vec<(f64, f64, String)> {
    let axis_text = frames.iter().flat_map(|&(nodes, shift)| scene::drawn(nodes, |role| *role == Role::Axis).into_iter().map(move |d| (d, shift)));
    axis_text.filter_map(|(d, (_, dy))| Some((d.bounds.y1 + dy, d.bounds.y2 + dy, d.node.text_content()?))).collect()
}

/// The height of every horizontal gridline among `nodes`, in their frame.
pub fn grid_rows(nodes: &[Node]) -> Vec<f64> {
    let grid = scene::drawn(nodes, |role| *role == Role::Grid);
    grid.into_iter().filter(|d| matches!(d.node.shape, Shape::Line { .. }) && d.bounds.y1 == d.bounds.y2).map(|d| d.bounds.y1).collect()
}

/// The drawn tick a value label at height `y` only repeats: level with it and reading the same
/// text (a ruler's anchor tick spells its magnitude word in capitals, `$175K`, where a value label spells it `$175k`). `ticks` are the drawn tick labels' `(top, bottom, text)`.
pub fn repeats_axis(y: f64, text: &str, ticks: &[(f64, f64, String)]) -> Option<usize> {
    ticks.iter().position(|(top, bottom, label)| (*top..=*bottom).contains(&y) && label.eq_ignore_ascii_case(text))
}

/// The drawn tick a value label inked at `ink` would read onto: its text box overlaps the label's and reads the same text.
pub fn repeats_axis_in(ink: &Bounds, text: &str, ticks: &[(f64, f64, String)]) -> Option<usize> {
    ticks.iter().position(|(top, bottom, label)| *top < ink.y2 && ink.y1 < *bottom && label.eq_ignore_ascii_case(text))
}

/// `WARN-VALUE-LABELS-NO-MARKERS`: a line or area with value labels on several series and no
/// point markers, so a label cannot be traced to its own series' point. A label that moved stays
/// within reach of its point; one that cannot is left out.
pub fn warn_value_labels_no_markers(chart_id: &str) {
    diagnostic::warn(Diagnostic::new(&codes::WARN_VALUE_LABELS_NO_MARKERS, [("chart_id", json!(chart_id))]));
}

/// Which end values print, each level with its own dot: of those at heights `ys`, all where no two stand within `apart`, else the
/// highest, the lowest and the one nearest their middle that clears both.
pub fn level_ends(ys: &[f64], apart: f64) -> Vec<usize> {
    let mut by_height: Vec<usize> = (0..ys.len()).collect();
    by_height.sort_by(|&a, &b| ys[a].total_cmp(&ys[b]));
    let clear = |a: usize, b: usize| (ys[a] - ys[b]).abs() > apart;
    if by_height.windows(2).all(|pair| clear(pair[0], pair[1])) {
        return by_height;
    }
    let (high, low) = (by_height[0], by_height[by_height.len() - 1]);
    let mid = (ys[high] + ys[low]) / 2.0;
    let middle = by_height.iter().copied().filter(|&at| clear(at, high) && clear(at, low)).min_by(|&a, &b| (ys[a] - mid).abs().total_cmp(&(ys[b] - mid).abs()));
    [Some(high), Some(low).filter(|&low| clear(low, high)), middle].into_iter().flatten().collect()
}

/// Which of `points` keep a label: of points that read as one, the top-painted.
pub fn top_of_each_cluster(points: &[(f64, f64)], paint_rank: &[usize]) -> Vec<bool> {
    let mut by_rank: Vec<usize> = (0..points.len()).collect();
    by_rank.sort_by_key(|&i| std::cmp::Reverse(paint_rank[i]));
    let mut keep = vec![false; points.len()];
    for i in by_rank {
        let near = |j: usize| (points[i].0 - points[j].0).hypot(points[i].1 - points[j].1) < COINCIDENT;
        keep[i] = !(0..points.len()).any(|j| keep[j] && near(j));
    }
    keep
}

/// For each point, the side its label takes when one other point sits on top of it:
/// `right` for the upper-right of the two, `left` for the other, so neither label
/// sits between them.
pub fn pair_sides(points: &[(f64, f64)]) -> Vec<Option<&'static str>> {
    let distance = |i: usize, j: usize| (points[i].0 - points[j].0).hypot(points[i].1 - points[j].1);
    let nearest = |i: usize| (0..points.len()).filter(|&j| j != i).min_by(|&a, &b| distance(i, a).total_cmp(&distance(i, b)));
    (0..points.len())
        .map(|i| {
            let j = nearest(i).filter(|&j| distance(i, j) < PAIR_REACH && nearest(j) == Some(i))?;
            let (dx, dy) = (points[i].0 - points[j].0, points[j].1 - points[i].1);
            Some(if dx + dy > 0.0 || (dx + dy == 0.0 && i > j) { "right" } else { "left" })
        })
        .collect()
}

/// The spot a parted pair's label takes: beside its point, or on the same diagonal
/// when a gridline `rows` would run through the digits, or on the plot's inner side
/// when the side spot leaves the plot, so a pair on an edge stays together inside it.
pub fn pair_spot(side: &str, anchor: (f64, f64), width: f64, size: f64, plot_w: f64, rows: &[f64]) -> CaptionSpot {
    let (right, reach) = (side == "right", DIAGONAL + width);
    let inside = if right { anchor.0 + reach <= plot_w } else { anchor.0 - reach >= 0.0 };
    if inside && !rows.iter().any(|y| (y - anchor.1).abs() <= size / 2.0) {
        let (align, baseline, dx, dy) = value_label_anchor(side).expect("a value-label position");
        return CaptionSpot { edge: None, align, baseline, dx, dy };
    }
    let ahead = right == inside;
    let (dy, baseline) = if right { (-DIAGONAL, "bottom") } else { (DIAGONAL, "top") };
    CaptionSpot { edge: None, align: if ahead { "left" } else { "right" }, baseline, dx: if ahead { DIAGONAL } else { -DIAGONAL }, dy }
}

/// One value label to place.
pub struct LabelReq {
    /// The datum's pixel.
    pub anchor: (f64, f64),
    pub width: f64,
    pub preferred: CaptionSpot,
    /// A line's authored position, or a spot tied to its band, never moves or drops.
    pub movable: bool,
    /// `preferred` is where the author put the label: a movable one stays there wherever it is clear, however close its neighbors.
    pub authored: bool,
    /// The label is its point's name: it crosses no gridline, either way, where another of its spots is clear, never stands
    /// above the plot or below it, never stands wholly across a gridline from its point, and passes a side edge only where no
    /// spot inside is clear.
    pub name: bool,
    /// Which of the field's `paths` the datum belongs to.
    pub owner: usize,
    /// Labels of one group share a side of their marks where they can.
    pub group: usize,
    /// The datum's own marker radius (0 when it draws none).
    pub own_radius: f64,
    /// `preferred` sits outside the plot, in room the fit reserved for it.
    pub outside: bool,
    /// The value axis' label gutter beside the datum, the spot of last resort.
    pub gutter: Option<Gutter>,
    /// How far a centered spot slides so the anchor stands inside the label's digits (`text_ink::numeral_dx`); 0 for text a number
    /// format did not paint.
    pub shift: f64,
    /// The box of the scale number printing this label's own amount: a label that meets it seeks no other seat.
    pub equal: Option<Bounds>,
    /// An area's start value, which stays in its usual seat outside the fill whatever the scale puts there.
    pub holds: bool,
    /// The value takes a seat at the usual distance from its point touching nothing (no fill, gridline, line, dot or
    /// text), or none. It carries the value's bits: of the labels sharing them, the first seated prints.
    pub clear: Option<u64>,
}

/// What the fit reserved around a label: `reserved`, its preferred spot's box with no slide, and the plot.
fn room(reserved: &Bounds, plot: (f64, f64)) -> Bounds {
    Bounds::new(reserved.x1.min(0.0), reserved.y1.min(0.0), reserved.x2.max(plot.0), reserved.y2.max(plot.1))
}

/// The box of `spot` for `r`, with no slide.
fn flat(r: &LabelReq, s: &CaptionSpot, size: f64) -> Bounds {
    text_ink(r.anchor.0 + s.dx, r.anchor.1 + s.dy, r.width, size, s.align, s.baseline)
}

/// How far a centered `spot` of `r` slides: its `shift`, held to `room` (the fit never saw the slide).
fn slide(r: &LabelReq, s: &CaptionSpot, size: f64, room: &Bounds) -> f64 {
    if s.align == "center" {
        slide_within(r.shift, &flat(r, s, size), room)
    } else {
        0.0
    }
}

/// A gutter's spot for a label whose marker is `radius`: in a right axis' gutter the ordinary offset from its marker, which
/// the gutter's edge may stand nearer than.
pub fn gutter_spot(g: &Gutter, radius: f64) -> CaptionSpot {
    if g.spot.align == "left" { CaptionSpot { dx: g.spot.dx.max(out_by(4.0, push_of(radius))), ..g.spot } } else { g.spot }
}

/// A spot in the value axis' label gutter, level with the datum.
#[derive(Clone, Copy)]
pub struct Gutter {
    pub spot: CaptionSpot,
    /// The gutter's horizontal extent; a label wider than it is never set there.
    pub x: (f64, f64),
    /// The value, level with its datum, touches no scale label: the gutter, where the value reads at its point's own
    /// height, is taken before any seat in the plot.
    pub first: bool,
    /// The value takes this seat, or stands over its dot where that stays under `ceiling`, or is left out.
    pub only: bool,
    /// The nearest gridline level over the value's point, which no seat of it passes.
    pub ceiling: f64,
}

/// What a chart's value labels are placed against.
pub struct Field {
    /// The plot's size.
    pub plot: (f64, f64),
    /// Marks and chrome the labels keep off.
    pub obstacles: Vec<Obstacle>,
    /// Per owner, the points of the series (a line) or the lone point (a scatter);
    /// a label belongs nearer its own owner than any other.
    pub paths: Vec<Vec<(f64, f64)>>,
    /// The gridlines and numbers of a scale drawn only on chart hover ([`crate::plot::xray::hover_ink`]).
    pub hover_scale: Vec<Bounds>,
}

fn gap(a: &Bounds, b: &Bounds) -> f64 {
    let dx = (b.x1 - a.x2).max(a.x1 - b.x2).max(0.0);
    let dy = (b.y1 - a.y2).max(a.y1 - b.y2).max(0.0);
    dx.max(dy)
}

/// A label belongs to the series nearest it: whether another series is nearer than its own.
pub fn nearer_foreign(own: f64, foreign: f64) -> bool {
    foreign < own - EPS
}

/// How far rounding can put the nearest point a distance test finds outside its segment's box, with room to spare.
const BEYOND_SLACK: f64 = 1e-6;

/// Whether every point of the segment `a`-`c` is farther from `b` than `best`, read off the segment's box: a nearest
/// distance can skip it without testing it.
pub fn segment_beyond(a: (f64, f64), c: (f64, f64), b: &Bounds, best: f64) -> bool {
    gap(&Bounds::spanning(a.0, a.1, c.0, c.1), b) > best + BEYOND_SLACK
}

pub fn path_distance(path: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let to_segment = |a: (f64, f64), b: (f64, f64)| {
        let (vx, vy) = (b.0 - a.0, b.1 - a.1);
        let len2 = vx * vx + vy * vy;
        let t = if len2 < EPS { 0.0 } else { (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len2).clamp(0.0, 1.0) };
        (p.0 - (a.0 + t * vx)).hypot(p.1 - (a.1 + t * vy))
    };
    match path {
        [] => f64::INFINITY,
        [only] => to_segment(*only, *only),
        _ => {
            let at = Bounds::new(p.0, p.1, p.0, p.1);
            let mut best = f64::INFINITY;
            for w in path.windows(2) {
                if !segment_beyond(w[0], w[1], &at, best) {
                    best = best.min(to_segment(w[0], w[1]));
                }
            }
            best
        }
    }
}

/// The order labels are placed in, and which of them are their series' extremes.
pub struct Priority {
    pub order: Vec<usize>,
    /// A series' first, last, highest and lowest label: the news a reader looks for. Only an extreme slides, or
    /// sets its push aside, to keep its label.
    pub extreme: Vec<bool>,
    /// Whether each label's datum is a peak or a trough of its series.
    pub turn: Vec<Option<Turn>>,
}

/// A datum above both neighbors of its series, or below both. A run of equal values turns as one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    Peak,
    Trough,
}

impl Priority {
    /// `n` labels placed in their own order, none an extreme: a scatter's.
    pub fn in_order(n: usize) -> Priority {
        Priority { order: (0..n).collect(), extreme: vec![false; n], turn: vec![None; n] }
    }
}

/// How many labels one series rests on over a plot `width` wide: two, plus one per `per_label` pixels. Its anchors print
/// whatever the count; its turns fill what they leave.
pub fn label_budget(width: f64, per_label: f64) -> usize {
    2 + (width / per_label).floor() as usize
}

/// The labels' placement order: every series' last datum, then each series' first,
/// highest and lowest (its extremes), then local peaks and troughs, then everything else in data
/// order. `series[i]` and `values[i]` describe label `i`; a series' labels are taken in data order.
pub fn priority_order(series: &[usize], values: &[f64]) -> Priority {
    let mut seen: Vec<usize> = Vec::new();
    for &s in series {
        if !seen.contains(&s) {
            seen.push(s);
        }
    }
    let own = |s: usize| (0..series.len()).filter(move |&i| series[i] == s);
    let mut order: Vec<usize> = seen.iter().filter_map(|&s| own(s).next_back()).collect();
    for &s in &seen {
        let extreme = |better: fn(f64, f64) -> bool| own(s).reduce(|a, b| if better(values[b], values[a]) { b } else { a });
        for i in [own(s).next(), extreme(|x, y| x > y), extreme(|x, y| x < y)].into_iter().flatten() {
            if !order.contains(&i) {
                order.push(i);
            }
        }
    }
    let extreme = (0..series.len()).map(|i| order.contains(&i)).collect();
    let turn: Vec<Option<Turn>> = (0..series.len()).map(|i| turn_at(series, values, i)).collect();
    let (peaks, slopes): (Vec<usize>, Vec<usize>) = (0..series.len()).filter(|i| !order.contains(i)).partition(|&i| turn[i].is_some());
    order.extend(peaks);
    order.extend(slopes);
    Priority { order, extreme, turn }
}

/// Label `i`'s datum as a turn of its series, the run of equal values around it taken as one; a run at either end is none.
fn turn_at(series: &[usize], values: &[f64], i: usize) -> Option<Turn> {
    let own: Vec<usize> = (0..series.len()).filter(|&j| series[j] == series[i]).collect();
    let at = own.iter().position(|&j| j == i).expect("its own series");
    let (mut lo, mut hi) = (at, at);
    while lo > 0 && values[own[lo - 1]] == values[i] {
        lo -= 1;
    }
    while hi + 1 < own.len() && values[own[hi + 1]] == values[i] {
        hi += 1;
    }
    if lo == 0 || hi + 1 == own.len() {
        return None;
    }
    match (values[i] - values[own[lo - 1]], values[i] - values[own[hi + 1]]) {
        (b, a) if b > 0.0 && a > 0.0 => Some(Turn::Peak),
        (b, a) if b < 0.0 && a < 0.0 => Some(Turn::Trough),
        _ => None,
    }
}

/// Where each value label goes, or `None` when a movable one has no acceptable spot
/// and is dropped. Labels that are not `movable` stay at their preferred
/// spot and are placed first, so the rest keep off them. The rest are placed in
/// `priority.order`, each joining the obstacles for the next.
///
/// A spot is acceptable when it keeps its pad from every obstacle and stays within
/// the plot, or no further out than the preferred spot already sat. Gridlines
/// never make a spot unacceptable. The preferred spot stays when it is acceptable
/// with room to spare and no other series is nearer it than the label's own;
/// otherwise the best acceptable spot wins: no nearer a foreign series, not over a
/// fill, off the gridlines, then open enough, then the earlier tier (preferred; the
/// four sides; the sides stepped out; diagonals), then the shortest move.
///
/// A preferred spot outside the plot stays whenever it collides with nothing. A label
/// with no acceptable spot in the plot takes its gutter when the gutter is clear and
/// wide enough. (A label beside the value axis whose text the tick level with it already
/// prints never reaches placement: the caller drops it and the tick reads in its stead.)
///
/// A peak's label prefers the seat above it and a trough's the seat below, and never
/// takes the other: it takes any seat on its pointy side, slid while its point
/// stays under its ink, before one beside it. A second pass moves each group's other labels to the side most of
/// them took, where any acceptable spot there will do. It stands unless it drops more
/// labels. Last, each label stepped out past its side's ordinary offset comes back toward
/// its point as far as it keeps every pad.
pub fn place_value_labels(reqs: &[LabelReq], priority: &Priority, size: f64, field: &mut Field) -> Vec<Option<CaptionSpot>> {
    place_slid(reqs, priority, size, field).into_iter().map(|placed| placed.map(slid_spot)).collect()
}

/// A spot of [`place_slid`] with its slide taken.
pub fn slid_spot((spot, slide): (CaptionSpot, f64)) -> CaptionSpot {
    CaptionSpot { dx: spot.dx + slide, ..spot }
}

/// [`place_value_labels`]' spots with no slide, each with the slide it takes; every box it tests is the drawn one.
pub fn place_slid(reqs: &[LabelReq], priority: &Priority, size: f64, field: &mut Field) -> Vec<Option<(CaptionSpot, f64)>> {
    let mut spots: Vec<Option<(CaptionSpot, f64)>> = vec![None; reqs.len()];
    let plot = field.plot;
    let ink = |r: &LabelReq, s: &(CaptionSpot, f64)| {
        let b = flat(r, &s.0, size);
        Bounds::new(b.x1 + s.1, b.y1, b.x2 + s.1, b.y2)
    };
    for (i, r) in reqs.iter().enumerate().filter(|(_, r)| !r.movable) {
        let held = (r.preferred, slide(r, &r.preferred, size, &room(&flat(r, &r.preferred, size), plot)));
        field.obstacles.push(Obstacle::mark(ink(r, &held)));
        spots[i] = Some(held);
    }
    let fixed = field.obstacles.len();
    let pass = |reqs: &[LabelReq], comfort: f64, field: &mut Field| {
        let mut placed = spots.clone();
        for &i in priority.order.iter().filter(|&&i| reqs[i].movable) {
            if reqs[i].clear.is_some_and(|value| reqs.iter().zip(&placed).any(|(r, s)| s.is_some() && r.clear == Some(value))) {
                continue;
            }
            placed[i] = place_one(&reqs[i], size, comfort, priority.extreme[i], priority.turn[i], field);
            if let Some(s) = &placed[i] {
                field.obstacles.push(Obstacle::label(ink(&reqs[i], s)));
            }
        }
        placed
    };
    let pointed = with_sides(reqs, &priority.turn, &vec![None; reqs.len()]);
    let first = pass(&pointed, COMFORT, field);
    field.obstacles.truncate(fixed);
    let sided = with_sides(reqs, &priority.turn, &first);
    let second = pass(&sided, 0.0, field);
    let drops = |placed: &[Option<(CaptionSpot, f64)>]| placed.iter().filter(|s| s.is_none()).count();
    let (mut placed, reqs) = if drops(&second) > drops(&first) { (first, &pointed) } else { (second, &sided) };
    field.obstacles.truncate(fixed);
    let mut inks: Vec<Option<Bounds>> = reqs.iter().zip(&placed).map(|(r, s)| s.as_ref().map(|s| ink(r, s))).collect();
    for &i in priority.order.iter().filter(|&&i| reqs[i].movable && !reqs[i].outside && reqs[i].clear.is_none()) {
        let Some((spot, _)) = placed[i].filter(|(spot, _)| !(reqs[i].authored && *spot == reqs[i].preferred)) else { continue };
        let held = field.obstacles.len();
        field.obstacles.extend(inks.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, b)| b.map(Obstacle::label)));
        placed[i] = Some(tightened(&reqs[i], size, spot, field));
        field.obstacles.truncate(held);
        inks[i] = placed[i].as_ref().map(|s| ink(&reqs[i], s));
    }
    field.obstacles.extend(inks.into_iter().flatten().map(Obstacle::label));
    placed
}

/// `c`, a spot of `r` stepped out past its side's ordinary offset, brought back toward the point in 1px steps to the
/// nearest that keeps every pad, in the plot; `c` itself when none nearer does. A spot outside the plot stays.
fn tightened(r: &LabelReq, size: f64, c: CaptionSpot, field: &Field) -> (CaptionSpot, f64) {
    let room = room(&flat(r, &r.preferred, size), field.plot);
    let at = drawn(r, &c, size, &room);
    let center = ((at.x1 + at.x2) / 2.0, (at.y1 + at.y2) / 2.0);
    if center.0 < 0.0 || center.0 > field.plot.0 {
        return (c, slide(r, &c, size, &room));
    }
    // The ordinary offset is the spot's seat, read from how its text hangs off the point; an axis comes back only
    // where the spot stands further out along it, so a top or bottom spot's sideways slide and a push toward the
    // room stay.
    let push = (r.own_radius - OWN_REF_RADIUS).max(0.0);
    let (across, up) = (c.align != "center", c.baseline != "middle");
    let base = if across && up { DIAGONAL } else { value_label_anchor("right").expect("a value-label position").2 } + push;
    let base = name_spaced(r, CaptionSpot { dx: base, ..c }).dx;
    let ox = match c.align {
        "left" => base,
        "right" => -base,
        _ => 0.0,
    };
    let oy = match c.baseline {
        "top" => base,
        "bottom" => -base,
        _ => 0.0,
    };
    let out = |v: f64, o: f64| if o != 0.0 && (v - o) * o > 0.0 { (v - o).abs() } else { 0.0 };
    let (rx, ry) = (out(c.dx, ox), out(c.dy, oy));
    let toward = |v: f64, o: f64, reach: f64, d: f64| if reach == 0.0 { v } else { o + o.signum() * d.min(reach) };
    let reach = rx.max(ry).floor() as usize;
    let ruled = |b: &Bounds| r.name && field.obstacles.iter().any(|o| o.faint && gap(b, &o.b) < EPS);
    let was_ruled = ruled(&at);
    let clear = |t: &CaptionSpot| {
        let b = drawn(r, t, size, &room);
        b.x1 >= room.x1 - EPS && b.y1 >= room.y1 - EPS && b.x2 <= room.x2 + EPS && b.y2 <= room.y2 + EPS
            && clear_of(&field.obstacles, r.anchor, &b)
            && (was_ruled || !ruled(&b))
            && (!touches(&field.hover_scale, &b) || touches(&field.hover_scale, &drawn(r, &c, size, &room)))
    };
    let s = (0..reach).map(|d| CaptionSpot { dx: toward(c.dx, ox, rx, d as f64), dy: toward(c.dy, oy, ry, d as f64), ..c }).find(clear).unwrap_or(c);
    (s, slide(r, &s, size, &room))
}

/// The box `r`'s label paints at `s`, its slide taken within `room`.
fn drawn(r: &LabelReq, s: &CaptionSpot, size: f64, room: &Bounds) -> Bounds {
    let (b, by) = (flat(r, s, size), slide(r, s, size, room));
    Bounds::new(b.x1 + by, b.y1, b.x2 + by, b.y2)
}

/// Whether the label box `b` of the point at `anchor` clears every hard obstacle but that point's marker, with no line
/// or rule running between the two.
pub fn clear_of(obstacles: &[Obstacle], anchor: (f64, f64), b: &Bounds) -> bool {
    let center = ((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0);
    obstacles.iter().filter(|o| o.hard()).all(|o| (own_marker(o, anchor) || o.slack(b) >= -EPS) && !o.parts(anchor, center))
}

/// Whether `o` is the marker of the datum at `anchor`: a box centered on it, which the offset clears by its radius instead.
fn own_marker(o: &Obstacle, anchor: (f64, f64)) -> bool {
    o.stroke.is_none() && o.pad != RULE_PAD && (o.b.x1 + o.b.x2 - 2.0 * anchor.0).abs() < 1.0 && (o.b.y1 + o.b.y2 - 2.0 * anchor.1).abs() < 1.0
}

/// `reqs` with each movable label of no authored spot on a turn preferring its pointy side, above a peak and
/// below a trough, and every other such label the side, above or below its datum, that
/// most of its group's `placed` labels off a turn took. A tied group keeps its preference.
fn with_sides(reqs: &[LabelReq], turn: &[Option<Turn>], placed: &[Option<(CaptionSpot, f64)>]) -> Vec<LabelReq> {
    let lean = |group: usize| -> i32 {
        let spots = reqs.iter().zip(placed).zip(turn).filter(|((r, _), t)| r.group == group && t.is_none());
        spots.filter_map(|((_, s), _)| s.as_ref()).map(|(s, _)| if s.dx != 0.0 { 0 } else { s.dy.signum() as i32 }).sum()
    };
    reqs.iter()
        .zip(turn)
        .map(|(r, t)| {
            let side = match (t, lean(r.group)) {
                (Some(Turn::Peak), _) => Some("top"),
                (Some(Turn::Trough), _) => Some("bottom"),
                (None, 0) => None,
                (None, l) if l < 0 => Some("top"),
                (None, _) => Some("bottom"),
            };
            let preferred = side.filter(|_| r.movable && !r.authored && r.preferred.dx == 0.0).map_or(r.preferred, |position| {
                let (align, baseline, dx, dy) = value_label_anchor(position).expect("a value-label position");
                CaptionSpot { edge: None, align, baseline, dx, dy }
            });
            LabelReq { preferred, ..*r }
        })
        .collect()
}

/// How far a label steps out from a marker of `radius`: the excess past [`OWN_REF_RADIUS`].
fn push_of(radius: f64) -> f64 {
    (radius - OWN_REF_RADIUS).max(0.0)
}

/// Offset `d` stepped out by `push`, away from the datum.
fn out_by(d: f64, push: f64) -> f64 {
    if d == 0.0 { 0.0 } else { d + push * d.signum() }
}

/// `spot` set off a marker of `radius` at its datum: each offset steps out by the radius past [`OWN_REF_RADIUS`]. A spot anchored
/// at a band edge stands off no marker.
pub fn pushed(spot: CaptionSpot, radius: f64) -> CaptionSpot {
    if spot.edge.is_some() {
        return spot;
    }
    let push = push_of(radius);
    CaptionSpot { dx: out_by(spot.dx, push), dy: out_by(spot.dy, push), ..spot }
}

/// `spot` of `r`, stepped further out where it stands a name beside its point.
fn name_spaced(r: &LabelReq, spot: CaptionSpot) -> CaptionSpot {
    let beside = r.name && !r.authored && spot.baseline == "middle";
    CaptionSpot { dx: if beside { out_by(spot.dx, NAME_SIDE_STEP) } else { spot.dx }, ..spot }
}

/// Whether the whole of label box `b` stands past gridline `line` from the point at `at`, so the line runs between a name
/// and its point. A point standing on the line itself has both sides.
fn across(line: &Bounds, at: (f64, f64), b: &Bounds) -> bool {
    let level = line.x2 - line.x1 > line.y2 - line.y1;
    let (from, to, point, start, end) = if level { (line.y1, line.y2, at.1, b.y1, b.y2) } else { (line.x1, line.x2, at.0, b.x1, b.x2) };
    let off = point - (from + to) / 2.0;
    let clear = to - from;
    (off > clear && end <= from) || (off < -clear && start >= to)
}

/// Whether the label box `b` would meet a scale drawn on chart hover.
pub fn touches(hover_scale: &[Bounds], b: &Bounds) -> bool {
    hover_scale.iter().any(|ink| ink.x1 < b.x2 && b.x1 < ink.x2 && ink.y1 < b.y2 && b.y1 < ink.y2)
}

/// [`seat`], but a value whose seat there would meet the hover scale reads beside its point when a side is clear, else at
/// its next seat clear of the scale.
fn place_one(r: &LabelReq, size: f64, comfort: f64, extreme: bool, turn: Option<Turn>, field: &Field) -> Option<(CaptionSpot, f64)> {
    let usual = seat(r, size, comfort, extreme, turn, field)?;
    let room = room(&flat(r, &r.preferred, size), field.plot);
    let at = drawn(r, &usual.0, size, &room);
    // Meeting the number it equals, it gives way where it stands (`xray::scale`).
    if r.authored || r.holds || !touches(&field.hover_scale, &at) || r.equal.is_some_and(|number| touches(&[number], &at)) {
        return Some(usual);
    }
    let beside = [0.0].into_iter().chain(STEP_OUT).flat_map(|out| {
        ["right", "left"].map(|side| {
            let (align, baseline, dx, dy) = value_label_anchor(side).expect("a value-label position");
            pushed(CaptionSpot { edge: None, align, baseline, dx: dx + out * dx.signum(), dy }, r.own_radius)
        })
    });
    let free = |s: &CaptionSpot| {
        let b = drawn(r, s, size, &room);
        // A side seat over a fill would be ink on ink.
        let on_fill = field.obstacles.iter().any(|o| o.soft && gap(&b, &o.b) < EPS);
        b.x1 >= room.x1 - EPS && b.x2 <= room.x2 + EPS && !on_fill && !touches(&field.hover_scale, &b) && clear_of(&field.obstacles, r.anchor, &b)
    };
    if let Some(s) = beside.into_iter().find(free) {
        return Some((s, slide(r, &s, size, &room)));
    }
    // Else whichever seat stands clear with the scale's ink counted as taken.
    let kept = field.obstacles.iter().cloned().chain(field.hover_scale.iter().map(|ink| Obstacle::mark(*ink))).collect();
    let around = Field { plot: field.plot, obstacles: kept, paths: field.paths.clone(), hover_scale: field.hover_scale.clone() };
    Some(seat(r, size, comfort, extreme, turn, &around).unwrap_or(usual))
}

fn seat(r: &LabelReq, size: f64, comfort: f64, extreme: bool, turn: Option<Turn>, field: &Field) -> Option<(CaptionSpot, f64)> {
    let push = push_of(r.own_radius);
    let spot = |align, baseline, dx: f64, dy: f64| name_spaced(r, pushed(CaptionSpot { edge: None, align, baseline, dx, dy }, r.own_radius));
    let preferred = if r.authored { r.preferred } else { name_spaced(r, pushed(r.preferred, r.own_radius)) };
    let anchors = ["top", "bottom", "right", "left"].map(|position| {
        let (align, baseline, dx, dy) = value_label_anchor(position).expect("a value-label position");
        spot(align, baseline, dx, dy)
    });
    let diagonals = DIAGONALS.map(|(align, baseline, dx, dy)| spot(align, baseline, dx, dy));
    let away = |v: f64, d: f64| if v == 0.0 { 0.0 } else { v + d * v.signum() };
    let stepped = |s: CaptionSpot| STEP_OUT.map(|d| CaptionSpot { dx: away(s.dx, d), dy: away(s.dy, d), ..s });
    let spots: Vec<(u8, CaptionSpot)> = std::iter::once((0, preferred))
        .chain(stepped(preferred).into_iter().chain(anchors).map(|s| (1, s)))
        .chain(anchors.into_iter().flat_map(stepped).map(|s| (2, s)))
        .chain(diagonals.into_iter().map(|s| (3, s)))
        // A name reads beside or above its point, or off a corner, before it reads under it.
        .map(|(tier, s)| if r.name && s.align == "center" && s.dy > 0.0 { (4, s) } else { (tier, s) })
        // A turn's label never takes its blunt side.
        // A clear label ignores the turn's side: an area's low has canvas only above it.
        .filter(|(_, s)| match turn.filter(|_| r.clear.is_none()) {
            Some(Turn::Peak) => s.dy <= 0.0,
            Some(Turn::Trough) => s.dy >= 0.0,
            None => true,
        })
        .collect();
    // A bubble's push may not carry a label past what the fit reserved; an outside spot is reserved.
    let room = room(&flat(r, if r.outside { &preferred } else { &r.preferred }, size), field.plot);
    let slid = |s: &CaptionSpot| slide(r, s, size, &room);
    let ink = |s: &CaptionSpot| drawn(r, s, size, &room);
    let start = ink(&preferred);
    let (sx, sy) = ((start.x1 + start.x2) / 2.0, (start.y1 + start.y2) / 2.0);
    let slack_of = |b: &Bounds| field.obstacles.iter().filter(|o| o.hard() && !own_marker(o, r.anchor)).map(|o| o.slack(b)).fold(size, f64::min);
    let rank = |spots: &[(u8, CaptionSpot)]| -> Option<CaptionSpot> {
        // (spot, a name past a side edge, tier, slack, nearer a foreign series, over a fill, on a gridline, move distance)
        let mut best: Option<(CaptionSpot, bool, u8, f64, bool, bool, bool, f64)> = None;
        for (k, (tier, s)) in spots.iter().enumerate() {
            let (mut s, mut b) = (*s, ink(s));
            // An extreme's marker push gives way to the room the fit reserved, but never sets the label over the marker.
            let back = ((room.x1 - b.x1).max(0.0) - (b.x2 - room.x2).max(0.0), (room.y1 - b.y1).max(0.0) - (b.y2 - room.y2).max(0.0));
            if extreme && back != (0.0, 0.0) && back.0.abs().max(back.1.abs()) <= push + EPS {
                s = CaptionSpot { dx: s.dx + back.0, dy: s.dy + back.1, ..s };
                b = ink(&s);
                if segment_box_distance(r.anchor, r.anchor, &b) < r.own_radius - EPS {
                    continue;
                }
            }
            if b.x1 < room.x1 - EPS || b.y1 < room.y1 - EPS || b.x2 > room.x2 + EPS || b.y2 > room.y2 + EPS {
                    continue;
            }
            if r.name && !r.authored && !(0.0..=field.plot.1).contains(&((b.y1 + b.y2) / 2.0)) {
                continue;
            }
            let past = r.name && !r.authored && (b.x1 < -EPS || b.x2 > field.plot.0 + EPS);
            let slack = slack_of(&b);
            let over_fill = field.obstacles.iter().any(|o| o.soft && gap(&b, &o.b) < EPS);
            // A vertical gridline barely touches the digits it passes through; a horizontal one runs along them.
            // A heavy gridline strikes through either way.
            // A name is read as a word, which any gridline through it interrupts.
            let on_grid = field.obstacles.iter().any(|o| o.faint && (r.name || o.heavy || o.b.x2 - o.b.x1 > 3.0) && gap(&b, &o.b) < EPS);
            let on_heavy = field.obstacles.iter().any(|o| o.heavy && gap(&b, &o.b) < EPS);
            if slack < -EPS {
                continue;
            }
            if r.name && !r.authored && field.obstacles.iter().any(|o| o.faint && across(&o.b, r.anchor, &b)) {
                continue;
            }
            let center = ((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0);
            if field.obstacles.iter().any(|o| o.hard() && o.parts(r.anchor, center)) {
                continue;
            }
            // Outside the plot a label reads only at its point's height.
            if (r.outside || r.gutter.is_some()) && k > 0 && (center.0 < -EPS || center.0 > field.plot.0 + EPS) {
                continue;
            }
            let own = path_distance(&field.paths[r.owner], center);
            let foreign = field.paths.iter().enumerate().filter(|(o, _)| *o != r.owner).map(|(_, p)| path_distance(p, center)).fold(f64::INFINITY, f64::min);
            let (nearer_foreign, moved) = (nearer_foreign(own, foreign), (center.0 - sx).hypot(center.1 - sy));
            if k == 0 && *tier == 0 && (r.outside || (r.authored && !on_heavy) || (slack >= comfort && !nearer_foreign && !over_fill && !on_heavy && !past && !(r.name && on_grid))) {
                return Some(s);
            }
            let better = |(_, bp, bt, bs, bf, bo, bg, bd): (CaptionSpot, bool, u8, f64, bool, bool, bool, f64)| {
                if past != bp {
                    return !past;
                }
                if nearer_foreign != bf {
                    return !nearer_foreign;
                }
                if over_fill != bo {
                    return !over_fill;
                }
                if on_grid != bg {
                    return !on_grid;
                }
                let (open, best_open) = (slack.min(OPEN_ENOUGH), bs.min(OPEN_ENOUGH));
                if (open - best_open).abs() > EPS {
                    return open > best_open;
                }
                if *tier != bt {
                    return *tier < bt;
                }
                moved < bd - EPS
            };
            if best.is_none_or(better) {
                best = Some((s, past, *tier, slack, nearer_foreign, over_fill, on_grid, moved));
            }
        }
        best.map(|(s, ..)| s)
    };
    // An extreme with no clear spot slides sideways within reach of its point before it drops.
    let sideways = |spots: &[(u8, CaptionSpot)]| -> Vec<(u8, CaptionSpot)> {
        spots
            .iter()
            .flat_map(|&(_, s)| (1..).map(move |k| k as f64 * SLIDE_STEP).take_while(move |d| *d <= r.width + SLIDE_REACH).flat_map(move |d| [-d, d].map(|d| (4, CaptionSpot { dx: s.dx + d, ..s }))))
            .filter(|(_, s)| {
                let b = ink(s);
                b.x1 - r.anchor.0 <= SLIDE_REACH + EPS && r.anchor.0 - b.x2 <= SLIDE_REACH + EPS
            })
            .collect()
    };
    // A turn takes any seat on its pointy side, slid within reach of its point if it must, before a seat beside it.
    let pointy: Vec<(u8, CaptionSpot)> = spots
        .iter()
        .copied()
        .filter(|(_, s)| match turn {
            Some(Turn::Peak) => s.dy < 0.0,
            Some(Turn::Trough) => s.dy > 0.0,
            None => false,
        })
        .collect();
    // A turn's slide keeps its point under the label's ink, so it never reads as a neighbor's.
    let over_its_point = |spots: Vec<(u8, CaptionSpot)>| -> Vec<(u8, CaptionSpot)> {
        spots.into_iter().filter(|(_, s)| {
            let b = ink(s);
            b.x1 <= r.anchor.0 + EPS && r.anchor.0 <= b.x2 + EPS
        }).collect()
    };
    let on_its_side = || if pointy.is_empty() { None } else { rank(&pointy).or_else(|| rank(&over_its_point(sideways(&pointy)))) };
    // Before it drops, a turn's or an extreme's label beside its point rises or sinks, its point still level with its ink.
    let level = || -> Vec<(u8, CaptionSpot)> {
        spots
            .iter()
            .filter(|(_, s)| s.dy == 0.0 && s.dx != 0.0)
            .flat_map(|&(_, s)| (1..=size.floor() as usize).flat_map(move |d| [-(d as f64), d as f64].map(|d| (4, CaptionSpot { dy: d, ..s }))))
            .filter(|(_, s)| {
                let b = ink(s);
                b.y1 <= r.anchor.1 + EPS && r.anchor.1 <= b.y2 + EPS
            })
            .collect()
    };
    // A value in its gutter reads level with its point or not there at all. Only what overlaps that seat takes it: a
    // neighbor's dot beside this one, or a label's padding, leaves it free.
    let in_gutter = || {
        let g = r.gutter?;
        let spot = gutter_spot(&g, r.own_radius);
        let b = ink(&spot);
        let free = field.obstacles.iter().filter(|o| o.hard() && !own_marker(o, r.anchor)).all(|o| o.gap(&b) > 0.0);
        (b.x1 >= g.x.0 - EPS && b.x2 <= g.x.1 + EPS && free).then(|| (spot, slid(&spot)))
    };
    // The only other seat of a value held to its gutter: over its dot, as far past the card as the gutter reaches.
    let above = |g: Gutter| {
        let (align, baseline, dx, dy) = value_label_anchor("top").expect("a value-label position");
        let top = spot(align, baseline, dx, dy);
        let b = flat(r, &top, size);
        let inside = if g.x.1 > r.anchor.0 + EPS { b.x2 <= g.x.1 + EPS } else { b.x1 >= g.x.0 - EPS };
        let free = field.obstacles.iter().filter(|o| o.hard() && !own_marker(o, r.anchor)).all(|o| o.gap(&b) > 0.0);
        (inside && free && b.y1 >= g.ceiling).then_some((top, 0.0))
    };
    if let Some(g) = r.gutter.filter(|g| g.first) {
        let placed = in_gutter();
        if g.only {
            return placed.or_else(|| above(g));
        }
        if placed.is_some() {
            return placed;
        }
    }
    if r.clear.is_some() {
        let free = |(_, s): &(u8, CaptionSpot)| field.obstacles.iter().filter(|o| !own_marker(o, r.anchor)).all(|o| o.gap(&ink(s)) > 0.0);
        let open: Vec<(u8, CaptionSpot)> = std::iter::once(preferred).chain(anchors).map(|s| (1, s)).filter(free).collect();
        return rank(&open).filter(|s| free(&(0, *s))).map(|s| (s, slid(&s)));
    }
    if let Some(s) = on_its_side().or_else(|| rank(&spots)).or_else(|| if extreme { rank(&sideways(&spots)) } else { None }).or_else(|| if extreme || turn.is_some() { rank(&level()) } else { None }) {
        return Some((s, slid(&s)));
    }
    in_gutter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::Attrs;

    /// End values print level with their dots: all where none touch, else the highest, the lowest and a middle one that clears.
    #[test]
    fn level_ends_keeps_the_highest_the_lowest_and_a_middle_that_clears() {
        let kept = |ys: &[f64]| super::level_ends(ys, 10.0);
        assert_eq!(kept(&[50.0, 10.0, 90.0]), [1, 0, 2], "all clear");
        assert_eq!(kept(&[10.0, 15.0, 90.0]), [0, 2], "the lowest is kept");
        assert_eq!(kept(&[10.0, 15.0, 70.0, 52.0, 90.0]), [0, 4, 3], "one middle, the nearest the middle");
        assert_eq!(kept(&[10.0, 12.0, 14.0]), [0], "the lowest touches the highest");
        assert_eq!(kept(&[10.0]), [0]);
    }


    /// Full-span lines of `role` across a 200 x 200 plot: `vertical` are `(x, width)`, `horizontal` `(y, width)`.
    fn lines(role: Role, vertical: &[(f64, f64)], horizontal: &[(f64, f64)]) -> Vec<Node> {
        let v = vertical.iter().map(|&(x, w)| Node::line(role.clone(), (x, 0.0), (x, 200.0), Attrs::new().num("stroke-width", w)));
        let h = horizontal.iter().map(|&(y, w)| Node::line(role.clone(), (0.0, y), (200.0, y), Attrs::new().num("stroke-width", w)));
        v.chain(h).collect()
    }

    #[test]
    fn the_builder_maps_each_role_to_its_obstacle_kind_and_reads_stroke_width_from_the_tree() {
        let mark = Node::rect(Role::Mark { layer: 0, series: None, datum: Some(0) }, (10.0, 10.0, 6.0, 6.0), Attrs::new());
        let wide = Node::group(Role::Grid, Attrs::new().num("stroke-width", 4.0), lines(Role::Grid, &[], &[(50.0, 4.0)]));
        let own = Node::line(Role::Rule, (0.0, 80.0), (200.0, 80.0), Attrs::new().num("stroke-width", 2.0));
        let torn = Node::path(Role::Grid, scene::PathData::new().move_to(0.0, 0.0).line_to(9.0, 9.0), Attrs::new());
        let plot = vec![mark, wide, own, torn];
        let tick = Node::text(Role::Axis, (0.0, 0.0), Attrs::new(), "20%", scene::Bounds { x1: -30.0, y1: 95.0, x2: -6.0, y2: 106.0 });
        let blank = Node::empty_text(Role::Axis, (0.0, 0.0), Attrs::new());
        let rail = Node::group(Role::Chrome, Attrs::new(), vec![Node::text(Role::Label, (0.0, 0.0), Attrs::new(), "Series", scene::Bounds { x1: 0.0, y1: 20.0, x2: 40.0, y2: 31.0 })]).translate(210.0, 5.0);
        let axis = [tick, blank];
        let found = obstacles(&plot, &[(&axis, (0.0, 0.0)), (std::slice::from_ref(&rail), (-10.0, 0.0))], "#ffffff").unwrap();
        assert_eq!(found.len(), 5, "mark, grid, rule, tick label, rail label; the torn path and the blank text are no obstacle");
        let kinds: Vec<(f64, bool, bool)> = found.iter().map(|o| (o.pad, o.soft, o.faint)).collect();
        assert_eq!(kinds, vec![(LABEL_PAD, false, false), (RULE_PAD, false, true), (RULE_PAD, false, false), (LABEL_PAD, false, false), (LABEL_PAD, false, false)]);
        assert_eq!((found[1].b.y1, found[1].b.y2), (48.0, 52.0), "a group's stroke width reaches its line");
        assert_eq!((found[2].b.y1, found[2].b.y2), (79.0, 81.0), "a line's own stroke width");
        assert_eq!((found[3].b.x1, found[3].b.y1), (-30.0, 95.0));
        assert_eq!((found[4].b.x1, found[4].b.y1, found[4].b.x2), (200.0, 25.0, 240.0), "a frame's text lands in the plot's frame");
    }

    #[test]
    fn an_annotation_rule_and_its_text_are_obstacles_and_its_hit_target_is_not() {
        let rule = Node::line(Role::Annotation, (0.0, 120.0), (200.0, 120.0), Attrs::new().num("stroke-width", 2.0).num("opacity", 0.9));
        let hit = Node::line(Role::Annotation, (0.0, 120.0), (200.0, 120.0), Attrs::new().num("stroke-width", 12.0).num("opacity", 0.0));
        let caption = Node::text(Role::Annotation, (0.0, 0.0), Attrs::new(), "Target", scene::Bounds { x1: 150.0, y1: 106.0, x2: 190.0, y2: 117.0 });
        let found = obstacles(&[rule, hit, caption], &[], "#ffffff").unwrap();
        let kinds: Vec<(f64, f64, f64)> = found.iter().map(|o| (o.pad, o.b.y1, o.b.y2)).collect();
        assert_eq!(kinds, vec![(RULE_PAD, 119.0, 121.0), (LABEL_PAD, 106.0, 117.0)]);
    }

    #[test]
    fn an_x_ray_drop_hidden_at_rest_is_no_obstacle() {
        let line = Node::line(Role::Xray, (80.0, 0.0), (80.0, 200.0), Attrs::new());
        let drop = Node::group(Role::Xray, Attrs::new().set("class", crate::plot::xray::DROP).set("visibility", "hidden"), vec![line]);
        assert!(obstacles(&[drop], &[], "#ffffff").unwrap().is_empty());
    }

    #[test]
    fn x_ray_gridlines_shown_on_card_hover_are_obstacles() {
        let scale = Node::group(Role::Xray, Attrs::new(), vec![Node::line(Role::Xray, (0.0, 80.0), (200.0, 80.0), Attrs::new())]);
        let (lines, _) = crate::plot::xray::gridlines_apart(scale, true);
        assert_eq!(obstacles(&[lines], &[], "#ffffff").unwrap().len(), 1);
    }

    #[test]
    fn a_tick_label_is_the_measured_axis_text_and_its_height() {
        let tick = Node::text(Role::Axis, (0.0, 0.0), Attrs::new(), "20%", scene::Bounds { x1: -30.0, y1: 95.0, x2: -6.0, y2: 106.0 });
        let other = Node::text(Role::Label, (0.0, 0.0), Attrs::new(), "x", scene::Bounds { x1: 0.0, y1: 0.0, x2: 1.0, y2: 1.0 });
        let frame = Node::group(Role::Axis, Attrs::new(), vec![tick, other]).translate(0.0, 10.0);
        let ticks = tick_labels(&[(std::slice::from_ref(&frame), (0.0, 0.0))]);
        assert_eq!(ticks, vec![(105.0, 116.0, "20%".to_string())]);
        assert_eq!(repeats_axis(110.0, "20%", &ticks), Some(0));
        assert_eq!(repeats_axis(117.0, "20%", &ticks), None, "below the tick's text");
        assert_eq!(repeats_axis(110.0, "30%", &ticks), None);
        let anchored = [(100.0, 120.0, "$175K".to_string())];
        assert_eq!(repeats_axis(110.0, "$175k", &anchored), Some(0), "a magnitude word in either case is the same value");
        assert_eq!(repeats_axis_in(&Bounds::new(40.0, 119.0, 70.0, 130.0), "$175k", &anchored), Some(0), "a seat that overlaps the tick reads onto it");
        assert_eq!(repeats_axis_in(&Bounds::new(40.0, 121.0, 70.0, 132.0), "$175k", &anchored), None);
    }

    fn top() -> CaptionSpot {
        CaptionSpot::top()
    }

    fn req(anchor: (f64, f64), owner: usize) -> LabelReq {
        LabelReq { anchor, width: 20.0, preferred: top(), movable: true, authored: false, name: false, owner, group: owner, own_radius: 0.0, outside: false, gutter: None, shift: 0.0, equal: None, holds: false, clear: None }
    }

    fn field(obstacles: Vec<Obstacle>, paths: Vec<Vec<(f64, f64)>>) -> Field {
        Field { plot: (200.0, 200.0), obstacles, paths, hover_scale: Vec::new() }
    }

    fn intersection(a: &Bounds, b: &Bounds) -> f64 {
        (a.x2.min(b.x2) - a.x1.max(b.x1)).max(0.0) * (a.y2.min(b.y2) - a.y1.max(b.y1)).max(0.0)
    }

    fn ink(s: &CaptionSpot, r: &LabelReq) -> Bounds {
        text_ink(r.anchor.0 + s.dx, r.anchor.1 + s.dy, r.width, 11.0, s.align, s.baseline)
    }

    fn place(r: LabelReq, f: &mut Field) -> Option<CaptionSpot> {
        place_value_labels(&[r], &Priority { order: vec![0], extreme: vec![true], turn: vec![None] }, 11.0, f)[0]
    }

    #[test]
    fn a_label_over_a_neighbor_marker_steps_to_a_clear_spot_with_a_gap() {
        let neighbor = Bounds::new(96.0, 86.0, 104.0, 94.0);
        let r = req((100.0, 100.0), 0);
        let mut f = field(vec![Obstacle::mark(neighbor)], vec![vec![(100.0, 100.0)]]);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        assert!(gap(&ink(&spot, &r), &neighbor) >= LABEL_PAD - EPS);
    }

    #[test]
    fn a_spot_that_clears_but_touches_the_pad_is_not_acceptable() {
        // Top's box sits 1px above the wall: clear of overlap, inside the pad.
        let r = req((100.0, 100.0), 0);
        let top_box = ink(&top(), &r);
        let wall = Bounds::new(0.0, top_box.y1 - 1.0 - 5.0, 200.0, top_box.y1 - 1.0);
        let mut f = field(vec![Obstacle::mark(wall)], vec![vec![(100.0, 100.0)]]);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        assert_ne!((spot.dx, spot.dy), (top().dx, top().dy));
    }

    #[test]
    fn a_bubble_pushes_its_label_off_its_own_radius() {
        let mut r = req((100.0, 100.0), 0);
        r.own_radius = 12.0;
        let mut f = field(vec![], vec![vec![(100.0, 100.0)]]);
        let spot = place(r, &mut f).expect("a spot");
        let bubble = Bounds::new(88.0, 88.0, 112.0, 112.0);
        assert!(intersection(&ink(&spot, &req((100.0, 100.0), 0)), &bubble) < EPS);
    }

    #[test]
    fn a_label_with_no_acceptable_spot_is_dropped() {
        let wall = Bounds::new(0.0, 0.0, 200.0, 85.0);
        let floor = Bounds::new(0.0, 115.0, 200.0, 200.0);
        let left = Bounds::new(0.0, 85.0, 90.0, 115.0);
        let right = Bounds::new(110.0, 85.0, 200.0, 115.0);
        let mut f = field([wall, floor, left, right].map(Obstacle::mark).to_vec(), vec![vec![(100.0, 100.0)]]);
        assert!(place(req((100.0, 100.0), 0), &mut f).is_none());
    }

    #[test]
    fn an_authored_label_never_moves_or_drops() {
        let wall = Bounds::new(0.0, 0.0, 200.0, 200.0);
        let mut r = req((100.0, 100.0), 0);
        r.movable = false;
        let mut f = field(vec![Obstacle::mark(wall)], vec![vec![(100.0, 100.0)]]);
        let spot = place(r, &mut f).expect("kept");
        assert_eq!((spot.dx, spot.dy), (top().dx, top().dy));
    }

    #[test]
    fn a_slide_never_leaves_the_room_the_fit_reserved() {
        // The label's unslid box spans 185..205 on a 200-wide plot: the fit reserved up to 205.
        let at = |shift| {
            let reqs = [LabelReq { shift, ..req((195.0, 100.0), 0) }];
            let mut f = field(vec![], vec![vec![(195.0, 100.0)]]);
            place_value_labels(&reqs, &Priority::in_order(1), 11.0, &mut f)[0].expect("a spot").dx
        };
        assert_eq!(at(6.0), 0.0, "sliding out past the reserved edge is clamped");
        assert_eq!(at(-6.0), -6.0, "sliding in uses the room the fit left");
        assert_eq!(at(0.0), 0.0);
    }

    #[test]
    fn labels_of_different_series_keep_a_gap_from_each_other() {
        let reqs = [req((100.0, 100.0), 0), req((104.0, 102.0), 1)];
        let mut f = field(vec![], vec![vec![(100.0, 100.0)], vec![(104.0, 102.0)]]);
        let spots = place_value_labels(&reqs, &Priority::in_order(2), 11.0, &mut f);
        let a = ink(&spots[0].expect("first"), &reqs[0]);
        let b = ink(&spots[1].expect("second"), &reqs[1]);
        assert!(gap(&a, &b) >= LABEL_PAD - EPS, "{a:?} {b:?}");
    }

    #[test]
    fn a_label_avoids_the_spot_nearer_another_series() {
        // Own line is flat at y=100; the other crosses just above the top spot.
        let own = vec![(0.0, 100.0), (200.0, 100.0)];
        let other = vec![(0.0, 90.0), (200.0, 90.0)];
        let mut f = field(vec![], vec![own, other]);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        assert!(spot.dy >= 0.0, "kept off the foreign series above: {}", spot.dy);
    }

    #[test]
    fn a_label_on_a_gentle_slope_rises_clear_of_the_line_and_stays_centered() {
        let line = DataMark::Line { points: vec![(0.0, 120.0), (200.0, 80.0)], width: 3.0 };
        let mut f = field(Obstacle::of_mark(&line), vec![vec![(0.0, 120.0), (200.0, 80.0)]]);
        let s = place(req((100.0, 100.0), 0), &mut f).expect("placed");
        assert_eq!(s.align, "center");
        assert_eq!(s.dx, 0.0);
        assert!(s.dy < -4.0, "rises off the line: {}", s.dy);
    }

    #[test]
    fn one_of_two_points_at_a_steep_crossing_keeps_a_label() {
        let (a, b) = ([(60.0, 20.0), (100.0, 96.0), (140.0, 170.0)], [(60.0, 180.0), (100.0, 104.0), (140.0, 30.0)]);
        let strokes = [a, b].into_iter().flat_map(|points| points.windows(2).map(|w| DataMark::Line { points: vec![w[0], w[1]], width: 3.0 }).collect::<Vec<_>>());
        let mut obstacles: Vec<Obstacle> = strokes.flat_map(|stroke| Obstacle::of_mark(&stroke)).collect();
        obstacles.extend([(100.0, 96.0), (100.0, 104.0)].map(|(x, y)| Obstacle::mark(Bounds::new(x - 3.0, y - 3.0, x + 3.0, y + 3.0))));
        let mut f = Field { plot: (200.0, 200.0), obstacles, paths: vec![a.to_vec(), b.to_vec()], hover_scale: Vec::new() };
        let reqs = [req((100.0, 96.0), 0), req((100.0, 104.0), 1)];
        let spots = place_value_labels(&reqs, &Priority::in_order(2), 11.0, &mut f);
        assert!(spots.iter().any(Option::is_some), "a crossing keeps a label");
    }

    #[test]
    fn neighbor_labels_keep_a_word_gap() {
        let r = |x: f64| req((x, 100.0), 0);
        let mut f = field(Vec::new(), vec![vec![(100.0, 100.0)], vec![(140.0, 100.0)]]);
        let first = place(r(100.0), &mut f).expect("placed");
        f.obstacles.push(Obstacle::label(ink(&first, &r(100.0))));
        let mut second = r(100.0 + 20.0 + 3.0 + 1.0);
        second.owner = 1;
        let b = place(second, &mut f).map(|s| ink(&s, &r(124.0)));
        assert!(b.is_none_or(|b| gap(&b, &ink(&first, &r(100.0))) >= LABEL_GAP), "tight neighbors separate or thin");
    }

    #[test]
    fn a_gridline_never_costs_a_label() {
        let v: Vec<(f64, f64)> = (0..20).map(|i| (i as f64 * 10.0 + 5.0, 1.0)).collect();
        let h: Vec<(f64, f64)> = (0..20).map(|i| (i as f64 * 10.0 + 5.0, 1.0)).collect();
        let mut f = field(obstacles(&lines(Role::Grid, &v, &h), &[], "#ffffff").unwrap(), vec![vec![(100.0, 100.0)]]);
        assert!(place(req((100.0, 100.0), 0), &mut f).is_some());
    }

    #[test]
    fn a_spot_clear_of_gridlines_ranks_above_one_on_them() {
        // A wall makes every spot leave the preferred one; of the rest, only the one off the gridline stays clean.
        let r = req((100.0, 100.0), 0);
        let top_box = ink(&top(), &r);
        let wall = Bounds::new(0.0, top_box.y1 - 4.0, 200.0, top_box.y1 - 1.0);
        let bottom = CaptionSpot { edge: None, align: "center", baseline: "top", dx: 0.0, dy: 4.0 };
        let grid = (ink(&bottom, &r).y1 + ink(&bottom, &r).y2) / 2.0;
        let mut found = vec![Obstacle::mark(wall)];
        found.extend(obstacles(&lines(Role::Grid, &[], &[(grid, 1.0)]), &[], "#ffffff").unwrap());
        let mut f = field(found, vec![vec![(100.0, 100.0)]]);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        assert!(gap(&ink(&spot, &r), &Bounds::new(0.0, grid, 200.0, grid)) > 0.0);
    }

    /// A vertical gridline at `x` painted `stroke` at `opacity`.
    fn gridline(x: f64, stroke: &str, opacity: f64) -> Node {
        Node::line(Role::Grid, (x, 0.0), (x, 200.0), Attrs::new().set("stroke", stroke).num("opacity", opacity))
    }

    #[test]
    fn a_gridline_is_heavy_by_the_ink_it_paints_on_the_canvas() {
        let heavy = |stroke: &str, opacity: f64| obstacles(&[gridline(100.0, stroke, opacity)], &[], "#ffffff").expect("any authored color reads")[0].heavy;
        assert!(heavy("#313233", 1.0));
        assert!(heavy("#333", 1.0));
        assert!(heavy("black", 1.0));
        assert!(!heavy("#D0D3D9", 1.0));
        assert!(!heavy("#313233", 0.2));
        assert!(!heavy("#31323333", 1.0));
        assert!(heavy("oklch(30% 0 0)", 1.0));
        assert!(heavy("lab(20% 0 0)", 1.0));
        assert!(!heavy("var(--grid)", 1.0), "a color the canvas reader cannot parse paints nothing");
    }

    #[test]
    fn a_gridline_at_text_contrast_moves_a_label_off_it_in_either_direction() {
        let r = req((100.0, 100.0), 0);
        let placed = |stroke: &str| place(req((100.0, 100.0), 0), &mut field(obstacles(&[gridline(100.0, stroke, 1.0)], &[], "#ffffff").unwrap(), vec![vec![(100.0, 100.0)]])).expect("a spot");
        assert_eq!(placed("#D0D3D9").dx, top().dx, "a faint vertical gridline is painted over");
        assert_eq!(placed("#D0D3D9").dy, top().dy);
        let b = ink(&placed("#313233"), &r);
        assert!(b.x1 > 100.0 || b.x2 < 100.0, "clear of the heavy gridline: {b:?}");
    }

    #[test]
    fn a_heavy_rule_through_the_datum_is_never_straddled() {
        let r = req((100.0, 100.0), 0);
        let mut f = field(obstacles(&lines(Role::Rule, &[(100.0, 2.0)], &[]), &[], "#ffffff").unwrap(), vec![vec![(100.0, 100.0)]]);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        let b = ink(&spot, &r);
        assert!(b.x1 >= 101.0 || b.x2 <= 99.0, "{b:?}");
    }

    #[test]
    fn a_series_keeps_its_labels_on_one_side() {
        // The middle label is pinched above but still acceptable there.
        let reqs = [req((50.0, 100.0), 0), req((100.0, 100.0), 0), req((150.0, 100.0), 0)];
        let top_box = ink(&top(), &reqs[1]);
        let wall = Bounds::new(90.0, top_box.y1 - 6.0, 110.0, top_box.y1 - 4.0);
        let path = reqs.iter().map(|r| r.anchor).collect();
        let mut f = field(vec![Obstacle::mark(wall)], vec![path]);
        let spots = place_value_labels(&reqs, &Priority::in_order(3), 11.0, &mut f);
        assert!(spots.iter().all(|s| s.expect("a spot").dy < 0.0));
    }

    #[test]
    fn priority_takes_local_peaks_and_troughs_before_the_slopes() {
        let series = [0; 7];
        let values = [1.0, 2.0, 3.0, 9.0, 4.0, 5.0, 2.0];
        // Last 6, first 0, max 3, min 0; then the local peak 5 and trough 4; the slopes last.
        assert_eq!(priority_order(&series, &values).order, vec![6, 0, 3, 4, 5, 1, 2]);
    }

    #[test]
    fn priority_takes_each_series_extremes_before_the_rest() {
        let series = [0, 0, 0, 0, 0, 1, 1, 1];
        let values = [5.0, 9.0, 1.0, 4.0, 6.0, 2.0, 3.0, 1.0];
        // Every series' last point goes first, then each series' first, max and min.
        assert_eq!(priority_order(&series, &values).order, vec![4, 7, 0, 1, 2, 5, 6, 3]);
    }

    #[test]
    fn each_series_first_last_highest_and_lowest_are_its_extremes() {
        let series = [0, 0, 0, 0, 0, 1, 1, 1];
        let values = [5.0, 9.0, 1.0, 4.0, 6.0, 2.0, 3.0, 1.0];
        assert_eq!(priority_order(&series, &values).extreme, vec![true, true, true, false, true, true, true, true]);
        let zigzag = [1.0, 9.0, 1.0, 9.0, 1.0, 9.0];
        assert_eq!(priority_order(&[0; 6], &zigzag).extreme, vec![true, true, false, false, false, true], "a repeated extreme counts once");
    }

    #[test]
    fn coincident_points_keep_one_label_on_the_top_painted_series() {
        let points = [(10.0, 50.0), (10.0, 52.0), (10.0, 54.0), (10.0, 80.0)];
        assert_eq!(top_of_each_cluster(&points, &[0, 2, 1, 3]), vec![false, true, false, true]);
    }

    /// The right axis' gutter beside a datum at `(195, 100)`, `room` wide from the plot side.
    fn gutter(room: f64) -> Gutter {
        Gutter { spot: CaptionSpot { edge: None, align: "left", baseline: "middle", dx: 10.0, dy: 0.0 }, x: (205.0, 205.0 + room), first: false, only: false, ceiling: f64::NEG_INFINITY }
    }

    fn name_spot(grid: &[(f64, f64, f64, f64)]) -> CaptionSpot {
        let right = CaptionSpot::of("right", (None, None), None).unwrap();
        let r = LabelReq { preferred: right, name: true, ..req((100.0, 100.0), 0) };
        let lines = grid.iter().map(|&(x1, y1, x2, y2)| Obstacle::grid(Bounds::new(x1, y1, x2, y2), false)).collect();
        place_value_labels(&[r], &Priority::in_order(1), 11.0, &mut field(lines, vec![vec![(100.0, 100.0)]]))[0].expect("a spot")
    }

    #[test]
    fn a_name_takes_a_spot_clear_of_gridlines_and_crosses_one_only_when_none_is_clear() {
        let right = CaptionSpot::of("right", (None, None), None).unwrap();
        let right = CaptionSpot { dx: right.dx + NAME_SIDE_STEP, ..right };
        for line in [(0.0, 100.0, 400.0, 100.0), (115.0, 0.0, 115.0, 400.0)] {
            let spot = name_spot(&[line]);
            assert!(spot.dy < 0.0, "a free spot above the point is taken over one the gridline crosses");
        }
        let ruled: Vec<_> = (0..80).map(|i| (0.0, 5.0 * f64::from(i), 400.0, 5.0 * f64::from(i))).collect();
        assert!(name_spot(&ruled) == right, "with every spot crossed, the preferred one stays");
        assert!(name_spot(&[(0.0, 300.0, 400.0, 300.0)]) == right, "a name clear of gridlines does not move");
    }

    #[test]
    fn a_name_beside_its_point_stands_further_off_than_a_value_does() {
        let right = CaptionSpot::of("right", (None, None), None).unwrap();
        let seat = |name: bool, walls: Vec<Obstacle>| {
            let r = LabelReq { preferred: right, name, own_radius: 3.87, ..req((100.0, 100.0), 0) };
            place_value_labels(&[r], &Priority::in_order(1), 11.0, &mut field(walls, vec![vec![(100.0, 100.0)]]))[0].expect("a spot")
        };
        let walled = || vec![Obstacle::mark(Bounds::new(106.0, 70.0, 140.0, 130.0))];
        assert!((seat(true, Vec::new()).dx - 6.37).abs() < EPS, "2.5 px past the marker's edge");
        assert!((seat(true, walled()).dx + 6.37).abs() < EPS, "and the same on its left");
        assert!((seat(false, Vec::new()).dx - 4.87).abs() < EPS, "a value keeps its own seat");
    }

    /// A name preferring the seat above its point, as a chart whose other names stand above leans it.
    fn leaning_up(grid: &[(f64, f64, f64, f64)]) -> CaptionSpot {
        let r = LabelReq { preferred: top(), name: true, own_radius: 3.87, width: 40.0, ..req((100.0, 100.0), 0) };
        let lines = grid.iter().map(|&(x1, y1, x2, y2)| Obstacle::grid(Bounds::new(x1, y1, x2, y2), false)).collect();
        place_value_labels(&[r], &Priority::in_order(1), 11.0, &mut field(lines, vec![vec![(100.0, 100.0)]]))[0].expect("a spot")
    }

    #[test]
    fn a_name_never_stands_across_a_gridline_from_its_point() {
        // A gridline 10 px above the point, where a name above would have to clear it: the seat beside is free.
        let spot = leaning_up(&[(0.0, 90.0, 200.0, 90.0)]);
        assert!(spot.dx > 0.0 && spot.dy == 0.0, "beside the point, on its side of the line: {} {}", spot.dx, spot.dy);
        // A line just above the point and one through it: what is clear is below the line, off to a side.
        let spot = leaning_up(&[(0.0, 96.4, 200.0, 96.4), (100.0, 0.0, 100.0, 200.0)]);
        assert!(spot.dy > 0.0 && spot.dx != 0.0, "below the line and off the upright one: {} {}", spot.dx, spot.dy);
        // A point on the gridline itself may be named from either side.
        assert!(leaning_up(&[(0.0, 100.0, 200.0, 100.0)]).dy < 0.0);
    }

    #[test]
    fn a_name_passes_a_side_edge_only_with_nothing_clear_inside_and_never_the_top_or_bottom() {
        let right = CaptionSpot::of("right", (None, None), None).unwrap();
        let place = |anchor: (f64, f64), walls: Vec<Bounds>| {
            let r = LabelReq { preferred: right, name: true, ..req(anchor, 0) };
            let walls = walls.into_iter().map(Obstacle::mark).collect();
            place_value_labels(&[r], &Priority::in_order(1), 11.0, &mut field(walls, vec![vec![anchor]]))[0]
        };
        // The plot is 200 wide: the preferred right seat of a point on its edge is past it.
        assert_eq!(place((200.0, 100.0), Vec::new()).map(|s| s.align), Some("right"), "a clear seat inside wins");
        assert_eq!(place((200.0, 100.0), vec![Bounds::new(0.0, 0.0, 196.0, 200.0)]).map(|s| s.align), Some("left"), "nothing inside is clear");
        // Beside the point is taken both ways: what is left is above it, past the plot's top, or below.
        let sides = |y: f64| vec![Bounds::new(60.0, y - 3.0, 96.0, y + 3.0), Bounds::new(104.0, y - 3.0, 140.0, y + 3.0)];
        assert!(place((100.0, 2.0), sides(2.0)).is_some_and(|s| s.dy > 0.0), "never above the plot");
        assert!(place((100.0, 198.0), sides(198.0)).is_some_and(|s| s.dy < 0.0), "never below it");
    }

    fn at_edge(g: Gutter) -> LabelReq {
        LabelReq { gutter: Some(g), ..req((195.0, 100.0), 0) }
    }

    /// Covers every spot the plot offers a label at `(195, 100)`, and nothing past `x = 201`.
    fn walls_off_the_plot() -> Obstacle {
        Obstacle::mark(Bounds::new(140.0, 50.0, 201.0, 150.0))
    }

    #[test]
    fn a_gutter_label_never_reads_onto_a_near_tick() {
        let in_gutter_with_tick_at = |tick_y: f64| {
            let tick = Obstacle::mark(Bounds::new(205.0, tick_y - 5.5, 245.0, tick_y + 5.5));
            let placed = place(at_edge(gutter(60.0)), &mut field(vec![walls_off_the_plot(), tick], vec![vec![(195.0, 100.0)]]));
            let g = gutter(60.0).spot;
            placed.is_some_and(|s| (s.dx, s.dy, s.align) == (g.dx, g.dy, g.align))
        };
        assert!(in_gutter_with_tick_at(70.0));
        // Centers 8 apart: the digits, 8 tall, would touch.
        assert!(!in_gutter_with_tick_at(92.0));
        assert!(!in_gutter_with_tick_at(94.0));
    }

    #[test]
    fn the_axis_gutter_is_taken_only_after_every_spot_in_the_plot_collides() {
        let g = gutter(40.0);
        let path = || vec![vec![(195.0, 100.0)]];
        let clear = place(at_edge(g), &mut field(Vec::new(), path())).expect("placed");
        assert_eq!((clear.dx, clear.align), (0.0, "center"), "a clear label stays centered on its point");
        let top_box = ink(&top(), &at_edge(g));
        let blocked_top = place(at_edge(g), &mut field(vec![Obstacle::mark(top_box)], path())).expect("placed");
        assert_ne!(blocked_top.dx, g.spot.dx, "a spot in the plot beats the gutter");
        let walled = place(at_edge(g), &mut field(vec![walls_off_the_plot()], path())).expect("placed");
        assert_eq!(walled.dx, g.spot.dx, "with the plot walled off the label reads in the gutter");
    }

    #[test]
    fn a_value_clear_of_every_scale_label_reads_in_the_gutter_before_any_seat_in_the_plot() {
        let g = Gutter { first: true, ..gutter(40.0) };
        let placed = place(at_edge(g), &mut field(Vec::new(), vec![vec![(195.0, 100.0)]])).expect("placed");
        assert_eq!((placed.dx, placed.dy, placed.align), (g.spot.dx, 0.0, "left"), "the value reads level with its point, in the scale column");
    }

    #[test]
    fn a_gutter_label_keeps_the_usual_offset_from_its_marker_when_the_gutter_stands_nearer() {
        // The gutter's plot side is 2 from the datum, nearer than the 4 a right label stands at; the wall ends at the datum.
        let near = Gutter { spot: CaptionSpot { edge: None, align: "left", baseline: "middle", dx: 2.0, dy: 0.0 }, x: (197.0, 257.0), first: false, only: false, ceiling: f64::NEG_INFINITY };
        let wall = Obstacle::mark(Bounds::new(140.0, 50.0, 195.0, 150.0));
        let placed = place(at_edge(near), &mut field(vec![wall], vec![vec![(195.0, 100.0)]])).expect("placed in the gutter");
        assert_eq!((placed.align, placed.dx), ("left", 4.0));
    }

    #[test]
    fn a_gutter_without_room_for_the_label_is_never_taken() {
        let narrow = gutter(12.0);
        let path = || vec![vec![(195.0, 100.0)]];
        let top_box = ink(&top(), &at_edge(narrow));
        let moved = place(at_edge(narrow), &mut field(vec![Obstacle::mark(top_box)], path())).expect("placed");
        assert_ne!(moved.dx, narrow.spot.dx, "the label stays in the plot");
        assert!(place(at_edge(narrow), &mut field(vec![walls_off_the_plot()], path())).is_none(), "nowhere in the plot, no room beside it");
    }

    #[test]
    fn a_gutter_label_needs_the_usual_pad_from_a_tick_beside_it() {
        let taken_with_tick_at = |tick_y: f64| {
            let tick = Obstacle::mark(Bounds::new(205.0, tick_y - 5.5, 225.0, tick_y + 5.5));
            place(at_edge(gutter(40.0)), &mut field(vec![walls_off_the_plot(), tick], vec![vec![(195.0, 100.0)]])).is_some_and(|s| s.dx == 10.0)
        };
        assert!(taken_with_tick_at(70.0));
        assert!(!taken_with_tick_at(90.0), "a tick a hair away is a collision");
        assert!(!taken_with_tick_at(94.0));
    }

    #[test]
    fn a_blocked_outside_label_comes_back_into_the_plot_at_no_other_height() {
        let outside = CaptionSpot { edge: None, align: "right", baseline: "middle", dx: -6.0, dy: 0.0 };
        let mut r = req((0.0, 100.0), 0);
        r.preferred = outside;
        r.outside = true;
        let blocker = Obstacle::mark(Bounds::new(-30.0, 94.0, -6.0, 106.0));
        let spot = place(r, &mut field(vec![blocker], vec![vec![(0.0, 100.0)]])).expect("placed");
        let b = text_ink(spot.dx, 100.0 + spot.dy, 20.0, 11.0, spot.align, spot.baseline);
        assert!(b.x1 + b.x2 >= 0.0, "a moved label left the plot: {b:?}");
    }

    #[test]
    fn a_close_pair_parts_to_opposite_sides() {
        let points = [(100.0, 100.0), (103.0, 97.0), (150.0, 50.0), (10.0, 180.0), (11.0, 190.0)];
        let sides = pair_sides(&points);
        assert_eq!(&sides[..3], &[Some("left"), Some("right"), None]);
        assert_eq!(&sides[3..], &[Some("right"), Some("left")]);
    }

    #[test]
    fn a_pair_on_a_gridline_or_the_plot_edge_stays_on_a_diagonal_inside() {
        let spot = |side, x, rows: &[f64]| {
            let s = pair_spot(side, (x, 100.0), 20.0, 11.0, 200.0, rows);
            (s.align, s.baseline, s.dx, s.dy)
        };
        assert_eq!(spot("right", 100.0, &[]).0, "left");
        assert_eq!(spot("right", 100.0, &[]).3, 0.0);
        assert_eq!(spot("right", 100.0, &[102.0]), ("left", "bottom", 4.0, -4.0));
        assert_eq!(spot("left", 100.0, &[102.0]), ("right", "top", -4.0, 4.0));
        assert_eq!(spot("left", 2.0, &[]), ("left", "top", 4.0, 4.0));
        assert_eq!(spot("right", 195.0, &[]), ("right", "bottom", -4.0, -4.0));
    }

    #[test]
    fn a_bubble_on_the_plot_edge_never_pushes_its_label_past_the_reserved_top() {
        let mut r = req((100.0, 8.0), 0);
        r.own_radius = 15.0;
        let top = text_ink(100.0, 8.0 + top().dy, 20.0, 11.0, top().align, top().baseline).y1;
        let spot = place(r, &mut field(Vec::new(), vec![vec![(100.0, 8.0)]])).expect("placed");
        let b = text_ink(100.0 + spot.dx, 8.0 + spot.dy, 20.0, 11.0, spot.align, spot.baseline);
        assert!(b.y1 >= top.min(0.0) - EPS, "{} past {top}", b.y1);
        assert!(segment_box_distance((100.0, 8.0), (100.0, 8.0), &b) >= 15.0 - EPS, "clear of its own bubble: {b:?}");
    }

    #[test]
    fn the_first_pass_stands_when_the_shared_side_costs_a_label() {
        let points = [(28.0, 28.0), (76.0, 74.0), (82.0, 88.0), (54.0, 34.0), (78.0, 46.0), (34.0, 22.0)];
        let reqs: Vec<LabelReq> = points.iter().map(|p| req(*p, 0)).collect();
        let mut f = field(vec![Obstacle::mark(Bounds::new(116.0, 92.0, 140.0, 104.0))], vec![points.to_vec()]);
        assert!(place_value_labels(&reqs, &Priority::in_order(points.len()), 11.0, &mut f).iter().all(Option::is_some));
    }

    /// A lone dip to the plot's floor: its point at `(100, 196)`, its steep arms rising to the neighbors either side.
    fn dip_to_the_floor() -> (LabelReq, Field) {
        let path = vec![(60.0, 10.0), (100.0, 196.0), (140.0, 10.0)];
        let strokes = path.windows(2).flat_map(|w| Obstacle::of_mark(&DataMark::Line { points: vec![w[0], w[1]], width: 2.0 }));
        (LabelReq { width: 32.0, ..req((100.0, 196.0), 0) }, field(strokes.collect(), vec![path]))
    }

    #[test]
    fn a_label_with_no_clear_spot_slides_sideways_before_it_drops() {
        let (r, mut f) = dip_to_the_floor();
        let b = ink(&place(dip_to_the_floor().0, &mut f).expect("slid clear of its own line instead of dropping"), &r);
        assert!(b.y2 <= 200.0 + EPS && b.y1 >= 150.0, "stays level with its point: {b:?}");
        assert!(b.x1 - 100.0 <= SLIDE_REACH + EPS && 100.0 - b.x2 <= SLIDE_REACH + EPS, "still traceable to its point: {b:?}");
    }

    #[test]
    fn only_an_extreme_slides() {
        let (r, mut f) = dip_to_the_floor();
        assert!(place_value_labels(&[r], &Priority { order: vec![0], extreme: vec![false], turn: vec![None] }, 11.0, &mut f)[0].is_none(), "an ordinary value drops rather than slides");
    }

    /// A peak 9.6 below the plot's top, its marker 3.4 wide, its steep arms falling either side and its neighbors'
    /// labels beside it: only the spot above it is open.
    fn peak_at_the_top() -> (LabelReq, Field) {
        let path = vec![(450.0, 60.0), (492.0, 9.6), (534.0, 60.0)];
        let strokes = path.windows(2).flat_map(|w| Obstacle::of_mark(&DataMark::Line { points: vec![w[0], w[1]], width: 2.0 }));
        let neighbors = [Bounds::new(400.0, 0.0, 476.0, 40.0), Bounds::new(508.0, 0.0, 580.0, 40.0)].map(Obstacle::label);
        let f = Field { plot: (600.0, 150.0), obstacles: strokes.chain(neighbors).collect(), paths: vec![path], hover_scale: Vec::new() };
        (LabelReq { own_radius: 3.4, width: 18.0, ..req((492.0, 9.6), 0) }, f)
    }

    #[test]
    fn a_marker_push_gives_way_to_the_room_the_fit_reserved() {
        let (r, mut f) = peak_at_the_top();
        let reserved = ink(&top(), &r).y1;
        let spot = place(peak_at_the_top().0, &mut f).expect("the peak keeps its label");
        assert!(ink(&spot, &r).y1 >= reserved - EPS, "{:?} past {reserved}", ink(&spot, &r));
    }

    #[test]
    fn an_ordinary_value_keeps_its_push() {
        let (r, mut f) = peak_at_the_top();
        assert!(place_value_labels(&[r], &Priority { order: vec![0], extreme: vec![false], turn: vec![None] }, 11.0, &mut f)[0].is_none());
    }

    #[test]
    fn a_label_never_hops_a_rule_or_another_line_to_reach_a_clear_spot() {
        // F3's first point: just above a rule, its own line rising steeply to the right, the plot's edge on the left.
        let own = vec![(5.0, 126.8), (94.0, 40.0)];
        let mut obstacles: Vec<Obstacle> = Obstacle::of_mark(&DataMark::Line { points: own.clone(), width: 2.0 });
        obstacles.push(Obstacle::rule(Bounds::new(0.0, 128.7, 600.0, 130.2)));
        let other = vec![(0.0, 100.0), (600.0, 100.0)];
        obstacles.extend(Obstacle::of_mark(&DataMark::Line { points: other.clone(), width: 2.0 }));
        let mut f = Field { plot: (600.0, 150.0), obstacles, paths: vec![own, other], hover_scale: Vec::new() };
        let r = LabelReq { width: 18.0, ..req((5.0, 126.8), 0) };
        let spot = place(LabelReq { width: 18.0, ..req((5.0, 126.8), 0) }, &mut f);
        let b = spot.map(|s| ink(&s, &r));
        assert!(b.is_none_or(|b| b.y2 <= 128.7 && b.y1 >= 101.0), "kept between the rule and the other line, or dropped: {b:?}");
    }

    #[test]
    fn a_slide_never_carries_a_label_out_of_reach_of_its_point() {
        let (r, mut f) = dip_to_the_floor();
        // A wall over every spot the slide could reach.
        f.obstacles.push(Obstacle::mark(Bounds::new(100.0 - SLIDE_REACH - 40.0, 150.0, 100.0 + SLIDE_REACH + 40.0, 200.0)));
        assert!(place(r, &mut f).is_none(), "dropped rather than slid out of reach");
    }

    #[test]
    fn a_spot_over_a_fill_ranks_below_one_clear_of_it() {
        // The fill covers the top spot and everything below the datum: the label goes beside it, above the fill.
        let fill = DataMark::Polygon(vec![(0.0, 100.0), (200.0, 100.0), (200.0, 200.0), (0.0, 200.0)]);
        let mut f = field(Obstacle::of_mark(&fill), vec![vec![(100.0, 100.0)]]);
        let r = req((100.0, 100.0), 0);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        assert!(ink(&spot, &r).y2 <= 100.0 + EPS, "{:?}", ink(&spot, &r));
    }

    /// Each point's label placed on a line through `points`, in `priority_order`.
    fn on_line(points: &[(f64, f64)], walls: &[Bounds]) -> (Vec<LabelReq>, Vec<Option<CaptionSpot>>) {
        let strokes = points.windows(2).map(|w| DataMark::Line { points: vec![w[0], w[1]], width: 2.0 });
        let mut obstacles: Vec<Obstacle> = strokes.flat_map(|stroke| Obstacle::of_mark(&stroke)).collect();
        obstacles.extend(walls.iter().map(|wall| Obstacle::mark(*wall)));
        let mut f = field(obstacles, vec![points.to_vec()]);
        let reqs: Vec<LabelReq> = points.iter().map(|&p| req(p, 0)).collect();
        let values: Vec<f64> = points.iter().map(|p| -p.1).collect();
        let spots = place_value_labels(&reqs, &priority_order(&vec![0; points.len()], &values), 11.0, &mut f);
        (reqs, spots)
    }

    #[test]
    fn a_trough_is_labeled_below_and_a_peak_above() {
        // A shallow trough leaves room above it, as on a gentle slope.
        let (reqs, spots) = on_line(&[(0.0, 100.0), (100.0, 101.0), (200.0, 100.0)], &[]);
        assert!(ink(&spots[1].expect("placed"), &reqs[1]).y1 > 101.0, "the trough's label hangs below it");
        let (reqs, spots) = on_line(&[(0.0, 101.0), (100.0, 100.0), (200.0, 101.0)], &[]);
        assert!(ink(&spots[1].expect("placed"), &reqs[1]).y2 < 100.0, "the peak's label stands above it");
    }

    #[test]
    fn a_trough_with_no_room_below_never_takes_the_seat_above() {
        let (_, spots) = on_line(&[(0.0, 100.0), (100.0, 101.0), (200.0, 100.0)], &[Bounds::new(60.0, 103.0, 140.0, 200.0)]);
        assert!(spots[1].is_none_or(|s| s.dy >= 0.0), "dropped or beside, never above: {:?}", spots[1].map(|s| (s.align, s.dy)));
    }

    #[test]
    fn a_trough_just_above_a_rule_rises_beside_it_before_it_drops() {
        // A rule 4px under the trough blocks the seat below, and every seat level with the point crosses it.
        let rule = Bounds::new(0.0, 202.0, 200.0, 204.0);
        let (reqs, spots) = on_line(&[(0.0, 40.0), (100.0, 198.0), (200.0, 40.0)], &[rule]);
        let s = spots[1].expect("placed");
        let b = ink(&s, &reqs[1]);
        assert!(s.dx != 0.0 && b.y1 <= 198.0 && 198.0 <= b.y2 && b.y2 < rule.y1, "beside its point, clear of the rule: {:?} {b:?}", (s.align, s.dx, s.dy));
    }

    #[test]
    fn a_peak_slides_to_stay_above_before_it_takes_a_seat_beside() {
        // Walls above-left and above-right leave the seat above clear only slid left, its point still under the
        // label; the seat to the right stays clear and must lose to it.
        let points = [(0.0, 90.0), (90.0, 200.0), (100.0, 100.0), (110.0, 200.0), (200.0, 90.0)];
        let walls = [Bounds::new(107.0, 70.0, 140.0, 90.0), Bounds::new(60.0, 70.0, 80.0, 90.0)];
        let (reqs, spots) = on_line(&points, &walls);
        let s = spots[2].expect("placed");
        let b = ink(&s, &reqs[2]);
        assert!(s.dy < 0.0 && b.x1 <= 100.0 && 100.0 <= b.x2, "above, over its point: {:?} {b:?}", (s.align, s.dx, s.dy));
    }

    #[test]
    fn tightening_leaves_a_slide_alone() {
        // An extreme's top spot, slid 2px sideways and stepped 8px up: only the step comes back.
        let r = req((100.0, 100.0), 0);
        let c = CaptionSpot { dx: 2.0, dy: top().dy - 8.0, ..top() };
        let (s, _) = tightened(&r, 11.0, c, &field(Vec::new(), vec![vec![(100.0, 100.0)]]));
        assert_eq!((s.dx, s.dy), (2.0, top().dy));
    }

    #[test]
    fn a_raised_plateau_is_a_peak_and_a_sunken_one_a_trough() {
        let turn = priority_order(&[0; 6], &[1.0, 5.0, 5.0, 2.0, 2.0, 4.0]).turn;
        assert_eq!(turn, vec![None, Some(Turn::Peak), Some(Turn::Peak), Some(Turn::Trough), Some(Turn::Trough), None]);
    }

    #[test]
    fn a_series_side_is_voted_by_its_slopes_and_ends_alone() {
        // Two troughs took the seat below and the one slope the seat above: the slope keeps above.
        let reqs = [req((20.0, 100.0), 0), req((60.0, 100.0), 0), req((100.0, 100.0), 0)];
        let below = CaptionSpot { edge: None, align: "center", baseline: "top", dx: 0.0, dy: 4.0 };
        let placed = [Some((below, 0.0)), Some((below, 0.0)), Some((top(), 0.0))];
        let sided = with_sides(&reqs, &[Some(Turn::Trough), Some(Turn::Trough), None], &placed);
        assert!(sided[2].preferred.dy < 0.0, "the slope keeps its side");
        assert!(sided[0].preferred.dy > 0.0, "a trough keeps its pointy side");
    }

    #[test]
    fn a_label_stepped_out_for_room_comes_back_as_far_as_it_stays_clear() {
        // A mark under the top spot's corner, half a pixel inside its pad: the seat above clears it 1px further out.
        let r = req((100.0, 100.0), 0);
        let top_box = ink(&top(), &r);
        let mark = Bounds::new(top_box.x2 - 3.0, top_box.y2 + LABEL_PAD - 0.5, top_box.x2 + 2.0, top_box.y2 + LABEL_PAD + 2.5);
        let mut f = field(vec![Obstacle::mark(mark)], vec![vec![(100.0, 100.0)]]);
        let spot = place(req((100.0, 100.0), 0), &mut f).expect("a spot");
        assert_eq!((spot.align, spot.dx, spot.dy), ("center", 0.0, top().dy - 1.0), "1px out, not a whole step");
        assert!(f.obstacles.iter().any(|o| o.pad == LABEL_GAP && o.b == ink(&spot, &r)), "the field keeps the box drawn");
    }
}
