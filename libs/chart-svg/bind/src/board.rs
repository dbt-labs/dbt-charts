//! The bind entry over board-model (spec § 5.1): the drawn set, then each drawn chart.
//!
//! `bind(&Board, &ChartStyles, &RunResult)` is the spine entry. `bind_chart` binds one chart
//! at one placement: its error card, else its family's bind under `families/`, in the total
//! style of the body that places it. `placement` builds the `Placed` the family's `bind`
//! derives from, after its own refusals. `placed_as` finds one chart's placement by the key a
//! host's layout walk gives it, reading only the items that place a chart bearing that public id.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use board_model::board::{
    items, Board, BoardBody, Layout, LayoutItem, NestedBoard, SingleRowBoolProbe, Visible,
};
use board_model::chart::{
    AreaChart, BarChart, Chart, Columns, HeatmapChart, LineChart, ScatterChart,
};
use board_model::ids::{BoardId, ChartId, ItemId, QueryId};
use board_model::query::Query;
use board_model::variable_value::{Atom, VariableValue};
use board_model::style::style::Style;
use diagnostic::{codes, diag, Diagnostic};
use indexmap::IndexMap;
use model_core::{Engine, Resolved};

use crate::callout::bind_callout;
use crate::category_colors::CategoryColorScale;
use crate::derived::{Placed, StylePatch};
use crate::families;
use crate::kpi::bind_kpi;
use crate::geoshape::bind_geoshape;
use crate::pie::bind_pie;
use crate::table::bind_table_chart;
use crate::bound::{self, DrawnSet, Failure, Family};
use crate::context::Context;
use crate::run::RunResult;
use crate::value_labels::{LabelMarks, MarkLabels};

/// The styles normalize resolved for each placement of a chart, keyed by position as
/// [`bound::Board::charts`] and the engine's slots are.
///
/// `placed` is a placement's chart style folded over the scope it sits in (`CompiledBoard.placed`):
/// a total, so a consumer that wants the chart's whole family style reads it (a KPI's faces, a
/// callout's style). It is not a specificity tier: a family's `axis_quantitative.X` is folded in
/// at the chart's family slot, so a walk that read it as a tier would rank it above the chart's
/// own `axis.X`, which the engine ranks above it. A cartesian walk reads the placing scope's
/// style per tier; the chart's own tier alone is `own`.
#[derive(Debug, Default, Clone)]
pub struct ChartStyles {
    /// The board's time zone, locales and week start (`regional:`), which every number and date it prints reads.
    pub context: crate::context::Context,
    /// The effective theme's own background, the bottom of every canvas (`base_background` of the
    /// root board). Empty only for styles a test builds by hand, which then have no layer under the root's.
    pub theme_background: String,
    pub placed: BTreeMap<ItemId, Style>,
    /// The scope a placement sits in, as normalize resolved it: the root's style, or the innermost
    /// nested board's or tab's that holds the position. A walk applies tier overlays over it.
    pub scope: BTreeMap<ItemId, Arc<Resolved<Style>>>,
    /// The hex `style.roles.ink` of each board (the root's and each nested board's) whose own leaves outside `charts`
    /// draw in it (`ResolvedStyle.draws_in_ink`): the boards whose ink is checked against their canvas.
    pub board_inks: BTreeMap<ItemId, String>,
    /// The board ink of each chart placement whose scope's `charts` draw in it, a chart title aside
    /// (`ResolvedStyle.charts_draw_in_ink`): the cards whose ink is checked against their canvas.
    pub chart_inks: BTreeMap<ItemId, String>,
    /// Each chart's `Chart.id` (`Structure.index.public_ids`): the name the engine writes in its
    /// errors, which for an inline chart is not its position.
    pub public_ids: BTreeMap<ChartId, String>,
    /// The nested board that declares each chart declared below the root (`Structure.index.chart_boards`
    /// of `declared_below`): the board a chart's authored path starts from. A chart of the root, or one
    /// only placed in a nested board, has no entry.
    pub chart_boards: BTreeMap<ChartId, ItemId>,
    /// The variables each chart reads (`Structure.deps.charts`): the wrapper of a chart stamps
    /// `data-var-<name>` for each so the page can re-render it when one changes.
    pub chart_variables: BTreeMap<ChartId, BTreeSet<String>>,
    /// The queries whose SQL reads a board variable (`Query.variable_dependencies`), so a filter can
    /// change what they return.
    pub variable_queries: BTreeSet<QueryId>,
    /// Each single-ink placement's place in the rhythm of the single-series palette
    /// (`LayoutFacts.chart_facts[..].rhythm_slot`); a placement that paints no one ink has none.
    pub rhythm: BTreeMap<ItemId, u32>,
    /// Each placement's own tier alone (`CompiledBoard.placed_own`): the chart's own `style:` with
    /// its tokens resolved, empty for a chart that authored none. The engine reads a chart's fill
    /// from it alone, never from the family or board tier that `placed` folds in.
    pub own: BTreeMap<ItemId, StylePatch>,
    /// The placements whose value labels an author asked for (`value_labels::asks`) in the chart's own `style:` or the root's
    /// or a nested board's above it. A theme's default labels ask nothing.
    pub asks_labels: BTreeSet<ItemId>,
    /// The placements whose stack totals an author asked for (`value_labels::asks_totals`), in the same tiers as `asks_labels`.
    pub asks_totals: BTreeSet<ItemId>,
    /// The placements whose line or area value labels an author inked (`value_labels::inks`), in the same tiers as `asks_labels`.
    pub inks_labels: BTreeSet<ItemId>,
    /// The theme looks each placement's author set (`derived::authored_looks`) in the chart's own `style:` or a board's above it.
    pub authored_looks: BTreeMap<ItemId, Vec<&'static str>>,
    /// The family label `visible`s the root's or a nested board's `style:` above each placement sets (`value_labels::board_layer_labels`),
    /// which reach the chart's layers.
    pub board_layer_labels: BTreeMap<ItemId, Vec<&'static str>>,
    /// The `color.categorical.palette` each placement's chart authors before the cascade bakes it to stops: `Some(name)` for a
    /// palette name, `None` for a color list. A placement that authors none has no entry. The cascade drops a name, and
    /// `WARN-PALETTE-UNSUPPORTED` reads it.
    pub own_palette_names: BTreeMap<ItemId, Option<String>>,
    /// The colors each placement's chart types in its own `style:`, read before the cascade resolves tokens: a typed hex is
    /// told from the theme's by this alone.
    pub own_typed: BTreeMap<ItemId, crate::visibility::Typed>,
    /// The funnels whose own `style:` authors a `preferred_width`: a funnel's own tier in `own` holds its whole recipe, so the
    /// authored pin is read here, before the recipe is folded under it.
    pub own_width_pinned: std::collections::BTreeSet<ItemId>,
    /// What each nested board's own `style:` authors, by its position (`CompiledBoard.authored`): the
    /// patch alone, so `IsAuthored` tells a leaf the board set from one it inherits.
    pub authored: BTreeMap<String, StylePatch>,
    /// Each tabs layout, by the position of the board that owns it (`LayoutFacts.tabs`).
    pub tabs: BTreeMap<ItemId, TabsFacts>,
    /// Each details board, by its position (`LayoutFacts.details`).
    pub details: BTreeMap<ItemId, DetailsFacts>,
    /// Each query of the root board's map (`Structure.policies`), by the name a board's text reads it
    /// under, with the id its result is keyed by in the run.
    pub root_queries: BTreeMap<String, QueryId>,
    /// The variables whose `input` was left to detection and detected as a select
    /// (`Structure.index.input_auto_detected`): each draws as the control its option values
    /// call for (`refine_options`).
    pub input_auto_detected: BTreeSet<String>,
    /// The boards placed from another file (`LayoutFacts.imported_boards`): nothing at or below one
    /// has an authored path in this file.
    pub imported_boards: BTreeSet<ItemId>,
    /// The charts a `charts:` ref brought in from another file, by their name in the importing board
    /// (`Structure.imported_charts`): a drawn one stamps no authored path.
    pub imported_charts: BTreeSet<String>,
    /// The variables a `variables:` ref brought in from another file (`Structure.imported_variables`):
    /// their controls stamp no authored path.
    pub imported_variables: BTreeSet<String>,
    /// The query each `queries.<name>` an imported chart's display text reads stands for, by the
    /// chart (`Structure.index.text_queries`): its own file declares it.
    pub text_queries: BTreeMap<ChartId, BTreeMap<String, QueryId>>,
    /// Each custom chart's template, with its channels and options checked against its header
    /// (`Structure.templates`).
    pub templates: BTreeMap<ChartId, board_model::chart::custom_template::CustomTemplate>,
    /// On a board focused on one chart, the other charts its layout placed before it narrowed (`Structure.focused_from`): the
    /// category color plan ranks those reading the focused chart's queries ([`crate::plan_colors_ranked`]). Empty otherwise.
    pub focus_siblings: Vec<ChartId>,
    /// On a board focused on a chart a nested board declares, the authored path of that board (`rows.1`): the narrowed
    /// layout no longer holds it, so its path is read from the layout as written (`Structure.focused_from`).
    pub focused_board_path: Option<String>,
}

/// A tabs layout: the variable that selects a tab, and each tab's slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabsFacts {
    pub variable: String,
    pub slugs: Vec<String>,
}

/// A collapsible board: the variable that holds its state and whether it starts open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailsFacts {
    pub variable: String,
    pub expanded: bool,
}

impl ChartStyles {
    /// Whether the item at `at` is an imported board or sits below one: it has no authored path.
    pub fn pathless(&self, at: &ItemId) -> bool {
        let at = at.as_str();
        self.imported_boards.iter().any(|board| at.strip_prefix(board.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')))
    }

    pub fn at(&self, at: &ItemId) -> Result<&Style, Diagnostic> {
        self.placed.get(at).ok_or_else(|| diag::err_internal(format!("no resolved chart style for the placement {at}")))
    }

    pub fn scope_at(&self, at: &ItemId) -> Result<&Resolved<Style>, Diagnostic> {
        self.scope.get(at).map(|scope| &**scope).ok_or_else(|| diag::err_internal(format!("no resolved scope for the placement {at}")))
    }

    pub fn own_at(&self, at: &ItemId) -> Result<&StylePatch, Diagnostic> {
        self.own.get(at).ok_or_else(|| diag::err_internal(format!("no own chart style for the placement {at}")))
    }

    /// The id the engine names the chart `id` by (`Chart.id`); an inline chart's is not its position.
    pub fn public_id(&self, id: &ChartId) -> Result<&str, Diagnostic> {
        self.public_ids.get(id).map(String::as_str).ok_or_else(|| diag::err_internal(format!("no public id for the chart {id}")))
    }
}

/// What `run` draws of `board`: its hidden items, each tabs layout's open pane and each details
/// section's state, decided once for every stage that reads them.
pub fn drawn_set(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<DrawnSet, Diagnostic> {
    decided(board, styles, run).map(|(drawn, _)| drawn)
}

fn decided(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<(DrawnSet, BTreeMap<ItemId, Vec<usize>>), Diagnostic> {
    let mut state = State::default();
    hide(&board.body, &ItemId::root(), false, board.width.is_none(), styles, run, &mut state)?;
    Ok((DrawnSet::new(state.hidden, state.active_tab, state.details_open), state.conditions))
}

/// What the engine's cascade decides about one chart, with no data: the one record the host reads per chart
/// (`ChartFacts` on the Python side). A fact a lane needs is a field here, filled in [`facts_in`] through [`ChartFacts::field`]:
/// a field that cannot be derived stays at its default and is named in `unavailable` with the reason, so one refused field
/// never drops the record and a reader never takes a default for a fact.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChartFacts {
    /// The palette the chart's `color:` series paint from (the chart's own
    /// `color.categorical.palette`, else its scope's); empty for a family that takes no category colors.
    pub palette: Vec<String>,
    /// How each encoded channel binds (today `color` only): `mode` is `series` or `gradient`, `data_field` the column the
    /// series read (a wide chart's folded label field), and a gradient's authored scale as its spelled style.
    pub resolved_channels: IndexMap<String, ChannelFacts>,
    /// The measures of a wide `y: [a, b]` on a family that folds it.
    pub wide_measures: Vec<String>,
    /// The x axis's authored `time_unit`, `type`, `scale.continuous.type` and tick visibility as the cascade walks them (a
    /// cartesian family with an x axis); `ticks_visible` is none where the ticks are `auto`.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_axis_x"))]
    pub axis_x: Option<AxisXFacts>,
    /// The bar orientation the chart's style and layers decide (`vertical`, `horizontal`); none where it reads the rows.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_string"))]
    pub orientation: Option<&'static str>,
    /// Whether the chart's key is visible, and the entries its author listed in `key.legend.values`; none for a
    /// family with no cartesian legend.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_bool"))]
    pub legend_visible: Option<bool>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_strings"))]
    pub legend_values: Option<Vec<String>>,
    /// The stack mode the chart's style bakes (`none`, `zero`, `normalize`, `center`); `None` for a family with no stack.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_string"))]
    pub stack: Option<&'static str>,
    /// The side (`left`, `right`) each of the chart's `layers:` authors for its `axis_y.position`, in order; none for a layer
    /// that authors none. Empty for a chart without layers.
    pub layer_axis_positions: Vec<Option<&'static str>>,
    /// The family the chart resolves to (`resolved_family` of its authored `type`).
    pub chart_type: &'static str,
    /// Whether the chart authors a `multiples:` partition by rows or columns.
    pub multiples: bool,
    /// Whether a bar chart authors `y_start:`, so its bars start at each row's own value instead of zero.
    pub y_start: bool,
    /// The hole of a pie or donut as its style bakes it (0 is a solid pie); none for any other family.
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_number"))]
    pub inner_radius: Option<f64>,
    /// Each field above that could not be derived, by name, with why. Such a field holds its default.
    pub unavailable: IndexMap<String, String>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AxisXFacts {
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_string"))]
    pub time_unit: Option<&'static str>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_string"))]
    pub r#type: Option<&'static str>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_string"))]
    pub continuous_scale: Option<&'static str>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "nullable_bool"))]
    pub ticks_visible: Option<bool>,
}

impl ChartFacts {
    /// Sets one field from its derivation; a derivation that fails leaves the field's default and names it unavailable.
    fn field<T>(
        &mut self,
        name: &str,
        value: Result<T, Diagnostic>,
        set: impl FnOnce(&mut Self, T),
    ) {
        match value {
            Ok(value) => set(self, value),
            Err(reason) => {
                self.unavailable
                    .insert(name.to_string(), reason.to_string());
            }
        }
    }
}

/// Every chart's facts by public chart id, and the charts that have none because they draw their error card (their own
/// style fails to lay over its scope), each with the reason: a detector reads a chart in `charts`, never a missing one.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FactsReport {
    pub charts: IndexMap<String, ChartFacts>,
    pub failed: IndexMap<String, String>,
}

/// A scale bound to a data field (`ScaleBindingFacts` on the Python side): where it is authored (none for a channel),
/// the column it colors and the d3 spec that column prints with.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScaleBinding {
    pub path: Option<String>,
    pub field: String,
    pub scale: GradientScale,
    pub format: Option<String>,
}

/// A field always on the wire, null when absent: `required` alone would drop the `null` from its schema.
#[cfg(feature = "schema")]
fn nullable_string(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["string", "null"]})
}

