//! Python's per-chart checks from `compile_authored_board`, read off the hoisted patch: a cropped
//! zero baseline and a partial channel set
//! (Python's `channel_error`, with no columns to bind). The values, link and label-anchor
//! checks live in their own modules and are sequenced here in Python's order.

use crate::compile::CompileError;
use crate::label_anchors::label_anchor_error;
use board_model::chart::support_table::SupportTableEntry;
use board_model::chart::{CartesianChartFields, ChartPatch};
use diagnostic::{diag, Diagnostic};
use model_core::Tri;

pub(crate) type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

/// What the checks found, each list in chart order.
#[derive(Debug, Default)]
pub struct ChartFindings {
    /// What Python's `compile` refuses: a cropped bar baseline.
    pub errors: Vec<Diagnostic>,
    /// What Python's `compile` warns of: a cropped area baseline.
    pub warnings: Vec<Diagnostic>,
    /// What only `dct validate` reports (`check_channel_sets`): compile accepts the board and
    /// leaves it to the render, where the one chart's tile errors and the rest draws.
    pub validate_only: Vec<Diagnostic>,
}

/// One family's row of Python's positional tables, over the chart's authored fields.
struct Row {
    kind: &'static str,
    required: &'static [&'static str],
    channels: Vec<(&'static str, bool)>,
    pinned: Vec<(&'static str, bool)>,
}

fn named<T>(slot: &Tri<T>, text: impl Fn(&T) -> &str) -> bool {
    matches!(slot, Tri::Value(v) if !text(v).is_empty())
}

fn listed<T>(slot: &Option<Vec<T>>) -> bool {
    slot.as_ref().is_some_and(|v| !v.is_empty())
}

fn row(chart: &ChartPatch) -> Option<Row> {
    use ChartPatch as C;
    let cartesian = |c: &board_model::chart::CartesianChartFieldsPatch| {
        vec![
            ("x", named(&c.x, |v| v.as_str())),
            ("y", matches!(&c.y, Tri::Value(y) if !y.is_blank())),
            ("color", named(&c.color, |v| v.as_str())),
        ]
    };
    let multiples = |c: &board_model::chart::CartesianChartFieldsPatch| {
        ("multiples", matches!(c.multiples, Tri::Value(_)))
    };
    let with = |mut v: Vec<(&'static str, bool)>, more: Vec<(&'static str, bool)>| {
        v.extend(more);
        v
    };
    let row = match chart {
        C::Bar(c) => Row {
            kind: "bar",
            required: &["x", "y"],
            channels: with(
                cartesian(&c.cartesian),
                vec![("pattern", named(&c.pattern.pattern, |v| v.as_str()))],
            ),
            pinned: vec![
                ("y_start", named(&c.y_start, |v| v.as_str())),
                ("group", named(&c.group, |v| v.as_str())),
                ("layers", listed(&c.layers)),
                multiples(&c.cartesian),
                ("tooltip", listed(&c.tooltip.tooltip)),
            ],
        },
        C::Histogram(c) => Row {
            kind: "histogram",
            required: &["x"],
            channels: vec![("x", named(&c.cartesian.x, |v| v.as_str()))],
            pinned: vec![],
        },
        C::Line(c) => Row {
            kind: "line",
            required: &["x", "y"],
            channels: cartesian(&c.cartesian),
            pinned: vec![
                ("connect", named(&c.connect, |v| v.as_str())),
                ("layers", listed(&c.layers)),
                multiples(&c.cartesian),
                ("tooltip", listed(&c.tooltip.tooltip)),
            ],
        },
        C::Area(c) => Row {
            kind: "area",
            required: &["x", "y"],
            channels: with(
                cartesian(&c.cartesian),
                vec![("pattern", named(&c.pattern.pattern, |v| v.as_str()))],
            ),
            pinned: vec![
                ("layers", listed(&c.layers)),
                multiples(&c.cartesian),
                ("tooltip", listed(&c.tooltip.tooltip)),
            ],
        },
        C::Scatter(c) => Row {
            kind: "scatter",
            required: &["x", "y"],
            channels: with(
                cartesian(&c.cartesian),
                vec![
                    ("size", named(&c.size, |v| v.as_str())),
                    ("shape", named(&c.shape, |v| v.as_str())),
                ],
            ),
            pinned: vec![
                ("layers", listed(&c.layers)),
                multiples(&c.cartesian),
                ("tooltip", listed(&c.tooltip.tooltip)),
            ],
        },
        C::Heatmap(c) => Row {
            kind: "heatmap",
            required: &["x", "y"],
            channels: with(
                cartesian(&c.cartesian),
                vec![("pattern", named(&c.pattern.pattern, |v| v.as_str()))],
            ),
            pinned: vec![multiples(&c.cartesian)],
        },
        C::Pie(c) | C::Donut(c) => Row {
            kind: if matches!(chart, C::Pie(_)) {
                "pie"
            } else {
                "donut"
            },
            required: &["theta"],
            channels: vec![
                ("theta", named(&c.radial.theta, |v| v.as_str())),
                ("color", named(&c.radial.color, |v| v.as_str())),
                ("pattern", named(&c.pattern.pattern, |v| v.as_str())),
            ],
            pinned: vec![("tooltip", listed(&c.tooltip.tooltip))],
        },
        C::Kpi(c) => Row {
            kind: "kpi",
            required: &["value"],
            channels: vec![("value", named(&c.value, |v| v.as_str()))],
            pinned: vec![],
        },
        _ => return None,
    };
    Some(row)
}

/// `channel_error(chart, ())`: why the chart's named channels cannot bind, whatever its query
/// returns. An unnamed chart with a query binds by position, which needs the columns.
fn channel_error(id: &str, chart: &ChartPatch) -> Option<Diagnostic> {
    let row = row(chart)?;
    let present = |fields: &[(&'static str, bool)]| fields.iter().filter(|c| c.1).map(|c| c.0).collect::<Vec<_>>();
    let (named, pinned) = (present(&row.channels), present(&row.pinned));
    if !named.is_empty() || !pinned.is_empty() {
        return diagnostic::channels::incomplete(id, row.kind, &named, &pinned, row.required);
    }
    let has_query = chart
        .base()
        .is_some_and(|b| matches!(b.query, Tri::Value(_)));
    (!has_query).then(|| diag::err_chart_channels_no_query(id, row.kind, diagnostic::channels::names(row.required, "and")))
}

/// The path `axis_y.scale.continuous.zero` names, `false` when the chart's own style authors it so.
macro_rules! zero_false {
    ($axis_y:expr) => {
        matches!(
            $axis_y,
            Tri::Value(a) if matches!(&a.scale, Tri::Value(s) if matches!(&s.base.continuous, Tri::Value(c) if matches!(&c.zero, Tri::Value(model_core::Engine::Value(false)))))
        )
    };
}

/// `validate_board_zero_baselines`: `axis_y.scale.continuous.zero: false` on a bar (refused, unless
/// it floats from a `y_start`) or an area (a warning), read from the chart's own `style:`.
fn zero_baseline(id: &str, chart: &ChartPatch) -> Option<Diagnostic> {
    let text = format!("charts.{id}.style.axis_y.scale.continuous.zero");
    let at = || {
        crate::board_warnings::path(&[
            "charts",
            id,
            "style",
            "axis_y",
            "scale",
            "continuous",
            "zero",
        ])
    };
    match chart {
        ChartPatch::Area(c) if zero_false!(&c.style.cartesian.axis_y) => {
            Some(diag::warn_area_zero_baseline_cropped(id).at_path(at()))
        }
        ChartPatch::Bar(c) | ChartPatch::Histogram(c) | ChartPatch::Funnel(c)
            if zero_false!(&c.style.cartesian.axis_y) && !matches!(c.y_start, Tri::Value(_)) =>
        {
            Some(diag::err_bar_zero_baseline_cropped(id, text).at_path(at()))
        }
        _ => None,
    }
}

/// A `percent:` or `change_of_previous:` support-table entry reads a funnel's stages, so it belongs to a funnel.
/// Normalize raises at the first chart that has one, before any board-level check runs.
fn percent_entry_error(id: &str, chart: &ChartPatch) -> Option<Diagnostic> {
    let table = match chart {
        ChartPatch::Bar(c) => &c.cartesian.support_table,
        ChartPatch::Line(c) => &c.cartesian.support_table,
        ChartPatch::Area(c) => &c.cartesian.support_table,
        _ => return None,
    };
    let Tri::Value(table) = table else { return None };
    table.entries().iter().find_map(|entry| match entry {
        SupportTableEntry::Percent(entry) => entry.percent.clone().map(|column| diag::err_percent_entry_not_funnel(id, "percent", column)),
        SupportTableEntry::ChangeOfPrevious(entry) => entry.change_of_previous.clone().map(|column| diag::err_percent_entry_not_funnel(id, "change_of_previous", column)),
        _ => None,
    })
}

/// `support_table_rules` over the chart's authored `y:` and `color:`, named at the chart's own path.
fn support_table_errors(id: &str, chart: &ChartPatch) -> Vec<Diagnostic> {
    let cartesian = match chart {
        ChartPatch::Bar(c) | ChartPatch::Funnel(c) => &c.cartesian,
        ChartPatch::Line(c) => &c.cartesian,
        ChartPatch::Area(c) => &c.cartesian,
        _ => return Vec::new(),
    };
    let Tri::Value(table) = &cartesian.support_table else { return Vec::new() };
    fn value<T>(slot: &Tri<T>) -> Option<&T> {
        match slot {
            Tri::Value(v) => Some(v),
            _ => None,
        }
    }
    CartesianChartFields::support_table_rules(
        &format!("charts.{id}.support_table"),
        table,
        value(&cartesian.y),
        value(&cartesian.color),
    )
}

/// `normalize_chart_channels`: a chart's own `style.color.gradient` ramps its `color:` channel, so it needs one.
/// The chart fails at its render, where the rest of the board draws.
pub fn gradient_needs_color(id: &str, chart: &ChartPatch) -> Option<Diagnostic> {
    use ChartPatch as C;
    let (gradient, color) = match chart {
        C::Bar(c) | C::Histogram(c) | C::Funnel(c) => (&c.style.cartesian.painted.color.base.gradient, &c.cartesian.color),
        C::Line(c) => (&c.style.cartesian.painted.color.base.gradient, &c.cartesian.color),
        C::Area(c) => (&c.style.cartesian.painted.color.base.gradient, &c.cartesian.color),
        C::Scatter(c) => (&c.style.cartesian.painted.color.base.gradient, &c.cartesian.color),
        C::Heatmap(c) => (&c.style.cartesian.painted.color.base.gradient, &c.cartesian.color),
        C::Pie(c) | C::Donut(c) => (&c.style.color.base.gradient, &c.radial.color),
        _ => return None,
    };
    (matches!(gradient, Tri::Value(_)) && !named(color, |v| v.as_str())).then(|| {
        diag::err_validation_field(
            format!("charts.{id}.style.color.gradient"),
            "Value error, style.color: {gradient: ...} requires chart.color to name a data field.\nAdd a data column binding, e.g.:\n  color: revenue\n  style:\n    color:\n      gradient:\n        palette: ['#fff', '#00f']",
        )
    })
}

/// A funnel draws one measure, and a funnel with no `color:` places its labels on their marks:
/// its own authored label position must be `middle`.
fn funnel_error(id: &str, chart: &ChartPatch) -> Option<Diagnostic> {
    let ChartPatch::Funnel(c) = chart else { return None };
    if matches!(c.cartesian.y, Tri::Value(board_model::chart::columns::Columns::Many(_))) {
        return Some(diag::err_funnel_multiple_measures(id));
    }
    match (&c.cartesian.color, &c.style.marks.bar.labels.position) {
        (Tri::Unset | Tri::Null, Some(position)) if position.as_str() != "middle" => Some(diag::err_funnel_label_position(id, position.as_str())),
        _ => None,
    }
}

/// Every finding, each list in Python's order. `public` names a chart as users see it.
pub fn chart_checks(
    patch: &Patch,
    public: &dyn Fn(&str) -> Result<String, CompileError>,
) -> Result<ChartFindings, CompileError> {
    let mut out = ChartFindings::default();
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        let id = public(key)?;
        if let Some(error) = funnel_error(&id, chart).or_else(|| percent_entry_error(&id, chart)) {
            out.errors.push(error);
            return Ok(out);
        }
        let rules = support_table_errors(&id, chart);
        if !rules.is_empty() {
            out.errors = rules;
            return Ok(out);
        }
    }
    // Python checks the inline literals, then links, and raises at the first bad one.
    out.errors
        .extend(crate::values_kinds::values_kind_error(patch));
    if out.errors.is_empty() {
        out.errors.extend(crate::links::link_error(patch, public)?);
    }
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        out.validate_only
            .extend(channel_error(&public(key)?, chart));
    }
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        let id = public(key)?;
        match (zero_baseline(&id, chart), chart) {
            (Some(d), ChartPatch::Area(_)) => out.warnings.push(d),
            // Python raises at the first cropped bar.
            (Some(d), _) if out.errors.is_empty() => out.errors.push(d),
            (Some(_), _) => {}
            (None, _) => {}
        }
    }
    if out.errors.is_empty() {
        for (key, chart) in &patch.body.charts {
            let Some(chart) = chart else { continue };
            if let Some(d) = crate::layer_axes::layer_axis_error(&public(key)?, chart) {
                out.errors.push(d);
                break;
            }
        }
    }
    // Python raises at the first anchored label, after the baselines.
    if out.errors.is_empty() {
        for (key, chart) in &patch.body.charts {
            let Some(chart) = chart else { continue };
            if let Some(d) = label_anchor_error(&public(key)?, chart) {
                out.errors.push(d);
                break;
            }
        }
    }
    if out.errors.is_empty() {
        for (key, chart) in &patch.body.charts {
            let Some(chart) = chart else { continue };
            if let Some(d) = crate::table_glyphs::row_rule_glyph_error(&public(key)?, chart) {
                out.errors.push(d);
                break;
            }
        }
    }
    Ok(out)
}
