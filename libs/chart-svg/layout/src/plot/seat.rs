//! Where a value label may sit: one obstacle list per plot and the one test every label pass reads ([`Seats::clear`]).
//!
//! A seat is clear when the label's box
//! - keeps [`CLEAR_PX`] off every stroke, rule and placed label;
//! - lies wholly inside one fill, or keeps [`FILL_GAP_PX`] of canvas past the painted outline of every fill but its own (one
//!   background);
//! - is not divided from its own mark: no other stroke, rule or fill crosses the gap between the box and its anchor (the bar
//!   end, dot or line point it names), which past a bar's end is the strip over that bar. A fill under both the anchor and the
//!   whole box divides nothing: a line's value and its point may both sit on one bar.

use crate::plot::annotation::{intersection, DataMark};
use crate::plot::placement::{path_distance, segment_box_distance, Obstacle, EPS, LINE_PAD};
use crate::vega_bounds::Bounds;

/// The room a label keeps from every stroke, rule and label.
pub const CLEAR_PX: f64 = 3.0;

/// The canvas a label off every fill keeps past each other fill's painted outline: it touches none.
pub const FILL_GAP_PX: f64 = 1.0;

/// The order labels take their seats in, given each label's series and value in drawing order: each series' last, first,
/// highest and lowest values first, in that order, then the rest as drawn. Where labels thin out, the anchors a reader needs most
/// are the ones that print.
pub fn anchors_first<K: PartialEq>(labels: &[(K, f64)]) -> Vec<usize> {
    let mut rank = vec![4; labels.len()];
    for (at, (series, _)) in labels.iter().enumerate() {
        if labels[..at].iter().any(|(earlier, _)| earlier == series) {
            continue;
        }
        let members: Vec<usize> = (at..labels.len()).filter(|&i| labels[i].0 == *series).collect();
        let by_value = |pick: fn(f64, f64) -> bool| members.iter().copied().reduce(|best, i| if pick(labels[i].1, labels[best].1) { i } else { best });
        let anchors = [members.last().copied(), members.first().copied(), by_value(|a, b| a > b), by_value(|a, b| a < b)];
        for (order, anchor) in anchors.into_iter().enumerate() {
            if let Some(i) = anchor {
                rank[i] = rank[i].min(order);
            }
        }
    }
    let mut order: Vec<usize> = (0..labels.len()).collect();
    order.sort_by_key(|&i| (rank[i], i));
    order
}

/// The mark a label names, which never counts against it.
pub enum Own {
    /// Its bar (a stack total's whole stack), drawn along `horizontal` bars.
    Bar { bar: Bounds, horizontal: bool },
    /// The dot drawn at its anchor.
    Dot(Bounds),
}

/// What the value labels of one plot keep clear of, and the labels already placed there.
#[derive(Clone, Default)]
pub struct Seats {
    /// Lines, rules and text: a label keeps off them and never reads across them.
    strokes: Vec<Obstacle>,
    /// Bars and dots: a label sits wholly on one or on none.
    fills: Vec<Bounds>,
    labels: Vec<Bounds>,
    /// The fills drawn with an outline, each with half its stroke: the paint past the fill's box.
    outlines: Vec<(Bounds, f64)>,
    /// The canvas free past the plot's two edges across the bars (its start, then its end), where nothing is drawn: an outermost
    /// bar's label may shift into it.
    pub free: (f64, f64),
    /// Each category's span across the bars, plot-local: a bar's group never reaches past its own.
    pub categories: Vec<(f64, f64)>,
}

/// `b`'s extent across the direction the bars grow.
fn across(b: &Bounds, horizontal: bool) -> (f64, f64) {
    if horizontal { (b.y1, b.y2) } else { (b.x1, b.x2) }
}

