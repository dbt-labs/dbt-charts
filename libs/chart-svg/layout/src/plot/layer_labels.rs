//! A layer's value labels (`layers.rs`: `LayerLabelStyle`, `layer_value_labels`): one caption per
//! valued row at its fixed spot beside the datum, with no collision or thinning, drawn after the layer's marks. The ink of
//! each caption joins the plot's fit. Every layered family places its datums and calls this: the captions, their ink and
//! their nodes are one law.

use bind::bound::{Datum, Href, LabelInk, LayerLabels, Pos};
use d3rs::scale::Band;
use board_model::primitives::LinkOpen;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Node, Role, Shape};

use crate::chrome::font::{weight_css, ShapedWidth};
use crate::contract::{linked, value_label_group};
use crate::plot::annotation::DataMark;
use crate::plot::bar_labels::{ground_at, knockout_ink, label_node, label_spot, weight_value, LabelFace, LabelSide, LabelSpot, Outside};
use crate::plot::annotation::intersection;
use crate::plot::placement::{CaptionSpot, LABEL_PAD};
use crate::text_ink::{numeral_shift, slide_within, text_ink};
use crate::vega_bounds::Bounds;

/// One caption of a layer, placed at its datum's pixel.
pub struct Caption {
    /// The datum's place among its panel's.
    pub datum: usize,
    pub anchor: (f64, f64),
    pub text: String,
    pub aria: Option<String>,
    pub spot: CaptionSpot,
    /// How far the caption slides off `spot` so its digits stand under its datum, held to the room the fit reserved: `inks` stay
    /// where the fit read them.
    pub slide: f64,
    pub width: f64,
    pub color: String,
    /// The datum's link, which wraps its caption.
    pub href: Option<Href>,
}

/// The x of a caption on a step line's plateau band, `center` the band's center: a caption with a band `edge` (the fraction of the band's
/// width from its left side) stands at that edge of its band. Only a vertical plot's bands run along x, so a horizontal one keeps `center`
/// (the layer label marks read the same law through this function).
pub fn edged_x(center: f64, bandwidth: f64, edge: Option<f64>, horizontal: bool) -> f64 {
    match edge {
        Some(edge) if !horizontal => center + bandwidth * (edge - 0.5),
        _ => center,
    }
}

/// The captions of panel `panel` of `labels` over its `datums`, in datum order: `datum_at` answers a panel datum's pixel and the ink its marks
/// paint (what a `series` caption takes). On a step line's `plateau` bands, a `left` or `right` caption anchors at its band's edge,
/// and falls back to `top` on the first or last band, which has no room on that side (`CaptionSpot::of`).
pub fn captions(labels: &LayerLabels, (panel, datums): (usize, &[Datum]), plot_width: f64, datum_at: impl Fn(&bind::bound::LayerLabelSite) -> Result<((f64, f64), String), Diagnostic>, plateau: Option<&Band>, horizontal: bool, book: &FontBook) -> Result<Vec<Caption>, Diagnostic> {
    labels
        .sites
        .iter()
        .filter(|site| site.panel == panel)
        .map(|site| {
            let (mut anchor, series_ink) = datum_at(site)?;
            let flags = match (plateau, &datums[site.datum].x) {
                (Some(band), Pos::Band(slot)) => Some((*slot == 0, slot + 1 == band.n)),
                _ => None,
            };
            let spot = CaptionSpot::of(&labels.position, (labels.dx, labels.dy), flags).map_err(diag::err_internal)?;
            if let Some(band) = plateau {
                anchor.0 = edged_x(anchor.0, band.bandwidth, spot.edge, horizontal);
            }
            let color = match &labels.ink {
                LabelInk::Neutral => labels.neutral.clone(),
                LabelInk::Series => series_ink,
                LabelInk::Fixed(color) => color.clone(),
            };
            let measure = |text: &str| book.shaped_width(text, measure::Typeface { family: &labels.family, features: &labels.features }, labels.size);
            let width = measure(&site.text).map_err(diag::err_internal)?;
            let shift = match site.digits {
                Some(digits) => numeral_shift(&site.text, digits, width, measure).map_err(diag::err_internal)?,
                None => 0.0,
            };
            let flat = text_ink(anchor.0 + spot.dx, anchor.1 + spot.dy, width, labels.size, spot.align, spot.baseline);
            let slide = if spot.align == "center" { slide_within(shift, &flat, &Bounds::new(flat.x1.min(0.0), flat.y1, flat.x2.max(plot_width), flat.y2)) } else { 0.0 };
            Ok(Caption { datum: site.datum, anchor, text: site.text.clone(), aria: site.aria.clone(), spot, slide, width, color, href: datums[site.datum].href.clone() })
        })
        .collect()
}

