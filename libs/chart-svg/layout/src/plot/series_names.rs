//! In-plot series names: each series' name set horizontally beside its own line, or
//! inside its own band on an area chart. Pure and deterministic. Candidates are scored
//! with `placement`'s geometry, obstacle model and ownership test; a placed name becomes
//! an obstacle for the names after it.

use crate::plot::placement::{
    nearer_foreign, path_distance, segment_beyond, segment_box_distance, Field, Obstacle, EPS, LINE_PAD,
};
use crate::vega_bounds::Bounds;
use diagnostic::{codes, Diagnostic};
use serde_json::json;
use std::cell::{OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

pub mod curve;

/// A name whose line rises or falls less than this across it, in font sizes, reads best straight:
/// a short name on a slope, or a name centered on a peak.
const LEVEL_RISE_FONT_SIZES: f64 = 0.25;
/// A straight name whose line rises or falls at least this across it, in font sizes, leans off
/// its line: a name along the line reads better wherever one fits.
const LEAN_RISE_FONT_SIZES: f64 = 0.1;
/// A peak or dip counts as a crest once it stands this far past one side of a name, in font
/// sizes: shallower is a wiggle.
const CREST_FONT_SIZES: f64 = 0.5;
/// How much further than the nearest a name along its line may stand off it, in font sizes.
const OFFS: [f64; 4] = [0.0, 0.25, 0.5, 0.75];
/// A line turning more than this at one point has a corner a name along it would round.
const CORNER_DEGREES: f64 = 30.0;
/// The most a glyph of a name along its line tilts, in degrees: steeper, the name stays straight.
const MAX_TILT_DEGREES: f64 = 40.0;
/// A glyph whose path tilts up to this many degrees past `MAX_TILT_DEGREES` is drawn at the cap,
/// so a name stays tight on its line: a difference this small doesn't show. Steeper, the name
/// stays straight.
const TILT_CLAMP_DEGREES: f64 = 3.0;
/// The most x positions tried per series.
const MAX_SAMPLES: usize = 64;
/// Air between a line's clearance (`LINE_PAD`) and the name set beside it.
const NAME_GAP: f64 = 1.0;
/// A band never thicker than this cannot be read at all.
const TOO_THIN: f64 = 2.0;
/// How many times farther than its own line a name keeps from every other: nearer than that, it reads as either's.
const CLEARLY_OWN: f64 = 1.5;
/// Scores are bucketed to this many pixels so near-equal spots tie and a later term decides.
const STEP: f64 = 2.0;
/// A name keeps this share of the plot width from each side, or a label height if larger:
/// names stacked against a side look crowded.
const SIDE_SHARE: f64 = 0.04;
/// Names this share of the plot width apart count as clearly spread; farther is no better.
const SPREAD_CAP_SHARE: f64 = 1.0 / 3.0;
/// The x distance between names that separates one spread step from the next.
const SPREAD_STEP_SHARE: f64 = 0.05;
/// A name's line running alone this many font sizes past each end is as clearly its own as farther.
const ALONE_CAP_FONT_SIZES: f64 = 4.0;
/// Stands in for "no other series" when ranking clearance.
const FAR: f64 = 1e6;

/// `WARN-DIRECT-OVERLAY-COLLIDES`: `names` found no clear spot and are drawn where they overlap least.
pub fn warn_collisions(chart_id: &str, names: &[&str]) {
    if !names.is_empty() {
        diagnostic::warn(Diagnostic::new(
            &codes::WARN_DIRECT_OVERLAY_COLLIDES,
            [
                ("chart_id", json!(chart_id)),
                ("names", json!(names.join(", "))),
            ],
        ));
    }
}

/// What a name is set against.
pub enum Geometry {
    /// The runs of a polyline in plot pixels, ascending in x; nothing is drawn between runs.
    Line(Vec<Vec<(f64, f64)>>),
    /// Runs of `(x, y_hi, y_lo)`, ascending in x; `y_hi` is the band's upper (smaller y) edge.
    Band(Vec<(f64, f64, f64)>),
}

/// A stacked series' vertices as band runs: each `(x, y, y')` with its edges ordered, and the
/// vertices a link's imputed rows pile at one x merged into the widest span.
pub fn band_of(runs: &[Vec<(f64, f64, f64)>]) -> Vec<(f64, f64, f64)> {
    let mut band: Vec<(f64, f64, f64)> = Vec::new();
    for &(x, a, b) in runs.iter().flatten() {
        let (hi, lo) = (a.min(b), a.max(b));
        match band.last_mut() {
            Some(last) if last.0 == x => (last.1, last.2) = (last.1.min(hi), last.2.max(lo)),
            _ => band.push((x, hi, lo)),
        }
    }
    band
}

/// The ink a series' name takes inside its own band: the series ink stretched until it reads on the band's fill
/// laid over the `canvas`, which is the ground the name is set on.
pub fn band_ink(ink: &str, fill: &str, fill_opacity: f64, canvas: &str) -> Result<String, String> {
    use crate::plot::constants as c;
    let (fr, fg, fb, _) = dbt_charts_color::parse_css_color(fill)?;
    let (cr, cg, cb, _) = dbt_charts_color::parse_css_color(canvas)?;
    let (gr, gg, gb, _) = dbt_charts_color::composite_over((fr, fg, fb, fill_opacity), (cr, cg, cb, 1.0));
    let ground = dbt_charts_color::rgb01_to_hex(gr, gg, gb);
    let (floor, stretch) = if dbt_charts_color::is_light_canvas(&ground)? {
        (c::SERIES_NAME_DARK_INK_MIN_CONTRAST, c::SERIES_NAME_DARK_INK_CHROMA_STRETCH)
    } else {
        (c::SERIES_NAME_LIGHT_INK_MIN_CONTRAST, c::SERIES_NAME_LIGHT_INK_CHROMA_STRETCH)
    };
    dbt_charts_color::colorful_readable_ink(ink, &ground, floor, stretch)
}

/// What fills an area's band: the mark's `on` and the paint and opacity it draws in.
#[derive(Clone, Debug, PartialEq)]
pub struct BandFill {
    pub on: crate::pattern::LabelOn,
    pub paint: String,
    pub opacity: f64,
}

/// The ink a series' name `b` takes inside its band `runs`, and the ground it stands on. On a light tile or an open fill
/// it is the series `ink` as it reads on the canvas, and on solid ink the canvas. Where a tile holds the name's middle
/// it stands on a ground, as a bar's value does: the canvas under a light tile, the tile's ink under a dark one, where
/// it takes the more contrasting of the canvas and the `neutral` text ink.
pub fn band_name(fill: &BandFill, ink: &str, b: &Bounds, runs: &[(f64, f64, f64)], (canvas, font_size): (&str, f64), neutral: impl FnOnce() -> Result<String, Diagnostic>) -> Result<(String, Option<scene::Node>), Diagnostic> {
    use crate::pattern::LabelOn;
    let held = match &fill.on {
        LabelOn::DarkPattern { .. } | LabelOn::LightPattern { .. } => {
            let (hi, lo) = band_window(b, runs);
            (hi..=lo).contains(&((b.y1 + b.y2) / 2.0)).then(|| scene::Bounds { x1: runs[0].0, y1: hi, x2: runs[runs.len() - 1].0, y2: lo })
        }
        _ => None,
    };
    let on_canvas = || band_ink(ink, canvas, 1.0, canvas).map_err(diagnostic::diag::err_internal);
    let Some(band) = held else {
        let ink = match &fill.on {
            LabelOn::LightPattern { .. } | LabelOn::Canvas => on_canvas()?,
            LabelOn::Ink => canvas.to_string(),
            LabelOn::Color | LabelOn::DarkPattern { .. } => band_ink(ink, &fill.paint, fill.opacity, canvas).map_err(diagnostic::diag::err_internal)?,
        };
        return Ok((ink, None));
    };
    let (ground_ink, ground) = crate::plot::bar_labels::pattern_ground(&fill.on, &neutral()?, canvas)?;
    let ink = if matches!(fill.on, LabelOn::LightPattern { .. }) { on_canvas()? } else { ground_ink };
    Ok((ink, Some(crate::plot::bar_labels::ground_node(&ground, &(*b).into(), &band, font_size))))
}

pub struct Name {
    /// Tells the series apart: a line name is judged against every other owner's runs.
    pub owner: usize,
    /// The name's ink box size.
    pub size: (f64, f64),
    pub text: String,
    /// Where each `char` of `text` starts and the last ends, along the name: `size.0` last.
    pub edges: Vec<f64>,
    pub geometry: Geometry,
    /// `key.direct.overlay_x`: the plot-pixel x the author wants this name set at. An acceptable spot
    /// there beats every other; with none, the name takes the usual search.
    pub prefer_x: Option<f64>,
    /// The names share one ink, so place alone ties each to its line.
    pub one_ink: bool,
}

/// Each glyph's center and angle, with its turned ink.
pub type Glyphs = Vec<(curve::Glyph, curve::Quad)>;

#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The ink box; around every glyph when the name follows its line.
    pub b: Bounds,
    /// Set when the name runs along its line, glyph by glyph; `None` draws it straight in `b`.
    pub glyphs: Option<Glyphs>,
}

impl Spot {
    /// The boxes the name's ink fills: one per glyph along a line, else `b`.
    pub fn boxes(&self) -> Vec<Bounds> {
        match &self.glyphs {
            Some(glyphs) => glyphs.iter().map(|(_, q)| curve::quad_bounds(q)).collect(),
            None => vec![self.b],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Placed(Spot),
    /// No clear spot: the least-overlapping spot, to draw and warn about.
    Collides(Spot),
    /// The band is never as tall as the text: the caller names it in the key beside the plot.
    Thin,
    /// The band is never thicker than `TOO_THIN`: the caller names it in the key beside the plot.
    TooThin,
}

#[derive(Clone)]
struct Cand {
    b: Bounds,
    glyphs: Option<Glyphs>,
    /// Below its line rather than above it; a band name is neither.
    below: bool,
    /// Pixels the box overflows its room or fit, or the line strokes it touches.
    misfit: f64,
    /// Nearer another series than its own.
    foreign: bool,
    /// Straight beside a stretch of its line that rises or falls across it.
    askew: bool,
    /// Straight beside a stretch that rises or falls a little across it, short of `askew`.
    leans: bool,
    /// How far the peak or dip a straight name sits over stands out from its line within a name's
    /// width on each side; 0 for none.
    crest: f64,
    overlap: f64,
    /// Pixels to the nearest other series, mark or placed name, all around the box.
    clear: f64,
    /// Over a stretch where another line runs with its own (`runs_together`).
    shares: bool,
    /// How far past each end of the name its line still runs alone, up to `ALONE_CAP_FONT_SIZES`: a name
    /// centered on its line's stretch alone reads as that line's, one beside a crossing does not. `FAR`
    /// where the name does not seat by its own stretch (`own_stretch`).
    alone: f64,
    /// How much gridline runs through the ink: a level name along a gridline is worst.
    grid: f64,
    /// A band's thickness under the box's center; 0 for a line name.
    thick: f64,
    /// Set at the name's `prefer_x`.
    preferred: bool,
    /// A preferred spot centered on its x, the way a label sits over its value.
    centered: bool,
    /// How far a preferred spot sits from the name centered on its x at its usual height: the
    /// lift a centered spot needs to clear its line, or half the name's width for a spot aligned
    /// to one side; 0 for every other spot.
    moved: f64,
    /// How much further off its line than the nearest a name along it stands.
    off: f64,
}

impl Cand {
    /// Where the name reads from: its middle glyph along a line, else its box's center.
    fn center(&self) -> (f64, f64) {
        match &self.glyphs {
            Some(glyphs) => glyphs[glyphs.len() / 2].0.at,
            None => Law::center(&self.b),
        }
    }

    fn acceptable(&self) -> bool {
        self.misfit < EPS && !self.foreign && self.overlap < EPS
    }

    /// The seat with `obstacles` added to what it is scored against: what it covers and clears of them.
    fn among(self, obstacles: &[Obstacle]) -> Cand {
        let inks: Option<Vec<curve::Quad>> = self.glyphs.as_ref().map(|glyphs| glyphs.iter().map(|(_, q)| *q).collect());
        let area = |o: &Obstacle| match &inks {
            Some(inks) => ink_overlap(inks, o),
            None => o.overlap(&self.b),
        };
        let gap = |o: &Obstacle| match &inks {
            Some(inks) => inks.iter().map(|q| o.gap(&curve::quad_bounds(q))).fold(FAR, f64::min),
            None => o.gap(&self.b),
        };
        let (mut overlap, mut clear, mut grid) = (self.overlap, self.clear, self.grid);
        for o in obstacles {
            if o.faint {
                grid += area(o);
            } else if o.hard() && o.stroke.is_none() {
                // The boxes a name keeps off: strokes are the runs' business, fills and gridlines may be crossed.
                overlap += area(o);
                clear = clear.min(gap(o));
            }
        }
        Cand { overlap, clear, grid, ..self }
    }
}

fn cmp_eps(a: f64, b: f64) -> Ordering {
    if (a - b).abs() < EPS {
        Ordering::Equal
    } else {
        a.total_cmp(&b)
    }
}

/// The names of one plot against its `field`, with each name's seats worked out as they are first
/// asked for: every pass over the names, straight or along their lines, reads the same seats.
pub struct SeriesNames<'a> {
    names: &'a [Name],
    field: &'a Field,
    worked: Vec<Worked<'a>>,
}

impl<'a> SeriesNames<'a> {
    pub fn of(names: &'a [Name], field: &'a Field) -> Self {
        SeriesNames { names, field, worked: names.iter().map(|n| Worked::of(n, names, field)).collect() }
    }

