//! The engine's style seam from a compiled board: the one place `bind::board::ChartStyles` is
//! assembled from what normalize resolved: each placement's total style, own tier and rhythm slot
//! (`CompiledBoard.placed`, `placed_own` and `LayoutFacts.chart_facts`) and each chart's public id
//! (`Structure.index.public_ids`), and each placement's placing scope, the root's style or the
//! innermost nested board's from `CompiledBoard.nested`. It lives here because `bind` cannot depend on `normalize`, so
//! `engine` depends on it.

use bind::context::Context;
use bind::board::{ChartStyles, DetailsFacts, TabsFacts};
use diagnostic::{diag, Diagnostic};
use board_model::ids::{ChartId, ItemId, QueryId};
use normalize::CompiledBoard;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::sync::Arc;
use board_model::style::style::Style;
use model_core::Resolved;

/// Each placement's total family style, own tier, scope, rhythm slot and public chart ids, keyed by position, and each
/// tabs layout's and details board's facts.
pub fn chart_styles(compiled: &CompiledBoard) -> Result<ChartStyles, Diagnostic> {
    let layout = &compiled.structure.layout;
    let missing = |what: &str, at: &str| diag::err_internal(format!("the compiled board holds no {what} for the placement {at}"));
    let chart_boards = compiled.structure.index.chart_boards.iter().filter(|(key, _)| compiled.structure.index.declared_below.contains(*key)).map(|(key, board)| Ok((ChartId::try_from(key.clone()).map_err(|e| diag::err_internal(format!("{e:?}")))?, board.clone()))).collect::<Result<_, Diagnostic>>()?;
    let chart_variables = compiled
        .structure
        .index
        .public_ids
        .keys()
        .map(|id| {
            let names = compiled.structure.deps.charts.get(id.as_str()).ok_or_else(|| diag::err_internal(format!("the chart {id} has no variable dependencies")))?;
            Ok((id.clone(), names.clone()))
        })
        .collect::<Result<_, Diagnostic>>()?;
    let queries = &compiled.structure.queries;
    let variable_queries = queries.keys().filter(|id| !normalize::deps::query_variables(id, queries).is_empty()).cloned().collect();
    let focus_siblings = match &compiled.structure.focused_from {
        Some((layout, kept)) => {
            let placed = normalize::focus::placed_in(layout);
            compiled.structure.index.public_ids.keys().filter(|id| id.as_str() != kept && placed.iter().any(|p| p == id.as_str())).cloned().collect()
        }
        None => Vec::new(),
    };
    let regional = match &compiled.structure.patch().regional {
        model_core::Tri::Value(patch) => Some(board_model::regional::Regional::try_from(patch.clone()).map_err(|e| diag::err_internal(format!("{e:?}")))?),
        _ => None,
    };
    let mut styles = ChartStyles { context: Context::of(regional.as_ref())?, theme_background: compiled.theme_background.clone(), chart_variables, variable_queries, public_ids: compiled.structure.index.public_ids.clone(), chart_boards, input_auto_detected: compiled.structure.index.input_auto_detected.clone(), templates: compiled.structure.templates.clone(), focus_siblings, ..ChartStyles::default() };
    // Every placement in one scope shares one copy of its style.
    let mut scopes: BTreeMap<(Option<&str>, bool), Arc<Resolved<Style>>> = BTreeMap::new();
    let root_own = match &compiled.structure.patch().body.style {
        model_core::Tri::Value(own) => Some(&**own),
        model_core::Tri::Unset | model_core::Tri::Null => None,
    };
    for at in layout.charts.keys() {
        let placed = compiled.placed.get(at.as_str()).ok_or_else(|| missing("placed style", at.as_str()))?;
        let own = compiled.placed_own.get(at.as_str()).ok_or_else(|| missing("own style", at.as_str()))?;
        let nested = compiled.nested.iter().filter(|(key, _)| at.as_str().strip_prefix(key.as_str()).is_some_and(|rest| rest.starts_with('.')));
        let scope = nested.max_by_key(|(key, _)| key.len()).map(|(key, _)| key.as_str());
        let name = layout.charts.get(at).ok_or_else(|| missing("chart", at.as_str()))?;
        let family = compiled.structure.patch().body.charts.get(name).and_then(|chart| chart.as_ref()).map(|chart| chart.family());
        let funnel = family == Some("funnel");
        let scope_style = scope.map_or(&compiled.style, |key| &compiled.nested[key]);
        let shared = match scopes.entry((scope, funnel)) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => slot.insert(Arc::new(if funnel { funnel_scope(scope_style)? } else { scope_style.clone() })),
        };
        let donut = family == Some("donut");
        let folded = match shared.total.charts.donut.as_ref().filter(|_| donut) {
            Some(recipe) => donut_total(placed, recipe, own)?,
            None if family == Some("histogram") => histogram_total(placed, own)?,
            None => placed.clone(),
        };
        let total = family_titled(&folded, family)?;
        styles.placed.insert(at.clone(), total);
        styles.own.insert(at.clone(), own.clone());
        let authored = compiled.structure.patch().body.charts.get(name).and_then(|chart| chart.as_ref());
        let layer = authored.and_then(|chart| Some((chart.family_slot()?, normalize::compile::chart_layer(chart, scope_style)?)));
        if let Some((slot, layer)) = &layer {
            styles.own_typed.insert(at.clone(), bind::visibility::typed_colors(slot, layer));
        }
        if let Some(palette) = layer.and_then(|(slot, layer)| bind::palette_warning::authored_palette(slot, &layer)) {
            styles.own_palette_names.insert(at.clone(), palette);
        }
        if let Some(board_model::chart::ChartPatch::Funnel(funnel)) = authored {
            if funnel.style.cartesian.painted.base.preferred_width.is_some() {
                styles.own_width_pinned.insert(at.clone());
            }
        }
        let boards = root_own.into_iter().chain(compiled.authored.iter().filter(|(key, _)| at.as_str().strip_prefix(key.as_str()).is_some_and(|rest| rest.starts_with('.'))).map(|(_, own)| own));
        let slot = authored.and_then(|chart| chart.family_slot());
        let tiers: Vec<_> = std::iter::once(own).chain(boards).collect();
        let mut layer_labels: Vec<&'static str> = tiers[1..].iter().flat_map(|tier| bind::value_labels::board_layer_labels(tier)).collect();
        layer_labels.sort_unstable();
        layer_labels.dedup();
        if !layer_labels.is_empty() {
            styles.board_layer_labels.insert(at.clone(), layer_labels);
        }
        if slot.is_some_and(|slot| tiers.iter().any(|tier| bind::value_labels::asks(tier, slot))) {
            styles.asks_labels.insert(at.clone());
        }
        if slot.is_some_and(|slot| tiers.iter().any(|tier| bind::value_labels::inks(tier, slot))) {
            styles.inks_labels.insert(at.clone());
        }
        if slot == Some("bar") && tiers.iter().any(|tier| bind::value_labels::asks_totals(tier)) {
            styles.asks_totals.insert(at.clone());
        }
        let mut looks: Vec<&'static str> = slot.map(|slot| tiers.iter().flat_map(|tier| bind::derived::authored_looks(tier, slot)).collect()).unwrap_or_default();
        looks.sort_unstable();
        looks.dedup();
        if !looks.is_empty() {
            styles.authored_looks.insert(at.clone(), looks);
        }
        let scope = compiled.placed_scope.get(at.as_str()).map_or_else(|| shared.clone(), |scoped| Arc::new(scoped.clone()));
        styles.scope.insert(at.clone(), scope);
        if let Some(ink) = bind::derived::board_ink(&scope_style.total).filter(|ink| bind::derived::charts_draw_in_ink(scope_style, ink)) {
            styles.chart_inks.insert(at.clone(), ink.to_string());
        }
    }
    let boards = std::iter::once((ItemId::root(), &compiled.style)).chain(layout.board_ids.keys().filter_map(|at| compiled.nested.get(at.as_str()).map(|scope| (at.clone(), scope))));
    for (at, scope) in boards {
        if let Some(ink) = bind::derived::board_ink(&scope.total).filter(|ink| bind::derived::draws_in_ink(scope, ink)) {
            styles.board_inks.insert(at, ink.to_string());
        }
    }
    for (at, facts) in &layout.chart_facts {
        if let Some(slot) = facts.rhythm_slot {
            styles.rhythm.insert(at.clone(), slot);
        }
    }
    styles.authored = compiled.authored.clone();
    styles.imported_boards = layout.imported_boards.clone();
    if let Some((written, kept)) = &compiled.structure.focused_from {
        let declaring = styles.chart_boards.get(&ChartId::try_from(kept.clone()).map_err(|e| diag::err_internal(format!("{e:?}")))?);
        if let Some(board) = declaring.filter(|board| !styles.pathless(board)) {
            let segments = board_model::board::layout::authored_path_parsed(Some(written), board).map_err(diag::err_internal)?;
            styles.focused_board_path = Some(diagnostic::dotted(&segments));
        }
    }
    styles.imported_charts = compiled.structure.imported_charts.clone();
    styles.imported_variables = compiled.structure.imported_variables.clone();
    styles.tabs = layout.tabs.iter().map(|(at, t)| (at.clone(), TabsFacts { variable: t.variable.clone(), slugs: t.slugs.clone() })).collect();
    styles.root_queries = root_queries(compiled)?;
    for (key, read) in &compiled.structure.index.text_queries {
        let id = ChartId::try_from(key.clone()).map_err(|e| diag::err_internal(format!("{e:?}")))?;
        styles.text_queries.insert(id, read.clone());
    }
    styles.details = layout.details.iter().map(|(at, d)| (at.clone(), DetailsFacts { variable: d.variable.clone(), expanded: d.expanded })).collect();
    Ok(styles)
}

