//! The bind entry over board-model (spec § 5.1): the drawn set, then each drawn chart.
//!
//! `bind(&Board, &ChartStyles, &RunResult)` is the spine entry. `bind_chart` binds one chart
//! at one placement: its error card, else its family's bind under `families/`, in the total
//! style of the body that places it. `placement` builds the `Placed` the family's `bind`
//! derives from, after its own refusals. `placed_as` finds one chart's placement by the key a
//! host's layout walk gives it, reading only the items that place a chart bearing that public id.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use board_model::board::{items, Board, BoardBody, Layout, LayoutItem, NestedBoard, SingleRowBoolProbe, Visible};
use board_model::chart::{AreaChart, BarChart, Chart, Columns, LineChart};
use board_model::ids::{BoardId, ChartId, ItemId, QueryId};
use board_model::query::Query;
use board_model::variable_value::{Atom, VariableValue};
use board_model::style::style::Style;
use diagnostic::{codes, diag, Diagnostic};
use model_core::Resolved;
use indexmap::IndexMap;

use crate::callout::bind_callout;
use crate::category_colors::CategoryColorScale;
use crate::derived::{Placed, StylePatch};
use crate::families;
use crate::kpi::bind_kpi;
use crate::geoshape::bind_geoshape;
use crate::pie::bind_pie;
use crate::table::bind_table_chart;
use crate::bound::{self, DrawnSet, Failure, Family};
use crate::run::RunResult;

/// The styles normalize resolved for each placement of a chart, keyed by position as
/// [`bound::Board::charts`] and the engine's slots are.
///
/// `placed` is a placement's chart style folded over the scope it sits in (`CompiledBoard.placed`):
/// a total, so a consumer that wants the chart's whole family style reads it (a KPI's faces, a
/// callout's style). It is not a specificity tier: a family's `axis_quantitative.X` is folded in
/// at the chart's family slot, so a walk that read it as a tier would rank it above the chart's
/// own `axis.X`, which production ranks above it. A cartesian walk reads the placing scope's
/// style per tier; the chart's own tier alone is `own`.
#[derive(Debug, Default, Clone)]
pub struct ChartStyles {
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
    /// Each chart's `Chart.id` (`Structure.index.public_ids`): the name production writes in its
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
    /// its tokens resolved, empty for a chart that authored none. Production reads a chart's fill
    /// from it alone, never from the family or board tier that `placed` folds in.
    pub own: BTreeMap<ItemId, StylePatch>,
    /// The `color.categorical.palette` each placement's chart authors before the cascade bakes it to stops: `Some(name)` for a
    /// palette name, `None` for a color list. A placement that authors none has no entry. The cascade drops a name, and
    /// `WARN-PALETTE-UNSUPPORTED` reads it.
    pub own_palette_names: BTreeMap<ItemId, Option<String>>,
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

    /// The id production names the chart `id` by (`Chart.id`); an inline chart's is not its position.
    pub fn public_id(&self, id: &ChartId) -> Result<&str, Diagnostic> {
        self.public_ids.get(id).map(String::as_str).ok_or_else(|| diag::err_internal(format!("no public id for the chart {id}")))
    }
}

