//! Torn outlier bars (`style.torn_outlier`): the value axis ends at the
//! resolved `torn_break`, every segment that crosses it is torn there, and each
//! segment end above it floats as a labeled cap in a band beyond the plot. One
//! law for both orientations: geometry is kept in (band-axis, value-axis)
//! coordinates and `torn_path` transposes it for a horizontal bar. Every wave
//! comes from `crate::torn`.

use std::collections::HashMap;
use std::hash::Hash;

use d3rs::scale::Continuous;
use scene::{Attrs, Node, Role, Shape};

use crate::plot::placement::EPS;
use crate::plot::seat::{Own, Seats};
use crate::plot::tear::{Cubic, torn_fill, torn_slice};
use crate::text_ink;
use crate::vega_bounds::Bounds;

/// The gap between a cap or bar and its label.
const CAP_GAP: f64 = 4.0;

/// The shortest a cap gets, in label lines: long enough to read as a piece of its bar.
const MIN_CAP_LINES: f64 = 2.0;

/// How far the lowest cap floats past the break, in label lines: far enough to read as
/// lifted off its bar.
const LIFT_LINES: f64 = 2.0;

/// The space between caps that clear one another, in label lines.
const SPACE_LINES: f64 = 1.0;

/// How a cap's label reads: its face, the canvas a label inside a torn stub is knocked out
/// against, and the text a value prints as.
pub struct CapLabels<'a> {
    pub family: &'a str,
    pub size: f64,
    pub weight: &'a str,
    /// `None` takes `ink`.
    pub color: Option<&'a str>,
    pub ink: &'a str,
    pub canvas: &'a str,
    pub text: &'a dyn Fn(f64) -> Result<String, String>,
    /// A text's advance in the face.
    pub width: &'a dyn Fn(&str) -> Result<f64, String>,
}

/// Where a segment lies against the break.
#[derive(PartialEq, Debug)]
enum Part {
    Below,
    Crossing,
    Above,
}

pub struct Torn {
    pub break_value: f64,
    horizontal: bool,
    band: f64,
    cap: f64,
    /// Value labels show on the bars below the break.
    labeled: bool,
    /// The band's length beyond the plot, decided once by `plan`.
    band_px: f64,
}

/// One cap in value order: its column, its value, and whether it starts a segment.
type Rung<K> = (K, f64, bool);

/// The caps in value order, lowest first; at a segment boundary the lower segment's end
/// cap comes before the upper one's start cap.
struct Ladder<K> {
    rungs: Vec<Rung<K>>,
    counts: HashMap<K, usize>,
    /// The space between caps that clear one another.
    space: f64,
}

impl<K: Eq + Hash + Clone> Ladder<K> {
    fn new(mut rungs: Vec<Rung<K>>, space: f64) -> Self {
        rungs.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.cmp(&b.2)));
        let mut counts = HashMap::new();
        for rung in &rungs {
            *counts.entry(rung.0.clone()).or_default() += 1;
        }
        Self { rungs, counts, space }
    }

    /// How far past cap `j`'s far edge cap `i` (later in value order) must start: a column's
    /// caps part, except two meeting at a segment boundary, which part by the stack's own
    /// seam, the stroke they carry; a cap of a higher value in another column clears every
    /// lower one; caps of one value in different columns sit level.
    fn parting(&self, j: usize, i: usize) -> Option<f64> {
        let (a, b) = (&self.rungs[j], &self.rungs[i]);
        if a.0 == b.0 {
            Some(if !a.2 && b.2 && a.1 == b.1 { 0.0 } else { self.space })
        } else {
            (a.1 < b.1).then_some(self.space)
        }
    }

    fn lone(&self, i: usize) -> bool {
        self.counts[&self.rungs[i].0] == 1
    }

    /// The longest run of caps that must clear one another.
    fn longest(&self) -> f64 {
        let mut run = vec![1_usize; self.rungs.len()];
        for i in 0..run.len() {
            for j in 0..i {
                if self.parting(j, i).is_some() {
                    run[i] = run[i].max(run[j] + 1);
                }
            }
        }
        run.into_iter().max().unwrap_or(0) as f64
    }

    /// What a vertical band keeps above its top cap: a lone cap's label sits past it, a stacked
    /// column's top label centers on its cap's far edge.
    fn above(&self, horizontal: bool, font_size: f64) -> f64 {
        if horizontal || self.rungs.is_empty() {
            0.0
        } else if (0..self.rungs.len()).any(|i| self.lone(i)) {
            CAP_GAP + font_size
        } else {
            font_size / 2.0
        }
    }
}

