//! The root patch between the passes of `compile_structure`. Each pass takes the stage before it
//! and returns the next, so the compiler holds the order: a pass cannot read a patch an earlier
//! pass has not finished, and the checks that read one see it through `Deref`, never changing it.

use board_model::board::Board;
use board_model::ids::BoardId;
use model_core::Leaf;
use std::marker::PhantomData;
use std::ops::Deref;

type Patch = <Board as Leaf>::Patch;

/// The root patch, after the pass `S` names.
pub(crate) struct Stage<S> {
    patch: Patch,
    after: PhantomData<S>,
}

/// Charts and queries lifted into the root's maps; nothing filled yet.
pub(crate) struct Hoisted;
/// `fill_queries` ran: a values query holds its rows.
pub(crate) struct Queried;
/// `fill_nested` ran and the board file's own id is back: every constant and inherited leaf is set.
pub(crate) struct Filled;
/// Narrowed to its `chart_focus` or its focused item, when it has one.
pub(crate) struct Focused;
/// `fill_ids` ran: the root and every nested board hold their ids.
pub(crate) struct Identified;

impl<S> Stage<S> {
    /// The patch a pass has finished: only the pass that produces `S` calls this.
    pub(crate) fn new(patch: Patch) -> Self {
        Self {
            patch,
            after: PhantomData,
        }
    }

    pub(crate) fn into_patch(self) -> Patch {
        self.patch
    }
}

impl<S> Deref for Stage<S> {
    type Target = Patch;
    fn deref(&self) -> &Patch {
        &self.patch
    }
}

impl Stage<Filled> {
    /// The board file's own id, which the fold drops (a template's is not inherited).
    pub(crate) fn with_id(mut self, id: Option<BoardId>) -> Self {
        self.patch.body.id = id;
        self
    }

    /// The host's `chart_focus`, which narrows the board after the warnings judge the whole of it.
    pub(crate) fn with_chart_focus(mut self, chart: board_model::ids::ChartId) -> Self {
        self.patch.chart_focus = model_core::Tri::Value(chart);
        self
    }
}

impl Stage<Focused> {
    /// A focused item's board takes the id the board as written gave it, which the narrowing's
    /// lost title would otherwise change for the boards nested in it.
    pub(crate) fn with_id_if_unset(mut self, id: Option<BoardId>) -> Self {
        if self.patch.body.id.is_none() {
            self.patch.body.id = id;
        }
        self
    }
}