#[cfg(feature = "schema")]
fn nullable_bool(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["boolean", "null"]})
}

#[cfg(feature = "schema")]
fn nullable_number(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["number", "null"]})
}

#[cfg(feature = "schema")]
fn nullable_strings(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["array", "null"], "items": {"type": "string"}})
}

#[cfg(feature = "schema")]
fn nullable_axis_x(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"anyOf": [generator.subschema_for::<AxisXFacts>(), {"type": "null"}]})
}

/// One bound channel, with no rows: what `resolved_channels[channel]` holds on the Python side.
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelFacts {
    pub mode: &'static str,
    pub data_field: String,
}

/// A gradient channel's authored scale, as `color_scale::ScaleTarget` reads it: the palette (a scheme name, colors or stops),
/// the bounds, the diverging pivot (a number or `"auto"`) and arm mode.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GradientScale {
    pub palette: serde_json::Value,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub nice: Option<bool>,
    pub hinge: Option<serde_json::Value>,
    pub arm_mode: String,
}

impl GradientScale {
    fn of(config: &board_model::primitives::ScaleTargetConfig) -> Self {
        Self::from_target(crate::color_scale::ScaleTarget::of(config))
    }

    fn from_target(target: crate::color_scale::ScaleTarget) -> Self {
        use board_model::primitives::ScalePalette;
        let palette = match &target.palette {
            ScalePalette::Name(name) => serde_json::json!(name.as_str()),
            ScalePalette::Colors(colors) => {
                serde_json::json!(colors.iter().map(|c| c.as_str()).collect::<Vec<_>>())
            }
            ScalePalette::Stops(stops) => serde_json::json!(stops),
        };
        GradientScale {
            palette,
            min: target.min,
            max: target.max,
            nice: target.nice,
            hinge: target.hinge,
            arm_mode: target.arm_mode,
        }
    }
}

/// The facts of every chart by public chart id, each read off the chart's first placement, which is how a
/// Python board keys a chart.
pub fn chart_facts(board: &Board, styles: &ChartStyles) -> Result<FactsReport, Diagnostic> {
    let mut report = FactsReport::default();
    facts_in(board, styles, &board.body, &ItemId::root(), &mut report)?;
    Ok(report)
}

fn facts_in(
    board: &Board,
    styles: &ChartStyles,
    body: &BoardBody,
    at: &ItemId,
    report: &mut FactsReport,
) -> Result<(), Diagnostic> {
    for placement in items(body, at) {
        match placement.item {
            LayoutItem::Chart { id, .. } => {
                let public = styles.public_id(id)?;
                if report.charts.contains_key(public) || report.failed.contains_key(public) {
                    continue;
                }
                let chart = chart_named(board, id)?;
                // A chart whose own style fails to lay over its scope draws its error card: it has no facts, and says why.
                let placed = match self::placement(board, styles, &placement.id, chart) {
                    Ok(placed) => placed,
                    Err(reason) => {
                        report.failed.insert(public.to_string(), reason.to_string());
                        continue;
                    }
                };
                let mut facts = ChartFacts::default();
                facts.field("palette", family_palette(&placed), |f, palette| {
                    f.palette = palette.unwrap_or_default()
                });
                let (color, wide_measures) = crate::channels::color_facts(chart, placed.own);
                facts.wide_measures = wide_measures;
                facts.resolved_channels = color
                    .map(|(data_field, scale)| {
                        (
                            "color".to_string(),
                            ChannelFacts {
                                mode: if scale.is_some() {
                                    "gradient"
                                } else {
                                    "series"
                                },
                                data_field,
                            },
                        )
                    })
                    .into_iter()
                    .collect();
                let stack = match chart {
                    Chart::Bar(_) | Chart::Histogram(_) | Chart::Funnel(_) => {
                        Ok(Some(placed.style.charts.bar.stack.as_str()))
                    }
                    Chart::Area(_) => Ok(Some(placed.style.charts.area.stack.as_str())),
                    _ => Ok(None),
                };
                facts.field("stack", stack, |f, stack| f.stack = stack);
                facts.layer_axis_positions = layer_axis_positions(chart);
                facts.chart_type = resolved_family(family(chart));
                facts.multiples = crate::checks::cartesian(chart)
                    .is_some_and(|fields| fields.multiples.is_some());
                facts.y_start = matches!(chart, Chart::Bar(bar) if bar.y_start.is_some());
                facts.inner_radius = match chart {
                    Chart::Pie(_) | Chart::Donut(_) => Some(placed.style.charts.pie.inner_radius.get()),
                    _ => None,
                };
                facts.field("axis_x", axis_x_facts(&placed, chart), |f, axis| {
                    f.axis_x = axis
                });
                facts.field("orientation", orientation_facts(&placed, chart), |f, o| {
                    f.orientation = o
                });
                let legend = match chart {
                    Chart::Bar(_)
                    | Chart::Funnel(_)
                    | Chart::Line(_)
                    | Chart::Area(_)
                    | Chart::Scatter(_)
                    | Chart::Heatmap(_) => placed
                        .derive()
                        .map(|derived| Some((derived.key_visible, derived.legend.base.values))),
                    Chart::Geoshape(_) => placed
                        .key_visible()
                        .and_then(|visible| Ok(Some((visible, placed.legend()?.base.values)))),
                    _ => Ok(None),
                };
                facts.field("legend", legend, |f, legend| {
                    (f.legend_visible, f.legend_values) = match legend {
                        Some((visible, values)) => (Some(visible), values),
                        None => (None, None),
                    };
                });
                report.charts.insert(public.to_string(), facts);
            }
            LayoutItem::Board(nested) => {
                facts_in(board, styles, &nested.body, &placement.id, report)?
            }
        }
    }
    Ok(())
}

/// The side each of a chart's `layers:` authors for its `axis_y.position`.
fn layer_axis_positions(chart: &Chart) -> Vec<Option<&'static str>> {
    use board_model::style::axis::YAxisPosition;
    let layers = match chart {
        Chart::Bar(bar) | Chart::Histogram(bar) | Chart::Funnel(bar) => &bar.layers,
        Chart::Line(line) => &line.layers,
        Chart::Area(area) => &area.layers,
        Chart::Scatter(scatter) => &scatter.layers,
        _ => return Vec::new(),
    };
    crate::layers::drawn_layers(layers)
        .into_iter()
        .map(|layer| {
            layer.base().axis_y.as_ref().and_then(|axis| axis.position).map(|side| {
                if side == YAxisPosition::Left {
                    "left"
                } else {
                    "right"
                }
            })
        })
        .collect()
}

/// `too_many_color_categories` and `series_labels_repeat_word` for a chart the engine refuses to draw, whose bind therefore decided
/// no palette: the chart's own palette as `effective_palette` reads it, over the series its fields name.
fn refused_color_categories(
    placed: &Placed<'_>,
    chart: &Chart,
    dataset: &column_types::Dataset,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    use crate::checks::{too_many_color_categories, Series};
    let (Some(palette), Some(fields)) = (family_palette(placed)?, crate::checks::cartesian(chart))
    else {
        return Ok(Vec::new());
    };
    let color = fields
        .color
        .as_ref()
        .map(board_model::chart::ColorColumn::as_str);
    let measures: Option<Vec<String>> = match &fields.y {
        Some(Columns::Many(ys)) => Some(ys.iter().map(|y| y.as_str().to_string()).collect()),
        _ => None,
    };
    let series = match &measures {
        Some(measures) => Some(Series::Wide {
            measures,
            dimension: color,
        }),
        None => color.map(Series::Field),
    };
    Ok(too_many_color_categories(
        placed.public_id,
        series,
        dataset,
        palette.len(),
    )
    .into_iter()
    .chain(crate::checks::series_labels_repeat_word(placed.public_id, fields, series, dataset))
    .collect())
}

/// `legend_values_unresolved` for a chart the engine refuses to draw, whose bind therefore built no legend: the plain `color:` column's
/// distinct values (sorted), a wide chart's series (its measure labels, or each crossed with its `color:` dimension's values), or a
/// choropleth's text cells, against the authored `legend.values`. A layered chart is the family bind's alone.
fn refused_legend_values(placed: &Placed<'_>, chart: &Chart, dataset: &column_types::Dataset, run: &crate::run::RunResult, id: &ChartId) -> Result<Option<Diagnostic>, Diagnostic> {
    use crate::column_kind::{field_kind, ColumnKind};
    if let Chart::Geoshape(geoshape) | Chart::Map(geoshape) = chart {
        return crate::geoshape::refused_legend_values(placed, geoshape, dataset);
    }
    let (Some(fields), Chart::Bar(_) | Chart::Scatter(_) | Chart::Heatmap(_) | Chart::Line(_) | Chart::Area(_)) = (crate::checks::cartesian(chart), chart) else {
        return Ok(None);
    };
    let layers = match chart {
        Chart::Bar(c) => &c.layers,
        Chart::Scatter(c) => &c.layers,
        Chart::Line(c) => &c.layers,
        Chart::Area(c) => &c.layers,
        _ => &[][..],
    };
    let derived = placed.derive()?;
    let Some(authored) = derived.legend.base.values.as_deref().filter(|_| derived.key_visible) else {
        return Ok(None);
    };
    if !layers.is_empty() {
        return refused_layered_legend_values(placed, chart, fields, authored, dataset, run, id);
    }
    let source = match &fields.y {
        Some(Columns::Many(measures)) => {
            let measures: Vec<String> = measures.iter().map(|y| y.as_str().to_string()).collect();
            let field_labels = fields.labels.field_labels.clone().into_iter().collect();
            return crate::legend::series_warning(placed.public_id, authored, &crate::legend::SeriesSource::Wide { measures: &measures, dimension: fields.color.as_ref().map(board_model::chart::ColorColumn::as_str), rows: dataset.rows.as_slice(), field_labels: &field_labels });
        }
        _ => {
            let Some(color) = fields.color.as_ref().map(board_model::chart::ColorColumn::as_str) else { return Ok(None) };
            let categorical = matches!(field_kind(&dataset.schema, &dataset.rows, color).ok(), Some(ColumnKind::Text { .. } | ColumnKind::Other));
            if !categorical {
                return Ok(None);
            }
            crate::legend::SeriesSource::Color { field: color, rows: dataset.rows.as_slice() }
        }
    };
    crate::legend::series_warning(placed.public_id, authored, &source)
}

/// A refused layered chart's warning, from the one law the drawn binds read (`legend::layered_warning`): each layer's name and own color
/// values as the layer's own rows give them (`layers::color_ask`), the base's color values or its name, and the quantitative-y gate.
fn refused_layered_legend_values(placed: &Placed<'_>, chart: &Chart, fields: &board_model::chart::CartesianChartFields, authored: &[String], dataset: &column_types::Dataset, run: &crate::run::RunResult, id: &ChartId) -> Result<Option<Diagnostic>, Diagnostic> {
    let context = placed.context;
    use crate::layers;
    let (Some(Columns::One(y)), cartesian_layers) = (&fields.y, match chart {
        Chart::Bar(c) => &c.layers,
        Chart::Scatter(c) => &c.layers,
        Chart::Line(c) => &c.layers,
        Chart::Area(c) => &c.layers,
        _ => return Ok(None),
    }) else {
        return Ok(None);
    };
    let y_field = y.as_str();
    let labels: std::collections::HashMap<String, String> = fields.labels.field_labels.clone().into_iter().collect();
    let mut entries = Vec::new();
    for layer in layers::drawn_layers(cartesian_layers) {
        let base = layer.base();
        let Some(layer_y) = base.y.as_deref() else { continue };
        let color = layers::color_ask(placed.style, layers::layer_dataset(id, layer, dataset, run)?, base.color.as_ref().map(board_model::chart::ColorColumn::as_str))?;
        let label = placed.layer_label(context, id, base.label.as_deref(), run)?;
        entries.push(crate::legend::LayerEntry { label: layers::layer_name(label.as_deref(), layer_y, &labels)?, y: layer_y, legend: base.key, own_values: layers::own_values(&color) });
    }
    // A scatter's y is the one data-typed y of the layered families: over a text axis the engine builds no shared scale.
    let quantitative_y = !matches!(chart, Chart::Scatter(_)) || crate::temporal::infer_vega_type(&dataset.schema, &dataset.rows, y_field).map_err(diag::err_internal)? == crate::temporal::VegaType::Quantitative;
    let color = fields.color.as_ref().map(board_model::chart::ColorColumn::as_str).map(|field| (field, crate::rows::color_domain_of(&dataset.rows, field)));
    let base = crate::legend::LayeredBase { chart_id: placed.public_id, color, wide: None, name: &crate::families::cartesian::layered_y_name(fields, y_field)?, y: y_field, quantitative_y };
    crate::legend::layered_warning(&base, Some(authored), &entries, &labels)
}