/// The id of each of the root's queries, by the key the board names it by.
pub(crate) fn root_queries(compiled: &CompiledBoard) -> Result<BTreeMap<String, QueryId>, Diagnostic> {
    let ids = compiled.structure.policies.keys().map(|key| {
        let id = normalize::sql::query_id(key, &compiled.structure.file).map_err(|e| diag::err_internal(format!("the root's query {key}: {e:?}")))?;
        Ok((key.clone(), id))
    });
    ids.collect()
}

/// A funnel's scope: its bar family with the scope's funnel recipe on top (`funnel_context`), so every family-tier read
/// sees the recipe.
fn funnel_scope(scope: &Resolved<Style>) -> Result<Resolved<Style>, Diagnostic> {
    let mut layer = <Style as model_core::Leaf>::Patch::default();
    layer.charts.bar = scope.total.charts.funnel.clone().unwrap_or_default();
    scope.apply(&layer).map_err(|e| diag::err_internal(format!("a funnel's recipe folds over its scope's bar: {e:?}")))
}

/// `board_family_style` for a donut: its scope's `charts.donut` (which holds the scope's `charts.pie`
/// copied in, `family_reaches_recipe`) over the placement's `charts.pie` (`donut_over_pie`), then the
/// chart's own `style:` over that again (`merge_unset(board_pie, primary)`).
fn donut_total(placed: &Resolved<Style>, recipe: &model_core::Shared<model_core::Patch<board_model::style::pie::PieChartStyle>>, own: &<Style as model_core::Leaf>::Patch) -> Result<Resolved<Style>, Diagnostic> {
    let mut layer = <Style as model_core::Leaf>::Patch::default();
    layer.charts.pie = recipe.clone();
    let fold = |e: model_core::CascadeError| diag::err_internal(format!("a donut's style folds over its placement's: {e:?}"));
    placed.apply(&layer).and_then(|over_pie| over_pie.apply(own)).map_err(fold)
}