impl Seats {
    /// The marks among a plot's `marks` and the `rules` drawn beside them (heavy gridlines, reference rules).
    pub fn of(marks: &[DataMark], rules: &[Obstacle]) -> Self {
        let mut seats = Seats { strokes: rules.to_vec(), ..Seats::default() };
        seats.add_marks(marks);
        seats
    }

    pub fn add_strokes(&mut self, rules: &[Obstacle]) {
        self.strokes.extend_from_slice(rules);
    }

    pub fn add_marks(&mut self, marks: &[DataMark]) {
        for mark in marks {
            match mark {
                DataMark::Tinted(inner, ..) if matches!(**inner, DataMark::Line { .. }) => self.strokes.extend(Obstacle::of_mark(inner)),
                DataMark::Line { .. } => self.strokes.extend(Obstacle::of_mark(mark)),
                DataMark::Box(b) => self.fills.push(*b),
                DataMark::Tinted(inner, ..) if matches!(**inner, DataMark::Box(_)) => self.fills.extend(inner.boxes()),
                // An area's fill is a ground a label may sit over; its edge is a line of its own.
                DataMark::Polygon(_) | DataMark::Tinted(..) => {}
            }
        }
    }

    /// The fills among these drawn with an outline, each with half its stroke width ([`DataMark::outlines`]).
    pub fn outline(&mut self, outlines: &[(Bounds, f64)]) {
        self.outlines.extend_from_slice(outlines);
    }

    /// How far `fill`'s paint reaches past its box: half its outline, if it has one.
    fn paint_past(&self, fill: &Bounds) -> f64 {
        self.outlines.iter().find(|(outlined, _)| near(outlined, fill)).map_or(0.0, |&(_, half)| half)
    }

    /// The bars of `own`'s group: those of its category beside it across, touching it or one another within [`FILL_GAP_PX`]. A bar
    /// with none beside it at its own category has no group: a neighboring category's bar is never a sibling, however close it
    /// stands.
    pub fn group(&self, own: &Bounds, horizontal: bool) -> Vec<&Bounds> {
        let across = |b: &Bounds| across(b, horizontal);
        let (own_lo, own_hi) = across(own);
        let middle = (own_lo + own_hi) / 2.0;
        let Some(&(cat_lo, cat_hi)) = self.categories.iter().find(|&&(lo, hi)| lo - EPS <= middle && middle <= hi + EPS) else { return Vec::new() };
        let (mut lo, mut hi) = across(own);
        let mut group: Vec<&Bounds> = Vec::new();
        loop {
            let joined: Vec<&Bounds> = self
                .fills
                .iter()
                .filter(|fill| !near(fill, own) && !group.iter().any(|member| near(member, fill)))
                .filter(|fill| {
                    let (a, z) = across(fill);
                    a >= cat_lo - EPS && z <= cat_hi + EPS
                })
                .filter(|fill| {
                    let (a, z) = across(fill);
                    !(a >= lo - EPS && z <= hi + EPS) && a <= hi + FILL_GAP_PX && z >= lo - FILL_GAP_PX
                })
                .collect();
            if joined.is_empty() {
                return group;
            }
            for fill in joined {
                let (a, z) = across(fill);
                (lo, hi) = (lo.min(a), hi.max(z));
                group.push(fill);
            }
        }
    }

    /// The bars of `own`'s group standing edge to edge with it, within [`FILL_GAP_PX`]: one nested in or overlapping `own` (a layer's
    /// bar inside its parent's) is no neighbor.
    pub fn neighbors(&self, own: &Bounds, horizontal: bool) -> Vec<&Bounds> {
        let (lo, hi) = across(own, horizontal);
        self.group(own, horizontal)
            .into_iter()
            .filter(|b| {
                let (a, z) = across(b, horizontal);
                (a - hi).abs() < FILL_GAP_PX || (z - lo).abs() < FILL_GAP_PX
            })
            .collect()
    }

