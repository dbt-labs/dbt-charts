//! The paper tear of a torn baseline (`axis.grid.torn_baseline`, RJ Andrews' "tear up your
//! baseline"): when a value domain excludes zero, the domain end nearest the off-screen zero is
//! drawn as torn paper, so the cut cannot be read as a floor at zero. The paper's highest points
//! rest on the edge and its bites run into the plot, so a tear takes no gutter; what it decides is
//! its edge, its bites' direction, its cubics, the rung it replaces and where a gridline crossing
//! it stops.
//!
//! The one law is [`ragged`]: seeded noise at two scales, so an edge tears the same way every
//! time. [`Tear`] places it on a value axis through [`tear_cubics`]; torn outlier bars draw the
//! same paper through [`ragged_cubics`] and off-the-chart bars through [`ragged`]. Cubics are in (along, across)
//! coordinates of the edge; a vertical edge transposes them when it paints.
//!
//! Bind states the slot (`amplitude`, present only when the tear is enabled) and the domain's final
//! bounds. The family states whether it tears at all (a line chart does, an area does not; only a
//! ranged bar with numeric ends does) and which [`Law`] it draws by.

use bind::bound::{Ladder, Mark, Plane, ScaleKind, TornBaseline, ValueDomain};
pub use bind::plot::tear::{pad, torn_edge_value, widen_past, RUNG_CLEARANCE};
use scene::{Attrs, Node, PathCommand, PathData, Role};

use diagnostic::Diagnostic;

use crate::geom::Size;
use crate::plot::value_axis::{fraction, pixel};

/// Where a rule snaps: Vega's crisp half pixel (`AXIS_CRISP`).
const CRISP: f64 = 0.5;

/// How a family draws its tear; the two paths disagree, and each shape is the one
/// its family draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Law {
    /// A ranged bar: the edge sits at its exact scale position, the paper spans the plot from 0, a
    /// rung gives way when it is the edge's own value, and no gridline crosses the paper
    /// (`ValueTear` in `bar/vertical.rs`, `bar/horizontal.rs`).
    Bar(Edge),
    /// A line chart's y axis: the edge and the crossing rules snap to `round(position) + 0.5`, the
    /// paper spans the plot shifted by that half pixel, a rung gives way when its snapped rule
    /// lands on the edge's, and each x gridline stops on the paper (`line/layout.rs`).
    Line,
}

/// Which way the tear runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// Along x, the value axis being y: a vertical bar (and every line).
    Horizontal,
    /// Along y, the value axis being x: a horizontal bar.
    Vertical,
}

/// One cubic Bézier of the tear: start, two controls, end.
pub type Cubic = [(f64, f64); 4];

/// A line chart's y axis under a torn baseline: where the paper stands and how the axis' range gives way to it
/// (`line/layout.rs`: `torn_floor_side`). Under a domain the engine chose, the edge sits [`pad`] px past the
/// domain's end nearest zero, so that end draws as a rung of its own and the paper bites below it; an authored
/// domain fills the plot as written, and the paper tears on its own floor with that rung unlabeled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineTear {
    /// The index in [`Plane::y`] of the scale the tear stands on: the plot's base scale, or the panel's own.
    scale: usize,
    amplitude: f64,
    edge: f64,
    padded: Option<bool>,
    /// How far down the plot, as a share of its height, the edge stands on an unpadded range.
    down: f64,
}

