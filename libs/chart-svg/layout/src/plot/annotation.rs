//! Authored annotations: rules, bands, notes and trends. A family builds an
//! `AnnotationCtx` from the scales it draws with and calls `bounds` in its
//! fit and `paint` twice in its paint body; every placement is computed in
//! `resolve`, so what the fit reserves is what paint draws.

pub mod axis_map;
mod baked;
mod crowd;
mod emit;
pub mod geometry;
pub mod model;
mod place;
pub mod rule_gray;
mod spot;
pub use spot::intersection;
mod text;

pub use axis_map::{AxisMap, Site};
pub use baked::{background, foreground, name_obstacles as baked_name_obstacles, over_bars, over_points, overhang, overlay_x_at, text_reach, Maps, XMap, YMap};
pub use model::{Annotation, Plane, YAxis};

use bind::context::Context;
use diagnostic::{diag, Diagnostic};
use crate::plot::placement::Obstacle;
use crate::labels_expr::colors::{contrast, Color};
pub use text::Fonts;
use crate::vega_bounds::Bounds;
pub use crowd::{force_numbers, reserve_key};
use geometry::{edge_hits, polygon_boxes, ring_covers, ring_meets, COLUMN};
use place::{Mark, Placed};

/// Which screen axis the x CHANNEL runs along. Horizontal bars swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

/// How far the chart's own ink (axes, their titles, marks) reaches past each
/// plot edge, px. Annotation text past an edge clears it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Reach {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Reach {
    /// The reach an ink that overhangs the plot by `insets` has.
    pub fn of(insets: crate::geom::Insets) -> Self {
        Reach { left: insets.left, top: insets.top, right: insets.right, bottom: insets.bottom }
    }

    pub fn insets(self) -> crate::geom::Insets {
        crate::geom::Insets { top: self.top, right: self.right, bottom: self.bottom, left: self.left }
    }

    /// What `ink`, in the plot-relative frame of a `pw` x `ph` plot, reaches past it.
    pub fn past(ink: &Bounds, pw: f64, ph: f64) -> Self {
        Reach {
            left: (-ink.x1).max(0.0),
            top: (-ink.y1).max(0.0),
            right: (ink.x2 - pw).max(0.0),
            bottom: (ink.y2 - ph).max(0.0),
        }
    }
}

/// Absolute plot origin and size in chart px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The torn baseline a full-height rule or band ends on, in plot-relative px: the one
/// wave the chart draws, so an annotation never runs past it.
#[derive(Debug, Clone)]
pub struct Tear {
    pub cubics: Vec<crate::plot::tear::Cubic>,
    /// `-1` when the tear is the bottom edge (the plot lies above it), `1` when it is the top.
    pub inward: f64,
}

pub struct AnnotationCtx<'a> {
    pub annotations: &'a [Annotation],
    /// The chart's id, the `chart_id` param of every annotation diagnostic.
    pub chart_id: &'a str,
    /// Canonical panel key; entries whose `panel` is Some and differs are skipped.
    pub panel: Option<&'a str>,
    pub plot: PlotRect,
    /// The chart's own ink past the plot at this size; zero on an arm that
    /// reserves no margin for annotation text (it refuses text there).
    pub reach: Reach,
    /// Map of the x CHANNEL, in plot-relative px along the screen axis it occupies.
    pub x: AxisMap,
    /// Map of the base y channel.
    pub y: AxisMap,
    /// One per `layers:` entry, same index as the authored list. A layer that
    /// shares the base scale carries a clone of `y`.
    pub layer_y: Vec<AxisMap>,
    pub orientation: Orientation,
    pub fonts: &'a dyn Fonts,
    /// Canvas color behind the plot; the halo stroke.
    pub canvas: &'a str,
    /// `format!("{}-ann{}", contract::scoped_id(chart_id), panel_ordinal)`.
    pub clip_id: String,
    /// The chart's own ink inside and around the plot, plot-relative: what
    /// text moves off. Set at paint; empty in the fit.
    pub occupied: Vec<DataMark>,
    /// The chart's ink with its outlines, plot-relative: what a halftone keeps its dots clear of. Set at
    /// paint before the `Background` call; empty elsewhere.
    pub inked: Vec<DataMark>,
    /// The tear of a vertical chart's value axis; `None` when it draws none.
    pub tear: Option<Tear>,
}

/// Chart ink annotation text may sit on, plot-relative: a bar's, point's or
/// label's box, a filled outline (an area), or a stroked line; lines sorted by x.
#[derive(Debug, Clone)]
pub enum DataMark {
    Box(Bounds),
    Line { points: Vec<(f64, f64)>, width: f64 },
    /// A filled outline of any shape, closed implicitly: a layer's area.
    Polygon(Vec<(f64, f64)>),
    /// A fill or bar with its color and opacity: what an `auto` rule keeps contrast against.
    Tinted(Box<DataMark>, String, f64),
}

impl DataMark {
    pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Self {
        DataMark::Box(Bounds::new(x, y, x + w, y + h))
    }

    /// The chart's marks among `plot`, the nodes of the plot group the layout just built, in that
    /// group's frame, every layer's: a bar, a point or a rounded bar is a box, a stroked layer
    /// path is its segments, a filled layer path (an area) its outline polygons.
    pub fn plot_marks(plot: &[scene::Node]) -> Vec<Self> {
        Self::read(plot, false)
    }

    /// The chart's marks among `plot` as [`plot_marks`](Self::plot_marks) reads them, each box grown by half its outline: the ink
    /// a halftone keeps clear of.
    pub fn outlined(plot: &[scene::Node]) -> Vec<Self> {
        Self::read(plot, true)
    }

    fn read(plot: &[scene::Node], outlined: bool) -> Vec<Self> {
        let mut out = Vec::new();
        for mark in scene::marks(plot) {
            // A receded bar stamps the paint it had; rule contrast reads that, not the mixed one.
            // SVG's initial `fill` is black, its initial `stroke` none and `stroke-width` 1;
            // each inherits down the tree.
            let fill = mark.attrs.get("data-dbt-rest-fill").or_else(|| mark.paint("fill")).unwrap_or("black");
            let opacity = mark.paint_num("fill-opacity").unwrap_or(1.0);
            if let (scene::Shape::Path(path), None) = (mark.shape, mark.datum) {
                let runs = Self::flatten(path, &mark.map);
                if fill != "none" {
                    out.extend(runs.into_iter().map(|run| DataMark::Tinted(Box::new(DataMark::Polygon(run)), fill.to_string(), opacity)));
                } else if mark.paint("stroke").is_some_and(|stroke| stroke != "none") {
                    let width = mark.paint_num("stroke-width").unwrap_or(1.0) * mark.map.a.hypot(mark.map.b);
                    out.extend(Self::segments(runs, width));
                }
                continue;
            }
            let half = match mark.paint("stroke") {
                Some(stroke) if outlined && stroke != "none" => mark.paint_num("stroke-width").unwrap_or(1.0) / 2.0,
                _ => 0.0,
            };
            let b: Bounds = mark.bounds.into();
            let b = DataMark::Box(Bounds::new(b.x1 - half, b.y1 - half, b.x2 + half, b.y2 + half));
            out.push(DataMark::Tinted(Box::new(b), fill.to_string(), opacity));
        }
        out
    }