/// The ink of each caption, which the plot's margins grow to hold.
pub fn inks(labels: &LayerLabels, captions: &[Caption]) -> Vec<Bounds> {
    captions.iter().map(|caption| text_ink(caption.anchor.0 + caption.spot.dx, caption.anchor.1 + caption.spot.dy, caption.width, labels.size, caption.spot.align, caption.spot.baseline)).collect()
}

/// The contrast a `series` caption keeps against what is behind it, the pattern ink's floor.
const SERIES_LABEL_CONTRAST: f64 = 3.0;

/// A `series` caption's ink: `color` at the nearest lightness that clears [`SERIES_LABEL_CONTRAST`] against the ground at `at`.
pub fn series_ink(color: &str, canvas: &str, under: &[DataMark], at: (f64, f64), board_ink: Option<&str>) -> Result<String, Diagnostic> {
    dbt_charts_color::ensure_readable_ink(color, &ground_at(canvas, under, at)?, SERIES_LABEL_CONTRAST, board_ink).map_err(diag::err_internal)
}

/// The captions' text marks: one group where they carry a description, else the bare marks. A caption with no authored ink
/// takes `canvas` over a mark of `under` dark enough to swallow its ink (`knockout_ink`, main's c399d3f5b5); a `series` caption keeps its hue at the nearest
/// lightness that clears [`SERIES_LABEL_CONTRAST`] against what is behind it.
pub fn nodes(labels: &LayerLabels, captions: &[Caption], link_open: LinkOpen, (canvas, under): (&str, &[DataMark])) -> Result<Vec<Node>, Diagnostic> {
    let family = &labels.family;
    let weight = weight_css(labels.weight.as_ref().map(weight_value).transpose()?.as_ref());
    let face = LabelFace { family, features: &labels.features, size: labels.size, weight: &weight, slant: labels.slant.map(|slant| slant.as_str()) };
    let marks = captions
        .iter()
        .zip(inks(labels, captions))
        .map(|(caption, ink)| {
            let spot = &caption.spot;
            let center = ((ink.x1 + ink.x2) / 2.0 + caption.slide, (ink.y1 + ink.y2) / 2.0);
            let color = match &labels.ink {
                LabelInk::Fixed(_) => caption.color.clone(),
                LabelInk::Neutral => knockout_ink(canvas, &caption.color, under, center)?,
                LabelInk::Series => series_ink(&caption.color, canvas, under, center, labels.board_ink.as_deref())?,
            };
            let at = LabelSpot { x: caption.anchor.0 + spot.dx + caption.slide, y: caption.anchor.1 + spot.dy, baseline: spot.baseline, anchor: match spot.align { "left" => "start", "right" => "end", _ => "middle" } };
            // Unmeasured: a later placement does not read a layer's captions as obstacles.
            let label = label_node(&at, (0.0, 0.0), &face, &color, caption.aria.as_deref(), true, Some(&caption.text), None).map_err(diag::err_internal)?;
            Ok(linked(caption.href.as_ref(), link_open, label))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    if captions.iter().any(|caption| caption.aria.is_some()) {
        return Ok(vec![value_label_group("layer_4_marks", marks).map_err(diag::err_internal)?]);
    }
    Ok(marks)
}

/// `WARN-VALUE-LABELS-CROWD-WIDTH` for the captions of authored layer `layer`: raised once, for the worst crowding.
pub fn warn_crowded(chart_id: &str, layer: usize, labels: &LayerLabels, captions: &[Caption]) {
    let boxes = inks(labels, captions).into_iter().map(|ink| (scene::Bounds::from(ink), None));
    if let Some((label_width, slot_width)) = crate::plot::bar_labels::crowded_worst(boxes) {
        diagnostic::warn(diag::warn_value_labels_crowd_width(chart_id, label_width, slot_width).with_sink_param("layer", serde_json::json!(layer)));
    }
}

/// Calls `visit` on every value label under `nodes`, in paint order.
fn visit_labels(nodes: &mut [Node], visit: &mut impl FnMut(&mut Node)) {
    for node in nodes {
        if matches!(node.shape, Shape::Text { .. }) {
            if node.role == Role::Label {
                visit(node);
            }
        } else if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
            visit_labels(children, visit);
        }
    }
}

/// A value label's ink box: the box layout measured for it, else the text's own, set on
/// the alphabetic baseline its node anchors at. `None` for a label with no text.
fn label_ink(node: &Node, fonts: &impl ShapedWidth) -> Result<Option<Bounds>, String> {
    let Shape::Text { at, bounds, .. } = &node.shape else { unreachable!("visit_labels keeps text nodes") };
    let Some(text) = node.text_content().filter(|t| !t.is_empty()) else { return Ok(None) };
    if let Some(b) = bounds {
        return Ok(Some(Bounds::new(b.x1, b.y1, b.x2, b.y2)));
    }
    let family = node.attrs.get("font-family").ok_or("a value label carries its font-family")?;
    let size = node.attrs.get_num("font-size").ok_or("a value label carries its font-size")?;
    let align = match node.attrs.get("text-anchor") {
        Some("start") => "left",
        Some("end") => "right",
        _ => "center",
    };
    Ok(Some(text_ink(at.0, at.1, fonts.shaped_width(&text, measure::Typeface::plain(family), size)?, size, align, "alphabetic")))
}

/// Where a layer's value label ends up once a bar's label claims its spot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Moved {
    #[default]
    Stays,
    By(f64),
    Dropped,
}

