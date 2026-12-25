//! A layer's value labels (`layers.rs`: `LayerLabelStyle`, `layer_value_labels`): one caption per
//! valued row, at the first clear seat beside its datum or left out, drawn after the layer's marks. The ink of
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
use crate::plot::bar_labels::{ground_at, knockout_ink, label_node, weight_value, LabelFace, LabelSpot};
use crate::plot::placement::{value_label_anchor, CaptionSpot, DIAGONALS};
use crate::plot::seat::{Own, Seats};
use crate::plot::line_labels::NEAR_TIE;
use crate::plot::placement::segment_box_distance;
use crate::text_ink::{numeral_shift, slide_within, text_ink};
use crate::vega_bounds::Bounds;

/// One caption of a layer, placed at its datum's pixel.
pub struct Caption {
    /// The datum's place among its panel's.
    pub datum: usize,
    /// The datum's series and value, which rank it among its series' anchors (`seat::anchors_first`).
    pub series: usize,
    pub value: f64,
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
            let color = ink_color(labels, series_ink);
            let measure = |text: &str| book.shaped_width(text, measure::Typeface { family: &labels.family, features: &labels.features }, labels.size);
            let width = measure(&site.text).map_err(diag::err_internal)?;
            let shift = match site.digits {
                Some(digits) => numeral_shift(&site.text, digits, width, measure).map_err(diag::err_internal)?,
                None => 0.0,
            };
            let flat = text_ink(anchor.0 + spot.dx, anchor.1 + spot.dy, width, labels.size, spot.align, spot.baseline);
            let slide = if spot.align == "center" { slide_within(shift, &flat, &Bounds::new(flat.x1.min(0.0), flat.y1, flat.x2.max(plot_width), flat.y2)) } else { 0.0 };
            Ok(Caption { datum: site.datum, series: datums[site.datum].series, value: datums[site.datum].y1, anchor, text: site.text.clone(), aria: site.aria.clone(), spot, slide, width, color, href: datums[site.datum].href.clone() })
        })
        .collect()
}

/// The color `labels` gives a caption whose series paints `series_ink`.
pub fn ink_color(labels: &LayerLabels, series_ink: String) -> String {
    match &labels.ink {
        LabelInk::Neutral => labels.neutral.clone(),
        LabelInk::Series => series_ink,
        LabelInk::Fixed(color) => color.clone(),
    }
}

/// The ink of each caption, which the plot's margins grow to hold.
pub fn inks(labels: &LayerLabels, captions: &[Caption]) -> Vec<Bounds> {
    captions.iter().map(|caption| text_ink(caption.anchor.0 + caption.spot.dx, caption.anchor.1 + caption.spot.dy, caption.width, labels.size, caption.spot.align, caption.spot.baseline)).collect()
}

/// The contrast a `series` caption keeps against a mark under it, the pattern ink's floor.
const SERIES_LABEL_CONTRAST: f64 = 3.0;

/// A `series` caption's ink. On the open canvas it is the ink a series name takes (`label_ink`); over a mark it is `color` at
/// the nearest lightness that clears [`SERIES_LABEL_CONTRAST`] against that mark.
pub fn series_ink(color: &str, canvas: &str, under: &[DataMark], at: (f64, f64), board_ink: Option<&str>) -> Result<String, Diagnostic> {
    let ground = ground_at(canvas, under, at)?;
    if ground.eq_ignore_ascii_case(&ground_at(canvas, &[], at)?) {
        dbt_charts_color::label_ink(color, &ground, board_ink)
    } else {
        dbt_charts_color::ensure_readable_ink(color, &ground, SERIES_LABEL_CONTRAST, board_ink)
    }
    .map_err(diag::err_internal)
}