    /// The boxes among `plot`'s marks drawn with an outline, in the frame [`DataMark::plot_marks`] reads them in, each with half
    /// its stroke width: how far its paint reaches past its box.
    pub fn outlines(plot: &[scene::Node]) -> Vec<(Bounds, f64)> {
        scene::marks(plot)
            .into_iter()
            .filter(|mark| !matches!((mark.shape, mark.datum), (scene::Shape::Path(_), None)))
            .filter(|mark| mark.paint("stroke").is_some_and(|stroke| stroke != "none"))
            .map(|mark| (mark.bounds.into(), mark.paint_num("stroke-width").unwrap_or(1.0) * mark.map.a.hypot(mark.map.b) / 2.0))
            .collect()
    }

    /// Every text among `nodes` (value labels, ticks, titles, legend entries), a slice whose origin is the plot's top-left
    /// `(left, top)`, in the plot's frame.
    pub fn labels_in(nodes: &[scene::Node], (left, top): (f64, f64)) -> Vec<Self> {
        scene::texts(nodes).into_iter().map(|b| DataMark::Box(Bounds::new(b.x1 - left, b.y1 - top, b.x2 - left, b.y2 - top))).collect()
    }

    fn flatten(path: &scene::PathData, map: &scene::Affine) -> Vec<Vec<(f64, f64)>> {
        geometry::flatten(path, map).expect("a layer mark is drawn with lines and curves, and starts with M")
    }

    fn segments(runs: Vec<Vec<(f64, f64)>>, width: f64) -> Vec<Self> {
        geometry::segments(&runs).into_iter().map(|pair| DataMark::Line { points: pair.to_vec(), width }).collect()
    }

    /// Whether a box `b` laid over the chart hides this mark: a point or a stroked segment under
    /// it. A filled outline is no mark `b` hides.
    pub fn hidden_by(&self, b: &Bounds) -> bool {
        match self {
            DataMark::Box(_) => self.overlaps(b),
            DataMark::Line { points, .. } => edge_hits(points[0], points[1], &(*b).into()),
            DataMark::Polygon(_) => false,
            DataMark::Tinted(mark, ..) => mark.hidden_by(b),
        }
    }

    /// Whether any ink of the mark lies under `b`: a box or fill it overlaps, a line it crosses.
    pub fn touches(&self, b: &Bounds) -> bool {
        self.hidden_by(b) || self.overlaps(b)
    }

    /// Whether a halo `auto` draws on text over `b`: a line is no mark to it.
    fn overlaps(&self, b: &Bounds) -> bool {
        match self {
            DataMark::Box(m) => m.x1 < b.x2 && m.x2 > b.x1 && m.y1 < b.y2 && m.y2 > b.y1,
            DataMark::Line { .. } => false,
            DataMark::Tinted(m, ..) => m.overlaps(b),
            DataMark::Polygon(ring) => ring_meets(ring, &(*b).into()),
        }
    }

    /// The mark as boxes text placement scores against: a fill or line in
    /// `COLUMN`-wide slices, each spanning what the mark covers there.
    pub fn boxes(&self) -> Vec<Bounds> {
        let columns = |points: &[(f64, f64)], span: &dyn Fn(f64, f64) -> (f64, f64)| -> Vec<Bounds> {
            let (Some(a), Some(z)) = (points.first(), points.last()) else { return Vec::new() };
            let (x0, x1) = (a.0.min(z.0), a.0.max(z.0));
            let steps = ((x1 - x0) / COLUMN).ceil().max(1.0) as usize;
            (0..steps)
                .map(|i| {
                    let (c0, c1) = (x0 + i as f64 * COLUMN, (x0 + (i + 1) as f64 * COLUMN).min(x1));
                    let (y0, y1) = span(c0, c1);
                    Bounds::new(c0, y0, c1, y1)
                })
                .collect()
        };
        match self {
            DataMark::Box(b) => vec![*b],
            DataMark::Tinted(m, ..) => m.boxes(),
            DataMark::Polygon(ring) => polygon_boxes(ring).into_iter().map(Into::into).collect(),
            DataMark::Line { points, width } => columns(points, &|c0, c1| {
                let inner = points.iter().filter(|p| (p.0 > c0 && p.0 < c1) || c0 == c1).map(|p| p.1);
                let ys: Vec<f64> = [y_at(points, c0), y_at(points, c1)].into_iter().chain(inner).collect();
                let (y0, y1) = (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
                (y0 - width / 2.0, y1 + width / 2.0)
            }),
        }
    }
}

/// The color a value label's text takes over fills: `default`, or `canvas` when the
/// label sits wholly on fills and canvas holds more contrast against them.
pub fn text_over_fills<'a>(marks: &[DataMark], canvas: &'a str, ink: &Bounds, default: &'a str) -> Result<&'a str, Diagnostic> {
    let (cx, cy) = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
    let points = [(ink.x1, ink.y1), (ink.x2, ink.y1), (ink.x1, ink.y2), (ink.x2, ink.y2), (cx, cy)];
    let on_fill = |x: f64, y: f64| marks.iter().any(|m| matches!(m, DataMark::Tinted(..)) && m.covers(x, y, 0.0));
    if !points.iter().all(|&(x, y)| on_fill(x, y)) {
        return Ok(default);
    }
    let parse = |c: &str| Color::parse(c).ok_or_else(|| Diagnostic::refused(format!("value label color: `{c}` is not a color")));
    let (canvas_color, default_color) = (parse(canvas)?, parse(default)?);
    let beneath = rule_gray::crossed(marks, canvas_color, (ink.x1, cy), (ink.x2, cy), ink.y2 - ink.y1)?;
    let worst = |c: Color| beneath.iter().map(|under| contrast(c, *under)).fold(f64::INFINITY, f64::min);
    Ok(if worst(canvas_color) > worst(default_color) { canvas } else { default })
}

impl DataMark {
    /// Whether the mark's fill reaches the point `(x, y)` or the `half`-wide stroke around it.
    fn covers(&self, x: f64, y: f64, half: f64) -> bool {
        match self {
            DataMark::Tinted(m, ..) => m.covers(x, y, half),
            DataMark::Box(b) => b.x1 - half <= x && x <= b.x2 + half && b.y1 - half <= y && y <= b.y2 + half,
            DataMark::Line { .. } => false,
            DataMark::Polygon(ring) => ring_covers(ring, x, y, half),
        }
    }
}

/// The outline's y at x, straight between its points; flat past its ends.
fn y_at(points: &[(f64, f64)], x: f64) -> f64 {
    let after = points.partition_point(|p| p.0 < x).clamp(1, points.len().max(1));
    let (a, z) = (points[after - 1], points[after.min(points.len() - 1)]);
    if z.0 == a.0 {
        return if x < a.0 { a.1 } else { z.1 };
    }
    a.1 + (z.1 - a.1) * ((x - a.0) / (z.0 - a.0)).clamp(0.0, 1.0)
}

/// Every annotation placed at this plot size, in list order.
pub(crate) fn resolve<'a>(context: &Context, ctx: &'a AnnotationCtx) -> Result<Vec<Placed<'a>>, Diagnostic> {
    let mut items = Vec::new();
    for ann in ctx.annotations {
        if let Some(p) = place::place(context, ann, ctx)? {
            items.push(p);
        }
    }
    items.sort_by_key(|p| p.index);
    let occupied: Vec<Bounds> = ctx.occupied.iter().flat_map(DataMark::boxes).collect();
    crowd::arrange_rules(&mut items, ctx, &occupied)?;
    place::separate(&mut items, ctx);
    if !ctx.occupied.is_empty() {
        place::arrange(&mut items, ctx, &occupied);
    }
    Ok(items)
}