    /// Places every name against the field. The name with the fewest acceptable spots goes first;
    /// each placed name is an obstacle for the rest.
    ///
    /// A name with an acceptable spot at its `prefer_x` goes before the rest, so no other name's
    /// pick takes the spot first.
    ///
    /// Among acceptable spots the law is, in order: the spot at the name's `prefer_x`, if any; not
    /// against a plot side (`Law::inset`); not straight beside a slope; centered on the stretch its
    /// line runs alone, by half the label height, up to `ALONE_CAP_FONT_SIZES` each side; along its line or
    /// beside a level stretch, not straight beside a stretch that leans; straight over the peak or dip of its
    /// line that stands out most; a band name centered where its band is thickest; the most open room
    /// around the box, by the label height; above its line where the name prefers above; the least
    /// gridline under the ink; farthest in x from names already placed; a name along its line
    /// nearest it; highest above the plot's baseline; then nearest the plot's center,
    /// leftmost, topmost.
    pub fn place(&self, follow: bool) -> Vec<Outcome> {
        let (names, worked, field) = (self.names, &self.worked, self.field);
        let mut placed: Vec<Obstacle> = vec![];
        let mut out: Vec<Option<Outcome>> = names.iter().map(unreadable_band).collect();
        let mut order: Vec<(bool, usize, usize)> = (0..names.len())
            .filter(|&i| out[i].is_none())
            .map(|i| {
                let cands = candidates(&names[i], &worked[i], &placed, follow);
                (
                    !cands.iter().any(|c| c.preferred && c.acceptable()),
                    cands.iter().filter(|c| c.acceptable()).count(),
                    i,
                )
            })
            .collect();
        order.sort_unstable();
        let mut named: Vec<Bounds> = vec![];
        for (_, _, i) in order {
            let cands = candidates(&names[i], &worked[i], &placed, follow);
            let law = Law::new(field.plot, names[i].size.1, &named);
            let best = cands
                .iter()
                .reduce(|a, b| if law.beats(b, a) { b } else { a })
                .expect("a name has candidates");
            let spot = Spot {
                b: best.b,
                glyphs: best.glyphs.clone(),
            };
            named.push(spot.b);
            placed.extend(spot.boxes().into_iter().map(Obstacle::label));
            out[i] = Some(if best.acceptable() {
                Outcome::Placed(spot)
            } else {
                Outcome::Collides(spot)
            });
        }
        out.into_iter()
            .map(|o| o.expect("every name has an outcome"))
            .collect()
    }
}

/// Names follow their lines only where they all still clear: a name along its line takes no spot
/// another name needed. Under `auto`, which chooses between the plot and its fallback by straight
/// names alone, a name along its line never turns a chart from one to the other either.
pub fn follow_where_clear(place: impl Fn(bool) -> Vec<Outcome>, auto: bool) -> Vec<Outcome> {
    let collides = |out: &[Outcome]| out.iter().any(|o| matches!(o, Outcome::Collides(_)));
    let straight = place(false);
    if collides(&straight) {
        return if auto { straight } else { place(true) };
    }
    Some(place(true))
        .filter(|along| !collides(along))
        .unwrap_or(straight)
}

fn unreadable_band(n: &Name) -> Option<Outcome> {
    let Geometry::Band(runs) = &n.geometry else {
        return None;
    };
    let thickest = runs.iter().map(|r| r.2 - r.1).fold(0.0, f64::max);
    if thickest <= TOO_THIN {
        Some(Outcome::TooThin)
    } else if thickest < n.size.1 {
        Some(Outcome::Thin)
    } else {
        None
    }
}

/// Every data x, plus evenly spaced ones up to `MAX_SAMPLES` (or an even thinning of a longer series).
fn sample_xs(data: &[f64]) -> Vec<f64> {
    let (first, last) = (data[0], data[data.len() - 1]);
    let mut xs: Vec<f64> = if data.len() >= MAX_SAMPLES {
        (0..MAX_SAMPLES)
            .map(|k| data[k * (data.len() - 1) / (MAX_SAMPLES - 1)])
            .collect()
    } else {
        let extra = MAX_SAMPLES - data.len();
        data.iter()
            .copied()
            .chain((0..extra).map(|k| first + (last - first) * (k as f64 + 0.5) / extra as f64))
            .collect()
    };
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    xs
}

/// The piecewise-linear value of ascending `(x, y)` points at `x`, held flat past either end.
/// The height at `x` of the polyline through `pts`, ascending in x, held level past its ends.
fn lerp_at(pts: &[(f64, f64)], x: f64) -> f64 {
    if pts.len() == 1 {
        return pts[0].1;
    }
    let k = pts.partition_point(|p| p.0 < x).clamp(1, pts.len() - 1);
    let (a, b) = (pts[k - 1], pts[k]);
    if (b.0 - a.0).abs() < EPS {
        a.1
    } else {
        a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
    }
}

fn run_box_distance(run: &[(f64, f64)], b: &Bounds) -> f64 {
    match run {
        [only] => segment_box_distance(*only, *only, b),
        _ => {
            let mut best = f64::INFINITY;
            for w in run.windows(2) {
                if !segment_beyond(w[0], w[1], b, best) {
                    best = best.min(segment_box_distance(w[0], w[1], b));
                }
            }
            best
        }
    }
}

fn runs_box_distance(runs: &[Vec<(f64, f64)>], b: &Bounds) -> f64 {
    runs.iter()
        .map(|run| run_box_distance(run, b))
        .fold(f64::INFINITY, f64::min)
}

/// The height of the run under `x`, nearest run's end where none covers it.
fn runs_y_at(runs: &[Vec<(f64, f64)>], x: f64) -> f64 {
    let run = runs
        .iter()
        .filter(|r| !r.is_empty())
        .min_by(|a, b| {
            let off = |r: &Vec<(f64, f64)>| (r[0].0 - x).max(x - r[r.len() - 1].0).max(0.0);
            off(a).total_cmp(&off(b))
        })
        .expect("a named line has a point");
    lerp_at(run, x)
}

/// How far `own` stands above or below `other` at `x`, where both run.
fn gap_at(own: &[Vec<(f64, f64)>], other: &[Vec<(f64, f64)>], x: f64) -> Option<f64> {
    let at = |runs: &[Vec<(f64, f64)>]| runs.iter().find(|r| r[0].0 <= x && x <= r[r.len() - 1].0).map(|r| lerp_at(r, x));
    at(own).zip(at(other)).map(|(a, b)| a - b)
}

/// Another series' line beside a name's own.
struct Other<'a> {
    runs: &'a [Vec<(f64, f64)>],
    /// `gap_at` at every vertex of either line, ascending in x.
    gaps: Vec<(f64, Option<f64>)>,
}

impl<'a> Other<'a> {
    fn of(own: &[Vec<(f64, f64)>], runs: &'a [Vec<(f64, f64)>]) -> Self {
        let mut xs: Vec<f64> = own.iter().chain(runs).flatten().map(|p| p.0).collect();
        xs.sort_by(f64::total_cmp);
        Other { runs, gaps: xs.into_iter().map(|x| (x, gap_at(own, runs, x))).collect() }
    }
}

/// Whether `other` runs within `within` pixels of `own` anywhere from `x1` to `x2`, or crosses it there: a name over that
/// stretch reads as either line's. Measured at the ends and at every vertex of either line between them; two lines that
/// swap sides between two of those cross, however far apart they are at each.
fn runs_together(own: &[Vec<(f64, f64)>], other: &Other, x1: f64, x2: f64, within: f64) -> bool {
    let from = other.gaps.partition_point(|(x, _)| x.total_cmp(&x1) != Ordering::Greater);
    let between = other.gaps[from..].iter().take_while(|(x, _)| x.total_cmp(&x2) == Ordering::Less).filter(|(x, _)| x1 < *x && *x < x2).map(|(_, gap)| *gap);
    let mut before: Option<f64> = None;
    for gap in [gap_at(own, other.runs, x1)].into_iter().chain(between).chain([gap_at(own, other.runs, x2)]) {
        if gap.is_some_and(|gap| gap.abs() < within || before.is_some_and(|before| before.signum() != gap.signum())) {
            return true;
        }
        before = gap;
    }
    false
}

/// A name ranks by how far past its ends its line stays alone; a seat beside a shared stretch (`Cand::shares`) ranks
/// after every other but stays acceptable, so a crowded plot keeps its names.
fn own_stretch(n: &Name, own: &[Vec<(f64, f64)>], others: &[Other], c: Cand) -> Cand {
    let font = n.size.1;
    let alone = alone_past(own, others, (c.b.x1, c.b.x2), font / 2.0, ALONE_CAP_FONT_SIZES * font);
    Cand { alone, ..c }
}

/// How far past each end of `x1..x2` `own` runs clear of every line in `others` (`runs_together`), up to `cap`.
fn alone_past(own: &[Vec<(f64, f64)>], others: &[Other], (x1, x2): (f64, f64), within: f64, cap: f64) -> f64 {
    let mut d = 0.0;
    while d < cap && !others.iter().any(|other| runs_together(own, other, x1 - d - STEP, x2 + d + STEP, within)) {
        d += STEP;
    }
    d.min(cap)
}

fn runs_distance(runs: &[Vec<(f64, f64)>], p: (f64, f64)) -> f64 {
    runs.iter()
        .map(|run| path_distance(run, p))
        .fold(f64::INFINITY, f64::min)
}

/// How far `b` sticks out of `room`, in pixels.
fn overflow(b: &Bounds, room: &Bounds) -> f64 {
    (room.x1 - b.x1).max(0.0)
        + (b.x2 - room.x2).max(0.0)
        + (room.y1 - b.y1).max(0.0)
        + (b.y2 - room.y2).max(0.0)
}

/// The area the obstacle `o`, padded, shares with the boxes around `inks` that it truly meets.
fn ink_overlap(inks: &[curve::Quad], o: &Obstacle) -> f64 {
    inks.iter()
        .map(|q| (q, o.overlap(&curve::quad_bounds(q))))
        .filter(|(q, area)| *area > 0.0 && curve::quad_meets_box(q, &o.b.expand(o.pad)))
        .map(|(_, area)| area)
        .sum()
}

/// How near `runs` come to the ink `q`, where nearer than `within`; `within` otherwise.
fn runs_ink_distance(runs: &[Vec<(f64, f64)>], q: &curve::Quad, within: f64) -> f64 {
    // The ink lies inside its box, so the box's distance bounds the ink's from below: a segment
    // no nearer by box than the best so far needs no exact test.
    let b = curve::quad_bounds(q);
    let mut best = within;
    for run in runs {
        let segments: Vec<((f64, f64), (f64, f64))> = match run.as_slice() {
            [only] => vec![(*only, *only)],
            _ => run.windows(2).map(|w| (w[0], w[1])).collect(),
        };
        for (a, c) in segments {
            if !segment_beyond(a, c, &b, best) && segment_box_distance(a, c, &b) < best {
                best = best.min(curve::quad_segment_distance(q, a, c));
            }
        }
    }
    best
}

/// The boxes anchored at `x` (left, center and right aligned) for each box top in `tops`.
fn boxes(x: f64, tops: &[f64], (w, h): (f64, f64)) -> Vec<Bounds> {
    tops.iter()
        .flat_map(|&y| [x, x - w / 2.0, x - w].map(|x1| Bounds::new(x1, y, x1 + w, y + h)))
        .collect()
}

