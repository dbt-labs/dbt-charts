//! What the the engine painters add to the tear law in `layout::plot::tear`: the rung a tear
//! unlabels and a value axis's tear node.

use ::layout::chrome::axis_style::TornBaselineStyle;
pub use ::layout::plot::tear::{pad, same_value, tear_cubics, torn_across_at, torn_edge_value, torn_inward, torn_node, torn_slice, widen_past};
use ::layout::plot::tear::Cubic;

/// `visible` (a value axis's per-rung label mask, `None` showing every rung) with the torn
/// edge's rung hidden: a tear is no floor, so its value goes unlabeled.
pub fn unlabeled(visible: Option<Vec<bool>>, ticks: &[f64], edge: Option<f64>) -> Option<Vec<bool>> {
    let Some(edge) = edge else {
        return visible;
    };
    Some(ticks.iter().enumerate().map(|(i, &tv)| tv != edge && visible.as_ref().is_none_or(|v| v[i])).collect())
}

/// The tear of a value axis whose domain excludes zero, on the edge nearest
/// zero.
pub struct ValueTear<'a> {
    pub tear: &'a TornBaselineStyle,
    pub edge: f64,
}

impl<'a> ValueTear<'a> {
    pub fn of(tear: Option<&'a TornBaselineStyle>, lo: f64, hi: f64) -> Option<Self> {
        let tear = tear.filter(|t| t.enabled)?;
        torn_edge_value(lo, hi).map(|edge| Self { tear, edge })
    }

    /// The tear, biting into a plot `across` px deep on the value axis and
    /// `along` px wide the other way. `edge_px` is the edge's position on the
    /// value axis.
    pub fn cubics(&self, edge_px: f64, across: f64, along: f64) -> Vec<Cubic> {
        tear_cubics(self.tear.amplitude, (0.0, along), edge_px, torn_inward(edge_px, 0.0, across), self.edge)
    }
}