    /// Where the bars of `own`'s group ([`Seats::group`]) end, along the direction `dir` the bars grow: the farthest end of any
    /// of them.
    pub fn group_end(&self, own: &Bounds, horizontal: bool, dir: f64) -> Option<f64> {
        let end = |b: &Bounds| match (horizontal, dir > 0.0) {
            (true, true) => b.x2,
            (true, false) => b.x1,
            (false, true) => b.y2,
            (false, false) => b.y1,
        };
        self.group(own, horizontal).into_iter().map(end).reduce(|a, b| if dir > 0.0 { a.max(b) } else { a.min(b) })
    }

    /// Where the bars under `ink` across end, along the direction `dir` the bars grow: the farthest end of any of them. A label
    /// wider than its outermost bar that meets a taller neighbor rises just past it.
    pub fn overhung_end(&self, ink: &Bounds, horizontal: bool, dir: f64) -> Option<f64> {
        let end = |b: &Bounds| match (horizontal, dir > 0.0) {
            (true, true) => b.x2,
            (true, false) => b.x1,
            (false, true) => b.y2,
            (false, false) => b.y1,
        };
        let (lo, hi) = across(ink, horizontal);
        self.fills
            .iter()
            .filter(|fill| {
                let (a, z) = across(fill, horizontal);
                a < hi && z > lo
            })
            .map(end)
            .reduce(|a, b| if dir > 0.0 { a.max(b) } else { a.min(b) })
    }

    /// A label placed: every later one keeps clear of it.
    pub fn hold(&mut self, ink: Bounds) {
        self.labels.push(ink);
    }

    /// The direction across the bars (`-1.0` toward the plot's start, `1.0` toward its end) in which no fill lies beyond `own`:
    /// the side on which it is the plot's outermost bar. `None` where fills lie beyond it on both sides.
    pub fn outward(&self, own: &Bounds, horizontal: bool) -> Option<f64> {
        let span = |b: &Bounds| if horizontal { (b.y1, b.y2) } else { (b.x1, b.x2) };
        let (lo, hi) = span(own);
        if !self.fills.iter().any(|fill| span(fill).1 <= lo + EPS) {
            return Some(-1.0);
        }
        (!self.fills.iter().any(|fill| span(fill).0 >= hi - EPS)).then_some(1.0)
    }

    /// Whether `ink` lies wholly on a bar or dot.
    pub fn on_fill(&self, ink: &Bounds) -> bool {
        self.fills.iter().any(|fill| within(ink, fill))
    }

    /// Whether `b` meets a placed label.
    pub fn meets_label(&self, b: &Bounds) -> bool {
        self.labels.iter().any(|label| intersection(b, label) > 0.0)
    }

