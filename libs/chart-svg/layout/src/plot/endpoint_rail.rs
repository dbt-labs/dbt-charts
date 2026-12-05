//! A colored line's endpoint rail drawn as Vega draws it:
//! the series names in a pane right of the plot, each at its series' last value, spread
//! clear of one another by the cascade. A line draws on the rail unless its legend is placed; the rail narrows the plot by its pane and the gap
//! to it, and the canvas ends where the concat's own grid does ([`rail_concat`](super::rail::rail_concat)).

use std::collections::HashMap;

use bind::bound::{self, Plane, Rail};
use board_model::style::font::FontSlant;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Node, Role};

use crate::plot::constants::ENDPOINT_LABEL_LINE_HEIGHT_MULTIPLIER;
use crate::legend_view::{clear_control, LegendView};
use crate::contract::MoreSeries;
use crate::plot::rail::{place_rail_labels, plan_rail_labels, rail_label, rail_more_label, rail_pane_width, rail_reserved_lines, warn_rail_plan, Floor, RailFace, RailFold, RailLabel, RailPlan, RailPlacement};
use crate::text::line_height;
use crate::tier::WidthTier;

/// How a rail's names are typeset at the card's width: the one reading of the series label's type that the side rail and
/// a horizontal stack's top rail share.
pub struct Face<'a> {
    rail: &'a Rail,
    pub family: String,
    pub size: f64,
    pub weight: String,
    /// The label's `font-style`, painted as authored: the pane is measured at the upright face.
    pub style: &'static str,
}

impl<'a> Face<'a> {
    /// A tiny card names its series in a compact top legend instead of on a rail: the plan
    /// draws the plane bound with its rail off there (`legend::plane`), so a rail never reaches this at the tiny tier.
    pub fn of(rail: &'a Rail, width: f64) -> Result<Self, Diagnostic> {
        let tier = WidthTier::of(width);
        if tier == WidthTier::Tiny {
            return Err(diag::err_internal("a tiny card draws the plane bound with its rail off (`legend::plane`)"));
        }
        let font = &rail.font;
        let compact = tier == WidthTier::Narrow;
        let size = if compact { font.compact_size } else { font.font.size };
        let weight = bind::table::css_weight(if compact { &font.compact_weight } else { &font.font.weight });
        let family = font.font.family.as_ref().to_string();
        let style = if font.font.style == FontSlant::Normal { "normal" } else { "italic" };
        Ok(Face { rail, family, size, weight, style })
    }

    pub fn rail(&self) -> &'a Rail {
        self.rail
    }

    /// The ink of `end`'s label.
    pub fn fill(end: &bound::RailEnd) -> String {
        let (r, g, b, _) = end.ink;
        dbt_charts_color::rgb01_to_hex(r, g, b)
    }

    /// A click on a label does what a click on its legend entry does.
    pub fn press(&self, attrs: Attrs, name: &str) -> Attrs {
        match &self.rail.toggle {
            Some(toggle) => LegendView::of_toggle(toggle).direct_label(attrs, name),
            None => attrs,
        }
    }
}

/// The rail's labels measured at the card's width: what the plot gives up and how each label reads.
pub struct Measured<'a> {
    face: Face<'a>,
    names: Vec<&'a str>,
    /// What each label is stamped as: a list `y:` measure by its raw column ([`Plane::rail_key`]).
    keys: Vec<&'a str>,
    plans: HashMap<String, RailPlan>,
    /// The rail pane's width.
    pub pane_w: f64,
    /// The legend label's ink, which a held view's clear control takes.
    clear_ink: String,
    /// Each end's label ink, receded under the variable the chart's link sets.
    inks: Vec<String>,
}

impl<'a> Measured<'a> {
    /// The labels of `plane`'s rail at card width `width`. A tiny card names its series in a compact top legend
    /// instead of on a rail, on the plane `legend::plane` hands over.
    pub fn of(plane: &'a Plane, width: f64, book: &FontBook) -> Result<Option<Self>, Diagnostic> {
        let Some(rail) = &plane.naming().rail else { return Ok(None) };
        // The face is the tier of the width the plot is sized at; the labels fit the card's own, which may be none.
        let face = Face::of(rail, plane.tier_width(width))?;
        let names: Vec<&str> = rail.ends.iter().map(|end| plane.series()[end.series].display.as_str()).collect();
        let keys: Vec<&str> = rail.ends.iter().map(|end| plane.rail_key(end.series)).collect();
        let entries: Vec<(String, Option<String>, String)> = rail
            .ends
            .iter()
            .zip(&names)
            .map(|(end, name)| (name.to_string(), rail.shows_values.then(|| end.value.clone()), name.to_string()))
            .collect();
        let plans = plan_rail_labels(&entries, width, (&face.family, face.size, &face.weight), book).map_err(diag::err_internal)?;
        let pane_w = rail_pane_width(&rail_reserved_lines(&plans), &face.family, face.size, &face.weight, book, width).map_err(diag::err_internal)?;
        let clear_ink = plane.naming().authored.style.base.label.element.font.color.as_ref().to_string();
        let inks = rail.ends.iter().zip(&names).map(|(end, name)| crate::selected::ink(crate::plot::bars::series_recede(plane, name), &Face::fill(end))).collect();
        Ok(Some(Measured { face, names, keys, plans, pane_w, clear_ink, inks }))
    }

