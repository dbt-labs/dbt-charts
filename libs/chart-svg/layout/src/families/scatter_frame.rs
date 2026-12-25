//! A scatter with `style.frame: range`, laid out: each axis a
//! line from its least to its greatest value with a tick and a label at each end, the y title over the plot's top tick, a
//! canvas-colored ring around every point. The frame is Vega's autosize fit over that ink (`chrome::frame::fit_from`), so the
//! plot is whatever the ends' labels, the titles and the points' reach leave of the card.
//!
//! What the data decided (the domains, the ends and their labels, the halo) is [`bind::bound::RangeFrame`]; the faces and
//! inks are the plane's axis styles. This module measures and places.

use bind::bound::{Face, Plane, RangeFrame};
use board_model::style::scatter::ScatterSeriesSymbol;
use board_model::facet::FontWeightValue;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Node, PathData, Role};

use crate::board::band::TitleShift;
use crate::chrome::frame::{fit_from, ChartFrame, AUTOSIZE_PADDING_PASSES};
use crate::chrome::vega_title::FrameTitle;
use crate::contract::{aria_attrs, linked, mark_group, ItemRole};
use crate::families::plot::PlotCard;
use crate::families::Decisions;
use crate::family::{Constraints, Height, Layout};
use crate::geom::Rect;
use crate::plot::cartesian::{canvas_hex, plot_height};
use crate::plot::placement::{obstacles, place_value_labels, CaptionSpot, Field, LabelReq, Obstacle, Priority};
use crate::plot::tear::snap;
use crate::vega_bounds::Bounds;

const FRAME_TICK: f64 = 4.0;
/// The halo every mark keeps from a gridline: the x-ray's grid stops this far past a point's glyph.
const GRID_HALO: f64 = 3.0;
const LABEL_GAP: f64 = 3.0;
const X_LABEL_DROP: f64 = 12.0;
const X_TITLE_DROP: f64 = 26.0;
/// How far the y title sits over the frame's visible top: its baseline to the top tick.
const TITLE_OVER_FRAME: f64 = 12.0;
const MIDDLE_DROP: f64 = 0.35;
/// The distance from the key's baseline to the top of the y title's capitals.
const KEY_OVER_TITLE_CAPS: f64 = 20.0;
const KEY_SYMBOL_X: f64 = 5.0;
const KEY_NAME_X: f64 = 14.0;
const KEY_ENTRY_GAP: f64 = 16.0;

/// The path of a series' open glyph at radius `r`, centered on the origin.
pub fn series_path(symbol: ScatterSeriesSymbol, r: f64) -> PathData {
    let d = r * 1.05;
    match symbol {
        ScatterSeriesSymbol::HollowCircle => {
            let rr = r - series_stroke(symbol) / 2.0;
            PathData::new().move_to(rr, 0.0).arc_to(rr, true, -rr, 0.0).arc_to(rr, true, rr, 0.0).close()
        }
        ScatterSeriesSymbol::Plus => PathData::new().move_to(-d, 0.0).line_to(d, 0.0).move_to(0.0, -d).line_to(0.0, d),
        ScatterSeriesSymbol::OpenTriangle => PathData::new().move_to(0.0, -d * 1.1).line_to(d, d * 0.75).line_to(-d, d * 0.75).close(),
        ScatterSeriesSymbol::Cross => {
            let c = d * 0.85;
            PathData::new().move_to(-c, -c).line_to(c, c).move_to(-c, c).line_to(c, -c)
        }
        ScatterSeriesSymbol::Diamond => PathData::new().move_to(0.0, -d * 1.2).line_to(d, 0.0).line_to(0.0, d * 1.2).line_to(-d, 0.0).close(),
        ScatterSeriesSymbol::Tripod => PathData::new().move_to(0.0, 0.0).line_to(0.0, -d).move_to(0.0, 0.0).line_to(0.87 * d, 0.5 * d).move_to(0.0, 0.0).line_to(-0.87 * d, 0.5 * d),
        ScatterSeriesSymbol::Square => {
            let c = 0.8 * d;
            PathData::new().move_to(-c, -c).line_to(c, -c).line_to(c, c).line_to(-c, c).close()
        }
        ScatterSeriesSymbol::Asterisk => {
            let (arm, x, y) = (0.9 * d, 0.866 * 0.9 * d, 0.5 * 0.9 * d);
            PathData::new().move_to(0.0, -arm).line_to(0.0, arm).move_to(-x, -y).line_to(x, y).move_to(-x, y).line_to(x, -y)
        }
    }
}

