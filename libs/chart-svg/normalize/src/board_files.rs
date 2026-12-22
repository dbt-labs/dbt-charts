//! A layout item that names a board file (`rows: [b.yml]`) becomes the nested board that file
//! holds: the file is read anchored at the
//! placing board's directory, its own refs anchor at its own directory, and what it declares
//! (charts, queries, source, variables) is then an ordinary nested board's, so hoisting, ownership
//! and tree-position ids apply to it unchanged. A board file that is a cycle, is missing, or
//! declares charts or queries and is placed a second time, is refused by Python's code. A nested
//! board's `extends:` is inert, as in Python: it is not folded here.
//!
//! A templated path (`parts/{{ brand }}.yml`) is rendered from the declared defaults of the
//! variables in scope, as Python's `resolve_jinja_template(strict=False)` does: the board's own and
//! those of every enclosing board, so a path is fixed at compile time. A markdown page is read as
//! the board its text makes, under the document style.
//!
//! A placement this pass does not read (a file that does not parse or holds no content) is left a
//! file name, and the layout facts refuse it by name.

use crate::external::{dir_of, External, Imports};
use crate::hoist::HoistError;
use crate::index::is_board_file;
use crate::variables::Var;
use board_model::board::layout::{LayoutPatch, LayoutItemPatch, NestedBoardPatch};
use board_model::board::{Board, BoardBodyPatch, HtmlPolicy};
use board_model::ids::{ChartId, ItemId};
use diagnostic::diag;
use model_core::{parse, Spell, Tri};
use project::ProjectPath;
use std::collections::BTreeMap;

/// The default of every variable in scope, by name: what a templated import path reads.
pub(crate) type Defaults = BTreeMap<String, serde_json::Value>;

/// `scope` with the variables a board declares added, the nearer declaration winning, as Python's
/// `parent_variables` (a variable with no default adds nothing).
pub(crate) fn declare<'a>(
    scope: &Defaults,
    variables: impl IntoIterator<Item = (&'a String, Var<'a>)>,
) -> Defaults {
    let mut declared = scope.clone();
    declared.extend(
        variables
            .into_iter()
            .filter_map(|(name, var)| Some((name.clone(), var.default?.spell()))),
    );
    declared
}

/// Replaces every board-file placement of `layout`, at any depth, with the board it names. `at` is
/// the tree position of the board that holds `layout`, `path` its authored path, and `chain` the
/// files being inlined, the root first. `scope` is the defaults of the variables the board that
/// holds `layout` can see.
pub(crate) fn inline(
    layout: &mut LayoutPatch,
    at: &ItemId,
    path: &str,
    scope: &Defaults,
    chain: &mut Vec<ProjectPath>,
    external: &External,
    imports: &mut Imports,
) -> Result<(), HoistError> {
    let under = |segment: String| match path {
        "" => segment,
        _ => format!("{path}.{segment}"),
    };
    let mut each = |pos: ItemId, item_path: String, item: &mut LayoutItemPatch| match item {
        LayoutItemPatch::Chart(name) if is_board_file(name.as_str()) => {
            let written = name.as_str();
            let rendered = template::render_import_path(written, scope).map_err(|e| {
                HoistError::refused(diag::err_board_import_unresolved(written, e.message))
            })?;
            match read(&rendered, &pos, &item_path, scope, chain, external, imports)? {
                Some(nested) => {
                    if crate::board_warnings::fragmenting_body(&nested.body) {
                        imports.prose.insert(pos.clone());
                    }
                    imports.boards.insert(pos);
                    *item = LayoutItemPatch::Board(nested);
                }
                // The layout facts refuse the file by the name it rendered to.
                None if rendered != written => {
                    *name = ChartId::try_from(rendered.as_str()).map_err(|e| {
                        HoistError::refused(diag::err_board_import_unresolved(written, e.to_string()))
                    })?;
                }
                None => {}
            }
            Ok(())
        }
        LayoutItemPatch::Board(nested) => {
            let here = declare(scope, nested.body.variables.declared.iter().map(|(n, v)| (n, v.into())));
            match &mut nested.body.layout {
                Some(l) => inline(l, &pos, &item_path, &here, chain, external, imports),
                None => Ok(()),
            }
        }
        _ => Ok(()),
    };
    match layout {
        LayoutPatch::Rows(items) => items
            .iter_mut()
            .enumerate()
            .try_for_each(|(i, it)| each(at.key("rows").index(i), under(format!("rows.{i}")), it)),
        LayoutPatch::Cols(items) => items
            .iter_mut()
            .enumerate()
            .try_for_each(|(i, it)| each(at.key("cols").index(i), under(format!("cols.{i}")), it)),
        LayoutPatch::Grid(g) => g
            .items
            .iter_mut()
            .flatten()
            .enumerate()
            .filter_map(|(i, cell)| Some((i, cell.item.as_mut()?)))
            .try_for_each(|(i, it)| {
                each(at.key("grid").key("items").index(i).key("item"), under(format!("grid.items.{i}")), it)
            }),
        LayoutPatch::Tabs(t) => t
            .iter_mut()
            .enumerate()
            .try_for_each(|(i, (label, tab))| {
                let pane = at.key("tabs").index(i);
                let here = declare(scope, tab.body.variables.declared.iter().map(|(n, v)| (n, v.into())));
                let Some(l) = tab.body.layout.as_mut() else { return Ok(()) };
                inline(l, &pane, &under(format!("tabs.{label}")), &here, chain, external, imports)
            }),
    }
}

