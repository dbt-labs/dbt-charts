//! The map families on layout, and the Vega projection law they draw through (`vega`, `projection`): its one
//! copy.

pub mod geoshape;
pub mod point_map;
pub mod projection;
pub mod simplify;
pub mod vega;

use board_model::facet::FontWeightValue;
use board_model::style::legend::LegendStyleBase;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::Node;

use scene::{PathCommand, PathData};

use crate::board::band::TitleShift;
use crate::family::{Constraints, Layout};
use crate::geom::{Insets, Rect};
use crate::title::ChartTitle;

/// A projected point to a hundredth of a pixel: two regions' points that round alike are one vertex.
pub(super) type PointKey = (i64, i64);

pub(super) fn point_key((x, y): (f64, f64)) -> PointKey {
    ((x * 100.0).round() as i64, (y * 100.0).round() as i64)
}

/// The edge from `a` to `b` whichever way a region walks it, so two neighbors share one key; none for a repeated point, which is
/// no edge.
pub(super) fn edge_key(a: (f64, f64), b: (f64, f64)) -> Option<(PointKey, PointKey)> {
    let (a, b) = (point_key(a), point_key(b));
    (a != b).then(|| if a < b { (a, b) } else { (b, a) })
}

/// Every edge `d` draws, in order, a curve or an arc as its chord.
pub(super) fn path_edges(d: &PathData) -> Vec<((f64, f64), (f64, f64))> {
    let (mut edges, mut start, mut at) = (Vec::new(), (0.0, 0.0), (0.0, 0.0));
    for command in d.commands() {
        let to = match *command {
            PathCommand::M(x, y) => {
                (start, at) = ((x, y), (x, y));
                continue;
            }
            PathCommand::Z => start,
            PathCommand::L(x, y) | PathCommand::C(.., x, y) | PathCommand::A { x, y, .. } => (x, y),
        };
        edges.push((at, to));
        at = to;
    }
    edges
}

/// A map card's layout under the D-45 contract, `geoshape`'s and `point_map`'s: `at(height, pad, lift)` plans and draws
/// the map at the height the constraints resolve to, inside `pad`, with its title raised `lift` from the padded top,
/// giving its plot, its `<svg>` and its warnings. The `band` is the `cols` row's title shift ([`TitleShift::padded`]):
/// the card is `body_dy` taller and its plot as tall as unshifted; a shift with no title to move is an internal error.
/// The least height is the card's vertical padding and the title band: a legend taller than the plot still draws, and the projection fits any plot. A map decides nothing a later pass must keep (its legend's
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
    Ok(Layout { nodes: vec![node], data_box: plot, insets, min_height, title: title.map(|title| title.metrics), decisions: (), diagnostics, wheel: None })
}

/// A legend's label face as the engine's measurer weighs it: what a strip key, a baseline size key and a named point set their
/// text in.
pub(super) struct LabelFace {
    family: String,
    size: f64,
    weight: String,
    color: String,
    features: Vec<String>,
    axis: Option<f32>,
}

impl LabelFace {
    pub(super) fn of(base: &LegendStyleBase) -> Result<Self, Diagnostic> {
        let font = &base.label.element.font;
        let weight = crate::families::failed::Weight::of(&font.weight).attr();
        let axis = measure::fonts::css_weight_axis(&weight).map_err(diag::err_internal)?;
        Ok(Self { family: font.family.as_ref().to_string(), size: font.size, weight, color: font.color.as_ref().to_string(), features: font.features.iter().map(|feature| feature.as_str().to_string()).collect(), axis })
    }

    /// This face in the board's body `weight`.
    pub(super) fn body(self, weight: &FontWeightValue) -> Result<Self, Diagnostic> {
        let weight = crate::families::failed::Weight::of(weight).attr();
        let axis = measure::fonts::css_weight_axis(&weight).map_err(diag::err_internal)?;
        Ok(Self { weight, axis, ..self })
    }

    pub(super) fn advance(&self, book: &FontBook, text: &str) -> Result<f64, String> {
        book.run(text, &measure::shaped::Font { family: &self.family, size: self.size, weight: self.axis, italic: false, features: &self.features }).map(|run| run.advance)
    }

    pub(super) fn face(&self) -> crate::plot::strip_key::Face<'_> {
        crate::plot::strip_key::Face { family: &self.family, size: self.size, weight: &self.weight, color: &self.color, features: &self.features }
    }

    /// `body` as a label with its baseline at `at`, ending there when `end_anchored`.
    pub(super) fn text(&self, book: &FontBook, at: (f64, f64), body: &str, end_anchored: bool) -> Result<Node, String> {
        let attrs = scene::Attrs::new().vega("font-family", self.family.as_str()).num("font-size", self.size).set("font-weight", self.weight.as_str()).set("fill", self.color.as_str()).font_features(&self.features);
        let attrs = if end_anchored { attrs.set("text-anchor", "end") } else { attrs };
        let ink = crate::text::line_ink(at, self.advance(book, body)?, self.size, if end_anchored { "end" } else { "start" });
        Ok(Node::text(scene::Role::Label, at, attrs, body, ink))
    }
}

/// Vega's `circle` symbol radius for a mark of area `size`: its bounding square's, `sqrt(size) / 2`, not d3-shape's disc.
pub fn symbol_radius(size: f64) -> f64 {
    size.sqrt() / 2.0
}
