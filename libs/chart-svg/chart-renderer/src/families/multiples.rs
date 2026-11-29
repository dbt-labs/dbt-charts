//! Reads the panel budget's inputs off chart-renderer's `Payload`; the law is `layout::facet::budget`.

use layout::facet::budget::facet_panel_width;

/// The width each panel draws at: [`facet_panel_width`] while it is positive.
/// A zero width, like no width at all, reads as unset in the spec
/// (`_apply_facet_layout` stamps `unit["width"]` for `width > 0`, and Vega-Lite
/// treats a falsy one as absent), which leaves each panel the theme's default
/// view width for its x scale.
pub fn panel_width(
    payload: &crate::Payload,
    panel_cols: usize,
    has_mirror: bool,
    extra_axis_px: f64,
    x_scale: crate::ViewScale,
) -> Result<f64, String> {
    let declared = facet_panel_width(payload.width, panel_cols, has_mirror, extra_axis_px);
    if declared > 0.0 {
        return Ok(declared);
    }
    crate::view_width(0.0, payload.board_style.as_ref(), x_scale)
}
