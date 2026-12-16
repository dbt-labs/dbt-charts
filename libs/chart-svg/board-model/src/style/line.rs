//! The line chart family.

use crate::chart::conditional_formatting::Predicate;
use crate::style::axis::AxisXConditional;
use crate::style::bar::misplaced_defaults;
use crate::style::chart_base::{
    AnnotatedChartStyleMixin, CartesianChartStyle, LineAreaKeyedChartStyleBase,
    QuantitativeAxisChartStyleMixin,
};
use crate::style::marks::{
    LineMarkStyle, LineMarkStyleConditional, PointMarkStyle, PointMarkStyleConditional,
    RuleMarkStyle, TextMarkStyle, TextMarkStyleConditional,
};
use crate::primitives::FillBetweenColor;
use crate::unit::Fraction;
use diagnostic::Diagnostic;
use indexmap::IndexMap;
use model_core::{Patch, Tri};
use model_derive::Model;

/// A fill between a line chart's two series, cut where they cross.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct FillBetweenStyle {
    /// The fill's color: 'neutral' is one tint against the canvas; 'series' gives each stretch the color of the series on top; one color paints every stretch; two colors paint the stretches where the first series is on top in the first and the rest in the second.
    #[model(absent = "neutral")]
    pub color: Option<FillBetweenColor>,
    /// The fill's opacity (0 to 1).
    #[model(absent = "0.16")]
    pub opacity: Option<Fraction>,
}

/// Line-family mark overrides.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LineChartMarksStyle {
    /// Line mark overrides; inherits from global.
    pub line: LineMarkStyle,
    /// Point mark overrides; inherits from global.
    pub point: PointMarkStyle,
    /// Text mark overrides; inherits from global.
    pub text: TextMarkStyle,
    /// Rule mark overrides; inherits from global.
    pub rule: RuleMarkStyle,
}

/// The part of [`LineChartMarksStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LineChartMarksStyleConditional {
    /// Line mark overrides; inherits from global.
    #[model(absent = "the line mark's own style")]
    pub line: Option<LineMarkStyleConditional>,
    /// Point mark overrides; inherits from global.
    #[model(absent = "the point mark's own style")]
    pub point: Option<PointMarkStyleConditional>,
    /// Text mark overrides (the value labels); inherits from global.
    #[model(absent = "the text mark's own style")]
    pub text: Option<TextMarkStyleConditional>,
}

/// The part of [`LineChartStyle`] a conditional rule may set: one predicate plus the mark style
/// that varies per row.
#[derive(Debug, Clone, PartialEq, Model)]
#[allow(clippy::duplicated_attributes)]
#[model(
    constraint(at_least_one_of(
        eq,
        ne,
        lt,
        lte,
        gt,
        gte,
        between,
        "in",
        is_null,
        default,
        message = "A conditional rule requires exactly one condition operator"
    )),
    constraint(at_most_one_of(
        eq,
        ne,
        lt,
        lte,
        gt,
        gte,
        between,
        "in",
        is_null,
        default,
        message = "A conditional rule requires exactly one condition operator, got: {set}"
    )),
    constraint(at_least_one_of(
        axis_x,
        marks,
        message = "A conditional rule requires at least one style to apply"
    ))
)]
pub struct LineChartStyleConditional {
    #[flatten]
    pub predicate: Predicate,
    /// Restyles the x-axis labels the rule matches. A rule on the x column tests each label's own value; a rule on another column tests the rows the label names, which must agree.
    #[model(absent = "the axis's own style")]
    pub axis_x: Option<AxisXConditional>,
    /// Line-family mark overrides.
    #[model(absent = "the marks' own style")]
    pub marks: Option<LineChartMarksStyleConditional>,
}

/// A line layer's own style: its color treatment and mark overrides.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LineLayerStyle {
    /// Palette override for this layer's color series.
    pub color: crate::primitives::LayerColorStyle,
    /// Mark overrides for this line layer.
    pub marks: LineChartMarksStyle,
}

/// Line chart style: chart-level fields + marks sub-block.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LineChartStyle {
    #[flatten]
    pub annotated: AnnotatedChartStyleMixin,
    #[flatten]
    pub quantitative: QuantitativeAxisChartStyleMixin,
    #[flatten]
    pub keyed: LineAreaKeyedChartStyleBase,
    #[flatten]
    pub cartesian: CartesianChartStyle,
    /// Line-family mark overrides.
    #[model(inherit_slot = "Style.charts.marks")]
    pub marks: LineChartMarksStyle,
    /// Fills the gap between the chart's two series, cut where they cross. Off unless set.
    #[model(absent = "no fill between the series")]
    pub fill_between: Option<FillBetweenStyle>,
    /// Rules that restyle a point by its row's value, keyed by column name. Each rule is one condition (eq, ne, lt, lte, gt, gte, between, in, is_null, or default) plus the style it applies: marks.point color, fill, filled, size, shape, opacity and stroke_width, marks.text font color and weight (the value labels), and marks.line.stroke color, width and dasharray. A line segment takes a stroke key only when both of its end points resolve the same value for it, so a run of matching points restyles the segments between them, and the segment stepping into the run keeps the base style; include the boundary point in the condition to draw it. Curve, connect and the other whole-series properties cannot vary per row. Every matching rule applies; where two set the same key the later one wins, so list the more specific rule last. A `default: true` rule applies only when no other rule matched. Two columns cannot patch the same property. Rules style the base layer, not `layers:`.
    #[model(fill = fill_empty)]
    pub conditional: IndexMap<String, Vec<LineChartStyleConditional>>,
}

impl LineChartStyle {
    /// A `default: true` rule is allowed only last in a column's rule list.
    pub fn default_position(style: &Patch<LineChartStyle>) -> Vec<Diagnostic> {
        style
            .conditional
            .iter()
            .flat_map(|(column, rules)| {
                let rules = rules.as_deref().unwrap_or_default();
                let defaults: Vec<bool> = rules
                    .iter()
                    .map(|r| matches!(r.predicate.default, Tri::Value(_)))
                    .collect();
                misplaced_defaults(column, &defaults)
            })
            .collect()
    }
}