/// `direct_overlay_x_unseen`: one `WARN-DIRECT-OVERLAY-X-UNSEEN` per line or area chart whose `key.direct.overlay_x` names a series the chart does not draw (a
/// `color` value, or a column of a wide `y` list), listing the series it does.
fn unseen_overlay_x(
    placed: &Placed<'_>,
    chart: &Chart,
    rows: &[serde_json::Map<String, serde_json::Value>],
    public: &str,
) -> Option<Diagnostic> {
    let names = placed.overlay_x_names();
    if names.is_empty() {
        return None;
    }
    let (color, wide) = crate::channels::color_facts(chart, placed.own);
    let drawn: Vec<String> = match color {
        Some((field, _)) if wide.is_empty() => {
            let mut seen: Vec<String> = rows
                .iter()
                .filter(|row| row.get(&field).is_some_and(|value| !value.is_null()))
                .map(|row| crate::rows::row_str(row, &field))
                .collect();
            seen.sort();
            seen.dedup();
            seen
        }
        _ => wide,
    };
    let unseen: Vec<String> = names
        .into_iter()
        .filter(|name| !drawn.contains(name))
        .collect();
    (!unseen.is_empty()).then(|| {
        diag::warn_direct_overlay_x_unseen(
            public,
            crate::category_colors::backticked_list(&unseen),
            crate::category_colors::backticked_list(&drawn),
        )
    })
}

/// The continuous color scales a chart binds to a data field (`gradient_hinge_mismatch.scale_bindings`): its color channel, a geoshape's gradient, a
/// table column's. A histogram's own gradient is checked where it is bound.
fn scale_bindings(
    board: &Board,
    styles: &ChartStyles,
    at: &ItemId,
    chart: &Chart,
    public: &str,
) -> Result<Vec<ScaleBinding>, Diagnostic> {
    if matches!(chart, Chart::Histogram(_)) {
        return Ok(Vec::new());
    }
    let placed = placement(board, styles, at, chart)?;
    let channel = crate::channels::color_facts(chart, placed.own)
        .0
        .and_then(|(field, scale)| {
            Some(ScaleBinding {
                path: None,
                field,
                scale: GradientScale::of(&scale?),
                format: None,
            })
        });
    Ok(channel
        .into_iter()
        .chain(geoshape_scale(chart, &placed, public))
        .chain(table_scales(board, &placed, public)?)
        .collect())
}

fn at_path(warning: Diagnostic, path: Option<String>) -> Diagnostic {
    match path {
        Some(path) => warning.at_path(diagnostic::ModelPath(
            path.split('.').map(String::from).collect(),
        )),
        None => warning,
    }
}

/// `gradient_hinge_mismatch`: one `WARN-GRADIENT-HINGE-MISMATCH` per bound scale whose hinge does not fit its palette or its data. The domain is the
/// scale's authored bounds where set, else the rows'.
fn hinge_mismatches(
    bindings: &[ScaleBinding],
    rows: &[serde_json::Map<String, serde_json::Value>],
    public: &str,
) -> Vec<Diagnostic> {
    use board_model::primitives::ScalePalette;
    bindings
        .iter()
        .filter_map(|binding| {
            let scale = &binding.scale;
            let palette =
                match scale.palette.as_str().and_then(|name| {
                    board_model::facet::SchemeName::try_from(name.to_string()).ok()
                }) {
                    Some(name) => ScalePalette::Name(name),
                    None => ScalePalette::Colors(Vec::new()),
                };
            let values: Vec<f64> = rows
                .iter()
                .filter_map(|row| crate::rows::row_num(row, &binding.field))
                .collect();
            let lo = scale
                .min
                .or_else(|| values.iter().copied().reduce(f64::min));
            let hi = scale
                .max
                .or_else(|| values.iter().copied().reduce(f64::max));
            let problem = crate::color_scale::hinge_problem(
                &palette,
                scale.hinge.as_ref(),
                (lo, hi),
                binding.format.as_deref(),
            )?;
            Some(at_path(
                diag::warn_gradient_hinge_mismatch(public, binding.field.as_str(), problem)
                    .with_field(binding.field.as_str()),
                binding.path.clone(),
            ))
        })
        .collect()
}

/// A bar or area chart's measure-axis label format as the bind resolves it for the axis (`axis_format` over a `y_ladder` built from
/// the chart's own tiers), with no rows: a value axis types its measure quantitative whatever the data. The query's declared format
/// for the measure column is the ladder's column rung, under the chart's own tiers, as `AxisLadder::new` takes it. Only the y ladder
/// is built, so an x axis leaf a family refuses leaves the measure's format readable.
fn y_format_spec(
    board: &Board,
    chart: &Chart,
    placed: &Placed<'_>,
    wide_measures: &[String],
) -> Result<Option<String>, Diagnostic> {
    use crate::column_kind::ChannelType;
    use crate::families::cartesian::axis_format;
    use crate::formats::Formats;
    use crate::style::axis::{AxisLadder, AxisName};
    let fields = match chart {
        Chart::Bar(bar) => &bar.cartesian,
        Chart::Area(area) => &area.cartesian,
        _ => return Ok(None),
    };
    let style = placed
        .body()?
        .style
        .as_deref()
        .ok_or_else(|| diag::err_internal("a normalized board carries its total style"))?;
    let tiers = crate::style::Tiers::of(placed.chart, placed.own, &style.charts)?;
    let aliases = crate::formats::aliases(&style.formats);
    let formats = Formats::new(&placed.context.number_locale, Some(&aliases));
    // A wide chart's measures take a declared format only when every one of them declares the same (`declared_format`).
    let measures: Vec<&str> = match &fields.y {
        Some(Columns::One(y)) if wide_measures.is_empty() => vec![y.as_str()],
        _ if !wide_measures.is_empty() => wide_measures.iter().map(String::as_str).collect(),
        _ => Vec::new(),
    };
    let query = crate::hoisted(fields.shared.base.query.as_ref())?;
    let declared = match (query, measures.first()) {
        (Some(query), Some(first)) => match (
            crate::kpi::declared_column_format(board, Some(query), &[*first], formats, false)?,
            declared_query(board, query),
        ) {
            (Some(_), Some(declared)) => {
                let names = crate::kpi::declared_column_formats(
                    query.name().as_str(),
                    declared,
                    &measures,
                )?;
                let shared = measures
                    .iter()
                    .map(|measure| names.get(measure).map(|name| name.as_str()))
                    .collect::<Option<std::collections::BTreeSet<_>>>();
                shared
                    .filter(|shared| shared.len() == 1)
                    .and_then(|shared| {
                        names
                            .get(first)
                            .filter(|name| shared.contains(name.as_str()))
                            .map(|name| {
                                let name = board_model::facet::NumberTimeFormatName::try_from(name.as_str())
                                    .expect("an axis column's declared format is no text name");
                                board_model::primitives::NumberTimeFormatSpec::Name(name)
                            })
                    })
            }
            _ => None,
        },
        _ => None,
    };
    let ladder = AxisLadder::new(
        AxisName::Y,
        ChannelType::Quantitative,
        &tiers,
        declared.map(std::borrow::Cow::Owned),
        false,
    )?;
    let format = axis_format(&ladder, formats)?;
    Ok((!format.spec.is_empty()).then_some(format.spec))
}

/// `normalize_percent_format_reads_raw_value`: a normalized stack pins its own axis format, so the percent format the author wrote
/// reaches only the hover rows and the value labels, which read the raw value. Names the first stack group, a (panel, x) pair in panel
/// then first-appearance order, whose raw values do not already sum to about 1 (a zero total is not judged). One law for every route: the
/// drawn bind and the refused chart are both read through the placed chart and its rows, and the format is the one `y_format_spec` gives the facts.
fn normalize_percent_format(board: &Board, placed: &Placed<'_>, chart: &Chart, dataset: &column_types::Dataset) -> Result<Option<Diagnostic>, Diagnostic> {
    use board_model::style::bar::StackMode;
    // How far a group's total may sit from 1 and still read as a share (rounded shares accumulate their error per segment), and what is zero.
    const SUMS_TO_ONE_TOLERANCE: f64 = 0.05;
    const ZERO_EPSILON: f64 = 1e-9;
    /// A stack group's x as Python's dict keys it: an int, a float and a bool that are equal are one key.
    #[derive(Clone, PartialEq)]
    enum XKey {
        Number(f64),
        Other(String),
    }
    let (fields, stack) = match chart {
        Chart::Bar(bar) => (&bar.cartesian, placed.style.charts.bar.stack),
        Chart::Area(area) => (&area.cartesian, placed.style.charts.area.stack),
        _ => return Ok(None),
    };
    let (Some(x), Some(y)) = (fields.x.as_ref(), fields.y.as_ref()) else { return Ok(None) };
    if stack != StackMode::Normalize {
        return Ok(None);
    }
    let (_, wide) = crate::channels::color_facts(chart, placed.own);
    let Some(spec) = y_format_spec(board, chart, placed, &wide)?.filter(|spec| spec.contains('%')) else { return Ok(None) };
    // A wide chart stacks its own measures, and its fold drops a row whose `color:` dimension is null.
    let (measures, field): (Vec<&str>, String) = match (&wide[..], y) {
        ([], Columns::One(y)) => (vec![y.as_str()], y.as_str().to_string()),
        ([], Columns::Many(_)) => return Ok(None),
        (wide, _) => (wide.iter().map(String::as_str).collect(), wide.join(", ")),
    };
    let dimension = fields.color.as_ref().map(board_model::chart::ColorColumn::as_str).filter(|_| !wide.is_empty());
    // `partition`: one panel per combination of the facet fields' values present, each axis's values in first-appearance order.
    let facets: Vec<&str> = fields.multiples.iter().flat_map(|multiples| [multiples.rows.as_deref(), multiples.columns.as_deref()]).flatten().collect();
    let mut seen: Vec<Vec<String>> = vec![Vec::new(); facets.len()];
    let mut panels: std::collections::BTreeMap<Vec<usize>, Vec<(XKey, f64)>> = std::collections::BTreeMap::new();
    for row in &dataset.rows {
        if dimension.is_some_and(|dimension| row.get(dimension).is_none_or(serde_json::Value::is_null)) {
            continue;
        }
        let panel: Vec<usize> = facets
            .iter()
            .zip(&mut seen)
            .map(|(facet, order)| {
                let canon = crate::multiples::canonical_key(row.get(*facet).unwrap_or(&serde_json::Value::Null));
                order.iter().position(|held| *held == canon).unwrap_or_else(|| {
                    order.push(canon);
                    order.len() - 1
                })
            })
            .collect();
        let key = match row.get(x.as_str()) {
            None | Some(serde_json::Value::Null) => continue,
            Some(serde_json::Value::Bool(flag)) => XKey::Number(f64::from(u8::from(*flag))),
            Some(serde_json::Value::Number(number)) => match number.as_f64() {
                Some(number) => XKey::Number(number),
                None => continue,
            },
            Some(other) => XKey::Other(other.to_string()),
        };
        let sums = panels.entry(panel).or_default();
        for measure in &measures {
            let Some(value) = crate::rows::coerce_numeric_cell(row.get(*measure)) else { continue };
            match sums.iter_mut().find(|(held, _)| *held == key) {
                Some((_, sum)) => *sum += value,
                None => sums.push((key.clone(), value)),
            }
        }
    }
    let total = panels.values().flatten().map(|(_, sum)| *sum).find(|sum| sum.abs() > ZERO_EPSILON && (sum - 1.0).abs() > SUMS_TO_ONE_TOLERANCE);
    Ok(total.map(|total| {
        diag::warn_normalize_percent_format_reads_raw_value(placed.public_id, spec, field.clone(), d3rs::py_float::format_g(total))
            .at_path(diagnostic::ModelPath(["charts", placed.public_id, "style", "axis_y", "labels", "format"].map(String::from).to_vec()))
            .with_field(field)
    }))
}

