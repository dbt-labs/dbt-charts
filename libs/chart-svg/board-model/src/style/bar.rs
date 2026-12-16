//! The bar chart family.

use crate::board::{HorizontalCap, VerticalCap};
use crate::chart::conditional_formatting::Predicate;
use crate::primitives::PatternStyle;
use crate::rule::Auto;
use crate::string_enum;
use crate::style::axis::AxisXConditional;
use crate::style::chart_base::{
    AnnotatedChartStyleMixin, BarKeyedChartStyleBase, CartesianChartStyle,
    QuantitativeAxisChartStyleMixin,
};
use crate::style::marks::{
    BarMarkStyle, BarMarkStyleConditional, TextMarkStyle, TextMarkStyleConditional,
};
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::Engine;
use model_core::{Patch, Tri};
use model_derive::Model;

string_enum!(
    /// Preferred bar orientation, beside `auto`.
    Orientation { Horizontal = "horizontal", Vertical = "vertical" }
);
string_enum!(
    /// How series stack: not at all, from zero, to a share, or around the center.
    StackMode { None = "none", Zero = "zero", Normalize = "normalize", Center = "center" }
);
string_enum!(
    /// The order of a chart's series in a stack or group.
    SeriesOrder { Value = "value", Data = "data", Alphabetical = "alphabetical" }
);
string_enum!(
    /// A keyword for the spacing within a group of bars, beside a number.
    Overlap {
        Auto = "auto",
        None = "none",
        Flush = "flush",
        Partial = "partial",
        Full = "full",
    }
);

/// Bar-family mark overrides. Only bar and text (endpoint labels) are valid.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarChartMarksStyle {
    /// Bar mark overrides for bar charts; inherits from global.
    pub bar: BarMarkStyle,
    /// Text mark overrides for bar endpoint labels; inherits from global.
    pub text: TextMarkStyle,
}

/// The part of [`BarChartMarksStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarChartMarksStyleConditional {
    /// Bar mark overrides for bar charts; inherits from global.
    #[model(absent = "the bar mark's own style")]
    pub bar: Option<BarMarkStyleConditional>,
    /// Text mark overrides for bar endpoint labels; inherits from global.
    #[model(absent = "the text mark's own style")]
    pub text: Option<TextMarkStyleConditional>,
}

/// The part of [`BarChartStyle`] a conditional rule may set: one predicate plus the mark style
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
pub struct BarChartStyleConditional {
    #[flatten]
    pub predicate: Predicate,
    /// Restyles the x-axis labels the rule matches. A rule on the x column tests each label's own value; a rule on another column tests the rows the label names, which must agree.
    #[model(absent = "the axis's own style")]
    pub axis_x: Option<AxisXConditional>,
    /// Mark overrides.
    #[model(absent = "the marks' own style")]
    pub marks: Option<BarChartMarksStyleConditional>,
}

/// Band-scale padding for grouped (side-by-side) bars.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(
    constraint(range(padding_inner, ge = 0, lt = 1)),
    constraint(range(padding_outer, ge = 0, lt = 1))
)]
#[allow(clippy::duplicated_attributes)]
pub struct BarGroupedStyle {
    /// Gap between groups, as a share of the band step.
    pub padding_inner: f64,
    /// Margin at both plot edges, as a share of the band step.
    pub padding_outer: f64,
}

/// Thickest a category bar or column may be: the plot shrinks along the category axis until a bar is the cap.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarMaxThicknessStyle {
    /// Thickest a horizontal bar may be: pixels, or a percent of the plot's width such as '20%'.
    pub horizontal: HorizontalCap,
    /// Widest a column may be: pixels, or a percent of the plot's height such as '33.333333333333336%' (a third); 'none' leaves columns uncapped.
    pub vertical: VerticalCap,
}

/// Moves a horizontal bar chart's category names above their bars when the names beside the bars take too much of the chart.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(max_share, gt = 0, le = 1)))]
pub struct BarLabelsAboveStyle {
    /// The largest share of the chart's width the category names may take beside the bars, as a fraction from above 0 up to 1. A single-series or stacked horizontal bar chart whose names would take more puts each name on one line above its bar instead, and a name too long for that line ends in an ellipsis.
    pub max_share: f64,
}

string_enum!(
    /// `none`: bars are never torn automatically.
    NoOutliers { None = "none" }
);
string_enum!(
    /// How a torn bar is drawn: past the top of the card, or cut with a floating cap.
    OutliersVariant { Torn = "torn", TornWithCap = "torn_with_cap" }
);
string_enum!(
    /// What hover redraws at true length: the hovered bar or every torn bar.
    OutliersReveal { Bar = "bar", Chart = "chart" }
);

/// Size of the floating cap that stands in for a torn bar's end.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(
    constraint(range(band, gt = 0, le = 1)),
    constraint(range(length, gt = 0))
)]
#[allow(clippy::duplicated_attributes)]
pub struct BarOutliersCapStyle {
    /// Cap band length above the tear, as a share of the plot.
    pub band: f64,
    /// Cap length, as a multiple of bar thickness.
    pub length: f64,
}

