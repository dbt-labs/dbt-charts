//! The map families on layout, and the Vega projection law they draw through (`vega`, `projection`): its one
//! copy, which chart-renderer's geo families and custom d3-geo chart import.

pub mod geoshape;
pub mod point_map;
pub mod projection;
pub mod vega;

use diagnostic::{diag, Diagnostic};
use scene::Node;

use crate::board::band::TitleShift;
use crate::family::{Constraints, Layout};
use crate::geom::{Insets, Rect};
use crate::title::ChartTitle;

/// A map card's layout under the D-45 contract, `geoshape`'s and `point_map`'s: `at(height, pad, lift)` plans and draws
/// the map at the height the constraints resolve to, inside `pad`, with its title raised `lift` from the padded top,
/// giving its plot, its `<svg>` and its warnings. The `band` is the `cols` row's title shift ([`TitleShift::padded`]):
/// the card is `body_dy` taller and its plot as tall as unshifted; a shift with no title to move is an internal error.
/// The least height is the card's vertical padding and the title band: a legend taller than the plot still draws, as
/// production draws it, and the projection fits any plot. A map decides nothing a later pass must keep (its legend's
/// side is bound).
pub(super) fn lay_out_map(
    c: &Constraints<()>,
    family: &str,
    id: &str,
    (pad, natural_height): ((f64, f64, f64, f64), f64),
    title: Option<&ChartTitle>,
    at: impl FnOnce(f64, (f64, f64, f64, f64), f64) -> Result<(Rect, Node, Vec<Diagnostic>), Diagnostic>,
) -> Result<Layout<()>, Diagnostic> {
    c.align.refuse_unhonored(family)?;
    let shift = c.band.unwrap_or_default();
    if shift != TitleShift::default() && title.is_none() {
        return Err(diag::err_internal(format!("{family} {id} is given a title shift with no title block to move")));
    }
    let (pad, lift) = shift.padded(pad);
    let min_height = pad.2 + pad.3 + title.map_or(0.0, |title| title.band.height());
    let height = c.height.resolve(id, natural_height + shift.body_dy, min_height)?;
    let (plot, node, diagnostics) = at(height, pad, lift)?;
    let insets = Insets { top: plot.y, right: c.width - plot.x - plot.width, bottom: height - plot.y - plot.height, left: plot.x };
    Ok(Layout { nodes: vec![node], data_box: plot, insets, min_height, title: title.map(|title| title.metrics), decisions: (), diagnostics })
}