/// `local_time_label_expr_on_bucketed_axis` over a chart the engine did not bind: the one law (`plot::time::local_time_label_expr`) that the bar and
/// line binds raise for a chart they draw, read over the chart's rows as those binds read them. A refused or unreadable x (mixed labeled-temporal
/// formats, a column too sparse in dates) is not this warning's to name.
fn local_time_label_expr(placed: &Placed<'_>, chart: &Chart, dataset: &column_types::Dataset) -> Result<Option<Diagnostic>, Diagnostic> {
    let context = placed.context;
    use crate::column_kind::{field_channel, Role};
    use crate::style::axis::{AxisLadder, AxisName};
    let (fields, literal_step, bar) = match chart {
        Chart::Bar(bar) => (&bar.cartesian, false, Some(bar)),
        Chart::Line(line) => (&line.cartesian, line.style.marks.line.curve == board_model::primitives::Curve::Step, None),
        Chart::Area(area) => (&area.cartesian, matches!(area.style.marks.area.curve, Engine::Value(board_model::primitives::Curve::Step)), None),
        _ => return Ok(None),
    };
    let Some(x_field) = fields.x.as_ref().map(|x| x.as_str()) else { return Ok(None) };
    let tiers = crate::style::Tiers::of(chart, placed.own, &crate::families::cartesian::total_style(placed)?.charts)?;
    let Ok(x_type) = field_channel(&dataset.schema, &dataset.rows, x_field, Role::Dimension) else { return Ok(None) };
    let ladder = AxisLadder::new(AxisName::X, x_type, &tiers, None, false)?;
    let (_, wide) = crate::channels::color_facts(chart, placed.own);
    let horizontal = bar.is_some_and(|bar| crate::families::bar::orientation(bar, (x_field, ladder.time_unit_set()), &dataset.schema, &dataset.rows).is_ok_and(|orient| orient == bound::Orient::Horizontal));
    let band_step = bar.is_none() && literal_step && wide.is_empty();
    Ok(crate::plot::time::local_time_label_expr(context, placed.public_id, fields, x_field, if bar.is_some() { "bar" } else { family(chart) }, &ladder, dataset, (horizontal, band_step)).unwrap_or(None))
}

/// The y pair the chart's own style pins, read as the bind reads it for a chart it draws: the ladder of tiers over its y axis.
fn refused_y_domain(placed: &Placed<'_>, chart: &Chart) -> Result<Option<(f64, f64)>, Diagnostic> {
    use crate::column_kind::ChannelType;
    use crate::style::axis::{AxisLadder, AxisName};
    let tiers = crate::style::Tiers::of(chart, placed.own, &crate::families::cartesian::total_style(placed)?.charts)?;
    Ok(AxisLadder::new(AxisName::Y, ChannelType::Quantitative, &tiers, None, false)?.domain())
}