impl LineTear {
    /// The tear of the base y axis of `plot` in `panel` (0 for a plot of one), `None` for a chart that does not tear: an area
    /// fills from its floor like a bar, and a domain that holds zero has a real floor. Panels that own their value scale tear
    /// each on its own domain.
    pub fn of(plot: &Plane, panel: usize) -> Option<Self> {
        let first = plot.layers().first()?;
        if !matches!(first.mark, Mark::Lines(_) | Mark::Points { .. }) {
            return None;
        }
        let baseline = plot.axis_styles().y.first()?.torn_baseline.as_ref()?;
        let scale = plot.y_scale(first, panel);
        let ScaleKind::Linear(value) = &plot.y().get(scale)?.kind else { return None };
        let domain = &value.domain;
        // A log axis has no zero to cut off, and a descending one is a rank axis: counting has no zero, and the edge nearest it
        // is the top, where a tear would float through the first rank.
        let (start, stop) = super::value_axis::direction(domain);
        if domain.scale.is_log() || start > stop {
            return None;
        }
        let bounds = domain.bounds.extent;
        let edge = torn_edge_value(bounds.lo(), bounds.hi())?;
        let padded = domain.authored.is_none().then(|| pixel(domain, edge, 1.0, 0.0) > 0.5);
        Some(Self { scale, amplitude: baseline.amplitude, edge, padded, down: pixel(domain, edge, 1.0, 0.0) })
    }

    /// The tear of a ranged bar's value axis: no range padding, and the domain end the paper stands on draws unlabeled.
    pub fn bar(plot: &Plane) -> Option<Self> {
        let baseline = of_bar(plot)?;
        let ScaleKind::Linear(value) = &plot.y().first()?.kind else { return None };
        let domain = &value.domain;
        let edge = torn_edge_value(domain.bounds.extent.lo(), domain.bounds.extent.hi())?;
        Some(Self { scale: 0, amplitude: baseline.amplitude, edge, padded: None, down: pixel(domain, edge, 1.0, 0.0) })
    }

    /// The tear of a scatter's x axis under an authored domain, which tears on its own end and leaves that rung unlabeled. An
    /// engine-chosen domain is widened past its end by [`bind::bound::PaddedAxis`] and keeps the label.
    pub fn scatter_x(plot: &Plane) -> Option<Self> {
        if !matches!(plot.layers().first()?.mark, Mark::Points { .. }) {
            return None;
        }
        let baseline = plot.axis_styles().x.torn_baseline.as_ref()?;
        let ScaleKind::Linear(value) = &plot.x().kind else { return None };
        let domain = &value.domain;
        if domain.authored.is_none() || domain.scale.is_log() {
            return None;
        }
        let edge = torn_edge_value(domain.bounds.extent.lo(), domain.bounds.extent.hi())?;
        Some(Self { scale: 0, amplitude: baseline.amplitude, edge, padded: None, down: 0.0 })
    }

    /// The tear of the y scale `scale`: the base axis tears, and so does each panel's own scale; a layer on a scale of its own
    /// has none.
    pub fn on(plot: &Plane, scale: usize) -> Option<Self> {
        if plot.panels_own_scales() { Self::of(plot, scale) } else { Self::of(plot, 0).filter(|_| scale == 0) }
    }

    /// Whether the paper stands on the plot's floor, on a plot `height` px tall.
    pub fn on_bottom(&self, height: f64) -> bool {
        match self.padded {
            Some(bottom) => bottom,
            None => torn_inward(snap(height * self.down), CRISP, height) < 0.0,
        }
    }

    /// The index in [`Plane::y`] of the scale this tear stands on.
    pub fn scale(&self) -> usize {
        self.scale
    }

    /// The paper over `domain` on a plot of `size`.
    pub fn paper(&self, domain: &ValueDomain, size: Size) -> Option<Tear> {
        Tear::padded(&TornBaseline { amplitude: self.amplitude, bar: false }, domain, Law::Line, size, self.padded)
    }

    /// The domain end whose rung goes unlabeled: the paper sits on it, so it is no floor. An engine-chosen domain pads
    /// clear of its edge and keeps the label.
    pub fn unlabeled(&self) -> Option<f64> {
        self.padded.is_none().then_some(self.edge)
    }

    /// The px the domain spans down a plot `height` px tall: the range keeps [`pad`] px off the torn side.
    pub fn span(&self, height: f64) -> f64 {
        match self.padded {
            Some(_) => height - pad(self.amplitude),
            None => height,
        }
    }

    /// How far down a plot `height` px tall `value` stands: the range keeps [`pad`] px off the torn side.
    pub fn down(&self, domain: &ValueDomain, value: f64, height: f64) -> f64 {
        match self.padded {
            Some(bottom) => {
                let paper = pad(self.amplitude);
                if bottom { pixel(domain, value, height - paper, 0.0) } else { pixel(domain, value, height, paper) }
            }
            None => pixel(domain, value, height, 0.0),
        }
    }
}