/// One segment's cap, before the band places it: the end of a segment above
/// the break, or the start of a segment lying wholly above it.
struct Cap {
    role: Role,
    along: (f64, f64),
    anchor: f64,
    start: bool,
    fill: String,
    stroke: String,
    stroke_w: f64,
    opacity: Option<f64>,
    aria: Option<String>,
}

/// The two tears across the plot, the caps, and each column's band extent and the far end
/// of its stack, keyed by the column's start along the band axis. `tear` is the bottom of the
/// chunk a torn bar is missing, `far_tear` its top: the stubs and start caps take the one, the end
/// caps the other, so a cap never mates with its stub.
#[derive(Default)]
pub struct Caps {
    tear: Vec<Cubic>,
    far_tear: Vec<Cubic>,
    caps: Vec<Cap>,
    ends: HashMap<u64, Column>,
}

/// A column's band extent, the far end of its stack, and the hover identity of the segment there.
struct Column {
    along: (f64, f64),
    end: f64,
    aria: Option<String>,
}

/// What one painted segment hands `Torn::segment`.
pub struct Seg<'a> {
    /// The segment's `[start, end]` in the measure's units.
    pub span: (f64, f64),
    /// The segment's extent along the band axis.
    pub along: (f64, f64),
    /// `(fill, stroke, stroke width, fill opacity)`.
    pub paint: (&'a str, &'a str, f64, Option<f64>),
    pub role: Role,
    /// The segment's `aria-label`, which its caps and their labels repeat so hover recedes them with it.
    pub aria: Option<&'a str>,
}

impl Torn {
    /// `band` is the fraction of the plot's value-axis length the cap band takes beyond the tear;
    /// `cap` is a cap's length along the value axis, as a multiple of the bar's thickness.
    pub fn new(break_value: f64, horizontal: bool, band: f64, cap: f64) -> Self {
        Self { break_value, horizontal, band, cap, labeled: false, band_px: 0.0 }
    }

    /// Pixels outward along the value axis: down the screen is positive, so up is `-1`.
    fn outward(&self) -> f64 {
        if self.horizontal { 1.0 } else { -1.0 }
    }

    /// The value domain ends exactly at the break, never niced past it; its low end is zero
    /// or, when a bar hangs below zero, the resolved floor.
    pub fn pin_domain(&self, lo: &mut f64, hi: &mut f64, ticks: &mut Vec<f64>) {
        (*lo, *hi) = (lo.min(0.0), self.break_value);
        ticks.retain(|&tick| tick <= self.break_value * (1.0 + 1e-9));
    }

    fn part(&self, (start, end): (f64, f64)) -> Part {
        if end <= self.break_value {
            Part::Below
        } else if start >= self.break_value {
            Part::Above
        } else {
            Part::Crossing
        }
    }

    /// The caps of a plot torn at the break, with its two torn edges across the plot that every
    /// torn bar and its caps take their stretch of: a chunk of each torn bar is missing, so its
    /// stub and its cap are cut by two different tears. Torn paper sized to the bars'
    /// `thickness`, both seeded by the break. Neither is drawn itself.
    pub fn caps_on(&self, linear: &Continuous, plot_along: f64, plot_depth: f64, thickness: f64) -> Caps {
        let edge = linear.scale(self.break_value);
        let tear = |seed| crate::plot::tear::ragged_cubics((0.0, plot_along), edge, crate::plot::tear::torn_inward(edge, 0.0, plot_depth), thickness, seed);
        let seed = self.break_value.to_bits();
        Caps { tear: tear(seed), far_tear: tear(!seed), ..Caps::default() }
    }