/// `layered_chart_shared_y_axis_scale_mismatch` for a chart the engine did not draw, over the data's own extent: the one law (`layer_axis::crushed_series`)
/// the family binds read over the axis they draw, fed from the rows (`plot::layered_scale::detect`).
fn layered_y_scale(public: &str, id: &ChartId, chart: &Chart, run: &crate::run::RunResult) -> Result<Option<Diagnostic>, Diagnostic> {
    use crate::plot::layered_scale::{detect, Base, Layer};
    let (fields, layers) = match chart {
        Chart::Bar(c) => (&c.cartesian, &c.layers),
        Chart::Line(c) => (&c.cartesian, &c.layers),
        Chart::Area(c) => (&c.cartesian, &c.layers),
        Chart::Scatter(c) => (&c.cartesian, &c.layers),
        _ => return Ok(None),
    };
    let Some(query) = crate::query_id(chart)? else { return Ok(None) };
    if layers.is_empty() {
        return Ok(None);
    }
    let base = Base { y: match &fields.y { Some(Columns::One(y)) => Some(y.as_str()), _ => None }, query: Some(query), rows: run.dataset(query, id)?.rows.as_slice() };
    let layers = crate::layers::drawn_layers(layers)
        .into_iter()
        .map(|layer| {
            let own = layer.base();
            let query = match &own.query {
                None => query,
                Some(board_model::chart::LayerQuery::Hoisted(own)) => own,
                Some(board_model::chart::LayerQuery::Name(name)) => return Err(diag::err_internal(format!("normalize hoists layer query {name}"))),
            };
            Ok(Layer { y: own.y.as_deref(), query: Some(query), pinned: own.axis_y.as_ref().is_some_and(|axis| axis.position.is_some()) })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    // A chart that failed before it drew has no axis to read: the engine's detector then judged the data's own extent.
    let undrawn = |extent| Some(extent);
    Ok(detect(public, &base, &layers, |own| run.datasets.get(own).map(|dataset| dataset.rows.as_slice()), Some(&undrawn)))
}

/// The value labels each of a cartesian chart's own marks and layers paint.
fn label_marks(
    placed: &Placed<'_>,
    chart: &Chart,
) -> Result<(Option<LabelMarks>, Vec<LabelMarks>), Diagnostic> {
    use board_model::chart::layer::CartesianLayer as Layer;
    use board_model::style::marks::{labels_drawn, MarkLabelsBase};
    let of = |base: &MarkLabelsBase| MarkLabels { drawn: labels_drawn(&base.visible) };
    let bar = |labels: &board_model::style::marks::BarLabelsStyle| MarkLabels { drawn: labels_drawn(labels.visible()) };
    let line_or_point = |line: &MarkLabelsBase, point: &MarkLabelsBase| LabelMarks::LineOrPoint {
        line: of(line),
        point: of(point),
    };
    let charts = &placed.style.charts;
    let (labels, layers) = match chart {
        Chart::Bar(c) => (LabelMarks::Bar(bar(&charts.bar.marks.bar.labels)), &c.layers),
        Chart::Histogram(_) | Chart::Funnel(_) => {
            return Ok((
                Some(LabelMarks::Bar(bar(&charts.bar.marks.bar.labels))),
                Vec::new(),
            ))
        }
        Chart::Line(c) => (
            line_or_point(
                &charts.line.marks.line.labels.base,
                &charts.line.marks.point.labels.base,
            ),
            &c.layers,
        ),
        Chart::Area(c) => (LabelMarks::Line(of(&charts.area.marks.line.labels.base)), &c.layers),
        Chart::Scatter(c) => (
            LabelMarks::Point(of(&charts.scatter.marks.point.point.labels.base)),
            &c.layers,
        ),
        Chart::PointMap(_) | Chart::BubbleMap(_) => return Ok((Some(LabelMarks::Named), Vec::new())),
        _ => return Ok((None, Vec::new())),
    };
    let layers = layers
        .iter()
        .map(|layer| match layer {
            Layer::Bar(l) => Ok(LabelMarks::Bar(of(
                &families::bar::layer_bar_marks(placed, l)?
                    .labels
                    .labels
                    .base,
            ))),
            Layer::Line(l) => families::line::layer_line_marks(placed, l)
                .map(|m| line_or_point(&m.line.labels.base, &m.point.labels.base)),
            Layer::Area(l) => families::bar::layer_area_marks(placed, l)
                .map(|m| LabelMarks::Line(of(&m.line.labels.base))),
            Layer::Scatter(l) => placed
                .layer_marks(
                    l.style.as_ref(),
                    |upper, own| {
                        upper.charts.scatter.marks.point.point = own.marks.point.clone();
                        upper.charts.scatter.marks.text = own.marks.text.clone();
                    },
                    |style| &style.charts.scatter.marks,
                )
                .map(|m| LabelMarks::Point(of(&m.point.point.labels.base))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((Some(labels), layers))
}

/// The value-label warnings' anchor, for the value labels of the chart `id` placed at `at` (or of its authored layer `layer`): the
/// `style.marks.<mark>.labels` they were switched on under.
pub fn value_labels_site(board: &Board, styles: &ChartStyles, at: &ItemId, id: &ChartId, layer: Option<usize>) -> Result<diagnostic::ModelPath, Diagnostic> {
    let chart = chart_named(board, id)?;
    let placed = placement(board, styles, at, chart)?;
    let (labels, layers) = label_marks(&placed, chart)?;
    let no_labels = || diag::err_internal(format!("the chart {id:?} paints no value labels"));
    let marks = match layer {
        None => labels.ok_or_else(no_labels)?,
        Some(n) => layers.into_iter().nth(n).ok_or_else(no_labels)?,
    };
    Ok(crate::value_labels::labels_site(placed.public_id, layer, &marks))
}

/// A choropleth's gradient bound to the column that shades it (`gradient_hinge_mismatch.scale_bindings`): the `value:`
/// column, else `color:`, with the cascade's `style.color.gradient`; none without a `lookup:` to join on.
fn geoshape_scale(chart: &Chart, placed: &Placed<'_>, public: &str) -> Option<ScaleBinding> {
    let Chart::Geoshape(chart) = chart else {
        return None;
    };
    chart.lookup.as_ref()?;
    let field = chart
        .value
        .as_ref()
        .map(|value| value.as_str())
        .or_else(|| chart.map.color.as_ref().map(|color| color.as_str()))?;
    let gradient = placed.style.charts.geoshape.geo.color.gradient.as_ref()?;
    Some(ScaleBinding {
        path: Some(format!("charts.{public}.style.color.gradient")),
        field: field.to_string(),
        scale: GradientScale::of(gradient),
        format: None,
    })
}

/// A table's column scales bound to the column that carries them, the `background` then the `color` of each, in the
/// order the engine walks them: the merged column entries the table binds (`bind_table`), with the spec each prints
/// through, a predefined name read as its d3 spec; the format is the column's own, else its query's declared one,
/// else the column defaults'.
fn table_scales(
    board: &Board,
    placed: &Placed<'_>,
    public: &str,
) -> Result<Vec<ScaleBinding>, Diagnostic> {
    use board_model::primitives::{ColumnPalette, ScalePalette};
    let Chart::Table(chart) = placed.chart else {
        return Ok(Vec::new());
    };
    let columns: IndexMap<String, board_model::style::table::TableColumnConfig> = placed
        .own
        .charts
        .table
        .columns
        .iter()
        .map(|(name, patch)| {
            board_model::style::table::TableColumnConfig::try_from(patch.clone())
                .map(|column| (name.clone(), column))
                .map_err(|unset| diag::err_internal(unset.to_string()))
        })
        .collect::<Result<_, _>>()?;
    let model = crate::hoisted(chart.shared.base.query.as_ref())?
        .and_then(|query| declared_query(board, query).map(|model| (query.name().as_str(), model)));
    let defaults = placed
        .style
        .charts
        .table
        .column_defaults
        .format
        .as_ref()
        .and_then(|format| crate::kpi::authored_format(format).spec);
    let mut found = Vec::new();
    for (name, column) in &columns {
        let Some(scale) = &column.scale else { continue };
        let declared = match model {
            Some((query, model)) => {
                crate::kpi::declared_column_formats(query, model, &[name.as_str()])?
                    .get(name.as_str())
                    .map(|format| format.as_str().to_string())
            }
            None => None,
        };
        let own = column
            .format
            .as_ref()
            .and_then(|format| crate::kpi::authored_format(format).spec);
        let spec = own.or(declared).or(defaults.clone());
        let format = spec.map(|spec| {
            d3rs::predefined_formats::PREDEFINED_SPECS
                .iter()
                .find(|predefined| predefined.name == spec)
                .map_or(spec, |predefined| predefined.d3.to_string())
        });
        for (slot, target) in [("background", &scale.background), ("color", &scale.color)] {
            let Some(target) = target else { continue };
            let palette = match &target.palette {
                ColumnPalette::Name(name) => ScalePalette::Name(name.clone()),
                ColumnPalette::Colors(colors) => ScalePalette::Colors(colors.clone()),
            };
            let target = crate::color_scale::ScaleTarget::read(palette, &target.rest);
            found.push(ScaleBinding {
                path: Some(format!("charts.{public}.style.columns.{name}.scale.{slot}")),
                field: name.clone(),
                scale: GradientScale::from_target(target),
                format: format.clone(),
            });
        }
    }
    Ok(found)
}

/// The chart's effective palette where its family takes category colors, else `None`.
fn family_palette(placed: &Placed<'_>) -> Result<Option<Vec<String>>, Diagnostic> {
    use crate::effective_palette as effective;
    let own = &placed.own.charts;
    let style = placed.style;
    let palette = match placed.chart {
        Chart::Bar(_) | Chart::Histogram(_) | Chart::Funnel(_) => effective(
            &own.bar.cartesian.painted.color.categorical,
            |own| own.palette.as_ref(),
            style,
        )?,
        Chart::Scatter(_) => effective(
            &own.scatter.cartesian.painted.color.categorical,
            |own| own.palette.as_ref(),
            style,
        )?,
        Chart::Heatmap(_) => effective(
            &own.heatmap.cartesian.painted.color.categorical,
            |own| own.palette.as_ref(),
            style,
        )?,
        Chart::Line(_) => effective(
            &own.line.cartesian.painted.color.categorical,
            |own| own.palette.as_ref(),
            style,
        )?,
        Chart::Area(_) => effective(
            &own.area.cartesian.painted.color.categorical,
            |own| own.palette.as_ref(),
            style,
        )?,
        Chart::Pie(_) | Chart::Donut(_) => crate::pie::palette(&style.charts.pie, style)?,
        _ => return Ok(None),
    };
    Ok(Some(palette))
}

/// Whether the engine had resolved the chart before it failed: it failed at render, or its query failed.
fn resolved_before_failing(bound: &bound::Chart, run: &RunResult, id: &ChartId) -> bool {
    bound.family.as_ref().err().is_some_and(|failure| crate::checks::raised_at_render(&failure.diagnostic)) || run.chart_errors.contains_key(id)
}

/// Binds a normalized board to one run of its queries. A chart that fails becomes its
/// error card; only a board-level error is an `Err`.
pub fn bind(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<bound::Board, Diagnostic> {
    let board = &*crate::positional::rewrite(board, styles, run)?;
    let styles = &*crate::positional::reslot(board, styles)?;
    // The conditions are decided again by each stage that reads the drawn set; what they render is recorded here, once, for the engine to draw down.
    let (drawn, conditions) = decided(board, styles, run)?;
    conditions.into_iter().for_each(|(item, chunks)| run.env.record(crate::run::Ledger::Condition(item), chunks));
    let seeded = crate::category_colors::linked_options(board, styles, run)?;
    let scales = crate::plan_colors_ranked(board, &styles.focus_siblings, |query| run.datasets.get(query), |query| run.default_datasets.get(query), &seeded)?;
    let internal = |invalid| diag::err_internal(format!("bound board is invalid: {invalid:?}"));
    let mut charts = IndexMap::new();
    let mut diagnostics = Vec::new();
    // The engine's render detectors walk the board's charts, so a chart reports its data warnings once, from the first
    // placement that binds. A restated style key is judged per placement against the style in force there, as compile's
    // `tree_restated` walks the layout's items.
    let mut warned = BTreeSet::new();
    let mut resolved_warned = BTreeSet::new();
    let mut drawn_ids = BTreeSet::new();
    let mut palette_warned = BTreeSet::new();
    let pin_colors: Vec<(String, String)> = crate::authored_pins(board)?
        .iter()
        .flat_map(|(field, values)| values.values().filter_map(move |c| crate::visibility::typed_hex(c).map(|hex| (hex, format!("style.charts.category_colors.{field}")))))
        .collect();
    let mut held_legends = IndexMap::new();
    let placed = drawn.charts(board);
    for (at, id) in placed {
        drawn_ids.insert(id.clone());
        // A chart the engine refuses to draw is that chart's failure, drawn as an error card
        // is: the rest of the board still binds.
        let (mut bound, chart_refused) = match bind_chart(board, styles, &at, id, run, &scales) {
            Err(refusal) if fails_its_bind(&refusal) => (refused(styles, id, refusal)?, true),
            // A text its chart reads that cannot be filled fails that chart alone.
            Err(failure) if raised_filling_text(&failure) => (refused(styles, id, failure)?, false),
            bound => (bound?, false),
        };
        let mut found = Vec::new();
        // A chart the engine refuses to draw is still the chart the author wrote: the checks read it, not the draw.
        let raised = match &bound.family {
            Err(failure) if crate::checks::raised_after_detectors(&failure.diagnostic) => Some(failure.diagnostic.code),
            _ => None,
        };
        if bound.family.is_ok() || chart_refused || raised.is_some() {
            let chart = chart_named(board, id)?;
            let dataset = crate::query_id(chart)?.map(|query| run.dataset(query, id)).transpose()?;
            // A chart naming a column its result lacks is a resolve error, raised before any detector ran.
            let unresolved = chart_refused && dataset.is_some_and(|dataset| crate::checks::names_missing_column(chart, dataset));
            // The error raised on this chart after its data detectors ran, whether the bind raised it or refused the chart for it:
            // `checks::keeps` says which detectors still speak beside it.
            let after_error = raised.or_else(|| if chart_refused { dataset.and_then(|dataset| crate::checks::refused_error(chart, dataset)) } else { None });
            let keep = |detector: crate::checks::Detector| !unresolved && after_error.is_none_or(|code| crate::checks::keeps(code, detector));
            use crate::checks::Detector::{Data, LayeredScale, LegendValues, Rows, Spec};
            if keep(Spec) {
                found.extend(crate::checks::spec(styles.public_id(id)?, chart));
            }
            // The rows' own warnings of a chart that did not draw; the bar and area binds raise the percent one for a chart they draw.
            if let (true, Some(dataset)) = (bound.family.is_err() && keep(Rows), dataset) {
                found.extend(normalize_percent_format(board, &placement(board, styles, &at, chart)?, chart, dataset)?);
            }
            if keep(Data) {
                found.extend(crate::checks::data(styles.public_id(id)?, chart, dataset));
            }
            if let (true, Some(dataset)) = ((chart_refused || after_error.is_some()) && keep(LegendValues), dataset) {
                found.extend(refused_legend_values(&placement(board, styles, &at, chart)?, chart, dataset, run, id)?);
            }
            if chart_refused && !unresolved && matches!(chart, Chart::Line(_) | Chart::Area(_) | Chart::Scatter(_) | Chart::Bar(_)) {
                let placed = placement(board, styles, &at, chart)?;
                found.extend(crate::layer_axis::refused_cuts(styles.public_id(id)?, chart, refused_y_domain(&placed, chart)?, run, id)?);
            }
            if bound.family.is_err() && after_error.is_some() && keep(LayeredScale) {
                found.extend(layered_y_scale(styles.public_id(id)?, id, chart, run)?);
            }
            if let (true, Some(dataset)) = (chart_refused && keep(Data), dataset) {
                found.extend(refused_color_categories(&placement(board, styles, &at, chart)?, chart, dataset)?);
                found.extend(crate::checks::too_many_x_categories_by_column(styles.public_id(id)?, chart, dataset));
            }
            if keep(Data) {
                found.extend(unseen_overlay_x(
                    &placement(board, styles, &at, chart)?,
                    chart,
                    dataset.map_or(&[], |dataset| &dataset.rows),
                    styles.public_id(id)?,
                ));
                if let Some(dataset) = dataset {
                    if bound.family.is_err() {
                        found.extend(crate::checks::pie_dominant_segment(styles.public_id(id)?, chart, &dataset.rows));
                        // The line and area binds raise it for a chart they draw.
                        found.extend(crate::checks::temporal_single_point(styles.public_id(id)?, chart, dataset));
                    }
                    // The bar and line binds raise it for a chart they draw.
                    if bound.family.is_err() {
                        found.extend(local_time_label_expr(&placement(board, styles, &at, chart)?, chart, dataset)?);
                    }
                }
                let bindings = scale_bindings(board, styles, &at, chart, styles.public_id(id)?)?;
                found.extend(hinge_mismatches(
                    &bindings,
                    dataset.map_or(&[], |dataset| &dataset.rows),
                    styles.public_id(id)?,
                ));
                // The bar family's own check raised it for a chart it bound; a refused one never reached it.
                // An error raised after the data detectors ran leaves the chart the series warnings its rows earn.
                if let (true, Some(dataset)) = (bound.family.is_err() && !chart_refused && after_error.is_some(), dataset) {
                    found.extend(refused_color_categories(&placement(board, styles, &at, chart)?, chart, dataset)?);
                }
                if let (true, Chart::Bar(bar), Some(dataset)) = (chart_refused, chart, dataset) {
                    found.extend(families::bar::category_ticks(
                        &placement(board, styles, &at, chart)?,
                        bar,
                        dataset,
                    )?);
                }
            }
        }
        if bound.family.is_err() {
            // A chart the engine had resolved (it failed at render, or its query failed) still has the detectors that read only the
            // resolved chart; one that failed to resolve never enters the board spec they walk. A chart the checks above already read
            // (one the engine refused, or an error raised after the detectors) has them in `found`.
            if resolved_before_failing(&bound, run, id) && !chart_refused && raised.is_none() {
                let chart = chart_named(board, id)?;
                found.extend(crate::checks::centered_no_baseline(styles.public_id(id)?, chart));
                found.extend(crate::checks::dual_axis_competing_scales(styles.public_id(id)?, chart));
            }
            // A failed chart draws its authored title above the card, the
            // one the engine refuses to draw included. A title it cannot draw is that chart's
            // refusal as well, unless the chart is already refused: that refusal stands.
            // A layer's own axis on a horizontal bar is the chart's error, yet the engine's detectors read the authored layers and the rows
            // the chart ran over, so they still warn of what the pins say: the dual axis through the data detectors above, the data past a
            // domain here.
            if matches!(&bound.family, Err(failure) if failure.diagnostic.code == codes::ERR_LAYER_AXIS_POSITION_ORIENTATION.id) {
                let chart = chart_named(board, id)?;
                if let (Chart::Bar(bar), Some(query)) = (chart, crate::query_id(chart)?) {
                    found.extend(crate::layer_axis::outside_domain_of_rows(id, styles.public_id(id)?, &crate::layers::drawn_layers(&bar.layers), run.dataset(query, id)?, run)?);
                }
            }
            match failed_title(board, styles, &at, id, run) {
                Ok(title) => bound.title = title,
                Err(refusal) if refusal.code == codes::ERR_ENGINE_REFUSED.id && !chart_refused => bound = refused(styles, id, refusal)?,
                Err(refusal) if refusal.code == codes::ERR_ENGINE_REFUSED.id => {}
                Err(other) => return Err(other),
            }
        }
        // The engine says a query returned no rows only for a chart that reads one
        // (`query_returned_zero_rows` walks `chart_results`, which a chart with no query never enters).
        match &bound.family {
            Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) => {
                // A rail-off plane that errors above the tiny width is the chart's error there, with no warning beside it; the tiny
                // card that draws it raises its own.
                if !plot.wide_error().is_some_and(crate::mirror::is_render_error) {
                    found.extend_from_slice(plot.diagnostics());
                }
            }
            Ok(Family::Heatmap(heatmap)) => found.extend_from_slice(&heatmap.diagnostics),
            Ok(Family::Pie(pie)) => {
                if let Some(excess) = &pie.excess_categories {
                    found.push(crate::checks::excess_warning(styles.public_id(id)?, "color", excess.field.as_str(), excess.count, excess.max_categories));
                }
                if let Some(dominant) = &pie.dominant {
                    found.push(dominant.warning(styles.public_id(id)?));
                }
            }
            Ok(Family::Cartesian(bound::Cartesian::NoData { .. })) => {
                // The engine says so of an empty result, not of rows that hold no value, and a wide chart's label collision
                // is known from its `y:` alone (`wide_measure_label_collision.detect`).
                if let Chart::Line(LineChart { cartesian, .. })
                | Chart::Area(AreaChart { cartesian, .. })
                | Chart::Bar(BarChart { cartesian, .. }) = chart_named(board, id)?
                {
                    if let Some(Columns::Many(measures)) = &cartesian.y {
                        let measures: Vec<String> = measures
                            .iter()
                            .map(|measure| measure.as_str().to_string())
                            .collect();
                        let field_labels =
                            cartesian.labels.field_labels.clone().into_iter().collect();
                        let wide = crate::plot::wide::WideY {
                            chart: styles.public_id(id)?,
                            measures: &measures,
                            field_labels: &field_labels,
                            dimension: None,
                        };
                        wide.check()?;
                    }
                }
            }
            // A map over no rows draws its base map and still says its query returned none.
            Ok(Family::Geoshape(geoshape)) => {
                if let Some(choropleth) = &geoshape.choropleth {
                    found.extend(choropleth.unresolved.iter().chain(&choropleth.excess_categories).cloned());
                }
            }
            // A map over no rows draws what it can and still says its query returned none.
            Ok(Family::PointMap(point_map)) => {
                found.extend(point_map.diagnostics.iter().cloned());
                if let Some(excess) = &point_map.excess_categories {
                    found.push(crate::checks::excess_warning(styles.public_id(id)?, "color", excess.field.as_str(), excess.count, excess.max_categories));
                }
            }
            Ok(Family::Table(table)) => {
                if let Some((authored, drawn)) = &table.column_order {
                    let public = styles.public_id(id)?;
                    found.push(diag::warn_table_style_column_order(public, authored.join(", "), drawn.join(", ")).at_path(diagnostic::ModelPath(["charts", public, "style", "columns"].map(String::from).to_vec())));
                }
            }
            Ok(Family::Kpi(kpi)) => {
                // A KPI over no rows draws its empty state and still says its query returned none.
                if let Some((field, problem)) = &kpi.hinge_mismatch {
                    found.push(diag::warn_gradient_hinge_mismatch(styles.public_id(id)?, field.as_str(), problem.as_str()));
                }
                if let Some(field) = &kpi.null_value {
                    let public = styles.public_id(id)?;
                    found.push(diag::warn_kpi_value_null(public, field.as_str()).at_path(diagnostic::ModelPath(["charts", public, "value"].map(String::from).to_vec())));
                }
            }
            _ => {}
        }
        // `query_returned_zero_rows`: a result with no rows, whatever the chart then draws. A cut result that kept none is the
        // truncation's to say.
        if let Some(query) = crate::query_id(chart_named(board, id)?)? {
            if run
                .datasets
                .get(query)
                .is_some_and(|dataset| dataset.rows.is_empty())
                && !run.truncations.contains_key(query)
            {
                found.push(crate::checks::zero_rows_warning(styles.public_id(id)?));
            }
        }
        // The engine runs its detectors in registry order: this one follows the zero-rows and unstacked-area warnings and precedes the null-y one.
        found.extend(crate::checks::wide_measure_label_collisions(
            styles.public_id(id)?,
            chart_named(board, id)?,
        ));
        // An error raised after the data detectors ran leaves the chart its data warnings.
        let detected = chart_refused
            || bound.family.as_ref().map_or_else(
                |failure| crate::checks::raised_after_detectors(&failure.diagnostic),
                |_| true,
            );
        // The last of the engine's data detectors, so it follows every other warning of the chart.
        if let (
            Chart::Line(LineChart { cartesian, .. })
            | Chart::Area(AreaChart { cartesian, .. })
            | Chart::Bar(BarChart { cartesian, .. })
            | Chart::Scatter(ScatterChart { cartesian, .. })
            | Chart::Heatmap(HeatmapChart { cartesian, .. }),
            Some(query),
        ) = (
            chart_named(board, id)?,
            crate::query_id(chart_named(board, id)?)?,
        ) {
            if detected && !run.chart_errors.contains_key(id) {
                found.extend(crate::checks::y_encoding_mostly_null(
                    styles.public_id(id)?,
                    cartesian,
                    &run.dataset(query, id)?.rows,
                ));
            }
        }
        crate::layer_axis::merge_cuts(&mut found);
        let (restated, data): (Vec<_>, Vec<_>) = found.into_iter().partition(|d| [codes::WARN_RESTATED_INFERRED.id, codes::WARN_RESTATED_FORMAT.id].contains(&d.code));
        diagnostics.extend(restated);
        // The detectors that read only the resolved chart run whatever the chart's render did.
        let resolved_only = [codes::WARN_BAR_CENTERED_NO_BASELINE.id, codes::WARN_DUAL_AXIS_COMPETING_SCALES.id];
        // The resolved-chart detectors report once per chart apart from the data ones, so a placement that failed first does not
        // take a later placement's data warnings.
        let (resolved, data): (Vec<_>, Vec<_>) = data.into_iter().partition(|d| resolved_only.contains(&d.code));
        if (detected || resolved_before_failing(&bound, run, id)) && resolved_warned.insert(id.clone()) {
            diagnostics.extend(resolved);
        }
        if detected && warned.insert(id.clone()) {
            diagnostics.extend(data);
        }
        // `palette_unsupported` reads the chart's style, not its rows, so a failed chart keeps it.
        if palette_warned.insert(id.clone()) {
            let placed = placement(board, styles, &at, chart_named(board, id)?)?;
            diagnostics.extend(crate::palette_warning::of(&placed, &at));
            diagnostics.extend(crate::visibility::of(&placed, &at, &bound, &pin_colors));
            diagnostics.extend(crate::period_order::of(&placed, &bound)?);
        }
        // The engine decides a legend's width fallback at resolve, so a plot that fails at render, or draws no rows, still carries it.
        let held = match &bound.family {
            Err(failure) => crate::checks::raised_at_render(&failure.diagnostic),
            Ok(Family::Cartesian(bound::Cartesian::NoData { .. })) => true,
            Ok(_) => false,
        };
        if let Some(legend) = held.then(|| held_legend(board, styles, &at, id)).transpose()?.flatten() {
            held_legends.insert(at.clone(), legend);
        }
        charts.insert(at, bound);
    }
    // A chart in no drawn place (an inactive tab, a collapsed section) keeps the warnings about its data: the query ran whatever
    // the page shows.
    for id in styles.public_ids.keys() {
        let chart = chart_named(board, id)?;
        if drawn_ids.contains(id) {
            continue;
        }
        let Some(query) = crate::query_id(chart)? else {
            continue;
        };
        let (public, dataset) = (styles.public_id(id)?, run.datasets.get(query));
        let Some(dataset) = dataset else {
            continue;
        };
        if dataset.rows.is_empty() && !run.truncations.contains_key(query) {
            diagnostics.push(crate::checks::zero_rows_warning(public));
        }
        if let Chart::Line(LineChart { cartesian, .. })
        | Chart::Area(AreaChart { cartesian, .. })
        | Chart::Bar(BarChart { cartesian, .. })
        | Chart::Scatter(ScatterChart { cartesian, .. })
        | Chart::Heatmap(HeatmapChart { cartesian, .. }) = chart
        {
            diagnostics.extend(crate::checks::y_encoding_mostly_null(
                public,
                cartesian,
                &dataset.rows,
            ));
        }
        diagnostics.extend(crate::checks::temporal_single_point(public, chart, dataset));
    }
    diagnostics.extend(truncation_warnings(board, styles, run)?);
    diagnostics.extend(crate::category_colors::unseen_pin_warnings(board, styles, &scales)?);
    Ok(bound::Board::new(board, drawn, charts, diagnostics).map_err(internal)?.with_held_legends(held_legends))
}

/// `query_result_truncated`: one warning per chart (hidden ones included walks `board.charts`) whose own query a limit cut short, then one per cut query no chart reads.
fn truncation_warnings(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<Vec<Diagnostic>, Diagnostic> {
    let mut read = HashSet::new();
    let mut found = Vec::new();
    for (id, chart) in &board.body.charts {
        let Some(query) = crate::query_id(chart)? else { continue };
        read.insert(query);
        if let Some(cut) = crate::cut_of(chart, run)? {
            let public = styles
                .public_ids
                .iter()
                .find_map(|(chart_id, public)| (chart_id.as_str() == id).then_some(public.as_str()))
                .ok_or_else(|| diag::err_internal(format!("no public id for the chart {id}")))?;
            found.push(crate::checks::query_result_truncated(Some(public), cut));
        }
    }
    found.extend(run.truncations.iter().filter(|(query, _)| !read.contains(query)).map(|(_, cut)| crate::checks::query_result_truncated(None, cut)));
    Ok(found)
}

/// The authored legend of the plot placed at `at`, and whether it asked for direct labels, as its family's bind derives them: what
/// the engine's resolve decided about its width fallback, which neither an error at render nor a card of no rows erases. A
/// histogram never consults the width tier, and a family with no legend holds none.
pub fn held_legend(board: &Board, styles: &ChartStyles, at: &ItemId, id: &ChartId) -> Result<Option<(bound::AuthoredLegend, bool)>, Diagnostic> {
    let chart = chart_named(board, id)?;
    if !matches!(chart, Chart::Bar(_) | Chart::Funnel(_) | Chart::Line(_) | Chart::Area(_) | Chart::Scatter(_) | Chart::Heatmap(_)) {
        return Ok(None);
    }
    let derived = placement(board, styles, at, chart)?.derive()?;
    Ok(Some((bound::AuthoredLegend { style: derived.legend, visible: derived.key_visible, boxed: derived.legend_boxed }, derived.asked_endpoints)))
}

/// Whether `bind_chart`'s error fails its chart alone: [`refuses_the_chart`], or a code bar and line card as their own
/// chart error that another family raises where it binds.
pub fn fails_its_bind(error: &Diagnostic) -> bool {
    refuses_the_chart(error) || [codes::ERR_GEOSHAPE_LINK_PLACEHOLDER.id, codes::ERR_LABELS_ANCHOR_UNSUPPORTED.id, codes::ERR_LINK_CHANNEL_NOT_ENCODED.id].contains(&error.code)
}

/// Whether `error` fails its chart alone, as the engine's refusal does: the refusal, or a user error a family raises
/// where it once refused the chart.
pub fn refuses_the_chart(error: &Diagnostic) -> bool {
    [
        &codes::ERR_ENGINE_REFUSED,
        &codes::ERR_AXIS_SCALE_INVALID,
        &codes::ERR_CHART_SLOT_TOO_SMALL,
        &codes::ERR_CONDITIONAL_AXIS_LABEL_RULE,
        &codes::ERR_CONDITIONAL_RULE_INVALID,
        &codes::ERR_DATE_AXIS_VALUE_UNPARSED,
        &codes::ERR_GEO_OPTION_CONFLICT,
        &codes::ERR_GEOSHAPE_MAPPING_VALUE_NOT_TEXT,
        &codes::ERR_GEOSHAPE_SOURCE_MISSING,
        &codes::ERR_HEATMAP_PATTERN_COLOR_MISMATCH,
        &codes::ERR_LABELS_TEMPLATE_INVALID,
        &codes::ERR_LAYER_STYLE_INVALID,
        &codes::ERR_LINE_X_NOT_PLOTTABLE,
        &codes::ERR_LINK_PLACEHOLDER_UNKNOWN,
        &codes::ERR_MULTIPLES_DUAL_AXIS_LAYER,
        &codes::ERR_PALETTE_UNUSABLE,
        &codes::ERR_PIE_THETA_INVALID,
        &codes::ERR_POINT_MAP_COLOR_LIST,
        &codes::ERR_RIBBON_LABEL_MULTILINE,
        &codes::ERR_SCALE_PALETTE_UNRESOLVED,
        &codes::ERR_TABLE_SHAPE_INVALID,
        &codes::ERR_TABLE_SPARK_CELL_NOT_NUMBERS,
    ]
    .iter()
    .any(|code| error.code == code.id)
}

/// Whether `error` is what filling a chart's text raises: a coded text or jinja error.
fn raised_filling_text(error: &Diagnostic) -> bool {
    error.code.starts_with("ERR-TEXT-") || error.code == codes::ERR_JINJA_ERROR.id
}

fn refused(styles: &ChartStyles, id: &ChartId, refusal: Diagnostic) -> Result<bound::Chart, Diagnostic> {
    Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(refusal_failure(styles, id, refusal)?) })
}

/// The failure of the chart `id` the engine refused: the refusal, named by the chart and its authored path.
pub fn refusal_failure(styles: &ChartStyles, id: &ChartId, refusal: Diagnostic) -> Result<Failure, Diagnostic> {
    let diagnostic = naming(styles, id, refusal)?.with_sink_param("source_path", serde_json::json!(format!("charts.{id}")));
    Ok(Failure { chart: id.clone(), diagnostic, table: None })
}

/// The refusal of the chart `id`, naming it by its public id as the engine's error names the chart.
pub fn naming(styles: &ChartStyles, id: &ChartId, refusal: Diagnostic) -> Result<Diagnostic, Diagnostic> {
    Ok(refusal.with_sink_param("chart_id", styles.public_id(id)?.into()))
}

/// The authored title a failed chart draws above its card, and the refusal (here, so it is the chart's) of one whose face is not walked.
fn failed_title(board: &Board, styles: &ChartStyles, at: &ItemId, id: &ChartId, run: &RunResult) -> Result<Option<String>, Diagnostic> {
    let chart = chart_named(board, id)?;
    let title = crate::failed::title(&styles.context, id, chart, run)?;
    if title.is_some() {
        let placed = placement(board, styles, at, chart)?;
        crate::failed::title_style(chart, placed.own, placed.scope(), placed.public_id)?;
    }
    Ok(title)
}

#[derive(Default)]
struct State {
    /// The chunks each `visible:` condition rendered, by the item it sits on.
    conditions: BTreeMap<ItemId, Vec<usize>>,
    hidden: BTreeSet<ItemId>,
    active_tab: BTreeMap<BoardId, usize>,
    details_open: BTreeMap<BoardId, bool>,
}

fn fact<'a, T>(facts: &'a BTreeMap<ItemId, T>, at: &ItemId, what: &str) -> Result<&'a T, Diagnostic> {
    facts.get(at).ok_or_else(|| diag::err_internal(format!("no {what} facts for the board at {at}")))
}

/// `is_details_expanded`: the live variable's `str(value).lower() == "true"`, else the authored default.
fn details_open(facts: &DetailsFacts, run: &RunResult) -> bool {
    match run.variables.get(&facts.variable) {
        None => facts.expanded,
        Some(VariableValue::One(Atom::Bool(open))) => *open,
        Some(VariableValue::One(Atom::Text(text))) => text.eq_ignore_ascii_case("true"),
        Some(_) => false,
    }
}

/// `resolve_active_tab_index` over what the plan accepted (`engine::plan::open_tabs`), and which tabs of `tabs` draw:
/// an unset value, `false` or `""` is no override, else the value names the open tab by slug, a value that is not
/// text or a date by its JSON text; the open tab is the one named, else the first drawn tab, and none when no tab draws.
/// The value is runtime input, so a slug naming no tab, or a hidden tab other than the first, is an error.
fn tab_states(tabs: &IndexMap<String, NestedBoard>, facts: &TabsFacts, styles: &ChartStyles, run: &RunResult) -> Result<(Vec<bool>, Option<usize>), Diagnostic> {
    let shown = tabs.values().map(|tab| drawn(tab.visible.as_ref(), styles, run)).collect::<Result<Vec<_>, _>>()?;
    let selected = match run.variables.get(&facts.variable) {
        None | Some(VariableValue::Unset | VariableValue::One(Atom::Bool(false))) => 0,
        Some(VariableValue::One(Atom::Text(slug))) if slug.is_empty() => 0,
        Some(value) => {
            let slug = match value {
                VariableValue::One(Atom::Text(slug) | Atom::Date(slug)) => slug.clone(),
                other => other.plain().map_err(diag::err_internal)?.to_string(),
            };
            facts
                .slugs
                .iter()
                .position(|known| *known == slug)
                .ok_or_else(|| diag::err_tab_unknown(facts.variable.as_str(), slug.as_str(), serde_json::json!(facts.slugs)))?
        }
    };
    let selected = selected.min(shown.len().saturating_sub(1));
    let kept: Vec<&String> = facts.slugs.iter().zip(&shown).filter(|(_, drawn)| **drawn).map(|(slug, _)| slug).collect();
    if shown.get(selected) == Some(&false) && selected != 0 && !kept.is_empty() {
        return Err(diag::err_tab_unknown(facts.variable.as_str(), facts.slugs[selected].as_str(), serde_json::json!(kept)));
    }
    let open = if shown.get(selected) == Some(&true) { Some(selected) } else { shown.iter().position(|drawn| *drawn) };
    Ok((shown, open))
}

/// The open tab of the tabs layout `layout` of `owner` at `at`, and of each tabs layout written in the pane that is open,
/// recorded by the id of what arranges it (`BoardId::pane` for a pane). A tab that does not draw goes into `hidden`
/// when the caller keeps one. An open tab that carries `details` records whether its section is open in `details`, and
/// a collapsed one is not entered.
fn record_open_tabs(layout: &Layout, owner: &BoardId, at: &ItemId, styles: &ChartStyles, run: &RunResult, (active, details): (&mut BTreeMap<BoardId, usize>, &mut BTreeMap<BoardId, bool>), mut hidden: Option<&mut BTreeSet<ItemId>>) -> Result<(), Diagnostic> {
    let Layout::Tabs(tabs) = layout else { return Ok(()) };
    let (shown, open) = tab_states(tabs, fact(&styles.tabs, at, "tabs")?, styles, run)?;
    if let Some(hidden) = hidden.as_deref_mut() {
        hidden.extend(shown.iter().enumerate().filter(|(_, drawn)| !**drawn).map(|(index, _)| at.key("tabs").index(index)));
    }
    let Some(open) = open else { return Ok(()) };
    active.insert(owner.clone(), open);
    let pane = &tabs[open].body;
    let pane_at = at.key("tabs").index(open);
    if pane.details.is_some() {
        let expanded = details_open(fact(&styles.details, &pane_at, "details")?, run);
        details.insert(pane.id.clone(), expanded);
        if !expanded {
            return Ok(());
        }
    }
    record_open_tabs(&pane.layout, &owner.pane(open), &pane_at, styles, run, (active, details), hidden)
}

/// Whether the tab panes `pane` down from `layout` pass through a tab whose details section is collapsed in `details`.
fn in_collapsed_pane(layout: &Layout, pane: &[usize], details: &BTreeMap<BoardId, bool>) -> bool {
    let mut layout = layout;
    for &tab in pane {
        let Layout::Tabs(tabs) = layout else { return false };
        let body = &tabs[tab].body;
        if details.get(&body.id) == Some(&false) {
            return true;
        }
        layout = &body.layout;
    }
    false
}

/// Whether `item` sits inside one of the hidden tabs `hidden` records.
fn in_hidden_tab(hidden: &BTreeSet<ItemId>, item: &ItemId) -> bool {
    hidden.iter().any(|tab| item.as_str().strip_prefix(tab.as_str()).is_some_and(|rest| rest.starts_with('.')))
}

/// `eval_literal_condition`: an expression with no `{{` is
/// wrapped in one, rendered over the variables and read through `coerce_bool`'s string arm.
pub(crate) fn expression_drawn(context: &crate::context::Context, expression: &str, surface: &str, run: &RunResult) -> Result<(bool, Vec<usize>), Diagnostic> {
    let source = if expression.contains("{{") { expression.to_string() } else { format!("{{{{ {expression} }}}}") };
    // The engine renders a condition strictly: a name no variable declares raises, where board text prints it empty.
    let info = template::parse(&source, template::environment::Kind::Text).map_err(|errors| {
        let message = errors.first().map_or_else(String::new, |e| e.message.clone());
        diag::err_jinja_error(format!("Template syntax error: {message}"))
    })?;
    if let Some(name) = info.variables.iter().find(|name| !run.variables.contains_key(*name)) {
        return Err(diag::err_unknown_variable(surface, expression, name.as_str()));
    }
    let text = crate::display_text::render_text_in(context, &source, &run.variables, &run.builtins, &IndexMap::new(), &Default::default(), &IndexMap::new())?;
    let held = match text.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" => true,
        "false" | "0" | "no" => false,
        _ => {
            return Err(Diagnostic::raised_by_resolve(format!(
                "ValueError: Cannot coerce {} to bool; expected true/false/1/0/yes/no",
                pyrepr::py_str_repr(&text)
            )))
        }
    };
    let chunks = crate::display_text::text_chunks(context, &source, &run.variables, &run.builtins, &IndexMap::new(), &Default::default(), &IndexMap::new())?;
    Ok((held, chunks))
}

/// Whether an item whose `visible:` is `visible` draws.
pub fn drawn(visible: Option<&Visible>, styles: &ChartStyles, run: &RunResult) -> Result<bool, Diagnostic> {
    drawn_charged(visible, styles, run).map(|(drawn, _)| drawn)
}

/// [`drawn`], with the chunks the condition's template rendered (none for a flag or a probe).
fn drawn_charged(visible: Option<&Visible>, styles: &ChartStyles, run: &RunResult) -> Result<(bool, Vec<usize>), Diagnostic> {
    match visible {
        None | Some(Visible::Flag(true)) => Ok((true, Vec::new())),
        Some(Visible::Flag(false)) => Ok((false, Vec::new())),
        Some(Visible::Expression(expression)) => expression_drawn(&styles.context, expression, "layout item visible", run),
        Some(Visible::Probe(probe)) => probe_drawn(probe, "layout item visible", styles, run).map(|drawn| (drawn, Vec::new())),
    }
}

/// `eval_bool_condition`'s probe arm: the query's one row,
/// its `column` read through `coerce_bool`. The engine raises a `ValueError` on any other shape,
/// which fails the board as `ERR-INTERNAL` with that text.
pub(crate) fn probe_drawn(probe: &SingleRowBoolProbe, surface: &str, styles: &ChartStyles, run: &RunResult) -> Result<bool, Diagnostic> {
    let (name, column) = (&probe.query, &probe.column);
    let query = styles
        .root_queries
        .get(name)
        .ok_or_else(|| diag::err_internal(format!("the plan reads the query {name}, which the board does not hold")))?;
    let dataset = run.datasets.get(query).ok_or_else(|| diag::err_engine_needs_data(query.to_string()))?;
    let failed = |message: String| Diagnostic::raised_by_resolve(format!("ValueError: {surface} query '{name}' {message}"));
    let row = match dataset.rows.as_slice() {
        [row] => row,
        [] => return Err(failed("returned no rows; expected exactly 1".to_string())),
        rows => return Err(failed(format!("returned {} rows; expected exactly 1", rows.len()))),
    };
    let cell = row.get(column).ok_or_else(|| failed(format!("has no column '{column}'; available: {:?}", row.keys().collect::<Vec<_>>())))?;
    match cell {
        serde_json::Value::Bool(drawn) => Ok(*drawn),
        serde_json::Value::Number(n) if n.as_f64() == Some(1.0) => Ok(true),
        serde_json::Value::Number(n) if n.as_f64() == Some(0.0) => Ok(false),
        serde_json::Value::String(text) => match text.trim().to_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(true),
            "false" | "0" | "no" => Ok(false),
            _ => Err(Diagnostic::raised_by_resolve(format!(
                "ValueError: Cannot coerce '{text}' to bool; expected true/false/1/0/yes/no"
            ))),
        },
        other => Err(Diagnostic::raised_by_resolve(format!(
            "ValueError: Cannot coerce {other} to bool; expected true/false/1/0/yes/no"
        ))),
    }
}