/// What `run` draws of `board`: its hidden items, each tabs layout's open pane and each details
/// section's state, decided once for every stage that reads them.
pub fn drawn_set(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<DrawnSet, Diagnostic> {
    decided(board, styles, run).map(|(drawn, _)| drawn)
}

fn decided(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<(DrawnSet, usize), Diagnostic> {
    let mut state = State::default();
    hide(&board.body, &ItemId::root(), false, board.width.is_none(), styles, run, &mut state)?;
    Ok((DrawnSet::new(state.hidden, state.active_tab, state.details_open), state.condition_bytes))
}

/// Whether production had resolved the chart before it failed: it failed at render, or its query failed.
fn resolved_before_failing(bound: &bound::Chart, run: &RunResult, id: &ChartId) -> bool {
    bound.family.as_ref().err().is_some_and(|failure| crate::checks::raised_at_render(&failure.diagnostic)) || run.chart_errors.contains_key(id)
}

/// Binds a normalized board to one run of its queries. A chart that fails becomes its
/// error card; only a board-level error is an `Err`.
pub fn bind(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<bound::Board, Diagnostic> {
    let board = &*crate::positional::rewrite(board, styles, run)?;
    let styles = &*crate::positional::reslot(board, styles)?;
    // The conditions are decided again by each stage that reads the drawn set; the budget is charged here, once.
    let (drawn, condition_bytes) = decided(board, styles, run)?;
    run.env.charge_rendered(condition_bytes)?;
    let seeded = crate::category_colors::linked_options(board, styles, run)?;
    let scales = crate::plan_colors_ranked(board, |query| run.datasets.get(query), |query| run.default_datasets.get(query), &seeded)?;
    let internal = |invalid| diag::err_internal(format!("bound board is invalid: {invalid:?}"));
    let mut charts = IndexMap::new();
    let mut diagnostics = Vec::new();
    // Production's render detectors walk the board's charts, so a chart reports its data warnings once, from the first
    // placement that binds. A restated style key is judged per placement against the style in force there, as compile's
    // `tree_restated` walks the layout's items.
    let mut warned = BTreeSet::new();
    let mut resolved_warned = BTreeSet::new();
    let mut palette_warned = BTreeSet::new();
    let mut held_legends = IndexMap::new();
    let placed = drawn.charts(board);
    for (at, id) in placed {
        // A chart the engine refuses to draw is that chart's failure, as production's error card
        // is: the rest of the board still binds.
        let (mut bound, engine_refused) = match bind_chart(board, styles, &at, id, run, &scales) {
            Err(refusal) if refusal.code == codes::ERR_ENGINE_REFUSED.id => (refused(styles, id, refusal)?, true),
            bound => (bound?, false),
        };
        let mut found = Vec::new();
        if bound.family.is_ok() {
            let chart = chart_named(board, id)?;
            let dataset = crate::query_id(chart)?.map(|query| run.dataset(query, id)).transpose()?;
            found.extend(crate::checks::of(styles.public_id(id)?, chart, dataset));
        } else {
            // A chart production had resolved (it failed at render, or its query failed) still has the detectors that read only the
            // resolved chart; one that failed to resolve never enters the board spec they walk.
            if resolved_before_failing(&bound, run, id) {
                let chart = chart_named(board, id)?;
                found.extend(crate::checks::centered_no_baseline(styles.public_id(id)?, chart));
                // A horizontal bar's own-axis layer states its pins below, with the rows it ran over.
                if !matches!(&bound.family, Err(failure) if failure.diagnostic.code == codes::ERR_LAYER_AXIS_POSITION_ORIENTATION.id) {
                    found.extend(crate::checks::dual_axis_competing_scales(styles.public_id(id)?, chart));
                }
            }
            // A failed chart draws its authored title above the card (`_render_stage_title`), the
            // one the engine refuses to draw included. A title it cannot draw is that chart's
            // refusal as well, unless the chart is already refused: that refusal stands.
            // A layer's own axis on a horizontal bar is the chart's error, yet production's detectors read the authored layers and the rows
            // the chart ran over, so they still warn of what the pins say.
            if matches!(&bound.family, Err(failure) if failure.diagnostic.code == codes::ERR_LAYER_AXIS_POSITION_ORIENTATION.id) {
                let chart = chart_named(board, id)?;
                found.extend(crate::checks::dual_axis_competing_scales(styles.public_id(id)?, chart));
                if let (Chart::Bar(bar), Some(query)) = (chart, crate::query_id(chart)?) {
                    found.extend(crate::layer_axis::outside_domain_of_rows(id, styles.public_id(id)?, &crate::layers::drawn_layers(&bar.layers), run.dataset(query, id)?, run)?);
                }
            }
            match failed_title(board, styles, &at, id, run) {
                Ok(title) => bound.title = title,
                Err(refusal) if refusal.code == codes::ERR_ENGINE_REFUSED.id && !engine_refused => bound = refused(styles, id, refusal)?,
                Err(refusal) if refusal.code == codes::ERR_ENGINE_REFUSED.id => {}
                Err(other) => return Err(other),
            }
        }
        // Production says a query returned no rows only for a chart that reads one
        // (`query_returned_zero_rows.py` walks `chart_results`, which a chart with no query never enters).
        let reads_query = crate::query_id(chart_named(board, id)?)?.is_some();
        match &bound.family {
            Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) => found.extend_from_slice(plot.diagnostics()),
            Ok(Family::Heatmap(heatmap)) => found.extend_from_slice(&heatmap.diagnostics),
            Ok(Family::Table(table)) if reads_query && table.empty.is_some() => found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?)),
            Ok(Family::Pie(pie)) if reads_query && pie.empty.is_some() => found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?)),
            Ok(Family::Pie(pie)) => {
                if let Some(excess) = &pie.excess_categories {
                    found.push(diag::warn_too_many_color_categories(styles.public_id(id)?, excess.field.as_str(), excess.count, excess.max_categories));
                }
                if let Some(dominant) = &pie.dominant {
                    found.push(diag::warn_pie_dominant_segment(styles.public_id(id)?, dominant.field.as_str(), dominant.share));
                }
            }
            Ok(Family::Cartesian(bound::Cartesian::NoData { .. })) => {
                // Production says so of an empty result, not of rows that hold no value, and a wide chart's label collision
                // is known from its `y:` alone (`wide_measure_label_collision.detect`).
                let no_rows = crate::query_id(chart_named(board, id)?)?.map(|query| run.dataset(query, id)).transpose()?.is_some_and(|dataset| dataset.rows.is_empty());
                if reads_query && no_rows {
                    found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?));
                }
                if let Chart::Line(LineChart { cartesian, .. }) | Chart::Area(AreaChart { cartesian, .. }) | Chart::Bar(BarChart { cartesian, .. }) = chart_named(board, id)? {
                    if let Some(Columns::Many(measures)) = &cartesian.y {
                        let measures: Vec<String> = measures.iter().map(|measure| measure.as_str().to_string()).collect();
                        let field_labels = cartesian.labels.field_labels.clone().into_iter().collect();
                        let wide = crate::plot::wide::WideY { chart: styles.public_id(id)?, measures: &measures, field_labels: &field_labels, dimension: None };
                        found.extend(wide.warnings(&wide.check()?));
                    }
                }
            }
            Ok(Family::SparkBar(spark)) if reads_query && spark.rows.is_empty() && spark.more == 0 => found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?)),
            // A map over no rows draws its base map and still says its query returned none.
            Ok(Family::Geoshape(geoshape)) => {
                found.extend(geoshape.choropleth.as_ref().and_then(|choropleth| choropleth.unresolved.clone()));
                let no_rows = crate::query_id(chart_named(board, id)?)?.map(|query| run.dataset(query, id)).transpose()?.is_some_and(|dataset| dataset.rows.is_empty());
                if no_rows {
                    found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?));
                }
            }
            // A map over no rows draws what it can and still says its query returned none.
            Ok(Family::PointMap(point_map)) => {
                found.extend(point_map.diagnostics.iter().cloned());
                if let Some(excess) = &point_map.excess_categories {
                    found.push(diag::warn_too_many_color_categories(styles.public_id(id)?, excess.field.as_str(), excess.count, excess.max_categories));
                }
                let no_rows = crate::query_id(chart_named(board, id)?)?.map(|query| run.dataset(query, id)).transpose()?.is_some_and(|dataset| dataset.rows.is_empty());
                if no_rows {
                    found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?));
                }
            }
            Ok(Family::Kpi(kpi)) => {
                // A KPI over no rows draws its empty state and still says its query returned none.
                let no_rows = crate::query_id(chart_named(board, id)?)?.map(|query| run.dataset(query, id)).transpose()?.is_some_and(|dataset| dataset.rows.is_empty());
                if no_rows {
                    found.push(diag::warn_query_returned_zero_rows(styles.public_id(id)?));
                }
                if let Some((field, problem)) = &kpi.hinge_mismatch {
                    found.push(diag::warn_gradient_hinge_mismatch(styles.public_id(id)?, field.as_str(), problem.as_str()));
                }
            }
            _ => {}
        }
        // An error raised after the data detectors ran leaves the chart its data warnings.
        let detected = bound.family.as_ref().map_or_else(|failure| crate::checks::raised_after_detectors(&failure.diagnostic), |_| true);
        // The last of production's data detectors, so it follows every other warning of the chart.
        if let (Chart::Line(LineChart { cartesian, .. }) | Chart::Area(AreaChart { cartesian, .. }) | Chart::Bar(BarChart { cartesian, .. }), Some(query)) = (chart_named(board, id)?, crate::query_id(chart_named(board, id)?)?) {
            if detected {
                found.extend(crate::checks::y_encoding_mostly_null(styles.public_id(id)?, cartesian, &run.dataset(query, id)?.rows));
            }
        }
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
        // `palette_unsupported.py` reads the chart's style, not its rows, so a failed chart keeps it.
        if palette_warned.insert(id.clone()) {
            diagnostics.extend(crate::palette_warning::of(&placement(board, styles, &at, chart_named(board, id)?)?, &at));
        }
        // Production decides a legend's width fallback at resolve, so a plot that fails at render, or draws no rows, still carries it.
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
    diagnostics.extend(truncation_warnings(board, styles, run)?);
    diagnostics.extend(crate::category_colors::unseen_pin_warnings(board, styles, &scales)?);
    Ok(bound::Board::new(board, drawn, charts, diagnostics).map_err(internal)?.with_held_legends(held_legends))
}

