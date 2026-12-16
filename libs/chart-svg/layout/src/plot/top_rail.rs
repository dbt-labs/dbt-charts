//! A horizontal stack's row rail: the series named in a strip above the plot, or below it, each label centered on its
//! series' segment of the category row nearest the strip. The concat stacks the strip `spacing` past the plot pane's own
//! ink on that edge, and the text's overhang above a top strip is what the title stacks on.

use bind::bound::{Orient, Pos, Plane};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Node, Role};

use crate::contract::{mark_group, series_label_attrs, SERIES_KEY};
use crate::geom::{Insets, Size};
use crate::plot::endpoint_rail::Face;
use crate::plot::points::linear;
use crate::plot::value_axis::pixel;

/// The strip's vertical geometry: the one law the engine's [`RowRail`] shares.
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

    /// How far the strip reaches past the plot's edge it stands on, when the plot pane's own ink reaches `pane` past it.
    pub fn reach(&self, pane: f64) -> f64 {
        pane + self.spacing + self.height + self.overhang
    }

    /// The labels' baseline for a strip under a plot whose bottom edge is at `plot_bottom`.
    pub fn baseline_below(&self, plot_bottom: f64, pane: f64) -> f64 {
        plot_bottom + pane + self.spacing + self.overhang + self.text_dy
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

pub struct RowRail<'a> {
    face: Face<'a>,
    plane: &'a Plane,
    strip: RailStrip,
}

impl<'a> RowRail<'a> {
    /// The rail of a horizontal plot that names its series on one; `None` for any other plot.
    pub fn of(plane: &'a Plane, width: f64) -> Result<Option<Self>, Diagnostic> {
        let Some(rail) = plane.naming().rail.as_ref().filter(|_| plane.orient() == Orient::Horizontal) else { return Ok(None) };
        let face = Face::of(rail, width)?;
        let strip = RailStrip::new(rail.strip_height, rail.label_offset, face.size);
        Ok(Some(RowRail { face, plane, strip }))
    }

    /// The plot gutters `axes` with the strip's room on the edge it stands on, past `headers` above the plot.
    pub fn widen(&self, axes: Insets, headers: f64) -> Insets {
        if self.below() {
            Insets { bottom: self.strip.reach(axes.bottom), ..axes }
        } else {
            Insets { top: self.strip.reach(axes.top.max(headers)), ..axes }
        }
    }

    fn below(&self) -> bool {
        self.plane.naming().rail.as_ref().is_some_and(|rail| rail.below)
    }

    /// The labels in the card's coordinates, around a plot of `size` at `origin` whose pane's ink reaches `axes` past it, and
    /// `headers` above it.
    pub fn labels(&self, (origin, size): ((f64, f64), Size), axes: Insets, headers: f64, fonts: &FontBook) -> Result<Vec<Node>, Diagnostic> {
        let plane = self.plane;
        let Some((base, [datums])) = plane.layers().first().map(|base| (base, base.panels.as_slice())) else { return Err(diag::err_internal("a top rail stands over one panel of bars")) };
        let y = &linear(&plane.y()[base.y_scale], "y")?.domain;
        let at = |value: f64| origin.0 + pixel(y, value, 0.0, size.width);
        let rail = self.face.rail();
        let baseline = if self.below() { self.strip.baseline_below(origin.1 + size.height, axes.bottom) } else { self.strip.baseline(origin.1, axes.top.max(headers)) };
        let row = if self.below() { datums.iter().filter_map(|datum| match datum.x { Pos::Band(band) => Some(band), _ => None }).max().unwrap_or(0) } else { 0 };
        let mut labels = Vec::new();
        // A segment holding no positive value is not named.
        for end in &rail.ends {
            let Some(datum) = datums.iter().find(|datum| datum.defined && datum.series == end.series && matches!(datum.x, Pos::Band(band) if band == row) && datum.y1 > datum.y0) else { continue };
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
