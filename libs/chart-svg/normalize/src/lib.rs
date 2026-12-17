//! The project fold (spec § 9): the project seam ([`ProjectFiles`], [`refs`]), the `extends:`
//! resolver ([`extends::fold_extends`]), the meta walk ([`meta::merged_patch`]), the layout facts
//! ([`index::LayoutFacts`]), the hoist, and the nested-board style scope, chained by
//! [`compile::compile_structure`] and [`compile::compile`]. Each pass has a Python oracle fixture
//! named in its module or its test.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod authoring_warnings;
mod board_files;
mod board_warnings;
mod canvas;
mod chart_shapes;
pub mod cache;
pub mod chart_checks;
pub mod compile;
mod compose;
pub mod constraints;
mod custom;
pub mod daterange;
pub mod deps;
mod dialect_layer_checks;
pub mod expressions;
pub mod extends;
mod external;
mod extra_field;
pub mod files;
pub mod fill;
mod stage;
pub mod grammar;
#[cfg(feature = "fixtures")]
pub mod fixtures;
mod font_checks;
pub mod focus;
pub mod format_checks;
pub mod document;
pub mod hoist;
pub mod geo_registry;
pub mod host_facts;
pub mod ids;
pub mod index;
pub mod label_anchors;
pub mod layer_axes;
mod text_checks;
mod timestamp_zone;
pub mod table_glyphs;
pub mod links;
pub mod lint;
pub mod locate;
mod markdown;
mod merge_warnings;
pub mod meta;
pub mod names;
mod palette_checks;
pub mod pathless;
pub mod public_id;
mod query_lints;
pub mod reference;
mod restated;
mod shipped_fonts;
mod restated_defaults;
mod restated_variables;
mod retired;
mod style_leaf_checks;
mod rhythm;
pub mod scope;
pub mod search;
mod shape;
pub mod slug;
pub mod sources;
pub mod sql;
pub mod time_zone;
pub mod tree;
mod undeclared_variables;
mod validation_hint;
pub mod values;
pub mod values_kinds;
mod regional_checks;
mod variable_checks;
pub mod variables;

pub use compile::{
    compile, compile_index, compile_or_refuse, compile_structure, wire_located, CompileError,
    CompiledBoard, Focus, HostInputs, Refusal, Structure,
};
pub use extends::{fold_extends, fragment_wire, FoldError, Folded, MetaLint, Notice};
pub use files::{refs, MemoryFiles, ProjectFiles, ReadError, RecordedFiles, Ref};
pub use hoist::{hoist_charts, BoardScope, HoistError};
pub use index::{BoardIndex, ChartFacts, DetailsFacts, FactsError, LayoutFacts, TabsFacts};
pub use locate::Source;
pub use meta::{find_meta_files, merged_patch, MergeWarning, Merged, RestatedError};
pub use pathless::{compile_text_or_refuse, wire_refusal as pathless_wire_refusal};
pub use search::{board_facts, BoardFacts, ChartFact, QueryFact, INDEX_VERSION};
pub use slug::slugify;
pub use sources::SourceRegistry;
pub use sql::{QueryFacts, SqlFacts};
pub use time_zone::SourceZone;
pub use variables::{FactsDefault, VariableFacts};
