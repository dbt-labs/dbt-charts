//! `chart_focus` (Python's `focus_on_chart`, normalize's step 9): the board narrows to the one
//! chart it names, drawn alone at its own width, with only the variables that chart depends on.
//! Charts and queries stay as they are, since names are board-global.
//!
//! The layout facts are read again after narrowing, so every fact and style is keyed by the
//! position the chart now holds.

use crate::compile::CompileError;
use crate::deps::Dependencies;
use crate::index::BoardIndex;
use board_model::board::layout::{LayoutAuthored, LayoutItemAuthored};
use diagnostic::{diag, refuse, Diagnostic};
use board_model::variable::Variable;
use model_core::{Leaf, ToPatch, Tri};

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

/// `patch` narrowed to its `chart_focus`, when it names one; the key of the chart it kept.
///
/// The chart is named as users see it (`index.public_ids`), as Python's `board.charts` is keyed.
/// What Python resolves against the board or file that declares a chart is ported for the root
/// only, so a chart declared below it or imported is refused by name.
pub fn focus(
    patch: &mut Patch,
    index: &BoardIndex,
    all: &Dependencies,
) -> Result<Option<String>, CompileError> {
    let Tri::Value(named) = &patch.chart_focus else {
        return Ok(None);
    };
    let found = index
        .public_ids
        .iter()
        .find(|(_, public)| public.as_str() == named.as_str())
        .map(|(key, _)| key.clone());
    let key = match found {
        Some(key) if matches!(patch.body.charts.get(key.as_str()), Some(Some(_))) => key,
        _ => {
            let mut available: Vec<&str> = index.public_ids.values().map(String::as_str).collect();
            available.sort_unstable();
            return Err(CompileError::Invalid(vec![diag::err_unknown_chart(
                named.as_str(),
                available,
            )]));
        }
    };
    if index.declared_below.contains(key.as_str()) {
        return Err(CompileError::Invalid(vec![Diagnostic::refused(refuse!(
            "a `chart_focus` on a chart a nested board or another file declares is not supported"
        ))]));
    }
    let needed = all
        .charts
        .get(key.as_str())
        .ok_or_else(|| CompileError::internal("a focused chart has no dependencies"))?;
    if needed.iter().any(|n| index.variable_boards.contains_key(n)) {
        return Err(CompileError::Invalid(vec![Diagnostic::refused(refuse!(
            "a `chart_focus` on a chart that reads a variable a nested board declares is not supported"
        ))]));
    }
    patch.body.variables.retain(|name, _| needed.contains(name));
    patch.body.layout = Some(LayoutAuthored::Rows(vec![LayoutItemAuthored::Chart(key.clone())]));
    patch.body.title = Tri::Unset;
    patch.width = Tri::Unset;
    Ok(Some(key.as_str().to_string()))
}

/// `patch` narrowed to its top-level layout item `at` (Python's `focus_on_item`), the one a markdown
/// fence compiles to: rows of that item alone, no title and no authored width, keeping only the
/// variables its charts read. Queries and charts stay, since names are board-global.
pub fn focus_item(patch: &mut Patch, at: usize, all: &Dependencies) -> Result<(), CompileError> {
    let Some(LayoutAuthored::Rows(items)) = &mut patch.body.layout else {
        return Err(CompileError::internal("an item focus needs a board laid out as rows"));
    };
    if at >= items.len() {
        return Err(CompileError::internal("an item focus names an item the board does not have"));
    }
    let item = items.swap_remove(at);
    // Python's registry keeps a variable the focused charts read wherever the page declares it (`_kept_registry`), though its own
    // board went with a dropped item: it stays declared, hidden, so nothing draws a control for it.
    let mut elsewhere = Vec::new();
    items.iter().for_each(|dropped| declared_variables(dropped, &mut elsewhere));
    if matches!(item, LayoutItemAuthored::InlineChart(_)) {
        return Err(CompileError::internal("an item focus runs after hoist, which leaves no inline chart in a layout"));
    }
    let mut placed = Vec::new();
    placed_charts_of_item(&item, &mut placed);
    let needed: std::collections::BTreeSet<&String> = placed.iter().filter_map(|id| all.charts.get(id.as_str())).flatten().collect();
    patch.body.variables.retain(|name, _| needed.contains(name));
    for (name, variable) in elsewhere {
        if needed.contains(&name) && !patch.body.variables.contains_key(&name) {
            let mut hidden = variable.to_patch();
            hidden.visible = Some(false);
            patch.body.variables.insert(name, hidden);
        }
    }
    patch.body.layout = Some(LayoutAuthored::Rows(vec![item]));
    patch.body.title = Tri::Unset;
    patch.width = Tri::Unset;
    Ok(())
}

/// The variables the boards nested in `item` declare.
fn declared_variables(item: &LayoutItemAuthored, out: &mut Vec<(String, <Variable as Leaf>::Authored)>) {
    if let LayoutItemAuthored::Board(board) = item {
        out.extend(board.body.variables.iter().map(|(name, variable)| (name.clone(), variable.clone())));
        board.body.layout.iter().for_each(|layout| declared_in_layout(layout, out));
    }
}

fn declared_in_layout(layout: &LayoutAuthored, out: &mut Vec<(String, <Variable as Leaf>::Authored)>) {
    match layout {
        LayoutAuthored::Rows(items) | LayoutAuthored::Cols(items) => items.iter().for_each(|i| declared_variables(i, out)),
        LayoutAuthored::Grid(grid) => grid.items.iter().flatten().filter_map(|c| c.item.as_ref()).for_each(|i| declared_variables(i, out)),
        LayoutAuthored::Tabs(tabs) => {
            for tab in tabs.values() {
                out.extend(tab.body.variables.iter().map(|(name, variable)| (name.clone(), variable.clone())));
                tab.body.layout.iter().for_each(|layout| declared_in_layout(layout, out));
            }
        }
    }
}

/// The charts an item places, a nested board's included.
fn placed_charts_of_item(item: &LayoutItemAuthored, out: &mut Vec<String>) {
    match item {
        LayoutItemAuthored::Chart(id) => out.push(id.as_str().to_string()),
        LayoutItemAuthored::InlineChart(_) => {}
        LayoutItemAuthored::Board(board) => board.body.layout.iter().for_each(|layout| placed_charts_of_layout(layout, out)),
    }
}

/// The keys of the charts `layout` places, a nested board's and a tab's included.
pub fn placed_in(layout: &LayoutAuthored) -> Vec<String> {
    let mut out = Vec::new();
    placed_charts_of_layout(layout, &mut out);
    out
}

fn placed_charts_of_layout(layout: &LayoutAuthored, out: &mut Vec<String>) {
    match layout {
        LayoutAuthored::Rows(items) | LayoutAuthored::Cols(items) => items.iter().for_each(|i| placed_charts_of_item(i, out)),
        LayoutAuthored::Grid(grid) => grid.items.iter().flatten().filter_map(|c| c.item.as_ref()).for_each(|i| placed_charts_of_item(i, out)),
        LayoutAuthored::Tabs(tabs) => tabs.values().filter_map(|t| t.body.layout.as_ref()).for_each(|l| placed_charts_of_layout(l, out)),
    }
}
