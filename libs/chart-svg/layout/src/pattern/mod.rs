//! Pattern fills: a [`Paint`] is a flat color or a pattern tile, and a [`PatternPlan`] hands
//! one out per series slot or ramp step and collects the tiles a chart drew into its `<defs>`.
//!
//! Tiles are `userSpaceOnUse`, sized in multiples of 4 px, and never carry an
//! `objectBoundingBox`, so the period stays integral at the device scales a chart is shown at.
//! The see-through fills crossing areas take ([`library::Crossing`]) share one grid anchored at the plot's origin.
//! A mark that holds a value label on a tile of dots takes a copy of its tile shifted by a
//! `patternTransform` translate ([`PatternPlan::phased`]).

pub mod constants;
pub mod library;

#[cfg(test)]
use d3rs::color::rgb_to_linear;
use dbt_charts_color::{parse_css_color, rgb01_to_hex};
use constants::{PATTERN_FULL_TILE_MIN_PX, PATTERN_THREE_QUARTER_TILE_MIN_PX};
use library::{Library, Mark, Tile};
use scene::{Attrs, Bounds, Node, PathData, Role, Shape, Transform};
use bind::bound::PatternAt;
use bind::pattern::{Ground, ResolvedPattern};
use board_model::palette::PatternKind;
use diagnostic::{codes, Diagnostic};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use crate::plot::annotation::geometry::{distance_to_edge, inside};
use crate::plot::placement::segment_box_distance;

/// A mark with fewer repeats than this across its short side draws a flat tint instead.
const MIN_REPEATS: f64 = 1.25;
/// The contrast a motif keeps against a ground that is not the chart background (WCAG's floor
/// for graphics), below which the motif is redrawn in the nearer light or dark of its own hue.
const PATTERN_INK_MIN_CONTRAST: f64 = 3.0;
/// Width of the outline every patterned mark carries, in the ink color.
pub const OUTLINE_W: f64 = 1.0;
/// The ink line a patterned mark draws where it meets a neighbor, unless its pattern sets
/// `edge_width`: the line two touching segments or bands share, and a wedge's line beside its gap.
pub const STACK_EDGE_W: f64 = 1.5;

/// How a mark is filled: its plain color, or a pattern.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Color(String),
    Pattern(PatternPaint),
    /// A bar or area the theme draws as the canvas under a [`OUTLINE_W`] outline in `ink`, the open step of the pattern ladder.
    Hollow { canvas: String, ink: String },
}

/// What a value label drawn over a mark takes, by what fills the mark.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum LabelOn {
    /// A plain color: the text is whichever of the canvas and the ink contrasts more with it.
    #[default]
    Color,
    /// Solid ink: whichever of the canvas and the text ink contrasts more with it.
    Ink,
    /// Open fill: whichever of the canvas and the text ink contrasts more with it.
    Canvas,
    /// A tile cut out of ink: the more contrasting of the canvas and the text ink, on a rectangle of the tile's ink.
    DarkPattern { ground: String },
    /// A tile of `ink` on the canvas: a value is the text ink and a series' name that ink, on a canvas-colored rectangle.
    LightPattern { ink: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatternPaint {
    /// The tile; none for a ladder's solid and open fills, which are flat colors.
    tile: Option<TileRef>,
    /// The color a mark too small for the tile draws: a tint matched to the tile's rendered L*,
    /// or on a ladder the flat ink or canvas of the step.
    flat: String,
    /// A ladder's fill: its tile is cut from each bar's own center line and base.
    ladder: bool,
    /// A flat fill (a ladder's solid or open): nothing to repeat, so a small mark is no fallback.
    flat_fill: bool,
    /// Ink-heavy: solid ink, or a tile cut out of an ink bed.
    ink_heavy: bool,
    /// The outline color: the pattern color, or on an `inverse` ground the ink that is the ground.
    ink: String,
    /// The id of the pattern a legend key paints with: the tile at key scale under an ink outline.
    key: String,
    /// Whether the axis names what the pattern marks, so a flat tint still reads.
    named_by_axis: bool,
    /// The series slot or ramp step this paint belongs to, the identity a fallback collision
    /// is counted between.
    series: usize,
    /// What a value label over this fill takes.
    label: LabelOn,
    /// The width of the ink line the mark shares with a neighbor.
    edge_w: f64,
    /// The pattern sets its edge width: a straight edge draws on whole device pixels ([`MarkPaint::crisp`]).
    crisp: bool,
    fallbacks: Rc<Fallbacks>,
}

impl PatternPaint {
    /// The tile a mark whose short side is `short_side` px draws: none below [`MIN_REPEATS`] repeats, but a ladder's tile, which
    /// the mark clips at its edges rather than paint a flat tint no other step tells apart.
    fn tile_at(&self, short_side: f64) -> Option<&TileRef> {
        self.tile.as_ref().filter(|tile| short_side > 0.0 && (self.ladder || short_side / tile.spacing >= MIN_REPEATS))
    }
}

/// A pattern tile a paint fills with.
#[derive(Clone, Debug, PartialEq)]
struct TileRef {
    /// The tile's id.
    id: String,
    /// The tile's spacing in px, the unit repeats are counted in.
    spacing: f64,
    /// Where the tile's dots fall, for a tile of dots alone.
    lattice: Option<Lattice>,
}

/// A dot's shape about its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DotShape {
    Circle(f64),
    Square(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub center: (f64, f64),
    pub shape: DotShape,
}

impl Dot {
    /// Half the dot's extent along either axis.
    pub fn half(&self) -> f64 {
        match self.shape {
            DotShape::Circle(r) => r,
            DotShape::Square(side) => side / 2.0,
        }
    }
}

/// A shape that clears the dots it touches.
#[derive(Clone, Debug, PartialEq)]
pub enum Clearance {
    Box(Bounds),
    /// A segment `width` wide with round ends: a line's stroke.
    Capsule { from: (f64, f64), to: (f64, f64), width: f64 },
    Polygon(Vec<(f64, f64)>),
}

/// The dots of a tile that repeats every `tile` px, each placed from the tile's origin.
#[derive(Clone, Debug, PartialEq)]
pub struct Lattice {
    pub tile: (f64, f64),
    pub dots: Vec<Dot>,
}

/// Two shapes that meet within this many px touch, so a grazing edge counts.
const TOUCH_EPS: f64 = 1e-9;

impl Dot {
    fn extent(&self) -> Bounds {
        let h = self.half();
        Bounds { x1: self.center.0 - h, y1: self.center.1 - h, x2: self.center.0 + h, y2: self.center.1 + h }
    }

    /// Whether `clear` reaches this dot, a grazing edge included.
    fn touched_by(&self, clear: &Clearance) -> bool {
        let (c, extent) = (self.center, self.extent());
        let reach = |distance_to_center: f64, distance_to_square: f64, slack: f64| match self.shape {
            DotShape::Circle(r) => distance_to_center <= r + slack + TOUCH_EPS,
            DotShape::Square(_) => distance_to_square <= slack + TOUCH_EPS,
        };
        match clear {
            Clearance::Box(b) => reach(segment_box_distance(c, c, &(*b).into()), (b.x1 - extent.x2).max(extent.x1 - b.x2).max(0.0).hypot((b.y1 - extent.y2).max(extent.y1 - b.y2).max(0.0)), 0.0),
            Clearance::Capsule { from, to, width } => reach(distance_to_edge(c, *from, *to), segment_box_distance(*from, *to, &extent.into()), width / 2.0),
            Clearance::Polygon(points) => {
                let edges = || points.iter().enumerate().map(|(i, &from)| (from, points[(i + 1) % points.len()]));
                if inside(points, c) {
                    return true;
                }
                reach(edges().map(|(a, b)| distance_to_edge(c, a, b)).fold(f64::INFINITY, f64::min), edges().map(|(a, b)| segment_box_distance(a, b, &extent.into())).fold(f64::INFINITY, f64::min), 0.0)
            }
        }
    }
}

impl Lattice {
    /// The lattice of `tile`'s dots, where every mark is a circle; `None` for a tile with any other mark. A dot a tile draws
    /// on its edge and again on the far one is one dot.
    pub(crate) fn of(tile: &Tile) -> Option<Lattice> {
        let mut dots: Vec<Dot> = Vec::new();
        for mark in &tile.marks {
            let Mark::Circles { circles, r } = mark else { return None };
            for &[x, y] in circles {
                let center = (x.rem_euclid(tile.width), y.rem_euclid(tile.height));
                let seen = |dot: &Dot| (dot.center.0 - center.0).abs().min(tile.width - (dot.center.0 - center.0).abs()) < 1e-6 && (dot.center.1 - center.1).abs().min(tile.height - (dot.center.1 - center.1).abs()) < 1e-6;
                if !dots.iter().any(seen) {
                    dots.push(Dot { center, shape: DotShape::Circle(*r) });
                }
            }
        }
        (!dots.is_empty()).then_some(Lattice { tile: (tile.width, tile.height), dots })
    }

    /// The dots, laid out from `origin`, whose extent meets `region` and that any of `clear` touches: the ones to remove whole.
    pub fn touched(&self, origin: (f64, f64), region: &Bounds, clear: &[Clearance]) -> Vec<Dot> {
        let mut found = Vec::new();
        for dot in &self.dots {
            let h = dot.half();
            let (kx, ky) = (
                ((region.x1 - h - origin.0 - dot.center.0) / self.tile.0).ceil() as i64..=((region.x2 + h - origin.0 - dot.center.0) / self.tile.0).floor() as i64,
                ((region.y1 - h - origin.1 - dot.center.1) / self.tile.1).ceil() as i64..=((region.y2 + h - origin.1 - dot.center.1) / self.tile.1).floor() as i64,
            );
            for i in kx {
                for j in ky.clone() {
                    let placed = Dot { center: (origin.0 + dot.center.0 + i as f64 * self.tile.0, origin.1 + dot.center.1 + j as f64 * self.tile.1), shape: dot.shape };
                    if clear.iter().any(|shape| placed.touched_by(shape)) {
                        found.push(placed);
                    }
                }
            }
        }
        found
    }
}

/// The tile of dots a mark is filled with, laid from `origin` in the plane the mark is drawn in.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiling {
    pub id: String,
    pub lattice: Lattice,
    pub origin: (f64, f64),
}

impl Lattice {
    /// The whole-pixel shift of this tiling, laid from `origin`, that centers `ink` in the opening a knockout of `rect` leaves
    /// on `mark`, and the dots it removes: every dot `rect` touches, whole. A `fixed` shift is taken as it is.
    pub fn seat(&self, origin: (f64, f64), rect: &Bounds, mark: &Bounds, ink: &Bounds, fixed: Option<(f64, f64)>) -> ((f64, f64), Vec<Dot>) {
        let near = Bounds { x1: (rect.x1 - self.tile.0).max(mark.x1), y1: (rect.y1 - self.tile.1).max(mark.y1), x2: (rect.x2 + self.tile.0).min(mark.x2), y2: (rect.y2 + self.tile.1).min(mark.y2) };
        let at = |shift: (f64, f64)| {
            let laid = (origin.0 + shift.0, origin.1 + shift.1);
            let dots = self.touched(laid, rect, &[Clearance::Box(*rect)]);
            let gone = |dot: &Dot| dots.iter().any(|d| d.center == dot.center);
            let standing: Vec<Dot> = self.touched(laid, &near, &[Clearance::Box(near)]).into_iter().filter(|dot| !gone(dot)).collect();
            let rows = |d: &&Dot| d.center.1 + d.half() > ink.y1 && d.center.1 - d.half() < ink.y2;
            let cols = |d: &&Dot| d.center.0 + d.half() > ink.x1 && d.center.0 - d.half() < ink.x2;
            let left = standing.iter().filter(rows).filter(|d| d.center.0 < ink.x1).map(|d| d.center.0 + d.half()).fold(mark.x1, f64::max);
            let right = standing.iter().filter(rows).filter(|d| d.center.0 > ink.x2).map(|d| d.center.0 - d.half()).fold(mark.x2, f64::min);
            let top = standing.iter().filter(cols).filter(|d| d.center.1 < ink.y1).map(|d| d.center.1 + d.half()).fold(mark.y1, f64::max);
            let bottom = standing.iter().filter(cols).filter(|d| d.center.1 > ink.y2).map(|d| d.center.1 - d.half()).fold(mark.y2, f64::min);
            let off = (((ink.x1 - left) - (right - ink.x2)).abs(), ((ink.y1 - top) - (bottom - ink.y2)).abs());
            (shift, dots, off)
        };
        if let Some(shift) = fixed {
            let (shift, dots, _) = at(shift);
            return (shift, dots);
        }
        let steps = |size: f64| (0..size.ceil() as usize).map(|i| i as f64);
        let tried: Vec<_> = steps(self.tile.0).flat_map(|dx| steps(self.tile.1).map(move |dy| (dx, dy))).map(at).collect();
        let lopsided = |(x, y): (f64, f64)| x + y;
        let centered = |(x, y): (f64, f64)| x <= 1.0 && y <= 1.0;
        let pick = if tried.iter().any(|t| centered(t.2)) {
            tried.into_iter().filter(|t| centered(t.2)).min_by(|a, b| a.1.len().cmp(&b.1.len()).then(lopsided(a.2).total_cmp(&lopsided(b.2))))
        } else {
            tried.into_iter().min_by(|a, b| lopsided(a.2).total_cmp(&lopsided(b.2)).then(a.1.len().cmp(&b.1.len())))
        };
        let (shift, dots, _) = pick.expect("a lattice tries at least one shift");
        (shift, dots)
    }
}