/// The board `name` holds, placed from the file at the end of `chain`; `None` for a placement this
/// pass leaves to the layout facts.
fn read(
    name: &str,
    at: &ItemId,
    path_here: &str,
    scope: &Defaults,
    chain: &mut Vec<ProjectPath>,
    external: &External,
    imports: &mut Imports,
) -> Result<Option<NestedBoardPatch>, HoistError> {
    let Some(placer) = chain.last() else {
        return Ok(None);
    };
    let dir = dir_of(placer).to_string();
    let root_dir = chain.first().map_or("", dir_of).to_string();
    let Ok(path) = ProjectPath::anchored(&dir, name) else {
        return Ok(None);
    };
    if let Some(at) = chain.iter().position(|p| *p == path) {
        let cycle: Vec<&str> = chain
            .iter()
            .skip(at)
            .chain([&path])
            .map(ProjectPath::as_str)
            .collect();
        return Err(HoistError::Cycle(Box::new(diag::err_board_import_cycle(
            cycle.join(" -> "),
        ))));
    }
    let (path, mut node) = external
        .open_board(name, &dir, name)
        .map_err(|e| match chain.len() {
            // A path in the root file only: a range is resolved against it alone.
            1 => crate::external::located(e, path_here.to_string()),
            _ => e,
        })?;
    if crate::shape::refuse(&node).is_err() || crate::names::refuse(&node, false).is_err() {
        return Ok(None);
    }
    external.resolve_refs(&mut node, &path, imports, "")?;
    let deps = crate::expressions::apply(&mut node, external.values).map_err(HoistError::File)?;
    imports.expressions.extend(deps);
    let parsed = parse::<Board>(&node, None);
    let regional = parsed.twin.regional;
    let mut body = parsed.twin.body;
    if !parsed.errors.is_empty() || !crate::hoist::has_content!(body) {
        return Ok(None);
    }
    if crate::markdown::is_markdown(&path) {
        crate::markdown::with_placed_document_style(&mut body.style);
    }
    // A placed file is its own board: it never takes the placing board's `html_policy`.
    body.html_policy.get_or_insert(HtmlPolicy::Escaped);
    if !matches!(body.details, Tri::Unset) {
        return Err(HoistError::NotYet(format!(
            "{path}: an imported board that sets details: is not ported yet"
        )));
    }
    if dir_of(&path) != root_dir && declares(&body) {
        return Err(HoistError::NotYet(format!(
            "{path}: an imported board in another directory that declares charts, queries or a \
             source is not ported yet"
        )));
    }
    if names(&body) {
        // Python names the spot only for a placement written in the file being compiled.
        let by = match chain.len() {
            1 => format!("{placer} at {path_here}"),
            _ => placer.to_string(),
        };
        if let Some(first) = imports.placed.get(&path) {
            return Err(HoistError::refused(diag::err_board_file_placed_twice(
                path.as_str(),
                first.as_str(),
                by,
            )));
        }
        imports.placed.insert(path.clone(), by);
    }
    imports.board_dirs.insert(at.clone(), dir_of(&path).to_string());
    imports.board_files.insert(at.clone(), path.clone());
    chain.push(path);
    let here = declare(scope, body.variables.declared.iter().map(|(n, v)| (n, v.into())));
    let inlined = match &mut body.layout {
        Some(l) => inline(l, at, path_here, &here, chain, external, imports),
        None => Ok(()),
    };
    chain.pop();
    inlined?;
    Ok(Some(NestedBoardPatch {
        regional,
        body,
        ..NestedBoardPatch::default()
    }))
}

/// Whether a board, or a board written inline in its layout, holds anything whose relative paths
/// anchor at its own directory.
fn declares(body: &BoardBodyPatch) -> bool {
    names(body) || !matches!(body.source, Tri::Unset) || inline_boards(body, declares)
}

/// Whether a board, or a board written inline in its layout, declares a chart or a query: names
/// the whole board shares.
fn names(body: &BoardBodyPatch) -> bool {
    !body.charts.is_empty() || !body.queries.is_empty() || inline_boards(body, names)
}

/// Whether `holds` is true of a board written inline in the layout of `body`.
fn inline_boards(body: &BoardBodyPatch, holds: fn(&BoardBodyPatch) -> bool) -> bool {
    body.layout.as_ref().is_some_and(|l| layout_holds(l, holds))
}

fn layout_holds(layout: &LayoutPatch, holds: fn(&BoardBodyPatch) -> bool) -> bool {
    let nested =
        |item: &LayoutItemPatch| matches!(item, LayoutItemPatch::Board(n) if holds(&n.body));
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => items.iter().any(nested),
        LayoutPatch::Grid(g) => g
            .items
            .iter()
            .flatten()
            .filter_map(|c| c.item.as_ref())
            .any(nested),
        LayoutPatch::Tabs(t) => t
            .values()
            .any(|tab| holds(&tab.body)),
    }
}
