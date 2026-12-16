//! The boxes layout decides: rectangles in board or chart coordinates, sizes and four-sided insets.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn size(&self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    /// The insets between `self`, a cell, and `inner`, the box inside it.
    pub fn insets_of(&self, inner: &Rect) -> Insets {
        Insets {
            top: inner.y - self.y,
            right: (self.x + self.width) - (inner.x + inner.width),
            bottom: (self.y + self.height) - (inner.y + inner.height),
            left: inner.x - self.x,
        }
    }

    /// The rectangle less `insets` on each side; a side never goes negative.
    pub fn inset(&self, insets: Insets) -> Rect {
        Rect {
            x: self.x + insets.left,
            y: self.y + insets.top,
            width: (self.width - insets.left - insets.right).max(0.0),
            height: (self.height - insets.top - insets.bottom).max(0.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

/// The pixels a continuous x range keeps off each plot edge; the two ends are decided apart.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgePad {
    pub left: f64,
    pub right: f64,
}

impl From<f64> for EdgePad {
    fn from(both: f64) -> Self {
        EdgePad { left: both, right: both }
    }
}

impl EdgePad {
    /// The width the range leaves between the two pads, never negative.
    pub fn span(self, width: f64) -> f64 {
        (width - (self.left + self.right)).max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
pub struct Insets {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Insets {
    pub const ZERO: Insets = Insets {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
}

/// A bar's end radius: the authored one, at most this share of the bar's thickness and half its
/// length (`common.rs::bar_corner_radius`).
pub fn bar_corner_radius(authored: f64, thickness: f64, length: f64) -> f64 {
    const THICKNESS_SHARE: f64 = 0.25;
    authored.min(THICKNESS_SHARE * thickness).min(length / 2.0)
}

/// `svg_utils.px`: Python's `round`, half to even; never `-0`.
pub fn px(v: f64) -> f64 {
    v.round_ties_even() + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insets_are_the_cell_edges_to_the_inner_box() {
        let cell = Rect { x: 0.0, y: 0.0, width: 600.0, height: 400.0 };
        let inner = Rect { x: 17.0, y: 44.0, width: 500.0, height: 340.0 };
        assert_eq!(cell.insets_of(&inner), Insets { top: 44.0, right: 83.0, bottom: 16.0, left: 17.0 });
    }
}
