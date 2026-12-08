//! Board ids by tree position: the pass that writes onto the merged root the ids
//! [`LayoutFacts::board_ids`] holds, as Python's normalize gives them to its boards.
//!
//! A nested board's authored `id:` does not survive: Python names the board by where it sits, and
//! reads the authored one only for the variable of a collapsible board, which the layout facts
//! already hold.

use crate::index::{FactsError, LayoutFacts};
use crate::stage::{Focused, Identified, Stage};
use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::board::BoardBodyPatch;
use board_model::ids::{BoardId, ItemId};

/// Writes `facts.board_ids` onto the root and every nested board of `patch`.
pub(crate) fn fill_ids(patch: Stage<Focused>, facts: &LayoutFacts) -> Result<Stage<Identified>, FactsError> {
    let mut patch = patch.into_patch();
    let root = ItemId::root();
    patch.body.id = Some(id_at(facts, &root)?);
    if let Some(l) = &mut patch.body.layout {
        layout(l, facts, &root)?;
    }
    Ok(Stage::new(patch))
}

fn id_at(facts: &LayoutFacts, pos: &ItemId) -> Result<BoardId, FactsError> {
    let no_id = || FactsError::NoBoardId { pos: pos.clone() };
    let id = facts.board_ids.get(pos).ok_or_else(no_id)?;
    BoardId::try_from(id.as_str()).map_err(|_| no_id())
}

fn layout(l: &mut LayoutPatch, facts: &LayoutFacts, pos: &ItemId) -> Result<(), FactsError> {
    match l {
        LayoutPatch::Rows(items) => {
            let base = pos.key("rows");
            items
                .iter_mut()
                .enumerate()
                .try_for_each(|(i, item)| self::item(item, facts, &base.index(i)))
        }
        LayoutPatch::Cols(items) => {
            let base = pos.key("cols");
            items
                .iter_mut()
                .enumerate()
                .try_for_each(|(i, item)| self::item(item, facts, &base.index(i)))
        }
        LayoutPatch::Grid(g) => {
            let base = pos.key("grid").key("items");
            for (i, cell) in g.items.iter_mut().flatten().enumerate() {
                if let Some(it) = &mut cell.item {
                    self::item(it, facts, &base.index(i).key("item"))?;
                }
            }
            Ok(())
        }
        LayoutPatch::Tabs(t) => {
            let base = pos.key("tabs");
            for (i, tab) in t.values_mut().enumerate() {
                board(&mut tab.body, facts, &base.index(i))?;
            }
            Ok(())
        }
    }
}

fn item(
    item: &mut LayoutItemPatch,
    facts: &LayoutFacts,
    pos: &ItemId,
) -> Result<(), FactsError> {
    match item {
        LayoutItemPatch::Board(nested) => board(&mut nested.body, facts, pos),
        _ => Ok(()),
    }
}

fn board(body: &mut BoardBodyPatch, facts: &LayoutFacts, pos: &ItemId) -> Result<(), FactsError> {
    body.id = Some(id_at(facts, pos)?);
    match &mut body.layout {
        Some(l) => layout(l, facts, pos),
        None => Ok(()),
    }
}
