//! One module per chart family, planned and drawn on layout's own pieces.

pub mod callout;
pub mod failed;
pub mod geo;
pub mod heatmap;
pub mod heatmap_facet;
pub mod kpi;
pub mod pie;
pub mod plot;
pub mod scatter_frame;
pub mod spark_bar;
pub mod table;


use board_model::style::legend::LegendEdge;

/// What a cartesian plot's natural layout decided, kept by the layouts after it (line, area, bar).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decisions {
    /// Where the side legend stands, `None` where the chart has none.
    pub legend: Option<LegendEdge>,
}