    /// Category gridlines at `boundaries` (band-axis pixels) from the plot's zero edge up to the break.
    pub fn category_grid(&self, linear: &Continuous, boundaries: &[f64], zero_px: f64, attrs: &Attrs) -> Vec<Node> {
        const CRISP: f64 = 0.5;
        let tear = linear.scale(self.break_value);
        boundaries
            .iter()
            .map(|&along| {
                let (from, to) = if self.horizontal {
                    ((tear, along + CRISP), (zero_px, along + CRISP))
                } else {
                    ((along + CRISP, tear), (along + CRISP, zero_px + CRISP))
                };
                crate::dash::line(Role::Grid, from, to, attrs.clone())
            })
            .collect()
    }

    /// The boundaries between bands: the plot's edges and the midpoint of each gap.
    pub fn band_boundaries(lefts: &[f64], bandwidth: f64, extent: f64) -> Vec<f64> {
        let mut lefts = lefts.to_vec();
        lefts.sort_by(f64::total_cmp);
        let mut boundaries = vec![0.0];
        boundaries.extend(lefts.windows(2).map(|pair| (pair[0] + bandwidth + pair[1]) / 2.0));
        boundaries.push(extent);
        boundaries
    }

    /// The caps a segment `[start, end]` owes: its end above the break, and its start too
    /// when it lies wholly above it.
    fn cap_ends(&self, (start, end): (f64, f64)) -> Vec<(f64, bool)> {
        [(end, false), (start, true)].into_iter().filter(|&(at, _)| at > self.break_value && end > self.break_value).collect()
    }

    /// Sizes the band once, before the plot is fit, from `pane_len`, the chart's length along
    /// the value axis: its share of the plot that fills the rest of the pane.
    pub fn size_band(&mut self, pane_len: f64) {
        self.band_px = self.band * pane_len / (1.0 + self.band);
    }

    /// One painted segment: untouched below the break, torn at it across it, and
    /// not drawn above it; the caps it owes join `caps`.
    pub fn segment(&self, caps: &mut Caps, seg: Seg, linear: &Continuous, mut nodes: Vec<Node>) -> Vec<Node> {
        let (start, end) = seg.span;
        let (fill, stroke, stroke_w, opacity) = seg.paint;
        let aria = seg.aria.map(str::to_string);
        let column = caps.ends.entry(seg.along.0.to_bits()).or_insert(Column { along: seg.along, end: 0.0, aria: None });
        if end >= column.end {
            column.end = end;
            column.aria = aria.clone();
        }
        let mut cap = |anchor: f64, start: bool| {
            caps.caps.push(Cap { role: seg.role.clone(), along: seg.along, anchor, start, fill: fill.into(), stroke: stroke.into(), stroke_w, opacity, aria: aria.clone() });
        };
        for (anchor, is_start) in self.cap_ends(seg.span) {
            cap(anchor, is_start);
        }
        match self.part(seg.span) {
            Part::Below => nodes,
            Part::Above => Vec::new(),
            Part::Crossing => {
                // The bar's stretch of the tear, moved out until its highest point is on the break.
                let cubics = torn_slice(&caps.tear, seg.along.0, seg.along.1, self.outward() * slice_top(&caps.tear, seg.along, linear.scale(self.break_value)));
                retrace(&mut nodes, &torn_fill(&cubics, linear.scale(start), self.horizontal));
                nodes
            }
        }
    }

