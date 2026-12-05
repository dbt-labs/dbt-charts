//! Off-the-chart bars (`bar/off_chart.rs`, whose measuring runs on the font book,
//! which layout has not: the two copies stay apart until it is deleted): a bar past a value-axis
//! maximum runs to its card's top
//! edge (a horizontal bar's, the right one) and ends in a torn edge, so the outlier never shrinks the plot. Its value reads upward inside the bar from just
//! inside the plot's top, ending in an arrow, so the header above stays clear for the title: the tear and the arrow say
//! the bar goes on. The header content over the bars is lifted onto a band of the card's color, which paints over them.

use bind::bound::{OffChart as Style, Reveal};
use measure::shaped::{Font, FontBook};
use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Node, Role, Run, Shape, Transform};

use crate::plot::torn_outlier::retrace;

/// How far inside the plot's top a dropped label's arrow sits.
const PLOT_GAP: f64 = 6.0;
/// How far under its tear an upright label's arrow sits.
const TEAR_GAP: f64 = 6.0;
const MIN_CONTRAST: f64 = 4.5;
const BOLD: f32 = 600.0;
/// The lifted header band's opacity: the bars it covers show faintly through.
const BAND_OPACITY: f64 = 0.85;
/// The band's reach around a header line, as a share of its type size, or around a legend, of its box's height.
const BAND_PAD: f64 = 0.18;
/// A header line's band top above its tallest ink, as a share of its type size.
const BAND_TOP_PAD: f64 = 0.12;
/// The deepest a tear may bite into the room above the band it crosses, as a share of that room.
const TEAR_ROOM_SHARE: f64 = 0.4;
/// The gap between two strips under which the bar between them reads as a sliver, in px.
const BAND_SLIVER: f64 = 8.0;
/// How far a line's descenders reach below its baseline, as a share of its type size.
const DESCENT: f64 = 0.25;

struct Outlier {
    /// The bar's span across its value axis.
    x: (f64, f64),
    value: f64,
    ink: String,
    /// How deep its tear bites into the card.
    depth: f64,
    /// Where its column ends, which its label stays above.
    baseline: f64,
}

/// The cut bars of one plot: what the bars, the header and the labels each add, and the band that backs the header.
pub struct OffChart<'a> {
    style: &'a Style,
    /// The card's edge the bars run to, in plot coordinates: its top, or a horizontal bar's right.
    top: f64,
    /// The bars lie down: their value runs along x, and their label reads along them.
    horizontal: bool,
    canvas: &'a str,
    bars: Vec<Outlier>,
    /// The boxes of the lifted header content, halo included, in plot coordinates.
    content: Vec<scene::Bounds>,
    /// The band's rectangles, in card coordinates.
    strips: Vec<scene::Bounds>,
    /// The boxes of the floating legends over the plot, in plot coordinates. They never move.
    legends: Vec<scene::Bounds>,
    /// The header content that paints over the bars, on the band.
    front: Vec<Node>,
    /// A row sits on the plot's top in every category (a top axis's labels, a top table), so every label drops.
    row_above: bool,
}

fn reveal(reveal: Reveal) -> &'static str {
    match reveal {
        Reveal::Bar => "bar",
        Reveal::Chart => "chart",
    }
}

impl<'a> OffChart<'a> {
    pub fn new(style: &'a Style, top: f64, horizontal: bool, canvas: &'a str, row_above: bool) -> Self {
        Self { style, top, horizontal, canvas, bars: Vec::new(), content: Vec::new(), strips: Vec::new(), legends: Vec::new(), front: Vec::new(), row_above }
    }

    /// Whether the bars lie down, which draws no header over them to lift.
    pub fn horizontal(&self) -> bool {
        self.horizontal
    }

    /// The scale's larger bound: a bar whose value is past it is cut.
    pub fn max(&self) -> f64 {
        self.style.max
    }