/// The chart placed as `key`, where it sits and which of its own drawn placements it is (0 for the
/// first): by public id, `id` for the first drawn placement of any chart bearing it and `id#2` for the
/// second, as a host's layout walk keys the charts it draws. Two inline charts in sibling boards can
/// share a public id, so `id#2` may be another chart's first placement. Only the items that place a
/// chart bearing that id are read for whether they draw, so a `visible:`, tab or details state
/// elsewhere on the board does not reach it.
pub fn placed_as(board: &Board, styles: &ChartStyles, run: &RunResult, key: &str) -> Result<(ItemId, ChartId, usize), Diagnostic> {
    let (public, nth) = match key.rsplit_once('#') {
        Some((public, n)) => (public, n.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| diag::err_internal(format!("the placement key {key} has no count")))?),
        None => (key, 1),
    };
    // Two inline charts in sibling boards can share a public id, so the nth placement is counted across every chart that bears it.
    let named: BTreeSet<&ChartId> = styles.public_ids.iter().filter(|(_, id)| id.as_str() == public).map(|(chart, _)| chart).collect();
    if named.is_empty() {
        return Err(diag::err_internal(format!("the board has no chart {public}")));
    }
    let unplaced = || diag::err_internal(format!("the board draws no chart placed as {key}"));
    let mut seen = Placements::default();
    let (at, chart) = nth_drawn(&board.body, &ItemId::root(), styles, run, &named, nth, &mut seen)?.ok_or_else(unplaced)?;
    let ordinal = seen.of[&chart] - 1;
    Ok((at, chart, ordinal))
}

