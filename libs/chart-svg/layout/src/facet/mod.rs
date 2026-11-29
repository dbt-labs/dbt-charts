//! The small-multiples composition laws: the grid sizing of Vega's `gridLayout`, which a faceted
//! chart's panels are placed by, the per-panel width budget, and the composer's pure helpers
//! (axis reach, the overshoot correction, the solve against the card's box), the chrome stacked above the grid,
//! and the panel and row-axis data a family hands the composer.

pub mod budget;
pub mod chrome;
pub mod compose;
pub mod constants;
pub mod frame;
pub mod grid;
pub mod panel;
pub mod solve;