    /// `reach` is the value's position on the plot's scale, which the hover runtime draws the bar
    /// to, and `ceiling` the axis maximum's, the plot's top, which its drawing keeps clear of.
    pub fn tear(&mut self, value: f64, x: (f64, f64), (baseline, reach, ceiling): (f64, f64, f64), ink: &str, mut nodes: Vec<Node>) -> Vec<Node> {
        if value > self.style.max {
            // The edge's bites run into the bar: down a column, left along a row.
            let inward = if self.horizontal { -1.0 } else { 1.0 };
            let mut edge = crate::plot::tear::ragged(x, self.top, inward, x.1 - x.0, value.to_bits());
            // Room above the highest band strip the bar crosses: a tear deeper than its share
            // scales down, so solid bar shows over the title.
            let room = self.content.iter().filter(|b| b.x1 < x.1 && b.x2 > x.0).map(|b| b.y1 - self.top).fold(f64::INFINITY, f64::min);
            let bite = edge.iter().map(|p| (p.1 - self.top).abs()).fold(0.0, f64::max);
            if room > 0.0 && bite > TEAR_ROOM_SHARE * room {
                let fit = TEAR_ROOM_SHARE * room / bite;
                for p in &mut edge {
                    p.1 = self.top + (p.1 - self.top) * fit;
                }
            }
            let depth = edge.iter().map(|p| (p.1 - self.top).abs()).fold(0.0, f64::max);
            let at = |along: f64, across: f64| if self.horizontal { (across, along) } else { (along, across) };
            let start = at(x.0, baseline);
            let mut path = scene::PathData::new().move_to(start.0, start.1);
            for &(along, across) in &edge {
                let to = at(along, across);
                path = path.line_to(to.0, to.1);
            }
            let end = at(x.1, baseline);
            retrace(&mut nodes, &path.line_to(end.0, end.1).close());
            // The hover runtime redraws a bar at true length upward only.
            if !self.horizontal {
                stamp_hover(&mut nodes, &Hover { length: baseline - reach, plot: baseline - ceiling, reveal: reveal(self.style.reveal) }, self.canvas);
            }
            self.bars.push(Outlier { x, value, ink: ink.to_string(), depth, baseline });
        }
        nodes
    }

    /// Marks the floating legend `nodes` (card coordinates, the plot at `origin`) as space a torn
    /// bar's label keeps clear of.
    pub fn keep_clear_of(&mut self, nodes: &[Node], origin: (f64, f64), fonts: &FontBook) -> Result<(), Diagnostic> {
        for node in nodes {
            if let Some(b) = measured_bounds(node, fonts, false)? {
                self.legends.push(scene::Bounds { x1: b.x1 - origin.0, y1: b.y1 - origin.1, x2: b.x2 - origin.0, y2: b.y2 - origin.1 });
            }
        }
        Ok(())
    }

