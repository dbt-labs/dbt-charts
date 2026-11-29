//! `best_spot` picks the candidate box that overlaps the least ink, for annotation notes
//! (`place::arrange`). A value label's placement is `plot::placement`.

use crate::vega_bounds::Bounds;

/// Overlap areas and distances closer than this tie.
pub const EPS: f64 = 1e-6;

/// The area `a` and `b` share.
pub fn intersection(a: &Bounds, b: &Bounds) -> f64 {
    (a.x2.min(b.x2) - a.x1.max(b.x1)).max(0.0) * (a.y2.min(b.y2) - a.y1.max(b.y1)).max(0.0)
}

/// The summed area `b` shares with `obstacles`.
pub fn overlap(b: &Bounds, obstacles: &[Bounds]) -> f64 {
    obstacles.iter().map(|o| intersection(b, o)).sum()
}

/// The index of the best of `candidates` (`(group, box)`; the text's own box
/// first). A box not within `room` is skipped. The least overlap wins, then
/// the earlier group, then the shortest move from the first box's center.
pub fn best_spot(candidates: &[(u8, Bounds)], room: &Bounds, obstacles: &[Bounds]) -> usize {
    let inside =
        |b: &Bounds| b.x1 >= room.x1 - EPS && b.y1 >= room.y1 - EPS && b.x2 <= room.x2 + EPS && b.y2 <= room.y2 + EPS;
    let center = |b: &Bounds| ((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0);
    let (sx, sy) = center(&candidates[0].1);
    let mut best: Option<(f64, u8, f64, usize)> = None;
    for (k, (group, b)) in candidates.iter().enumerate() {
        if !inside(b) {
            continue;
        }
        let (cx, cy) = center(b);
        let (o, d) = (overlap(b, obstacles), (cx - sx).hypot(cy - sy));
        let better = |(bo, bg, bd, _): (f64, u8, f64, usize)| {
            o < bo - EPS || (o < bo + EPS && (*group < bg || (*group == bg && d < bd - EPS)))
        };
        if best.is_none_or(better) {
            best = Some((o, *group, d, k));
        }
    }
    best.map_or(0, |(_, _, _, k)| k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: f64, y: f64) -> Bounds {
        Bounds::new(x, y, x + 10.0, y + 10.0)
    }

    #[test]
    fn least_overlap_wins_then_group_then_distance() {
        let room = Bounds::new(0.0, 0.0, 100.0, 100.0);
        let wall = [b(0.0, 0.0)];
        // Start overlaps the wall; the later group's clear box beats it.
        let picked = best_spot(&[(0, b(0.0, 0.0)), (2, b(40.0, 0.0)), (1, b(60.0, 0.0))], &room, &wall);
        assert_eq!(picked, 2, "equal overlap: the earlier group wins");
        let picked = best_spot(&[(0, b(0.0, 0.0)), (1, b(60.0, 0.0)), (1, b(20.0, 0.0))], &room, &wall);
        assert_eq!(picked, 2, "same group: the shorter move wins");
    }

    #[test]
    fn a_box_outside_room_is_never_picked_and_a_clear_start_stays() {
        let room = Bounds::new(0.0, 0.0, 30.0, 30.0);
        assert_eq!(best_spot(&[(0, b(0.0, 0.0)), (1, b(50.0, 0.0))], &room, &[]), 0);
        let wall = [b(0.0, 0.0)];
        assert_eq!(best_spot(&[(0, b(0.0, 0.0)), (1, b(50.0, 0.0))], &room, &wall), 0);
    }

    #[test]
    fn a_label_wholly_on_a_dark_fill_takes_the_canvas_color() {
        use crate::plot::annotation::{text_over_fills, DataMark};
        let dark = DataMark::Tinted(Box::new(DataMark::rect(0.0, 0.0, 100.0, 100.0)), "#10204a".into(), 1.0);
        let on = Bounds::new(10.0, 10.0, 30.0, 21.0);
        assert_eq!(text_over_fills(std::slice::from_ref(&dark), "#ffffff", &on, "#313233").unwrap(), "#ffffff");
        let half_off = Bounds::new(90.0, 10.0, 110.0, 21.0);
        assert_eq!(text_over_fills(&[dark], "#ffffff", &half_off, "#313233").unwrap(), "#313233");
    }
}