fn mark_bounds(m: &Mark) -> Bounds {
    let fold = |points: &mut dyn Iterator<Item = (f64, f64)>| {
        points.fold(Bounds::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |b, (x, y)| {
            Bounds::new(b.x1.min(x), b.y1.min(y), b.x2.max(x), b.y2.max(y))
        })
    };
    match m {
        Mark::Segment { a, b } => fold(&mut [*a, *b].into_iter()),
        Mark::Rect { x, y, w, h } => Bounds::new(*x, *y, x + w, y + h),
        Mark::Polyline(points) => fold(&mut points.iter().copied()),
        Mark::Area { hi, lo } => fold(&mut hi.iter().chain(lo).copied()),
        Mark::Circle { c, r } => Bounds::new(c.0 - r, c.1 - r, c.0 + r, c.1 + r),
    }
}

/// Plot-relative ink union of every placed item (plot top-left is 0,0), the
/// same frame `vega_fit::fit_plot`'s ink closure works in. Marks are clipped
/// to the plot, so only text reaches past it. `None` when nothing is placed
/// or the annotations are refused: the refusal surfaces from `paint`, which
/// resolves the same annotations.
pub fn bounds(context: &Context, ctx: &AnnotationCtx) -> Option<Bounds> {
    let items = resolve(context, ctx).ok()?;
    let mut union: Option<Bounds> = None;
    let mut add = |b: Bounds| match &mut union {
        Some(u) => u.union(&b),
        None => union = Some(b),
    };
    for p in &items {
        let marks = [&p.mark, &p.interval, &p.enclosure].into_iter().flatten().map(mark_bounds);
        let connector = p.connector.iter().map(|c| {
            mark_bounds(&Mark::Polyline([Some(c.from), c.control, Some(c.to)].into_iter().flatten().collect()))
        });
        for b in marks.chain(connector) {
            add(Bounds::new(
                b.x1.clamp(0.0, ctx.plot.w),
                b.y1.clamp(0.0, ctx.plot.h),
                b.x2.clamp(0.0, ctx.plot.w),
                b.y2.clamp(0.0, ctx.plot.h),
            ));
        }
        if let Some(t) = &p.text {
            add(Bounds::new(t.x, t.y, t.x + t.w, t.y + t.h));
        }
        for &(x, y) in &p.badges {
            add(Bounds::new(x - crowd::BADGE_R, y - crowd::BADGE_R, x + crowd::BADGE_R, y + crowd::BADGE_R));
        }
    }
    union
}

/// The right edge of annotation text past the plot, else `0.0`: a side legend
/// anchors beyond it.
pub fn text_x2(context: &Context, ctx: &AnnotationCtx) -> f64 {
    bounds(context, ctx).map_or(0.0, |b| b.x2)
}

/// What a series name keeps off, in the plot's frame: the ink boxes of the rules the annotations
/// draw, and the bands they shade. Fixed by the plot size alone, so they are known before any data
/// mark or name is placed.
pub fn name_obstacles(context: &Context, ctx: &AnnotationCtx) -> Result<Vec<Obstacle>, Diagnostic> {
    Ok(resolve(context, ctx)?
        .iter()
        .filter_map(|p| {
            let b = mark_bounds(p.mark.as_ref()?);
            match p.mark {
                Some(Mark::Segment { .. }) => {
                    let half = p.style.rule().stroke.width / 2.0;
                    Some(Bounds::new(b.x1 - half, b.y1 - half, b.x2 + half, b.y2 + half))
                }
                Some(Mark::Rect { .. }) => Some(b),
                _ => None,
            }
        })
        .map(Obstacle::annotation)
        .collect())
}

/// Where a top legend's bounds begin, as a coordinate at or above `0.0`: past annotation text that
/// reaches above the plot, as Vega puts a legend past every mark in `yBounds`. A line of text fits in
/// the gap the legend already keeps from the plot, so only what reaches beyond that moves the legend.
pub fn text_y1(context: &Context, ctx: &AnnotationCtx) -> f64 {
    bounds(context, ctx).map_or(0.0, |b| (b.y1 + crate::plot::legend::OFFSET).min(0.0))
}

/// One plane as nodes. Call with `Background` after the grid and before any
/// data mark; with `Foreground` after the value labels and before the axes.
/// `Background` must come before `Foreground` (it emits the clipPath).
/// Set `ctx.occupied` before the `Foreground` call: halo `auto` tests it and
/// text moves off it.
pub fn nodes(context: &Context, ctx: &AnnotationCtx, plane: Plane) -> Result<Vec<scene::Node>, Diagnostic> {
    emit::nodes(ctx, &resolve(context, ctx)?, plane)
}

/// The whole days that bound every date the annotations pin x at over data spanning `data` (days).
pub fn x_day_bounds(annotations: &[Annotation], data: (f64, f64)) -> impl Iterator<Item = i64> + '_ {
    annotations.iter().flat_map(move |a| a.x_pin_days(data)).flat_map(|d| [d.floor() as i64, d.ceil() as i64])
}

/// The `axis` y extent widened to every number the annotations on that scale
/// pin y at ([`Annotation::y_pins`]): those drawn on `panel` when an independent
/// scale fits one, else every annotation's. A log extent takes only the positive
/// ones; the map refuses the rest by name when it draws them.
pub fn widen_y(extent: (f64, f64), annotations: &[Annotation], axis: YAxis, panel: Option<&str>, log: bool) -> (f64, f64) {
    annotations
        .iter()
        .filter(|a| panel.is_none_or(|p| a.panel.as_deref().is_none_or(|own| own == p)))
        .flat_map(|a| a.y_pins(axis, extent))
        .filter(|&n| !log || n > 0.0)
        .fold(extent, |(lo, hi), n| (lo.min(n), hi.max(n)))
}

/// A quantitative x extent widened to every number the annotations pin x at.
pub fn widen_numbers(extent: (f64, f64), annotations: &[Annotation]) -> (f64, f64) {
    annotations.iter().flat_map(|a| a.x_pin_numbers(extent)).fold(extent, |(lo, hi), n| (lo.min(n), hi.max(n)))
}

/// The plot edges an arm reserved room past for annotation text.
#[derive(Clone, Copy, Default)]
pub struct Reserved {
    pub top: bool,
    pub right: bool,
}

/// The first annotation whose text a fixed-margin arm would draw outside the plot, past an
/// edge it did not reserve.
pub fn margin_overrun(context: &Context, ctx: &AnnotationCtx, reserved: Reserved) -> Result<Option<usize>, Diagnostic> {
    const EPS: f64 = 1e-9;
    for p in resolve(context, ctx)? {
        let Some(t) = &p.text else { continue };
        if t.x < -EPS
            || (!reserved.top && t.y < -EPS)
            || (!reserved.right && t.x + t.w > ctx.plot.w + EPS)
            || t.y + t.h > ctx.plot.h + EPS
        {
            return Ok(Some(p.index));
        }
    }
    Ok(None)
}