    /// Every outlier's value, upright inside its bar from just under its tear, its arrow at the
    /// top. A label the lifted header content would cover drops to just inside the plot's top
    /// instead. With `row_above`, a row
    /// sits on the plot's top in every category (a top axis's labels, a top table), so all drop.
    /// A floating legend wins over the label: one it would cover moves down its bar's column to
    /// just under the legend, and is left out where it cannot clear the legend above the bar's foot. `texts` is what each cut bar
    /// prints, as `with_runs` repaints it.
    pub fn labels(&mut self, texts: &[(f64, String)], fonts: &FontBook) -> Result<Vec<Node>, Diagnostic> {
        if self.bars.is_empty() {
            return Ok(Vec::new());
        }
        let style = self.style;
        let size = style.size;
        let normal_ink = match &style.color {
            Some(color) => color.clone(),
            None => dbt_charts_color::ensure_readable_ink(&style.ink, self.canvas, bind::derived::OUTSIDE_INK_CONTRAST, style.board_ink.as_deref()).map_err(diag::err_internal)?,
        };
        let mut nodes = Vec::new();
        for bar in &self.bars {
            let name = texts.iter().find(|(value, _)| *value == bar.value).map(|(_, text)| text).ok_or_else(|| diag::err_internal(format!("an off-chart bar at {} with no label text", bar.value)))?;
            let text = format!("{name} \u{2192}");
            let length = fonts.weighted_advance(&text, &Font { family: &style.family, size, weight: Some(BOLD), italic: false, features: &[] }).map_err(diag::err_internal)?;
            if self.horizontal {
                // It reads along its bar, its arrow just inside the tear.
                let at = (self.top - bar.depth - TEAR_GAP, (bar.x.0 + bar.x.1) / 2.0 + measure::baseline_shift("middle", size));
                let narrow = bar.x.1 - bar.x.0 < size + 2.0;
                let ink = if narrow { normal_ink.clone() } else { dbt_charts_color::ensure_readable_ink(self.canvas, &bar.ink, MIN_CONTRAST, None).map_err(diag::err_internal)? };
                if narrow {
                    let halo = Shape::Rect { x: at.0 - length - 1.0, y: at.1 - size, w: length + 2.0, h: size + 3.0, rx: 3.0 };
                    nodes.push(Node::new(Role::Chrome, Attrs::new().set("fill", self.canvas), halo));
                }
                let attrs = Attrs::new().set("text-anchor", "end").vega("font-family", style.family.as_str()).num("font-size", size).set("font-weight", format!("{BOLD}")).set("fill", ink.as_str());
                nodes.push(Node::text(Role::Label, at, attrs, text.as_str()));
                continue;
            }
            let under_tear = self.top + bar.depth + TEAR_GAP;
            let covered = self.row_above || self.content.iter().any(|b| b.x1 < bar.x.1 && b.x2 > bar.x.0 && b.y1 < under_tear + length && b.y2 > under_tear);
            let mut end = if covered { PLOT_GAP } else { under_tear };
            let mut yielded = false;
            while let Some(legend) = self.legends.iter().find(|b| b.x1 < bar.x.1 && b.x2 > bar.x.0 && b.y1 < end + length && b.y2 > end) {
                end = legend.y2 + PLOT_GAP;
                yielded = true;
            }
            if yielded && end + length > bar.baseline {
                continue;
            }
            let at = ((bar.x.0 + bar.x.1) / 2.0 + measure::baseline_shift("middle", size), end);
            // A bar narrower than the type keeps its label legible on the card's color instead.
            let narrow = bar.x.1 - bar.x.0 < size + 2.0;
            let ink = if narrow { normal_ink.clone() } else { dbt_charts_color::ensure_readable_ink(self.canvas, &bar.ink, MIN_CONTRAST, None).map_err(diag::err_internal)? };
            if narrow {
                let halo = Shape::Rect { x: at.0 - size, y: end - 1.0, w: size + 3.0, h: length + 2.0, rx: 3.0 };
                nodes.push(Node::new(Role::Chrome, Attrs::new().set("fill", self.canvas), halo));
            }
            let attrs = Attrs::new().set("text-anchor", "end").vega("font-family", style.family.as_str()).num("font-size", size).set("font-weight", format!("{BOLD}")).set("fill", ink.as_str());
            // The hover runtime copies an outlier's label over its true-length drawing.
            let attrs = attrs.set("data-dbt-off-chart-label", "");
            nodes.push(Node::text(Role::Label, at, attrs, text.as_str()).with_transform(Transform::Rotate { deg: -90.0, about: Some(at) }));
        }
        Ok(nodes)
    }

    /// Moves every header line of a class in `lines` and the legend above the plot (in `head`,
    /// card coordinates, the plot `plot_w` wide at `origin`) to `front`, on one band of the card's color,
    /// `BAND_OPACITY` opaque and as wide as the text it backs, so the header always paints over the
    /// torn bars. Call it before the bars tear: each tear fits the room above the band. The band and the
    /// lines carry `data-dbt-lifted`, which the hover runtime copies
    /// over the bars it draws at true length, crossed or not. The band is one shape, the strips
    /// behind each line merged, so where two meet the bars show through it once.
    pub fn lift(&mut self, head: &mut Vec<Node>, origin: (f64, f64), plot_w: f64, lines: &[&str], fonts: &FontBook) -> Result<(), Diagnostic> {
        let mut strips: Vec<scene::Bounds> = Vec::new();
        let mut lifted: Vec<usize> = Vec::new();
        for (i, node) in head.iter_mut().enumerate() {
            let class = node.attrs.get("class").unwrap_or_default();
            let strip = if node.role == Role::Legend {
                // A legend beside the plot is out of every bar's reach.
                let over_plot = |b: &scene::Bounds| b.y1 < origin.1 && b.x1 < origin.0 + plot_w && b.x2 > origin.0;
                measured_bounds(node, fonts, false)?.filter(over_plot).map(|b| {
                    let pad = BAND_PAD * (b.y2 - b.y1);
                    scene::Bounds { x1: b.x1 - pad, y1: b.y1 - pad, x2: b.x2 + pad, y2: b.y2 + pad }
                })
            } else if lines.iter().any(|line| class.split(' ').any(|c| c == *line)) {
                let size = node.attrs.get_num("font-size").ok_or_else(|| diag::err_internal("a lifted header line carries a font-size"))?;
                let pad = BAND_PAD * size;
                let b = measured_bounds(node, fonts, true)?.ok_or_else(|| diag::err_internal("a lifted header line carries a font-family"))?;
                Some(scene::Bounds { x1: b.x1 - pad, y1: b.y1, x2: b.x2 + pad, y2: b.y2 + DESCENT * size + pad })
            } else {
                None
            };
            if let Some(strip) = strip {
                strips.push(strip);
                lifted.push(i);
                node.attrs = std::mem::take(&mut node.attrs).set("data-dbt-lifted", "");
            }
        }
        if lifted.is_empty() {
            return Ok(());
        }
        strips.sort_by(|a, b| a.y1.total_cmp(&b.y1));
        let mut merged: Vec<scene::Bounds> = Vec::new();
        for strip in strips {
            match merged.last_mut() {
                Some(last) if strip.y1 <= last.y2 => *last = last.union(strip),
                _ => merged.push(strip),
            }
        }
        for b in &merged {
            self.content.push(scene::Bounds { x1: b.x1 - origin.0, y1: b.y1 - origin.1, x2: b.x2 - origin.0, y2: b.y2 - origin.1 });
        }
        self.strips = merged;
        for i in lifted.into_iter().rev() {
            self.front.insert(0, head.remove(i));
        }
        Ok(())
    }

