//! `chart_focus` (Python's `focus_on_chart`, normalize's step 9): the board narrows to the one
//! chart it names, drawn alone at its own width, with only the variables that chart depends on.
//! Charts and queries stay as they are, since names are board-global.
//!
//! The layout facts are read again after narrowing, so every fact and style is keyed by the
//! position the chart now holds.

use crate::compile::CompileError;
use crate::deps::Dependencies;
use crate::index::BoardIndex;
use crate::stage::{Filled, Focused, Stage};
use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::board::BoardBodyPatch;
use diagnostic::diag;
use board_model::variable::Variable;
use model_core::{Leaf, Tri};

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;
type StylePatch = <board_model::style::style::Style as model_core::Leaf>::Patch;

/// `patch` narrowed to its `chart_focus`, when it names one; the key of the chart it kept.
///
/// The chart is named as users see it (`index.public_ids`), as Python's `board.charts` is keyed:
/// a chart a nested board declares is drawn on the root's layout like any other.
pub(crate) fn focus(
    patch: Stage<Filled>,
    index: &BoardIndex,
    all: &Dependencies,
) -> Result<(Stage<Focused>, Option<String>), CompileError> {
    let mut patch = patch.into_patch();
    let Tri::Value(named) = &patch.chart_focus else {
        return Ok((Stage::new(patch), None));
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
    let needed = all
        .charts
        .get(key.as_str())
        .ok_or_else(|| CompileError::internal("a focused chart has no dependencies"))?;
    let mut elsewhere = Vec::new();
    patch.body.layout.iter().for_each(|layout| declared_in_layout(layout, &mut elsewhere));
    // The boards and tabs that held the chart go with the layout; their styles stay, folded over the root's in nesting order.
    let mut holders = Vec::new();
    if let Some(layout) = &patch.body.layout {
        holders_in_layout(layout, key.as_str(), &mut holders);
    }
    let held: Vec<StylePatch> = holders.iter().filter_map(|body| crate::scope::own_patch(&body.style)).collect();
    for style in held {
        match &mut patch.body.style {
            Tri::Value(root) => (**root).merge(style),
            unset => *unset = Tri::Value(Box::new(style)),
        }
    }
    patch.body.variables.declared.retain(|name, _| needed.contains(name));
    keep_declared(&mut patch, elsewhere, |name| needed.contains(name));
    patch.body.layout = Some(LayoutPatch::Rows(vec![LayoutItemPatch::Chart(key.clone())]));
    patch.body.title = Tri::Unset;
    patch.width = Tri::Unset;
    Ok((Stage::new(patch), Some(key.as_str().to_string())))
}

/// `patch` narrowed to its top-level layout item `at` (Python's `focus_on_item`), the one a markdown
/// fence compiles to: rows of that item alone, no title and no authored width, keeping only the
/// variables its charts read. Queries and charts stay, since names are board-global.
pub(crate) fn focus_item(patch: Stage<Filled>, at: usize, all: &Dependencies) -> Result<Stage<Focused>, CompileError> {
    let mut patch = patch.into_patch();
    let Some(LayoutPatch::Rows(items)) = &mut patch.body.layout else {
        return Err(CompileError::internal("an item focus needs a board laid out as rows"));
    };
    if at >= items.len() {
        return Err(CompileError::internal("an item focus names an item the board does not have"));
    }
    let item = items.swap_remove(at);
    // A variable the focused charts read is kept wherever the page declares it, though its own
    // board went with a dropped item: it stays declared, hidden, so nothing draws a control for it.
    let mut elsewhere = Vec::new();
    items.iter().for_each(|dropped| declared_variables(dropped, &mut elsewhere));
    if matches!(item, LayoutItemPatch::InlineChart(_)) {
        return Err(CompileError::internal("an item focus runs after hoist, which leaves no inline chart in a layout"));
    }
    let mut placed = Vec::new();
    placed_charts_of_item(&item, &mut placed);
    let needed: std::collections::BTreeSet<&String> = placed.iter().filter_map(|id| all.charts.get(id.as_str())).flatten().collect();
    // A variable the item lists stays declared too, hidden where no chart reads it: the list draws it.
    let mut listed = Vec::new();
    listed_variables(&item, &mut listed);
    let kept = |name: &String| needed.contains(name) || listed.contains(name);
    patch.body.variables.declared.retain(|name, _| kept(name));
    for (name, variable) in patch.body.variables.declared.iter_mut() {
        if !needed.contains(name) {
            variable.visible = Some(false);
        }
    }
    keep_declared(&mut patch, elsewhere, kept);
    patch.body.layout = Some(LayoutPatch::Rows(vec![item]));
    patch.body.title = Tri::Unset;
    patch.width = Tri::Unset;
    Ok(Stage::new(patch))
}

/// Declares hidden, on the focused board, each of `elsewhere` that `needed` names and it does not declare itself.
fn keep_declared(patch: &mut Patch, elsewhere: Vec<(String, <Variable as Leaf>::Patch)>, needed: impl Fn(&String) -> bool) {
    for (name, variable) in elsewhere {
        if needed(&name) && !patch.body.variables.declared.contains_key(&name) {
            let mut hidden = variable;
            hidden.visible = Some(false);
            patch.body.variables.declared.insert(name, hidden);
        }
    }
}

/// The names the boards nested in `item` list under `variables:`.
fn listed_variables(item: &LayoutItemPatch, out: &mut Vec<String>) {
    let LayoutItemPatch::Board(board) = item else { return };
    let mut boards = vec![&board.body];
    while let Some(body) = boards.pop() {
        out.extend(body.variables.listed.iter().cloned());
        let Some(layout) = &body.layout else { continue };
        match layout {
            LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => boards.extend(items.iter().filter_map(nested_body)),
            LayoutPatch::Grid(grid) => boards.extend(grid.items.iter().flatten().filter_map(|c| c.item.as_ref()).filter_map(nested_body)),
            LayoutPatch::Tabs(tabs) => boards.extend(tabs.values().map(|tab| &tab.body)),
        }
    }
}

fn nested_body(item: &LayoutItemPatch) -> Option<&board_model::board::BoardBodyPatch> {
    match item {
        LayoutItemPatch::Board(board) => Some(&board.body),
        _ => None,
    }
}

/// The variables the boards nested in `item` declare.
fn declared_variables(item: &LayoutItemPatch, out: &mut Vec<(String, <Variable as Leaf>::Patch)>) {
    if let LayoutItemPatch::Board(board) = item {
        out.extend(board.body.variables.declared.iter().map(|(name, variable)| (name.clone(), variable.clone())));
        board.body.layout.iter().for_each(|layout| declared_in_layout(layout, out));
    }
}

fn declared_in_layout(layout: &LayoutPatch, out: &mut Vec<(String, <Variable as Leaf>::Patch)>) {
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => items.iter().for_each(|i| declared_variables(i, out)),
        LayoutPatch::Grid(grid) => grid.items.iter().flatten().filter_map(|c| c.item.as_ref()).for_each(|i| declared_variables(i, out)),
        LayoutPatch::Tabs(tabs) => {
            for tab in tabs.values() {
                out.extend(tab.body.variables.declared.iter().map(|(name, variable)| (name.clone(), variable.clone())));
                tab.body.layout.iter().for_each(|layout| declared_in_layout(layout, out));
            }
        }
    }
}