/// `query_result_truncated.py`: one warning per chart (hidden ones included, as production walks `board.charts`) whose own query a limit cut short, then one per cut query no chart reads.
fn truncation_warnings(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<Vec<Diagnostic>, Diagnostic> {
    let mut read = HashSet::new();
    let mut found = Vec::new();
    for (id, chart) in &board.body.charts {
        let Some(query) = crate::query_id(chart)? else { continue };
        read.insert(query);
        if let Some(cut) = run.truncations.get(query) {
            let id = ChartId::try_from(id.as_str()).map_err(diag::err_internal)?;
            found.push(crate::checks::query_result_truncated(Some(styles.public_id(&id)?), cut));
        }
    }
    found.extend(run.truncations.iter().filter(|(query, _)| !read.contains(query)).map(|(_, cut)| crate::checks::query_result_truncated(None, cut)));
    Ok(found)
}

/// The authored legend of the plot placed at `at`, and whether it asked for direct labels, as its family's bind derives them: what
/// production's resolve decided about its width fallback, which neither an error at render nor a card of no rows erases. A
/// histogram never consults the width tier, and a family with no legend holds none.
pub fn held_legend(board: &Board, styles: &ChartStyles, at: &ItemId, id: &ChartId) -> Result<Option<(bound::AuthoredLegend, bool)>, Diagnostic> {
    let chart = chart_named(board, id)?;
    if !matches!(chart, Chart::Bar(_) | Chart::Funnel(_) | Chart::Line(_) | Chart::Area(_) | Chart::Scatter(_) | Chart::Heatmap(_)) {
        return Ok(None);
    }
    let derived = placement(board, styles, at, chart)?.derive()?;
    Ok(Some((bound::AuthoredLegend { style: derived.legend, visible: derived.key_visible, boxed: derived.legend_boxed }, derived.asked_endpoints)))
}

/// A chart the engine refuses to draw is that chart's failure, as production's error card is.
fn refused(styles: &ChartStyles, id: &ChartId, refusal: Diagnostic) -> Result<bound::Chart, Diagnostic> {
    Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(refusal_failure(styles, id, refusal)?) })
}