/// Every seat of `n`, scored against its field and the names `placed` so far.
fn candidates(n: &Name, worked: &Worked, placed: &[Obstacle], follow: bool) -> Vec<Cand> {
    let field = worked.field;
    let plot = Bounds::new(0.0, 0.0, field.plot.0, field.plot.1);
    match &n.geometry {
        Geometry::Line(runs) => {
            let data: Vec<f64> = runs.iter().flatten().map(|p| p.0).collect();
            let extent = Bounds::new(
                data[0].max(plot.x1),
                plot.y1,
                data[data.len() - 1].min(plot.x2),
                plot.y2,
            );
            let (others, clearly) = (worked.others.as_slice(), if n.one_ink { CLEARLY_OWN } else { 1.0 });
            // At an author's x a name stands off its line over the box's whole width, not just at
            // x, and by the pad measured square to the line, so a sloped line lifts it. Each spot
            // scores how far it moved from centered at its usual height: the lift plus any
            // sideways shift, and the smaller move wins.
            let stood_off = |x: f64| {
                let run = runs.iter().find(|r| r[0].0 <= x && x <= r[r.len() - 1].0)?;
                let line = move |e: f64| lerp_at(run, e);
                let (w, h, pad) = (n.size.0, n.size.1, LINE_PAD + NAME_GAP);
                let y = line(x);
                let spots = [x - w / 2.0, x, x - w].into_iter().flat_map(move |x1| {
                    let x2 = x1 + w;
                    let mut pts: Vec<(f64, f64)> = run
                        .iter()
                        .copied()
                        .filter(|p| p.0 > x1 && p.0 < x2)
                        .collect();
                    pts.insert(0, (x1, line(x1)));
                    pts.push((x2, line(x2)));
                    let slope = pts
                        .windows(2)
                        .filter(|s| s[1].0 - s[0].0 > EPS)
                        .map(|s| ((s[1].1 - s[0].1) / (s[1].0 - s[0].0)).abs())
                        .fold(0.0, f64::max);
                    let gap = pad * (1.0 + slope * slope).sqrt();
                    let (lo, hi) = pts
                        .iter()
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                            (lo.min(p.1), hi.max(p.1))
                        });
                    let shift = ((x1 + x2) / 2.0 - x).abs();
                    let (above, below) = (lo - gap - h, hi + gap);
                    [(above, y - pad - h - above, false), (below, below - (y + pad), true)]
                        .map(|(top, lift, below)| (Bounds::new(x1, top, x2, top + h), lift + shift, below))
                });
                Some(spots)
            };
            let cand = |b: Bounds, prefer: Option<f64>, moved: f64, below: bool| Cand {
                below,
                preferred: prefer.is_some(),
                centered: prefer.is_some_and(|x| ((b.x1 + b.x2) / 2.0 - x).abs() < EPS),
                moved,
                ..worked.beside(&b, || own_stretch(n, runs, others, line_cand(&[curve::box_quad(&b)], None, runs, others, &extent, n.size.1, clearly))).among(placed)
            };
            // The twins along the line beside `x`, centered on it: a line's points can block the
            // name right against it, so it stands off a little further only then.
            let twins = |k: usize, x: f64, below: bool| {
                let mut twins: Vec<Cand> = vec![];
                for (off, glyphs, seat) in worked.along(n, k, x, below, follow).iter() {
                    let seat = seat.get_or_init(|| {
                        let inks: Vec<curve::Quad> = glyphs.iter().map(|(_, q)| *q).collect();
                        // A name rounding a corner of its line bends where the line does not: near one
                        // it sits straight. The smooth it is drawn along reaches past its ends.
                        let (b, reach) = (ink_bounds(&inks), curve::MAX_DRAW_SMOOTH_FONT_SIZES * n.size.1);
                        (!corner_near(runs, b.x1 - reach, b.x2 + reach, n.size.1, n.size.0)).then(|| {
                            let twin = own_stretch(n, runs, others, line_cand(&inks, Some(glyphs.clone()), runs, others, &extent, n.size.1, clearly));
                            Cand { off: *off, below, ..twin }.among(&field.obstacles)
                        })
                    });
                    let Some(seat) = seat else {
                        break;
                    };
                    let twin = seat.clone().among(placed);
                    let fits = twin.acceptable();
                    twins.push(twin);
                    if fits {
                        break;
                    }
                }
                twins
            };
            let run_at = |x: f64| {
                runs.iter()
                    .position(|r| r[0].0 <= x && x <= r[r.len() - 1].0)
            };
            // At an author's x a name along its line is centered on x and moves only as far as it
            // stands off its line.
            let preferred: Vec<Cand> = n
                .prefer_x
                .into_iter()
                .flat_map(|x| {
                    let straight = stood_off(x)
                        .into_iter()
                        .flatten()
                        .map(move |(b, moved, below)| cand(b, Some(x), moved, below));
                    let along = run_at(x).into_iter().flat_map(move |k| {
                        [false, true]
                            .into_iter()
                            .flat_map(move |below| twins(k, x, below))
                            .map(|c| Cand {
                                preferred: true,
                                centered: true,
                                moved: c.off,
                                ..c
                            })
                    });
                    straight.chain(along).collect::<Vec<_>>()
                })
                .collect();
            sample_xs(&data)
                .into_iter()
                .filter_map(|x| {
                    let k = run_at(x)?;
                    let y = lerp_at(&runs[k], x);
                    let tops = [
                        (y - LINE_PAD - NAME_GAP - n.size.1, false),
                        (y + LINE_PAD + NAME_GAP, true),
                    ];
                    // Each spot beside the line also has its twin along the line; the law prefers
                    // the twin to a box askew of a slope.
                    Some(
                        tops.into_iter()
                            .flat_map(|(top, below)| {
                                boxes(x, &[top], n.size)
                                    .into_iter()
                                    .map(move |b| cand(b, None, 0.0, below))
                                    .chain(twins(k, x, below))
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .flatten()
                .chain(preferred)
                .collect()
        }
        Geometry::Band(runs) => {
            let data: Vec<f64> = runs.iter().map(|r| r.0).collect();
            let extent = Bounds::new(
                data[0].max(plot.x1),
                plot.y1,
                data[data.len() - 1].min(plot.x2),
                plot.y2,
            );
            let covered = |x: f64| data[0] <= x && x <= data[data.len() - 1];
            let cand = |b: Bounds, prefer: Option<f64>| Cand {
                preferred: prefer.is_some(),
                centered: prefer.is_some_and(|x| ((b.x1 + b.x2) / 2.0 - x).abs() < EPS),
                moved: prefer.map_or(0.0, |x| ((b.x1 + b.x2) / 2.0 - x).abs()),
                ..worked.beside(&b, || band_cand(b, runs, &extent)).among(placed)
            };
            sample_xs(&data)
                .into_iter()
                .flat_map(|x| boxes(x, &[0.0], n.size))
                .map(|b| cand(b, None))
                .chain(
                    n.prefer_x
                        .filter(|&x| covered(x))
                        .into_iter()
                        .flat_map(|x| boxes(x, &[0.0], n.size).into_iter().map(move |b| (b, x)))
                        .map(|(b, x)| cand(b, Some(x))),
                )
                .collect()
        }
    }
}

/// Whether `text` draws as one glyph per `char`, which a name along its line sets one by one: no
/// empty name, and nothing a shaper joins or stacks (combining marks, joiners, scripts that
/// connect their letters), which only reads set whole.
fn curves_by_char(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            let u = u32::from(c);
            // Basic Latin through Cyrillic, minus the combining marks of both.
            u < 0x0530 && !(0x0300..0x0370).contains(&u) && !(0x0483..0x048A).contains(&u)
        })
}

/// A run as drawn and turned over, for names above it and below it: below the line is above it
/// with the plot turned over, so the same smooth, lift and offset serve both.
type Chains = (curve::Chain, curve::Chain);
/// The names along a line at one spot: each with how far past the nearest it stands off, and its seat
/// once asked for, `None` near a corner of the line.
type Twins = Rc<Vec<(f64, Glyphs, OnceCell<Option<Cand>>)>>;

/// A name's seats in its `field`, each worked out once: where a name can sit, and how that seat reads
/// against the lines and the field, never depends on the names placed, and every pass over the
/// candidates asks again.
struct Worked<'a> {
    field: &'a Field,
    /// Every other series' line.
    others: Vec<Other<'a>>,
    /// A line name's runs as chains, made for the first pass that follows lines.
    chains: OnceCell<Vec<Chains>>,
    along: RefCell<HashMap<(usize, u64, bool), Twins>>,
    /// The seats beside a line or inside a band, by the box asked for.
    beside: RefCell<HashMap<[u64; 4], Cand>>,
}

impl<'a> Worked<'a> {
    fn of(n: &Name, names: &'a [Name], field: &'a Field) -> Self {
        let others = match &n.geometry {
            Geometry::Line(own) => names
                .iter()
                .filter(|o| o.owner != n.owner)
                .filter_map(|o| match &o.geometry {
                    Geometry::Line(runs) => Some(Other::of(own, runs)),
                    Geometry::Band(_) => None,
                })
                .collect(),
            Geometry::Band(_) => vec![],
        };
        Worked { field, others, chains: OnceCell::new(), along: RefCell::default(), beside: RefCell::default() }
    }

    /// `along_line` for run `k` at `x`, worked out once; none where names stay straight.
    fn along(&self, n: &Name, k: usize, x: f64, below: bool, follow: bool) -> Twins {
        let Geometry::Line(runs) = &n.geometry else {
            return Rc::default();
        };
        if !follow {
            return Rc::default();
        }
        let chains = self.chains.get_or_init(|| {
            runs.iter()
                .map(|r| {
                    let turned: Vec<(f64, f64)> = r.iter().copied().map(flip(true)).collect();
                    (curve::Chain::new(r), curve::Chain::new(&turned))
                })
                .collect()
        });
        let key = (k, x.to_bits(), below);
        if let Some(spot) = self.along.borrow().get(&key) {
            return Rc::clone(spot);
        }
        let spot: Twins = Rc::new(along_line(n, &chains[k], x, below).into_iter().map(|(off, glyphs)| (off, glyphs, OnceCell::new())).collect());
        self.along.borrow_mut().insert(key, Rc::clone(&spot));
        spot
    }

    /// The seat `work` makes of the box `b`, worked out and scored against the field once.
    fn beside(&self, b: &Bounds, work: impl FnOnce() -> Cand) -> Cand {
        self.beside.borrow_mut().entry([b.x1, b.y1, b.x2, b.y2].map(f64::to_bits)).or_insert_with(|| work().among(&self.field.obstacles)).clone()
    }
}

fn flip(below: bool) -> impl Fn((f64, f64)) -> (f64, f64) {
    move |(x, y)| if below { (x, -y) } else { (x, y) }
}

/// A name beside its line at `x`, above it or `below`, glyph by glyph along a smooth of the line
/// and lifted clear of the chain, at each of `OFFS` further out, with how far; none where the
/// stretch bends past `curve::gentle`, runs too near the line's ends, tilts past
/// `MAX_TILT_DEGREES`, or barely rises across the name, where a straight box reads better.
fn along_line(n: &Name, chains: &Chains, x: f64, below: bool) -> Vec<(f64, Glyphs)> {
    if !curves_by_char(&n.text) {
        return vec![];
    }
    assert_eq!(
        n.text.chars().count() + 1,
        n.edges.len(),
        "an edge for every char"
    );
    let ((width, font), smooth) = (n.size, curve::SMOOTH_FONT_SIZES * n.size.1);
    let (flip, run) = (flip(below), if below { &chains.1 } else { &chains.0 });
    let Some(stretch) = curve::stretch(run, x, width, smooth) else {
        return vec![];
    };
    if !curve::gentle(&curve::bend(&stretch, font / 2.0), font) {
        return vec![];
    }
    // A font size spare at each end: an offset over a dip is shorter than the smooth under it.
    let Some(path) = curve::drawn(run, x, width + 2.0 * font, font) else {
        return vec![];
    };
    let above = crate::text_ink::baseline_rise(font, "alphabetic");
    let gap = LINE_PAD + NAME_GAP + if below { above } else { font - above };
    let lift = curve::lift(run, &path);
    let mids: Vec<f64> = n
        .edges
        .windows(2)
        .map(|e| (e[0] + e[1]) / 2.0 - width / 2.0)
        .collect();
    OFFS.iter()
        .filter_map(|share| {
            let off = share * font;
            let glyphs = curve::glyphs(&curve::offset(&path, gap + off + lift), &mids)?;
            let rise = (glyphs[glyphs.len() - 1].at.1 - glyphs[0].at.1).abs();
            if rise < LEVEL_RISE_FONT_SIZES * font
                || glyphs
                    .iter()
                    .any(|g| g.angle.abs() > MAX_TILT_DEGREES + TILT_CLAMP_DEGREES)
            {
                return None;
            }
            let glyphs = glyphs
                .into_iter()
                .map(|g| {
                    let angle = g.angle.clamp(-MAX_TILT_DEGREES, MAX_TILT_DEGREES);
                    curve::Glyph {
                        at: flip(g.at),
                        angle: if below { -angle } else { angle },
                    }
                })
                .zip(n.edges.windows(2))
                .map(|(g, e)| (g, curve::ink_quad(&g, e[1] - e[0], above, font - above)))
                .collect();
            Some((off, glyphs))
        })
        .collect()
}

/// The box around `inks`.
fn ink_bounds(inks: &[curve::Quad]) -> Bounds {
    let mut b = curve::quad_bounds(&inks[0]);
    for q in &inks[1..] {
        b.union(&curve::quad_bounds(q));
    }
    b
}

