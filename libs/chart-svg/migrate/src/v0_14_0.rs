//! The 0.13.0 -> 0.14.0 boundary.
//!
//! - **`style.charts.tooltip.max_rows` is removed.** An x-unified tooltip lists every series
//!   and folds into "+N" only the rows the viewport has no room for.

use crate::decl::{Declarations, Deletion, Grammars};

const TOOLTIP_MAX_ROWS_REASON: &str = "A multi-series tooltip lists every series and folds into \"+N\" only the rows the viewport has no room for.";

pub fn declarations(g: &Grammars) -> Declarations {
    let mut max_rows = Deletion::new(
        g.source,
        g.target,
        &["style", "charts", "tooltip", "max_rows"],
    );
    max_rows.reason = Some(TOOLTIP_MAX_ROWS_REASON.into());
    Declarations {
        deletions: vec![max_rows],
        ..Declarations::default()
    }
}
