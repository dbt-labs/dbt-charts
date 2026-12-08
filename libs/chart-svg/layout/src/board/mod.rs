//! The board layout: one pass over the layout tree for widths, heights, boxes and the plot edges neighbors share
//! (spec § 6.5). It asks the host about a chart only through `assemble::Facts`; the engine's composer paints the result.

pub mod align;
pub mod assemble;
pub mod band;
pub mod bands;
pub mod card;
pub mod chrome;
pub mod contrast;
pub mod cut_marker;
pub mod column_packer;
pub mod frame;
pub mod grid;
pub mod height;
pub mod prose;
pub mod prose_flow;
pub mod prose_plan;
pub mod tree;
pub mod variables;
pub mod width;