/// Whether `body` or a board nested in it places any of `charts`, in any tab.
fn places(body: &BoardBody, at: &ItemId, charts: &BTreeSet<&ChartId>) -> bool {
    items(body, at).any(|placement| match placement.item {
        LayoutItem::Chart { id, .. } => charts.contains(id),
        LayoutItem::Board(nested) => places(&nested.body, &placement.id, charts),
    })
}

/// The drawn placements `nth_drawn` has passed: all of them, and each chart's own.
#[derive(Default)]
struct Placements {
    all: usize,
    of: BTreeMap<ChartId, usize>,
}

/// The `nth` drawn placement of any of `charts` under `body`, counting on from `seen`, and the chart
/// placed there: `hide`'s reading of details, tabs and `visible:`, made only where one is placed.
fn nth_drawn(body: &BoardBody, at: &ItemId, styles: &ChartStyles, run: &RunResult, charts: &BTreeSet<&ChartId>, nth: usize, seen: &mut Placements) -> Result<Option<(ItemId, ChartId)>, Diagnostic> {
    if !places(body, at, charts) {
        return Ok(None);
    }
    if body.details.is_some() && !details_open(fact(&styles.details, at, "details")?, run) {
        return Ok(None);
    }
    let (mut open, mut sections) = (BTreeMap::new(), BTreeMap::new());
    record_open_tabs(&body.layout, &body.id, at, styles, run, (&mut open, &mut sections), None)?;
    for placement in items(body, at) {
        if !bound::in_open_tab(&open, &body.id, &placement.pane) || in_collapsed_pane(&body.layout, &placement.pane, &sections) {
            continue;
        }
        match placement.item {
            LayoutItem::Chart { id, visible } if charts.contains(id) && drawn(visible.as_ref(), styles, run)? => {
                seen.all += 1;
                *seen.of.entry(id.clone()).or_default() += 1;
                if seen.all == nth {
                    return Ok(Some((placement.id, id.clone())));
                }
            }
            LayoutItem::Chart { .. } => {}
            LayoutItem::Board(nested) => {
                if places(&nested.body, &placement.id, charts) && drawn(nested.visible.as_ref(), styles, run)? {
                    if let Some(found) = nth_drawn(&nested.body, &placement.id, styles, run, charts, nth, seen)? {
                        return Ok(Some(found));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Every item under `body` whose `visible:` is false, the open tab of each tabs layout and the state
/// of each details board. A hidden board and a collapsed details board are not entered.
///
/// A board with no authored `width:` hugs every tab, and the engine measures a tabs layout without
/// data (`layout_intrinsic_width`): an item of a closed tab, or of a board inside one, is hidden when
/// its literal `visible:` is false, a probe counts as drawn, and no tab or section state is recorded
/// (`hugs`). An authored `width:` measures none of it.
fn hide(body: &BoardBody, at: &ItemId, closed: bool, hugs: bool, styles: &ChartStyles, run: &RunResult, state: &mut State) -> Result<(), Diagnostic> {
    if body.details.is_some() && !closed {
        let open = details_open(fact(&styles.details, at, "details")?, run);
        state.details_open.insert(body.id.clone(), open);
        if !open {
            return Ok(());
        }
    }
    if !closed {
        record_open_tabs(&body.layout, &body.id, at, styles, run, (&mut state.active_tab, &mut state.details_open), Some(&mut state.hidden))?;
    }
    for placement in items(body, at) {
        // A collapsed tab's items take no space, as a hidden tab's do.
        if in_hidden_tab(&state.hidden, &placement.id) || in_collapsed_pane(&body.layout, &placement.pane, &state.details_open) {
            state.hidden.insert(placement.id);
            continue;
        }
        let closed = closed || !bound::in_open_tab(&state.active_tab, &body.id, &placement.pane);
        if closed && !hugs {
            // An authored `width:` measures no closed tab: a tabs or details board there has no recorded
            // state, so it is left out as it always was, however deep.
            match placement.item {
                LayoutItem::Board(nested) if matches!(nested.body.layout, Layout::Tabs(_)) || nested.body.details.is_some() => {
                    state.hidden.insert(placement.id);
                }
                LayoutItem::Board(nested) => hide(&nested.body, &placement.id, closed, hugs, styles, run, state)?,
                LayoutItem::Chart { .. } => {}
            }
            continue;
        }
        let visible = match placement.item {
            LayoutItem::Board(nested) => nested.visible.as_ref(),
            LayoutItem::Chart { visible, .. } => visible.as_ref(),
        };
        let shown = match visible {
            Some(Visible::Probe(_)) if closed => true,
            visible => {
                let (shown, chunks) = drawn_charged(visible, styles, run)?;
                state.conditions.insert(placement.id.clone(), chunks);
                shown
            }
        };
        if !shown {
            state.hidden.insert(placement.id);
        } else if let LayoutItem::Board(nested) = placement.item {
            hide(&nested.body, &placement.id, closed, hugs, styles, run, state)?;
        }
    }
    Ok(())
}

pub(crate) fn chart_named<'a>(board: &'a Board, id: &ChartId) -> Result<&'a Chart, Diagnostic> {
    board.body.charts.get(id.as_str()).ok_or_else(|| {
        diag::err_unknown_chart(id.as_str(), board.body.charts.keys().map(String::as_str).collect::<Vec<_>>())
    })
}

/// Binds the chart `id` placed at `at` on `board` to `run`: its error card when its query failed, else
/// what its family binds. `scales` is the board-wide category color plan ([`crate::plan_colors_ranked`]),
/// from which a chart's `color:` series take their paint.
pub fn bind_chart(board: &Board,
    styles: &ChartStyles,
    at: &ItemId,
    id: &ChartId,
    run: &RunResult,
    scales: &[CategoryColorScale],
) -> Result<bound::Chart, Diagnostic> {
    let chart = chart_named(board, id)?;
    // A chart over weekly rows binds, and lays out, under the week start its rows take (`bind::weekly`).
    // A chart whose query failed has no rows to read, and draws its own error card (`bind_chart_in`).
    let rows_week = if run.chart_errors.contains_key(id) { None } else { crate::weekly::chart_week_start(&styles.context, chart, id, run)? };
    let context = styles.context.with_week_start(rows_week.unwrap_or(styles.context.week_start));
    bind_chart_in(board, styles, &context, at, id, run, scales)
}

/// The resolve errors the engine stamps with the chart they fail.
fn is_stamped_resolve_error(error: &Diagnostic) -> bool {
    [&codes::ERR_FORMAT_AFFIX_NOMINAL_AXIS_UNSUPPORTED, &codes::ERR_FORMAT_NATIVE_IN_CHART_SLOT].iter().any(|code| error.code == code.id)
}

fn bind_chart_in(
    board: &Board,
    styles: &ChartStyles,
    context: &Context,
    at: &ItemId,
    id: &ChartId,
    run: &RunResult,
    scales: &[CategoryColorScale],
) -> Result<bound::Chart, Diagnostic> {
    let chart = chart_named(board, id)?;
    if let Some(error) = run.chart_errors.get(id) {
        let family = Err(Failure { chart: id.clone(), diagnostic: error.clone(), table: None });
        return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
    }
    if crate::positional::cartesian(chart).is_some() {
        let public = styles.public_id(id)?;
        match crate::positional::bound(chart, styles.own_at(at)?, id, public, run) {
            Ok(Some(_)) => {}
            Ok(None) => {
                let fields = crate::positional::cartesian(chart).ok_or_else(|| diag::err_internal("a cartesian chart has its fields"))?;
                let placed = placement_in(board, styles, context, at, chart)?;
                let title = placed.chart_text(context, id, fields.shared.title.as_ref(), run)?;
                let subtitle = placed.chart_text(context, id, fields.shared.subtitle.as_ref(), run)?;
                return Ok(families::cartesian::no_data(placed.derive()?, public, run, title, subtitle));
            }
            Err(diagnostic) if diagnostic.code == codes::ERR_ENGINE_NEEDS_DATA.id => return Err(diagnostic),
            Err(diagnostic) => {
                let family = Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", serde_json::json!(public)), table: None });
                return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
            }
        }
    }
    if let Chart::Scatter(scatter) = chart {
        let public = styles.public_id(id)?;
        let query = crate::query_id(chart)?.ok_or_else(|| diag::err_internal("a scatter reaches bind with its query"))?;
        let dataset = run.dataset(query, id)?;
        if let Some(diagnostic) = crate::checks::scatter_invalid(public, scatter, &dataset.schema, &dataset.rows)? {
            let family = Err(Failure { chart: id.clone(), diagnostic, table: None });
            return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
        }
    }
    let bound = match chart {
        Chart::Bar(bar) | Chart::Funnel(bar) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::bar::bind(id, bar, board, run, &placed, scales)
        }
        Chart::Line(line) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::line::bind(id, line, board, run, &placed, scales)
        }
        Chart::Area(area) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::area::bind(id, area, board, run, &placed, scales)
        }
        Chart::Histogram(histogram) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::histogram::bind(id, histogram, board, run, &placed)
        }
        Chart::Heatmap(heatmap) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::heatmap::bind(id, heatmap, board, run, &placed, scales)
        }
        Chart::Scatter(scatter) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::scatter::bind(id, scatter, board, run, &placed, scales, true)
        }
        Chart::Pie(pie) | Chart::Donut(pie) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            let family = bind_pie(id, pie, matches!(chart, Chart::Donut(_)), board, run, &placed, scales)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Chart::Geoshape(geoshape) | Chart::Map(geoshape) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            bind_geoshape(id, geoshape, board, run, &placed, scales).map(|family| bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Chart::PointMap(point_map) | Chart::BubbleMap(point_map) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            let family = crate::point_map::bind_point_map(id, point_map, board, run, &placed, scales)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Chart::Kpi(kpi) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family: bind_kpi(id, kpi, &placed, board, styles, run)? })
        }
        Chart::Table(table) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            let aliases = crate::formats::aliases(&placed.scope().formats);
            let fill = |text: &Option<board_model::facet::DisplayText>| crate::display_text::filled_chart_text(context, id, text.as_ref().map(|text| text.as_str()), styles, run, &aliases);
            let (title, subtitle) = (fill(&table.shared.title)?, fill(&table.shared.subtitle)?);
            Ok(bound::Chart { title, subtitle, frame: None, family: bind_table_chart(id, table, &placed, board, run)? })
        }
        Chart::SparkBar(spark) => Ok(bound::Chart { title: None, subtitle: None, frame: None, family: families::spark_bar::bind(context, id, spark, &styles.at(at)?.charts.spark_bar, run)? }),
        Chart::Callout(callout) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family: bind_callout(id, callout, &placed, styles, run)? })
        }
        Chart::Custom(custom) => {
            let placed = placement_in(board, styles, context, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            crate::custom::bind_custom(id, custom, &placed, board, styles, run, scales)
        }
    };
    match bound {
        // A cell its column's declared type does not hold, a heatmap color with no number to span
        // (`color_scale::gradient_ladder`), or a full bar overlap or a positive one off two series
        // (`families::bar::column_steps`) is that chart's error card.
        Err(error)
            if [&codes::ERR_CHART_CELL_TYPE_MISMATCH, &codes::ERR_HEATMAP_COLOR_NO_VALUES, &codes::ERR_BAR_OVERLAP_FULL_NON_UNIQUE_COLOR, &codes::ERR_BAR_OVERLAP_SERIES_COUNT, &codes::ERR_CUSTOM_FIELDS, &codes::ERR_PERCENT_RANGE, &codes::ERR_TICKS_INTERVAL_MEASURE_AXIS, &codes::ERR_ANNOTATION_INVALID]
                .iter()
                .any(|code| error.code == code.id)
                || error.is_raised_by_resolve()
                || crate::layer_checks::is_resolve_error(&error) =>
        {
            let family = Err(Failure { chart: id.clone(), diagnostic: error.with_sink_param("chart_id", serde_json::json!(id.as_str())), table: None });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        // Two rows of one plotted key (`checks::duplicate_rows`) or an x axis the engine cannot build
        // (`x_errors::check`) is the chart's error card at its authored path.
        Err(error) if crate::checks::raised_at_render(&error) => {
            let diagnostic = error.with_sink_param("chart_id", serde_json::json!(id.as_str())).with_sink_param("source_path", serde_json::json!(format!("charts.{id}")));
            let family = Err(Failure { chart: id.clone(), diagnostic, table: None });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        // An axis scale its chart cannot draw, an affixed label format on a text axis or a native formatter
        // in a chart's format slot (`resolve_format_parts`) is the engine's compile error, shown as that chart's error card.
        Err(error) if is_stamped_resolve_error(&error) => {
            // The engine stamps these two errors with their chart.
            let family = Err(Failure { chart: id.clone(), diagnostic: error.with_sink_param("chart_id", serde_json::json!(id.as_str())), table: None });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Err(error) if crate::plot::domain::is_scale_error(&error) || crate::mirror::is_resolve_error(&error) => {
            let family = Err(Failure { chart: id.clone(), diagnostic: error, table: None });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        other => other,
    }
}

/// `chart` as placed at `at`: the bodies that scope it, its folded style, its rhythm slot and the
/// name errors give it.
pub fn placement<'a>(board: &'a Board, styles: &'a ChartStyles, at: &ItemId, chart: &'a Chart) -> Result<Placed<'a>, Diagnostic> {
    placement_in(board, styles, &styles.context, at, chart)
}

/// [`placement`] under `context`: a chart over weekly rows binds under the week start its rows take.
pub fn placement_in<'a>(board: &'a Board, styles: &'a ChartStyles, context: &'a Context, at: &ItemId, chart: &'a Chart) -> Result<Placed<'a>, Diagnostic> {
    let mut chain = Vec::new();
    let mut id = None;
    if !placing(&board.body, &ItemId::root(), at, &mut chain, &mut id) {
        return Err(diag::err_internal(format!("no chart is placed at {at}")));
    }
    let id = id.ok_or_else(|| diag::err_internal(format!("the chart placed at {at} has no id")))?;
    let style = styles.at(at)?;
    Ok(Placed {
        chart,
        chain,
        style,
        own: styles.own_at(at)?,
        scope: styles.scope_at(at)?,
        rhythm_slot: styles.rhythm.get(at).copied(),
        asks_labels: styles.asks_labels.contains(at),
        asks_totals: styles.asks_totals.contains(at),
        inks_labels: styles.inks_labels.contains(at),
        authored_looks: styles.authored_looks.get(at).map_or(&[], Vec::as_slice),
        board_layer_labels: styles.board_layer_labels.get(at).map_or(&[], Vec::as_slice),
        public_id: styles.public_id(id)?,
        styles,
        context,
    })
}

/// Fills `chain` with the bodies from `body` (at `here`) down to the one whose own layout places
/// the chart at `at`, whose style the chart draws with, and `id` with the chart's id; false when
/// none does.
fn placing<'a>(body: &'a BoardBody, here: &ItemId, at: &ItemId, chain: &mut Vec<&'a BoardBody>, id: &mut Option<&'a ChartId>) -> bool {
    chain.push(body);
    let found = items(body, here).any(|placement| match placement.item {
        LayoutItem::Chart { id: chart, .. } => {
            let here = placement.id == *at;
            if here {
                *id = Some(chart);
            }
            here
        }
        LayoutItem::Board(nested) => placing(&nested.body, &placement.id, at, chain, id),
    });
    if !found {
        chain.pop();
    }
    found
}