/// The seats a layer's labels keep clear of: those `ahead` (a bar plot's every mark, its layers' included, and its values, placed
/// first), the marks among the `painted` nodes and the layer's `own` nodes, every value label already painted, and the labels among
/// `held` (a `color:` layer's earlier groups' captions).
pub fn seats_over(painted: &[Node], own: &[Node], held: &[Node], ahead: &Seats) -> Seats {
    let mut seats = ahead.clone();
    seats.add_marks(&DataMark::plot_marks(painted));
    seats.add_marks(&DataMark::plot_marks(own));
    seats.outline(&DataMark::outlines(painted));
    seats.outline(&DataMark::outlines(own));
    for ink in label_inks(painted).into_iter().chain(label_inks(held)) {
        seats.hold(ink);
    }
    seats
}

/// The ink box of every value label with text among `nodes`, in paint order.
pub fn label_inks(nodes: &[Node]) -> Vec<Bounds> {
    let mut inks = Vec::new();
    visit_labels(nodes, &mut |label| inks.extend(label_ink(label)));
    inks
}

/// Where each caption sits on a plot of `size`: the first clear seat (`Seats::clear`) of its own spot, then the four sides of its
/// datum, then the four diagonals, held against the next; `None` leaves it out. A caption never sits on a bar or dot in the ink
/// that mark's own value would take there: it would read as that mark's; nor in a series ink that cannot clear its contrast there. Where `runs` (the captions are one series' in order), a run of captions printing the same text
/// prints once, at its first end with a seat (its start, then its end, then its points between in order), a constant line's (`LayerLabels::constant`) beside or above its start alone; the rest of the run are repeats, `true` in the second
/// list, which are left out untold. `point` is the radius of the dot drawn at each caption's anchor (0 for none): the caption's own
/// mark. A caption beside a `dot` of that radius, drawn at its point after it is seated, stands off it (`placement::pushed`).
pub fn seat(labels: &LayerLabels, captions: &[Caption], size: (f64, f64), seats: &mut Seats, (canvas, under): (&str, &[DataMark]), (runs, point, dot): (bool, f64, f64)) -> Result<(Vec<Option<(CaptionSpot, f64)>>, Vec<bool>), Diagnostic> {
    let seat_one = |caption: &Caption, seats: &Seats| -> Result<Option<(Bounds, (CaptionSpot, f64))>, Diagnostic> {
        let spot = |(align, baseline, dx, dy)| (CaptionSpot { edge: None, align, baseline, dx, dy }, 0.0);
        // A constant line's name stands beside its left end, else above it; anything else tries its own spot first.
        let (home, others): (Option<(CaptionSpot, f64)>, Vec<_>) = if labels.constant {
            (None, ["left", "top"].into_iter().filter_map(value_label_anchor).map(spot).collect())
        } else {
            (Some((caption.spot, caption.slide)), ["top", "bottom", "right", "left"].into_iter().filter_map(value_label_anchor).chain(DIAGONALS).map(spot).collect())
        };
        let inside = |ink: &Bounds| ink.x1 >= 0.0 && ink.y1 >= 0.0 && ink.x2 <= size.0 && ink.y2 <= size.1;
        let ink_of = |(spot, slide): &(CaptionSpot, f64)| {
            let flat = text_ink(caption.anchor.0 + spot.dx, caption.anchor.1 + spot.dy, caption.width, labels.size, spot.align, spot.baseline);
            Bounds::new(flat.x1 + slide, flat.y1, flat.x2 + slide, flat.y2)
        };
        let (x, y) = caption.anchor;
        let own = (point > 0.0).then(|| Own::Dot(Bounds::new(x - point, y - point, x + point, y + point)));
        for ((spot, slide), home) in home.map(|seat| (seat, true)).into_iter().chain(others.into_iter().map(|seat| (seat, false))) {
            let seat = (crate::plot::placement::pushed(spot, dot), slide);
            let ink = ink_of(&seat);
            if !(home || inside(&ink)) || !seats.clear(&ink, caption.anchor, own.as_ref()) {
                continue;
            }
            if seats.on_fill(&ink) {
                let center = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
                let ink = caption_ink(labels, caption, (canvas, under), center)?;
                // On a fill, a caption in that mark's own value's ink would read as its value; a series ink that cannot clear its
                // contrast there (an ink bar under an ink line) is lost on it.
                let lost = matches!(labels.ink, LabelInk::Series)
                    && dbt_charts_color::wcag_contrast(&ink, &ground_at(canvas, under, center)?).map_err(diag::err_internal)? < SERIES_LABEL_CONTRAST;
                if lost || ink == knockout_ink(canvas, &labels.neutral, under, center)? {
                    continue;
                }
            }
            return Ok(Some((ink, seat)));
        }
        Ok(None)
    };
    let (mut seated, mut repeats) = (vec![None; captions.len()], vec![false; captions.len()]);
    let mut groups = if runs || labels.constant { flat_runs(captions) } else { (0..captions.len()).map(|at| at..at + 1).collect() };
    // A run takes its seat in the order of its first member among the anchors (`anchors_first`).
    let order = crate::plot::seat::anchors_first(&captions.iter().map(|caption| (caption.series, caption.value)).collect::<Vec<_>>());
    let mut turn = vec![0; captions.len()];
    order.into_iter().enumerate().for_each(|(at, caption)| turn[caption] = at);
    groups.sort_by_key(|group| group.clone().map(|at| turn[at]).min());
    for std::ops::Range { start, end } in groups {
        let ends: Vec<usize> = if end - start > 1 && !labels.constant { [start, end - 1].into_iter().chain(start + 1..end - 1).collect() } else { vec![start] };
        for (at, repeat) in repeats.iter_mut().enumerate().take(end).skip(start) {
            *repeat = !ends.contains(&at);
        }
        // One value is asked for per run: its end that seats it, else its first point between that does, else its start is the one left out.
        let printed = ends.iter().copied().find_map(|at| seat_one(&captions[at], seats).transpose().map(|found| found.map(|found| (at, found)))).transpose()?;
        let (kept, seat) = match printed {
            Some((at, (ink, seat))) => {
                seats.hold(ink);
                (at, Some(seat))
            }
            None => (start, None),
        };
        seated[kept] = seat;
        ends.iter().filter(|at| **at != kept).for_each(|at| repeats[*at] = true);
    }
    Ok((seated, repeats))
}