    /// Backs each text of `after` (nodes painted after the bars, in card coordinates) that sits
    /// above the plot on a torn bar, a top axis's label or a top table's cell, with the band across
    /// that bar: its ink is chosen for the card, not for the bar.
    pub fn back(&mut self, after: &mut [Node], outer: scene::Affine, origin: (f64, f64), fonts: &FontBook) -> Result<(), Diagnostic> {
        for node in after {
            let at = outer.then_inner(&node.affine());
            if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
                self.back(children, at, origin, fonts)?;
                continue;
            }
            if !matches!(&node.shape, Shape::Text { at, runs, .. } if text_lines(*at, runs).iter().any(|(text, _)| !text.trim().is_empty())) {
                continue;
            }
            let Some(size) = node.attrs.get_num("font-size") else { continue };
            let Some(text) = measured_bounds(node, fonts, true)?.map(|b| b.transformed(&at)) else { continue };
            if text.y2 > origin.1 {
                continue;
            }
            let mut crossed = false;
            for &Outlier { x: (left, right), .. } in &self.bars {
                let (left, right) = (origin.0 + left, origin.0 + right);
                if text.x1 < right && text.x2 > left {
                    let y2 = (text.y2 + (DESCENT + BAND_PAD) * size).min(origin.1);
                    self.strips.push(scene::Bounds { x1: text.x1.min(left), y1: text.y1, x2: text.x2.max(right), y2 });
                    crossed = true;
                }
            }
            if crossed {
                node.attrs = std::mem::take(&mut node.attrs).set("data-dbt-lifted", "");
            }
        }
        Ok(())
    }

    /// The band, then the header content `lift` moved over the bars, in card coordinates. Two
    /// strips that nearly touch join where they share x, so no sliver of bar shows between lines.
    pub fn front(&mut self) -> Vec<Node> {
        if self.strips.is_empty() {
            return std::mem::take(&mut self.front);
        }
        let mut band = scene::PathData::new();
        let rect = |band: scene::PathData, x: (f64, f64), y: (f64, f64)| band.move_to(x.0, y.0).line_to(x.1, y.0).line_to(x.1, y.1).line_to(x.0, y.1).close();
        for a in &self.strips {
            band = rect(band, (a.x1, a.x2), (a.y1, a.y2));
            for b in &self.strips {
                let (x1, x2, gap) = (a.x1.max(b.x1), a.x2.min(b.x2), b.y1 - a.y2);
                if x1 < x2 && gap > 0.0 && gap < BAND_SLIVER {
                    band = rect(band, (x1, x2), (a.y2, b.y1));
                }
            }
        }
        let attrs = Attrs::new().set("fill", self.canvas).num("fill-opacity", BAND_OPACITY).set("data-dbt-lifted", "");
        let mut front = vec![Node::new(Role::Chrome, attrs, Shape::Path(band))];
        front.append(&mut self.front);
        front
    }
}