/// The marks of one chart that drew a flat tint in place of their tile.
#[derive(Debug, Default, PartialEq)]
struct Fallbacks {
    marks: Cell<usize>,
    /// The (tint, outline) each unnamed fallback drew and the series that drew it.
    drawn: RefCell<HashMap<(String, String), BTreeSet<usize>>>,
}

impl Fallbacks {
    /// Whether two different series fell back to the same tint and outline, so the chart can no
    /// longer tell them apart. A series the axis names does not count.
    fn collide(&self) -> bool {
        self.drawn.borrow().values().any(|series| series.len() > 1)
    }

    fn reset(&self) {
        self.marks.set(0);
        self.drawn.borrow_mut().clear();
    }
}

/// What a mark draws with: the fill and stroke to hand its shape.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkPaint {
    pub fill: String,
    pub stroke: String,
    pub stroke_w: f64,
    /// A pattern's outline color.
    pub ink: Option<String>,
    /// The legend key's pattern, on a mark too thin for its tile: what a tooltip swatch draws.
    pub key: Option<String>,
    /// The fill is ink-heavy (see [`PatternPaint`]).
    pub ink_heavy: bool,
    /// The fill is a ladder tile, to be cut from the mark's own center line and base.
    pub anchored: bool,
    /// What a value label over the mark takes; a mark drawn in a flat tint in place of its tile
    /// keeps the plain-color rule.
    pub label_on: LabelOn,
    /// The width of a patterned mark's ink line where it meets a neighbor ([`Self::seam`]).
    pub edge_w: f64,
    /// A straight-edged mark draws `shape-rendering: crispEdges`, so its ink line fills whole device pixels wherever the
    /// plot sits; an arc never does.
    pub crisp: bool,
}

fn cut_at(anchored: bool, (x, y): (f64, f64)) -> (f64, f64) {
    if anchored { (x.round(), y.round()) } else { (0.0, 0.0) }
}

impl MarkPaint {
    /// The point `(x, y)`, in whole pixels, a ladder tile is cut from: a bar's center line and
    /// its base, so equal bars cut the pattern the same way. Any other fill keeps the chart's
    /// one sheet of tile, which is the origin.
    pub fn anchor(&self, x: f64, y: f64) -> (f64, f64) {
        cut_at(self.anchored, (x, y))
    }

    /// The line a mark shares with its neighbors, as (color, width): a patterned mark strokes its
    /// ink [`Self::edge_w`] wide, centered on the shape's edge, solid or inverse included; any other
    /// mark draws its own stroke.
    pub fn seam(&self) -> (&str, f64) {
        match &self.ink {
            None => (&self.stroke, self.stroke_w),
            Some(_) => (&self.stroke, self.edge_w),
        }
    }
}

impl Paint {
    /// This paint for a mark whose pattern the axis names (a single-series bar), where a flat
    /// tint still reads.
    pub fn named_by_axis(self) -> Self {
        match self {
            Paint::Pattern(pattern) => Paint::Pattern(PatternPaint { named_by_axis: true, ..pattern }),
            color => color,
        }
    }

    /// This paint as series `series`'s: the identity fallback collisions are counted between.
    fn in_series(self, series: usize) -> Self {
        match self {
            Paint::Pattern(pattern) => Paint::Pattern(PatternPaint { series, ..pattern }),
            color => color,
        }
    }

    /// The plain color: a color's own, a pattern's flat tint.
    pub fn color(&self) -> &str {
        match self {
            Paint::Color(color) => color,
            Paint::Pattern(pattern) => &pattern.flat,
            Paint::Hollow { ink, .. } => ink,
        }
    }

    /// The ink a mark in this paint is read by: a color's own, a pattern's ink. Unlike
    /// [`Self::for_mark`] it counts no fallback.
    pub fn ink(&self) -> &str {
        match self {
            Paint::Color(color) => color,
            Paint::Pattern(pattern) => &pattern.ink,
            Paint::Hollow { ink, .. } => ink,
        }
    }

    /// What a value label over this fill takes.
    pub fn label_on(&self) -> LabelOn {
        match self {
            Paint::Color(_) => LabelOn::Color,
            Paint::Pattern(pattern) => pattern.label.clone(),
            Paint::Hollow { .. } => LabelOn::Canvas,
        }
    }

    /// The plain color, owned.
    pub fn into_color(self) -> String {
        match self {
            Paint::Color(color) => color,
            Paint::Pattern(pattern) => pattern.flat,
            Paint::Hollow { ink, .. } => ink,
        }
    }

    /// The paint of a mark whose short side is `short_side` px. A color keeps `stroke` and
    /// `stroke_w`; a pattern takes a 1 px outline in its ink, and below [`MIN_REPEATS`]
    /// repeats across the short side draws its flat tint in place of the tile.
    pub fn for_mark(&self, short_side: f64, stroke: &str, stroke_w: f64) -> MarkPaint {
        match self {
            Paint::Color(color) => MarkPaint { fill: color.clone(), stroke: stroke.to_string(), stroke_w, ink: None, key: None, ink_heavy: false, anchored: false, label_on: LabelOn::Color, edge_w: stroke_w, crisp: false },
            Paint::Hollow { canvas, ink } => MarkPaint { fill: canvas.clone(), stroke: ink.clone(), stroke_w: OUTLINE_W, ink: Some(ink.clone()), key: None, ink_heavy: false, anchored: false, label_on: LabelOn::Canvas, edge_w: OUTLINE_W, crisp: false },
            Paint::Pattern(pattern) => {
                let tiled = pattern.tile_at(short_side);
                let fill = if let Some(tile) = tiled {
                    format!("url(#{})", tile.id)
                } else if short_side <= 0.0 || pattern.flat_fill {
                    // A zero-size mark draws nothing, so it cannot be mistaken for another series;
                    // a flat fill has no tile to fall back from.
                    pattern.flat.clone()
                } else {
                    pattern.fallbacks.marks.set(pattern.fallbacks.marks.get() + 1);
                    if !pattern.named_by_axis {
                        pattern.fallbacks.drawn.borrow_mut().entry((pattern.flat.clone(), pattern.ink.clone())).or_default().insert(pattern.series);
                    }
                    pattern.flat.clone()
                };
                let label_on = self.label_on_mark(short_side);
                let key = (tiled.is_none() && pattern.tile.is_some() && short_side > 0.0).then(|| pattern.key.clone());
                MarkPaint { key, fill, stroke: pattern.ink.clone(), stroke_w: OUTLINE_W, ink: Some(pattern.ink.clone()), ink_heavy: pattern.ink_heavy, anchored: tiled.is_some() && pattern.ladder, label_on, edge_w: pattern.edge_w, crisp: pattern.crisp }
            }
        }
    }

    /// The tile of dots a mark whose short side is `short_side` px draws, laid on the plane the mark is drawn in: a ladder's tile
    /// is cut from the mark's `anchor` ([`MarkPaint::anchor`]), any other from the origin. `None` for a fill that is not a tile of dots.
    pub fn tiling(&self, short_side: f64, anchor: (f64, f64)) -> Option<Tiling> {
        let Paint::Pattern(pattern) = self else { return None };
        let tile = pattern.tile_at(short_side)?;
        Some(Tiling { id: tile.id.clone(), lattice: tile.lattice.clone()?, origin: cut_at(pattern.ladder, anchor) })
    }

    /// The ground a label on a mark whose short side is `short_side` px reads against, without
    /// counting the mark as a fallback as [`Self::for_mark`] does.
    pub fn label_on_mark(&self, short_side: f64) -> LabelOn {
        match self {
            Paint::Pattern(pattern) if pattern.tile_at(short_side).is_none() && !pattern.flat_fill => LabelOn::Color,
            _ => self.label_on(),
        }
    }

    /// The paint of a legend swatch. A pattern's is its key, which draws the tile
    /// with its own ink outline.
    pub fn swatch(&self, stroke: &str, stroke_w: f64) -> MarkPaint {
        match self {
            Paint::Color(_) | Paint::Hollow { .. } => self.for_mark(f64::INFINITY, stroke, stroke_w),
            Paint::Pattern(pattern) => MarkPaint { fill: format!("url(#{})", pattern.key), stroke: pattern.ink.clone(), stroke_w: OUTLINE_W, ink: Some(pattern.ink.clone()), key: None, ink_heavy: pattern.ink_heavy, anchored: false, label_on: LabelOn::Color, edge_w: pattern.edge_w, crisp: pattern.crisp },
        }
    }
}

/// Which of a ladder step's three tiles a chart draws: one size for the whole chart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TileSize {
    #[default]
    Full,
    ThreeQuarter,
    Half,
}

impl TileSize {
    /// The size for bars `thickness` px thick: the full tile from [`PATTERN_FULL_TILE_MIN_PX`],
    /// three quarters from [`PATTERN_THREE_QUARTER_TILE_MIN_PX`], half below.
    fn for_thickness(thickness: f64) -> Self {
        if thickness >= PATTERN_FULL_TILE_MIN_PX {
            Self::Full
        } else if thickness >= PATTERN_THREE_QUARTER_TILE_MIN_PX {
            Self::ThreeQuarter
        } else {
            Self::Half
        }
    }

    /// The suffix of a tile's id, so the three sizes of one step are three tiles.
    fn suffix(self) -> &'static str {
        match self {
            Self::Full => "",
            Self::ThreeQuarter => "-s75",
            Self::Half => "-s50",
        }
    }
}

/// The chart's pattern encoding: which tile each slot or ramp step takes, and the tiles
/// handed out so far.
pub struct PatternPlan {
    lib: &'static Library,
    chart_id: String,
    chart_key: String,
    ground: String,
    spec: Option<ResolvedPattern>,
    /// The tile size a ladder draws, fixed by [`PatternPlan::fit_tiles`] before the first paint.
    size: Cell<TileSize>,
    used: RefCell<Vec<(String, Node)>>,
    fallbacks: Rc<Fallbacks>,
    /// Every slot and step draws its flat tint in place of its tile ([`Self::tinted`]).
    flat: bool,
}

impl PatternPlan {
    /// `ground` is the chart's opaque canvas, the color a `background` tile lies on.
    pub fn new(chart_id: &str, spec: Option<ResolvedPattern>, ground: &str) -> Result<Self, String> {
        Self::with_library(library::shipped(), chart_id, spec, ground)
    }

