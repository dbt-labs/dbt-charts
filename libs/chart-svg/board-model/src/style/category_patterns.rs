//! The board-level category-to-pattern binding, the pattern sibling of `category_colors`.

use crate::names::PatternMotifName;
use indexmap::IndexMap;
use model_derive::Model;

/// Value-to-motif assignments for one data field, shared by every chart.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct CategoryPatternBinding {
    /// Data value to pattern motif (`hatch-45`, `bluenoise-dots`). A value not listed draws flat in its series color.
    pub values: IndexMap<String, PatternMotifName>,
}
