//! A map's projected outlines generalized to the drawing's scale, with their topology kept.
//!
//! Only the regions `eligible` names are generalized (the ones a dash outlines, which cannot show detail finer than its period).
//! Each of their rings shorter than three smallest details around is dropped, an islet or a pocket of water, though a region keeps
//! its largest. Rings are then cut where the regions sharing their edges change, and an arc only eligible regions share is
//! simplified once by weighted Visvalingam–Whyatt, in screen pixels, from its canonical end: neighbors draw the same points, so no
//! gap and no overlap opens. An arc a filled region shares keeps every projected point.

use std::collections::HashMap;

use scene::{PathCommand, PathData};

use super::{edge_key, point_key as key, PointKey as Key};

/// The smallest detail, in pixels, a dashed outline keeps: about two periods of the no-data dash, below which its bends read as noise.
pub const DASH_DETAIL: f64 = 4.0;

/// `paths` with the eligible regions' straight-segment rings generalized to a smallest detail of `detail` pixels; a path holding a
/// curve or an arc keeps its commands.
pub fn simplified(paths: &[Option<PathData>], detail: f64, eligible: impl Fn(usize) -> bool) -> Vec<Option<PathData>> {
    let rings: Vec<Option<Vec<Vec<(f64, f64)>>>> = paths
        .iter()
        .enumerate()
        .map(|(region, path)| path.as_ref().and_then(rings_of).map(|rings| if eligible(region) { without_specks(rings, 3.0 * detail) } else { rings }))
        .collect();
    // The regions each edge belongs to, so a ring can be cut where that set changes.
    let mut owners: HashMap<(Key, Key), Vec<usize>> = HashMap::new();
    for (region, region_rings) in rings.iter().enumerate() {
        for ring in region_rings.iter().flatten() {
            for pair in ring.windows(2) {
                let Some(edge) = edge_key(pair[0], pair[1]) else { continue };
                let list = owners.entry(edge).or_default();
                if !list.contains(&region) {
                    list.push(region);
                }
            }
        }
    }
    let area = detail * detail / 2.0;
    let mut arcs: HashMap<Vec<Key>, Vec<(f64, f64)>> = HashMap::new();
    paths
        .iter()
        .zip(&rings)
        .enumerate()
        .map(|(region, (path, region_rings))| match region_rings {
            // A filled region's arcs are never generalized, so it draws exactly as projected.
            Some(region_rings) if eligible(region) => {
                let mut out = PathData::new();
                for ring in region_rings {
                    let points = simplified_ring(ring, &owners, &eligible, &mut arcs, area);
                    if points.len() < 3 {
                        continue;
                    }
                    out = out.move_to(points[0].0, points[0].1);
                    for &(x, y) in &points[1..points.len() - 1] {
                        out = out.line_to(x, y);
                    }
                    out = out.close();
                }
                Some(out)
            }
            _ => path.clone(),
        })
        .collect()
}

/// The closed rings of `d` (each ending on its first point, with no repeated point), or none when it draws anything but closed
/// rings of straight segments.
fn rings_of(d: &PathData) -> Option<Vec<Vec<(f64, f64)>>> {
    let mut rings = Vec::new();
    let mut ring: Vec<(f64, f64)> = Vec::new();
    for command in d.commands() {
        match *command {
            PathCommand::M(x, y) => {
                if ring.len() > 1 {
                    return None;
                }
                ring = vec![(x, y)];
            }
            // A repeated point is no edge, and would cut one neighbor's arc where the other's runs on.
            PathCommand::L(x, y) => {
                if ring.last().is_none_or(|&last| key(last) != key((x, y))) {
                    ring.push((x, y));
                }
            }
            PathCommand::Z => {
                if let Some(&first) = ring.first() {
                    if key(*ring.last()?) != key(first) {
                        ring.push(first);
                    }
                }
                rings.push(std::mem::take(&mut ring));
            }
            _ => return None,
        }
    }
    (ring.len() < 2).then_some(rings)
}

fn perimeter(ring: &[(f64, f64)]) -> f64 {
    ring.windows(2).map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1)).sum()
}

/// `rings` without those shorter than `shortest` around (islets, and pockets of water inside the region), keeping the largest.
fn without_specks(rings: Vec<Vec<(f64, f64)>>, shortest: f64) -> Vec<Vec<(f64, f64)>> {
    let largest = rings.iter().enumerate().max_by(|a, b| perimeter(a.1).total_cmp(&perimeter(b.1))).map(|(at, _)| at);
    rings.into_iter().enumerate().filter(|(at, ring)| Some(*at) == largest || perimeter(ring) >= shortest).map(|(_, ring)| ring).collect()
}