/// The layers' value labels (ink boxes, plot frame) that the bar labels of the same chart
/// are placed against: a bar label whose ink meets one stacks with it above the group,
/// or below it on a bar that falls, the higher label on top, a [`LABEL_PAD`] apart.
/// A stack that leaves the plot (`0` to `plot_h`) drops the layer's label, never the bar's.
/// A pair that does not meet does not move.
#[derive(Default)]
pub struct LayerCaptions {
    inks: Vec<Option<Bounds>>,
    moved: Vec<Moved>,
    plot_h: f64,
}

impl LayerCaptions {
    /// The value labels among `plot[span]` for each of the layers' `spans`.
    pub fn read(plot: &mut [Node], spans: &[std::ops::Range<usize>], plot_h: f64, fonts: &impl ShapedWidth) -> Result<Self, String> {
        let mut inks = Vec::new();
        for span in spans {
            let mut failed = None;
            visit_labels(&mut plot[span.clone()], &mut |node| match label_ink(node, fonts) {
                Ok(ink) => inks.push(ink),
                Err(e) => failed = Some(e),
            });
            if let Some(e) = failed {
                return Err(e);
            }
        }
        Ok(LayerCaptions { moved: vec![Moved::Stays; inks.len()], inks, plot_h })
    }

    /// Whether there is no layer label for a bar label to stack with.
    pub fn is_empty(&self) -> bool {
        self.inks.is_empty()
    }

    /// Moves the labels a bar label stacked with, blanks the ones it dropped. `spans` hold the same labels, in the same order, `read` or `of` counted.
    pub fn apply(&self, plot: &mut [Node], spans: &[std::ops::Range<usize>]) -> Result<(), String> {
        let mut moved = self.moved.iter();
        for span in spans {
            visit_labels(&mut plot[span.clone()], &mut |node| {
                let Shape::Text { at, bounds, runs } = &mut node.shape else { unreachable!("visit_labels keeps text nodes") };
                match moved.next() {
                    Some(Moved::By(dy)) => {
                        at.1 += dy;
                        if let Some(b) = bounds {
                            b.y1 += dy;
                            b.y2 += dy;
                        }
                    }
                    Some(Moved::Dropped) => runs.clear(),
                    Some(Moved::Stays) | None => {}
                }
            });
        }
        let counted = self.moved.len();
        let painted = spans.iter().map(|span| {
            let mut count = 0;
            visit_labels(&mut plot[span.clone()], &mut |_| count += 1);
            count
        });
        match painted.sum::<usize>() {
            painted if painted == counted => Ok(()),
            painted => Err(format!("{counted} layer value labels were counted for a bar label to stack with, {painted} are painted")),
        }
    }