/// `down` of a line chart's y axis: the padded range under a tear, else the plain one.
pub fn down(tear: Option<&LineTear>, domain: &ValueDomain, value: f64, height: f64) -> f64 {
    match tear {
        Some(tear) => tear.down(domain, value, height),
        None => pixel(domain, value, height, 0.0),
    }
}

/// The px a line chart's y axis spans down a plot `height` px tall: the padded range under a tear, else the whole height.
pub fn span(tear: Option<&LineTear>, height: f64) -> f64 {
    tear.map_or(height, |tear| tear.span(height))
}

/// A value axis's tear over a plot.
#[derive(Debug, Clone, PartialEq)]
pub struct Tear {
    value: f64,
    crisp: bool,
    edge: Edge,
    across: f64,
    /// Where the paper's highest points rest, across the plot.
    at: f64,
    /// The bites run down the across axis (+1) or up it (-1).
    inward: f64,
    cubics: Vec<Cubic>,
}

impl Tear {
    /// The tear of `domain` on a plot of `plot`, `None` when the domain holds zero and its axis has
    /// a real floor.
    pub fn new(baseline: &TornBaseline, domain: &ValueDomain, law: Law, plot: Size) -> Option<Self> {
        Self::padded(baseline, domain, law, plot, None)
    }

    /// [`Tear::new`] under a line chart's padded range: `padded` is whether the paper stands on the plot's floor
    /// ([`LineTear::paper`]), `None` for a range that fills the plot.
    fn padded(baseline: &TornBaseline, domain: &ValueDomain, law: Law, plot: Size, padded: Option<bool>) -> Option<Self> {
        let shape = match law {
            Law::Bar(edge) => (edge, false),
            Law::Line => (Edge::Horizontal, true),
        };
        Self::on(baseline, domain, shape, plot, padded)
    }

    fn on(baseline: &TornBaseline, domain: &ValueDomain, (edge, crisp): (Edge, bool), plot: Size, padded: Option<bool>) -> Option<Self> {
        let bounds = domain.bounds.extent;
        let value = torn_edge_value(bounds.lo(), bounds.hi())?;
        let (along, across) = match edge {
            Edge::Horizontal => (plot.width, plot.height),
            Edge::Vertical => (plot.height, plot.width),
        };
        let position = match (edge, padded) {
            (Edge::Horizontal, Some(bottom)) => if bottom { across } else { 0.0 },
            (Edge::Horizontal, None) => pixel(domain, value, across, 0.0),
            (Edge::Vertical, Some(far)) if crisp => if far { across } else { 0.0 },
            (Edge::Vertical, _) => pixel(domain, value, 0.0, across),
        };
        let (origin, at) = if crisp { (CRISP, snap(position)) } else { (0.0, position) };
        let inward = torn_inward(at, origin, across);
        let cubics = tear_cubics(baseline.amplitude, (origin, along + origin), at, inward, value);
        Some(Self { value, crisp, edge, across, at, inward, cubics })
    }

    /// The tear as an annotation reads it: in the plot's own frame, which a crisp-offset tear is drawn half a pixel off.
    pub fn for_annotation(&self) -> crate::plot::annotation::Tear {
        let shift = if self.crisp { CRISP } else { 0.0 };
        crate::plot::annotation::Tear { cubics: self.cubics.iter().map(|cubic| cubic.map(|(along, across)| (along - shift, across - shift))).collect(), inward: self.inward }
    }

    /// The tear as a path in the plot's coordinates.
    pub fn path(&self) -> PathData {
        torn_path(&self.cubics, self.edge == Edge::Vertical)
    }

    /// Whether the rung `value`, which the axis puts `position` px along it, gives way to the tear
    /// instead of drawing its gridline.
    pub fn replaces(&self, value: f64, position: f64) -> bool {
        if self.crisp {
            (snap(position) - self.at).abs() < 0.5
        } else {
            value == self.value
        }
    }