/// One closed ring generalized arc by arc, or as projected when generalizing would leave it no area: a region never vanishes.
fn simplified_ring(ring: &[(f64, f64)], owners: &HashMap<(Key, Key), Vec<usize>>, eligible: &impl Fn(usize) -> bool, arcs: &mut HashMap<Vec<Key>, Vec<(f64, f64)>>, area: f64) -> Vec<(f64, f64)> {
    let drawn = generalized_ring(ring, owners, eligible, arcs, area);
    if drawn.len() < 4 { ring.to_vec() } else { drawn }
}

/// `ring` cut at every point where the owners of the edge before and after differ, each run generalized once.
fn generalized_ring(ring: &[(f64, f64)], owners: &HashMap<(Key, Key), Vec<usize>>, eligible: &impl Fn(usize) -> bool, arcs: &mut HashMap<Vec<Key>, Vec<(f64, f64)>>, area: f64) -> Vec<(f64, f64)> {
    if ring.len() < 3 {
        return ring.to_vec();
    }
    let edges = ring.len() - 1;
    let owner = |at: usize| {
        let mut list = edge_key(ring[at], ring[at + 1]).and_then(|edge| owners.get(&edge)).cloned().unwrap_or_default();
        list.sort_unstable();
        list
    };
    let generalized = |owned: &[usize]| !owned.is_empty() && owned.iter().all(|&region| eligible(region));
    let cuts: Vec<usize> = (0..edges).filter(|&at| owner(at) != owner((at + edges - 1) % edges)).collect();
    if cuts.is_empty() {
        if !generalized(&owner(0)) {
            return ring.to_vec();
        }
        // A ring no neighbor touches, or one shared whole: generalized alone from its lowest point, so a twin that starts the ring
        // elsewhere draws the same points.
        let start = (0..edges).min_by_key(|&at| key(ring[at])).unwrap_or(0);
        let rotated: Vec<(f64, f64)> = ring[start..edges].iter().chain(&ring[..=start]).copied().collect();
        return arc(&rotated, arcs, area);
    }
    let mut out = Vec::new();
    for (index, &start) in cuts.iter().enumerate() {
        let end = cuts[(index + 1) % cuts.len()];
        let run: Vec<(f64, f64)> = if end > start { ring[start..=end].to_vec() } else { ring[start..edges].iter().chain(&ring[..=end]).copied().collect() };
        let drawn = if generalized(&owner(start)) { arc(&run, arcs, area) } else { run };
        out.extend_from_slice(&drawn[..drawn.len() - 1]);
    }
    out.push(out[0]);
    out
}

/// `run` generalized, the same points whichever way a region walks it.
fn arc(run: &[(f64, f64)], arcs: &mut HashMap<Vec<Key>, Vec<(f64, f64)>>, area: f64) -> Vec<(f64, f64)> {
    let keys: Vec<Key> = run.iter().map(|&p| key(p)).collect();
    let mut reversed_keys = keys.clone();
    reversed_keys.reverse();
    let reversed = reversed_keys < keys;
    let canonical_keys = if reversed { reversed_keys } else { keys };
    let simplified = arcs
        .entry(canonical_keys)
        .or_insert_with(|| {
            let mut canonical = run.to_vec();
            if reversed {
                canonical.reverse();
            }
            visvalingam(&canonical, area)
        })
        .clone();
    if reversed { simplified.into_iter().rev().collect() } else { simplified }
}

/// Weighted Visvalingam–Whyatt over an open run, keeping both ends: the point whose triangle with its neighbors has the least
/// effective area goes first, until every point left stands for at least `area` square pixels. A sharp spike weighs less than a
/// gentle bend of the same area (mapshaper's weighting), so it goes sooner.
fn visvalingam(points: &[(f64, f64)], area: f64) -> Vec<(f64, f64)> {
    let mut kept: Vec<(f64, f64)> = points.to_vec();
    while kept.len() > 2 {
        let (at, least) = (1..kept.len() - 1).map(|at| (at, effective_area(kept[at - 1], kept[at], kept[at + 1]))).fold((0, f64::INFINITY), |best, next| if next.1 < best.1 { next } else { best });
        if least >= area {
            break;
        }
        kept.remove(at);
    }
    kept
}

fn effective_area(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    let triangle = ((b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)).abs() / 2.0;
    let (u, v) = ((a.0 - b.0, a.1 - b.1), (c.0 - b.0, c.1 - b.1));
    let lengths = u.0.hypot(u.1) * v.0.hypot(v.1);
    let cos = if lengths == 0.0 { 0.0 } else { (u.0 * v.0 + u.1 * v.1) / lengths };
    triangle * (1.0 - 0.7 * cos)
}