/// Refuses when a fixed-margin arm would draw ink outside the plot, past an edge it did not reserve.
pub fn refuse_margin_ink(context: &Context, ctx: &AnnotationCtx, reserved: Reserved) -> Result<(), Diagnostic> {
    match margin_overrun(context, ctx, reserved)? {
        Some(index) => Err(diag::err_annotation_margin_unsupported(ctx.chart_id, index)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::model::tests::contract;
    use super::model::{Anchor, Scalar};
    use super::text::tests::fonts;
    use super::*;
    use diagnostic::collect;
    use measure::FontBook;
    use ::bind::time_axis::testing::day;
    use ::bind::time_axis::{dates_outside, widen_extent, x_numbers_outside};
    use d3rs::scale::Band;

    /// Every text among the nodes is ink the annotation keeps off, whatever its role: a value label, a tick label and a
    /// legend entry, in the frame of the slice from its top-left.
    #[test]
    fn labels_in_reads_every_text_node_whatever_its_role() {
        let at = |role, x1, y1| scene::Node::text(role, (x1, y1), scene::Attrs::new(), "7", scene::Bounds { x1, y1, x2: x1 + 10.0, y2: y1 + 5.0 });
        let nodes = [at(scene::Role::Label, 40.0, 30.0), at(scene::Role::Axis, 50.0, 60.0), at(scene::Role::Legend, 70.0, 80.0)];
        let read = DataMark::labels_in(&nodes, (30.0, 20.0));
        let boxes: Vec<Bounds> = read.iter().flat_map(DataMark::boxes).collect();
        assert_eq!(boxes, vec![Bounds::new(10.0, 10.0, 20.0, 15.0), Bounds::new(20.0, 40.0, 30.0, 45.0), Bounds::new(40.0, 60.0, 50.0, 65.0)]);
    }

    /// A 200x100 plot at (30, 20) on a dated x and a 0..40M y.
    fn ctx<'a>(anns: &'a [Annotation], fonts: &'a FontBook) -> AnnotationCtx<'a> {
        AnnotationCtx {
            annotations: anns,
            chart_id: "rev",
            panel: None,
            plot: PlotRect { x: 30.0, y: 20.0, w: 200.0, h: 100.0 },
            reach: Reach::default(),
            x: AxisMap::Time { extent: (day("2024-01-01"), day("2024-12-31")), range: (0.0, 200.0), grain: None },
            y: AxisMap::Linear { domain: (0.0, 40_000_000.0), range: (100.0, 0.0) },
            layer_y: vec![AxisMap::Linear { domain: (0.0, 20.0), range: (100.0, 0.0) }],
            orientation: Orientation::Vertical,
            fonts,
            canvas: "#fafafa",
            clip_id: "rev-ann0".into(),
            occupied: Vec::new(),
            inked: Vec::new(),
            tear: None,
        }
    }

    /// A rule at y on the base scale or on `layers[0]`'s.
    fn rule_at(y: f64, axis: YAxis) -> Annotation {
        let mut rule = contract().into_iter().find(|a| a.kind == model::Kind::Rule && a.y.is_some()).unwrap();
        rule.y = Some(Anchor::Value { value: Scalar::Number(y) });
        rule.y_axis = axis;
        rule
    }

    #[test]
    fn a_scale_widens_only_to_the_annotations_that_read_it() {
        let anns = [rule_at(90.0, YAxis::Layer(0)), rule_at(50.0, YAxis::Base)];
        assert_eq!(widen_y((0.0, 10.0), &anns, YAxis::Layer(0), None, false), (0.0, 90.0));
        assert_eq!(widen_y((0.0, 10.0), &anns, YAxis::Base, None, false), (0.0, 50.0));
        assert_eq!(widen_y((0.0, 10.0), &anns, YAxis::Layer(1), None, false), (0.0, 10.0));
    }

    /// The contract's annotations that fit the dated test chart.
    fn dated() -> Vec<Annotation> {
        contract().into_iter().filter(|a| [0, 1, 3, 4, 7, 11].contains(&a.index)).collect()
    }

    fn painted(context: &Context, anns: &[Annotation], plane: Plane) -> String {
        painted_over(context, anns, plane, &[])
    }

    fn painted_over(context: &Context, anns: &[Annotation], plane: Plane, under: &[DataMark]) -> String {
        let fonts = fonts();
        let c = AnnotationCtx { occupied: under.to_vec(), ..ctx(anns, &fonts) };
        print::print(&nodes(context, &c, plane).unwrap())
    }

    fn rule_x(value: Scalar) -> Annotation {
        let mut a = contract().into_iter().find(|a| a.index == 0).unwrap();
        a.x = Some(Anchor::Value { value });
        a
    }

    #[test]
    fn numbers_past_the_domain_ends_join_it_in_steps_and_inner_ones_do_not() {
        let domain: Vec<String> = ["0", "1", "2"].map(String::from).to_vec();
        let anns = [Scalar::Number(5.0), Scalar::Number(1.5), Scalar::Number(-2.0), Scalar::Number(5.0)].map(rule_x);
        assert_eq!(x_numbers_outside(&domain, anns.iter().flat_map(Annotation::x_numbers)).unwrap(), ["-2", "-1", "3", "4", "5"]);
        let far = [Scalar::Number(1e6)].map(rule_x);
        assert!(x_numbers_outside(&domain, far.iter().flat_map(Annotation::x_numbers)).unwrap_err().contains("steps past the data"));
    }

    fn days(domain: &[String]) -> Vec<f64> {
        domain.iter().map(|d| day(d)).collect()
    }

    #[test]
    fn a_range_past_the_data_adds_only_its_near_edge() {
        let domain = days(&["2024-01-01".to_string(), "2024-06-01".to_string()]);
        let data = (domain[0], domain[1]);
        let pins = |band: Annotation| dates_outside(&domain, band.x_pin_days(data)).text;
        assert_eq!(pins(band_x("2024-08-01", "2025-03-01")), ["2024-08-01"]);
        assert_eq!(pins(band_x("2023-02-01", "2023-08-01")), ["2023-07-31"]);
        assert!(pins(band_x("2024-05-01", "2025-03-01")).is_empty());
    }

    fn band_x(from: &str, to: &str) -> Annotation {
        let mut a = contract().into_iter().find(|a| a.index == 0).unwrap();
        a.x = Some(Anchor::Range { from: Some(Scalar::Date(from.into())), to: Some(Scalar::Date(to.into())) });
        a
    }

    /// The monthly bucket scaffold the bar and line families build from the data and the annotations.
    fn monthly_scaffold(context: &Context, domain: &[&str], anns: &[Annotation]) -> Vec<String> {
        use ::bind::temporal::{complete_buckets};
        use ::bind::temporal::{TimeUnit};
        let domain: Vec<String> = domain.iter().map(|d| d.to_string()).collect();
        let mut widened = ::bind::time_axis::testing::dates(context, &domain);
        let data = days(&domain);
        let extent = (data[0], data[data.len() - 1]);
        widened.extend(dates_outside(&data, anns.iter().flat_map(|a| a.x_pin_days(extent))));
        complete_buckets(&widened, TimeUnit::YearMonth, 1).text
    }

    #[test]
    fn a_range_end_is_exclusive_and_a_range_meeting_the_data_adds_no_bucket() {
    let context = &Context::default();
        let data = ["2026-09-01", "2026-10-01"];
        let last = |anns: &[Annotation]| monthly_scaffold(context, &data, anns).pop().unwrap();
        assert_eq!(last(&[band_x("2026-10-01", "2026-11-01")]), "2026-10-01");
        assert_eq!(last(&[band_x("2026-10-01", "2027-02-01")]), "2026-10-01");
        assert_eq!(last(&[band_x("2026-11-15", "2027-02-01")]), "2026-11-01");
        assert_eq!(monthly_scaffold(context, &data, &[band_x("2026-08-15", "2026-10-01")])[0], "2026-09-01");
        assert_eq!(monthly_scaffold(context, &data, &[band_x("2026-06-15", "2026-08-01")])[0], "2026-07-01");
    }

    #[test]
    fn a_band_is_an_obstacle_for_series_names() {
    let context = &Context::default();
        let fonts = fonts();
        let anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 3).collect();
        let boxes = name_obstacles(context, &ctx(&anns, &fonts)).unwrap();
        assert_eq!(boxes.len(), 1);
        let b = boxes[0].b;
        assert!(b.x2 - b.x1 > 10.0 && b.y2 - b.y1 > 50.0, "{b:?}");
    }

    #[test]
    fn a_range_widens_the_continuous_extent_only_to_its_near_edge() {
        let anns = [band_x("2026-10-01", "2026-11-01"), rule_x(Scalar::Date("2026-12-01".into())), band_x("2026-11-01", "2027-03-01")];
        let extent = (day("2026-05-01"), day("2026-10-01"));
        let widen = |anns: &[Annotation]| widen_extent(extent, anns.iter().flat_map(|a| a.x_pin_days(extent)));
        assert_eq!(widen(&anns[..1]), extent);
        assert_eq!(widen(&anns[..2]), (extent.0, day("2026-12-01")));
        assert_eq!(widen(&anns[2..]), (extent.0, day("2026-11-01")));
    }

    #[test]
    fn a_y_band_widens_only_to_its_near_edge_and_never_when_it_meets_the_data() {
        let band = |from: f64, to: f64| {
            let mut band = rule_at(0.0, YAxis::Base);
            band.kind = model::Kind::Band;
            band.y = Some(Anchor::Range { from: Some(Scalar::Number(from)), to: Some(Scalar::Number(to)) });
            band
        };
        assert_eq!(widen_y((0.0, 10.0), &[band(8.0, 30.0)], YAxis::Base, None, false), (0.0, 10.0));
        assert_eq!(widen_y((0.0, 10.0), &[band(20.0, 30.0)], YAxis::Base, None, false), (0.0, 20.0));
        assert_eq!(widen_y((0.0, 10.0), &[band(-30.0, -20.0)], YAxis::Base, None, false), (-20.0, 10.0));
        assert_eq!(widen_numbers((0.0, 10.0), &[{ let mut b = band(0.0, 0.0); b.y = None; b.x = Some(Anchor::Range { from: Some(Scalar::Number(40.0)), to: None }); b }]), (0.0, 40.0));
    }

    #[test]
    fn a_point_date_past_the_data_still_adds_its_bucket() {
    let context = &Context::default();
        assert_eq!(monthly_scaffold(context, &["2026-09-01", "2026-10-01"], &[rule_x(Scalar::Date("2026-11-01".into()))]).pop().unwrap(), "2026-11-01");
    }

    #[test]
    fn background_paints_the_clip_and_its_own_plane_only() {
    let context = &Context::default();
        let svg = painted(context, &dated(), Plane::Background);
        assert!(svg.starts_with("<clipPath id=\"rev-ann0\"><rect x=\"-0.75\" y=\"-0.75\" width=\"201.5\" height=\"101.5\"/></clipPath>"));
        let fonts = fonts();
        let group = nodes(context, &ctx(&dated(), &fonts), Plane::Background).unwrap().pop().unwrap();
        assert_eq!(group.attrs.get("class"), Some("annotations annotations-background"));
        assert_eq!(group.affine().apply((0.0, 0.0)), (30.0, 20.0));
        assert!(!svg.contains("annotations-foreground"));
        assert_eq!(svg.matches("<rect x=").count(), 3, "the clip rect and two bands");
    }

    #[test]
    fn every_text_paints_in_the_foreground_whatever_its_plane() {
    let context = &Context::default();
        let anns = dated();
        let fonts = fonts();
        let c = ctx(&anns, &fonts);
        let placed = resolve(context, &c).unwrap();
        let texts = placed.iter().filter(|p| p.text.is_some()).count();
        assert!(placed.iter().any(|p| p.plane == Plane::Background && p.text.is_some()), "a band with text");
        assert!(!painted(context, &anns, Plane::Background).contains("<text"));
        assert_eq!(painted(context, &anns, Plane::Foreground).matches("<g class=\"annotations-text\">").count(), 1);
        assert_eq!(painted(context, &anns, Plane::Foreground).matches("role=\"graphics-symbol\"").count(), texts);
    }

    #[test]
    fn foreground_paints_marks_then_text_and_no_second_clip() {
    let context = &Context::default();
        let svg = painted(context, &dated(), Plane::Foreground);
        assert!(!svg.contains("<clipPath"));
        let marks = svg.find("<g class=\"annotations-marks\" clip-path=\"url(#rev-ann0)\">").unwrap();
        let text = svg.find("<g class=\"annotations-text\">").unwrap();
        assert!(marks < text);
        assert!(!svg[text..].contains("clip-path"), "text is never clipped");
        assert!(svg[marks..text].contains("<line ") && !svg[marks..text].contains("<text"));
    }

    #[test]
    fn connectors_and_enclosures_paint_outside_the_plot_clip() {
    let context = &Context::default();
        let svg = painted(context, &dated(), Plane::Foreground);
        let marks = svg.find("<g class=\"annotations-marks\" clip-path=").unwrap();
        let links = svg.find("<g class=\"annotations-links\">").expect("an unclipped links group");
        let text = svg.find("<g class=\"annotations-text\">").unwrap();
        assert!(marks < links && links < text);
        let arrowhead = "Z\" fill=\"#3b6fd4\"";
        assert!(!svg[marks..links].contains(arrowhead), "no arrowhead inside the clip");
        assert!(svg[links..text].contains(arrowhead), "the arrowhead is in the links group");
    }

    #[test]
    fn the_clip_leaves_room_for_the_full_stroke_of_a_rule_on_the_plot_edge() {
    let context = &Context::default();
        let anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 0).collect();
        let fonts = fonts();
        let c = ctx(&anns, &fonts);
        let placed = resolve(context, &c).unwrap();
        let half = placed.iter().filter(|p| matches!(p.mark, Some(Mark::Segment { .. }))).map(|p| p.style.rule().stroke.width / 2.0).fold(0.0, f64::max);
        assert!(half > 0.0);
        let svg = painted(context, &anns, Plane::Background);
        let rect = format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>", -half, -half, 200.0 + 2.0 * half, 100.0 + 2.0 * half);
        assert!(svg.contains(&rect), "{svg}");
    }

    #[test]
    fn a_foreground_only_chart_still_gets_its_clip_and_rule_hit_areas_from_background() {
    let context = &Context::default();
        let anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 0).collect();
        let svg = painted(context, &anns, Plane::Background);
        assert!(svg.starts_with("<clipPath id=\"rev-ann0\"><rect x=\"-0.75\" y=\"-0.75\" width=\"201.5\" height=\"101.5\"/></clipPath>"), "{svg}");
        assert!(svg.contains("class=\"annotations-hits\""), "{svg}");
    }

    /// Four labeled x rules a few days apart: crowded enough that every rule is numbered.
    fn crowded_rules() -> Vec<Annotation> {
        ["2024-06-01", "2024-06-05", "2024-06-09", "2024-06-13"]
            .iter()
            .enumerate()
            .map(|(i, day)| {
                let mut a = rule_x(Scalar::Date((*day).into()));
                a.index = i;
                a.y = None;
                a.text = Some(format!("Launch {i}; beta"));
                a
            })
            .collect()
    }

    #[test]
    fn every_rule_has_an_invisible_wide_hit_area_that_answers_with_its_label_and_anchor() {
    let context = &Context::default();
        let anns = dated();
        let hits = painted(context, &anns, Plane::Background);
        let hits = &hits[hits.find("class=\"annotations-hits\"").expect("a hits group")..];
        let rules = anns.iter().filter(|a| a.kind == model::Kind::Rule).count();
        assert_eq!(hits.matches("opacity=\"0\"").count(), rules, "{hits}");
        assert!(hits.contains("stroke-width=\"12\""), "{hits}");
        // The tip is the front-end tooltip wire: the full label as the header, the anchor value beneath it.
        assert!(hits.contains("data-dbt-annotation-rule-tip=\"\u{2061}FY24 goal;\u{2060}: 25000000\""), "{hits}");
        assert!(hits.contains("data-dbt-annotation-rule=\"rev-ann0-0\""), "{hits}");
    }

    #[test]
    fn hit_areas_are_painted_before_every_annotation_layer_and_run_along_the_extension_too() {
    let context = &Context::default();
        let anns = crowded_rules();
        let bg = painted(context, &anns, Plane::Background);
        assert!(bg.find("annotations-hits").unwrap() < bg.find("annotations annotations-background").unwrap_or(usize::MAX));
        // A numbered rule's stem is a second hit line, so each rule has at least two.
        assert!(bg.matches("data-dbt-annotation-rule-tip").count() >= 2 * anns.len(), "{bg}");
    }

    #[test]
    fn labels_circles_and_key_entries_carry_the_link_to_their_rule() {
    let context = &Context::default();
        let anns = crowded_rules();
        let fore = painted(context, &anns, Plane::Foreground);
        assert!(fore.contains("class=\"mark-text\"") || fore.contains("annotations-text"));
        for i in 0..anns.len() {
            let id = format!("data-dbt-annotation-rule=\"rev-ann0-{i}\"");
            // The visible line, the stem with its circles, and the key text all name their rule.
            assert!(fore.matches(&id).count() >= 3, "rule {i}: {fore}");
        }
        // Each circle (at the rule, and in the key) and each key text answers on hover.
        assert_eq!(fore.matches("data-dbt-annotation-rule-tip").count(), anns.len() * 3, "{fore}");
        assert!(!fore.contains("Launch 0; beta\"") || fore.contains("\u{E000}"), "a `;` in a label is escaped in the tip");
    }

    #[test]
    fn rules_sharing_a_circle_each_keep_their_own_line_and_hover() {
    let context = &Context::default();
        let anns: Vec<Annotation> = crowded_rules().into_iter().enumerate().map(|(i, mut a)| {
            a.x = Some(Anchor::Value { value: Scalar::Date("2024-06-01".into()) });
            a.text = Some(format!("Launch {i}"));
            a
        }).collect();
        let fore = painted(context, &anns, Plane::Foreground);
        // One circle and one key entry (two circles drawn); every rule still has its stem and a hit line.
        assert_eq!(fore.matches("<circle").count(), 2, "{fore}");
        for i in 0..anns.len() {
            assert!(fore.contains(&format!("data-dbt-annotation-rule=\"rev-ann0-{i}\"")), "rule {i}");
        }
        assert!(fore.contains("Launch 0; Launch 1; Launch 2;"), "{fore}");
    }

    #[test]
    fn one_accessible_node_per_annotation_and_decoration_hidden() {
    let context = &Context::default();
        let anns = dated();
        let svg = painted(context, &anns, Plane::Background) + &painted(context, &anns, Plane::Foreground);
        assert_eq!(svg.matches("role=\"graphics-symbol\"").count(), anns.len());
        assert_eq!(svg.matches("data-dct-role=\"annotation\"").count(), anns.len());
        assert!(svg.contains("aria-label=\"FY24 goal\""));
        assert!(svg.contains("aria-roledescription=\"annotation\""));
        // The connector and its arrow are decoration.
        assert!(svg.contains(" aria-hidden=\"true\"/><path d=\"M"));
    }

    #[test]
    fn halo_is_one_outlined_copy_faded_as_a_group_under_the_text() {
    let context = &Context::default();
        let svg = painted(context, &dated(), Plane::Foreground);
        let halo = "<g opacity=\"0.75\" aria-hidden=\"true\">";
        let outlined = "fill=\"#fafafa\" stroke=\"#fafafa\" stroke-width=\"6\" stroke-linejoin=\"round\">FY24 goal</text></g>";
        assert!(svg.contains(halo) && svg.contains(outlined), "{svg}");
        assert!(svg.contains("fill=\"#757575\">FY24 goal</text>") || svg.matches(">FY24 goal</text>").count() == 2);
        assert!(!svg.contains("paint-order"));
        for (halo, opacity) in [(0.0, 0.75), (3.0, 0.0)] {
            let mut anns = dated();
            for a in &mut anns {
                a.style.text.halo = halo;
                a.style.text.halo_opacity = opacity;
            }
            assert!(!painted(context, &anns, Plane::Foreground).contains("stroke-linejoin"));
        }
    }

    const HALOED: &str = "stroke-width=\"6\" stroke-linejoin=\"round\">FY24 goal</text>";

    /// The dated annotations with halo `auto`, and the box of the one whose text reads `label`.
    fn over_marks(context: &Context, label: &str) -> (Vec<Annotation>, Bounds) {
        // Without the band: its wrapped label would sit in the test bar too.
        let mut anns = dated();
        anns.retain(|a| a.index != 3);
        for a in &mut anns {
            a.style.text.halo_over_marks = true;
        }
        let fonts = fonts();
        let c = ctx(&anns, &fonts);
        let placed = resolve(context, &c).unwrap();
        let b = placed.iter().find(|p| p.label == label).and_then(|p| p.text.as_ref()).unwrap();
        let bounds = Bounds::new(b.x, b.y, b.x + b.w, b.y + b.h);
        (anns, bounds)
    }

    #[test]
    fn halo_auto_draws_only_on_text_over_a_data_mark() {
    let context = &Context::default();
        let (anns, b) = over_marks(context, "FY24 goal");
        assert!(!painted_over(context, &anns, Plane::Foreground, &[]).contains("stroke-linejoin"), "open ground");
        // As wide as the plot, so the text cannot slide off it.
        let bar = DataMark::Box(Bounds::new(0.0, b.y1 + 2.0, 200.0, b.y2 + 40.0));
        let svg = painted_over(context, &anns, Plane::Foreground, &[bar]);
        assert_eq!(svg.matches("stroke-linejoin").count(), 1, "{svg}");
        assert!(svg.contains(HALOED), "{svg}");
        let beside = DataMark::Box(Bounds::new(b.x2 + 1.0, b.y1, b.x2 + 9.0, b.y2));
        assert!(!painted_over(context, &anns, Plane::Foreground, &[beside]).contains(HALOED));
    }

    /// The halo tests the marks of every layer of the tree the layout built: in the plot group's
    /// own frame, chrome left out.
    #[test]
    fn the_halo_reads_the_marks_of_the_plot_nodes() {
        use scene::{Attrs, Node, Role};
        let mark = |layer, rect: (f64, f64, f64, f64)| {
            Node::rect(Role::Mark { layer, series: None, datum: None }, rect, Attrs::new().set("fill", "#336699").num("fill-opacity", 0.5))
        };
        let inner = Node::group(Role::Chrome, Attrs::new(), vec![mark(0, (1.0, 2.0, 3.0, 4.0))]).translate(10.0, 20.0);
        let plot = vec![
            Node::rect(Role::Chrome, (0.0, 0.0, 99.0, 99.0), Attrs::new()),
            mark(0, (5.0, 6.0, 7.0, 8.0)),
            mark(1, (50.0, 60.0, 70.0, 80.0)),
            inner,
        ];
        let boxes: Vec<(f64, f64, f64, f64)> = DataMark::plot_marks(&plot)
            .into_iter()
            .map(|m| match m {
                DataMark::Tinted(inner, ..) => match *inner {
                    DataMark::Box(b) => (b.x1, b.y1, b.x2, b.y2),
                    _ => unreachable!("a rect mark is a box"),
                },
                _ => unreachable!("a rect mark is a tinted box"),
            })
            .collect();
        assert_eq!(boxes, [(5.0, 6.0, 12.0, 14.0), (50.0, 60.0, 120.0, 140.0), (11.0, 22.0, 14.0, 26.0)]);
    }

    /// A layer's stroked path counts by its segments, never by the box around it, and a point by
    /// its box.
    #[test]
    fn a_layer_line_is_its_segments_and_a_point_its_box() {
        use scene::{Attrs, Node, PathData, Role};
        let layer = Role::Mark { layer: 1, series: None, datum: None };
        let line = Attrs::new().set("fill", "none").set("stroke", "#000").num("stroke-width", 2.0);
        let path = PathData::new().move_to(10.0, 50.0).line_to(40.0, 10.0).line_to(40.0, 30.0);
        let point = Node::circle(layer.clone(), (0.0, 0.0), 3.0, Attrs::new().set("fill", "#fff")).translate(40.0, 30.0);
        let plot = vec![Node::path(layer, path, line).translate(100.0, 0.0), point];
        let marks = DataMark::plot_marks(&plot);
        let [DataMark::Line { points: a, width: wa }, DataMark::Line { points: b, width: wb }, DataMark::Tinted(circle, ..)] = marks.as_slice() else {
            panic!("two segments and a point: {marks:?}")
        };
        assert_eq!((a.as_slice(), *wa), ([(110.0, 50.0), (140.0, 10.0)].as_slice(), 2.0));
        assert_eq!((b.as_slice(), *wb), ([(140.0, 10.0), (140.0, 30.0)].as_slice(), 2.0));
        let DataMark::Box(c) = circle.as_ref() else { panic!("a point is a box") };
        assert_eq!((c.x1, c.y1, c.x2, c.y2), (37.0, 27.0, 43.0, 33.0));
        // The box around the line covers (120, 20); the line does not.
        assert!(marks.iter().all(|m| !m.overlaps(&Bounds::new(119.0, 19.0, 121.0, 21.0))));
        assert!(marks.iter().flat_map(DataMark::boxes).all(|b| !(b.x1 < 121.0 && b.x2 > 119.0 && b.y1 < 21.0 && b.y2 > 19.0)));
        // A vertical segment covers its whole run.
        assert!(marks.iter().flat_map(DataMark::boxes).any(|b| b.x1 <= 140.0 && b.x2 >= 140.0 && b.y1 <= 12.0 && b.y2 >= 28.0));
    }

    /// SVG semantics for a path's paint: no fill and no stroke draws nothing, a stroke's width
    /// is the nearest one set up the tree, else 1.
    #[test]
    fn a_path_counts_by_the_paint_it_has_or_inherits() {
        use scene::{Attrs, Node, PathData, Role};
        let mark = Role::Mark { layer: 1, series: None, datum: None };
        let path = || PathData::new().move_to(0.0, 0.0).line_to(10.0, 5.0);
        let invisible = Node::path(mark.clone(), path(), Attrs::new().set("fill", "none").num("stroke-opacity", 0.0));
        assert!(DataMark::plot_marks(&[invisible]).is_empty());
        let inked = Attrs::new().set("fill", "none").set("stroke", "#000");
        let inherited = Node::group(Role::Chrome, Attrs::new().num("stroke-width", 3.0), vec![Node::path(mark.clone(), path(), inked.clone())]);
        let own = Node::path(mark, path(), inked);
        let widths: Vec<f64> = DataMark::plot_marks(&[inherited, own])
            .into_iter()
            .map(|m| match m {
                DataMark::Line { width, .. } => width,
                other => panic!("a stroked path is a line: {other:?}"),
            })
            .collect();
        assert_eq!(widths, [3.0, 1.0]);
    }

    /// An area layer's fill counts by its outline, not the box around it.
    #[test]
    fn an_area_layers_fill_is_its_polygon() {
        use scene::{Attrs, Node, PathData, Role};
        let fill = Attrs::new().set("fill", "#336699").num("fill-opacity", 0.2);
        // A right triangle: the box (0..10) x (0..10) holds it and the corner (9, 1) is outside.
        let path = PathData::new().move_to(0.0, 0.0).line_to(0.0, 10.0).line_to(10.0, 10.0).close();
        let plot = vec![Node::path(Role::Mark { layer: 1, series: None, datum: None }, path, fill)];
        let marks = DataMark::plot_marks(&plot);
        let [mark @ DataMark::Tinted(inner, color, alpha)] = marks.as_slice() else { panic!("one tinted polygon: {marks:?}") };
        assert!(matches!(inner.as_ref(), DataMark::Polygon(_)));
        assert_eq!((color.as_str(), *alpha), ("#336699", 0.2));
        assert!(mark.overlaps(&Bounds::new(1.0, 8.0, 3.0, 9.0)));
        assert!(!mark.overlaps(&Bounds::new(8.0, 0.0, 9.5, 1.0)));
        // A box swallowing the whole triangle, and one an edge only crosses.
        assert!(mark.overlaps(&Bounds::new(-5.0, -5.0, 20.0, 20.0)));
        assert!(mark.overlaps(&Bounds::new(4.0, 3.0, 6.0, 5.5)));
        let slices = mark.boxes();
        assert!(slices.iter().all(|s| s.y1 >= s.x1 - 1e-6), "{slices:?}");
        assert!(slices.iter().all(|s| !(s.x1 < 9.0 && s.x2 > 8.0 && s.y1 < 1.0)), "{slices:?}");
        assert!(mark.covers(2.0, 9.0, 0.0) && !mark.covers(9.0, 1.0, 0.5));
    }

    /// A receded mark's tint is the paint it stamped, not the mix drawn.
    #[test]
    fn a_base_mark_tints_the_halo_with_the_paint_it_had_at_rest() {
        use scene::{Attrs, Node, Role};
        let attrs = Attrs::new().set("fill", "#aabbcc").set("data-dbt-rest-fill", "#336699").num("fill-opacity", 0.5);
        let plot = vec![Node::rect(Role::Mark { layer: 0, series: None, datum: None }, (0.0, 0.0, 4.0, 4.0), attrs)];
        let marks = DataMark::plot_marks(&plot);
        let [DataMark::Tinted(_, fill, alpha)] = marks.as_slice() else { panic!("one tinted mark") };
        assert_eq!((fill.as_str(), *alpha), ("#336699", 0.5));
    }

    fn dated_rules(days: &[&str]) -> Vec<Annotation> {
        days.iter()
            .enumerate()
            .map(|(n, day)| {
                let mut rule = contract()[1].clone();
                rule.index = n;
                rule.x = Some(Anchor::Value { value: Scalar::Date((*day).into()) });
                rule.style.text.position = model::Position { edge: model::Edge::Top, align: model::Align::End, overlay: false, auto_edge: true, auto_align: true };
                rule
            })
            .collect()
    }

    #[test]
    fn paint_warns_once_when_crowded_rule_labels_are_numbered() {
    let context = &Context::default();
        let fonts = fonts();
        let crowded = dated_rules(&["2024-07-01", "2024-07-04", "2024-07-07", "2024-07-10", "2024-07-13"]);
        let (_, warnings) = collect(|| nodes(context, &ctx(&crowded, &fonts), Plane::Foreground).unwrap());
        assert_eq!(warnings.iter().map(|w| w.code).collect::<Vec<_>>(), ["WARN-ANNOTATION-RULE-LABELS-NUMBERED"]);
        assert_eq!(warnings[0].params["chart_id"], "rev");
        let apart = dated_rules(&["2024-02-01", "2024-07-01"]);
        let (_, warnings) = collect(|| nodes(context, &ctx(&apart, &fonts), Plane::Foreground).unwrap());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn paint_warns_for_a_note_that_left_its_side_without_a_connector() {
    let context = &Context::default();
        let mut anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 7).collect();
        anns[0].connector = model::Connector::None;
        anns[0].style.text.position.auto_edge = true;
        anns[0].style.text.dy = 0.0;
        let fonts = fonts();
        // Everything above the anchor (18.4M at y 54) is taken.
        let c = AnnotationCtx { occupied: vec![DataMark::rect(0.0, 0.0, 200.0, 50.0)], ..ctx(&anns, &fonts) };
        let (_, warnings) = collect(|| nodes(context, &c, Plane::Foreground).unwrap());
        assert_eq!(warnings.iter().map(|w| w.code).collect::<Vec<_>>(), ["WARN-ANNOTATION-NOTE-MOVED"]);
    }

    #[test]
    fn halo_auto_tests_an_area_fill_by_its_outline_not_its_box() {
    let context = &Context::default();
        let (anns, b) = over_marks(context, "FY24 goal");
        let base = b.y2 + 60.0;
        let area = |hi: Vec<(f64, f64)>| DataMark::Polygon(hi.iter().copied().chain(hi.iter().rev().map(|p| (p.0, base))).collect());
        let under = area(vec![(0.0, b.y1 - 10.0), (200.0, b.y1 - 10.0)]);
        assert!(painted_over(context, &anns, Plane::Foreground, &[under]).contains(HALOED));
        // Its box covers the text, but the fill only climbs past it far to the right.
        let ramp = area(vec![(b.x1 - 10.0, b.y2 + 10.0), (b.x2 + 600.0, b.y1 - 40.0)]);
        assert!(!painted_over(context, &anns, Plane::Foreground, &[ramp]).contains(HALOED));
    }

    #[test]
    fn a_baked_dash_is_fitted_to_the_rule_and_none_is_solid() {
    let context = &Context::default();
        let mut anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 0).collect();
        anns[0].style.rule.as_mut().unwrap().stroke.dasharray = Some("7 2".to_string());
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>", painted(context, &anns, Plane::Foreground));
        let dashed = crate::dash_probe::dashed_strokes(&svg);
        assert_eq!(dashed.len(), 1, "{svg}");
        assert!(dashed[0].length > 20.0, "{svg}");
        dashed[0].assert_fits();
        anns[0].style.rule.as_mut().unwrap().stroke.dasharray = None;
        assert!(!painted(context, &anns, Plane::Foreground).contains("stroke-dasharray"));
    }

    #[test]
    fn halo_inside_an_enclosing_rect_uses_the_rect_fill() {
    let context = &Context::default();
        let mut anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 9).collect();
        anns[0].x = Some(Anchor::Value { value: Scalar::Date("2024-06-01".into()) });
        anns[0].connector = model::Connector::None;
        let fill = anns[0].style.rect().fill.clone();
        let svg = painted(context, &anns, Plane::Foreground);
        assert_ne!(fill, "#fafafa");
        assert!(svg.contains(&format!("fill=\"{fill}\" stroke=\"{fill}\" stroke-width=\"6\"")), "{svg}");
        assert!(!svg.contains("stroke=\"#fafafa\""));
    }

    #[test]
    fn items_follow_list_order_within_a_plane() {
    let context = &Context::default();
        let mut anns = dated();
        anns.reverse();
        let svg = painted(context, &anns, Plane::Foreground);
        let goal = svg.find("FY24 goal").unwrap();
        let pricing = svg.find("Pricing change").unwrap();
        assert!(goal < pricing);
    }

    #[test]
    fn a_span_that_names_nothing_paints_no_element() {
    let context = &Context::default();
        let mut anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 5).collect();
        anns[0].x = Some(Anchor::Category { value: "West".into() });
        let fonts = fonts();
        let mut c = ctx(&anns, &fonts);
        c.x = AxisMap::Band {
            domain: vec!["East".into()],
            geometry: Band::new(1, [0.0, 200.0], 0.0, 0.0, 0.5, false),
            days: None,
            range: (0.0, 200.0),
        };
        let (res, warnings) = collect(|| nodes(context, &c, Plane::Background));
        assert!(res.unwrap().is_empty());
        assert_eq!(warnings[0].code, "WARN-ANNOTATION-NOTHING-DRAWN");
        assert_eq!(warnings[0].params["chart_id"], "rev");
    }

    #[test]
    fn a_trend_area_is_its_hi_edge_then_the_reversed_lo_edge() {
    let context = &Context::default();
        let anns: Vec<Annotation> = contract().into_iter().filter(|a| a.index == 11).collect();
        let svg = painted(context, &anns, Plane::Foreground);
        let area = svg.split("<path d=\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(area.starts_with('M') && area.ends_with('Z'));
        assert_eq!(area.matches('M').count(), 1);
        assert!(area.contains("L"));
    }

    fn margin_text() -> Vec<Annotation> {
        contract().into_iter().filter(|a| a.index == 0).collect()
    }

    #[test]
    fn margin_text_widens_the_bounds_by_exactly_its_box() {
    let context = &Context::default();
        let mut anns = margin_text();
        anns[0].y = Some(Anchor::Value { value: Scalar::Number(40_000_000.0) });
        let fonts = fonts();
        let c = ctx(&anns, &fonts);
        let b = bounds(context, &c).unwrap();
        let p = &resolve(context, &c).unwrap()[0];
        let t = p.text.as_ref().unwrap();
        // The rule sits on the plot top; its text above it is the only ink outside.
        assert_eq!(b, Bounds::new(0.0, t.y, 200.0, 0.0));
        assert!((t.y + t.h + place::GAP).abs() < 1e-9);
    }

    #[test]
    fn inside_text_does_not_widen_the_bounds() {
    let context = &Context::default();
        let mut anns = margin_text();
        anns[0].style.text.position.overlay = true;
        let fonts = fonts();
        let c = ctx(&anns, &fonts);
        let b = bounds(context, &c).unwrap();
        assert!(b.x1 >= 0.0 && b.y1 >= 0.0 && b.x2 <= 200.0 && b.y2 <= 100.0);
        assert!(bounds(context, &ctx(&[], &fonts)).is_none());
    }

    #[test]
    fn refuse_margin_ink_names_the_annotation_whose_text_leaves_the_plot() {
    let context = &Context::default();
        let mut anns = margin_text();
        anns[0].y = Some(Anchor::Value { value: Scalar::Number(40_000_000.0) });
        let fonts = fonts();
        let d = refuse_margin_ink(context, &ctx(&anns, &fonts), Reserved::default()).unwrap_err();
        assert_eq!(d.code, "ERR-ANNOTATION-MARGIN-UNSUPPORTED");
        assert_eq!((d.params["chart_id"].as_str(), d.params["index"].as_u64()), (Some("rev"), Some(0)));
        let mut inside = margin_text();
        inside[0].style.text.position.overlay = true;
        refuse_margin_ink(context, &ctx(&inside, &fonts), Reserved::default()).unwrap();
    }

    #[test]
    fn paint_surfaces_a_refusal() {
    let context = &Context::default();
        let mut anns = margin_text();
        anns[0].y = Some(Anchor::Category { value: "East".into() });
        let fonts = fonts();
        let c = ctx(&anns, &fonts);
        assert!(bounds(context, &c).is_none());
        assert_eq!(nodes(context, &c, Plane::Background).unwrap_err().code, "ERR-ANNOTATION-PAYLOAD");
    }
}