/// The bodies of the nested boards and tabs around the first placement of `key` in `layout`, outermost first; whether
/// `layout` places it.
fn holders_in_layout<'a>(layout: &'a LayoutPatch, key: &str, out: &mut Vec<&'a BoardBodyPatch>) -> bool {
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => items.iter().any(|item| holders_in_item(item, key, out)),
        LayoutPatch::Grid(grid) => grid.items.iter().flatten().filter_map(|c| c.item.as_ref()).any(|item| holders_in_item(item, key, out)),
        LayoutPatch::Tabs(tabs) => tabs.values().any(|tab| holders_in_body(&tab.body, key, out)),
    }
}

fn holders_in_item<'a>(item: &'a LayoutItemPatch, key: &str, out: &mut Vec<&'a BoardBodyPatch>) -> bool {
    match item {
        LayoutItemPatch::Chart(id) => id.as_str() == key,
        LayoutItemPatch::InlineChart(_) => false,
        LayoutItemPatch::Board(board) => holders_in_body(&board.body, key, out),
    }
}

fn holders_in_body<'a>(body: &'a BoardBodyPatch, key: &str, out: &mut Vec<&'a BoardBodyPatch>) -> bool {
    out.push(body);
    let found = body.layout.as_ref().is_some_and(|layout| holders_in_layout(layout, key, out));
    if !found {
        out.pop();
    }
    found
}

/// The charts an item places, a nested board's included.
fn placed_charts_of_item(item: &LayoutItemPatch, out: &mut Vec<String>) {
    match item {
        LayoutItemPatch::Chart(id) => out.push(id.as_str().to_string()),
        LayoutItemPatch::InlineChart(_) => {}
        LayoutItemPatch::Board(board) => board.body.layout.iter().for_each(|layout| placed_charts_of_layout(layout, out)),
    }
}

/// The keys of the charts `layout` places, a nested board's and a tab's included.
pub fn placed_in(layout: &LayoutPatch) -> Vec<String> {
    let mut out = Vec::new();
    placed_charts_of_layout(layout, &mut out);
    out
}

fn placed_charts_of_layout(layout: &LayoutPatch, out: &mut Vec<String>) {
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => items.iter().for_each(|i| placed_charts_of_item(i, out)),
        LayoutPatch::Grid(grid) => grid.items.iter().flatten().filter_map(|c| c.item.as_ref()).for_each(|i| placed_charts_of_item(i, out)),
        LayoutPatch::Tabs(tabs) => tabs.values().filter_map(|t| t.body.layout.as_ref()).for_each(|l| placed_charts_of_layout(l, out)),
    }
}