/// The failure of the chart `id` the engine refused: the refusal, named by the chart and its authored path.
pub fn refusal_failure(styles: &ChartStyles, id: &ChartId, refusal: Diagnostic) -> Result<Failure, Diagnostic> {
    let diagnostic = naming(styles, id, refusal)?.with_sink_param("source_path", serde_json::json!(format!("charts.{id}")));
    Ok(Failure { chart: id.clone(), diagnostic })
}

/// The refusal of the chart `id`, naming it by its public id as production's error names the chart.
pub fn naming(styles: &ChartStyles, id: &ChartId, refusal: Diagnostic) -> Result<Diagnostic, Diagnostic> {
    Ok(refusal.with_sink_param("chart_id", styles.public_id(id)?.into()))
}

/// The authored title a failed chart draws above its card, and the refusal (here, so it is the chart's) of one whose face is not walked.
fn failed_title(board: &Board, styles: &ChartStyles, at: &ItemId, id: &ChartId, run: &RunResult) -> Result<Option<String>, Diagnostic> {
    let chart = chart_named(board, id)?;
    let title = crate::failed::title(chart, run)?;
    if title.is_some() {
        let placed = placement(board, styles, at, chart)?;
        crate::failed::title_style(chart, placed.own, placed.scope(), placed.public_id)?;
    }
    Ok(title)
}

