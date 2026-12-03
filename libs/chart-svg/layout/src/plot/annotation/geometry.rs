//! The geometry of a filled outline text keeps off: whether it holds a point, which of its edges
//! meet a box, and the boxes `COLUMN`-wide slices of it cover (`DataMark::Polygon`). Shared by
//! this painter's `text::Ink` and chart-renderer's `DataMark`.

use diagnostic::{diag, Diagnostic};
use scene::Bounds;

/// Text-to-geometry gap, px.
pub const GAP: f64 = 4.0;

/// Column width, px, a fill or line is cut into for placement.
pub const COLUMN: f64 = 4.0;

/// Whether the closed `ring` holds `p`, even-odd.
pub fn inside(ring: &[(f64, f64)], p: (f64, f64)) -> bool {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|(a, z)| {
            (a.1 > p.1) != (z.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (z.1 - a.1) * (z.0 - a.0)
        })
        .count()
        % 2
        == 1
}

/// Whether the segment `a`-`z` meets the box `b` (Liang-Barsky).
pub fn edge_hits(a: (f64, f64), z: (f64, f64), b: &Bounds) -> bool {
    let (d, mut t0, mut t1) = ((z.0 - a.0, z.1 - a.1), 0.0_f64, 1.0_f64);
    for (p, q) in [
        (-d.0, a.0 - b.x1),
        (d.0, b.x2 - a.0),
        (-d.1, a.1 - b.y1),
        (d.1, b.y2 - a.1),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t)
            } else {
                t1 = t1.min(t)
            }
        }
    }
    t0 <= t1
}

pub fn distance_to_edge(p: (f64, f64), a: (f64, f64), z: (f64, f64)) -> f64 {
    let (dx, dy) = (z.0 - a.0, z.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// The rows the closed `ring` covers at `x`, as sorted `(top, bottom)` runs.
fn rows_at(ring: &[(f64, f64)], x: f64) -> Vec<(f64, f64)> {
    let mut ys: Vec<f64> = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|(a, z)| (a.0 > x) != (z.0 > x))
        .map(|(a, z)| a.1 + (x - a.0) / (z.0 - a.0) * (z.1 - a.1))
        .collect();
    ys.sort_by(f64::total_cmp);
    ys.as_chunks::<2>().0.iter().map(|&[a, b]| (a, b)).collect()
}

/// `COLUMN`-wide slices of the polygon, one box per run of rows it covers there: the runs at
/// the slice's edges and at every vertex inside it, merged where they touch.
pub fn polygon_boxes(ring: &[(f64, f64)]) -> Vec<Bounds> {
    const NUDGE: f64 = 1e-9;
    let (x0, x1) = ring
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.0), hi.max(p.0))
        });
    if ring.is_empty() {
        return Vec::new();
    }
    let steps = ((x1 - x0) / COLUMN).ceil().max(1.0) as usize;
    let mut out = Vec::new();
    for i in 0..steps {
        let (c0, c1) = (
            x0 + i as f64 * COLUMN,
            (x0 + (i + 1) as f64 * COLUMN).min(x1),
        );
        let scans = [c0 + NUDGE, c1 - NUDGE].into_iter().chain(
            ring.iter()
                .map(|p| p.0)
                .filter(|x| *x > c0 && *x < c1)
                .flat_map(|x| [x - NUDGE, x + NUDGE]),
        );
        let mut runs: Vec<(f64, f64)> = scans.flat_map(|x| rows_at(ring, x)).collect();
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for run in runs {
            match merged.last_mut() {
                Some(last) if run.0 <= last.1 => last.1 = last.1.max(run.1),
                _ => merged.push(run),
            }
        }
        out.extend(merged.into_iter().map(|(top, bottom)| Bounds {
            x1: c0,
            y1: top,
            x2: c1,
            y2: bottom,
        }));
    }
    out
}

/// A path's subpaths as polylines under `map`, curves sampled; a closed subpath ends where it began
/// (`DataMark::flatten`).
pub fn flatten(path: &scene::PathData, map: &scene::Affine) -> Result<Vec<Vec<(f64, f64)>>, Diagnostic> {
    const CURVE_STEPS: usize = 16;
    let open = || diag::err_internal("a path starts with M");
    let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
    for command in path.commands() {
        match *command {
            scene::PathCommand::M(x, y) => runs.push(vec![map.apply((x, y))]),
            scene::PathCommand::L(x, y) => runs.last_mut().ok_or_else(open)?.push(map.apply((x, y))),
            scene::PathCommand::C(x1, y1, x2, y2, x, y) => {
                let run = runs.last_mut().ok_or_else(open)?;
                let from = *run.last().ok_or_else(open)?;
                let (p1, p2, to) = (map.apply((x1, y1)), map.apply((x2, y2)), map.apply((x, y)));
                let at = |t: f64, a: f64, b: f64, c: f64, d: f64| {
                    let u = 1.0 - t;
                    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                };
                for i in 1..=CURVE_STEPS {
                    let t = i as f64 / CURVE_STEPS as f64;
                    run.push((at(t, from.0, p1.0, p2.0, to.0), at(t, from.1, p1.1, p2.1, to.1)));
                }
            }
            scene::PathCommand::Z => {
                let run = runs.last_mut().ok_or_else(open)?;
                run.push(run[0]);
            }
            scene::PathCommand::A { .. } => return Err(diag::err_internal("a mark is drawn with lines and curves, not arcs")),
        }
    }
    Ok(runs)
}