    /// Where a bar label (`ink`, anchored at `center` with its bar's `(base, tip)`) goes
    /// when it meets a layer label: outside its bar's tip, stacked with that label, and the
    /// layer label's own move is noted. An `inner_segment`'s label has no outside, so it keeps
    /// its place and every layer label it meets drops. `None` leaves the bar label where it is.
    pub fn stack(&mut self, face: &Outside, center: f64, (base, tip): (f64, f64), inner_segment: bool, ink: Bounds) -> Option<(LabelSpot, Bounds)> {
        let meets = |l: &Option<Bounds>| l.is_some_and(|l| intersection(&ink, &l) > 0.0);
        if inner_segment {
            for at in 0..self.inks.len() {
                if meets(&self.inks[at]) {
                    self.drop_label(at);
                }
            }
            return None;
        }
        let at = self.inks.iter().position(meets)?;
        let l = self.inks[at].expect("matched above");
        let dir = (tip - base).signum();
        if dir == 0.0 {
            return None;
        }
        let spot = label_spot(face.offset, face.position, face.horizontal_offset, center, tip, None, Some(LabelSide::Out(dir)));
        let out = text_ink(spot.x, spot.y, ink.x2 - ink.x1, face.font_size, spot.align(), spot.baseline);
        let (hb, hl) = (out.y2 - out.y1, l.y2 - l.y1);
        let bar_on_top = out.y1 + out.y2 <= l.y1 + l.y2;
        let (hu, hd) = if bar_on_top { (hb, hl) } else { (hl, hb) };
        let (upper_to, lower_to) = if dir > 0.0 {
            let upper_to = out.y1.max(l.y1);
            (upper_to, upper_to + hu + LABEL_PAD)
        } else {
            let lower_to = out.y2.min(l.y2) - hd;
            (lower_to - LABEL_PAD - hu, lower_to)
        };
        if upper_to < 0.0 || lower_to + hd > self.plot_h {
            self.drop_label(at);
            return None;
        }
        let (bar_to, layer_to) = if bar_on_top { (upper_to, lower_to) } else { (lower_to, upper_to) };
        self.move_to(at, layer_to);
        let spot = LabelSpot { y: spot.y + bar_to - out.y1, ..spot };
        Some((spot, Bounds::new(out.x1, bar_to, out.x2, bar_to + hb)))
    }

    fn drop_label(&mut self, at: usize) {
        self.moved[at] = Moved::Dropped;
        self.inks[at] = None;
    }

    /// Moves layer label `at` so its ink's top is `to`. `apply` moves each node once from where
    /// it was read, so a label stacked twice keeps the sum of its moves.
    fn move_to(&mut self, at: usize, to: f64) {
        let l = self.inks[at].expect("only a drawn label moves");
        let prior = match self.moved[at] {
            Moved::By(dy) => dy,
            _ => 0.0,
        };
        self.moved[at] = Moved::By(prior + to - l.y1);
        self.inks[at] = Some(Bounds::new(l.x1, to, l.x2, to + (l.y2 - l.y1)));
    }
}

#[cfg(test)]
mod caption_tests {
    use super::{LayerCaptions, Moved};
    use crate::plot::bar_labels::Outside;
    use crate::vega_bounds::Bounds;

    #[test]
    fn an_inner_segment_label_keeps_its_place_and_drops_every_layer_label_it_meets() {
        let inks = vec![Some(Bounds::new(0.0, 50.0, 20.0, 60.0)), Some(Bounds::new(100.0, 50.0, 120.0, 60.0))];
        let mut captions = LayerCaptions { moved: vec![Moved::Stays; 2], inks, plot_h: 100.0 };
        let face = Outside { offset: (None, None), position: "top", horizontal_offset: None, font_size: 11.0 };
        assert!(captions.stack(&face, 10.0, (100.0, 40.0), true, Bounds::new(5.0, 52.0, 15.0, 63.0)).is_none());
        assert_eq!(captions.moved, [Moved::Dropped, Moved::Stays]);
    }

    #[test]
    fn a_layer_label_stacked_twice_moves_by_the_sum_of_both_stacks() {
        let mut captions = LayerCaptions { inks: vec![Some(Bounds::new(0.0, 50.0, 20.0, 60.0))], moved: vec![Moved::Stays], plot_h: 100.0 };
        captions.move_to(0, 40.0);
        captions.move_to(0, 25.0);
        assert_eq!(captions.moved[0], Moved::By(-25.0), "apply moves from the read position to the last stack's spot");
        assert_eq!(captions.inks[0].map(|b| (b.y1, b.y2)), Some((25.0, 35.0)));
    }
}