/// The stroke width a series' open glyph draws at.
pub fn series_stroke(symbol: ScatterSeriesSymbol) -> f64 {
    match symbol {
        ScatterSeriesSymbol::HollowCircle | ScatterSeriesSymbol::OpenTriangle | ScatterSeriesSymbol::Diamond | ScatterSeriesSymbol::Square => 1.25,
        ScatterSeriesSymbol::Plus | ScatterSeriesSymbol::Cross | ScatterSeriesSymbol::Tripod | ScatterSeriesSymbol::Asterisk => 1.5,
    }
}

/// What a point draws: a solid circle (one series) or its series' open glyph.
#[derive(Clone, Copy)]
enum Glyph {
    Solid(f64),
    Open(ScatterSeriesSymbol, f64),
}

/// A filled point's canvas ring under its glyph (none under [`crate::plot::points::RING_MIN_AREA`]), and the glyph (`extra` its further attributes). A hollow glyph keeps the canvas
/// inside it and wears no ring.
fn point_nodes(glyph: Glyph, ink: &str, canvas: &str, halo: f64, at: (f64, f64), role: Role, extra: Attrs) -> (Option<Node>, Node) {
    let (d, filled, sw, ringed) = match glyph {
        Glyph::Solid(r) => (crate::plot::points::disc(r), true, 0.0, 4.0 * r * r >= crate::plot::points::RING_MIN_AREA),
        Glyph::Open(symbol, r) => (series_path(symbol, r), false, series_stroke(symbol), false),
    };
    let ring = ringed.then(|| crate::plot::points::canvas_ring(&d, canvas, halo, at));
    let mark = if filled { Attrs::new().set("fill", ink) } else { Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", sw).set("stroke-linejoin", "round") };
    (ring, Node::path(role, d, mark.extend(extra)).translate(at.0, at.1))
}

/// A framed axis: its ends, the faces its labels and title paint in, and the line they stand on.
struct Axis<'a> {
    ends: &'a bind::bound::FrameEnds,
    labels: &'a Face,
    title: Option<(&'a Face, &'a str)>,
    line: Attrs,
}

impl Axis<'_> {
    fn frac(&self, v: f64) -> f64 {
        (v - self.ends.domain.0) / (self.ends.domain.1 - self.ends.domain.0)
    }
}

fn weight_css(weight: &FontWeightValue) -> String {
    match weight {
        FontWeightValue::Number(n) => format!("{}", *n as i64),
        FontWeightValue::Name(name) => name.clone(),
    }
}

/// `text`'s advance in `face`, at the weight it paints at.
fn width(book: &FontBook, face: &Face, text: &str) -> Result<f64, Diagnostic> {
    let weight = measure::fonts::css_weight_axis(&weight_css(&face.weight)).map_err(diag::err_internal)?;
    book.run(text, &measure::shaped::Font { family: &face.family, size: face.size, weight, italic: false, features: &face.features }).map(|run| run.advance).map_err(diag::err_internal)
}

fn text_node(book: &FontBook, role: Role, at: (f64, f64), anchor: &str, face: &Face, body: &str) -> Result<Node, Diagnostic> {
    let attrs = Attrs::new().set("text-anchor", anchor).vega("font-family", face.family.as_str()).num("font-size", face.size).set("font-style", if face.italic { "italic" } else { "normal" }).set("font-weight", weight_css(&face.weight)).set("fill", face.color.as_str()).font_features(&face.features);
    let ink = crate::text::line_ink(at, width(book, face, body)?, face.size, anchor);
    Ok(Node::text(role, at, attrs, body, ink))
}

