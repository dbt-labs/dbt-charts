//! A strip's legend, whichever kind it is: symbols or a color bar. It stands on an edge of its plot, slides along that edge for
//! an `align` or floats at its corner, and joins the plot's fit by its far edge alone; the families that draw one (the geo
//! maps, the heatmap) share these readings of where it sits.

use bind::legend_position::Placement;
use board_model::style::legend::LegendEdge;
use diagnostic::Diagnostic;
use scene::Node;

use super::gradient_legend::GradientLegend;
use super::legend::{placed_at, strip_reach, SideLegend};
use crate::geom::{Insets, Size};

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)] // one or two per chart
pub enum Key {
    Symbols(SideLegend),
    Bar(GradientLegend),
}

impl Key {
    pub fn placement(&self) -> Placement {
        match self {
            Self::Symbols(legend) => legend.placement(),
            Self::Bar(legend) => legend.placement(),
        }
    }

    pub fn side(&self) -> LegendEdge {
        self.placement().edge
    }

    /// The box `(width, height)`.
    pub fn size(&self) -> (f64, f64) {
        match self {
            Self::Symbols(legend) => legend.size(),
            Self::Bar(legend) => legend.size(),
        }
    }

    /// The group's top left beside a `plot` whose axes reach `axis` past its edges, started along its edge.
    pub fn origin(&self, plot: Size, axis: Insets) -> (f64, f64) {
        match self {
            Self::Symbols(legend) => legend.origin(plot, axis, 0.0, axis.bottom),
            Self::Bar(legend) => legend.origin(plot, axis),
        }
    }

    /// `gutters` grown by the strip's far edge (`legend_fit_bounds`); a floating legend joins no bound.
    pub fn widen(&self, gutters: Insets, plot: Size, axis: Insets) -> Insets {
        if self.placement().overlay {
            return gutters;
        }
        strip_reach(self.side(), self.origin(plot, axis), self.size(), gutters, plot, axis)
    }

    /// Where the group stands: at its corner when it floats, else at the start of its strip, slid along the edge for `align`
    /// (`legend_slide`). A block no smaller than its plot has no room to slide in, which production raises as
    /// `ERR-LEGEND-ALIGN-UNSUPPORTED`.
    pub fn placed(&self, chart_id: &str, plot: Size, axis: Insets) -> Result<(f64, f64), Diagnostic> {
        placed_at(chart_id, self.placement(), self.origin(plot, axis), self.size(), plot)
    }

    /// The legend's nodes with the group's top left at `at`; a floating one's labels stand on an outline of `canvas`.
    pub fn nodes(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        match self {
            Self::Symbols(legend) => legend.paint(at, canvas),
            Self::Bar(legend) => legend.nodes(at, canvas),
        }
    }
}