/// A line name's candidate inking `inks`: one box when straight, a turned box per glyph along the
/// line.
/// A name along its line clears its own chain by construction (`curve::lift`), so only a straight
/// box is tested against it.
fn line_cand(
    inks: &[curve::Quad],
    glyphs: Option<Glyphs>,
    own: &[Vec<(f64, f64)>],
    others: &[Other],
    room: &Bounds,
    font: f64,
    clearly: f64,
) -> Cand {
    let b = ink_bounds(inks);
    // A straight box is its own ink: the box tests read it exactly, and cheaper.
    let straight = glyphs.is_none();
    // Only a line nearer than its stroke's pad, or than every line before it, changes what is read of
    // it: `runs_ink_distance` skips the exact test for the rest.
    let (mut clear, mut stroke_hits) = (FAR, usize::from(straight && runs_box_distance(own, &b) < LINE_PAD));
    for other in others {
        let near = if straight {
            runs_box_distance(other.runs, &b)
        } else {
            inks.iter().fold(clear.max(LINE_PAD), |near, q| runs_ink_distance(other.runs, q, near))
        };
        stroke_hits += usize::from(near < LINE_PAD);
        clear = clear.min(near);
    }
    let mean = |pts: &[(f64, f64)]| {
        let n = pts.len() as f64;
        (
            pts.iter().map(|p| p.0).sum::<f64>() / n,
            pts.iter().map(|p| p.1).sum::<f64>() / n,
        )
    };
    let (first, last) = (inks[0], inks[inks.len() - 1]);
    // A name is wide: it belongs to its own line along its whole length, and clearly so at its middle.
    let foreign = [
        (mean(&[first[0], first[3]]), 1.0),
        (mean(&inks[inks.len() / 2]), clearly),
        (mean(&[last[1], last[2]]), 1.0),
    ]
    .into_iter()
    .any(|(p, margin)| {
        // A path drawn exactly on the name's own is no rival.
        let nearest_other = others
            .iter()
            .filter(|other| other.runs != own)
            .map(|other| runs_distance(other.runs, p))
            .fold(FAR, f64::min);
        nearer_foreign(margin * runs_distance(own, p), nearest_other)
    });
    // A crossing just past the name's end reads as the next line's: only the name's body must run alone.
    let trim = font / 4.0;
    let shares = others.iter().any(|other| runs_together(own, other, b.x1 + trim, b.x2 - trim, font / 2.0));
    let (rise, crests) = if straight {
        let rise = (runs_y_at(own, b.x2) - runs_y_at(own, b.x1)).abs();
        // Its sides differing a little is no lean: a straight name reads level over a crest.
        (
            rise / (b.y2 - b.y1),
            crest_height(own, b.x1, b.x2, b.y2 - b.y1),
        )
    } else {
        (0.0, 0.0)
    };
    Cand {
        below: false,
        misfit: stroke_hits as f64 + overflow(&b, room),
        foreign,
        askew: rise >= LEVEL_RISE_FONT_SIZES,
        leans: rise >= LEAN_RISE_FONT_SIZES && crests == 0.0,
        crest: crests,
        overlap: 0.0,
        clear,
        shares,
        alone: FAR,
        grid: 0.0,
        thick: 0.0,
        preferred: false,
        centered: false,
        moved: 0.0,
        off: 0.0,
        b,
        glyphs,
    }
}

/// Whether `own` has a corner between `x1` and `x2`: a point where it turns more than
/// `CORNER_DEGREES` read over both a `short` and a `long` arm on each side. A wiggle turns only
/// over the short arm and a rounded hump only over the long one; a corner turns over both.
fn corner_near(own: &[Vec<(f64, f64)>], x1: f64, x2: f64, short: f64, long: f64) -> bool {
    own.iter().any(|run| {
        let (first, last) = (run[0].0, run[run.len() - 1].0);
        let heading = |from: (f64, f64), to: (f64, f64)| (to.1 - from.1).atan2(to.0 - from.0);
        let turn = |(x, y): (f64, f64), arm: f64| {
            let (a, c) = ((x - arm).max(first), (x + arm).min(last));
            (a < x && x < c).then(|| {
                (heading((x, y), (c, lerp_at(run, c))) - heading((a, lerp_at(run, a)), (x, y)))
                    .abs()
            })
        };
        let sharp =
            |p: (f64, f64), arm: f64| turn(p, arm).is_some_and(|t| t > CORNER_DEGREES.to_radians());
        run.iter()
            .any(|&p| p.0 > x1 && p.0 < x2 && sharp(p, short) && sharp(p, long))
    })
}

/// How far a peak or dip of `own` between `x1` and `x2` stands out, for a name `font` high: the
/// smaller of its rises or falls within the name's width on each side. 0 when none is deeper
/// than a wiggle on at least one side of the name.
fn crest_height(own: &[Vec<(f64, f64)>], x1: f64, x2: f64, font: f64) -> f64 {
    let (y1, y2) = (runs_y_at(own, x1), runs_y_at(own, x2));
    let (near, far, depth) = (y1.min(y2), y1.max(y2), CREST_FONT_SIZES * font);
    let w = x2 - x1;
    own.iter()
        .flat_map(|run| run.iter().map(move |&p| (run, p)))
        .filter(|&(_, (x, y))| {
            x > x1
                && x < x2
                && ((y < near - EPS && y < far - depth) || (y > far + EPS && y > near + depth))
        })
        .map(|(run, (x, y))| {
            let drop = |lo: f64, hi: f64| {
                run.iter()
                    .filter(|p| p.0 >= lo && p.0 <= hi)
                    .map(|p| (p.1 - y).abs())
                    .chain([(lerp_at(run, lo) - y).abs(), (lerp_at(run, hi) - y).abs()])
                    .fold(0.0, f64::max)
            };
            drop(x - w, x).min(drop(x, x + w))
        })
        .fold(0.0, f64::max)
}

/// The vertical window `(top, bottom)` a band keeps open across the whole width of `b`.
pub fn band_window(b: &Bounds, runs: &[(f64, f64, f64)]) -> (f64, f64) {
    let inside = || runs.iter().filter(|r| r.0 > b.x1 && r.0 < b.x2);
    let at = |pick: fn(&(f64, f64, f64)) -> f64, x: f64| {
        lerp_at(&runs.iter().map(|r| (r.0, pick(r))).collect::<Vec<_>>(), x)
    };
    let hi = inside()
        .map(|r| r.1)
        .chain([b.x1, b.x2].map(|x| at(|r| r.1, x)))
        .fold(f64::NEG_INFINITY, f64::max);
    let lo = inside()
        .map(|r| r.2)
        .chain([b.x1, b.x2].map(|x| at(|r| r.2, x)))
        .fold(f64::INFINITY, f64::min);
    (hi, lo)
}

/// A band name sits in the vertical window the band keeps open across the box's whole width.
fn band_cand(b: Bounds, runs: &[(f64, f64, f64)], room: &Bounds) -> Cand {
    let at = |pick: fn(&(f64, f64, f64)) -> f64, x: f64| {
        lerp_at(&runs.iter().map(|r| (r.0, pick(r))).collect::<Vec<_>>(), x)
    };
    let (hi, lo) = band_window(&b, runs);
    let h = b.y2 - b.y1;
    let slack = lo - hi - h;
    let top = (hi + lo) / 2.0 - h / 2.0;
    let b = Bounds::new(b.x1, top, b.x2, top + h);
    Cand {
        below: false,
        misfit: (-slack).max(0.0) + overflow(&b, room),
        foreign: false,
        askew: false,
        leans: false,
        crest: 0.0,
        overlap: 0.0,
        clear: (slack / 2.0).min(FAR),
        shares: false,
        alone: FAR,
        grid: 0.0,
        thick: at(|r| r.2, (b.x1 + b.x2) / 2.0) - at(|r| r.1, (b.x1 + b.x2) / 2.0),
        preferred: false,
        centered: false,
        moved: 0.0,
        off: 0.0,
        b,
        glyphs: None,
    }
}

/// What the ranking reads besides the candidates: the plot, and the names already placed.
struct Law<'a> {
    plot: (f64, f64),
    inset: f64,
    label_height: f64,
    named: &'a [Bounds],
}

impl<'a> Law<'a> {
    fn new(plot: (f64, f64), label_height: f64, named: &'a [Bounds]) -> Self {
        Law {
            plot,
            inset: side_inset(plot.0, label_height),
            label_height,
            named,
        }
    }

    fn bucket(v: f64, step: f64) -> i64 {
        ((v + EPS) / step).floor() as i64
    }

    /// Whether `a` ranks above `b`: acceptable before not, then an acceptable preferred spot
    /// (the one that moves the name least from centered on its x, centered on a tie), a worse
    /// fit last, then the law.
    fn beats(&self, a: &Cand, b: &Cand) -> bool {
        let rank = match (a.acceptable(), b.acceptable()) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            // The author's spot beats every other acceptable one, side inset included; a
            // preferred spot that is not acceptable earns nothing.
            (true, true) => b
                .preferred
                .cmp(&a.preferred)
                .then_with(|| cmp_eps(a.moved, b.moved))
                .then(b.centered.cmp(&a.centered))
                .then_with(|| self.order(a, b)),
            (false, false) => cmp_eps(a.misfit, b.misfit)
                .then(a.foreign.cmp(&b.foreign))
                .then(cmp_eps(a.overlap, b.overlap))
                .then_with(|| self.order(a, b)),
        };
        rank == Ordering::Less
    }

    fn center(b: &Bounds) -> (f64, f64) {
        ((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0)
    }

    fn at_side(&self, b: &Bounds) -> bool {
        b.x1 < self.inset - EPS || b.x2 > self.plot.0 - self.inset + EPS
    }

    fn spread(&self, c: &Cand) -> i64 {
        let cap = SPREAD_CAP_SHARE * self.plot.0;
        let nearest = self
            .named
            .iter()
            .map(|n| (Self::center(n).0 - c.center().0).abs())
            .fold(cap, f64::min);
        Self::bucket(nearest, SPREAD_STEP_SHARE * self.plot.0)
    }

    /// Smaller sorts first, by the law on `SeriesNames::place` after its preferred spot.
    fn order(&self, a: &Cand, b: &Cand) -> Ordering {
        // Where a line stands apart, the name has more room: every label height of it counts.
        let open = |c: &Cand| Self::bucket(c.clear, self.label_height);
        let grid = |c: &Cand| Self::bucket(c.grid, STEP);
        // A peak or dip that stands out more from its line beats a slighter one.
        let extreme = |c: &Cand| Self::bucket(c.crest, self.label_height / 2.0);
        let thick = |c: &Cand| Self::bucket(c.thick, STEP);
        let height = |c: &Cand| Self::bucket(self.plot.1 - c.center().1, STEP);
        let off_center = |c: &Cand| (c.center().0 - self.plot.0 / 2.0).abs();
        let alone = |c: &Cand| Self::bucket(c.alone, self.label_height / 2.0);
        self.at_side(&a.b)
            .cmp(&self.at_side(&b.b))
            // The most distinct seat wins: one beside a stretch its line shares comes last.
            .then(a.shares.cmp(&b.shares))
            .then(a.askew.cmp(&b.askew))
            .then(alone(b).cmp(&alone(a)))
            .then(a.leans.cmp(&b.leans))
            .then(extreme(b).cmp(&extreme(a)))
            .then(thick(b).cmp(&thick(a)))
            .then(open(b).cmp(&open(a)))
            // Of two seats with as much room, the one above its line wins.
            .then(a.below.cmp(&b.below))
            .then(grid(a).cmp(&grid(b)))
            .then(self.spread(b).cmp(&self.spread(a)))
            .then(Self::bucket(a.off, STEP).cmp(&Self::bucket(b.off, STEP)))
            .then(height(b).cmp(&height(a)))
            .then_with(|| cmp_eps(off_center(a), off_center(b)))
            .then_with(|| cmp_eps(a.b.x1, b.b.x1))
            .then_with(|| cmp_eps(a.b.y1, b.b.y1))
    }
}