/// Whether `line` crosses a bar of `under`, or runs within [`NEAR_TIE`] of one.
pub fn crowds_bars(line: &[(f64, f64)], under: &[DataMark]) -> bool {
    let bars = under.iter().filter_map(|mark| match mark {
        DataMark::Box(bar) => Some(bar),
        DataMark::Tinted(inner, ..) => match &**inner {
            DataMark::Box(bar) => Some(bar),
            _ => None,
        },
        _ => None,
    });
    bars.into_iter().any(|bar| line.windows(2).any(|w| segment_box_distance(w[0], w[1], bar) <= NEAR_TIE))
}

/// The runs of one series' captions in order: each a stretch of neighbors printing the same text.
pub fn flat_runs(captions: &[Caption]) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < captions.len() {
        let end = start + captions[start..].iter().take_while(|caption| caption.text == captions[start].text).count();
        runs.push(start..end);
        start = end;
    }
    runs
}

/// The ink a caption paints in with its ink's center at `center`. A caption with no authored ink takes `canvas` over a mark of
/// `under` dark enough to swallow its ink (`knockout_ink`); a `series` caption keeps its hue at the nearest lightness that clears
/// [`SERIES_LABEL_CONTRAST`] against what is behind it.
fn caption_ink(labels: &LayerLabels, caption: &Caption, (canvas, under): (&str, &[DataMark]), center: (f64, f64)) -> Result<String, Diagnostic> {
    match &labels.ink {
        LabelInk::Fixed(_) => Ok(caption.color.clone()),
        LabelInk::Neutral => knockout_ink(canvas, &caption.color, under, center),
        LabelInk::Series => series_ink(&caption.color, canvas, under, center, labels.board_ink.as_deref()),
    }
}