    /// The gap between the plot's pane and the rail's.
    pub fn offset(&self) -> f64 {
        self.face.rail.label_offset
    }

    /// The rail's group at plot height `height` (translate it to the pane): each label at its cascaded position on the
    /// y scale `y`, whose cascade range `bounds` the cascade clamps into. `room_below` is how far below the plot a folded
    /// rail's "+N more" may reach inside the card. Returns the group and whether the rail folded.
    pub fn group(&self, chart_id: &str, (y, tear): (&bound::ValueDomain, Option<crate::plot::tear::LineTear>), height: f64, bounds: (f64, f64), room_below: f64, book: &FontBook) -> Result<(Node, bool), Diagnostic> {
        let scale = crate::plot::value_axis::unit_scale(y);
        let t = |v: f64| scale.transformed(v);
        let (y_lo, y_hi) = (y.bounds.extent.lo(), y.bounds.extent.hi());
        let span = (t(y_hi) - t(y_lo)).abs();
        let px_per_unit = (span > 0.0).then(|| (height / span).abs());
        let anchors: Vec<(String, f64)> = self.names.iter().zip(&self.face.rail.ends).map(|(name, end)| (name.to_string(), t(end.anchor))).collect();
        let gap = self.face.size * ENDPOINT_LABEL_LINE_HEIGHT_MULTIPLIER;
        let down = |value: f64| crate::plot::tear::down(tear.as_ref(), y, value, height);
        let high_on_top = down(y_hi) <= down(y_lo);
        // The rail places in the scale's transformed space, where a pixel gap is the same span at every height.
        let floor = Floor { value: t(if high_on_top { y_lo } else { y_hi }), room_px: room_below };
        let RailPlacement { placed, plans, forcing, fold } =
            place_rail_labels(chart_id, &anchors, &self.plans, gap, line_height(self.face.size), px_per_unit, (t(bounds.0), t(bounds.1)), high_on_top, floor).map_err(diag::err_internal)?;
        let placed: Vec<(String, f64)> = placed.into_iter().map(|(name, v)| (name, scale.untransformed(v))).collect();
        let fold = fold.map(|fold| RailFold { at: scale.untransformed(fold.at), ..fold });
        let keys: Vec<String> = self.names.iter().map(|name| name.to_string()).collect();
        warn_rail_plan(chart_id, if self.face.rail.field.is_some() { "color" } else { "y" }, &keys, |key| key.to_string(), &plans, &forcing);
        let face = RailFace { family: &self.face.family, size: self.face.size, weight: &self.face.weight, style: self.face.style };
        let mut nodes = Vec::new();
        let mut extents: Vec<(f64, f64)> = Vec::new();
        for (name, value) in &placed {
            let at_end = self.names.iter().position(|n| n == name).expect("a placed label is one of the rail's");
            let fill = &self.inks[at_end];
            let label = RailLabel { plan: &plans[name], series_key: self.face.rail.keyed.then_some(self.keys[at_end]), fill, announces: self.face.rail.field.as_deref().map(|field| (field, name.as_str())) };
            let button = |attrs: Attrs| self.face.press(attrs, name);
            let (node, first_y) = rail_label(&face, &label, down(*value), button, book).map_err(diag::err_internal)?;
            extents.push((first_y - face.size, first_y + plans[name].extra_px(line_height(face.size)) + 0.3 * face.size));
            nodes.push(node);
        }
        if let Some(fold) = &fold {
            let hidden: Vec<MoreSeries> = fold
                .hidden
                .iter()
                .map(|name| {
                    let end = self.face.rail.ends.iter().zip(&self.names).find(|(_, n)| *n == name).map(|(end, _)| end).expect("a hidden series is one of the rail's");
                    MoreSeries { name: name.clone(), ink: Face::fill(end), value: self.face.rail.shows_values.then(|| end.value.clone()) }
                })
                .collect();
            let (more, extent) = rail_more_label(&face, fold, down(fold.at), &self.face.rail.more_ink, &hidden, book).map_err(diag::err_internal)?;
            extents.push(extent);
            nodes.push(more);
        }
        let view = self.face.rail.toggle.as_ref().map(LegendView::of_toggle);
        let font = (self.face.family.as_str(), self.face.size, self.face.weight.as_str(), "normal");
        let axis = measure::fonts::css_weight_axis(&self.face.weight).map_err(diag::err_internal)?;
        let family = measure::stand_in_family(&self.face.family);
        nodes.extend(clear_control(view.as_ref(), Some(&self.clear_ink), 0.0, &extents, (0.0, height), self.pane_w, font, |text, size| book.painted_advance(text, family, size, axis, &[])).map_err(diag::err_internal)?);
        Ok((Node::group(Role::Chrome, Attrs::new(), nodes), fold.is_some()))
    }
}