    pub fn with_library(
        lib: &'static Library,
        chart_id: &str,
        spec: Option<ResolvedPattern>,
        ground: &str,
    ) -> Result<Self, String> {
        let known = |motif: &str| {
            if lib.motifs.contains_key(motif) {
                Ok(())
            } else {
                Err(format!("pattern: unknown motif {motif:?} (known: {})", lib.motifs.keys().cloned().collect::<Vec<_>>().join(", ")))
            }
        };
        if let Some(spec) = &spec {
            match spec.scale {
                PatternKind::Categorical => match &spec.ladder {
                    Some(name) => {
                        if !spec.motifs.is_empty() || spec.inverse {
                            return Err(format!("pattern on {:?}: a ladder takes no motifs and no inverse", spec.field));
                        }
                        lib.ladders.get(name).ok_or_else(|| format!("pattern: unknown ladder {name:?}"))?;
                    }
                    None => {
                        if spec.motifs.is_empty() && spec.pins.is_empty() {
                            return Err(format!("pattern on {:?}: a category scale needs at least one motif, a ladder or a pin", spec.field));
                        }
                        spec.motifs.iter().try_for_each(|motif| known(motif))?;
                    }
                },
                PatternKind::Sequential | PatternKind::Diverging => {
                    let name = spec.ramp.as_deref().ok_or_else(|| format!("pattern on {:?}: a {:?} scale needs a ramp", spec.field, spec.scale))?;
                    let steps = spec.steps.ok_or_else(|| format!("pattern on {:?}: a {:?} scale needs `steps`", spec.field, spec.scale))?;
                    let ramps = lib.ramps.get(name).ok_or_else(|| format!("pattern: unknown ramp {name:?}"))?;
                    ramps.get(&steps.to_string()).ok_or_else(|| format!("pattern: ramp {name:?} has no {steps}-step form"))?;
                }
            }
        }
        parse_css_color(ground).map_err(|e| format!("pattern: the chart canvas {ground:?} is not a color: {e}"))?;
        Ok(Self {
            lib,
            chart_id: chart_id.to_string(),
            chart_key: crate::knockout::safe_scope(chart_id),
            ground: ground.to_string(),
            spec,
            size: Cell::default(),
            used: RefCell::new(Vec::new()),
            fallbacks: Rc::default(),
            flat: false,
        })
    }

    /// Whether this chart draws any pattern.
    pub fn is_active(&self) -> bool {
        self.spec.is_some()
    }

    /// The `pattern` block, when the chart has a pattern channel.
    pub fn spec(&self) -> Option<&ResolvedPattern> {
        self.spec.as_ref()
    }

    /// Whether this chart's fills are a ladder's, chosen by series count.
    pub fn is_ladder(&self) -> bool {
        self.spec.as_ref().is_some_and(|spec| spec.ladder.is_some())
    }

    /// The ink every ladder fill is drawn in: the spec's color. None off a ladder.
    pub fn ladder_ink(&self) -> Option<&str> {
        self.spec.as_ref().filter(|spec| spec.ladder.is_some()).and_then(|spec| spec.color.as_deref())
    }

    /// The width of the ink line a patterned mark shares with a neighbor: the spec's
    /// `edge_width`, else [`STACK_EDGE_W`].
    pub fn edge_w(&self) -> f64 {
        self.spec.as_ref().and_then(|spec| spec.edge_width).unwrap_or(STACK_EDGE_W)
    }

    /// Whether the spec sets its own edge width, which draws straight edges crisply.
    fn crisp(&self) -> bool {
        self.spec.as_ref().is_some_and(|spec| spec.edge_width.is_some())
    }

    /// Fixes the tile size a ladder draws for the whole chart from its bars' thickness in px. Call
    /// it before the chart's first paint; a chart that never calls it draws full tiles.
    pub fn fit_tiles(&self, thickness: f64) {
        self.size.set(TileSize::for_thickness(thickness));
    }

    /// The paint of category slot `slot` whose hue is `hue`: the board's pinned motif of the series `value`, else the spec's
    /// motif for the slot (wrapping), or on a ladder the fill of step `rung` of `count` series, in the spec's color (the hue
    /// when it names none) on the spec's ground; a value a pins-only spec leaves unpinned, and a chart with no `pattern`
    /// channel, keep the plain hue. `slot` is the palette position; `rung` the value's place among the chart's `count`
    /// series, which the two share only when no pin or link moves the slot.
    pub fn category(&self, value: Option<&str>, slot: usize, rung: usize, count: usize, hue: &str) -> Result<Paint, String> {
        self.slot_paint(value, slot, rung, count, hue, false)
    }

    /// [`Self::category`] in `color`, which replaces the pattern's own authored color: a rule that colors a stretch of a patterned fill
    /// keeps the series' motif and draws it in that color.
    pub fn recolored(&self, value: Option<&str>, slot: usize, rung: usize, count: usize, color: &str) -> Result<Paint, String> {
        self.slot_paint(value, slot, rung, count, color, true)
    }

    fn slot_paint(&self, value: Option<&str>, slot: usize, rung: usize, count: usize, hue: &str, forced: bool) -> Result<Paint, String> {
        match &self.spec {
            Some(spec) if spec.scale == PatternKind::Categorical => {
                let pinned = value.and_then(|value| spec.pins.get(value));
                if pinned.is_none() && spec.ladder.is_none() && spec.motifs.is_empty() {
                    return Ok(Paint::Color(hue.to_string()));
                }
                let (ink, ground, outline) = self.inks(spec, Some(slot), hue, forced)?;
                // On a ladder every series is the ink but one the author pinned to a color of their own, which keeps its slot and
                // paints solid in that color under the ink outline.
                let authored = authored(spec, hue, forced);
                let paint = match (pinned, &spec.ladder) {
                    (Some(motif), _) => self.motif_paint(motif, &ink, &ground, &outline, spec.inverse)?,
                    (None, Some(name)) if authored => self.ladder_flat(name, hue, &outline, false, LabelOn::Color)?,
                    (None, Some(name)) => self.ladder_paint(name, rung, count, &ink, &ground, &outline)?,
                    (None, None) => self.motif_paint(&spec.motifs[slot % spec.motifs.len()], &ink, &ground, &outline, spec.inverse)?,
                };
                Ok(paint.in_series(slot))
            }
            Some(spec) => Err(format!("pattern on {:?}: a {:?} scale paints ramp steps, not category slots", spec.field, spec.scale)),
            None => Ok(Paint::Color(hue.to_string())),
        }
    }

    /// The open fill of the `rank`th of `count` crossing areas. A pinned or author-colored series, a plan with no ladder and a
    /// tinted plan keep their [`Self::category`] fill.
    pub fn crossing(&self, value: Option<&str>, slot: usize, rank: usize, count: usize, hue: &str, forced: bool) -> Result<Paint, String> {
        let Some(spec) = self.spec.as_ref().filter(|spec| spec.ladder.is_some() && !self.flat) else {
            return self.slot_paint(value, slot, rank, count, hue, forced);
        };
        let pinned = value.is_some_and(|value| spec.pins.contains_key(value));
        if pinned || authored(spec, hue, forced) {
            return self.slot_paint(value, slot, rank, count, hue, forced);
        }
        let (ink, ground, outline) = self.inks(spec, Some(slot), hue, forced)?;
        let (motif, name) = library::CROSSING_MOTIFS[rank];
        // Both steps are defined whichever draws, and the key shows the full one: a facet's panels, its root and its legend each
        // hold a plan of their own, and a panel `fit_tiles` finds small draws the smaller step.
        let small = self.size.get() != TileSize::Full;
        let ink_hex = hex(&ink)?;
        let full = library::crossing_tile(motif, 1.0);
        let full_id = format!("dbt-pat-{}-{name}-{ink_hex}", self.chart_key);
        let small_id = format!("dbt-pat-{}-{name}{}-{ink_hex}", self.chart_key, TileSize::ThreeQuarter.suffix());
        let key_id = format!("{}{}-{name}-{ink_hex}-{}", library::KEY_PREFIX, self.chart_key, hex(&outline)?);
        {
            let mut used = self.used.borrow_mut();
            if !used.iter().any(|(seen, _)| *seen == full_id) {
                used.push((full_id.clone(), tile_node(&full_id, &key_id, &full, &ink, "none")));
                used.push((small_id.clone(), tile_node(&small_id, &key_id, &library::crossing_tile(motif, library::CROSSING_SMALL_SCALE), &ink, "none")));
                used.push((key_id.clone(), library::key_node(&key_id, &full_id, &full, &outline)));
            }
        }
        let id = if small { small_id } else { full_id };
        Ok(Paint::Pattern(PatternPaint {
            // Its marks lie on the shared grid, which a label's knockout cannot seat against.
            tile: Some(TileRef { id, spacing: full.spacing, lattice: None }),
            key: key_id,
            flat: dbt_charts_color::lin_mix(&ground, &ink, full.coverage)?,
            ladder: true,
            flat_fill: false,
            ink_heavy: false,
            label: LabelOn::LightPattern { ink: outline.clone() },
            ink: outline,
            named_by_axis: false,
            series: 0,
            edge_w: self.edge_w(),
            crisp: self.crisp(),
            fallbacks: self.fallbacks.clone(),
        })
        .in_series(slot))
    }

    /// The fill of the `rank`th series among those that take the light end of the ladder: the open step first, then the lightest
    /// rungs of the ladder's longest count, whatever number of series share the chart. A plan with no ladder is an error.
    pub fn light_end(&self, rank: usize, hue: &str) -> Result<Paint, String> {
        match &self.spec {
            Some(ResolvedPattern { ladder: Some(name), .. }) => {
                let longest = self.lib.ladders[name].len() + 2;
                if rank >= longest {
                    return Err(format!("pattern ladder {name:?} has {longest} steps; {} series asked for its light end", rank + 1));
                }
                self.category(None, rank, longest - 1 - rank, longest, hue)
            }
            _ => Err("a light end is asked of a plan with no ladder".to_string()),
        }
    }

    /// The motif ink, ground, and outline of a series: `slot` is its palette slot, `None` for a
    /// ramp step, which has no series to take a ground from. The motif ink flips light or dark
    /// to stay readable on its ground; the outline stays the pattern color (the flipped ink on
    /// an `inverse` ground, where the marks are the ground). `tint` is a pale tint of the color
    /// under a darker shade of it.
    fn inks(&self, spec: &ResolvedPattern, slot: Option<usize>, hue: &str, forced: bool) -> Result<(String, String, String), String> {
        let base = if forced { hue } else { spec.color.as_deref().unwrap_or(hue) };
        let (ink, ground) = match &spec.ground {
            Ground::Named(name) if name == "background" => return Ok((base.to_string(), self.ground.clone(), base.to_string())),
            Ground::Named(name) if name == "tint" => (mix(base, "#000000", 0.45)?, mix(base, "#ffffff", 0.80)?),
            Ground::Named(color) => (base.to_string(), color.clone()),
            Ground::Slots(colors) => {
                let slot = slot.ok_or_else(|| format!("pattern on {:?}: a ground palette colors series, not ramp steps", spec.field))?;
                let ground = colors.get(slot).ok_or_else(|| {
                    format!("pattern on {:?}: the ground palette has {} colors, fewer than the series count (series {} has none)", spec.field, colors.len(), slot + 1)
                })?;
                (base.to_string(), ground.clone())
            }
        };
        let motif = contrasting(&ink, &ground, spec.ink.as_deref())?;
        let outline = if spec.inverse { motif.clone() } else { ink };
        Ok((motif, ground, outline))
    }

    /// The ramp step of `value` over the field's extent `[lo, hi]`. Sequential: `steps` equal
    /// intervals. Diverging: `|v| / M` (`M` the larger magnitude of the extent) in equal bins on
    /// each side, darkest at `M`; an odd `steps` has a zero step, and with an even one a zero
    /// takes the lightest positive step. A sequential field with no range takes the first step.
    pub fn step_of(&self, value: f64, lo: f64, hi: f64) -> Result<usize, String> {
        let (spec, steps) = self.ramp()?;
        let n = steps.len();
        if spec.scale == PatternKind::Sequential {
            let share = if hi > lo { (value - lo) / (hi - lo) } else { 0.0 };
            return Ok(((share * n as f64).floor() as usize).min(n - 1));
        }
        let side = n / 2;
        let positive_start = if n % 2 == 1 { side + 1 } else { side };
        let magnitude = lo.abs().max(hi.abs());
        if magnitude == 0.0 || (value == 0.0 && n % 2 == 1) {
            return Ok(side);
        }
        let bin = ((value.abs() / magnitude * side as f64).ceil() as usize).clamp(1, side);
        Ok(if value < 0.0 { side - bin } else { positive_start + bin - 1 })
    }

    /// The paint of a single series' bar at `at`, inked in `hue`: the motif of its category's slot or its step on
    /// the ramp, named by the axis.
    pub fn single_series(&self, at: PatternAt, hue: &str) -> Result<Paint, String> {
        let paint = match at {
            PatternAt::Slot { slot, count } => self.category(None, slot, slot, count, hue),
            PatternAt::Ramp { value, lo, hi } => self.step_of(value, lo, hi).and_then(|step| self.step(step, hue)),
        };
        Ok(paint?.named_by_axis())
    }