/// `WARN-VALUE-LABELS-LEFT-OUT` for the captions of authored layer `layer` whose labels were asked for: `name` is the series they
/// print for, `seated` each caption's seat; a repeat (`seat`'s second list) is neither left out nor counted as asked for.
pub fn warn_left_out(chart_id: &str, (layer, panel): (usize, usize), labels: &LayerLabels, name: Option<String>, (seated, repeats): (&[Option<(CaptionSpot, f64)>], &[bool])) {
    let out = seated.iter().zip(repeats).filter(|(seat, repeat)| seat.is_none() && !**repeat).count();
    if labels.asked && out > 0 {
        diagnostic::warn(bind::value_labels::left_out(chart_id, &[(name, out, seated.len() - repeats.iter().filter(|repeat| **repeat).count())]).with_sink_param("layer", serde_json::Value::from(layer)).with_sink_param("panel", serde_json::Value::from(panel)));
    }
}

/// The captions' text marks at their `seated` spots, a caption with no seat printing nothing: one group where they carry a
/// description, else the bare marks, each in its `caption_ink`.
pub fn nodes(labels: &LayerLabels, captions: &[Caption], seated: &[Option<(CaptionSpot, f64)>], link_open: LinkOpen, (canvas, under): (&str, &[DataMark])) -> Result<Vec<Node>, Diagnostic> {
    let family = &labels.family;
    let weight = weight_css(labels.weight.as_ref().map(weight_value).transpose()?.as_ref());
    let face = LabelFace { family, features: &labels.features, size: labels.size, weight: &weight, slant: labels.slant.map(|slant| slant.as_str()) };
    let marks = captions
        .iter()
        .zip(seated)
        .map(|(caption, seated)| {
            let (spot, slide) = seated.unwrap_or((caption.spot, caption.slide));
            let ink = text_ink(caption.anchor.0 + spot.dx, caption.anchor.1 + spot.dy, caption.width, labels.size, spot.align, spot.baseline);
            let center = ((ink.x1 + ink.x2) / 2.0 + slide, (ink.y1 + ink.y2) / 2.0);
            let color = caption_ink(labels, caption, (canvas, under), center)?;
            let at = LabelSpot { x: caption.anchor.0 + spot.dx + slide, y: caption.anchor.1 + spot.dy, baseline: spot.baseline, anchor: match spot.align { "left" => "start", "right" => "end", _ => "middle" } };
            let slid = Bounds::new(ink.x1 + slide, ink.y1, ink.x2 + slide, ink.y2);
            let text = seated.map(|_| caption.text.as_str());
            let label = label_node(&at, (0.0, 0.0), &face, &color, caption.aria.as_deref(), true, text, Some(slid.into())).map_err(diag::err_internal)?;
            Ok(linked(caption.href.as_ref(), link_open, label))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    if captions.iter().any(|caption| caption.aria.is_some()) {
        return Ok(vec![value_label_group("layer_4_marks", marks).map_err(diag::err_internal)?]);
    }
    Ok(marks)
}

/// Calls `visit` on every value label under `nodes`, in paint order.
fn visit_labels(nodes: &[Node], visit: &mut impl FnMut(&Node)) {
    for node in nodes {
        if matches!(node.shape, Shape::Text { .. }) {
            if node.role == Role::Label {
                visit(node);
            }
        } else if let Shape::Group(children) | Shape::Link(children) = &node.shape {
            visit_labels(children, visit);
        }
    }
}

/// A value label's ink box: the box layout measured for it, else the text's own, set on
/// the alphabetic baseline its node anchors at. `None` for a label with no text.
fn label_ink(node: &Node) -> Option<Bounds> {
    let Shape::Text { bounds, .. } = &node.shape else { unreachable!("visit_labels keeps text nodes") };
    node.text_content().filter(|t| !t.is_empty()).map(|_| Bounds::new(bounds.x1, bounds.y1, bounds.x2, bounds.y2))
}
