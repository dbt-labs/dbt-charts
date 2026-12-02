//! The domain half of a torn baseline: which end of a value domain tears and how a tear widens a domain past it. The paper
//! itself is `layout::plot::tear`'s.

use d3rs::scale::{Continuous, Transform};

/// The gap between a torn baseline's deepest bite and the lowest rung it sits below, in px.
pub const RUNG_CLEARANCE: f64 = 4.0;

/// How far past the domain's end the torn edge sits: the bite plus its clearance, so the end draws
/// as a rung of its own above the paper.
pub fn pad(amplitude: f64) -> f64 {
    amplitude + RUNG_CLEARANCE
}

/// The domain end that tears: the one nearest the off-screen zero. `None` when the domain holds
/// zero, where the axis has a real floor to draw.
pub fn torn_edge_value(lo: f64, hi: f64) -> Option<f64> {
    if lo > 0.0 {
        Some(lo)
    } else if hi < 0.0 {
        Some(hi)
    } else {
        None
    }
}

/// `domain`, ascending, widened past its end `edge` so that end sits `pad` of the span in from
/// the plot edge.
pub fn widen_past(transform: Transform, (lo, hi): (f64, f64), edge: f64, pad: f64) -> (f64, f64) {
    if edge == lo {
        (Continuous::new(transform, [lo, hi], [pad, 1.0]).invert(0.0), hi)
    } else {
        (lo, Continuous::new(transform, [lo, hi], [0.0, 1.0 - pad]).invert(1.0))
    }
}