/// The family a chart resolves to: a funnel is a bar, a donut a pie, and the map spellings their long names.
pub fn resolved_family(family: &str) -> &str {
    match family {
        "funnel" => "bar",
        "donut" => "pie",
        "map" => "geoshape",
        "bubble_map" => "point_map",
        other => other,
    }
}

pub fn family(chart: &Chart) -> &'static str {
    match chart {
        Chart::Scatter(_) => "scatter",
        Chart::Bar(_) => "bar",
        Chart::Histogram(_) => "histogram",
        Chart::Funnel(_) => "funnel",
        Chart::Line(_) => "line",
        Chart::Area(_) => "area",
        Chart::Callout(_) => "callout",
        Chart::Heatmap(_) => "heatmap",
        Chart::Kpi(_) => "kpi",
        Chart::Pie(_) => "pie",
        Chart::Donut(_) => "donut",
        Chart::SparkBar(_) => "spark_bar",
        Chart::Table(_) => "table",
        Chart::Geoshape(_) => "geoshape",
        Chart::Map(_) => "map",
        Chart::PointMap(_) => "point_map",
        Chart::BubbleMap(_) => "bubble_map",
        Chart::Custom(_) => "custom",
    }
}

/// The query `id` names in `Board.queries`: held under its printed id when it comes from another file, else under its name.
pub fn declared_query<'a>(board: &'a Board, id: &QueryId) -> Option<&'a Query> {
    board.body.queries.get(&id.to_string()).or_else(|| board.body.queries.get(id.name().as_str()))
}

fn axis_x_facts(placed: &Placed<'_>, chart: &Chart) -> Result<Option<AxisXFacts>, Diagnostic> {
    use crate::column_kind::ChannelType;
    use crate::style::axis::{AxisLadder, AxisName, TicksShown};
    let channel = match chart {
        Chart::Bar(_) | Chart::Histogram(_) | Chart::Funnel(_) => ChannelType::Nominal,
        Chart::Line(_) | Chart::Area(_) => ChannelType::Temporal,
        Chart::Scatter(_) => ChannelType::Quantitative,
        _ => return Ok(None),
    };
    let tiers = crate::style::Tiers::of(
        chart,
        placed.own,
        &crate::families::cartesian::total_style(placed)?.charts,
    )?;
    let ladder = AxisLadder::new(AxisName::X, channel, &tiers, None, false)?;
    Ok(Some(AxisXFacts {
        time_unit: ladder.time_unit(),
        r#type: ladder.x_type(),
        continuous_scale: ladder.continuous_scale(),
        ticks_visible: ladder.ticks_shown().and_then(|shown| match shown {
            TicksShown::Yes => Some(true),
            TicksShown::No => Some(false),
            TicksShown::Auto => None,
        }),
    }))
}

fn orientation_facts(
    placed: &Placed<'_>,
    chart: &Chart,
) -> Result<Option<&'static str>, Diagnostic> {
    use board_model::style::bar::Orientation;
    let Chart::Bar(bar) = chart else {
        return Ok(None);
    };
    match &bar.style.orientation {
        Some(Engine::Value(Orientation::Vertical)) => return Ok(Some("vertical")),
        Some(Engine::Value(Orientation::Horizontal)) => return Ok(Some("horizontal")),
        Some(Engine::Rule(_)) | None => {}
    }
    let tiers = crate::style::Tiers::of(
        chart,
        placed.own,
        &crate::families::cartesian::total_style(placed)?.charts,
    )?;
    let ladder = crate::style::axis::AxisLadder::new(
        crate::style::axis::AxisName::X,
        crate::column_kind::ChannelType::Nominal,
        &tiers,
        None,
        false,
    )?;
    if !bar.layers.is_empty() || ladder.time_unit_set() {
        return Ok(Some("vertical"));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unparsable `visible:` is the engine's ERR-JINJA-ERROR with one `message` param; only the parser's wording
    /// (minijinja's, not Jinja2's) differs.
    #[test]
    fn an_unparsable_visible_expression_is_a_jinja_error() {
    let context = &crate::context::Context::default();
        let run = crate::fixtures::run_result(IndexMap::new());
        for expression in ["{{ x == }}", "x ==", "{{ x }"] {
            let error = expression_drawn(context, expression, "layout item visible", &run).expect_err(expression);
            assert_eq!(error.code, "ERR-JINJA-ERROR", "{expression}");
            assert_eq!(error.params.keys().copied().collect::<Vec<_>>(), ["message"], "{expression}");
            let message = error.params["message"].as_str().expect("a string message");
            assert!(message.starts_with("Template syntax error: "), "{message}");
        }
    }
}
