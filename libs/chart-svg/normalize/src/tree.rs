//! The boards nested in a layout, seen through what the passes over the merged root read of them.
//! A tab's pane is a nested board like any other.

use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::board::layout::NestedBoardPatch;
use board_model::regional::RegionalPatch;
use board_model::board::value::VisiblePatch;
use board_model::variable::VariablePatch;
use indexmap::IndexMap;
use model_core::Tri;

/// One nested board or tab.
pub struct Nested<'a> {
    pub title: Option<&'a str>,
    pub text: Option<&'a str>,
    pub visible: Option<&'a VisiblePatch>,
    pub regional: Option<&'a RegionalPatch>,
    pub variables: Option<&'a IndexMap<String, VariablePatch>>,
}

/// Every board and tab below `layout`, outermost first.
pub fn nested(layout: &LayoutPatch) -> Vec<Nested<'_>> {
    let mut out = Vec::new();
    walk(layout, &mut out);
    out
}

fn board<'a>(
    nested: &'a NestedBoardPatch,
    visible: Option<&'a VisiblePatch>,
    out: &mut Vec<Nested<'a>>,
) {
    let body = &nested.body;
    out.push(Nested {
        title: match &body.title {
            Tri::Value(t) => Some(t.as_str()),
            _ => None,
        },
        text: match &body.text {
            Tri::Value(t) => Some(t.as_str()),
            _ => None,
        },
        visible,
        regional: match &nested.regional {
            Tri::Value(r) => Some(r),
            _ => None,
        },
        variables: Some(&body.variables.declared),
    });
    if let Some(inner) = &body.layout {
        walk(inner, out);
    }
}

fn walk<'a>(layout: &'a LayoutPatch, out: &mut Vec<Nested<'a>>) {
    let item = |item: &'a LayoutItemPatch, out: &mut Vec<Nested<'a>>| {
        if let LayoutItemPatch::Board(b) = item {
            let visible = match &b.visible {
                Tri::Value(v) => Some(v),
                _ => None,
            };
            board(b, visible, out);
        }
    };
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => {
            items.iter().for_each(|i| item(i, out))
        }
        LayoutPatch::Grid(g) => g
            .items
            .iter()
            .flatten()
            .filter_map(|cell| cell.item.as_ref())
            .for_each(|i| item(i, out)),
        LayoutPatch::Tabs(t) => t.values().for_each(|tab| board(tab, None, out)),
    }
}
