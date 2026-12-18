//! The cartesian frame every bar, line, area, scatter, histogram and heatmap lays out through: the plot box and its negotiation, the value axis on any side,
//! and the band and time axes. A family's marks are its painter's: `points` draws a scatter's and
//! `lines` a line's, with the density-adaptive stroke law its edge pad shares with the frame.

pub mod annotation;
pub mod areas;
pub mod band_axis;
pub mod bar_labels;
pub mod bars;
pub mod bins;
pub mod cartesian;
pub mod fill_between;
pub mod constants;
pub mod continuous_bars;
pub mod early_ends;
pub mod empty;
pub mod endpoint_rail;
pub mod facet;
pub mod gradient_legend;
mod grid_meet;
pub mod in_plot_names;
pub mod key;
pub mod label;
pub mod label_view;
pub mod layer_labels;
pub mod legend;
pub mod line_labels;
pub mod line_styles;
pub mod lines;
pub mod named_layout;
pub mod negotiate;
pub mod pad;
pub mod patterns;
pub mod placement;
pub mod plot_height;
pub mod points;
pub mod rail;
pub mod ribbons;
pub mod rules;
pub mod seat;
pub mod segments;
pub mod series_names;
pub mod strip_key;
pub mod strip_plan;
mod block_plan;
pub mod support_table;
pub mod support_table_columns;
pub mod tear;
pub mod top_rail;
pub mod off_chart;
pub mod torn_outlier;
pub mod tilt;
pub mod time_axis;
pub mod time_cadence;
pub mod value_axis;
pub mod xray;

pub use cartesian::{draw, plan, plan_at, plan_strip, Env, Heading, Painted, PlotPlan};