    /// Whether a label whose box is `ink` may sit there for its mark at `anchor`, whose own mark is `own`: a bar, which it sits
    /// wholly inside or wholly off and which never divides it from its anchor, or the dot drawn at its anchor.
    pub fn clear(&self, ink: &Bounds, anchor: (f64, f64), own: Option<&Own>) -> bool {
        let gap = Bounds::new(ink.x1.min(anchor.0), ink.y1.min(anchor.1), ink.x2.max(anchor.0), ink.y2.max(anchor.1));
        // Past its own bar's end, a label's gap is the strip over that bar's inside: a bar beside it, under the label's overhang or
        // sharing its outline, is not between them.
        let gap = match own {
            Some(Own::Bar { bar, horizontal: false }) => {
                let inset = CLEAR_PX.min((bar.x2 - bar.x1) / 2.0 - EPS);
                Bounds::new(gap.x1.max(bar.x1 + inset), gap.y1, gap.x2.min(bar.x2 - inset), gap.y2)
            }
            Some(Own::Bar { bar, horizontal: true }) => {
                let inset = CLEAR_PX.min((bar.y2 - bar.y1) / 2.0 - EPS);
                Bounds::new(gap.x1, gap.y1.max(bar.y1 + inset), gap.x2, gap.y2.min(bar.y2 - inset))
            }
            _ => gap,
        };
        let padded = ink.expand(CLEAR_PX);
        if self.labels.iter().any(|label| intersection(&padded, label) > 0.0) {
            return false;
        }
        let through_anchor = |o: &Obstacle| o.stroke.is_some_and(|([a, z], half)| path_distance(&[a, z], anchor) <= half + EPS);
        let crosses = |o: &Obstacle| match o.stroke {
            // A label's own line passes through its anchor, which the label necessarily stands close to.
            Some(([a, z], half)) if through_anchor(o) => segment_box_distance(a, z, ink) < half + LINE_PAD,
            Some(([a, z], half)) => segment_box_distance(a, z, ink) < half + CLEAR_PX || segment_box_distance(a, z, &gap) < half,
            None => intersection(&padded, &o.b) > 0.0 || intersection(&gap, &o.b) > 0.0,
        };
        if self.strokes.iter().any(crosses) {
            return false;
        }
        if let Some(Own::Bar { bar, .. }) = own {
            if intersection(ink, bar) > 0.0 && !within(ink, bar) {
                return false;
            }
        }
        // A fill within the label's own mark (a stack's segment under its total, the dot's ring) is part of it. A segment spans its bar
        // across; a layer's dot on the bar does not, and is another mark.
        let same = |fill: &Bounds| match own {
            Some(Own::Bar { bar, horizontal }) => {
                let spans = if *horizontal { (fill.y1 - bar.y1).abs() < 1.0 && (fill.y2 - bar.y2).abs() < 1.0 } else { (fill.x1 - bar.x1).abs() < 1.0 && (fill.x2 - bar.x2).abs() < 1.0 };
                near(fill, bar) || (within(fill, bar) && spans)
            }
            Some(Own::Dot(dot)) => within(fill, &dot.expand(1.0)),
            None => false,
        };
        // A point centered on the bar's end, no wider than the bar, stands at the end itself: it does not divide the label from that
        // end, though the label still keeps off it.
        let at_end = |fill: &Bounds| match own {
            Some(Own::Bar { bar, horizontal }) => {
                let centered = ((fill.x1 + fill.x2) / 2.0 - anchor.0).abs() < 1.0 && ((fill.y1 + fill.y2) / 2.0 - anchor.1).abs() < 1.0;
                let across = if *horizontal { bar.y1 - EPS <= fill.y1 && fill.y2 <= bar.y2 + EPS } else { bar.x1 - EPS <= fill.x1 && fill.x2 <= bar.x2 + EPS };
                centered && across
            }
            _ => false,
        };
        let divides = |fill: &&Bounds| {
            if same(fill) {
                return false;
            }
            let under_both = within(ink, fill) && fill.x1 <= anchor.0 && anchor.0 <= fill.x2 && fill.y1 <= anchor.1 && anchor.1 <= fill.y2;
            let off = if self.fills.iter().any(|other| within(ink, other)) { *ink } else { ink.expand(FILL_GAP_PX + self.paint_past(fill)) };
            // A fill that only touches the gap, its edge on the label's own end, is not between them.
            !under_both && (intersection(&off, fill) > 0.0 || (!at_end(fill) && intersection(&gap, &fill.expand(-EPS)) > 0.0))
        };
        !self.fills.iter().any(|fill| divides(&fill))
    }
}

fn within(inner: &Bounds, outer: &Bounds) -> bool {
    outer.x1 - EPS <= inner.x1 && outer.y1 - EPS <= inner.y1 && inner.x2 <= outer.x2 + EPS && inner.y2 <= outer.y2 + EPS
}

/// Two boxes of one mark, read once from its drawn node and once from the layout that drew it.
fn near(a: &Bounds, b: &Bounds) -> bool {
    (a.x1 - b.x1).abs() < 1.0 && (a.x2 - b.x2).abs() < 1.0 && (a.y1 - b.y1).abs() < 1.0 && (a.y2 - b.y2).abs() < 1.0
}