/// Tear bars far longer than the rest so they do not shrink the others.
///
/// A bar is torn when its length is at least `median_multiplier` times the
/// median bar length. An `axis_y` domain maximum below a bar tears it
/// whatever the multiplier says.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(median_multiplier, gt = 1)))]
pub struct BarOutliersStyle {
    /// Tear bars at least this many times the median bar; none turns it off.
    pub median_multiplier: Engine<f64, NoOutliers>,
    /// How a torn bar is drawn: past the top of the card, or cut with a floating cap.
    pub variant: OutliersVariant,
    /// What hover redraws at true length: the hovered bar or every torn bar.
    pub reveal: OutliersReveal,
    /// Cap size, read only by the torn_with_cap variant.
    pub cap: BarOutliersCapStyle,
}

/// A bar layer's own style: its color treatment and mark overrides.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarLayerStyle {
    /// Palette override for this layer's color series.
    pub color: crate::primitives::LayerColorStyle,
    /// Mark overrides for this bar layer.
    pub marks: BarChartMarksStyle,
}

/// Bar chart style: chart-level fields + marks sub-block.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarChartStyle {
    #[flatten]
    pub annotated: AnnotatedChartStyleMixin,
    #[flatten]
    pub quantitative: QuantitativeAxisChartStyleMixin,
    #[flatten]
    pub keyed: BarKeyedChartStyleBase,
    #[flatten]
    pub cartesian: CartesianChartStyle,
    /// Preferred bar orientation; unset behaves like 'auto', which picks horizontal for a categorical x and vertical for a continuous one (temporal, quantitative, or date-like). Never remaps x/y.
    #[model(absent = "behaves like 'auto'")]
    pub orientation: Option<Engine<Orientation, Auto>>,
    /// Default stack mode for bar charts; none renders side-by-side columns.
    pub stack: StackMode,
    /// Within-group spacing for grouped bars. Keywords: 'auto' (2 series where one is clearly the bigger → partial, the bigger series behind; otherwise none), 'none' (small gap), 'flush' (bars touch), 'partial' (25% overlap), 'full' (bars coincide; an error unless each category holds one color). Or a number as a fraction of bar width: >0 overlaps, 0 touches, <0 gaps; 1 or more is 'full'. Unset uses the renderer default ('auto'). Only applies to grouped bars; setting it together with an active stack mode is an error.
    #[model(absent = "the renderer default, 'auto'")]
    pub overlap: Option<Engine<f64, Overlap>>,
    /// Order of the series in a stack or group. Unset or 'value' puts the largest aggregate first: at the baseline when stacked, leftmost (topmost when horizontal) when grouped. 'data' orders series by first appearance: SQL row order for color:, the listed order for y: [a, b, ...] (a measure null in the first rows appears later). 'alphabetical' sorts by series name. Ignored when there is only one series.
    #[model(absent = "ranks by value")]
    pub series_order: Option<SeriesOrder>,
    /// Band-scale padding for grouped bars.
    pub grouped: BarGroupedStyle,
    /// Tear bars far longer than the rest.
    pub outliers: BarOutliersStyle,
    /// Thickest a category bar or column may be; unset leaves them uncapped.
    #[model(absent = "category bars are uncapped")]
    pub max_thickness: Option<BarMaxThicknessStyle>,
    /// Moves long horizontal bar names above their bars; unset keeps them beside the bars.
    #[model(absent = "category names stay beside horizontal bars")]
    pub labels_above: Option<BarLabelsAboveStyle>,
    /// How the `pattern:` channel paints fills.
    pub pattern: PatternStyle,
    /// Bar-family mark overrides.
    #[model(inherit_slot = "Style.charts.marks")]
    pub marks: BarChartMarksStyle,
    /// Rules that restyle a bar by its row's value, keyed by column name. Each rule is one condition (eq, ne, lt, lte, gt, gte, between, in, is_null, or default) plus the style it applies: marks.bar color, opacity and border, and marks.text font color and weight. Every matching rule applies; where two set the same key the later one wins, so list the more specific rule last. A `default: true` rule applies only when no other rule matched. Two columns cannot patch the same property. Rules style the base layer, not `layers:`.
    #[model(fill = fill_empty)]
    pub conditional: IndexMap<String, Vec<BarChartStyleConditional>>,
}

impl BarChartStyle {
    /// A `default: true` rule is allowed only last in a column's rule list: a positional rule
    /// over an element field, which no `constraint` kind tests.
    pub fn default_position(style: &Patch<BarChartStyle>) -> Vec<Diagnostic> {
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

/// One diagnostic per `default: true` rule (`is_default[i]`) that is not last in `column`'s list.
pub(crate) fn misplaced_defaults(column: &str, is_default: &[bool]) -> Vec<Diagnostic> {
    let len = is_default.len();
    is_default
        .iter()
        .enumerate()
        .filter(|&(i, &default)| default && i + 1 != len)
        .map(|(i, _)| {
            diag::err_validation_field(
                format!("conditional.{column}"),
                format!("Value error, A rule with default: true must be the last entry in a column's rules (found at position {i} of {len})"),
            )
        })
        .collect()
}