/// A node's box in its parent's frame, its text measured with `fonts`: header text carries no
/// measured box of its own. With `fit_ink` a text's top is its tallest glyph's ink plus
/// `BAND_TOP_PAD`, not a full em.
pub fn measured_bounds(node: &Node, fonts: &FontBook, fit_ink: bool) -> Result<Option<scene::Bounds>, Diagnostic> {
    let own = match &node.shape {
        Shape::Text { at, runs, .. } => {
            let (Some(family), Some(size)) = (node.attrs.get("font-family"), node.attrs.get_num("font-size")) else {
                return Ok(None);
            };
            let mut union: Option<scene::Bounds> = None;
            for (text, (x, y)) in text_lines(*at, runs) {
                let width = fonts.raw_advance(&text, &Font { family, size, weight: None, italic: false, features: &[] }).map_err(diag::err_internal)?;
                let left = match node.attrs.get("text-anchor") {
                    Some("middle") => x - width / 2.0,
                    Some("end") => x - width,
                    _ => x,
                };
                let above = if fit_ink { fonts.ink_ascent(&text, family, size).map_err(diag::err_internal)? + BAND_TOP_PAD * size } else { size };
                let line = scene::Bounds { x1: left, y1: y - above, x2: left + width, y2: y };
                union = Some(union.map_or(line, |u| u.union(line)));
            }
            union
        }
        Shape::Group(children) | Shape::Link(children) => {
            let mut union: Option<scene::Bounds> = None;
            for child in children {
                if let Some(b) = measured_bounds(child, fonts, fit_ink)? {
                    let b = b.transformed(&child.affine());
                    union = Some(union.map_or(b, |u| u.union(b)));
                }
            }
            union
        }
        _ => node.bounds(),
    };
    Ok(own)
}

/// A text's lines with their anchors: its own characters, then a tspan wherever one steps down.
fn text_lines(at: (f64, f64), runs: &[Run]) -> Vec<(String, (f64, f64))> {
    let mut lines = vec![(String::new(), at)];
    for run in runs {
        let (chars, to) = match run {
            Run::Chars(chars) => (chars.text.clone(), None),
            Run::Title(_) => continue,
            Run::Tspan { x, y, dy, runs, .. } => {
                let chars = runs.iter().filter_map(|r| if let Run::Chars(c) = r { Some(c.text.as_str()) } else { None }).collect();
                let from = lines[lines.len() - 1].1;
                (chars, (y.is_some() || dy.is_some()).then(|| (x.unwrap_or(from.0), y.unwrap_or(from.1) + dy.unwrap_or(0.0))))
            }
        };
        match to {
            Some(to) => lines.push((chars, to)),
            None => lines.last_mut().expect("starts with a line").0.push_str(&chars),
        }
    }
    lines
}

/// What the hover runtime needs to draw a bar at true length, in plot pixels.
struct Hover {
    length: f64,
    /// The plot's height, which a spiral keeps clear of.
    plot: f64,
    /// What hovering redraws at true length (`data-dbt-off-chart-reveal`): `bar` or `chart`.
    reveal: &'static str,
}

/// Stamps `hover` on the bar's filled shape (not a second, outline-only pass), with its edge:
/// the width of a canvas-colored outline the knockout cuts out of the bar, so the visible bar
/// sits half of it inside its shape.
fn stamp_hover(nodes: &mut [Node], hover: &Hover, canvas: &str) {
    for node in nodes {
        match &mut node.shape {
            Shape::Path(_) if node.attrs.get("fill") != Some("none") => {
                let haloed = node.attrs.get("stroke").is_some_and(|stroke| stroke.eq_ignore_ascii_case(canvas));
                // SVG's own default stroke width.
                let edge = if haloed { node.attrs.get_num("stroke-width").unwrap_or(1.0) } else { 0.0 };
                node.attrs = std::mem::take(&mut node.attrs)
                    .num("data-dbt-off-chart", hover.length)
                    .num("data-dbt-off-chart-plot", hover.plot)
                    .num("data-dbt-off-chart-edge", edge)
                    .set("data-dbt-off-chart-reveal", hover.reveal);
            }
            Shape::Group(children) | Shape::Link(children) | Shape::ClipPath(children) => stamp_hover(children, hover, canvas),
            _ => {}
        }
    }
}
