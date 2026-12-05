//! The point map chart family.

use crate::chart::conditional_formatting::Predicate;
use crate::primitives::PatternStyle;
use crate::primitives::SizeScaleStyle;
use crate::string_enum;
use crate::style::bar::misplaced_defaults;
use crate::style::chart_base::GeoChartStyle;
use crate::style::marks::{BasemapStyle, RingedPointMarkStyle, RingedPointMarkStyleConditional};
use diagnostic::Diagnostic;
use indexmap::IndexMap;
use model_core::{Authored, Tri};
use model_derive::Model;

string_enum!(
    /// How a point map draws its size key.
    SizeKey { Baseline = "baseline" }
);

/// Point map-family mark overrides.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct PointMapChartMarksStyle {
    /// Point mark overrides; inherits from global.
    pub point: RingedPointMarkStyle,
}

/// The part of [`PointMapChartMarksStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct PointMapChartMarksStyleConditional {
    /// Point mark overrides; inherits from global.
    #[model(absent = "the point mark's own style")]
    pub point: Option<RingedPointMarkStyleConditional>,
}

/// The part of [`PointMapChartStyle`] a conditional rule may set: one predicate plus the mark style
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
    ))
)]
pub struct PointMapChartStyleConditional {
    #[flatten]
    pub predicate: Predicate,
    /// PointMap-family mark overrides; a rule that restyles nothing is a mistake, so they are required.
    pub marks: PointMapChartMarksStyleConditional,
}

/// Point map chart style.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(named, ge = 1)))]
pub struct PointMapChartStyle {
    #[flatten]
    pub geo: GeoChartStyle,
    /// Point map-family mark overrides.
    #[model(inherit_slot = "Style.charts.marks")]
    pub marks: PointMapChartMarksStyle,
    /// Area range and scale type of the `size:` channel.
    pub size: SizeScaleStyle,
    /// Colors of the regions drawn behind the points when the chart sets `geo_source`.
    pub basemap: BasemapStyle,
    /// Draw in flat tints of one ink: each step of this sequential pattern ramp is one tint. The basemap takes the lightest step; needs a `size:` field, whose values the ramp spans.
    #[model(absent = "the color scale's own fills")]
    pub tints: Option<PatternStyle>,
    /// Name the largest points by `size:`, this many, beside their dots.
    #[model(absent = "no point named")]
    pub named: Option<u32>,
    /// `baseline` draws the size key as three open circles standing on one baseline: the size scale's smallest, middle and largest rungs, each named beside it.
    #[model(absent = "the size legend")]
    pub size_key: Option<SizeKey>,
    /// Rules that restyle a point by its row's value, keyed by column name. Each rule is one condition (eq, ne, lt, lte, gt, gte, between, in, is_null, or default) plus the style it applies: marks.point color, fill, filled, size, shape, opacity and stroke_width. A rule size overrides a `size:` channel for the points it matches; the legend is unchanged. Every matching rule applies; where two set the same key the later one wins, so list the more specific rule last. A `default: true` rule applies only when no other rule matched. Two columns cannot patch the same property. Not available with `collapse`.
    #[model(fill = fill_empty)]
    pub conditional: IndexMap<String, Vec<PointMapChartStyleConditional>>,
}

impl PointMapChartStyle {
    /// A `default: true` rule is allowed only last in a column's rule list.
    pub fn default_position(style: &Authored<PointMapChartStyle>) -> Vec<Diagnostic> {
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