/// The share of the plot width a name keeps from each side, never less than one label height.
fn side_inset(plot_width: f64, label_height: f64) -> f64 {
    (SIDE_SHARE * plot_width).max(label_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOT: (f64, f64) = (400.0, 200.0);

    fn field(plot: (f64, f64)) -> Field {
        Field {
            plot,
            obstacles: vec![],
            paths: vec![],
            hover_scale: vec![],
        }
    }

    fn line_names(paths: &[Vec<(f64, f64)>], w: f64) -> Vec<Name> {
        paths
            .iter()
            .enumerate()
            .map(|(owner, p)| Name {
                owner,
                size: (w, 14.0),
                text: TEN.into(),
                edges: even(w),
                geometry: Geometry::Line(vec![p.clone()]),
                one_ink: true, prefer_x: None,
            })
            .collect()
    }

    /// A name of ten glyphs, which `even` sets.
    const TEN: &str = "Abcdefghij";

    /// The glyph edges of a name `w` wide set in ten even glyphs.
    pub(super) fn even(w: f64) -> Vec<f64> {
        (0..=10).map(|k| w * f64::from(k) / 10.0).collect()
    }

    /// How near `path` comes to a name's ink `advance`-wide glyphs: the turned glyphs themselves
    /// along a line, not the boxes around them.
    fn ink_distance(spot: &Spot, path: &[(f64, f64)], advance: f64) -> f64 {
        let Some(glyphs) = &spot.glyphs else {
            return run_box_distance(path, &spot.b);
        };
        let above = (0.8 * 14.0_f64).round();
        let samples: Vec<(f64, f64)> = path
            .windows(2)
            .flat_map(|w| {
                (0..=400).map(move |k| {
                    let t = f64::from(k) / 400.0;
                    (
                        w[0].0 + (w[1].0 - w[0].0) * t,
                        w[0].1 + (w[1].1 - w[0].1) * t,
                    )
                })
            })
            .collect();
        glyphs
            .iter()
            .flat_map(|(g, _)| {
                let (sin, cos) = g.angle.to_radians().sin_cos();
                samples.iter().map(move |p| {
                    let (dx, dy) = (p.0 - g.at.0, p.1 - g.at.1);
                    let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                    let out_u = (u.abs() - advance / 2.0).max(0.0);
                    let out_v = (-above - v).max(v - (14.0 - above)).max(0.0);
                    out_u.hypot(out_v)
                })
            })
            .fold(f64::INFINITY, f64::min)
    }

    fn crossing() -> Vec<Vec<(f64, f64)>> {
        vec![
            vec![(0.0, 180.0), (400.0, 20.0)],
            vec![(0.0, 20.0), (400.0, 180.0)],
        ]
    }

    fn placed(o: &Outcome) -> Bounds {
        match o {
            Outcome::Placed(spot) | Outcome::Collides(spot) => spot.b,
            other => panic!("expected a box, got {other:?}"),
        }
    }

    #[test]
    fn a_name_on_a_gentle_slope_runs_along_it_clear_of_the_stroke_and_a_level_line_keeps_it_straight(
    ) {
        let rise = vec![(0.0, 180.0), (400.0, 60.0)];
        let out = SeriesNames::of(&line_names(std::slice::from_ref(&rise), 60.0), &field(PLOT)).place(true);
        let Outcome::Placed(spot) = &out[0] else {
            panic!("{:?}", out[0])
        };
        let glyphs = spot
            .glyphs
            .as_ref()
            .expect("a gentle slope curves its name");
        let slope = (-120.0_f64).atan2(400.0).to_degrees();
        for (g, _) in glyphs {
            assert!((g.angle - slope).abs() < 0.5, "{g:?}");
        }
        let d = ink_distance(spot, &rise, 6.0);
        assert!(d >= LINE_PAD, "{d}");
        for b in spot.boxes() {
            assert!(
                b.x1 >= spot.b.x1 && b.x2 <= spot.b.x2 && b.y1 >= spot.b.y1 && b.y2 <= spot.b.y2
            );
        }
        let level = vec![(0.0, 100.0), (400.0, 100.0)];
        let out = SeriesNames::of(&line_names(&[level], 60.0), &field(PLOT)).place(true);
        let Outcome::Placed(spot) = &out[0] else {
            panic!("{:?}", out[0])
        };
        assert_eq!(spot.glyphs, None);
    }

    #[test]
    fn a_name_keeps_off_a_gridline_that_would_run_along_it() {
        // Over a level line, the left half of the plot has a gridline through every name above it.
        let level = vec![(0.0, 100.0), (400.0, 100.0)];
        let mut f = field(PLOT);
        f.obstacles
            .push(Obstacle::grid(Bounds::new(0.0, 89.5, 220.0, 90.5), false));
        let out = SeriesNames::of(&line_names(&[level], 60.0), &f).place(true);
        let b = placed(&out[0]);
        assert!(b.x1 > 220.0 || b.y2 < 90.0 || b.y1 > 90.0, "{b:?}");
    }

    #[test]
    fn a_band_name_keeps_off_a_gridline_through_its_band() {
        // An even band whose left half has a gridline through the middle, where its name sits.
        let names = bands(&[60.0]);
        let mut f = field(PLOT);
        f.obstacles
            .push(Obstacle::grid(Bounds::new(0.0, 169.5, 220.0, 170.5), false));
        let b = placed(&SeriesNames::of(&names, &f).place(true)[0]);
        assert!(b.x1 >= 220.0, "{b:?}");
    }

    #[test]
    fn a_name_below_a_gentle_slope_runs_along_it_too() {
        // A wall over the line, stepped to its slope: no name fits above it.
        let rise = vec![(0.0, 120.0), (400.0, 40.0)];
        let mut f = field(PLOT);
        f.obstacles.extend((0..40).map(|k| {
            let x = f64::from(k) * 10.0;
            Obstacle::mark(Bounds::new(
                x,
                0.0,
                x + 10.0,
                lerp_at(&rise, x + 10.0) - 8.0,
            ))
        }));
        let out = SeriesNames::of(&line_names(std::slice::from_ref(&rise), 60.0), &f).place(true);
        let Outcome::Placed(spot) = &out[0] else {
            panic!("{:?}", out[0])
        };
        let glyphs = spot
            .glyphs
            .as_ref()
            .expect("a gentle slope curves its name");
        let slope = (-80.0_f64).atan2(400.0).to_degrees();
        for (g, _) in glyphs {
            assert!((g.angle - slope).abs() < 0.5, "{g:?}");
            assert!(g.at.1 > lerp_at(&rise, g.at.0), "below: {g:?}");
        }
        assert!(ink_distance(spot, &rise, 6.0) >= LINE_PAD);
    }

    #[test]
    fn the_most_open_seat_wins_over_a_preference_for_above() {
        // The middle line has 60 above it and 110 below it to its neighbors: the wider gap wins.
        let paths: Vec<Vec<(f64, f64)>> = [20.0, 80.0, 190.0]
            .map(|y| vec![(0.0, y), (400.0, y)])
            .to_vec();
        let out = SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        let middle = placed(&out[1]);
        assert!(middle.y1 >= 80.0, "below, in the wider gap: {middle:?}");
    }

    #[test]
    fn a_name_whose_line_runs_alone_nowhere_still_seats_in_the_plot() {
        // Two lines 6 px apart the whole way: every stretch is shared. A shared stretch ranks last, never blocks: the
        // names still seat, above the upper line and below the lower one.
        let level = |y: f64| vec![(0.0, y), (400.0, y)];
        let out = SeriesNames::of(&line_names(&[level(100.0), level(106.0)], 60.0), &field(PLOT)).place(false);
        assert!(out.iter().all(|o| matches!(o, Outcome::Placed(_))), "{out:?}");
    }

    #[test]
    fn of_two_seats_the_one_beside_a_stretch_its_line_runs_alone_wins() {
        // A line that crosses another on its left half and runs alone on its right: the name seats on the right.
        let own = vec![(0.0, 100.0), (400.0, 100.0)];
        let crosser = vec![(0.0, 60.0), (100.0, 140.0), (200.0, 60.0), (220.0, 20.0), (400.0, 20.0)];
        let out = SeriesNames::of(&line_names(&[own, crosser], 60.0), &field(PLOT)).place(false);
        let name = placed(&out[0]);
        assert!(name.x1 >= 200.0, "beside the crossings, not its stretch alone: {name:?}");
    }

    #[test]
    fn of_two_seats_with_as_much_room_above_wins_over_a_gridline() {
        // A gridline runs through every seat above a level line: above still wins, ranking before the gridline.
        let level = vec![(0.0, 100.0), (400.0, 100.0)];
        let mut gridded = field(PLOT);
        gridded.obstacles.push(Obstacle::grid(Bounds::new(0.0, 89.5, 400.0, 90.5), false));
        let above = placed(&SeriesNames::of(&line_names(&[level], 60.0), &gridded).place(true)[0]);
        assert!(above.y2 <= 100.0, "above: {above:?}");
    }

    #[test]
    fn a_name_whose_line_barely_rises_across_it_stays_straight() {
        // A short name on a slope, and a name centered on a broad peak: their ends sit level.
        let slope = vec![(0.0, 160.0), (400.0, 120.0)];
        let peak: Vec<(f64, f64)> = (0..=80)
            .map(|k| {
                let x = f64::from(k) * 5.0;
                (x, 60.0 + ((x - 200.0) / 120.0).powi(2) * 60.0)
            })
            .collect();
        for (line, width) in [(slope, 24.0), (peak, 60.0)] {
            let out = SeriesNames::of(&line_names(&[line], width), &field(PLOT)).place(true);
            let Outcome::Placed(spot) = &out[0] else {
                panic!("{:?}", out[0])
            };
            assert_eq!(spot.glyphs, None, "{spot:?}");
        }
    }

    #[test]
    fn a_name_never_tilts_past_forty_degrees_and_follows_a_line_just_past_thirty() {
        // Nothing but a steep ramp: the name has nowhere level to go.
        let steep = vec![(100.0, 195.0), (200.0, 5.0)];
        let out = SeriesNames::of(&line_names(&[steep], 60.0), &field(PLOT)).place(true);
        let (Outcome::Placed(spot) | Outcome::Collides(spot)) = &out[0] else {
            panic!("{:?}", out[0])
        };
        for (g, _) in spot.glyphs.iter().flatten() {
            assert!(g.angle.abs() <= MAX_TILT_DEGREES, "{g:?}");
        }
        // About 31°: one of two crossing lines, which name alike.
        let rise = vec![(0.0, 190.0), (300.0, 10.0), (400.0, 10.0)];
        let n = &line_names(&[rise], 60.0)[0];
        let cands = candidates(n, &Worked::of(n, std::slice::from_ref(n), &field(PLOT)), &[], true);
        assert!(cands.iter().any(|c| c.glyphs.is_some() && c.acceptable()));
    }

    #[test]
    fn a_line_just_past_forty_degrees_keeps_its_name_tight_with_letters_held_at_forty() {
        let curved = |degrees: f64| {
            let line = vec![
                (0.0, 195.0),
                (180.0, 195.0 - 180.0 * degrees.to_radians().tan()),
            ];
            let n = &line_names(&[line], 60.0)[0];
            candidates(n, &Worked::of(n, std::slice::from_ref(n), &field(PLOT)), &[], true)
            .into_iter()
            .filter_map(|c| c.glyphs.map(|g| (c.off, g)))
            .collect::<Vec<_>>()
        };
        // About 41.5°: right against the line, every letter at the cap.
        let tight: Vec<_> = curved(41.5)
            .into_iter()
            .filter(|(off, _)| *off == 0.0)
            .collect();
        assert!(!tight.is_empty());
        for (_, glyphs) in &tight {
            assert!(glyphs
                .iter()
                .all(|(g, _)| g.angle.abs() <= MAX_TILT_DEGREES + EPS));
        }
        // Well past the cap the name stays straight, however far off it would stand.
        assert!(curved(50.0).is_empty());
    }

    #[test]
    fn a_name_along_its_line_only_adds_to_the_straight_boxes_it_could_take() {
        let rise = vec![(0.0, 180.0), (400.0, 60.0)];
        let n = &line_names(&[rise], 60.0)[0];
        let cands = candidates(n, &Worked::of(n, std::slice::from_ref(n), &field(PLOT)), &[], true);
        let straight = cands.iter().filter(|c| c.glyphs.is_none()).count();
        assert_eq!(straight, 6 * sample_xs(&[0.0, 400.0]).len());
        assert!(cands.iter().any(|c| c.glyphs.is_some()));
    }

    #[test]
    fn a_long_name_on_a_dotted_line_stands_off_the_dots_and_still_follows_it() {
        // Two crossing lines with a 7px dot at every 40px: a 76px name spans a dot wherever it
        // sits.
        let emea: Vec<(f64, f64)> = vec![(0.0, 24.58), (447.0, 261.39)];
        let na: Vec<(f64, f64)> = vec![(0.0, 279.0), (447.0, 20.67)];
        let names = vec![
            Name {
                owner: 0,
                size: (28.0, 11.0),
                text: "EMEA".into(),
                edges: (0..=4).map(|k| 7.0 * f64::from(k)).collect(),
                geometry: Geometry::Line(vec![emea]),
                one_ink: true, prefer_x: None,
            },
            Name {
                owner: 1,
                size: (76.0, 11.0),
                text: "North America".into(),
                edges: (0..=13).map(|k| 76.0 * f64::from(k) / 13.0).collect(),
                geometry: Geometry::Line(vec![na]),
                one_ink: true, prefer_x: None,
            },
        ];
        let mut f = field((447.0, 290.0));
        for (a, b) in [(24.58, 261.39), (279.0, 20.67)] {
            for k in 0..12 {
                let x = 40.64 * f64::from(k);
                let y = a + (b - a) * x / 447.0;
                f.obstacles
                    .push(crate::plot::placement::Obstacle::mark(Bounds::new(
                        x - 3.5,
                        y - 3.5,
                        x + 3.5,
                        y + 3.5,
                    )));
            }
        }
        let out = SeriesNames::of(&names, &f).place(true);
        for o in &out {
            let Outcome::Placed(spot) = o else {
                panic!("{o:?}")
            };
            assert!(spot.glyphs.is_some(), "{spot:?}");
        }
    }

    #[test]
    fn every_sample_beside_a_gentle_line_has_its_twin_along_it() {
        let rise = vec![(0.0, 150.0), (400.0, 100.0)];
        let n = &line_names(&[rise], 60.0)[0];
        let f = field(PLOT);
        let worked = Worked::of(n, std::slice::from_ref(n), &f);
        let cands = candidates(n, &worked, &[], true);
        let spots = sample_xs(&[0.0, 400.0])
            .into_iter()
            .flat_map(|x| [false, true].map(|below| worked.along(n, 0, x, below, true).len()))
            .filter(|count| *count > 0)
            .count();
        assert!(spots > 0);
        assert_eq!(cands.iter().filter(|c| c.glyphs.is_some()).count(), spots);
    }

    #[test]
    fn an_empty_name_or_one_a_shaper_joins_stays_straight() {
        let rise = vec![(0.0, 180.0), (400.0, 60.0)];
        for text in ["", "Cafe\u{301}", "\u{645}\u{635}\u{631}"] {
            let count = text.chars().count();
            let width = 6.0 * count as f64;
            let n = Name {
                owner: 0,
                size: (width, 14.0),
                text: text.into(),
                edges: (0..=count).map(|k| 6.0 * k as f64).collect(),
                geometry: Geometry::Line(vec![rise.clone()]),
                one_ink: true, prefer_x: None,
            };
            let out = SeriesNames::of(std::slice::from_ref(&n), &field(PLOT)).place(true);
            let (Outcome::Placed(spot) | Outcome::Collides(spot)) = &out[0] else {
                panic!("{text:?}: {:?}", out[0])
            };
            assert_eq!(spot.glyphs, None, "{text:?}");
        }
    }

    #[test]
    fn names_follow_lines_that_ease_rather_than_sit_straight_where_they_still_lean() {
        // Six lines that ease rather than bend: where a straight name in the open sits beside a
        // stretch that leans off it, the name along its line reads better.
        let lines: Vec<(&str, Vec<(f64, f64)>)> = vec![
            (
                "alpha",
                vec![
                    (5.4, 258.3),
                    (54.52, 248.51),
                    (98.88, 228.94),
                    (148.0, 209.38),
                    (195.53, 180.02),
                    (244.65, 160.46),
                    (292.18, 131.1),
                    (341.3, 116.43),
                    (390.42, 101.75),
                    (437.95, 77.29),
                    (487.07, 47.94),
                    (534.6, 23.48),
                ],
            ),
            (
                "bravo",
                vec![
                    (5.4, 219.16),
                    (54.52, 214.27),
                    (98.88, 209.38),
                    (148.0, 199.59),
                    (195.53, 189.81),
                    (244.65, 175.13),
                    (292.18, 155.56),
                    (341.3, 131.1),
                    (390.42, 111.54),
                    (437.95, 96.86),
                    (487.07, 87.08),
                    (534.6, 72.4),
                ],
            ),
            (
                "charlie",
                vec![
                    (5.4, 170.24),
                    (54.52, 160.46),
                    (98.88, 145.78),
                    (148.0, 140.89),
                    (195.53, 136.0),
                    (244.65, 140.89),
                    (292.18, 150.67),
                    (341.3, 155.56),
                    (390.42, 145.78),
                    (437.95, 131.1),
                    (487.07, 111.54),
                    (534.6, 101.75),
                ],
            ),
            (
                "delta",
                vec![
                    (5.4, 96.86),
                    (54.52, 111.54),
                    (98.88, 126.21),
                    (148.0, 145.78),
                    (195.53, 165.35),
                    (244.65, 180.02),
                    (292.18, 194.7),
                    (341.3, 204.48),
                    (390.42, 209.38),
                    (437.95, 219.16),
                    (487.07, 224.05),
                    (534.6, 233.84),
                ],
            ),
            (
                "echo",
                vec![
                    (5.4, 277.86),
                    (54.52, 258.3),
                    (98.88, 238.73),
                    (148.0, 209.38),
                    (195.53, 189.81),
                    (244.65, 170.24),
                    (292.18, 155.56),
                    (341.3, 145.78),
                    (390.42, 140.89),
                    (437.95, 140.89),
                    (487.07, 145.78),
                    (534.6, 155.56),
                ],
            ),
            (
                "foxtrot",
                vec![
                    (5.4, 72.4),
                    (54.52, 82.19),
                    (98.88, 87.08),
                    (148.0, 87.08),
                    (195.53, 82.19),
                    (244.65, 72.4),
                    (292.18, 57.73),
                    (341.3, 47.94),
                    (390.42, 38.16),
                    (437.95, 33.27),
                    (487.07, 33.27),
                    (534.6, 38.16),
                ],
            ),
        ];
        let names: Vec<Name> = lines
            .into_iter()
            .enumerate()
            .map(|(owner, (text, line))| {
                let count = text.chars().count();
                Name {
                    owner,
                    size: (7.0 * count as f64, 14.0),
                    text: text.into(),
                    edges: (0..=count).map(|k| 7.0 * k as f64).collect(),
                    geometry: Geometry::Line(vec![line]),
                    one_ink: true, prefer_x: None,
                }
            })
            .collect();
        let out = SeriesNames::of(&names, &field((540.0, 290.0))).place(true);
        for (n, o) in names.iter().zip(&out) {
            let Outcome::Placed(spot) = o else {
                panic!("{}: {o:?}", n.text)
            };
            let Geometry::Line(runs) = &n.geometry else {
                unreachable!()
            };
            if spot.glyphs.is_none() {
                let rise = (runs_y_at(runs, spot.b.x2) - runs_y_at(runs, spot.b.x1)).abs();
                assert!(rise < LEAN_RISE_FONT_SIZES * 14.0, "{}: {spot:?}", n.text);
            }
        }
    }

    #[test]
    fn a_crest_outranks_open_room_and_more_room_counts_by_the_label_height() {
        let line = vec![vec![(0.0, 100.0), (400.0, 100.0)]];
        let at = |y: f64, clear: f64, crest: f64| Cand {
            clear,
            crest,
            ..line_cand(
                &[curve::box_quad(&Bounds::new(170.0, y, 230.0, y + 14.0))],
                None,
                &line,
                &[],
                &Bounds::new(0.0, 0.0, PLOT.0, PLOT.1),
                14.0, CLEARLY_OWN)
        };
        let law = Law::new(PLOT, 14.0, &[]);
        // Over a crest beats a level spot with more room around it.
        assert_eq!(
            law.order(&at(80.0, 4.0, 10.0), &at(80.0, 40.0, 0.0)),
            Ordering::Less
        );
        // Every label height of room counts, however much there is.
        assert_eq!(
            law.order(&at(40.0, 22.0, 0.0), &at(80.0, 60.0, 0.0)),
            Ordering::Greater
        );
        // Within one label height, room ties and the higher spot wins.
        assert_eq!(
            law.order(&at(40.0, 15.0, 0.0), &at(80.0, 26.0, 0.0)),
            Ordering::Less
        );
        // A more prominent peak or dip beats a slight bump with more room.
        assert_eq!(
            law.order(&at(40.0, 22.0, 40.0), &at(80.0, 68.0, 8.0)),
            Ordering::Less
        );
    }

    #[test]
    fn a_name_sits_on_its_lines_open_side_where_the_gap_is_widest() {
        // Three level lines: the middle one has 60 above it and 110 below it to its neighbors.
        let paths: Vec<Vec<(f64, f64)>> = [20.0, 80.0, 190.0]
            .map(|y| vec![(0.0, y), (400.0, y)])
            .to_vec();
        let out = SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        let (top, middle) = (placed(&out[0]), placed(&out[1]));
        assert!(top.y2 <= 20.0, "the top line is named above it: {top:?}");
        assert!(
            middle.y1 >= 80.0,
            "the middle line takes its wider gap, below: {middle:?}"
        );
    }

    #[test]
    fn a_name_along_its_line_never_rounds_a_peak() {
        // Two lines as one fixture draws them: alpha rises straight to a sharp peak, with open
        // room above it. A name along it near the peak would bend around the corner; on a line
        // of two straight runs, a name along it tilts evenly or sits straight.
        let lines = [
            (
                "alpha",
                36.0,
                vec![(0.0, 174.36), (223.5, 24.05), (447.0, 249.51)],
            ),
            ("gamma", 45.0, vec![(0.0, 234.48), (223.5, 144.3)]),
        ];
        let names: Vec<Name> = lines
            .into_iter()
            .enumerate()
            .map(|(owner, (text, w, line))| Name {
                owner,
                size: (w, 14.0),
                text: text.into(),
                edges: (0..=5).map(|k| w * f64::from(k) / 5.0).collect(),
                geometry: Geometry::Line(vec![line]),
                one_ink: true, prefer_x: None,
            })
            .collect();
        let cands = candidates(&names[0], &Worked::of(&names[0], &names, &field((447.0, 270.0))), &[], true);
        assert!(cands.iter().any(|c| c.glyphs.is_some()));
        for glyphs in cands.iter().filter_map(|c| c.glyphs.as_ref()) {
            let angles = glyphs.iter().map(|(g, _)| g.angle);
            let spread = angles.clone().fold(f64::MIN, f64::max) - angles.fold(f64::MAX, f64::min);
            assert!(spread < 1.0, "{glyphs:?}");
        }
    }

    #[test]
    fn a_straight_name_astride_a_crest_does_not_lean() {
        // A crest whose sides under a centered name differ by more than a lean: the name still
        // reads level over the peak.
        let core = vec![vec![
            (400.5, 67.1),
            (406.8, 57.1),
            (413.0, 47.0),
            (419.3, 36.9),
            (425.6, 26.9),
            (431.9, 23.5),
            (438.2, 20.1),
            (444.5, 23.5),
            (450.7, 30.2),
            (457.0, 36.9),
            (463.3, 50.3),
            (469.6, 60.4),
        ]];
        let b = Bounds::new(438.2 - 16.0, 3.0, 438.2 + 16.0, 17.0);
        let c = line_cand(
            &[curve::box_quad(&b)],
            None,
            &core,
            &[],
            &Bounds::new(0.0, 0.0, 493.0, 292.0),
            14.0, CLEARLY_OWN);
        assert!(
            !c.leans && !c.askew,
            "rise across the box is no lean over a crest"
        );
        assert!(c.crest > 0.0);
        // A dip shallower than half a font size is a wiggle, not a crest to sit over.
        let cand = |deep: f64| {
            let line = vec![vec![
                (380.0, 40.0),
                (400.0, 40.0 + deep),
                (420.0, 40.0),
                (440.0, 40.0),
            ]];
            let b = Bounds::new(384.0, 20.0, 416.0, 34.0);
            line_cand(
                &[curve::box_quad(&b)],
                None,
                &line,
                &[],
                &Bounds::new(0.0, 0.0, 493.0, 292.0),
                14.0, CLEARLY_OWN)
        };
        assert!(cand(3.0).crest == 0.0 && cand(10.0).crest > 0.0);
        // A dip stands out as far as a peak of the same depth.
        let peak = {
            let line = vec![vec![
                (380.0, 60.0),
                (400.0, 40.0),
                (420.0, 60.0),
                (440.0, 60.0),
            ]];
            let b = Bounds::new(384.0, 20.0, 416.0, 34.0);
            line_cand(
                &[curve::box_quad(&b)],
                None,
                &line,
                &[],
                &Bounds::new(0.0, 0.0, 493.0, 292.0),
                14.0, CLEARLY_OWN)
        };
        let dip = {
            let line = vec![vec![
                (380.0, 40.0),
                (400.0, 60.0),
                (420.0, 40.0),
                (440.0, 40.0),
            ]];
            let b = Bounds::new(384.0, 20.0, 416.0, 34.0);
            line_cand(
                &[curve::box_quad(&b)],
                None,
                &line,
                &[],
                &Bounds::new(0.0, 0.0, 493.0, 292.0),
                14.0, CLEARLY_OWN)
        };
        assert!(peak.crest > 0.0 && (peak.crest - dip.crest).abs() < EPS);
    }

    #[test]
    fn auto_keeps_colliding_straight_names_where_following_their_lines_would_clear() {
        let spot = Spot {
            b: Bounds::new(0.0, 0.0, 10.0, 10.0),
            glyphs: None,
        };
        // Straight names collide; names along their lines would clear.
        let place = |follow: bool| {
            vec![if follow {
                Outcome::Placed(spot.clone())
            } else {
                Outcome::Collides(spot.clone())
            }]
        };
        assert!(matches!(
            follow_where_clear(place, true)[0],
            Outcome::Collides(_)
        ));
        assert!(matches!(
            follow_where_clear(place, false)[0],
            Outcome::Placed(_)
        ));
    }

    #[test]
    fn names_stay_straight_where_following_their_lines_would_collide() {
        // A name along its line takes a spot another name then lacks: the first name's collision stands for it.
        let slope = vec![(0.0, 160.0), (400.0, 60.0)];
        let names = line_names(&[slope], 81.0);
        let place = |follow: bool| {
            let mut out = SeriesNames::of(&names, &field(PLOT)).place(follow);
            if let (true, Some(Outcome::Placed(spot))) = (follow, out.first().cloned()) {
                out[0] = Outcome::Collides(spot);
            }
            out
        };
        let collides = |out: &[Outcome]| out.iter().any(|o| matches!(o, Outcome::Collides(_)));
        assert!(collides(&place(true)) && !collides(&place(false)), "the scene no longer sets the trap");
        for auto in [true, false] {
            let out = follow_where_clear(place, auto);
            assert!(!collides(&out), "{out:?}");
            assert!(out
                .iter()
                .all(|o| matches!(o, Outcome::Placed(s) if s.glyphs.is_none())));
        }
    }

    #[test]
    fn a_name_on_a_sharp_zigzag_stays_straight() {
        let zigzag: Vec<(f64, f64)> = (0..=20)
            .map(|k| (f64::from(k) * 20.0, if k % 2 == 0 { 140.0 } else { 100.0 }))
            .collect();
        let out = SeriesNames::of(&line_names(&[zigzag], 60.0), &field(PLOT)).place(true);
        let (Outcome::Placed(spot) | Outcome::Collides(spot)) = &out[0] else {
            panic!("{:?}", out[0])
        };
        assert_eq!(spot.glyphs, None);
    }

    #[test]
    fn a_band_orders_its_edges_and_merges_the_vertices_a_link_piles_at_one_x() {
        let runs = vec![vec![
            (0.0, 50.0, 80.0),
            (10.0, 90.0, 60.0),
            (10.0, 70.0, 70.0),
            (20.0, 40.0, 70.0),
        ]];
        assert_eq!(
            band_of(&runs),
            [(0.0, 50.0, 80.0), (10.0, 60.0, 90.0), (20.0, 40.0, 70.0)]
        );
    }

    #[test]
    fn two_crossing_lines_each_name_clears_every_stroke_and_stays_nearer_its_own() {
        let paths = crossing();
        let f = field(PLOT);
        let out = SeriesNames::of(&line_names(&paths, 60.0), &f).place(true);
        for (i, o) in out.iter().enumerate() {
            let Outcome::Placed(spot) = o else {
                panic!("series {i} is {o:?}")
            };
            for p in &paths {
                let d = ink_distance(spot, p, 6.0);
                assert!(d >= LINE_PAD, "series {i} name touches a stroke ({d})");
            }
            let b = &spot.b;
            let c = ((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0);
            let (own, other) = (path_distance(&paths[i], c), path_distance(&paths[1 - i], c));
            assert!(own <= other, "series {i} name sits nearer the other line");
        }
    }

    /// Five lines on a small card: a seat midway between a name's line and another reads as either's.
    #[test]
    fn a_name_reads_clearly_nearer_its_own_line_than_any_other() {
        let values = [[40.0, 42.0, 30.0, 22.0, 18.0], [3.0, 5.0, 7.0, 9.0, 16.0], [20.0, 22.0, 18.0, 16.0, 14.0], [12.0, 11.0, 13.0, 12.0, 12.0], [2.0, 3.0, 3.0, 4.0, 5.0]];
        let paths: Vec<Vec<(f64, f64)>> = values.iter().map(|series| series.iter().enumerate().map(|(x, v)| (128.0 * x as f64, 128.0 - 2.84 * v)).collect()).collect();
        let out = SeriesNames::of(&line_names(&paths, 42.0), &field((512.0, 128.0))).place(true);
        for (i, o) in out.iter().enumerate() {
            let Outcome::Placed(spot) = o else { continue };
            let c = match &spot.glyphs {
                Some(glyphs) => glyphs[glyphs.len() / 2].0.at,
                None => ((spot.b.x1 + spot.b.x2) / 2.0, (spot.b.y1 + spot.b.y2) / 2.0),
            };
            let own = path_distance(&paths[i], c);
            for (j, other) in paths.iter().enumerate().filter(|(j, _)| *j != i) {
                assert!(path_distance(other, c) >= CLEARLY_OWN * own - EPS, "series {i} name at {c:?} reads as series {j}'s too: {own} against {}", path_distance(other, c));
            }
        }
    }

    /// A line drawn exactly on a name's own is no rival: both names still find a seat on the shared path.
    #[test]
    fn lines_drawn_on_one_path_both_take_their_names() {
        let path = vec![(0.0, 100.0), (400.0, 100.0)];
        let out = SeriesNames::of(&line_names(&[path.clone(), path], 60.0), &field(PLOT)).place(true);
        assert!(out.iter().all(|o| matches!(o, Outcome::Placed(_))));
    }

    #[test]
    fn crossing_lines_split_the_plot_high_line_names_its_left_low_line_its_right() {
        // paths[1] (EMEA) starts high and falls; paths[0] (North America) starts low and rises.
        let paths = crossing();
        let out = SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        let (north_america, emea) = (placed(&out[0]), placed(&out[1]));
        let inset = side_inset(PLOT.0, 14.0);
        assert!(emea.x2 < PLOT.0 / 2.0, "EMEA {emea:?}");
        assert!(
            north_america.x1 > PLOT.0 / 2.0,
            "North America {north_america:?}"
        );
        for b in [emea, north_america] {
            assert!(b.x1 >= inset && b.x2 <= PLOT.0 - inset, "{b:?}");
        }
    }

    #[test]
    fn a_name_keeps_off_the_plot_sides_when_an_interior_spot_is_acceptable() {
        // The line is highest and most open at its right end, which is against the side.
        let paths = vec![vec![(0.0, 180.0), (400.0, 20.0)]];
        let out = SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        let inset = side_inset(PLOT.0, 14.0);
        assert!(b.x1 >= inset && b.x2 <= PLOT.0 - inset, "{b:?}");
        assert!(
            b.x2 > PLOT.0 - 2.0 * inset - 60.0,
            "stays as high as the inset allows: {b:?}"
        );
    }

    #[test]
    fn of_two_equally_open_spots_the_one_farther_from_the_baseline_wins() {
        let paths = vec![vec![
            (0.0, 150.0),
            (200.0, 150.0),
            (200.0, 60.0),
            (400.0, 60.0),
        ]];
        let out = SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        let (Outcome::Placed(spot) | Outcome::Collides(spot)) = &out[0] else {
            panic!("{:?}", out[0])
        };
        // A name along its line may round the step's corner; it reads from its middle glyph.
        let reads_at = match &spot.glyphs {
            Some(glyphs) => glyphs[glyphs.len() / 2].0.at.1,
            None => spot.b.y2,
        };
        assert!(reads_at <= 60.0, "{spot:?}");
    }

    #[test]
    fn well_separated_parallel_lines_get_names_at_clearly_different_x() {
        let paths: Vec<Vec<(f64, f64)>> = [40.0, 100.0, 160.0]
            .map(|y| vec![(0.0, y), (400.0, y)])
            .to_vec();
        let out = SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        let xs: Vec<f64> = out
            .iter()
            .map(|o| (placed(o).x1 + placed(o).x2) / 2.0)
            .collect();
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            assert!((xs[a] - xs[b]).abs() >= 60.0, "{xs:?}");
        }
    }

    fn bands(thickness: &[f64]) -> Vec<Name> {
        let xs: Vec<f64> = (0..=8).map(|k| f64::from(k) * 50.0).collect();
        let mut top = PLOT.1;
        thickness
            .iter()
            .enumerate()
            .map(|(owner, t)| {
                let runs = xs.iter().map(|&x| (x, top - t, top)).collect();
                top -= t;
                Name {
                    owner,
                    size: (70.0, 14.0),
                    text: TEN.into(),
                    edges: even(70.0),
                    geometry: Geometry::Band(runs),
                    one_ink: true, prefer_x: None,
                }
            })
            .collect()
    }

    #[test]
    fn each_stacked_name_lies_wholly_inside_its_own_band() {
        let names = bands(&[60.0, 40.0, 30.0]);
        let f = field(PLOT);
        let out = SeriesNames::of(&names, &f).place(true);
        for (n, o) in names.iter().zip(&out) {
            let b = placed(o);
            assert!(matches!(o, Outcome::Placed(_)), "{o:?}");
            let Geometry::Band(runs) = &n.geometry else {
                unreachable!()
            };
            assert!(b.x1 >= runs[0].0 && b.x2 <= runs[runs.len() - 1].0);
            assert!(
                runs.iter().all(|r| r.1 <= b.y1 + EPS && r.2 >= b.y2 - EPS),
                "name {} leaves its band",
                n.owner
            );
        }
    }

    #[test]
    fn a_band_name_is_centered_where_its_band_is_thickest() {
        let thickness = [20.0, 25.0, 30.0, 35.0, 40.0, 50.0, 60.0, 50.0, 40.0];
        let runs = thickness
            .iter()
            .enumerate()
            .map(|(k, t)| (k as f64 * 50.0, PLOT.1 - t, PLOT.1))
            .collect();
        let names = [Name {
            owner: 0,
            size: (70.0, 14.0),
            text: TEN.into(),
            edges: even(70.0),
            geometry: Geometry::Band(runs),
            one_ink: true, prefer_x: None,
        }];
        let out = SeriesNames::of(&names, &field(PLOT)).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!(((b.x1 + b.x2) / 2.0 - 300.0).abs() < EPS, "{b:?}");
    }

    #[test]
    fn a_line_name_keeps_a_label_height_from_an_annotation_rule() {
        // The open spot above the line sits on the rule; the name goes below it instead.
        let paths = vec![vec![(0.0, 100.0), (400.0, 100.0)]];
        let rule = Bounds::new(0.0, 84.0, 400.0, 84.0);
        let mut f = field(PLOT);
        f.obstacles.push(Obstacle::annotation(rule));
        let out = SeriesNames::of(&line_names(&paths, 60.0), &f).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        let gap = (rule.y1 - b.y2).max(b.y1 - rule.y2);
        assert!(gap >= crate::plot::placement::ANNOTATION_RULE_PAD - EPS, "{b:?}");
    }

    #[test]
    fn a_band_obstacle_covering_the_only_open_spot_is_avoided() {
        // One flat line near the top of a short plot: the room above is the only open side,
        // and a band shades all of it.
        let paths = vec![vec![(0.0, 40.0), (400.0, 40.0)]];
        let band = Bounds::new(0.0, 0.0, 400.0, 28.0);
        let mut f = field((400.0, 90.0));
        f.obstacles.push(Obstacle::annotation(band));
        let out = SeriesNames::of(&line_names(&paths, 60.0), &f).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!(b.y1 > 40.0, "{b:?}");
    }

    #[test]
    fn the_undrawn_span_across_a_gap_is_no_obstacle() {
        // B's run breaks between x=150 and x=250 where a joined path would cross A's spot.
        // A's only roomy spot is the gap's middle, so it must be placed there, not refused.
        let a = vec![vec![(0.0, 60.0), (400.0, 60.0)]];
        let gapped = vec![
            vec![(0.0, 20.0), (150.0, 20.0)],
            vec![(250.0, 100.0), (400.0, 100.0)],
        ];
        let names = vec![
            Name {
                owner: 0,
                size: (60.0, 14.0),
                text: TEN.into(),
                edges: even(60.0),
                geometry: Geometry::Line(a),
                one_ink: true, prefer_x: None,
            },
            Name {
                owner: 1,
                size: (60.0, 14.0),
                text: TEN.into(),
                edges: even(60.0),
                geometry: Geometry::Line(gapped),
                one_ink: true, prefer_x: None,
            },
        ];
        // The line of A sits at y=60; the joined B segment (150,20)-(250,100) crosses it at x=200,
        // and its box region (x 170..230) would be refused if the segment counted.
        let f = field((400.0, 120.0));
        let out = SeriesNames::of(&names, &f).place(true);
        assert!(
            out.iter().all(|o| matches!(o, Outcome::Placed(_))),
            "{out:?}"
        );
        let open = |b: Bounds| runs_box_distance(&[vec![(150.0, 20.0), (250.0, 100.0)]], &b);
        let labels: Vec<Obstacle> = out
            .iter()
            .flat_map(|o| match o {
                Outcome::Placed(spot) | Outcome::Collides(spot) => spot.boxes(),
                Outcome::Thin | Outcome::TooThin => vec![],
            })
            .map(Obstacle::label)
            .collect();
        let reaches_gap = candidates(&names[0], &Worked::of(&names[0], &names, &f), &labels, true)
            .iter()
            .any(|c| c.acceptable() && c.b.x1 > 160.0 && c.b.x2 < 240.0 && open(c.b) < LINE_PAD);
        assert!(reaches_gap, "a name beside the gap is acceptable");
    }

    fn flat(prefer_x: Option<f64>) -> Vec<Name> {
        vec![Name {
            owner: 0,
            size: (60.0, 14.0),
            text: TEN.into(),
            edges: even(60.0),
            geometry: Geometry::Line(vec![vec![(0.0, 100.0), (400.0, 100.0)]]),
            one_ink: true, prefer_x,
        }]
    }

    fn holds(b: &Bounds, x: f64) -> bool {
        b.x1 <= x && x <= b.x2
    }

    fn centered_on(b: &Bounds, x: f64) -> bool {
        ((b.x1 + b.x2) / 2.0 - x).abs() < EPS
    }

    #[test]
    fn an_acceptable_spot_at_the_preferred_x_wins_over_the_law() {
        let unpreferred = placed(&SeriesNames::of(&flat(None), &field(PLOT)).place(true)[0]);
        assert!(!holds(&unpreferred, 330.0), "{unpreferred:?}");
        let out = SeriesNames::of(&flat(Some(330.0)), &field(PLOT)).place(true);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!(centered_on(&placed(&out[0]), 330.0), "{:?}", out[0]);
    }

    #[test]
    fn a_preferred_x_at_the_plot_side_centers_as_near_as_the_plot_allows() {
        let out = SeriesNames::of(&flat(Some(PLOT.0)), &field(PLOT)).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!((b.x2 - PLOT.0).abs() < EPS, "{b:?}");
    }

    #[test]
    fn a_name_on_a_steep_line_still_centers_on_its_preferred_x() {
        let names = vec![Name {
            owner: 0,
            size: (60.0, 14.0),
            text: TEN.into(),
            edges: even(60.0),
            geometry: Geometry::Line(vec![vec![(0.0, 190.0), (400.0, 10.0)]]),
            one_ink: true, prefer_x: Some(200.0),
        }];
        let out = SeriesNames::of(&names, &field(PLOT)).place(false);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!(centered_on(&placed(&out[0]), 200.0), "{:?}", out[0]);
    }

    #[test]
    fn a_centered_name_takes_the_side_of_its_line_it_moves_least_from() {
        // Flat to x=200, then rising: above, the name must climb with the rise; below, it need not.
        let names = vec![Name {
            owner: 0,
            size: (60.0, 14.0),
            text: TEN.into(),
            edges: even(60.0),
            geometry: Geometry::Line(vec![vec![(0.0, 100.0), (200.0, 100.0), (400.0, 20.0)]]),
            one_ink: true, prefer_x: Some(200.0),
        }];
        let b = placed(&SeriesNames::of(&names, &field(PLOT)).place(false)[0]);
        assert!(centered_on(&b, 200.0), "{b:?}");
        assert!(b.y1 > 100.0, "below the line: {b:?}");
    }

    #[test]
    fn on_a_very_steep_line_a_side_aligned_spot_beats_a_long_lift() {
        // Centered, the name would climb about 54px to clear this line; aligned to one side of
        // its x it moves 30px (half its width).
        let names = vec![Name {
            owner: 0,
            size: (60.0, 14.0),
            text: TEN.into(),
            edges: even(60.0),
            geometry: Geometry::Line(vec![vec![(100.0, 190.0), (300.0, -170.0)]]),
            one_ink: true, prefer_x: Some(200.0),
        }];
        let b = placed(&SeriesNames::of(&names, &field(PLOT)).place(true)[0]);
        assert!(
            (b.x1 - 200.0).abs() < EPS || (b.x2 - 200.0).abs() < EPS,
            "{b:?}"
        );
    }

    #[test]
    fn a_blocked_centered_spot_keeps_the_name_at_its_x_aligned_to_one_side() {
        let mut f = field(PLOT);
        f.obstacles
            .push(Obstacle::label(Bounds::new(280.0, 0.0, 318.0, PLOT.1)));
        let out = SeriesNames::of(&flat(Some(330.0)), &f).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!((b.x1 - 330.0).abs() < EPS, "{b:?}");
    }

    #[test]
    fn a_blocked_preferred_x_falls_back_to_the_usual_search() {
        let mut f = field(PLOT);
        f.obstacles
            .push(Obstacle::label(Bounds::new(300.0, 0.0, 360.0, PLOT.1)));
        let out = SeriesNames::of(&flat(Some(330.0)), &f).place(true);
        let b = placed(&out[0]);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!(b.x2 <= 300.0 || b.x1 >= 360.0, "{b:?}");
    }

    #[test]
    fn a_preferred_x_no_run_covers_adds_no_spot() {
        let unpreferred = SeriesNames::of(&flat(None), &field(PLOT)).place(true);
        let off_the_data = SeriesNames::of(&flat(Some(900.0)), &field(PLOT)).place(true);
        assert_eq!(unpreferred, off_the_data);
    }

    #[test]
    fn a_name_pinned_on_a_gentle_line_follows_the_line_at_its_preferred_x() {
        let mut names = line_names(&[vec![(0.0, 160.0), (400.0, 80.0)]], 60.0);
        names[0].prefer_x = Some(200.0);
        let out = SeriesNames::of(&names, &field(PLOT)).place(true);
        let Outcome::Placed(spot) = &out[0] else {
            panic!("{:?}", out[0])
        };
        let glyphs = spot.glyphs.as_ref().expect("along its line");
        assert!(
            (glyphs[glyphs.len() / 2].0.at.0 - 200.0).abs() < 6.0,
            "{spot:?}"
        );
    }

    #[test]
    fn a_band_name_honors_its_preferred_x() {
        let mut names = bands(&[60.0]);
        names[0].prefer_x = Some(330.0);
        let out = SeriesNames::of(&names, &field(PLOT)).place(true);
        assert!(matches!(out[0], Outcome::Placed(_)), "{:?}", out[0]);
        assert!(centered_on(&placed(&out[0]), 330.0), "{:?}", out[0]);
    }

    #[test]
    fn a_name_with_an_acceptable_preferred_spot_is_placed_before_the_rest() {
        // Both lines are flat; the unpinned name would take the open middle, the pinned one
        // wants the middle too and must not be pushed off it by the other's pick.
        let paths = [
            vec![(0.0, 60.0), (400.0, 60.0)],
            vec![(0.0, 75.0), (400.0, 75.0)],
        ];
        let mut names = line_names(&paths, 60.0);
        names[1].prefer_x = Some(200.0);
        let out = SeriesNames::of(&names, &field(PLOT)).place(true);
        assert!(centered_on(&placed(&out[1]), 200.0), "{:?}", out[1]);
        assert!(matches!(out[1], Outcome::Placed(_)), "{:?}", out[1]);
    }

    #[test]
    fn a_band_shorter_than_the_text_is_thin_and_one_under_two_pixels_is_too_thin() {
        let names = bands(&[60.0, 9.0, 1.5]);
        let f = field(PLOT);
        let out = SeriesNames::of(&names, &f).place(true);
        assert!(matches!(out[0], Outcome::Placed(_)));
        assert_eq!(out[1], Outcome::Thin);
        assert_eq!(out[2], Outcome::TooThin);
    }

    #[test]
    fn a_band_thick_only_briefly_collides_rather_than_vanishing() {
        let runs = vec![
            (0.0, 100.0, 105.0),
            (200.0, 100.0, 140.0),
            (400.0, 100.0, 105.0),
        ];
        let names = [Name {
            owner: 0,
            size: (350.0, 14.0),
            text: TEN.into(),
            edges: even(350.0),
            geometry: Geometry::Band(runs),
            one_ink: true, prefer_x: None,
        }];
        let out = SeriesNames::of(&names, &field(PLOT)).place(true);
        assert!(matches!(out[0], Outcome::Collides(_)), "{:?}", out[0]);
    }

    #[test]
    fn lines_packed_tight_in_a_short_plot_collide_with_a_box_each() {
        let paths: Vec<Vec<(f64, f64)>> = (0..6)
            .map(|k| {
                vec![
                    (0.0, 16.0 + 2.0 * f64::from(k)),
                    (400.0, 16.0 + 2.0 * f64::from(k)),
                ]
            })
            .collect();
        let f = field((400.0, 40.0));
        let out = SeriesNames::of(&line_names(&paths, 60.0), &f).place(true);
        assert!(
            out.iter().all(|o| matches!(o, Outcome::Collides(_))),
            "{out:?}"
        );
    }

    #[test]
    fn seats_worked_out_for_one_pass_place_the_names_of_the_next_as_fresh_ones_do() {
        let mut names = line_names(
            &[
                vec![(0.0, 180.0), (150.0, 150.0), (400.0, 40.0)],
                vec![(0.0, 30.0), (200.0, 90.0), (400.0, 170.0)],
                vec![(0.0, 100.0), (120.0, 60.0), (260.0, 130.0), (400.0, 110.0)],
            ],
            60.0,
        );
        names[0].prefer_x = Some(300.0);
        names.push(Name { owner: 3, size: (60.0, 14.0), text: TEN.into(), edges: even(60.0), geometry: Geometry::Band(vec![(0.0, 150.0, 200.0), (400.0, 120.0, 200.0)]), one_ink: true, prefer_x: None });
        let crowded = Field { obstacles: vec![Obstacle::mark(Bounds::new(270.0, 70.0, 340.0, 115.0)), Obstacle::grid(Bounds::new(0.0, 99.5, 400.0, 100.5), false)], ..field(PLOT) };
        for f in [field(PLOT), crowded] {
            let shared = SeriesNames::of(&names, &f);
            let passes = [false, true, false, true].map(|follow| shared.place(follow));
            let fresh = [false, true, false, true].map(|follow| SeriesNames::of(&names, &f).place(follow));
            assert_eq!(passes, fresh);
            assert!(passes[1].iter().any(|o| matches!(o, Outcome::Placed(s) if s.glyphs.is_some())), "no name follows its line");
            assert!(passes[0].iter().all(|o| matches!(o, Outcome::Placed(s) if s.glyphs.is_none())), "a straight pass follows a line");
        }
    }

    #[test]
    fn the_same_input_places_the_same_names() {
        let paths = crossing();
        let run = || SeriesNames::of(&line_names(&paths, 60.0), &field(PLOT)).place(true);
        assert_eq!(run(), run());
    }

    #[test]
    fn a_name_centers_on_the_stretch_its_line_runs_alone_not_beside_a_crossing() {
        // The eight-series lab as drawn: West runs alone under North from about x 140 to 289,
        // centered near May (x 212). North crosses it at 289 between two vertices.
        let paths: Vec<Vec<(f64, f64)>> = vec![
            // North
            vec![(5.4, 215.97), (58.69, 206.52), (106.83, 199.38), (160.12, 196.44), (211.7, 198.33), (264.99, 205.05), (316.57, 215.97), (369.86, 228.79), (423.16, 241.39), (474.73, 251.68), (528.03, 257.56), (579.6, 258.61)],
            // South
            vec![(5.4, 172.7), (58.69, 169.13), (106.83, 170.6), (160.12, 176.06), (211.7, 183.84), (264.99, 191.82), (316.57, 197.7), (369.86, 199.59), (423.16, 196.44), (474.73, 188.25), (528.03, 176.27), (579.6, 161.99)],
            // West
            vec![(5.4, 165.14), (58.69, 177.75), (106.83, 190.56), (160.12, 201.69), (211.7, 209.04), (264.99, 211.35), (316.57, 208.83), (369.86, 202.11), (423.16, 192.87), (474.73, 183.21), (528.03, 175.85), (579.6, 172.28)],
            // East
            vec![(5.4, 176.69), (58.69, 179.64), (106.83, 177.96), (160.12, 171.23), (211.7, 160.1), (264.99, 146.24), (316.57, 131.95), (369.86, 119.14), (423.16, 110.11), (474.73, 105.91), (528.03, 106.75), (579.6, 112.0)],
            // Central
            vec![(5.4, 162.62), (58.69, 156.95), (106.83, 148.13), (160.12, 138.47), (211.7, 130.27), (264.99, 125.44), (316.57, 125.23), (369.86, 130.27), (423.16, 139.73), (474.73, 152.12), (528.03, 165.14), (579.6, 176.48)],
            // Pacific
            vec![(5.4, 115.99), (58.69, 102.55), (106.83, 92.46), (160.12, 86.79), (211.7, 86.37), (264.99, 90.36), (316.57, 97.51), (369.86, 105.91), (423.16, 112.63), (474.73, 116.2), (528.03, 115.15), (579.6, 108.85)],
            // Mountain
            vec![(5.4, 77.34), (58.69, 80.91), (106.83, 89.31), (160.12, 101.08), (211.7, 114.1), (264.99, 126.07), (316.57, 135.1), (369.86, 139.52), (423.16, 138.89), (474.73, 133.42), (528.03, 124.81), (579.6, 115.15)],
            // Atlantic
            vec![(5.4, 75.66), (58.69, 83.85), (106.83, 91.2), (160.12, 95.83), (211.7, 96.25), (264.99, 91.41), (316.57, 81.75), (369.86, 68.73), (423.16, 54.24), (474.73, 40.58), (528.03, 29.87), (579.6, 23.78)],
        ];
        let names = ["North", "South", "West", "East", "Central", "Pacific", "Mountain", "Atlantic"];
        let mut lines = line_names(&paths, 0.0);
        for (n, name) in lines.iter_mut().zip(names) {
            let w = 6.4 * name.len() as f64;
            n.size = (w, 14.0);
            n.text = name.into();
            n.edges = (0..=name.len()).map(|k| w * k as f64 / name.len() as f64).collect();
        }
        let out = SeriesNames::of(&lines, &field((585.0, 265.0))).place(false);
        let west = placed(&out[2]);
        let center = (west.x1 + west.x2) / 2.0;
        assert!((center - 214.7).abs() <= 14.0, "West {west:?} sits off the middle of its stretch");
    }
}

/// Synthetic scenes at 640x360 for a visual review. Set `SERIES_NAME_FIXTURE_DIR` to write one
/// SVG per scene.
#[cfg(test)]
#[path = "series_names_tests.rs"]
mod fixtures;
