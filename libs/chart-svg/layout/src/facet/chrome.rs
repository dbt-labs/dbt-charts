//! What a family paints above a facet grid, and where the composite stacks it: the title and legends
//! of Vega's `layoutGroup`/`legendParams`/`title.js` for a zero-sized root group.

use diagnostic::Diagnostic;
use scene::Node;

use crate::legend_view::Inset;

use crate::plot::legend::{stack_legends, OFFSET};
use crate::title::TitleInk;

/// What a family paints above a facet grid — Vega's `title` role and a
/// `legend` role with `orient: top`. Each is an extent the composite stacks
/// plus a paint closure handed the absolute origin of its group.
pub struct FacetChrome<'a> {
    pub title: Option<TitleChrome<'a>>,
    /// Same-edge legends stack in this order (`FacetChrome::stack`).
    pub legends: Vec<LegendChrome<'a>>,
}

pub struct TitleChrome<'a> {
    pub ink: TitleInk,
    pub paint: Box<dyn Fn(f64, f64) -> Vec<Node> + 'a>,
}

/// The Vega `orient` a facet's legend takes: above or below the grid, beside
/// the whole view (left of every header, right of the value axis, top-aligned
/// with it), or a floating corner of the root group. The root group of a
/// facet is zero-sized, so a right or bottom corner lands that far left of or
/// above the frame's origin (`legendParams`' corner branches with
/// `width = height = 0`) and joins the view bounds there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LegendOrient {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl From<board_model::style::legend::LegendEdge> for LegendOrient {
    fn from(edge: board_model::style::legend::LegendEdge) -> Self {
        use board_model::style::legend::LegendEdge;
        match edge {
            LegendEdge::Top => Self::Top,
            LegendEdge::Bottom => Self::Bottom,
            LegendEdge::Left => Self::Left,
            LegendEdge::Right => Self::Right,
        }
    }
}

impl LegendOrient {
    /// Legends sharing an orient stack along x on top, bottom and every corner
    /// (`legend.layout`), down y beside the view.
    pub fn stacks_along_x(self) -> bool {
        !matches!(self, LegendOrient::Left | LegendOrient::Right)
    }
}

/// Where a facet's legend sits: `legend_orient` for the
/// resolved position. A slid placement (`align: center`, a reserved `end`)
/// raises before render whenever a legend is drawn, so its edge is never read.
pub fn facet_legend_edge(position: &bind::legend_position::Placement) -> LegendOrient {
    use board_model::style::legend::{LegendAlign, LegendEdge::{Bottom, Left, Right, Top}};
    let end = position.align == LegendAlign::End;
    match (position.edge, position.overlay) {
        (Top, false) => LegendOrient::Top,
        (Bottom, false) => LegendOrient::Bottom,
        (Left, false) => LegendOrient::Left,
        (Right, false) => LegendOrient::Right,
        (Top, true) if end => LegendOrient::TopRight,
        (Bottom, true) if end => LegendOrient::BottomRight,
        (Bottom, true) => LegendOrient::BottomLeft,
        (Right, true) => LegendOrient::TopRight,
        (Top | Left, true) => LegendOrient::TopLeft,
    }
}

pub struct LegendChrome<'a> {
    pub edge: LegendOrient,
    /// The legend's width beside a unit `panel_w` x `panel_h`: a gradient
    /// legend is as long as the unit (clamped), so its labels, and a vertical
    /// one's width, follow it; a symbol legend ignores both.
    pub width: Box<dyn Fn(f64, f64) -> f64 + 'a>,
    /// The legend's height beside a unit `panel_h` tall: only a vertical
    /// gradient legend depends on it.
    pub height: Box<dyn Fn(f64) -> f64 + 'a>,
    /// Paints at the absolute `(x, y)` of the legend group, beside a unit
    /// `panel_w` wide and `panel_h` tall, any chrome it adds (a clear control)
    /// inside `inset`.
    pub paint: Box<dyn Fn(f64, f64, f64, f64, Inset) -> Result<Vec<Node>, Diagnostic> + 'a>,
}

impl FacetChrome<'_> {
    /// The legends on `edge`, each `VEGA_LEGEND_GROUP_MARGIN` past the last:
    /// beside a unit `panel_w` x `panel_h`, their offsets along the stack (x
    /// for a top stack, y for a side one) and the stack's `(width, height)`.
    pub fn stack(&self, edge: LegendOrient, panel_w: f64, panel_h: f64) -> (Vec<f64>, (f64, f64)) {
        let blocks: Vec<(f64, f64)> = self
            .legends
            .iter()
            .filter(|l| l.edge == edge)
            .map(|l| ((l.width)(panel_w, panel_h), (l.height)(panel_h)))
            .collect();
        stack_legends(&blocks, edge.stacks_along_x())
    }
}

/// Where the composite's top-anchored chrome lands, in the frame's own
/// coordinates (origin at the first cell's plot origin), and the top margin
/// that holds it.
pub struct ChromeStack {
    pub margin_top: f64,
    /// How far the frame's own content reaches above its origin: a side
    /// legend aligns to it.
    pub frame_top: f64,
    pub legend_y: f64,
    pub title_y: f64,
}

/// A corner legend's far-side coordinate in the zero-sized root group:
/// `round(0 - offset - extent)` (`legendParams`, `case BottomRight` etc.).
pub fn far_corner(extent: f64) -> f64 {
    d3rs::js_math::js_round(-OFFSET - extent)
}

/// `ViewLayout.js:layoutGroup` for the root group: a top legend anchors at
/// `floor(yBounds.y1) − offset` and grows upward by its height
/// (`layout/legend.js:legendParams`, `case Top`); the title then stacks
/// `title.offset` above everything before it (`layout/title.js`, `case Top`);
/// the view's top margin is `ceil(−viewBounds.y1)` (`viewSizeLayout`).
/// `frame_top` is how far the frame's own content reaches above its origin.
pub fn stack_chrome_above(frame_top: f64, chrome: Option<&FacetChrome>, panel_h: f64) -> ChromeStack {
    let mut y1 = -frame_top;
    let mut legend_y = 0.0;
    let mut title_y = 0.0;
    if let Some(chrome) = chrome.filter(|c| c.legends.iter().any(|l| l.edge == LegendOrient::Top)) {
        let (_, (_, height)) = chrome.stack(LegendOrient::Top, 0.0, panel_h);
        legend_y = y1.floor() - OFFSET - height;
        y1 = y1.min(legend_y);
    }
    for edge in [LegendOrient::BottomLeft, LegendOrient::BottomRight] {
        if let Some(chrome) = chrome.filter(|c| c.legends.iter().any(|l| l.edge == edge)) {
            y1 = y1.min(far_corner(chrome.stack(edge, 0.0, panel_h).1 .1));
        }
    }
    if let Some(title) = chrome.and_then(|c| c.title.as_ref()) {
        title_y = y1 - title.ink.ink_h - title.ink.offset;
        y1 = y1.min(title_y + title.ink.dy_quirk);
    }
    ChromeStack { margin_top: (-y1).max(0.0).ceil(), frame_top, legend_y, title_y }
}