fn axis<'a>(id: &str, ends: &'a bind::bound::FrameEnds, style: &'a bind::bound::AxisStyle, title: Option<&'a str>) -> Result<Axis<'a>, Diagnostic> {
    let line = style.domain.as_ref().ok_or_else(|| diag::err_internal(format!("chart {id}: a framed axis has a line")))?;
    let labels = style.labels.as_ref().ok_or_else(|| diag::err_internal(format!("chart {id}: a framed axis has labels")))?;
    let title = match (&style.title, title) {
        (Some(face), Some(text)) if !text.is_empty() => Some((&face.face, text)),
        _ => None,
    };
    Ok(Axis { ends, labels: &labels.face, title, line: Attrs::new().set("stroke", line.color.as_str()).num("stroke-width", line.width) })
}

/// The card of `plane` drawn as its range frame `spec`, in the cell `c` gives.
pub(crate) fn lay_out(card: &PlotCard, plane: &Plane, spec: &RangeFrame, c: &Constraints<Decisions>, book: &FontBook) -> Result<Layout<Decisions>, Diagnostic> {
    c.align.refuse_unhonored("a scatter's range frame")?;
    let band = c.band.unwrap_or_default();
    let frame = card.chart.frame.as_ref().ok_or_else(|| diag::err_internal(format!("chart {} carries its frame", card.id)))?;
    let styles = plane.axis_styles();
    let x = axis(card.id, &spec.x, &styles.x, plane.x().title.as_deref())?;
    let y = axis(card.id, &spec.y, &styles.y[0], plane.y()[0].title.as_deref())?;
    let [layer] = plane.layers() else { return Err(diag::err_internal(format!("chart {} draws one layer under its range frame", card.id))) };
    let point = plane.mark_style().points.as_ref().ok_or_else(|| diag::err_internal(format!("chart {} carries its point mark under its range frame", card.id)))?;
    // The frame's margins and key take the largest point; the plotted ones follow the data box, known only after them.
    let radius = point.size.unwrap_or(bind::bound::AUTO_POINT_MAX_AREA).sqrt() / 2.0;
    let halo = spec.halo;

    // A `cols` row's title shift (`title_shift.rs::shift_vega_payload`): the top padding grows by `body_dy` and the title rises back by
    // `round(body_dy - title_dy)`, which its offset takes, so title and body move down together.
    let (pad, lift) = band.padded((frame.padding.left + card.card_padding, frame.padding.right + card.card_padding, frame.padding.top + card.card_padding, frame.padding.bottom + card.card_padding));
    let pad = (pad.0, pad.1, pad.2 - lift, pad.3);
    let natural = plot_height(frame, crate::plot::bars::torn_growth(plane, frame.sizing.height), card.card_padding, c.width)? + band.body_dy;
    let height = match c.height {
        Height::Fill(height) => height,
        Height::Natural => natural,
    };
    let chart = ChartFrame::new(c.width, height, pad, frame.card.text.as_str());
    let (title_font, mut title_style) = crate::title::vega_title_style(card.style, card.title_width)?;
    if band != TitleShift::default() {
        let offset = title_style.position.as_mut().and_then(|position| position.offset.as_mut()).ok_or_else(|| diag::err_internal(format!("chart {} has a title style with no position offset", card.id)))?;
        *offset += lift;
    }
    let title = FrameTitle::new(card.chart.title.as_deref(), card.chart.subtitle.as_deref(), Some(&title_font), Some(&title_style), chart.avail_w(), book).map_err(diag::err_internal)?;
    let diagnostics = title.truncations(card.id);

    let label_widths = |axis: &Axis| -> Result<[f64; 2], Diagnostic> { Ok([width(book, axis.labels, &axis.ends.labels[0])?, width(book, axis.labels, &axis.ends.labels[1])?]) };
    let (x_ws, y_ws) = (label_widths(&x)?, label_widths(&y)?);
    let y_gutter = FRAME_TICK + LABEL_GAP + y_ws[0].max(y_ws[1]);
    let key = spec.key.as_ref();
    let key_widths = key.map_or(Ok(Vec::new()), |key| key.entries.iter().map(|(_, name)| width(book, &key.face, name)).collect::<Result<Vec<_>, _>>())?;
    if let Some(cap) = spec.key_max_width {
        if key_widths.iter().any(|w| *w > cap) {
            return Err(diag::err_scatter_frame_key(card.id, "`legend.label.max_width` under a name wider than it"));
        }
    }
    let title_caps = match y.title {
        Some((face, _)) if key.is_some() => book.cap_height_em(&face.family).map_err(diag::err_internal)? * face.size,
        _ => 0.0,
    };
    let key_base_over_tick = if y.title.is_some() { TITLE_OVER_FRAME + title_caps + KEY_OVER_TITLE_CAPS } else { TITLE_OVER_FRAME };
    let above_tick = match (key, y.title) {
        (Some(key), _) => key_base_over_tick + key.face.size,
        (None, Some((face, _))) => TITLE_OVER_FRAME + face.size,
        (None, None) => 0.0,
    }
    .max(y.labels.size * 0.5);
    let key_w = key_widths.iter().map(|w| KEY_NAME_X + w).sum::<f64>() + KEY_ENTRY_GAP * key_widths.len().saturating_sub(1) as f64;
    let x_title_w = x.title.map_or(Ok(0.0), |(face, text)| width(book, face, text))?;
    let y_title_w = y.title.map_or(Ok(0.0), |(face, text)| width(book, face, text))?;
    if key_w.max(y_title_w) > chart.avail_w() {
        let (what, w) = if key_w > y_title_w { ("the key", key_w) } else { ("the y-axis title", y_title_w) };
        return Err(diag::err_scatter_frame_key(card.id, format!("{what} wider than its card ({w:.0} px of {:.0})", chart.avail_w())));
    }
    let x_drop = FRAME_TICK + if x.title.is_some() { X_TITLE_DROP } else { X_LABEL_DROP } + x.labels.size * MIDDLE_DROP;
    let reach = radius + halo;
    let fit = |chart: &ChartFrame| {
        fit_from((chart.view_w, chart.h), chart.pad, AUTOSIZE_PADDING_PASSES, false, (chart.view_w, chart.h), None, |pw, ph, b: &mut Bounds| {
            b.union(&Bounds::new(-y_gutter, (1.0 - y.frac(y.ends.extent.1)) * ph - above_tick, pw, ph + x_drop));
            for (v, w) in [x.ends.extent.0, x.ends.extent.1].iter().zip(x_ws) {
                let cx = x.frac(*v) * pw;
                b.union(&Bounds::new(cx - w / 2.0, ph, cx + w / 2.0, ph));
            }
            b.union(&Bounds::new(pw / 2.0 - x_title_w / 2.0, ph, pw / 2.0 + x_title_w / 2.0, ph));
            b.union(&Bounds::new(-reach, -reach, pw + reach, ph + reach));
        }, title.ink())
    };
    let m = fit(&chart);
    let min_height = {
        let bare = ChartFrame::new(c.width, 0.0, pad, frame.card.text.as_str());
        pad.2 + pad.3 + fit(&bare).top
    };
    c.height.resolve(card.id, natural, min_height)?;

    let (plot_left, plot_top) = chart.origin(&m);
    let (pw, ph) = (m.plot_w, m.plot_h);
    let record = |role, ends: &bind::bound::FrameEnds, length| crate::plot::value_axis::AxisRecord { role, length, low: ends.domain.0, high: ends.domain.1, step: None, rungs: Vec::new(), decided: ends.decided };
    crate::observed::axes(card.id, vec![record(crate::plot::value_axis::AxisRole::X, &spec.x, pw), record(crate::plot::value_axis::AxisRole::Y, &spec.y, ph)]);
    let px = |v: f64| plot_left + x.frac(v) * pw;
    let py = |v: f64| plot_top + (1.0 - y.frac(v)) * ph;
    let content_left = chart.pad.0;
    let canvas = canvas_hex(frame);

    let mut body = title.nodes(m.title_pos, (plot_left, plot_top));
    let fy = snap(plot_top + ph);
    let (xl, xh) = (snap(px(x.ends.extent.0)), snap(px(x.ends.extent.1)));
    body.push(Node::line(Role::Axis, (xl - 0.5, fy), (xh + 0.5, fy), x.line.clone()));
    let mut diagnostics = diagnostics;
    let x_apart = (xh - xl).abs() >= (x_ws[0] + x_ws[1]) / 2.0;
    if !x_apart && x.ends.extent.0 != x.ends.extent.1 {
        diagnostics.push(diagnostic::diag::warn_axis_end_label_dropped(card.id, "axis_x"));
    }
    for ((at, label), labeled) in [xl, xh].iter().zip(&x.ends.labels).zip([x_apart, true]) {
        if xl != xh || labeled {
            body.push(Node::line(Role::Axis, (*at, fy), (*at, fy + FRAME_TICK), x.line.clone()));
        }
        if labeled {
            body.push(text_node(book, Role::Axis, (*at, fy + FRAME_TICK + X_LABEL_DROP), "middle", x.labels, label)?);
        }
    }
    if let Some((face, text)) = x.title {
        body.push(text_node(book, Role::Axis, (plot_left + pw / 2.0, fy + FRAME_TICK + X_TITLE_DROP), "middle", face, text)?);
    }
    let fx = snap(plot_left);
    let (yl, yh) = (snap(py(y.ends.extent.0)), snap(py(y.ends.extent.1)));
    body.push(Node::line(Role::Axis, (fx, yl + 0.5), (fx, yh - 0.5), y.line.clone()));
    let y_label_dy = y.labels.size * MIDDLE_DROP;
    let y_apart = (yh - yl).abs() >= y.labels.size;
    if !y_apart && y.ends.extent.0 != y.ends.extent.1 {
        diagnostics.push(diagnostic::diag::warn_axis_end_label_dropped(card.id, "axis_y"));
    }
    for ((at, label), labeled) in [yl, yh].iter().zip(&y.ends.labels).zip([y_apart, true]) {
        if yl != yh || labeled {
            body.push(Node::line(Role::Axis, (fx - FRAME_TICK, *at), (fx, *at), y.line.clone()));
        }
        if labeled {
            body.push(text_node(book, Role::Axis, (fx - FRAME_TICK - LABEL_GAP, at + y_label_dy), "end", y.labels, label)?);
        }
    }
    let mut y_title = None;
    if let Some((face, text)) = y.title {
        let node = text_node(book, Role::Axis, (content_left, yh - TITLE_OVER_FRAME), "start", face, text)?;
        y_title = node.bounds();
        body.push(node);
    }

    let multi = !spec.symbols.is_empty();
    let dot = crate::plot::points::point_area(plane, crate::geom::Size { width: pw, height: ph })?.sqrt() / 2.0;
    let glyph_of = |series: usize| if multi { Glyph::Open(spec.symbols[series], dot) } else { Glyph::Solid(dot) };
    // A click on an entry filters the chart to its series; a view the board holds on the legend is refused by the bind.
    let view = plane.legends().first().and_then(|legend| legend.toggle.as_ref()).map(crate::legend_view::LegendView::of_toggle);
    if let Some(key) = key {
        let key_base = yh - key_base_over_tick;
        let mut key_x = content_left;
        for ((series, name), w) in key.entries.iter().zip(&key_widths) {
            let center = (key_x + KEY_SYMBOL_X, key_base - key.face.size * MIDDLE_DROP);
            let ink = plane.series()[*series].paint.css();
            let (ring, mark) = point_nodes(Glyph::Open(spec.symbols[*series], radius), &ink, &canvas, halo, center, Role::Legend, crate::contract::legend_symbol_attrs(false));
            let label = text_node(book, Role::Legend, (key_x + KEY_NAME_X, key_base), "start", &key.face, name)?;
            let attrs = crate::contract::legend_label_attrs(None, false);
            let attrs = match &view {
                Some(view) => view.clickable(attrs, &plane.series()[*series].display),
                None => attrs,
            };
            body.extend(ring.into_iter().chain([mark, Node::group(Role::Legend, attrs, vec![label])]));
            key_x += KEY_NAME_X + w + KEY_ENTRY_GAP;
        }
    }

    // The x-ray's frame geometry: where the frame's lines, ticks and labels stand, and its end labels' boxes. Its gridlines go
    // under the points.
    let xray_frame = styles.xray.as_ref().map(|_| {
        let x_label_y = fy + FRAME_TICK + X_LABEL_DROP;
        let y_label_x = fx - FRAME_TICK - LABEL_GAP;
        let mut ends = Vec::new();
        for (at, w) in [xl, xh].iter().zip(x_ws) {
            ends.push(scene::Bounds { x1: at - w / 2.0, y1: x_label_y - x.labels.size, x2: at + w / 2.0, y2: x_label_y + x.labels.size / 4.0 });
        }
        for (at, w) in [yl, yh].iter().zip(y_ws) {
            ends.push(scene::Bounds { x1: y_label_x - w, y1: at + y_label_dy - y.labels.size, x2: y_label_x, y2: at + y_label_dy + y.labels.size / 4.0 });
        }
        crate::plot::xray::Frame { x_line: fy, y_line: fx, tick: FRAME_TICK, x_label_y, y_label_x, y_label_dy, ends }
    });
    let glyphs = layer.panels[0]
        .iter()
        .enumerate()
        .map(|(index, datum)| {
            let bind::bound::Pos::Num(xv) = datum.x else { return Err(diag::err_internal(format!("chart {} has a point with no number x under its range frame", card.id))) };
            let drawn = &plane.series()[datum.series];
            let role = Role::Mark { layer: 0, series: multi.then(|| drawn.display.clone()), datum: Some(index) };
            let mut aria = aria_attrs(Some(&datum.tooltip.text()), ItemRole::Point).map_err(diag::err_internal)?;
            // The page cards only what the x-ray's frame lines cannot seat.
            if let Some(point) = spec.points.get(index) {
                aria = if point.unsaid.is_empty() { aria.quick("data-dbt-printed", "") } else { aria.set("data-dbt-unsaid", point.unsaid.as_str()) };
            }
            let (ring, mark) = point_nodes(glyph_of(datum.series), &drawn.paint.css(), &canvas, halo, (px(xv), py(datum.y1)), role, aria);
            Ok((ring, linked(datum.href.as_ref(), point.link_open, mark)))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let mut scale_over = None;
    let mut scale_labels = Vec::new();
    if let (Some(xray), Some(frame)) = (&styles.xray, &xray_frame) {
        // A tick on a data end adds no gridline to the count: the frame's line and label already stand there.
        let thin = |ticks: &[(f64, String)], (lo, hi): (f64, f64)| {
            let ends = ticks.iter().filter(|(value, _)| *value == lo || *value == hi).count();
            crate::plot::xray::thinned(ticks, |(value, _)| *value, xray.lines + ends).into_iter().cloned().collect::<Vec<_>>()
        };
        let (x_scale, y_scale) = (thin(&spec.scale.0, spec.x.extent), thin(&spec.scale.1, spec.y.extent));
        let x_ticks: Vec<(f64, &str)> = x_scale.iter().map(|(value, text)| (px(*value), text.as_str())).collect();
        let y_ticks: Vec<(f64, &str)> = y_scale.iter().map(|(value, text)| (py(*value), text.as_str())).collect();
        let zeros = (x_scale.iter().any(|(value, _)| *value == 0.0).then(|| px(0.0)), y_scale.iter().any(|(value, _)| *value == 0.0).then(|| py(0.0)));
        let plot = scene::Bounds { x1: plot_left, y1: plot_top, x2: plot_left + pw, y2: plot_top + ph };
        // The halo separates a point from a gridline: the line stops that far past the point's own glyph.
        let points: Vec<scene::Bounds> = scene::marks(&glyphs.iter().map(|(_, mark)| mark.clone()).collect::<Vec<_>>())
            .iter()
            .map(|mark| mark.bounds)
            // A line stops around the y title as it does around a point.
            .chain(y_title)
            .map(|b| scene::Bounds { x1: b.x1 - GRID_HALO, y1: b.y1 - GRID_HALO, x2: b.x2 + GRID_HALO, y2: b.y2 + GRID_HALO })
            .collect();
        let (under, over, labels) = crate::plot::xray::frame_scale(xray, (&x_ticks, &y_ticks), zeros, frame, (plot, &points), book)?;
        body.push(under);
        scale_over = Some(over);
        scale_labels = labels;
    }

    // Points after the frame, so a point on the frame lies on it, its ring between.
    for (ring, mark) in glyphs {
        body.extend(ring);
        body.push(mark_group("symbol", "marks", vec![mark]).map_err(diag::err_internal)?);
    }

    // The x-ray's scale over the points.
    body.extend(scale_over.take());
    // Each point's name where the frame names its points: the seats the value labels' law finds, clear of every point and name.
    if let Some(face) = &spec.names {
        let anchors: Vec<(f64, f64)> = layer.panels[0]
            .iter()
            .map(|datum| match datum.x {
                bind::bound::Pos::Num(xv) => Ok((px(xv) - plot_left, py(datum.y1) - plot_top)),
                _ => Err(diag::err_internal(format!("chart {} has a point with no number x under its range frame", card.id))),
            })
            .collect::<Result<_, Diagnostic>>()?;
        let reach = radius + halo;
        let names: Vec<&str> = layer.panels[0].iter().map(|datum| plane.series()[datum.series].display.as_str()).collect();
        let reqs = anchors
            .iter()
            .zip(&names)
            .enumerate()
            .map(|(owner, (anchor, name))| {
                Ok(LabelReq { anchor: *anchor, width: width(book, face, name)?, preferred: CaptionSpot::of("right", (None, None), None).map_err(diag::err_internal)?, movable: true, authored: false, name: true, owner, group: owner, own_radius: reach, outside: false, gutter: None, shift: 0.0, equal: None, holds: false, clear: None })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        // The frame's lines, ticks, labels and gridlines drawn so far, in the plot's own coordinates, then the points.
        let mut kept = obstacles(&[], &[(body.as_slice(), (-plot_left, -plot_top))], &canvas)?;
        kept.extend(anchors.iter().map(|(ax, ay)| Obstacle::mark(Bounds::new(ax - reach, ay - reach, ax + reach, ay + reach))));
        // A y title on the plot's top edge stands above the data: its whole row is past the top for a name.
        if let Some(title) = y_title.filter(|title| title.y1 - GRID_HALO <= plot_top) {
            kept.push(Obstacle::mark(Bounds::new(-plot_left, title.y1 - plot_top, pw, title.y2 - plot_top)));
        }
        let mut field = Field { plot: (pw, ph), obstacles: kept, paths: anchors.iter().map(|anchor| vec![*anchor]).collect(), hover_scale: Vec::new() };
        let spots = place_value_labels(&reqs, &Priority::in_order(reqs.len()), face.size, &mut field);
        let mut named = Vec::new();
        for ((req, name), spot) in reqs.iter().zip(&names).zip(&spots) {
            let Some(spot) = spot else { continue };
            let anchor = match spot.align { "left" => "start", "right" => "end", _ => "middle" };
            let at = (plot_left + req.anchor.0 + spot.dx, plot_top + req.anchor.1 + spot.dy + measure::baseline_shift(spot.baseline, face.size));
            let mut node = text_node(book, Role::Chrome, at, anchor, face, name)?;
            node.attrs = node.attrs.extend(aria_attrs(Some(name), ItemRole::TextMark).map_err(diag::err_internal)?);
            named.push(node);
        }
        body.push(crate::contract::value_label_group("marks_names", named).map_err(diag::err_internal)?);
    }

    // The x-ray's drops from each point to the frame, which the page shows for the point under the pointer. A static render
    // has no pointer and draws none.
    if let (Some(xray), Some(frame)) = (styles.xray.as_ref().filter(|xray| xray.on_hover), &xray_frame) {
        let points = layer.panels[0]
            .iter()
            .zip(&spec.points)
            .map(|(datum, point)| {
                let bind::bound::Pos::Num(xv) = datum.x else { return Err(diag::err_internal(format!("chart {} has a point with no number x under its range frame", card.id))) };
                Ok(crate::plot::xray::Drop { at: (px(xv), py(datum.y1)), reach: radius + halo, x: point.x.as_str(), y: point.y.as_str() })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        body.extend(crate::plot::xray::drops(xray, &points, frame, &scale_labels, &canvas, book)?);
    }

    let data_box = Rect { x: plot_left, y: plot_top, width: pw, height: ph };
    let mut root = chart.svg(body);
    root.attrs = Attrs::new().set("class", "marks");
    let nodes = vec![root];
    Layout::boxed(nodes, |_| data_box, min_height, None, Decisions { legend: None }, diagnostics)
}