    /// The span across the plot that a gridline running across a line's edge at `along` keeps: it
    /// stops on the paper at its own x instead of poking through it. The span is (start, end) in
    /// the across axis, from the far side of the plot onto the paper. `None` for a bar, which draws
    /// no such gridline.
    pub fn crossing(&self, along: f64) -> Option<(f64, f64)> {
        self.clip(along, (CRISP, CRISP + self.across))
    }

    /// `span`, the stretch across the plot a rule at `along` covers, with its torn end moved onto the paper. `None` for a bar.
    pub fn clip(&self, along: f64, (start, end): (f64, f64)) -> Option<(f64, f64)> {
        if !self.crisp {
            return None;
        }
        let paper = torn_across_at(&self.cubics, along);
        Some(if self.inward < 0.0 { (start, paper) } else { (paper, end) })
    }

    /// A scatter's tear on each axis where both tear: each stops at the other's paper, so neither overshoots into paper the
    /// other has torn away. `other` rests on the plot's other axis; the tears' own cubics, uncut, are what each is cut against.
    pub fn cut_by(&self, other: &Tear) -> Tear {
        let paper = torn_across_at(&other.cubics, self.at);
        let (first, last) = (self.cubics[0][0].0, self.cubics[self.cubics.len() - 1][3].0);
        let (from, to) = if other.inward > 0.0 { (paper, last) } else { (first, paper) };
        Tear { cubics: torn_slice(&self.cubics, from, to, 0.0), ..self.clone() }
    }

    /// A scatter's x axis torn over a plot of `plot`: `domain` is the fitted one, and `padded` is whether the paper stands on
    /// the plot's right edge past an engine-chosen domain (`None` under an authored one, which tears on its own end).
    pub fn scatter_x(baseline: &TornBaseline, domain: &ValueDomain, padded: Option<bool>, plot: Size) -> Option<Self> {
        Self::on(baseline, domain, (Edge::Vertical, true), plot, padded)
    }
}

/// The paper of a scatter's x axis over a plot of `size`, `None` where it does not tear: the domain holds zero, or the axis is
/// a log or a category axis.
pub fn scatter_x(plot: &Plane, size: Size) -> Result<Option<Tear>, Diagnostic> {
    let context = plot.context();
    if !matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Points { .. })) {
        return Ok(None);
    }
    let Some(baseline) = plot.axis_styles().x.torn_baseline.as_ref() else { return Ok(None) };
    let (fitted, padded) = match &plot.x().kind {
        ScaleKind::Linear(value) if value.domain.authored.is_some() => (value.domain.clone(), None),
        ScaleKind::Padded(padded) => {
            let fitted = padded.fitted_at(context, size.width)?;
            let bounds = fitted.bounds.extent;
            let far = torn_edge_value(bounds.lo(), bounds.hi()).is_some_and(|edge| fraction(&fitted, edge) >= 0.5);
            (fitted, Some(far))
        }
        _ => return Ok(None),
    };
    Ok(if fitted.scale.is_log() { None } else { Tear::scatter_x(baseline, &fitted, padded, size) })
}

/// The tear a ranged bar's value axis draws, `None` where it states none.
pub(crate) fn of_bar(plot: &Plane) -> Option<&TornBaseline> {
    let baseline = plot.axis_styles().y.first()?.torn_baseline.as_ref().filter(|baseline| baseline.bar)?;
    // A date span's value axis is a time scale, which is never torn, though the engine draws it
    // over day numbers.
    let dates = matches!(&plot.y().first()?.kind, ScaleKind::Linear(value) if matches!(value.domain.ladder, Ladder::Dates { .. }));
    (!dates).then_some(baseline)
}

/// A position on the half pixel a crisp one-pixel stroke stands on.
pub(super) fn snap(position: f64) -> f64 {
    position.round() + CRISP
}

/// The tear of a torn baseline over `along`, resting on `edge` and biting `inward` at most
/// `amplitude` px, seeded by the torn edge's `value` so a chart tears the same way every time.
pub fn tear_cubics(amplitude: f64, along: (f64, f64), edge: f64, inward: f64, value: f64) -> Vec<Cubic> {
    ragged_to(along, edge, inward, amplitude, value.to_bits())
}

