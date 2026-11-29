//! What a facet composite reads off its panels and a family hands it: a panel's drawn ink with its value
//! axis cut out, the shared row axis' reserve, and the label-ink helpers. Pure data over `scene` nodes.

use scene::Node;
use serde_json::Value;

use crate::chrome::axis_style::AxisTitleStyle;
use crate::text_ink::text_ink;
use crate::vega_bounds::Bounds;

/// A facet's color legend, laid out and painted at its own origin `(0, 0)`
/// by whichever arm draws the panels: Vega resolves the legend once for the
/// whole composite (`layoutGroup` gathers the root's `role-legend` marks), so
/// the composer places it (`LegendChrome`), never a panel.
pub struct FacetLegend {
    /// The legend drawn at its own origin.
    pub nodes: Vec<scene::Node>,
    pub box_w: f64,
    pub box_h: f64,
}

impl FacetLegend {
    /// The legend at `(x, y)` on the composite.
    pub fn placed(&self, x: f64, y: f64) -> scene::Node {
        scene::Node::group(scene::Role::Legend, scene::Attrs::new(), self.nodes.clone()).translate(x, y)
    }
}

/// The composite's left-hand placement terms, which depend on how wide the
/// mirrored value axis's drawn labels are.
#[derive(Clone, Copy)]
pub struct LeftEdges {
    pub row_header_offset: f64,
    pub view_left: f64,
    pub margin_left: f64,
    pub frame_origin_x: f64,
}

/// A panel's own primary value-axis nodes: `axis` is the group, `without` the panel's content with it
/// taken out, and `origin` is where the frame its coordinates live in sits in the panel canvas. A
/// composite repaints it on a row whose last column holds no panel, where Vega still draws the row's
/// shared axis.
pub struct ValueAxisInk {
    pub axis: Vec<Node>,
    pub without: Vec<Node>,
    pub origin: (f64, f64),
}

/// Where a panel's value axis sits among the children of its card.
pub enum ValueAxisAt {
    /// `plot[range]`, inside the plot group.
    Plot(std::ops::Range<usize>),
    /// `tail[range]`, after the plot group.
    Tail(std::ops::Range<usize>),
}

/// A panel's drawn content (the card without its background): the nodes ahead of the plot group, the
/// group, then the tail, plus the value axis cut out of it when the panel has one.
pub struct PanelInk {
    pub content: Vec<Node>,
    axis: Option<(Vec<Node>, Vec<Node>)>,
}

impl PanelInk {
    pub fn new(
        head: &[Node],
        plot_group: impl Fn(Vec<Node>) -> Node,
        plot: &[Node],
        tail: &[Node],
        value_axis: Option<ValueAxisAt>,
    ) -> Self {
        let content = |plot: &[Node], tail: &[Node]| -> Vec<Node> {
            head.iter().cloned().chain(std::iter::once(plot_group(plot.to_vec()))).chain(tail.iter().cloned()).collect()
        };
        let axis = value_axis.map(|at| {
            let without = |children: &[Node], range: &std::ops::Range<usize>| -> Vec<Node> {
                children[..range.start].iter().chain(&children[range.end..]).cloned().collect()
            };
            match at {
                ValueAxisAt::Plot(range) => (plot[range.clone()].to_vec(), content(&without(plot, &range), tail)),
                ValueAxisAt::Tail(range) => (tail[range.clone()].to_vec(), content(plot, &without(tail, &range))),
            }
        });
        PanelInk { content: content(plot, tail), axis }
    }

    /// A panel of `head` then `value_axis`, with no plot group around either.
    pub fn flat(head: Vec<Node>, value_axis: Vec<Node>) -> Self {
        let content = head.iter().chain(&value_axis).cloned().collect();
        PanelInk { content, axis: Some((value_axis, head)) }
    }

    /// The panel's value axis, drawn in the frame at `origin`; the panel was drawn with one.
    pub fn value_axis(self, origin: (f64, f64)) -> ValueAxisInk {
        let (axis, without) = self.axis.expect("this panel was drawn with a value axis");
        ValueAxisInk { axis, without, origin }
    }
}

/// The rows a mirror ghost's gridlines take, and its above-gridline labels sit on: the pixel row of each tick whose
/// label would paint at `ys` unlifted.
pub fn ghost_rows(ys: impl Iterator<Item = f64>, font_size: f64) -> Vec<f64> {
    let rise = measure::baseline_shift("bottom", font_size);
    ys.map(|y| (y - rise - 0.5).round() + 0.5).collect()
}

/// An independent scale embeds the value axis in the cell, so a tick label
/// centered at `label_y` that reaches past the plot is cell ink (a shared axis
/// sits in its own role).
pub fn union_embedded_label_ink(
    ink: &mut Bounds,
    label_y: f64,
    font_size: f64,
    baseline: &str,
    plot: (f64, f64, f64, f64),
) {
    let (left, top, right, bottom) = plot;
    let label_ink = text_ink(0.0, label_y, 0.0, font_size, "right", baseline);
    if label_ink.y2 > bottom {
        ink.union(&Bounds::new(left, bottom, right, label_ink.y2));
    }
    if label_ink.y1 < top {
        ink.union(&Bounds::new(left, label_ink.y1, right, top));
    }
}

/// Display text for one small-multiples panel-axis value — the facet
/// header's own label. `Panel.key` entries are the ORIGINAL (non-
/// canonicalized) `serde_json::Value`s `regroup` carries alongside the
/// canonical string form; a string value renders bare (never re-quoted),
/// matching a VL nominal field's own label text — every other scalar
/// (number/bool/null) falls back to its JSON form.
pub fn facet_value_label(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A shared category axis drawn once per grid row in the `row_header` role,
/// left of column 0 (a band y axis every panel shares). Each row's panel
/// reports the labels as `val_ticks` and their paint style as `mirror_style`.
pub struct RowAxisSpec<'a> {
    /// The rotated title left of the labels; hidden or empty paints nothing.
    pub title: &'a str,
    pub title_style: &'a AxisTitleStyle,
    /// How far left of the plot the header axis reaches: the row titles
    /// stack outside it (`[title][10][axis][cell]`).
    pub reserve: f64,
    /// Where a label anchors, relative to the cell's ink edge.
    pub label_x: f64,
    /// The labels' `text-anchor`: `start` when flip-aligned, else `end`.
    pub label_anchor: &'a str,
    /// The rotated title's label-band edge, relative to the cell's ink edge.
    pub title_x: f64,
    /// `Some(title extent)`: the axis hugs the labels the final pass draws (a log ladder thins them
    /// as the plot resizes), so `reserve`, `label_x` and `title_x` are derived from the panel's
    /// geometry; the fields above are then ignored.
    pub hugs_labels: Option<f64>,
}

impl RowAxisSpec<'_> {
    /// `(reserve, label_x, title_x)` for the first column's panel.
    pub fn placed(&self, val_tick_size: f64, val_gutter: f64, widest_label_w: f64) -> (f64, f64, f64) {
        match self.hugs_labels {
            Some(title_extent) => {
                let off = val_tick_size + val_gutter;
                let reach = off + widest_label_w;
                (reach + title_extent, 0.5 - off, 0.5 - reach)
            }
            None => (self.reserve, self.label_x, self.title_x),
        }
    }
}
