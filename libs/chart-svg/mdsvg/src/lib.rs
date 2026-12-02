//! Rust port of `libs/markdown-svg/src/mdsvg` (the Python `mdsvg` package): a
//! Markdown parser and a layout that emits `scene::Element` nodes, measured
//! through the `measure` crate. `print` is the only serializer; this crate
//! writes no markup and escapes nothing. The parser, CSS and highlight modules
//! are pinned against the Python library; see `docs/laws-board.md`'s
//! `## mdsvg crate` section for the module/function mapping table.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::indexing_slicing
    )
)]

pub mod css;
pub mod expat;
mod expat_codecs;
mod expat_names;
pub mod highlight;
pub mod images;
pub mod markdown_fence;
pub mod parser;
pub mod pygments_data;
pub mod pygments_json;
pub mod pygments_lexer;
pub mod pygments_lexers;
pub mod pygments_re;
pub mod pygments_yaml;
pub mod raw_html;
pub mod renderer;
pub mod style;
pub mod types;
pub mod unicode_unassigned;
pub mod utils;

pub use parser::parse;
pub use renderer::{indented, indented_nodes, render, RenderResult, StyleScope, SVGRenderer};
pub use style::Style;
pub use types::Document;