/// The torn baseline's stroke: the tear replacing a gridline.
pub fn torn_node(cubics: &[Cubic], vertical: bool, ink: &str, width: f64) -> Node {
    Node::path(
        Role::Grid,
        torn_path(cubics, vertical),
        Attrs::new().set("class", "torn-baseline").set("fill", "none").set("stroke", ink).num("stroke-width", width),
    )
}

/// Whether a tick's `value` is the torn `edge`, up to float noise.
pub fn same_value(value: f64, edge: f64) -> bool {
    (value - edge).abs() <= 1e-9 * edge.abs().max(1.0)
}

/// A torn edge across `along` as (along, across) points: paper torn at two scales, a slow wander
/// and fine fibers, sized to `thickness` (the torn bar's), its highest points on `edge` and its
/// bites running `inward` (+1 toward larger across, -1 toward smaller). `seed` makes the same edge
/// tear the same way every time.
pub fn ragged(along: (f64, f64), edge: f64, inward: f64, thickness: f64, seed: u64) -> Vec<(f64, f64)> {
    let wander = (thickness / 16.0).clamp(1.5, 5.0) * RAGGED_DEPTH;
    let fiber = (thickness / 40.0).clamp(0.6, 2.2) * RAGGED_DEPTH;
    let step = (thickness / 28.0).clamp(1.2, 3.5);
    let mut noise = Noise(seed);
    let mut drift = 0.2 + 0.6 * noise.next();
    let dip = |noise: &mut Noise, drift: f64| wander * drift + fiber * noise.next();
    let mut edge_pts = vec![(along.0, dip(&mut noise, drift))];
    let mut at = along.0 + step * (0.5 + 0.9 * noise.next());
    while at < along.1 {
        drift = (drift + 0.36 * noise.next() - 0.18).clamp(0.0, 1.0);
        edge_pts.push((at, dip(&mut noise, drift)));
        at += step * (0.5 + 0.9 * noise.next());
    }
    edge_pts.push((along.1, dip(&mut noise, drift)));
    let high = edge_pts.iter().map(|p| p.1).fold(f64::MAX, f64::min);
    edge_pts.into_iter().map(|(a, d)| (a, edge + inward * (d - high))).collect()
}

/// `ragged`'s edge as straight cubics, for what slices and fills cubics.
pub fn ragged_cubics(along: (f64, f64), edge: f64, inward: f64, thickness: f64, seed: u64) -> Vec<Cubic> {
    straight(&ragged(along, edge, inward, thickness, seed))
}

/// A torn edge across `along` with bites shaped like `WIDE_PAPER`'s, scaled so the deepest is `depth`.
pub fn ragged_to(along: (f64, f64), edge: f64, inward: f64, depth: f64, seed: u64) -> Vec<Cubic> {
    let dips = ragged(along, 0.0, 1.0, WIDE_PAPER, seed);
    let deepest = dips.iter().map(|p| p.1).fold(0.0, f64::max);
    straight(&dips.into_iter().map(|(a, d)| (a, edge + inward * d * depth / deepest)).collect::<Vec<_>>())
}

/// A bar thickness at which every grain of `ragged` sits at its cap: the widest torn bar's paper.
const WIDE_PAPER: f64 = 98.0;

fn straight(points: &[(f64, f64)]) -> Vec<Cubic> {
    points
        .windows(2)
        .map(|w| {
            let ((a0, c0), (a1, c1)) = (w[0], w[1]);
            [
                (a0, c0),
                (a0 + (a1 - a0) / 3.0, c0 + (c1 - c0) / 3.0),
                (a0 + 2.0 * (a1 - a0) / 3.0, c0 + 2.0 * (c1 - c0) / 3.0),
                (a1, c1),
            ]
        })
        .collect()
}

/// How deep a ragged tear bites, as a multiple of its natural depth.
const RAGGED_DEPTH: f64 = 1.8;

