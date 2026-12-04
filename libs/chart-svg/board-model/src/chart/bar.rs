//! Bars, and the histogram that bins x. Both tags read one model
//! (Python's `BarChart`), so the struct cannot see which tag it was read under. A rule that
//! depends on it names the tag (`read_under = "type"`): the histogram's tooltip, y_start,
//! annotations, pattern, outliers, layers, support_table and key-type rules are declared constraints, in
//! the order Python's `BarChart.__constraints__` states them: the first a board breaks is the
//! message it gets.

use super::annotation::Annotation;
use super::layer::CartesianLayer;
use super::{CartesianChartFields, NonBlankColumn, PatternChannelField, TooltipFields};
use crate::style::bar::BarChartStyle;
use model_derive::Model;

/// Bar or histogram chart; a histogram adds automatic x binning.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(
    read_under = "type",
    constraint(forbids(
        support_table,
        when(is_in(type, "histogram")),
        message = "chart.support_table is not supported for chart type 'histogram' in v1. Supported chart types: area, bar, funnel, line."
    )),
    constraint(not_null(
        y_start,
        message = "y_start names no column; remove it for bars that start at zero."
    )),
    constraint(forbids(
        layers,
        when(is_in(type, "histogram", "funnel")),
        nonempty(layers),
        message = "chart.layers is not supported for chart type {type!r}. Supported chart types: area, bar, line, scatter."
    )),
    constraint(forbids(
        pattern,
        "style.pattern",
        when(is_in(type, "histogram")),
        message = "pattern is not supported on type: histogram: its bars are bins of rows, so a column has no single value to pattern by."
    )),
    constraint(forbids(
        "style.outliers",
        when(is_in(type, "histogram")),
        message = "style.outliers is not supported on type: histogram: its bars are bins of rows, so there is no bar to tear."
    )),
    constraint(forbids(
        "style.key.type",
        when(is_in(type, "histogram"), is_in("style.key.type", "direct")),
        message = "style.key.type: direct is not supported on type: histogram: it has one series, so there are no series labels to print. Set the type to `legend` or `auto`, or remove it."
    )),
    constraint(forbids(
        "style.axis_x.type",
        when(is_in(type, "histogram")),
        message = "style.axis_x.type is not supported on type: histogram: a histogram bins a numeric x, so its x scale is always continuous."
    )),
    constraint(forbids(
        annotations,
        when(is_in(type, "histogram")),
        nonempty(annotations),
        message = "annotations are not supported on type: histogram: a histogram bins x, so an anchor has no category or date slot to name."
    )),
    constraint(forbids(
        tooltip,
        when(is_in(type, "histogram")),
        message = "tooltip is not supported on type: histogram: a bar there is a bin of rows, not one row, so a column has no single value to show."
    )),
    constraint(forbids(
        tooltip,
        when(set(y_start)),
        message = "tooltip is not supported with y_start: a ranged bar's card shows its start, end and difference."
    )),
    constraint(forbids(
        y_start,
        when(is_in(type, "histogram")),
        message = "y_start is not supported on type: histogram — a histogram's bars count from zero, so it takes no y_start."
    )),
    constraint(forbids(
        y_start,
        when(is_in(type, "funnel")),
        message = "y_start is not supported on type: funnel: a funnel centers each bar, so a bar has no start of its own. Use type: bar for ranged bars."
    )),
    constraint(forbids(
        y_start,
        when(is_in("style.stack", "zero", "normalize", "center")),
        message = "`y_start` sets each bar's start, so it can't be stacked; remove `style.stack` or `y_start`."
    )),
    constraint(forbids(
        y_start,
        when(list(y)),
        message = "y_start sets one start per bar, so y must name a single column, not a list."
    )),
    constraint(forbids(
        group,
        when(is_in(type, "histogram", "funnel")),
        message = "group is not supported on type: {type!r}: only a bar splits into side-by-side piles."
    )),
    constraint(requires(
        color,
        when(set(group)),
        message = "group needs a color: each bar is a pile of color segments. Add color, or remove group."
    )),
    constraint(forbids(
        group,
        when(not_in("style.stack", "zero", "normalize", "center")),
        message = "group needs an active style.stack (zero, normalize or center): each bar is a stack. For plain side-by-side bars, use color alone."
    )),
    constraint(forbids(
        group,
        when(list(y)),
        message = "group needs a single y column, not a list."
    ))
)]
#[allow(clippy::duplicated_attributes)]
pub struct BarChart {
    #[flatten]
    pub tooltip: TooltipFields,
    #[flatten]
    pub cartesian: CartesianChartFields,
    #[flatten]
    pub pattern: PatternChannelField,
    /// Column each bar starts from instead of zero (waterfall, range, Gantt, lollipop). Same kind as y: both numeric, or both dates. Not with stacking.
    #[model(absent = "bars start at zero")]
    pub y_start: Option<NonBlankColumn>,
    /// Column that places bars side by side within each x value, one bar per value; each bar is a stack of the color series. Needs color and an active style.stack. style.series_order orders the bars as it orders the segments.
    #[model(absent = "each x value holds one bar per color series, or one pile")]
    pub group: Option<NonBlankColumn>,
    /// Appearance overrides for this chart alone.
    #[model(fill = fill_style, nullable, role = patch)]
    pub style: BarChartStyle,
    /// Extra marks on one shared x, each with its own type. Not supported when type: histogram: a histogram bins x and aggregates to a count, so there is no shared y measure for an overlay to plot against.
    #[model(fill = fill_empty, nullable)]
    pub layers: Vec<CartesianLayer>,
    /// Rules, bands, notes and trends drawn on the chart. Not supported when type: histogram.
    #[model(fill = fill_empty, nullable)]
    pub annotations: Vec<Annotation>,
}
