//! A chart's `color:` gradient and magnitude-color verdicts (`_channels.py::_flag_quantitative_color`,
//! `_is_magnitude_colored`).

use crate::temporal::{infer_vega_type, VegaType};
use board_model::chart::{CartesianChartFields, Chart, ColorColumn, Columns};
use board_model::facet::Channel as ColumnName;
use board_model::primitives::ScaleTargetConfig;
use board_model::style::style::Style;
use model_core::Patch;
use column_types::Dataset;
use diagnostic::{diag, Diagnostic};

use crate::style::set;
use crate::wide::WIDE_LABEL_FIELD;

/// The gradient a chart's own `style.color` authors (`None`: it authors none). `own` is the
/// chart's `style:` alone as a board-style layer; the scale is the chart's total one, which
/// folds the authored gradient over the theme's. The theme's family-level gradient alone is not
/// the chart's: a heatmap that authors none binds its `color:` as a series, as Python does. A
/// geo family's gradient paints its `value:`, not a `color:` channel, and a family with no
/// `color:` channel has no color style.
pub fn style_gradient<'a>(chart: &'a Chart, own: &Patch<Style>) -> Option<&'a ScaleTargetConfig> {
    let charts = &own.charts;
    let (authored, total) = match chart {
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => (&charts.bar.cartesian.painted.color.base.gradient, &c.style.cartesian.painted.color.base.gradient),
        Chart::Line(c) => (&charts.line.cartesian.painted.color.base.gradient, &c.style.cartesian.painted.color.base.gradient),
        Chart::Area(c) => (&charts.area.cartesian.painted.color.base.gradient, &c.style.cartesian.painted.color.base.gradient),
        Chart::Scatter(c) => (&charts.scatter.cartesian.painted.color.base.gradient, &c.style.cartesian.painted.color.base.gradient),
        Chart::Heatmap(c) => (&charts.heatmap.cartesian.painted.color.base.gradient, &c.style.cartesian.painted.color.base.gradient),
        Chart::Pie(c) | Chart::Donut(c) => (&charts.pie.color.base.gradient, &c.style.color.base.gradient),
        Chart::Geoshape(_) | Chart::Map(_) | Chart::PointMap(_) | Chart::BubbleMap(_) | Chart::Kpi(_) | Chart::SparkBar(_) | Chart::Table(_) | Chart::Callout(_) | Chart::Custom(_) => return None,
    };
    set(authored).and(total.as_ref())
}

/// What a chart authors of its channels.
struct Authored<'a> {
    color: Option<&'a str>,
    /// A wide `y: [...]` on a family that folds it.
    wide_measures: Option<Vec<&'a str>>,
}

fn authored(chart: &Chart) -> Authored<'_> {
    fn cartesian(fields: &CartesianChartFields, folds: bool) -> Authored<'_> {
        Authored {
            color: fields.color.as_ref().map(ColorColumn::as_str),
            wide_measures: match &fields.y {
                Some(Columns::Many(measures)) if folds => {
                    Some(measures.iter().map(ColumnName::as_str).collect())
                }
                _ => None,
            },
        }
    }
    fn colored(color: &Option<ColorColumn>) -> Authored<'_> {
        Authored {
            color: color.as_ref().map(ColorColumn::as_str),
            wide_measures: None,
        }
    }
    match chart {
        Chart::Bar(c) | Chart::Funnel(c) => cartesian(&c.cartesian, true),
        Chart::Histogram(c) => cartesian(&c.cartesian, false),
        Chart::Line(c) => cartesian(&c.cartesian, true),
        Chart::Area(c) => cartesian(&c.cartesian, true),
        Chart::Scatter(c) => cartesian(&c.cartesian, true),
        Chart::Heatmap(c) => colored(&c.cartesian.color),
        Chart::Pie(c) | Chart::Donut(c) => colored(&c.radial.color),
        Chart::Geoshape(c) | Chart::Map(c) => colored(&c.geo.color),
        Chart::PointMap(c) | Chart::BubbleMap(c) => colored(&c.geo.color),
        Chart::Kpi(_)
        | Chart::SparkBar(_)
        | Chart::Table(_)
        | Chart::Callout(_)
        | Chart::Custom(_) => Authored {
            color: None,
            wide_measures: None,
        },
    }
}

/// What a chart binds its `color:` channel to, from the chart and its style alone (no rows): the field the series read
/// (a wide `y: [...]` folds into the label field), the scale a gradient authors, and a wide chart's measures.
pub fn color_facts(
    chart: &Chart,
    own: &Patch<Style>,
) -> (Option<(String, Option<ScaleTargetConfig>)>, Vec<String>) {
    let authored = authored(chart);
    let gradient = style_gradient(chart, own);
    let wide: Vec<String> = authored
        .wide_measures
        .iter()
        .flatten()
        .map(|measure| measure.to_string())
        .collect();
    let color = if !wide.is_empty() {
        Some((WIDE_LABEL_FIELD.to_string(), None))
    } else {
        authored
            .color
            .map(|field| (field.to_string(), gradient.cloned()))
    };
    (color, wide)
}

/// `_flag_quantitative_color`'s test (`core/utils.py::vega_infers_quantitative`): the verdict
/// `infer_vega_type_from_data` returns first, over the first rows' cells.
pub(crate) fn infers_quantitative(dataset: &Dataset, field: &str) -> Result<bool, Diagnostic> {
    let kind = infer_vega_type(&dataset.schema, &dataset.rows, field).map_err(Diagnostic::refused)?;
    Ok(kind == VegaType::Quantitative)
}

/// A heatmap or bar whose error production raises while it renders is still painted by a number or not: `ChartIdentity.from_resolved`
/// reads the resolved chart, which exists by then. A failure while production resolves the chart carries the normalized
/// identity, never marked, so the caller gates on [`crate::checks::raised_at_render`]. Only a heatmap and a bar are read here: a line card
/// raised at render differs from production in the same way. A dataset the render-time error left unread is a bug.
pub fn failed_magnitude_colored(chart: &Chart, own: &Patch<Style>, run: &crate::run::RunResult) -> Result<bool, Diagnostic> {
    let (cartesian, wide) = match chart {
        Chart::Heatmap(heat) => (&heat.cartesian, matches!(&heat.cartesian.y, Some(Columns::Many(_)))),
        Chart::Bar(bar) => (&bar.cartesian, matches!(&bar.cartesian.y, Some(Columns::Many(_)))),
        _ => return Ok(false),
    };
    let Some(query) = crate::query_id(chart)? else { return Ok(false) };
    let dataset = run.datasets.get(query).ok_or_else(|| diag::err_internal("a chart raised at render has its query's result"))?;
    magnitude_colored(chart, own, dataset, cartesian.color.as_ref().map(ColorColumn::as_str).filter(|_| !wide))
}


/// `_is_magnitude_colored`: the `color:` channel paints a quantitative value, by an authored gradient (`style_gradient`) or by
/// the first ten cells of the column (`infers_quantitative`). A chart with no `color:` paints none.
pub(crate) fn magnitude_colored(chart: &Chart, own: &Patch<Style>, dataset: &Dataset, color: Option<&str>) -> Result<bool, Diagnostic> {
    match color {
        Some(field) => Ok(style_gradient(chart, own).is_some() || (!field.is_empty() && infers_quantitative(dataset, field)?)),
        None => Ok(false),
    }
}
