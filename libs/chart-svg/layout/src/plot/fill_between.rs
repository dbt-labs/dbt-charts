//! `style.fill_between`: the fill between a line chart's two series, cut stretch by stretch at the point where the
//! drawn lines cross, so a stretch's ink never changes at a sample unless the lines meet there. The fill follows the
//! lines as drawn, curves included: where a line bridges a null it bridges too, and it breaks only where a line breaks.

use bind::bound::{FillBetween, FillBetweenInk};
use d3rs::shape::{stacked_area_path, Curve};
use diagnostic::{diag, refuse, Diagnostic};
use scene::{Attrs, Node, Role};

use crate::contract::connected_group;
use crate::scene_path::scene_path;

/// A drawn line as polylines, one per subpath, its curves sampled: the fill is cut and painted on the line as drawn,
/// not on the chords between its samples. A line that steps or doubles back in x has no single height at an x, so it is
/// refused by name.
pub fn drawn(line: &scene::PathData) -> Result<Vec<Vec<(f64, f64)>>, Diagnostic> {
    let mut runs = crate::plot::annotation::geometry::flatten(line, &scene::Affine::IDENTITY)?;
    // A lone sample draws as `M x,y Z`, which comes back as its point twice.
    runs.iter_mut().for_each(|run| run.dedup());
    if runs.iter().any(|run| run.windows(2).any(|pair| pair[1].0 <= pair[0].0)) {
        return Err(Diagnostic::refused(refuse!("style.fill_between over a line that steps or turns back in x is not supported")));
    }
    Ok(runs)
}

/// A walk along a line's runs in increasing x, so pairing two lines is one pass over their points.
struct Cursor<'a> {
    runs: &'a [Vec<(f64, f64)>],
    run: usize,
    segment: usize,
}

impl Cursor<'_> {
    /// The line's height at `x`, with the run it falls in; `x` never decreases between calls.
    fn at(&mut self, x: f64) -> Option<(usize, f64)> {
        while let Some(run) = self.runs.get(self.run) {
            match run.as_slice() {
                [] => {}
                [only] if only.0 == x => return Some((self.run, only.1)),
                [first, .., last] if first.0 <= x && x <= last.0 => {
                    while run[self.segment + 1].0 < x {
                        self.segment += 1;
                    }
                    let ((x0, y0), (x1, y1)) = (run[self.segment], run[self.segment + 1]);
                    return Some((self.run, y0 + (x - x0) / (x1 - x0) * (y1 - y0)));
                }
                [first, ..] if x < first.0 => return None,
                _ => {}
            }
            self.run += 1;
            self.segment = 0;
        }
        None
    }
}

/// The `(x, a, b)` runs the fill spans: at each x either line has a point, both heights there, a new run wherever
/// either line leaves its run.
pub fn paired(a: &[Vec<(f64, f64)>], b: &[Vec<(f64, f64)>]) -> Vec<Vec<(f64, f64, f64)>> {
    let mut xs: Vec<f64> = a.iter().chain(b).flatten().map(|(x, _)| *x).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let (mut on_a, mut on_b) = (Cursor { runs: a, run: 0, segment: 0 }, Cursor { runs: b, run: 0, segment: 0 });
    let mut runs: Vec<Vec<(f64, f64, f64)>> = Vec::new();
    let mut last: Option<(usize, usize)> = None;
    for x in xs {
        match (on_a.at(x), on_b.at(x)) {
            (Some((run_a, ya)), Some((run_b, yb))) => {
                if last != Some((run_a, run_b)) {
                    runs.push(Vec::new());
                    last = Some((run_a, run_b));
                }
                runs.last_mut().into_iter().for_each(|run| run.push((x, ya, yb)));
            }
            _ => last = None,
        }
    }
    runs
}

/// `runs` of `(x, a, b)` in pixels (y down), cut into stretches where one side stays on top: each stretch is its
/// triples and whether `a` is the upper one. A crossing between two samples ends one stretch and opens the next at the
/// crossing; a sample where the two meet does the same.
pub fn stretches(runs: &[Vec<(f64, f64, f64)>]) -> Vec<(Vec<(f64, f64, f64)>, bool)> {
    let mut out = Vec::new();
    let mut close = |piece: Vec<(f64, f64, f64)>| {
        if let Some(a_on_top) = piece.iter().find(|(_, a, b)| a != b).map(|(_, a, b)| a < b) {
            out.push((piece, a_on_top));
        }
    };
    for run in runs.iter().filter(|run| run.len() > 1) {
        let mut piece = vec![run[0]];
        for pair in run.windows(2) {
            let ((x0, a0, b0), (x1, a1, b1)) = (pair[0], pair[1]);
            let (d0, d1) = (a0 - b0, a1 - b1);
            if d0 * d1 < 0.0 {
                let t = d0 / (d0 - d1);
                let (x, y) = (x0 + t * (x1 - x0), a0 + t * (a1 - a0));
                piece.push((x, y, y));
                close(std::mem::replace(&mut piece, vec![(x, y, y)]));
            }
            piece.push(pair[1]);
            if d1 == 0.0 {
                close(std::mem::replace(&mut piece, vec![pair[1]]));
            }
        }
        close(piece);
    }
    out
}

