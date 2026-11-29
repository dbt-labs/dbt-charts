//! What a family's `layout` hands back. `bind` is the family's own (its `Bound`
//! holds what the data decides); `layout` fits that to a cell and returns
//! nodes, the box the data occupies, and the findings it raised.

use diagnostic::Diagnostic;
use scene::Node;

pub use ::layout::geom::{Insets, Rect};

/// The widths a family can be hugged to: the narrowest it draws and the one it
/// asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntrinsicWidth {
    pub min: f64,
    pub preferred: f64,
}

/// A family's laid-out cell.
#[derive(Debug)]
pub struct Layout {
    /// The box the data is drawn in, in the cell's coordinates.
    pub data_box: Rect,
    /// The chrome (title, legend) between the cell's edges and `data_box`.
    pub insets: Insets,
    pub nodes: Vec<Node>,
    /// Findings the layout raised, in the order it raised them.
    pub diagnostics: Vec<Diagnostic>,
    /// Where the title group sits in `data_box` coordinates, for the caller that
    /// paints it (`FrameTitle::paint` takes it to place the title); `None` when untitled.
    pub title_pos: Option<(f64, f64)>,
}