/// A histogram's own `style:` is typed as a bar's and folds into `charts.bar`, merged over the
/// histogram's family style, so the frame and
/// bar-mark leaves it shares with the histogram slot land there. Its `color` is read from the own tier alone.
fn histogram_total(placed: &Resolved<Style>, own: &<Style as model_core::Leaf>::Patch) -> Result<Resolved<Style>, Diagnostic> {
    let mut slot = <board_model::style::histogram::HistogramChartStyle as model_core::Leaf>::Patch::default();
    slot.cartesian.painted = own.charts.bar.cartesian.painted.clone();
    slot.cartesian.painted.color = Default::default();
    slot.marks.bar = own.charts.bar.marks.bar.clone();
    let mut layer = <Style as model_core::Leaf>::Patch::default();
    layer.charts.histogram = model_core::Shared::new(slot);
    placed.apply(&layer).map_err(|e| diag::err_internal(format!("a histogram's own style folds over its family's: {e:?}")))
}

/// A pie's, table's, map's or scatter's title style is the family's own `title` patch, with the chart's, over the board's
/// `charts.title` (`merge_chart_style`'s `_FAMILY_THEN_LOCAL_FIELDS`), leaf by leaf: the title slot every
/// stage reads is `charts.title`. A scatter's range frame reads it; every other plot walks its title tiers in `bind`.
fn family_titled(folded: &Resolved<Style>, family: Option<&str>) -> Result<Style, Diagnostic> {
    let title = match family { Some("pie" | "donut") => folded.total.charts.pie.titled.title.as_ref(),
        Some("table") => folded.total.charts.table.titled.title.as_ref(),
        Some("scatter") => folded.total.charts.scatter.cartesian.titled.title.as_ref(),
        Some("geoshape" | "map") => folded.total.charts.geoshape.geo.titled.title.as_ref(),
        Some("point_map" | "bubble_map") => folded.total.charts.point_map.geo.titled.title.as_ref(),
        _ => None,
    };
    let Some(title) = title else { return Ok((*folded.total).clone()) };
    let mut layer = <Style as model_core::Leaf>::Patch::default();
    layer.charts.title = title.clone();
    let titled = folded.apply(&layer).map_err(|e| diag::err_internal(format!(
            "a {family:?} chart's title style folds over the board's: {e:?}")))?;
    Ok((*titled.total).clone())
}