    /// The paint of ramp step `step`, inked in `hue`.
    pub fn step(&self, index: usize, hue: &str) -> Result<Paint, String> {
        let (spec, steps) = self.ramp()?;
        let step = steps.get(index).ok_or_else(|| format!("pattern: ramp step {index} out of {}", steps.len()))?;
        let (ink, ground, outline) = self.inks(spec, None, hue, false)?;
        let name = spec.ramp.as_deref().unwrap_or_default();
        let key = format!("{name}{}-{index}", steps.len());
        // The tint's ink share is what the step's measured L* implies on a black-on-white ground,
        // not its nominal coverage: an inverse step's coverage is the ground's share. A ramp that
        // reaches the ink stretches every L* so the darkest step lands on 0, the lightest staying put.
        let l_star = if spec.reaches_ink {
            let (lightest, darkest) = steps.iter().fold((f64::MIN, f64::MAX), |(hi, lo), s| (hi.max(s.l_star), lo.min(s.l_star)));
            lightest * (step.l_star - darkest) / (lightest - darkest)
        } else {
            step.l_star
        };
        let dark = 1.0 - dbt_charts_color::luminance_of_lightness(l_star);
        let flipped = step.inverse != spec.inverse;
        let flat = dbt_charts_color::ink_tint(&ground, &ink, if flipped == step.inverse { dark } else { 1.0 - dark })?;
        Ok(self.build(&key, &step.tile, flat, &ink, &ground, &outline, flipped)?.in_series(index))
    }

    fn ramp(&self) -> Result<(&ResolvedPattern, &'static [library::Step]), String> {
        let spec = self.spec.as_ref().filter(|spec| spec.scale != PatternKind::Categorical).ok_or("pattern: this chart has no ramp")?;
        let name = spec.ramp.as_deref().ok_or("pattern: a ramp scale carries its ramp's name")?;
        let steps = spec.steps.ok_or("pattern: a ramp scale carries its step count")?;
        Ok((spec, &self.lib.ramps[name][&steps.to_string()]))
    }

    /// A ladder `name`'s flat fill of `color` under `outline`: its solid ink, its open canvas, or a series' own authored color.
    fn ladder_flat(&self, name: &str, color: &str, outline: &str, ink_heavy: bool, label: LabelOn) -> Result<Paint, String> {
        Ok(Paint::Pattern(PatternPaint {
            tile: None,
            key: self.define_flat_key(name, color, outline)?,
            flat: color.to_string(),
            ladder: true,
            flat_fill: true,
            ink_heavy,
            label,
            ink: outline.to_string(),
            named_by_axis: false,
            series: 0,
            edge_w: self.edge_w(), crisp: self.crisp(),
            fallbacks: self.fallbacks.clone(),
        }))
    }

    /// The fill of slot `slot` of `count` series on ladder `name`: solid at slot 0, open at the
    /// last slot, the ladder's steps between, darkest first. Past the ladder's longest count a
    /// slot wraps on it, as every categorical palette wraps; a slot beyond a shorter chart's
    /// own count is an error.
    fn ladder_paint(&self, name: &str, slot: usize, count: usize, ink: &str, ground: &str, outline: &str) -> Result<Paint, String> {
        let ladders = &self.lib.ladders[name];
        let longest = ladders.len() + 2;
        if count == 0 || (count <= longest && slot >= count) {
            return Err(format!("pattern ladder {name:?}: slot {slot} of {count} series"));
        }
        let (count, slot) = (count.min(longest), slot % longest);
        if slot == 0 {
            return self.ladder_flat(name, ink, outline, true, LabelOn::Ink);
        }
        if slot == count - 1 {
            return self.ladder_flat(name, ground, outline, false, LabelOn::Canvas);
        }
        let rung = &ladders[&count.to_string()][slot - 1];
        let full = &rung.step;
        let (marks, bed) = if full.inverse { (ground, ink) } else { (ink, ground) };
        let key = format!("{name}{count}-{}", slot - 1);
        let size = self.size.get();
        // A size the rung ships no tile for takes the next larger one it does.
        let sizes: &[TileSize] = match size {
            TileSize::Full => &[TileSize::Full],
            TileSize::ThreeQuarter => &[TileSize::ThreeQuarter, TileSize::Full],
            TileSize::Half => &[TileSize::Half, TileSize::ThreeQuarter, TileSize::Full],
        };
        let shown = sizes.iter().find_map(|&size| match size {
            TileSize::Full => Some((size, &full.tile)),
            TileSize::ThreeQuarter => rung.three_quarter.as_ref().map(|tile| (size, tile)),
            TileSize::Half => rung.half.as_ref().map(|tile| (size, tile)),
        });
        let full_id = self.tile_id(&key, marks, bed)?;
        let key_id = self.define_key(&key, &full_id, &full.tile, marks, bed, outline)?;
        self.define_tile(&full_id, &key_id, &full.tile, marks, bed);
        let tile = shown
            .map(|(size, shown)| {
                let id = self.tile_id(&format!("{key}{}", size.suffix()), marks, bed)?;
                self.define_tile(&id, &key_id, shown, marks, bed);
                Ok::<_, String>(TileRef { id, spacing: shown.spacing, lattice: Lattice::of(shown) })
            })
            .transpose()?;
        // The tint's ink share is the step's measured L* on a black-on-white ground, as a ramp step's.
        let share = 1.0 - dbt_charts_color::luminance_of_lightness(full.l_star);
        Ok(Paint::Pattern(PatternPaint {
            tile,
            key: key_id,
            flat: dbt_charts_color::ink_tint(ground, ink, share)?,
            ladder: true,
            flat_fill: false,
            ink_heavy: full.inverse,
            label: if full.inverse { LabelOn::DarkPattern { ground: ink.to_string() } } else { LabelOn::LightPattern { ink: outline.to_string() } },
            ink: outline.to_string(),
            named_by_axis: false,
            series: 0,
            edge_w: self.edge_w(), crisp: self.crisp(),
            fallbacks: self.fallbacks.clone(),
        }))
    }

    fn motif_paint(&self, motif: &str, ink: &str, ground: &str, outline: &str, inverse: bool) -> Result<Paint, String> {
        let tile = &self.lib.motifs[motif];
        let flat = dbt_charts_color::lin_mix(ground, ink, self.nominal_share(tile.coverage, inverse))?;
        self.build(motif, tile, flat, ink, ground, outline, inverse)
    }

    /// The share of a motif tile the ink color covers once rendered: its marks' coverage scaled
    /// by `flat_k`, or the rest of the tile when `inverse` puts the marks in the ground color.
    fn nominal_share(&self, coverage: f64, inverse: bool) -> f64 {
        let marks = (coverage * self.lib.flat_k).min(1.0);
        if inverse { 1.0 - marks } else { marks }
    }

    /// This plan with every slot and step drawn as its flat tint, the shade a mark too small for
    /// the tile draws: one ink's tints that read the pattern library's own lightness per step.
    pub fn tinted(self) -> Self {
        Self { flat: true, ..self }
    }

    /// Refuses a map's `tints` over a ramp that is not sequential: a diverging ramp bins by
    /// distance from zero, so its steps are not the key's and its first step is its darkest.
    pub fn refuse_unsequential_tints(&self) -> Result<(), String> {
        match self.spec().map(|spec| spec.scale) {
            Some(PatternKind::Diverging) => Err("`tints` need a sequential ramp, and the pattern is diverging (resolver required)".to_string()),
            Some(PatternKind::Categorical) => Err("`tints` need a sequential ramp, and the pattern is a category scale (resolver required)".to_string()),
            Some(PatternKind::Sequential) | None => Ok(()),
        }
    }

    /// The pattern paint for `tile` in `ink` on `ground` (swapped when `inverse`), its tile
    /// registered for the chart's `<defs>` the first time it is handed out; a tinted plan's
    /// flat tint.
    fn build(&self, key: &str, tile: &Tile, flat: String, ink: &str, ground: &str, outline: &str, inverse: bool) -> Result<Paint, String> {
        let (marks_color, bed) = if inverse { (ground, ink) } else { (ink, ground) };
        if self.flat {
            return Ok(Paint::Color(flat));
        }
        let id = self.tile_id(key, marks_color, bed)?;
        let key_id = self.define_key(key, &id, tile, marks_color, bed, outline)?;
        self.define_tile(&id, &key_id, tile, marks_color, bed);
        Ok(Paint::Pattern(PatternPaint { tile: Some(TileRef { id, spacing: tile.spacing, lattice: Lattice::of(tile) }), flat, ladder: false, flat_fill: false, ink_heavy: inverse, ink: outline.to_string(), key: key_id, named_by_axis: false, series: 0, label: if inverse { LabelOn::DarkPattern { ground: ink.to_string() } } else { LabelOn::LightPattern { ink: outline.to_string() } }, edge_w: self.edge_w(), crisp: self.crisp(), fallbacks: self.fallbacks.clone() }))
    }

    /// Registers the legend key of a flat fill the first time it is handed out: a key box in
    /// `color` under the ink outline, and returns its id.
    fn define_flat_key(&self, name: &str, color: &str, outline: &str) -> Result<String, String> {
        let key_id = format!("{}{}-{name}-flat-{}-{}", library::KEY_PREFIX, self.chart_key, hex(color)?, hex(outline)?);
        let mut used = self.used.borrow_mut();
        if !used.iter().any(|(seen, _)| *seen == key_id) {
            used.push((key_id.clone(), library::flat_key_node(&key_id, color, outline)));
        }
        Ok(key_id)
    }

    fn tile_id(&self, key: &str, marks_color: &str, bed: &str) -> Result<String, String> {
        Ok(format!("dbt-pat-{}-{key}-{}-{}", self.chart_key, hex(marks_color)?, hex(bed)?))
    }

    /// Registers `tile` as the `<pattern>` `id` for the chart's `<defs>` the first time it is
    /// handed out; `key_id` is the legend key that draws it.
    fn define_tile(&self, id: &str, key_id: &str, tile: &Tile, marks_color: &str, bed: &str) {
        let mut used = self.used.borrow_mut();
        if !used.iter().any(|(seen, _)| seen == id) {
            used.push((id.to_string(), tile_node(id, key_id, tile, marks_color, bed)));
        }
    }

    /// The id of the tile `id` shifted by `shift` px, defined for the chart's `<defs>` the first time it is asked for. The copy
    /// is no legend key.
    pub fn phased(&self, id: &str, shift: (f64, f64)) -> Result<String, Diagnostic> {
        let phased = phased_id(id, shift);
        let mut used = self.used.borrow_mut();
        if used.iter().all(|(seen, _)| *seen != phased) {
            let (_, tile) = used.iter().find(|(seen, _)| seen == id).ok_or_else(|| diagnostic::diag::err_internal(format!("no tile {id} to shift")))?;
            let node = phased_node(tile, &phased, shift)?;
            used.push((phased.clone(), node));
        }
        Ok(phased)
    }

    /// Forgets the fallbacks counted so far. A chart laid out more than once (facet probes, a
    /// pie sized before it is drawn) calls this before each pass so only the last one reports.
    pub fn reset_fallbacks(&self) {
        self.fallbacks.reset();
    }

    /// Closes the chart once its marks are drawn: reports the marks that fell back to a flat tint,
    /// and returns the `<defs>` of every tile handed out, in first-use order. A facet
    /// panel (`whole` false) does neither: its composite does both for all panels at once.
    ///
    /// A fallback warns; it is an error when two different series fell back to the same tint and
    /// outline (no axis label naming them), since the chart would look right and cannot be read.
    pub fn finish(&self, whole: bool) -> Result<Option<Node>, Diagnostic> {
        if !whole {
            return Ok(None);
        }
        let count = self.fallbacks.marks.get();
        if count > 0 {
            let params = [("chart_id", json!(self.chart_id)), ("count", json!(count))];
            if self.fallbacks.collide() {
                return Err(Diagnostic::new(&codes::ERR_PATTERN_FALLBACK_FLAT, params));
            }
            diagnostic::warn(Diagnostic::new(&codes::WARN_PATTERN_FALLBACK_FLAT, params));
        }
        let used = self.used.borrow();
        Ok((!used.is_empty()).then(|| Node::new(Role::Chrome, Attrs::new(), Shape::Defs(used.iter().map(|(_, node)| node.clone()).collect()))))
    }
}