/// Polylines as one two-point segment each, x-ordered: a path need not be a function of x
/// (a horizontal bar's layer runs down the page) (`DataMark::segments`).
pub fn segments(runs: &[Vec<(f64, f64)>]) -> Vec<[(f64, f64); 2]> {
    runs.iter()
        .flat_map(|run| match run.as_slice() {
            [only] => vec![[*only, *only]],
            run => run.windows(2).map(|w| [w[0], w[1]]).collect(),
        })
        .map(|mut pair| {
            pair.sort_by(|a, b| a.0.total_cmp(&b.0));
            pair
        })
        .collect()
}

/// Whether the closed `ring` meets the box `b`: an edge crosses it or a corner of it lies inside
/// (`DataMark::overlaps`' polygon arm).
pub fn ring_meets(ring: &[(f64, f64)], b: &Bounds) -> bool {
    let corners = [(b.x1, b.y1), (b.x2, b.y1), (b.x2, b.y2), (b.x1, b.y2)];
    ring.windows(2).any(|e| edge_hits(e[0], e[1], b))
        || ring.last().zip(ring.first()).is_some_and(|(z, a)| edge_hits(*z, *a, b))
        || corners.iter().any(|c| inside(ring, *c))
}

/// Whether the ring's fill reaches `(x, y)` or the `half`-wide stroke around it (`DataMark::covers`'
/// polygon arm).
pub fn ring_covers(ring: &[(f64, f64)], x: f64, y: f64, half: f64) -> bool {
    inside(ring, (x, y)) || ring.iter().zip(ring.iter().cycle().skip(1)).any(|(a, z)| distance_to_edge((x, y), *a, *z) <= half)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Connector {
    pub from: (f64, f64),
    /// The quadratic's control point under `curve: natural`.
    pub control: Option<(f64, f64)>,
    pub to: (f64, f64),
    /// The filled triangle at `from`, pointing at the anchor, for `arrow`.
    pub arrow: Option<[(f64, f64); 3]>,
}

/// `points` (along ascending) cut to `lo..=hi` along, the cut ends
/// interpolated between their neighbors.
pub fn cut_curve(points: &[(f64, f64)], (lo, hi): (f64, f64)) -> Vec<(f64, f64)> {
    let at = |a: &(f64, f64), b: &(f64, f64), x: f64| (x, a.1 + (x - a.0) / (b.0 - a.0) * (b.1 - a.1));
    let mut out = Vec::new();
    for w in points.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.0 < lo && b.0 > lo {
            out.push(at(a, b, lo));
        }
        if a.0 >= lo && a.0 <= hi {
            out.push(*a);
        }
        if a.0 < hi && b.0 > hi {
            out.push(at(a, b, hi));
        }
    }
    if let Some(last) = points.last().filter(|p| p.0 >= lo && p.0 <= hi) {
        out.push(*last);
    }
    out
}

/// The connector from a note's anchor toward the center of `bounds` (the
/// text box, or the rect enclosing it), from `reach` off the anchor to `GAP`
/// short of where it enters `bounds`; `None` when shorter than `GAP`.
pub fn connector(
    p: (f64, f64),
    reach: f64,
    (x0, y0, x1, y1): (f64, f64, f64, f64),
    natural: bool,
    stroke_width: f64,
    arrow: bool,
) -> Option<Connector> {
    let (cx, cy) = ((x0 + x1) / 2.0 - p.0, (y0 + y1) / 2.0 - p.1);
    let entry = |d: f64, lo: f64, hi: f64, at: f64| match d {
        d if d > 0.0 => (lo - at) / d,
        d if d < 0.0 => (hi - at) / d,
        _ => f64::NEG_INFINITY,
    };
    let t = entry(cx, x0, x1, p.0).max(entry(cy, y0, y1, p.1));
    if t <= 0.0 {
        return None;
    }
    let len = cx.hypot(cy);
    let (ux, uy) = (cx / len, cy / len);
    let (from_d, to_d) = (reach, t * len - GAP);
    if to_d - from_d < GAP {
        return None;
    }
    let from = (p.0 + ux * from_d, p.1 + uy * from_d);
    let to = (p.0 + ux * to_d, p.1 + uy * to_d);
    let control = natural.then(|| {
        let (cx, cy) = (to.0 - from.0, to.1 - from.1);
        let chord = cx.hypot(cy);
        let (nx, ny) = (-cy / chord, cx / chord);
        ((from.0 + to.0) / 2.0 + nx * 0.2 * chord, (from.1 + to.1) / 2.0 + ny * 0.2 * chord)
    });
    let arrow = arrow.then(|| {
        let tail = control.unwrap_or(to);
        let (ux, uy) = (from.0 - tail.0, from.1 - tail.1);
        let len = ux.hypot(uy);
        let (ux, uy) = (ux / len, uy / len);
        let side = (3.0 * stroke_width).max(6.0);
        let back = side * 3f64.sqrt() / 2.0;
        let (bx, by) = (from.0 - ux * back, from.1 - uy * back);
        let (nx, ny) = (-uy * side / 2.0, ux * side / 2.0);
        [from, (bx + nx, by + ny), (bx - nx, by - ny)]
    });
    Some(Connector { from, control, to, arrow })
}