/// The ink of a stretch where the first series is on top, and of one where the second is.
pub fn inks(fill_between: &FillBetween, (first, second): (&str, &str), canvas: &str) -> Result<(String, String), Diagnostic> {
    Ok(match &fill_between.ink {
        FillBetweenInk::Series => (first.to_string(), second.to_string()),
        FillBetweenInk::One(color) => (color.clone(), color.clone()),
        FillBetweenInk::Two(on_first, on_second) => (on_first.clone(), on_second.clone()),
        FillBetweenInk::Neutral => {
            let neutral = if dbt_charts_color::is_light_canvas(canvas).map_err(diag::err_internal)? { "#000000" } else { "#ffffff" };
            (neutral.to_string(), neutral.to_string())
        }
    })
}

/// The fill's group: one path per stretch, in the ink of the series on top, straight between the sampled points.
pub fn fill(runs: &[Vec<(f64, f64, f64)>], (first, second): (&str, &str), opacity: f64) -> Node {
    let paths = stretches(runs)
        .into_iter()
        .map(|(piece, first_on_top)| {
            let attrs = Attrs::new().set("fill", if first_on_top { first } else { second }).num("fill-opacity", opacity).set("class", "fill-between");
            Node::path(Role::Chrome, scene_path(&stacked_area_path(std::slice::from_ref(&piece), Curve::Linear)), attrs)
        })
        .collect();
    connected_group("area", "layer_1_marks", paths)
}

#[cfg(test)]
mod tests {
    use super::{paired, stretches};

    #[test]
    fn a_crossing_between_samples_cuts_at_the_interpolated_point() {
        // a above b (smaller y), then below: they cross halfway between x = 0 and x = 10.
        let cut = stretches(&[vec![(0.0, 10.0, 20.0), (10.0, 20.0, 10.0), (20.0, 25.0, 5.0)]]);
        assert_eq!(cut.len(), 2);
        assert_eq!(cut[0], (vec![(0.0, 10.0, 20.0), (5.0, 15.0, 15.0)], true));
        assert_eq!(cut[1], (vec![(5.0, 15.0, 15.0), (10.0, 20.0, 10.0), (20.0, 25.0, 5.0)], false));
    }

    #[test]
    fn a_pair_that_never_crosses_is_one_stretch() {
        let cut = stretches(&[vec![(0.0, 1.0, 5.0), (1.0, 2.0, 6.0), (2.0, 1.0, 9.0)]]);
        assert_eq!(cut.len(), 1);
        assert!(cut[0].1);
    }

    #[test]
    fn a_touch_at_a_sample_ends_the_stretch_there() {
        let cut = stretches(&[vec![(0.0, 1.0, 5.0), (1.0, 3.0, 3.0), (2.0, 6.0, 2.0)]]);
        assert_eq!(cut.iter().map(|(_, top)| *top).collect::<Vec<_>>(), vec![true, false]);
    }

    #[test]
    fn a_lone_sample_is_one_point() {
        let line = scene::PathData::default().move_to(0.0, 0.0).line_to(10.0, 5.0).move_to(20.0, 3.0).close();
        assert_eq!(super::drawn(&line).unwrap(), vec![vec![(0.0, 0.0), (10.0, 5.0)], vec![(20.0, 3.0)]]);
    }

    #[test]
    fn a_line_that_turns_back_in_x_is_refused() {
        let line = scene::PathData::default().move_to(0.0, 0.0).line_to(10.0, 5.0).line_to(10.0, 9.0);
        assert!(super::drawn(&line).is_err());
    }

    #[test]
    fn a_vertex_one_line_bridges_is_read_off_its_segment() {
        let pairs = paired(&[vec![(0.0, 0.0), (20.0, 20.0)]], &[vec![(0.0, 30.0), (10.0, 30.0), (20.0, 30.0)]]);
        assert_eq!(pairs, vec![vec![(0.0, 0.0, 30.0), (10.0, 10.0, 30.0), (20.0, 20.0, 30.0)]]);
    }

    #[test]
    fn a_break_in_either_line_breaks_the_fill() {
        let pairs = paired(&[vec![(0.0, 0.0), (10.0, 0.0)], vec![(20.0, 0.0), (30.0, 0.0)]], &[vec![(0.0, 5.0), (30.0, 5.0)]]);
        assert_eq!(pairs, vec![vec![(0.0, 0.0, 5.0), (10.0, 0.0, 5.0)], vec![(20.0, 0.0, 5.0), (30.0, 0.0, 5.0)]]);
    }
}