impl Default for PatternPlan {
    /// The plan of a chart with no pattern: every slot keeps its plain hue.
    fn default() -> Self {
        Self {
            lib: library::shipped(),
            chart_id: String::new(),
            chart_key: String::new(),
            ground: String::new(),
            spec: None,
            size: Cell::default(),
            used: RefCell::new(Vec::new()),
            fallbacks: Rc::default(),
            flat: false,
        }
    }
}

/// The shared line of a patterned path mark `d` drawn fill-only: a `color` stroke `width` wide,
/// centered on the edge. `extra` carries the stroke's join, cap, and opacity.
pub fn edge_node(d: PathData, color: &str, width: f64, extra: &Attrs) -> Node {
    let attrs = Attrs::new().set("fill", "none").set("stroke", color).num("stroke-width", width);
    Node::path(Role::Chrome, d, attrs.extend(extra.clone()).set("pointer-events", "none"))
}

/// A patterned mark's ink line, `width` wide, drawn just inside a canvas gap of `gap` (knocked out
/// of the mark's own edge by the caller): a stroke `gap + 2 * width` wide, clipped to the mark's
/// `shape`, so `width` of it shows beyond the gap.
pub fn inner_rule_nodes(clip_id: &str, shape: PathData, ink: &str, gap: f64, width: f64) -> Vec<Node> {
    let clip = Node::new(Role::Chrome, Attrs::new().set("id", clip_id), Shape::ClipPath(vec![Node::path(Role::Chrome, shape.clone(), Attrs::new())]));
    let rule = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", gap + 2.0 * width).set("clip-path", format!("url(#{clip_id})")).set("pointer-events", "none");
    vec![clip, Node::path(Role::Chrome, shape, rule)]
}

/// `tile` as a `<pattern>`: a ground rect, then its marks in `marks_color`. `key` is the id of
/// the legend key that draws it (`data-dbt-key`), the paint a tooltip row's swatch reuses.
pub fn tile_node(id: &str, key: &str, tile: &Tile, marks_color: &str, ground: &str) -> Node {
    let (w, h) = (tile.width, tile.height);
    let mut children = vec![Node::rect(Role::Chrome, (0.0, 0.0, w, h), Attrs::new().set("fill", ground))];
    for mark in &tile.marks {
        match mark {
            Mark::Circles { circles, r } => children.extend(
                circles.iter().map(|&[cx, cy]| Node::circle(Role::Chrome, (cx, cy), *r, Attrs::new().set("fill", marks_color))),
            ),
            Mark::Filled { path, fill_rule, .. } => {
                children.push(Node::path(Role::Chrome, path.clone(), Attrs::new().set("fill", marks_color).set("fill-rule", fill_rule)));
            }
            Mark::Stroked { path, stroke_width, linecap } => children.push(Node::path(
                Role::Chrome,
                path.clone(),
                Attrs::new().set("fill", "none").set("stroke", marks_color).num("stroke-width", *stroke_width).set("stroke-linecap", linecap),
            )),
        }
    }
    let attrs = Attrs::new().set("id", id).set("patternUnits", "userSpaceOnUse").set("data-dbt-key", key);
    let transform = (tile.angle != 0.0).then_some(Transform::Rotate { deg: tile.angle, about: None });
    Node::new(Role::Chrome, attrs, Shape::Pattern { w, h, transform, children })
}

/// The id of the copy of tile `id` shifted by `shift` px.
pub fn phased_id(id: &str, (dx, dy): (f64, f64)) -> String {
    format!("{id}-at{}x{}", (dx * 100.0).round(), (dy * 100.0).round())
}

/// The `<pattern>` `tile` shifted by `shift` px, as `id`. The copy is no legend key.
pub fn phased_node(tile: &Node, id: &str, (x, y): (f64, f64)) -> Result<Node, Diagnostic> {
    let Shape::Pattern { w, h, children, .. } = tile.shape.clone() else { return Err(diagnostic::diag::err_internal(format!("{id} shifts no pattern"))) };
    let attrs = tile.attrs.clone().without(&["data-dbt-key"]).map_values(&["id"], |_| id.to_string());
    Ok(Node::new(Role::Chrome, attrs, Shape::Pattern { w, h, transform: Some(Transform::Translate { x, y }), children }))
}

/// `ink` kept readable against `ground` at [`PATTERN_INK_MIN_CONTRAST`] (`dbt_charts_color::readable_ink_on_fill`,
/// the rule label ink over a mark follows), except the board's own ink, which stays as set.
fn contrasting(ink: &str, ground: &str, board_ink: Option<&str>) -> Result<String, String> {
    if dbt_charts_color::is_board_ink(ink, board_ink)? {
        return Ok(ink.to_string());
    }
    dbt_charts_color::readable_ink_on_fill(ink, ground, PATTERN_INK_MIN_CONTRAST)
}

fn rgb255(color: &str) -> Result<[f64; 3], String> {
    let (r, g, b, _) = parse_css_color(color)?;
    Ok([r, g, b].map(|c| (c * 255.0).round()))
}

fn hex(color: &str) -> Result<String, String> {
    let [r, g, b] = rgb255(color)?;
    Ok(rgb01_to_hex(r / 255.0, g / 255.0, b / 255.0).trim_start_matches('#').to_string())
}

/// A straight sRGB blend of `a` toward `b`.
fn mix(a: &str, b: &str, t: f64) -> Result<String, String> {
    let (a, b) = (rgb255(a)?, rgb255(b)?);
    let [r, g, bl] = std::array::from_fn(|i| (a[i] * (1.0 - t) + b[i] * t) / 255.0);
    Ok(rgb01_to_hex(r, g, bl))
}

impl PatternPlan {
    /// Registers the legend key of `tile` (already defined as `tile_id`) the first time it is
    /// handed out, and returns the key's id.
    fn define_key(&self, key: &str, tile_id: &str, tile: &Tile, marks_color: &str, bed: &str, outline: &str) -> Result<String, String> {
        let key_id = format!("{}{}-{key}-{}-{}-{}", library::KEY_PREFIX, self.chart_key, hex(marks_color)?, hex(bed)?, hex(outline)?);
        let mut used = self.used.borrow_mut();
        if !used.iter().any(|(seen, _)| *seen == key_id) {
            used.push((key_id.clone(), library::key_node(&key_id, tile_id, tile, outline)));
        }
        Ok(key_id)
    }
}

/// CIE L* of a color.
#[cfg(test)]
fn lightness(color: &str) -> Result<f64, String> {
    let [r, g, b] = rgb255(color)?.map(rgb_to_linear);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    Ok(if y > 216.0 / 24389.0 { 116.0 * y.cbrt() - 16.0 } else { y * 24389.0 / 27.0 })
}

/// Whether `hue` is a color the author gave one series over the ladder's own ink; a `forced` hue is a rule's, not the series'.
fn authored(spec: &ResolvedPattern, hue: &str, forced: bool) -> bool {
    !forced && spec.color.as_deref().is_some_and(|ink| !ink.eq_ignore_ascii_case(hue))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crossing pair as measured: the lines cover 12.5% of the canvas in ink (L* 89.9), the dots 7.5% (L* 93.5), and
    /// the two together, which never touch, 20.0% (L* 84.3), each as the sRGB mix of the Inkwell ink into its canvas; a small pair's
    /// smaller step inks the canvas as much.
    #[test]
    fn the_crossing_pair_inks_the_canvas_as_measured() {
        let mix = |share: f64| {
            let [c, i] = [[0xfe, 0xfc, 0xf9], [0x2a, 0x2a, 0x2a]].map(|rgb: [u8; 3]| rgb.map(f64::from));
            let rgb: Vec<u8> = c.iter().zip(i).map(|(c, i)| (c * (1.0 - share) + i * share).round() as u8).collect();
            format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
        };
        for scale in [1.0, library::CROSSING_SMALL_SCALE] {
            let [lines, dots] = [library::Crossing::Lines, library::Crossing::Dots].map(|motif| library::crossing_tile(motif, scale).coverage);
            for (name, share, measured, l_star) in [("lines", lines, 0.125, 89.9), ("dots", dots, 0.075, 93.5), ("overlap", lines + dots, 0.200, 84.3)] {
                assert!((share - measured).abs() < 0.001, "{name} at scale {scale} cover {share:.4}, measured {measured}");
                let lightness = lightness(&mix(share)).unwrap();
                assert!((lightness - l_star).abs() < 0.1, "{name} at scale {scale} at L* {lightness:.2}, measured {l_star}");
            }
        }
    }

    fn library() -> &'static Library {
        let json = r#"{
            "flat_k": 1.108,
            "motifs": {
                "hatch-45": {"width": 8, "height": 8, "spacing": 5.657, "key_window": [0, 0], "coverage": 0.36,
                    "marks": [{"path": "M2 -2L-2 2", "stroke_width": 1.98, "linecap": "butt"}]},
                "dots": {"width": 4, "height": 16, "spacing": 4, "key_window": [0, 0], "coverage": 0.34,
                    "marks": [{"circles": [[0.0, 0.0], [2.0, 4.0]], "r": 1.335}]},
                "dither": {"width": 4, "height": 4, "spacing": 4, "key_window": [0, 0], "coverage": 0.375, "crisp": true,
                    "marks": [{"path": "M0 0h1v1h-1Z", "fill": true, "fill_rule": "nonzero"}]},
                "blob": {"width": 96, "height": 96, "spacing": 5.6, "key_window": [0, 0], "coverage": 0.35,
                    "marks": [{"path": "M0 0L4 0L4 4Z", "fill": true, "fill_rule": "evenodd"}]}
            },
            "ladders": {},
            "ramps": {
                "seq": {"6": [
                    {"width": 60, "height": 60, "spacing": 42.4, "key_window": [0, 0], "coverage": 0.2, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 60, "height": 60, "spacing": 42.4, "key_window": [0, 0], "coverage": 0.4, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 60, "height": 60, "spacing": 42.4, "key_window": [0, 0], "coverage": 0.4, "inverse": true, "marks": [], "L_star": 50.0},
                    {"width": 60, "height": 60, "spacing": 42.4, "key_window": [0, 0], "coverage": 0.2, "inverse": true, "marks": [], "L_star": 50.0},
                    {"width": 60, "height": 60, "spacing": 42.4, "key_window": [0, 0], "coverage": 0.1, "inverse": true, "marks": [], "L_star": 50.0},
                    {"width": 60, "height": 60, "spacing": 42.4, "key_window": [0, 0], "coverage": 0.1, "inverse": true, "marks": [], "L_star": 50.0}
                ]},
                "div": {"7": [
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.5, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.35, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.2, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.1, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.2, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.35, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.5, "inverse": false, "marks": [], "L_star": 50.0}
                ], "4": [
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.5, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.2, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.2, "inverse": false, "marks": [], "L_star": 50.0},
                    {"width": 12, "height": 12, "spacing": 8.5, "key_window": [0, 0], "coverage": 0.5, "inverse": false, "marks": [], "L_star": 50.0}
                ]}
            }
        }"#;
        Box::leak(Box::new(serde_json::from_str(json).unwrap()))
    }

    fn category(motifs: &[&str], ground: Ground, inverse: bool) -> ResolvedPattern {
        ResolvedPattern {
            field: "series".into(),
            scale: PatternKind::Categorical,
            motifs: motifs.iter().map(|m| m.to_string()).collect(),
            ladder: None,
            ramp: None,
            steps: None,
            color: None,
            ground,
            inverse,
            ink: None,
            pins: Default::default(),
            edge_width: None,
            reaches_ink: false,
        }
    }

    fn background() -> Ground {
        Ground::Named("background".into())
    }

    fn ramp(scale: PatternKind, name: &str) -> ResolvedPattern {
        let steps = if scale == PatternKind::Sequential { 6 } else { 7 };
        ResolvedPattern { field: "v".into(), scale, motifs: vec![], ladder: None, ramp: Some(name.into()), steps: Some(steps), color: None, ground: background(), inverse: false, ink: None, edge_width: None, reaches_ink: false, pins: Default::default() }
    }

    fn plan(spec: Option<ResolvedPattern>) -> PatternPlan {
        PatternPlan::with_library(library(), "c 1", spec, "#ffffff").unwrap()
    }

    fn printed(node: &Node) -> String {
        print::print(std::slice::from_ref(node))
    }

    const INK: &str = "#222222";
    const CANVAS: &str = "#f5f1e8";

    fn ladder_spec() -> ResolvedPattern {
        ResolvedPattern { ladder: Some("one-ink".into()), color: Some(INK.into()), ..category(&[], background(), false) }
    }

    fn ladder_plan() -> PatternPlan {
        PatternPlan::new("c", Some(ladder_spec()), CANVAS).unwrap()
    }

    /// The fill slot `slot` of `count` series gives a mark `short_side` px across.
    fn ladder_fill(plan: &PatternPlan, slot: usize, count: usize, short_side: f64) -> MarkPaint {
        plan.category(None, slot, slot, count, INK).unwrap().for_mark(short_side, "none", 0.0)
    }

    #[test]
    fn a_ladder_is_solid_at_the_base_and_open_at_the_top() {
        let plan = ladder_plan();
        assert_eq!(ladder_fill(&plan, 0, 1, 100.0).fill, INK, "one series is solid");
        assert_eq!(ladder_fill(&plan, 0, 2, 100.0).fill, INK);
        let open = ladder_fill(&plan, 1, 2, 100.0);
        assert_eq!((open.fill.as_str(), open.stroke.as_str(), open.stroke_w), (CANVAS, INK, OUTLINE_W), "open is canvas under the standard outline");
        for count in [3, 7] {
            assert_eq!(ladder_fill(&plan, 0, count, 100.0).fill, INK, "{count}: solid at slot 0");
            assert_eq!(ladder_fill(&plan, count - 1, count, 100.0).fill, CANVAS, "{count}: open at the last slot");
            let dots = ladder_fill(&plan, count - 2, count, 100.0).fill;
            assert!(dots.contains(&format!("one-ink{count}-{}-", count - 3)), "{count}: the loose dots are the ladder's last step: {dots}");
        }
    }

    #[test]
    fn a_solid_or_open_legend_key_is_a_box_of_its_color_under_the_ink_outline() {
        let plan = ladder_plan();
        for (slot, color) in [(0, INK), (2, CANVAS)] {
            let swatch = plan.category(None, slot, slot, 3, INK).unwrap().swatch("none", 0.0);
            assert!(swatch.fill.starts_with("url(#dbt-key-c-"), "{}", swatch.fill);
            let defs = printed(&plan.finish(true).unwrap().unwrap());
            let id = swatch.fill.trim_start_matches("url(#").trim_end_matches(')');
            let key = defs.split("<pattern ").find(|p| p.contains(&format!("id=\"{id}\""))).expect("the key is defined");
            assert!(key.contains(&format!("fill=\"{color}\"")) && key.contains(&format!("stroke=\"{INK}\"")), "{key}");
        }
    }

    #[test]
    fn a_ladder_wraps_past_twelve_series_without_a_diagnostic() {
        let plan = ladder_plan();
        for slot in 0..13 {
            ladder_fill(&plan, slot, 13, 100.0);
        }
        assert_eq!(ladder_fill(&plan, 12, 13, 100.0).fill, ladder_fill(&plan, 0, 13, 100.0).fill);
        assert_eq!(ladder_fill(&plan, 13, 14, 100.0).fill, ladder_fill(&plan, 1, 14, 100.0).fill);
        plan.finish(true).unwrap();
    }

    #[test]
    fn a_slot_past_a_short_charts_series_count_is_refused() {
        let err = ladder_plan().category(None, 5, 5, 3, INK).unwrap_err();
        assert!(err.contains("slot 5 of 3"), "{err}");
    }

    /// Whether rung `rung` of the `count`-series ladder ships a tile of `size` (`three_quarter` or `half`).
    fn ships(count: usize, rung: usize, size: &str) -> bool {
        let data: serde_json::Value = serde_json::from_str(include_str!("../../assets/pattern_motifs.json")).unwrap();
        data["ladders"]["one-ink"][count.to_string()][rung].get(size).is_some()
    }

    #[test]
    fn bar_thickness_picks_one_tile_size_for_every_mark_of_the_chart() {
        for (thickness, suffix, size) in [(24.0, "", ""), (20.0, "", ""), (14.0, "-s75", "three_quarter"), (12.0, "-s75", "three_quarter"), (8.0, "-s50", "half")] {
            let plan = ladder_plan();
            plan.fit_tiles(thickness);
            for slot in 1..6 {
                let fill = ladder_fill(&plan, slot, 7, 100.0).fill;
                if size.is_empty() || ships(7, slot - 1, size) {
                    let step = format!("one-ink7-{}{suffix}-", slot - 1);
                    assert!(fill.contains(&step), "{thickness} px, slot {slot}: {fill}");
                } else {
                    let step = format!("one-ink7-{}", slot - 1);
                    assert!(fill.starts_with("url(#") && fill.contains(&step), "{thickness} px, slot {slot}: the floor ruled the {size} tile out, so a larger tile: {fill}");
                }
            }
        }
    }

    #[test]
    fn a_legend_key_shows_the_full_tile_whatever_size_the_bars_draw() {
        let plan = ladder_plan();
        plan.fit_tiles(8.0);
        let rung = (0..5).find(|&rung| ships(7, rung, "half")).expect("a step with a half tile");
        let swatch = plan.category(None, rung + 1, rung + 1, 7, INK).unwrap().swatch("none", 0.0);
        assert!(swatch.fill.starts_with(&format!("url(#dbt-key-c-one-ink7-{rung}-")), "{}", swatch.fill);
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert!(defs.contains(&format!("id=\"dbt-pat-c-one-ink7-{rung}-")), "the key's full tile is defined");
        assert!(defs.contains(&format!("one-ink7-{rung}-s50-")), "and the bars' half tile");
        assert!(!defs.contains("patternTransform"), "a tile is never transformed: {defs}");
    }

    #[test]
    fn every_ladder_fill_edges_in_the_ink_the_solid_included() {
        let plan = ladder_plan();
        for slot in 0..7 {
            let mark = ladder_fill(&plan, slot, 7, 100.0);
            assert_eq!(mark.seam(), (INK, STACK_EDGE_W), "slot {slot}");
        }
    }

    #[test]
    fn a_solid_or_cut_out_ladder_fill_is_ink_heavy_and_the_rest_are_not() {
        let plan = ladder_plan();
        // Slot 0 is solid; slots 1 to 3 are tiles cut out of ink; the rest are light.
        for slot in 0..7 {
            assert_eq!(ladder_fill(&plan, slot, 7, 100.0).ink_heavy, slot < 4, "slot {slot}");
        }
        let inverse = self::plan(Some(category(&["hatch-45"], background(), true)));
        assert!(inverse.category(None, 0, 0, 3, "#4c78a8").unwrap().for_mark(100.0, "none", 0.0).ink_heavy);
        let plain = self::plan(Some(category(&["hatch-45"], background(), false)));
        assert!(!plain.category(None, 0, 0, 3, "#4c78a8").unwrap().for_mark(100.0, "none", 0.0).ink_heavy);
    }

    #[test]
    fn a_patterns_edge_width_is_the_line_its_marks_share() {
        let mark = |edge_width| {
            let plan = PatternPlan::new("c", Some(ResolvedPattern { edge_width, ..ladder_spec() }), CANVAS).unwrap();
            plan.category(None, 1, 1, 3, INK).unwrap().for_mark(100.0, "none", 0.0)
        };
        assert_eq!(mark(Some(1.0)).seam(), (INK, 1.0));
        assert_eq!(mark(None).seam(), (INK, STACK_EDGE_W), "unset, the engine's width");
        assert_eq!(mark(Some(1.0)).stroke_w, OUTLINE_W, "the outline a lone mark draws is not the shared line");
    }

    #[test]
    fn a_ramp_that_reaches_the_ink_ends_on_it_and_keeps_its_lightest_step() {
        for steps in 3..=9 {
            let spec = ResolvedPattern { color: Some("#2a2a2a".into()), steps: Some(steps), ..ramp(PatternKind::Sequential, "dots") };
            let off = PatternPlan::new("c", Some(spec.clone()), "#fefcf9").unwrap().tinted();
            let on = PatternPlan::new("c", Some(ResolvedPattern { reaches_ink: true, ..spec }), "#fefcf9").unwrap().tinted();
            let tint = |plan: &PatternPlan, i: usize| plan.step(i, "#000000").unwrap().color().to_string();
            assert_eq!(tint(&on, steps - 1), "#2a2a2a", "{steps} steps: the darkest is the ink");
            assert_ne!(tint(&off, steps - 1), "#2a2a2a", "{steps} steps: off, the darkest is the pattern's tint");
            assert_eq!(tint(&on, 0), tint(&off, 0), "{steps} steps: the lightest step is unchanged");
            let l: Vec<f64> = (0..steps).map(|i| lightness(&tint(&on, i)).unwrap()).collect();
            assert!(l.windows(2).all(|pair| pair[1] < pair[0]), "{steps} steps darken in order: {l:?}");
        }
    }

    #[test]
    fn an_inverse_tile_of_any_palette_edges_in_the_ink() {
        let plan = plan(Some(category(&["hatch-45"], background(), true)));
        let mark = plan.category(None, 0, 0, 3, "#4c78a8").unwrap().for_mark(100.0, "none", 0.0);
        assert_eq!(mark.seam(), ("#4c78a8", STACK_EDGE_W));
    }

    /// A ladder mark under the repeat threshold keeps its step's tile, which the mark clips at its edges: no flat tint, no fallback.
    #[test]
    fn a_ladder_mark_under_the_repeat_threshold_clips_its_steps_tile() {
        let plan = ladder_plan();
        for rung in 0..5 {
            let mark = ladder_fill(&plan, rung + 1, 7, 1.0);
            assert!(mark.fill.starts_with(&format!("url(#dbt-pat-c-one-ink7-{rung}-")), "slot {}: {}", rung + 1, mark.fill);
            assert_eq!(mark.stroke, INK, "the outline stays");
        }
        // Slots 1 and 13 of fourteen series are one step of the twelve-series ladder: neither falls back, so nothing collides.
        ladder_fill(&plan, 1, 14, 1.0);
        ladder_fill(&plan, 13, 14, 1.0);
        assert!(plan.finish(true).is_ok());
    }

    #[test]
    fn a_step_with_no_small_tile_draws_a_larger_one_where_the_chart_needs_one() {
        let data: serde_json::Value = serde_json::from_str(include_str!("../../assets/pattern_motifs.json")).unwrap();
        let (count, rung) = ["3", "4", "5", "6", "7", "8", "9", "10", "11", "12"]
            .iter()
            .find_map(|count| {
                let steps = data["ladders"]["one-ink"][count].as_array().unwrap();
                steps.iter().position(|step| step.get("half").is_none()).map(|rung| (count.parse::<usize>().unwrap(), rung))
            })
            .expect("a step whose half tile would break the stroke floor");
        let plan = ladder_plan();
        plan.fit_tiles(8.0);
        let mark = ladder_fill(&plan, rung + 1, count, 100.0);
        assert!(mark.fill.starts_with(&format!("url(#dbt-pat-c-one-ink{count}-{rung}-")) && !mark.fill.contains("-s50-"), "{count} series, step {rung}: no half tile, so a larger one: {}", mark.fill);
        assert!(mark.anchored);
    }

    #[test]
    fn a_ladder_tile_is_cut_from_each_bars_own_anchor_and_other_palettes_are_not() {
        assert!(ladder_fill(&ladder_plan(), 3, 7, 100.0).anchored);
        for slot in [0, 6] {
            assert!(!ladder_fill(&ladder_plan(), slot, 7, 100.0).anchored, "a flat fill has nothing to cut");
        }
        let plain = plan(Some(category(&["hatch-45"], background(), false)));
        assert!(!plain.category(None, 0, 0, 3, "#4c78a8").unwrap().for_mark(100.0, "none", 0.0).anchored);
    }

    #[test]
    fn a_ladder_takes_no_motifs_no_inverse_and_must_exist() {
        let build = |spec| PatternPlan::new("c", Some(spec), CANVAS).err();
        assert!(build(ResolvedPattern { motifs: vec!["hatch-45".into()], ..ladder_spec() }).is_some());
        assert!(build(ResolvedPattern { inverse: true, ..ladder_spec() }).is_some());
        let err = build(ResolvedPattern { ladder: Some("nope".into()), ..ladder_spec() }).unwrap();
        assert!(err.contains("unknown ladder"), "{err}");
    }


    #[test]
    fn a_ramp_steps_flat_tint_has_the_lightness_of_its_pattern() {
        let data: serde_json::Value = serde_json::from_str(include_str!("../../assets/pattern_motifs.json")).unwrap();
        for (name, count) in [("hatch-crosshatch", 6), ("hatch-crosshatch", 9), ("dots", 6), ("dots", 9), ("hatch-dots", 9)] {
            let spec = ResolvedPattern { field: "v".into(), scale: PatternKind::Sequential, motifs: vec![], ladder: None, ramp: Some(name.into()), steps: Some(count), color: None, ground: background(), inverse: false, ink: None, edge_width: None, reaches_ink: false, pins: Default::default() };
            let plan = PatternPlan::new("c", Some(spec), "#ffffff").unwrap();
            let mut previous = f64::INFINITY;
            for (i, step) in data["ramps"][name][count.to_string()].as_array().unwrap().iter().enumerate() {
                let l_star = step["L_star"].as_f64().unwrap();
                let tint = lightness(plan.step(i, "#000000").unwrap().color()).unwrap();
                assert!((tint - l_star).abs() <= 2.0, "{name}/{count} step {i}: tint L* {tint:.1} vs pattern {l_star}");
                if name != "hatch-dots" {
                    assert!(tint < previous, "{name}/{count} step {i}: tint L* {tint:.1} is not darker than step {}", i.saturating_sub(1));
                }
                previous = tint;
            }
        }
    }

    #[test]
    fn a_tinted_plan_paints_each_step_and_slot_in_the_patterns_own_flat_tint() {
        let ramp = ResolvedPattern { color: Some("#2a2a2a".into()), ..ramp(PatternKind::Sequential, "dots") };
        let patterned = PatternPlan::new("c", Some(ramp.clone()), "#fefcf9").unwrap();
        let tinted = PatternPlan::new("c", Some(ramp), "#fefcf9").unwrap().tinted();
        for i in 0..6 {
            let tint = tinted.step(i, "#000000").unwrap();
            assert!(matches!(tint, Paint::Color(_)), "step {i} draws flat");
            assert_eq!(tint.color(), patterned.step(i, "#000000").unwrap().color(), "step {i}: the tint is the pattern's flat tint");
        }
        let category = category(&["hatch-45", "dots"], background(), false);
        let (patterned, tinted) = (plan(Some(category.clone())), plan(Some(category)).tinted());
        assert_eq!(tinted.category(None, 1, 1, 2, "#335").unwrap(), Paint::Color(patterned.category(None, 1, 1, 2, "#335").unwrap().color().to_string()));
        assert!(tinted.finish(true).unwrap().is_none(), "a tinted plan defines no tile");
    }

    #[test]
    fn a_tile_draws_its_ground_then_each_kind_of_mark() {
        let lib = library();
        let hatch = tile_node("p", "k", &lib.motifs["hatch-45"], "#f00", "#fff");
        assert!(matches!(hatch.shape, Shape::Pattern { w: 8.0, h: 8.0, transform: None, .. }));
        assert_eq!(hatch.attrs.get("data-dbt-key"), Some("k"), "the tile names the key that draws it");
        let [ground, stroke] = hatch.children() else { panic!("a ground and one stroke") };
        assert_eq!((ground.bounds(), ground.attrs.get("fill")), (Some(scene::Bounds { x1: 0.0, y1: 0.0, x2: 8.0, y2: 8.0 }), Some("#fff")));
        assert_eq!(stroke.shape, Shape::Path(PathData::new().move_to(2.0, -2.0).line_to(-2.0, 2.0)));
        assert_eq!((stroke.attrs.get("stroke"), stroke.attrs.get_num("stroke-width")), (Some("#f00"), Some(1.98)));

        let dots = tile_node("p", "k", &lib.motifs["dots"], "#f00", "#fff");
        let circles: Vec<_> = dots.children()[1..].iter().map(|c| c.shape.clone()).collect();
        assert_eq!(circles, [Shape::Circle { cx: 0.0, cy: 0.0, r: 1.335 }, Shape::Circle { cx: 2.0, cy: 4.0, r: 1.335 }]);

        let blob = tile_node("p", "k", &lib.motifs["blob"], "#f00", "#fff");
        assert_eq!(blob.children()[1].shape, Shape::Path(PathData::new().move_to(0.0, 0.0).line_to(4.0, 0.0).line_to(4.0, 4.0).close()));
        assert_eq!(blob.children()[1].attrs.get("fill-rule"), Some("evenodd"));
    }

    #[test]
    fn the_hue_variant_inks_the_series_color_on_the_canvas() {
        let plan = plan(Some(category(&["hatch-45", "dots"], background(), false)));
        let paint = plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        let mark = paint.for_mark(100.0, "none", 0.0);
        assert_eq!(mark.fill, format!("url(#dbt-pat-{}-hatch-45-4c78a8-ffffff)", crate::knockout::safe_scope("c 1")));
        assert_eq!((mark.stroke.as_str(), mark.stroke_w), ("#4c78a8", 1.0));
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert!(defs.contains("fill=\"#ffffff\"/>") && defs.contains("stroke=\"#4c78a8\""), "{defs}");
        assert_eq!(paint.color(), "#d0d7e2", "the flat tint is the linear-light mix at coverage * flat_k");
    }

    #[test]
    fn the_tint_ground_is_a_dark_shade_on_a_light_tint() {
        let plan = plan(Some(category(&["hatch-45"], Ground::Named("tint".into()), false)));
        plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert!(defs.contains("fill=\"#dbe4ee\"") && defs.contains("stroke=\"#2a425c\""), "{defs}");
    }

    #[test]
    fn inverse_swaps_ink_and_ground_but_outlines_in_the_ink() {
        let plan = plan(Some(category(&["hatch-45"], background(), true)));
        let mark = plan.category(None, 0, 0, 3, "#4c78a8").unwrap().for_mark(100.0, "none", 0.0);
        assert_eq!(mark.stroke, "#4c78a8");
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert!(defs.contains("height=\"8\" fill=\"#4c78a8\"/>") && defs.contains("stroke=\"#ffffff\""), "{defs}");
        let flat = plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        assert_eq!(flat.color(), "#b1bdd1", "an inverse tint runs from the ink toward the ground");
    }

    #[test]
    fn slots_wrap_and_identical_tiles_are_defined_once() {
        let plan = plan(Some(category(&["hatch-45", "dots"], background(), false)));
        for slot in [0, 2, 0] {
            plan.category(None, slot, slot, 3, "#4c78a8").unwrap();
        }
        plan.category(None, 1, 1, 3, "#4c78a8").unwrap();
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert_eq!(defs.matches(" id=\"dbt-pat-").count(), 2, "{defs}");
        assert_eq!(defs.matches("<pattern width=\"16\" height=\"12\"").count(), 2, "one key per tile: {defs}");
    }

    #[test]
    fn a_dither_antialiases_and_draws_its_key_at_full_scale() {
        let plan = plan(Some(category(&["dither"], background(), false)));
        let paint = plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert!(defs.contains("fill-rule=\"nonzero\""), "{defs}");
        assert!(!defs.contains("crispEdges"), "crispEdges snaps each pixel to a whole device pixel, so a scaled board draws the tile nearly solid: {defs}");
        assert!(paint.for_mark(5.0, "none", 0.0).fill.starts_with("url(#"), "a 4 px period holds 1.25 repeats in 5 px");
    }

    #[test]
    fn a_swatch_is_the_slots_key_whose_pattern_crops_the_tile_under_an_ink_outline() {
        let plan = plan(Some(category(&["hatch-45", "dither"], background(), false)));
        let tiled = plan.category(None, 0, 0, 3, "#4c78a8").unwrap().swatch("none", 0.0);
        let dither = plan.category(None, 1, 1, 3, "#4c78a8").unwrap().swatch("none", 0.0);
        let key = format!("dbt-key-{}-hatch-45-4c78a8-ffffff-4c78a8", crate::knockout::safe_scope("c 1"));
        assert_eq!((tiled.fill.as_str(), tiled.stroke.as_str()), (format!("url(#{key})").as_str(), "#4c78a8"));
        assert!(dither.fill.starts_with("url(#dbt-key-"), "every slot's key follows the same size and outline");
        let defs = printed(&plan.finish(true).unwrap().unwrap());
        assert!(defs.contains(&format!("<pattern width=\"16\" height=\"12\" id=\"{key}\" patternUnits=\"userSpaceOnUse\"><g transform=\"translate(")), "{defs}");
        assert!(defs.contains("fill=\"url(#dbt-pat-"), "the key fills with the tile: {defs}");
    }

    #[test]
    fn a_mark_under_one_and_a_quarter_repeats_draws_the_tint_with_the_outline() {
        let plan = plan(Some(category(&["hatch-45"], background(), false)));
        let paint = plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        let spacing = 5.657;
        assert!(paint.for_mark(spacing * 1.25, "none", 0.0).fill.starts_with("url(#"));
        let small = paint.for_mark(spacing * 1.25 - 0.01, "#000", 2.0);
        assert_eq!((small.fill.as_str(), small.stroke.as_str(), small.stroke_w), ("#d0d7e2", "#4c78a8", 1.0));
        assert!(paint.swatch("none", 0.0).fill.starts_with("url(#"), "a legend swatch always shows the tile");
    }

    /// Under one ink (`palettes.fill_category` with the pattern's ink) a mark too small
    /// for its tile draws a flat shade of that ink, never of the series hue, and series still differ.
    #[test]
    fn under_one_ink_a_small_mark_draws_a_shade_of_the_ink_that_tells_its_series() {
        let ink = "#1f3a68";
        let mut spec = category(&["hatch-45", "dots"], background(), false);
        spec.color = Some(ink.into());
        let plan = plan(Some(spec));
        let small = |slot, hue| plan.category(None, slot, slot, 2, hue).unwrap().for_mark(1.0, "none", 0.0);
        let (first, second) = (small(0, "#e45756"), small(1, "#4c78a8"));
        assert!(first.fill.starts_with('#') && second.fill.starts_with('#'), "{first:?} {second:?}");
        assert_eq!(first.fill, small(0, "#4c78a8").fill, "the shade is the ink's, not the series hue's");
        assert_eq!((first.stroke.as_str(), second.stroke.as_str()), (ink, ink));
        assert_ne!(first.fill, second.fill, "two series keep two shades");
    }

    #[test]
    fn a_label_follows_the_tile_and_a_flat_tint_keeps_the_plain_color_rule() {
        let plan = plan(Some(category(&["hatch-45"], background(), false)));
        let paint = plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        let spacing = 5.657;
        assert_eq!(paint.for_mark(spacing * 1.25, "none", 0.0).label_on, LabelOn::LightPattern { ink: "#4c78a8".into() });
        assert_eq!(paint.for_mark(spacing * 1.25 - 0.01, "none", 0.0).label_on, LabelOn::Color);
    }

    #[test]
    fn a_mark_too_thin_for_its_tile_names_the_key_a_swatch_draws() {
        let plan = plan(Some(category(&["hatch-45"], background(), false)));
        let paint = plan.category(None, 0, 0, 3, "#4c78a8").unwrap();
        let key = paint.swatch("none", 0.0).fill;
        assert_eq!(paint.for_mark(2.0, "none", 0.0).key.map(|id| format!("url(#{id})")), Some(key));
        assert_eq!(paint.for_mark(100.0, "none", 0.0).key, None, "a tiled mark names its key on its tile");
        let solid = ladder_plan().category(None, 0, 0, 3, INK).unwrap();
        assert_eq!(solid.for_mark(100.0, "none", 0.0).key, None, "a flat fill keys by its own color");
    }

    #[test]
    fn a_plain_color_keeps_the_stroke_it_was_given() {
        let mark = Paint::Color("#abc".into()).for_mark(1.0, "#fff", 1.5);
        assert_eq!(mark, MarkPaint { fill: "#abc".into(), stroke: "#fff".into(), stroke_w: 1.5, ink: None, key: None, ink_heavy: false, anchored: false, label_on: LabelOn::Color, edge_w: 1.5, crisp: false });
    }

    #[test]
    fn a_pattern_color_replaces_the_series_hue() {
        let mut spec = category(&["hatch-45"], background(), false);
        spec.color = Some("#2b4c7e".into());
        let plan = plan(Some(spec));
        let mark = plan.category(None, 0, 0, 3, "#e45756").unwrap().for_mark(100.0, "none", 0.0);
        assert_eq!(mark.stroke, "#2b4c7e");
        assert!(printed(&plan.finish(true).unwrap().unwrap()).contains("stroke=\"#2b4c7e\""));
    }

    #[test]
    fn a_color_ground_lies_under_every_series_and_a_palette_ground_under_its_slot() {
        let spec = category(&["hatch-45"], Ground::Named("#fff3d6".into()), false);
        let flat = plan(Some(spec));
        flat.category(None, 0, 0, 3, "#4c78a8").unwrap();
        flat.category(None, 1, 1, 3, "#e45756").unwrap();
        let defs = printed(&flat.finish(true).unwrap().unwrap());
        assert_eq!(defs.matches("height=\"8\" fill=\"#fff3d6\"/>").count(), 2, "{defs}");

        let slots = Ground::Slots(vec!["#dbe4ee".into(), "#f0dede".into()]);
        let by_slot = plan(Some(category(&["hatch-45"], slots, false)));
        by_slot.category(None, 0, 0, 3, "#4c78a8").unwrap();
        by_slot.category(None, 1, 1, 3, "#4c78a8").unwrap();
        let defs = printed(&by_slot.finish(true).unwrap().unwrap());
        assert!(defs.contains("fill=\"#dbe4ee\"") && defs.contains("fill=\"#f0dede\""), "{defs}");
    }

    #[test]
    fn the_boards_ink_is_the_motif_even_on_a_ground_below_the_contrast_floor() {
        let ink = "#1f3a68";
        let motif = |board_ink: Option<&str>| {
            let spec = ResolvedPattern { color: Some(ink.into()), ink: board_ink.map(String::from), ..category(&["hatch-45"], Ground::Named("#161616".into()), false) };
            plan(Some(spec.clone())).inks(&spec, Some(0), "#000000", false).unwrap().0
        };
        assert!(dbt_charts_color::wcag_contrast(ink, "#161616").unwrap() < PATTERN_INK_MIN_CONTRAST);
        assert_eq!(motif(Some(ink)), ink);
        assert_ne!(motif(None), ink, "any other ink under the floor is redrawn");
    }

    #[test]
    fn ink_on_a_colored_ground_keeps_its_color_when_it_contrasts_and_flips_light_when_it_does_not() {
        let slots = Ground::Slots(vec!["#16263d".into(), "#dbe4ee".into(), "#2b4c7e".into()]);
        let mut spec = category(&["hatch-45"], slots, false);
        spec.color = Some("#2b4c7e".into());
        let plan = plan(Some(spec));
        // The tile id ends in its marks' color and its bed: `...-<marks>-<bed>`.
        let motif = |slot: usize| {
            let Paint::Pattern(pattern) = plan.category(None, slot, slot, 3, "#000000").unwrap() else { unreachable!() };
            format!("#{}", pattern.tile.unwrap().id.rsplit('-').nth(1).unwrap())
        };
        for slot in 0..3 {
            let paint = plan.category(None, slot, slot, 3, "#000000").unwrap().for_mark(100.0, "none", 0.0);
            assert_eq!(paint.seam(), ("#2b4c7e", STACK_EDGE_W), "slot {slot}: the line stays the pattern color");
        }
        assert_eq!(motif(1), "#2b4c7e", "a light ground keeps the pattern color");
        for slot in [0, 2] {
            let ink = motif(slot);
            let ground = ["#16263d", "", "#2b4c7e"][slot];
            assert!(dbt_charts_color::wcag_contrast(&ink, ground).unwrap() >= PATTERN_INK_MIN_CONTRAST, "slot {slot}: {ink} on {ground}");
            assert!(lightness(&ink).unwrap() > lightness(ground).unwrap(), "slot {slot}: a dark ground takes a light motif");
        }
    }

    #[test]
    fn the_background_ground_never_adjusts_the_ink() {
        let mut spec = category(&["hatch-45"], background(), false);
        spec.color = Some("#ffffff".into());
        let plan = PatternPlan::with_library(library(), "c 1", Some(spec), "#ffffff").unwrap();
        assert_eq!(plan.category(None, 0, 0, 3, "#000000").unwrap().for_mark(100.0, "none", 0.0).stroke, "#ffffff");
    }

    #[test]
    fn a_ground_palette_shorter_than_the_series_is_an_error() {
        let slots = Ground::Slots(vec!["#dbe4ee".into()]);
        let plan = plan(Some(category(&["hatch-45"], slots, false)));
        let err = plan.category(None, 1, 1, 3, "#4c78a8").unwrap_err();
        assert!(err.contains("fewer than the series count"), "{err}");
    }

    #[test]
    fn no_pattern_means_the_plain_hue() {
        let plan = plan(None);
        assert!(!plan.is_active());
        assert_eq!(plan.category(None, 3, 3, 3, "#abc").unwrap(), Paint::Color("#abc".into()));
        assert!(plan.finish(true).unwrap().is_none());
    }

    #[test]
    fn a_sequential_value_falls_in_one_of_six_equal_intervals() {
        let plan = plan(Some(ramp(PatternKind::Sequential, "seq")));
        let bins: Vec<usize> = [0.0, 0.16, 0.17, 0.5, 0.83, 0.84, 1.0].iter().map(|v| plan.step_of(*v, 0.0, 1.0).unwrap()).collect();
        assert_eq!(bins, [0, 0, 1, 3, 4, 5, 5]);
        assert_eq!(plan.step_of(7.0, 7.0, 7.0).unwrap(), 0);
    }

    #[test]
    fn a_diverging_value_bins_by_its_share_of_the_larger_magnitude() {
        let plan = plan(Some(ramp(PatternKind::Diverging, "div")));
        let at = |v: f64| plan.step_of(v, -10.0, 4.0).unwrap();
        assert_eq!([at(-10.0), at(-6.0), at(-3.0), at(0.0), at(1.0), at(4.0)], [0, 1, 2, 3, 4, 5]);
        assert_eq!(at(10.0), 6);
    }

    #[test]
    fn an_even_diverging_ramp_splits_each_side_and_puts_zero_on_the_positive_side() {
        let mut spec = ramp(PatternKind::Diverging, "div");
        spec.steps = Some(4);
        let plan = plan(Some(spec));
        let at = |v: f64| plan.step_of(v, -10.0, 10.0).unwrap();
        assert_eq!([at(-10.0), at(-4.0), at(0.0), at(4.0), at(10.0)], [0, 1, 2, 2, 3]);
    }

    #[test]
    fn a_ramp_step_flips_its_own_inverse_with_the_authors() {
        let mut spec = ramp(PatternKind::Sequential, "seq");
        spec.inverse = true;
        let plan = plan(Some(spec));
        // Step 0 is not inverse in the ramp; the author's inverse draws it on the ink.
        plan.step(0, "#4c78a8").unwrap();
        assert!(printed(&plan.finish(true).unwrap().unwrap()).contains("height=\"60\" fill=\"#4c78a8\"/>"));
    }

    #[test]
    fn construction_refuses_an_unknown_motif_and_a_ramp_of_the_wrong_length() {
        let build = |spec| PatternPlan::with_library(library(), "c", Some(spec), "#fff");
        assert!(build(category(&["nope"], background(), false)).err().unwrap().contains("unknown motif"));
        assert!(build(category(&[], background(), false)).err().unwrap().contains("at least one motif"));
        let mut thirteen = ramp(PatternKind::Sequential, "seq");
        thirteen.steps = Some(13);
        assert!(build(thirteen).err().unwrap().contains("no 13-step form"));
        let mut unstepped = ramp(PatternKind::Sequential, "seq");
        unstepped.steps = None;
        assert!(build(unstepped).err().unwrap().contains("needs `steps`"));
        assert!(build(ramp(PatternKind::Sequential, "gone")).err().unwrap().contains("unknown ramp"));
    }

    fn grid(shape: DotShape) -> Lattice {
        Lattice { tile: (10.0, 10.0), dots: vec![Dot { center: (5.0, 5.0), shape }] }
    }

    fn touched(lattice: &Lattice, clear: Clearance) -> Vec<(f64, f64)> {
        let region = scene::Bounds { x1: 0.0, y1: 0.0, x2: 30.0, y2: 30.0 };
        let mut at: Vec<_> = lattice.touched((0.0, 0.0), &region, &[clear]).iter().map(|dot| dot.center).collect();
        at.sort_by(|a, b| a.partial_cmp(b).unwrap());
        at
    }

    fn boxed(x1: f64, y1: f64, x2: f64, y2: f64) -> Clearance {
        Clearance::Box(scene::Bounds { x1, y1, x2, y2 })
    }

    #[test]
    fn a_box_grazing_a_dot_touches_it_and_one_just_clear_does_not() {
        let circles = grid(DotShape::Circle(2.0));
        assert_eq!(touched(&circles, boxed(7.0, 4.0, 8.0, 6.0)), vec![(5.0, 5.0)], "the box's edge meets the dot's");
        assert!(touched(&circles, boxed(7.01, 4.0, 8.0, 6.0)).is_empty(), "0.01 px clear");
        let squares = grid(DotShape::Square(4.0));
        assert_eq!(touched(&squares, boxed(7.0, 4.0, 8.0, 6.0)), vec![(5.0, 5.0)]);
        assert!(touched(&squares, boxed(7.01, 4.0, 8.0, 6.0)).is_empty());
    }

    #[test]
    fn a_circle_is_touched_by_a_box_corner_only_within_its_radius() {
        let circles = grid(DotShape::Circle(2.0));
        assert!(touched(&circles, boxed(6.5, 6.5, 9.0, 9.0)).is_empty(), "the corner is 2.12 px from the center");
        assert_eq!(touched(&circles, boxed(6.4, 6.4, 9.0, 9.0)), vec![(5.0, 5.0)]);
        let squares = grid(DotShape::Square(4.0));
        assert_eq!(touched(&squares, boxed(6.5, 6.5, 9.0, 9.0)), vec![(5.0, 5.0)], "a square's corner reaches it");
    }

    #[test]
    fn a_capsule_touches_the_dots_within_half_its_width_of_its_segment() {
        let along = Clearance::Capsule { from: (-5.0, 10.0), to: (35.0, 10.0), width: 4.0 };
        assert_eq!(touched(&grid(DotShape::Circle(2.0)), along).len(), 0, "5 px from both rows of dots: 2 + 2 < 5");
        let near = Clearance::Capsule { from: (-5.0, 9.0), to: (35.0, 9.0), width: 4.0 };
        assert_eq!(touched(&grid(DotShape::Circle(2.0)), near).len(), 3, "the row of dots 4 px away: 2 + 2");
        let squares = Clearance::Capsule { from: (-5.0, 9.0), to: (35.0, 9.0), width: 4.0 };
        assert_eq!(touched(&grid(DotShape::Square(4.0)), squares).len(), 3, "a square's edge is 2 px from the segment");
        let end = Clearance::Capsule { from: (5.0, 9.0), to: (5.0, 9.0), width: 3.9 };
        assert!(touched(&grid(DotShape::Square(4.0)), end).is_empty(), "a round end 0.05 short of the edge");
    }

    #[test]
    fn a_polygon_touches_the_dots_it_covers_or_crosses() {
        let triangle = || Clearance::Polygon(vec![(0.0, 0.0), (18.0, 0.0), (0.0, 18.0)]);
        assert_eq!(touched(&grid(DotShape::Circle(2.0)), triangle()), vec![(5.0, 5.0), (5.0, 15.0), (15.0, 5.0)]);
        let inside = Clearance::Polygon(vec![(4.0, 4.0), (6.0, 4.0), (6.0, 6.0), (4.0, 6.0)]);
        assert_eq!(touched(&grid(DotShape::Square(4.0)), inside).len(), 1, "a polygon inside a dot");
    }

    #[test]
    fn a_dot_of_a_repeating_tile_is_found_in_every_repeat_of_the_region() {
        let lattice = Lattice { tile: (10.0, 10.0), dots: vec![Dot { center: (5.0, 5.0), shape: DotShape::Circle(1.0) }] };
        let all = lattice.touched((3.0, 0.0), &scene::Bounds { x1: 0.0, y1: 0.0, x2: 30.0, y2: 10.0 }, &[boxed(0.0, 0.0, 30.0, 10.0)]);
        assert_eq!(all.iter().map(|dot| dot.center.0).collect::<Vec<_>>(), vec![8.0, 18.0, 28.0]);
    }
}
