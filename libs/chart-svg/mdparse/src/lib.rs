//! The markdown parser: text to the `types` AST. Reads no font, writes no markup; `mdsvg` renders
//! the tree and `normalize` reads it for warnings and image URLs.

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

pub mod anchor;
pub mod parser;
pub mod types;

pub use parser::parse;