    /// An end above the break prints on its cap, so a plain label anchored there prints
    /// nothing, and its empty mark sits at the break, where the bar now ends.
    pub fn mute<'a>(&mut self, sites: impl Iterator<Item = (&'a mut f64, &'a mut bool, &'a mut f64)>) {
        let mut labeled = false;
        for (at, blank, width) in sites {
            if self.mutes(*at) {
                *at = self.break_value;
                *blank = true;
                *width = 0.0;
            }
            labeled |= !*blank;
        }
        self.labeled = labeled;
    }

    /// Whether a label anchored at `anchor` is muted: an end above the break prints on its cap.
    pub fn mutes(&self, anchor: f64) -> bool {
        anchor > self.break_value
    }

    /// Whether value labels show on the bars below the break; where none does, the tallest whole bar names its value.
    pub fn set_labeled(&mut self, labeled: bool) {
        self.labeled = labeled;
    }

    /// The band's length beyond the plot.
    pub fn band_len(&self) -> f64 {
        self.band_px
    }

    /// The room a horizontal chart's labels take past the last cap, `ends` being every
    /// segment end; a vertical chart's labels sit beside their caps.
    pub fn label_room(&self, ends: impl Iterator<Item = f64>, text: &dyn Fn(f64) -> Result<String, String>, width: &dyn Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
        if !self.horizontal {
            return Ok(0.0);
        }
        let mut widest = 0.0_f64;
        for end in ends.filter(|&end| end > self.break_value) {
            widest = widest.max(width(&text(end)?)?);
        }
        Ok(CAP_GAP + widest)
    }

    /// Every cap and its label, and the tallest untorn bar's label, which takes the first clear seat (`Seats::clear`) of its home
    /// and a slide inside its bar toward the base, or is left out. Caps of different values never overlap along the value axis: a
    /// higher value always sits wholly further out.
    pub fn caps(&self, caps: Caps, linear: &Continuous, font: &CapLabels, fonts: &impl crate::plot::rail::RailFonts, seats: &mut Seats) -> Result<Vec<Node>, String> {
        let Caps { tear, far_tear, mut caps, ends } = caps;
        let ink = font.color.unwrap_or(font.ink);
        // A label names its bar's datum inside a value-label group, so hover recedes it with its bar.
        let text_node = |at: (f64, f64), anchor: &str, baseline: &str, fill: &str, text: String, aria: Option<&str>| -> Result<Node, String> {
            let attrs = Attrs::new()
                .set("text-anchor", anchor)
                .vega("font-family", font.family)
                .num("font-size", font.size)
                .set("font-weight", font.weight)
                .set("fill", fill)
                .extend(crate::contract::aria_attrs(aria, crate::contract::ItemRole::TextMark)?)
                .extend(crate::contract::owner_attrs(aria));
            let node = crate::text::plain(fonts, Role::Label, (at.0, at.1 + measure::baseline_shift(baseline, font.size)), attrs, &text)?;
            match aria {
                Some(_) => crate::contract::value_label_group("layer_0_marks", vec![node]),
                None => Ok(node),
            }
        };
        let s = self.outward();
        let break_px = linear.scale(self.break_value);
        // How far a stretch of the tear sits below the break: its highest point and its lowest notch.
        let below = |cubics: &[Cubic]| cubics.iter().flatten().map(|p| (p.1 - break_px).abs()).fold((f64::MAX, 0.0_f64), |(top, bite), d| (top.min(d), bite.max(d)));
        let mut nodes = Vec::new();
        // The tallest bar the tear leaves whole names its value, short of the torn stub's
        // lowest notch so the stub still reads taller: past its end where that fits, else inside it.
        let tallest = ends.values().filter(|column| column.end <= self.break_value).max_by(|a, b| a.end.total_cmp(&b.end));
        if let (false, Some(&Column { along, end, ref aria })) = (self.labeled, tallest) {
            let text = (font.text)(end)?;
            let width = (font.width)(&text)?;
            let reach = if self.horizontal { width } else { font.size };
            let (end_px, base_px, mid) = (linear.scale(end), linear.scale(0.0), (along.0 + along.1) / 2.0);
            let (top, bite) = below(&torn_slice(&tear, along.0, along.1, 0.0));
            let notch = break_px - s * (bite - top);
            let fits = s * (notch - end_px) >= CAP_GAP + reach;
            let bar = if self.horizontal {
                Bounds::new(base_px.min(end_px), along.0, base_px.max(end_px), along.1)
            } else {
                Bounds::new(along.0, base_px.min(end_px), along.1, base_px.max(end_px))
            };
            let seat = |at: f64, inside: bool| {
                let (anchor, baseline) = match (self.horizontal, inside) {
                    (true, false) => ("start", "middle"),
                    (true, true) => ("end", "middle"),
                    (false, false) => ("middle", "bottom"),
                    (false, true) => ("middle", "top"),
                };
                let align = match anchor { "start" => "left", "end" => "right", _ => "center" };
                let (x, y) = if self.horizontal { (at, mid) } else { (mid, at) };
                (at, inside, anchor, baseline, text_ink::text_ink(x, y, width, font.size, align, baseline))
            };
            let home = fits.then(|| seat(end_px + s * CAP_GAP, false));
            let slides = (0..=(end_px - base_px).abs().floor() as usize).map(|step| seat(end_px - s * (CAP_GAP + step as f64), true)).take_while(|(.., b)| bar.x1 - EPS <= b.x1 && bar.y1 - EPS <= b.y1 && b.x2 <= bar.x2 + EPS && b.y2 <= bar.y2 + EPS);
            let own = Own::Bar { bar, horizontal: self.horizontal };
            let anchor = if self.horizontal { (end_px, mid) } else { (mid, end_px) };
            if let Some((at, inside, text_anchor, baseline, held)) = home.into_iter().chain(slides).find(|(.., b)| seats.clear(b, anchor, Some(&own))) {
                seats.hold(held);
                let fill = if inside { font.canvas } else { ink };
                let at = if self.horizontal { (at, mid) } else { (mid, at) };
                nodes.push(text_node(at, text_anchor, baseline, fill, text, aria.as_deref())?);
            }
        }
        if caps.is_empty() {
            return Ok(nodes);
        }
        caps.sort_by(|a, b| a.anchor.total_cmp(&b.anchor).then(a.start.cmp(&b.start)).then(a.along.0.total_cmp(&b.along.0)));
        let mut ladder = Ladder::new(caps.iter().map(|cap| (cap.along.0.to_bits(), cap.anchor, cap.start)).collect(), SPACE_LINES * font.size);
        let above = ladder.above(self.horizontal, font.size);
        let band_len = self.band_px - above;
        let longest = ladder.longest();
        let thickest = caps.iter().map(|cap| cap.along.1 - cap.along.0).fold(0.0, f64::max);
        // A band shorter than the ladder wants squeezes its lift and spacing with its caps.
        let wanted = LIFT_LINES * font.size + longest * MIN_CAP_LINES * font.size + (longest - 1.0) * ladder.space;
        let squeeze = (band_len / wanted).min(1.0);
        let lift = LIFT_LINES * font.size * squeeze;
        ladder.space *= squeeze;
        // `cap` bar thicknesses, but never under `MIN_CAP_LINES` label lines, however thin the bar.
        let len = (self.cap * thickest).max(MIN_CAP_LINES * font.size * squeeze).min((band_len - lift - (longest - 1.0) * ladder.space) / longest);
        if len < 1.0 {
            return Err(diagnostic::refuse!("bar: outlier caps that do not fit the cap band (raise style.outliers.cap.band or the chart height) are not supported"));
        }
        // Each cap's near edge (its distance past the tear) maps its value linearly onto the
        // band, then moves up just enough to clear the caps it must, and back down under the
        // band's end.
        let (lo, top) = (lift, band_len - len);
        let peak = caps.iter().map(|cap| cap.anchor).fold(f64::MIN, f64::max);
        let mut near: Vec<f64> = caps.iter().map(|cap| lo + (cap.anchor - self.break_value) / (peak - self.break_value) * (top - lo)).collect();
        for i in 0..caps.len() {
            for j in 0..i {
                if let Some(gap) = ladder.parting(j, i) {
                    near[i] = near[i].max(near[j] + len + gap);
                }
            }
        }
        for i in (0..caps.len()).rev() {
            near[i] = near[i].min(top);
            for k in i + 1..caps.len() {
                if let Some(gap) = ladder.parting(i, k) {
                    near[i] = near[i].min(near[k] - len - gap);
                }
            }
        }
        for (i, (cap, near)) in caps.iter().zip(near).enumerate() {
            let (near_px, far_px) = (break_px + s * near, break_px + s * (near + len));
            // A cap's torn edge is its bar's stretch of a tear: an end cap's faces the break, its
            // lowest notch `near` past it, cut by the far tear; a start cap's faces away and is
            // cut by the near one, as a torn bar's top is.
            let edge = if cap.start { &tear } else { &far_tear };
            let (top, depth) = below(&torn_slice(edge, cap.along.0, cap.along.1, 0.0));
            let (by, flat) = if cap.start { (s * (near + len + top), near_px) } else { (s * (near + depth), far_px) };
            let cubics = torn_slice(edge, cap.along.0, cap.along.1, by);
            let mut attrs = Attrs::new().set("class", "torn-cap").set("fill", cap.fill.as_str()).num_some("fill-opacity", cap.opacity);
            if cap.stroke_w > 0.0 && cap.stroke != "none" && !cap.stroke.is_empty() {
                attrs = attrs.set("stroke", cap.stroke.as_str()).num("stroke-width", cap.stroke_w);
            }
            let aria = cap.aria.as_deref();
            let path = Node::path(cap.role.clone(), torn_fill(&cubics, flat, self.horizontal), attrs.extend(crate::contract::aria_attrs(aria, crate::contract::ItemRole::Bar)?));
            nodes.push(match aria {
                Some(_) => crate::contract::mark_group("rect", "layer_0_marks", vec![path])?,
                None => path,
            });
            if cap.start {
                continue;
            }
            let text = (font.text)(cap.anchor)?;
            let mid_along = (cap.along.0 + cap.along.1) / 2.0;
            // A lone cap's label sits past it; a stacked column's sit beside their caps at the
            // segment's end, which is the boundary with the next segment's cap.
            nodes.push(match (ladder.lone(i), self.horizontal) {
                (true, true) => text_node((far_px + CAP_GAP, mid_along), "start", "middle", ink, text, aria)?,
                (true, false) => text_node((mid_along, far_px - CAP_GAP), "middle", "bottom", ink, text, aria)?,
                (false, true) => text_node((far_px, cap.along.1 + CAP_GAP), "middle", "top", ink, text, aria)?,
                (false, false) => text_node((cap.along.1 + CAP_GAP, far_px), "start", "middle", ink, text, aria)?,
            });
        }
        Ok(nodes)
    }
}

