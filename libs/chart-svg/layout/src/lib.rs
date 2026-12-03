//! The layout stage: every pixel decision of the render (rust-render-bind-size-print spec § 6).
//!
//! It reads bind's active time zone and locale scopes. Laws: `docs/laws-labels-expr.md`.

pub mod axis_unit;
pub mod board;
pub mod chrome;
pub mod contract;
pub mod dash;
#[cfg(any(test, feature = "test-support"))]
pub mod dash_probe;
pub mod step_band;
pub mod facet;
pub mod families;
pub mod family;
pub mod geom;
pub mod knockout;
pub mod labels_expr;
pub(crate) mod legacy;
pub mod legend_view;
pub mod markdown_style;
pub mod observed;
pub mod pattern;
pub mod placeholder;
pub mod plot;
pub mod selected;
pub mod spacing;
pub mod scene_path;
pub mod text;
pub mod text_ink;
pub mod tier;
pub mod time_labels;
pub mod time_ladder;
pub mod time_part;
pub mod title;
pub mod vega_bounds;
