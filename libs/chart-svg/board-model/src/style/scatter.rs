//! The scatter chart family.

use crate::chart::conditional_formatting::Predicate;
use crate::primitives::SizeScaleStyle;
use crate::string_enum;
use crate::style::axis::AxisXConditional;
use crate::style::bar::misplaced_defaults;
use crate::style::chart_base::{
    AnnotatedChartStyleMixin, CartesianChartStyle, LegendKeyedChartStyleBase,
    QuantitativeAxisChartStyleMixin,
};
use crate::style::marks::{
    PointMarkStyle, RingedPointMarkStyle, RingedPointMarkStyleConditional, TextMarkStyle,
    TextMarkStyleConditional,
};
use diagnostic::Diagnostic;
use indexmap::IndexMap;
use model_core::{Patch, Cx, FromNode, Leaf, Merge, Node, ReadScalar, Tri, TypeExpr};
use model_derive::Model;

string_enum!(
    /// How a scatter draws its axes at rest.
    ScatterFrame { Full = "full", Range = "range" }
);
string_enum!(
    /// A series symbol of a framed scatter.
    ScatterSeriesSymbol {
        HollowCircle = "hollow_circle", Plus = "plus", OpenTriangle = "open_triangle", Cross = "cross",
        Diamond = "diamond", Tripod = "tripod", Square = "square", Asterisk = "asterisk"
    }
);

crate::style::axis::non_empty_list!(
    /// The symbols a framed scatter's series take: at least one, none twice.
    ScatterSeriesSymbols,
    ScatterSeriesSymbol,
    distinct
);

/// Scatter-family mark overrides.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct ScatterChartMarksStyle {
    /// Point mark overrides; inherits from global.
    pub point: RingedPointMarkStyle,
    /// Text mark overrides; inherits from global.
    pub text: TextMarkStyle,
}

/// Scatter-layer mark overrides: plain points, which carry no halo.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct ScatterLayerMarksStyle {
    /// Point mark overrides; inherits from the scatter family.
    pub point: PointMarkStyle,
    /// Text mark overrides; inherits from the scatter family.
    pub text: TextMarkStyle,
}

/// The part of [`ScatterChartMarksStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct ScatterChartMarksStyleConditional {
    /// Point mark overrides; inherits from global.
    #[model(absent = "the point mark's own style")]
    pub point: Option<RingedPointMarkStyleConditional>,
    /// Text mark overrides (the value labels); inherits from global.
    #[model(absent = "the text mark's own style")]
    pub text: Option<TextMarkStyleConditional>,
}

/// The part of [`ScatterChartStyle`] a conditional rule may set: one predicate plus the mark style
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
pub struct ScatterChartStyleConditional {
    #[flatten]
    pub predicate: Predicate,
    /// Restyles the x-axis labels the rule matches. A rule on the x column tests each label's own value; a rule on another column tests the rows the label names, which must agree.
    #[model(absent = "the axis's own style")]
    pub axis_x: Option<AxisXConditional>,
    /// Mark overrides.
    #[model(absent = "the marks' own style")]
    pub marks: Option<ScatterChartMarksStyleConditional>,
}

/// A scatter layer's own style: its color treatment and mark overrides.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct ScatterLayerStyle {
    /// Palette override for this layer's color series.
    pub color: crate::primitives::LayerColorStyle,
    /// Mark overrides for this scatter layer.
    pub marks: ScatterLayerMarksStyle,
}

/// Scatter chart style: chart-level fields + marks sub-block.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct ScatterChartStyle {
    #[flatten]
    pub annotated: AnnotatedChartStyleMixin,
    #[flatten]
    pub quantitative: QuantitativeAxisChartStyleMixin,
    #[flatten]
    pub keyed: LegendKeyedChartStyleBase,
    #[flatten]
    pub cartesian: CartesianChartStyle,
    /// Scatter-family mark overrides.
    #[model(inherit_slot = "Style.charts.marks")]
    pub marks: ScatterChartMarksStyle,
    /// Area range and scale type of the `size:` channel.
    pub size: SizeScaleStyle,
    /// How the axes draw: in full, or as a range frame over the data.
    pub frame: ScatterFrame,
    /// Each series' symbol, in series order, under a range frame.
    #[model(absent = "the point mark's own shape")]
    pub series_symbols: Option<ScatterSeriesSymbols>,
    /// Rules that restyle a point by its row's value, keyed by column name. Each rule is one condition (eq, ne, lt, lte, gt, gte, between, in, is_null, or default) plus the style it applies: marks.point color, fill, filled, size, shape, opacity and stroke_width, and marks.text font color and weight. A rule size or shape overrides a `size:` or `shape:` channel for the points it matches; the legend is unchanged. Every matching rule applies; where two set the same key the later one wins, so list the more specific rule last. A `default: true` rule applies only when no other rule matched. Two columns cannot patch the same property. Rules style the base layer, not `layers:`.
    #[model(fill = fill_empty)]
    pub conditional: IndexMap<String, Vec<ScatterChartStyleConditional>>,
}

impl ScatterChartStyle {
    /// A `default: true` rule is allowed only last in a column's rule list.
    pub fn default_position(style: &Patch<ScatterChartStyle>) -> Vec<Diagnostic> {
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