/// splitmix64: a seeded stream of numbers in [0, 1).
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// `cubics` as a path; a vertical edge transposes them.
pub fn torn_path(cubics: &[Cubic], vertical: bool) -> PathData {
    let at = |(along, across): (f64, f64)| if vertical { (across, along) } else { (along, across) };
    let (x0, y0) = at(cubics[0][0]);
    let mut commands = vec![PathCommand::M(x0, y0)];
    for [_, c1, c2, b] in cubics {
        let ((c1x, c1y), (c2x, c2y), (bx, by)) = (at(*c1), at(*c2), at(*b));
        commands.push(PathCommand::C(c1x, c1y, c2x, c2y, bx, by));
    }
    PathData(commands)
}

/// The closed fill between the tear and the straight edge at `far` (in the tear's across
/// coordinate): the bar or cap whose one edge is torn.
pub fn torn_fill(cubics: &[Cubic], far: f64, vertical: bool) -> PathData {
    let at = |(along, across): (f64, f64)| if vertical { (across, along) } else { (along, across) };
    let mut commands = torn_path(cubics, vertical).0;
    let (ex, ey) = at((cubics[cubics.len() - 1][3].0, far));
    let (sx, sy) = at((cubics[0][0].0, far));
    commands.extend([PathCommand::L(ex, ey), PathCommand::L(sx, sy), PathCommand::Z]);
    PathData(commands)
}

/// Which way the bites run from an edge at `edge` on a span of `extent` starting at `start`:
/// toward the middle, `-1` (down the axis' pixel coordinate) from the far half, `+1` from the near
/// one.
pub fn torn_inward(edge: f64, start: f64, extent: f64) -> f64 {
    if edge > start + extent / 2.0 {
        -1.0
    } else {
        1.0
    }
}

/// The parameter at which a cubic whose x is monotone reaches `x`, by bisection.
fn param_at(c: &Cubic, x: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if point(c, mid).0 < x {
            lo = mid
        } else {
            hi = mid
        }
    }
    (lo + hi) / 2.0
}

fn point(c: &Cubic, t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let f = |p: fn(&(f64, f64)) -> f64| {
        u * u * u * p(&c[0]) + 3.0 * u * u * t * p(&c[1]) + 3.0 * u * t * t * p(&c[2]) + t * t * t * p(&c[3])
    };
    (f(|p| p.0), f(|p| p.1))
}

/// `c` split at `t` (de Casteljau): the part before and the part after.
fn split(c: &Cubic, t: f64) -> (Cubic, Cubic) {
    let lerp = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let (p01, p12, p23) = (lerp(c[0], c[1]), lerp(c[1], c[2]), lerp(c[2], c[3]));
    let (p012, p123) = (lerp(p01, p12), lerp(p12, p23));
    let mid = lerp(p012, p123);
    ([c[0], p01, p012, mid], [mid, p123, p23, c[3]])
}

/// The tear's across-coordinate at `x` along it (clamped to its span). Each cubic's x is monotone,
/// so bisect the parameter.
pub fn torn_across_at(cubics: &[Cubic], x: f64) -> f64 {
    let first = cubics[0][0].0;
    let x = x.max(first).min(cubics[cubics.len() - 1][3].0);
    let c = cubics.iter().find(|c| x <= c[3].0).expect("x is clamped to the last cubic's end");
    point(c, param_at(c, x)).1
}

/// The stretch of the tear from `x1` to `x2`, moved `by` across: a bar's or a cap's share of a
/// tear across the plot.
pub fn torn_slice(cubics: &[Cubic], x1: f64, x2: f64, by: f64) -> Vec<Cubic> {
    cubics
        .iter()
        .filter(|c| c[3].0 > x1 && c[0].0 < x2)
        .map(|c| {
            let mut c = if c[0].0 < x1 { split(c, param_at(c, x1)).1 } else { *c };
            if c[3].0 > x2 {
                c = split(&c, param_at(&c, x2)).0;
            }
            (c[0].0, c[3].0) = (c[0].0.max(x1), c[3].0.min(x2));
            c.map(|(along, across)| (along, across + by))
        })
        .collect()
}
