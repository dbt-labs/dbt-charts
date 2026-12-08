//! A horizontal stack's top rail: the series named in a strip above the plot (`TopRail`, `horizontal.rs`), each label
//! centered on its series' segment of the top category row. The concat stacks the strip `spacing` above the plot pane's
//! own top ink, and the text's overhang above the strip is what the title stacks on.

use bind::bound::{Orient, Pos, Plane};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Node, Role};

use crate::contract::{mark_group, series_label_attrs, SERIES_KEY};
use crate::geom::Size;
use crate::plot::endpoint_rail::Face;
use crate::plot::points::linear;
use crate::plot::value_axis::pixel;

/// The strip's vertical geometry: the one law the engine's [`TopRail`] shares.
pub struct RailStrip {
    pub height: f64,
    pub spacing: f64,
    /// The drawn baseline below the strip's top edge.
    text_dy: f64,
    /// The text's ink above the strip's top edge, if any.
    overhang: f64,
}

impl RailStrip {
    pub fn new(height: f64, spacing: f64, font_size: f64) -> Self {
        let text_dy = height / 2.0 + (-0.21 * font_size).round();
        let overhang = ((0.8 * font_size).round() - text_dy).max(0.0);
        RailStrip { height, spacing, text_dy, overhang }
    }

    /// How far the strip reaches above the plot when the plot pane's own ink reaches `pane` above it.
    pub fn reach(&self, pane: f64) -> f64 {
        pane + self.spacing + self.height + self.overhang
    }

    /// The labels' baseline for a plot whose top edge is at `plot_top`.
    pub fn baseline(&self, plot_top: f64, pane: f64) -> f64 {
        plot_top - (pane + self.spacing + self.height) + self.text_dy
    }
}

/// Where a segment's label centers: the midpoint of its two ends.
pub fn segment_mid(start: f64, end: f64) -> f64 {
    (start + end) / 2.0
}

pub struct TopRail<'a> {
    face: Face<'a>,
    plane: &'a Plane,
    strip: RailStrip,
}

impl<'a> TopRail<'a> {
    /// The rail of a horizontal plot that names its series on one; `None` for any other plot.
    pub fn of(plane: &'a Plane, width: f64) -> Result<Option<Self>, Diagnostic> {
        let Some(rail) = plane.naming().rail.as_ref().filter(|_| plane.orient() == Orient::Horizontal) else { return Ok(None) };
        let face = Face::of(rail, width)?;
        let strip = RailStrip::new(rail.strip_height, rail.label_offset, face.size);
        Ok(Some(TopRail { face, plane, strip }))
    }

    /// How far the strip reaches above the plot when the plot pane's own ink reaches `pane` above it.
    pub fn reach(&self, pane: f64) -> f64 {
        self.strip.reach(pane)
    }

    /// The labels in the card's coordinates, over a plot of `size` at `origin` whose pane's ink reaches `pane` above it.
    pub fn labels(&self, (origin, size): ((f64, f64), Size), pane: f64, fonts: &FontBook) -> Result<Vec<Node>, Diagnostic> {
        let plane = self.plane;
        let Some((base, [datums])) = plane.layers().first().map(|base| (base, base.panels.as_slice())) else { return Err(diag::err_internal("a top rail stands over one panel of bars")) };
        let y = &linear(&plane.y()[base.y_scale], "y")?.domain;
        let at = |value: f64| origin.0 + pixel(y, value, 0.0, size.width);
        let rail = self.face.rail();
        let baseline = self.strip.baseline(origin.1, pane);
        let mut labels = Vec::new();
        // The top row is the band nearest the strip; a segment holding no positive value is not named.
        for end in &rail.ends {
            let Some(datum) = datums.iter().find(|datum| datum.defined && datum.series == end.series && matches!(datum.x, Pos::Band(0)) && datum.y1 > datum.y0) else { continue };
            let name = plane.series()[end.series].display.as_str();
            let attrs = Attrs::new().set("text-anchor", "middle").vega("font-family", self.face.family.as_str()).num("font-size", self.face.size).set("font-weight", self.face.weight.as_str()).set("font-style", "normal").set(SERIES_KEY, plane.rail_key(end.series)).set("fill", Face::fill(end));
            let attrs = match rail.field.as_deref() {
                Some(field) => attrs.extend(series_label_attrs(field, name).map_err(diag::err_internal)?),
                None => attrs,
            };
            labels.push(crate::text::plain(fonts, Role::Label, (segment_mid(at(datum.y0), at(datum.y1)), baseline), self.face.press(attrs, name), name).map_err(diag::err_internal)?);
        }
        match rail.field {
            Some(_) => Ok(vec![mark_group("text", "concat_0_marks", labels).map_err(diag::err_internal)?]),
            None => Ok(labels),
        }
    }
}
