//! The custom chart: its template render (`template`), the allowlist a template's output must pass,
//! its id scoping, the link-scheme law its `<a href>` is held to, and the `d3` namespace a template
//! reads (`d3`: scales, shapes, layouts, geo and time over the `d3rs` ports and layout's path and
//! projection laws).

pub mod allowlist;
pub mod d3;
mod d3_geo;
mod d3_layouts;
mod d3_time;
pub mod family;
pub mod helper;
pub mod svg;
pub mod template;
