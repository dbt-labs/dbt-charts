//! Axis-aligned bounds with Vega `Bounds` semantics (vega-scenegraph's `Bounds`).

/// Axis-aligned bounds with Vega `Bounds` semantics (x1/y1 top-left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

impl From<Bounds> for scene::Bounds {
    fn from(b: Bounds) -> Self {
        scene::Bounds { x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 }
    }
}

impl From<scene::Bounds> for Bounds {
    fn from(b: scene::Bounds) -> Self {
        Bounds { x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 }
    }
}

impl Bounds {
    pub fn new(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Bounds { x1, y1, x2, y2 }
    }

    /// Vega `Bounds.set`: the corners in either order, normalized.
    pub fn spanning(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Bounds { x1: x1.min(x2), y1: y1.min(y2), x2: x1.max(x2), y2: y1.max(y2) }
    }

    pub fn union(&mut self, o: &Bounds) {
        self.x1 = self.x1.min(o.x1);
        self.y1 = self.y1.min(o.y1);
        self.x2 = self.x2.max(o.x2);
        self.y2 = self.y2.max(o.y2);
    }

    /// Vega `Bounds.expand(d)` — every side moves outward by `d`.
    pub fn expand(mut self, d: f64) -> Self {
        self.x1 -= d;
        self.y1 -= d;
        self.x2 += d;
        self.y2 += d;
        self
    }

    /// Vega `Bounds.rotate(angle, x, y)`: the box of the four corners
    /// rotated by `angle_deg` (clockwise, y down) about `(x, y)`.
    pub fn rotate(self, angle_deg: f64, x: f64, y: f64) -> Self {
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        let (dx, dy) = (x - x * cos + y * sin, y - x * sin - y * cos);
        let mut out = Bounds::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (px, py) in [(self.x1, self.y1), (self.x1, self.y2), (self.x2, self.y1), (self.x2, self.y2)] {
            out.union(&Bounds::new(
                cos * px - sin * py + dx,
                sin * px + cos * py + dy,
                cos * px - sin * py + dx,
                sin * px + cos * py + dy,
            ));
        }
        out
    }

    /// Vega `Bounds()` (no-arg constructor): the sentinel "nothing unioned
    /// yet" state `facet::grid`'s `grid_layout` port starts
    /// its own accumulator from.
    pub fn empty_new() -> Self {
        Bounds::new(f64::MAX, f64::MAX, -f64::MAX, -f64::MAX)
    }

    /// Vega `Bounds.prototype.translate`.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        self.x1 += dx;
        self.x2 += dx;
        self.y1 += dy;
        self.y2 += dy;
    }
}