#[derive(Default)]
struct State {
    /// What the `visible:` conditions rendered, which a charging caller draws against the budget.
    condition_bytes: usize,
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
/// when the caller keeps one.
fn record_open_tabs(layout: &Layout, owner: &BoardId, at: &ItemId, styles: &ChartStyles, run: &RunResult, active: &mut BTreeMap<BoardId, usize>, mut hidden: Option<&mut BTreeSet<ItemId>>) -> Result<(), Diagnostic> {
    let Layout::Tabs(tabs) = layout else { return Ok(()) };
    let (shown, open) = tab_states(tabs, fact(&styles.tabs, at, "tabs")?, styles, run)?;
    if let Some(hidden) = hidden.as_deref_mut() {
        hidden.extend(shown.iter().enumerate().filter(|(_, drawn)| !**drawn).map(|(index, _)| at.key("tabs").index(index)));
    }
    let Some(open) = open else { return Ok(()) };
    active.insert(owner.clone(), open);
    record_open_tabs(&tabs[open].body.layout, &owner.pane(open), &at.key("tabs").index(open), styles, run, active, hidden)
}

/// Whether `item` sits inside one of the hidden tabs `hidden` records.
fn in_hidden_tab(hidden: &BTreeSet<ItemId>, item: &ItemId) -> bool {
    hidden.iter().any(|tab| item.as_str().strip_prefix(tab.as_str()).is_some_and(|rest| rest.starts_with('.')))
}

/// `eval_literal_condition` (`dbt_charts/core/compile/conditions.py`): an expression with no `{{` is
/// wrapped in one, rendered over the variables and read through `coerce_bool`'s string arm.
pub(crate) fn expression_drawn(expression: &str, surface: &str, run: &RunResult) -> Result<(bool, usize), Diagnostic> {
    let source = if expression.contains("{{") { expression.to_string() } else { format!("{{{{ {expression} }}}}") };
    // Production renders a condition strictly: a name no variable declares raises, where board text prints it empty.
    let info = template::parse(&source, template::environment::Kind::Text).map_err(|errors| {
        let message = errors.first().map_or_else(String::new, |e| e.message.clone());
        diag::err_jinja_error(format!("Template syntax error: {message}"))
    })?;
    if let Some(name) = info.variables.iter().find(|name| !run.variables.contains_key(*name)) {
        return Err(diag::err_unknown_variable(surface, expression, name.as_str()));
    }
    let text = crate::display_text::render_text_in(&source, &run.variables, &run.builtins, &IndexMap::new(), &IndexMap::new())?;
    let held = match text.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" => true,
        "false" | "0" | "no" => false,
        _ => return Err(diag::err_internal(format!("ValueError: Cannot coerce {} to bool; expected true/false/1/0/yes/no", diagnostic::py_str_repr(&text)))),
    };
    Ok((held, text.len()))
}