/// How far below the break the highest point of the tear's stretch across `along` sits: the
/// stretch moves out by this much, so every torn bar reaches the break.
fn slice_top(tear: &[Cubic], along: (f64, f64), break_px: f64) -> f64 {
    torn_slice(tear, along.0, along.1, 0.0).iter().flatten().map(|p| (p.1 - break_px).abs()).fold(f64::MAX, f64::min)
}

/// Swaps every rect or path among `nodes` (a mark's group, link and clip included) for `path`, given
/// in the frame `nodes` are drawn in: a group that translates its children (a ladder bar cut from its
/// own anchor) gets the path moved back by that translate.
pub fn retrace(nodes: &mut [Node], path: &scene::PathData) {
    for node in nodes {
        match &mut node.shape {
            Shape::Rect { .. } | Shape::Path(_) => node.shape = Shape::Path(path.clone()),
            Shape::Group(children) | Shape::Link(children) | Shape::ClipPath(children) => {
                let (dx, dy) = node.transform.iter().fold((0.0, 0.0), |(dx, dy), t| match *t {
                    scene::Transform::Translate { x, y } => (dx - x, dy - y),
                    _ => (dx, dy),
                });
                retrace(children, &moved(path, dx, dy));
            }
            _ => {}
        }
    }
}

fn moved(path: &scene::PathData, dx: f64, dy: f64) -> scene::PathData {
    use scene::PathCommand::{A, C, L, M, Z};
    scene::PathData(
        path.commands()
            .iter()
            .map(|&command| match command {
                M(x, y) => M(x + dx, y + dy),
                L(x, y) => L(x + dx, y + dy),
                C(a, b, c, d, x, y) => C(a + dx, b + dy, c + dx, d + dy, x + dx, y + dy),
                A { rx, ry, rot, large, sweep, x, y } => A { rx, ry, rot, large, sweep, x: x + dx, y: y + dy },
                Z => Z,
            })
            .collect(),
    )
}
