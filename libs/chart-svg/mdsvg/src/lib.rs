//! A layout that emits `scene::Element` nodes from `mdparse`'s Markdown tree,
//! measured through the `measure` crate. `print` is the only serializer; this
//! crate writes no markup and escapes nothing. See `docs/laws-board.md`'s
//! `## mdsvg crate` section for the module layout.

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

pub mod card;
pub mod css;
pub mod expat;
mod expat_codecs;
mod expat_names;
pub mod highlight;
pub mod images;
pub mod markdown_fence;
pub mod pygments_data;
pub mod pygments_json;
pub mod pygments_lexer;
pub mod pygments_lexers;
pub mod pygments_re;
pub mod pygments_yaml;
pub mod raw_html;
pub mod renderer;
pub mod style;
pub mod utils;

pub use renderer::{indented, indented_nodes, render, RenderResult, StyleScope, SVGRenderer};
pub use style::Style;