/// Whether an item whose `visible:` is `visible` draws.
pub fn drawn(visible: Option<&Visible>, styles: &ChartStyles, run: &RunResult) -> Result<bool, Diagnostic> {
    drawn_charged(visible, styles, run).map(|(drawn, _)| drawn)
}

/// [`drawn`], with the bytes the condition's template rendered (none for a flag or a probe).
fn drawn_charged(visible: Option<&Visible>, styles: &ChartStyles, run: &RunResult) -> Result<(bool, usize), Diagnostic> {
    match visible {
        None | Some(Visible::Flag(true)) => Ok((true, 0)),
        Some(Visible::Flag(false)) => Ok((false, 0)),
        Some(Visible::Expression(expression)) => expression_drawn(expression, "layout item visible", run),
        Some(Visible::Probe(probe)) => probe_drawn(probe, "layout item visible", styles, run).map(|drawn| (drawn, 0)),
    }
}

/// `eval_bool_condition`'s probe arm (`dbt_charts/core/render/conditions.py`): the query's one row,
/// its `column` read through `coerce_bool`. Production raises a `ValueError` on any other shape,
/// which fails the board as `ERR-INTERNAL` with that text.
pub(crate) fn probe_drawn(probe: &SingleRowBoolProbe, surface: &str, styles: &ChartStyles, run: &RunResult) -> Result<bool, Diagnostic> {
    let (name, column) = (&probe.query, &probe.column);
    let query = styles
        .root_queries
        .get(name)
        .ok_or_else(|| diag::err_internal(format!("the plan reads the query {name}, which the board does not hold")))?;
    let dataset = run.datasets.get(query).ok_or_else(|| diag::err_engine_needs_data(query.to_string()))?;
    let failed = |message: String| diag::err_internal(format!("ValueError: {surface} query '{name}' {message}"));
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
            _ => Err(diag::err_internal(format!("ValueError: Cannot coerce '{text}' to bool; expected true/false/1/0/yes/no"))),
        },
        other => Err(diag::err_internal(format!("ValueError: Cannot coerce {other} to bool; expected true/false/1/0/yes/no"))),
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
    let mut open = BTreeMap::new();
    record_open_tabs(&body.layout, &body.id, at, styles, run, &mut open, None)?;
    for placement in items(body, at) {
        if !bound::in_open_tab(&open, &body.id, &placement.pane) {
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
/// A board with no authored `width:` hugs every tab, and production measures a tabs layout without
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
        record_open_tabs(&body.layout, &body.id, at, styles, run, &mut state.active_tab, Some(&mut state.hidden))?;
    }
    for placement in items(body, at) {
        if in_hidden_tab(&state.hidden, &placement.id) {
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
                let (shown, bytes) = drawn_charged(visible, styles, run)?;
                state.condition_bytes += bytes;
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
pub fn bind_chart(
    board: &Board,
    styles: &ChartStyles,
    at: &ItemId,
    id: &ChartId,
    run: &RunResult,
    scales: &[CategoryColorScale],
) -> Result<bound::Chart, Diagnostic> {
    let chart = chart_named(board, id)?;
    // A chart over weekly rows binds, and lays out, under the week start its rows take (`bind::weekly`).
    // A chart whose query failed has no rows to read, and draws its own error card (`bind_chart_in_week`).
    let rows_week = if run.chart_errors.contains_key(id) { None } else { crate::weekly::chart_week_start(chart, id, run)? };
    let week_start = rows_week.unwrap_or_else(crate::time_locale::active_week_start);
    crate::time_locale::with_week_start(week_start, || bind_chart_in_week(board, styles, at, id, run, scales))
}

fn bind_chart_in_week(
    board: &Board,
    styles: &ChartStyles,
    at: &ItemId,
    id: &ChartId,
    run: &RunResult,
    scales: &[CategoryColorScale],
) -> Result<bound::Chart, Diagnostic> {
    let chart = chart_named(board, id)?;
    if let Some(error) = run.chart_errors.get(id) {
        let family = Err(Failure { chart: id.clone(), diagnostic: error.clone() });
        return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
    }
    if crate::positional::cartesian(chart).is_some() {
        let public = styles.public_id(id)?;
        match crate::positional::bound(chart, styles.own_at(at)?, id, public, run) {
            Ok(Some(_)) => {}
            Ok(None) => {
                let fields = crate::positional::cartesian(chart).ok_or_else(|| diag::err_internal("a cartesian chart has its fields"))?;
                let placed = placement(board, styles, at, chart)?;
                let title = placed.chart_text(id, fields.shared.title.as_ref(), run)?;
                let subtitle = placed.chart_text(id, fields.shared.subtitle.as_ref(), run)?;
                return Ok(families::cartesian::no_data(placed.derive()?, public, run, title, subtitle));
            }
            Err(diagnostic) if diagnostic.code == codes::ERR_ENGINE_NEEDS_DATA.id => return Err(diagnostic),
            Err(diagnostic) => {
                let family = Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", serde_json::json!(public)) });
                return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
            }
        }
    }
    if let Chart::Scatter(scatter) = chart {
        let public = styles.public_id(id)?;
        let query = crate::query_id(chart)?.ok_or_else(|| diag::err_internal("a scatter reaches bind with its query"))?;
        let dataset = run.dataset(query, id)?;
        if let Some(diagnostic) = crate::checks::scatter_invalid(public, scatter, &dataset.schema, &dataset.rows)? {
            let family = Err(Failure { chart: id.clone(), diagnostic });
            return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
        }
    }
    let bound = match chart {
        Chart::Bar(bar) | Chart::Funnel(bar) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::bar::bind(id, bar, board, run, &placed, scales)
        }
        Chart::Line(line) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::line::bind(id, line, board, run, &placed, scales)
        }
        Chart::Area(area) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::area::bind(id, area, board, run, &placed, scales)
        }
        Chart::Histogram(histogram) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::histogram::bind(id, histogram, board, run, &placed)
        }
        Chart::Heatmap(heatmap) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::heatmap::bind(id, heatmap, board, run, &placed, scales)
        }
        Chart::Scatter(scatter) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            families::scatter::bind(id, scatter, board, run, &placed, scales)
        }
        Chart::Pie(pie) | Chart::Donut(pie) => {
            let placed = placement(board, styles, at, chart)?;
            let family = bind_pie(id, pie, matches!(chart, Chart::Donut(_)), board, run, &placed, scales)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Chart::Geoshape(geoshape) | Chart::Map(geoshape) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            let family = bind_geoshape(id, geoshape, board, run, &placed, scales)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Chart::PointMap(point_map) | Chart::BubbleMap(point_map) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            let family = crate::point_map::bind_point_map(id, point_map, board, run, &placed, scales)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        Chart::Kpi(kpi) => {
            let placed = placement(board, styles, at, chart)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family: bind_kpi(id, kpi, &placed, board, styles, run)? })
        }
        Chart::Table(table) => {
            let placed = placement(board, styles, at, chart)?;
            let aliases = crate::formats::aliases(&placed.scope().formats);
            let fill = |text: &Option<board_model::facet::DisplayText>| crate::display_text::filled_chart_text(id, text.as_ref().map(|text| text.as_str()), styles, run, &aliases);
            let (title, subtitle) = (fill(&table.shared.title)?, fill(&table.shared.subtitle)?);
            Ok(bound::Chart { title, subtitle, frame: None, family: bind_table_chart(id, table, &placed, board, run)? })
        }
        Chart::SparkBar(spark) => Ok(bound::Chart { title: None, subtitle: None, frame: None, family: families::spark_bar::bind(id, spark, &styles.at(at)?.charts.spark_bar, run)? }),
        Chart::Callout(callout) => {
            let placed = placement(board, styles, at, chart)?;
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family: bind_callout(id, callout, &placed, styles, run)? })
        }
        Chart::Custom(custom) => {
            let placed = placement(board, styles, at, chart)?;
            crate::legend::validated_placement(&placed)?;
            crate::custom::bind_custom(id, custom, &placed, board, styles, run)
        }
    };
    match bound {
        // A cell its column's declared type does not hold, a heatmap color with no number to span
        // (`color_scale::gradient_ladder`), or a full bar overlap or a positive one off two series
        // (`families::bar::column_steps`) is that chart's error card, as in production.
        Err(error)
            if [&codes::ERR_CHART_CELL_TYPE_MISMATCH, &codes::ERR_HEATMAP_COLOR_NO_VALUES, &codes::ERR_BAR_OVERLAP_FULL_NON_UNIQUE_COLOR, &codes::ERR_BAR_OVERLAP_SERIES_COUNT, &codes::ERR_CUSTOM_FIELDS]
                .iter()
                .any(|code| error.code == code.id)
                || crate::layer_checks::is_resolve_error(&error) =>
        {
            let family = Err(Failure { chart: id.clone(), diagnostic: error.with_sink_param("chart_id", serde_json::json!(id.as_str())) });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        // Two rows of one plotted key (`checks::duplicate_rows`) or an x axis production cannot build
        // (`x_errors::check`) is the chart's error card at its authored path.
        Err(error) if crate::checks::raised_at_render(&error) => {
            let diagnostic = error.with_sink_param("chart_id", serde_json::json!(id.as_str())).with_sink_param("source_path", serde_json::json!(format!("charts.{id}")));
            let family = Err(Failure { chart: id.clone(), diagnostic });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        // An axis scale its chart cannot draw, or an affixed label format on a text axis (`_bake_axis`), is production's
        // compile error, shown as that chart's error card.
        Err(error) if crate::plot::domain::is_scale_error(&error) || error.code == codes::ERR_FORMAT_AFFIX_NOMINAL_AXIS_UNSUPPORTED.id || crate::mirror::is_resolve_error(&error) => {
            // Production's affix error is stamped with its chart.
            let affix = error.code == codes::ERR_FORMAT_AFFIX_NOMINAL_AXIS_UNSUPPORTED.id;
            let diagnostic = if affix { error.with_sink_param("chart_id", serde_json::json!(id.as_str())) } else { error };
            let family = Err(Failure { chart: id.clone(), diagnostic });
            Ok(bound::Chart { title: None, subtitle: None, frame: None, family })
        }
        other => other,
    }
}

/// `chart` as placed at `at`: the bodies that scope it, its folded style, its rhythm slot and the
/// name production gives it in errors.
pub fn placement<'a>(board: &'a Board, styles: &'a ChartStyles, at: &ItemId, chart: &'a Chart) -> Result<Placed<'a>, Diagnostic> {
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
        public_id: styles.public_id(id)?,
        styles,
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

pub(crate) fn family(chart: &Chart) -> &'static str {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An unparsable `visible:` is production's ERR-JINJA-ERROR with one `message` param; only the parser's wording
    /// (minijinja's, not Jinja2's) differs.
    #[test]
    fn an_unparsable_visible_expression_is_a_jinja_error() {
        let run = crate::fixtures::run_result(IndexMap::new());
        for expression in ["{{ x == }}", "x ==", "{{ x }"] {
            let error = expression_drawn(expression, "layout item visible", &run).expect_err(expression);
            assert_eq!(error.code, "ERR-JINJA-ERROR", "{expression}");
            assert_eq!(error.params.keys().copied().collect::<Vec<_>>(), ["message"], "{expression}");
            let message = error.params["message"].as_str().expect("a string message");
            assert!(message.starts_with("Template syntax error: "), "{message}");
        }
    }
}
