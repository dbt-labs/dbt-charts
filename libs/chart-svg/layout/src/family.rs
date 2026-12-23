//! The family contract (D-45): a family lays out to its full node tree, and the board lays it out
//! again under tighter constraints (a `Fill` height, the decisions of its natural pass frozen).
//!
//! `kpi`, `callout`, `spark_bar`, `heatmap`, the failed card, the pie, the table, the geo families
//! (`geoshape`, `point_map`), line, area and bar are on this contract. The scatter and histogram plots
//! are not yet: they still plan and draw through their own entries and migrate in later changes.
//!
//! The table is the one family with exceptions: with pagination on, a `Fill` below its `min_height` draws pinned to the
//! slot (an authored `height:` is clipped the same way); an unpinned `Fill` (pagination off, or a table over no
//! rows) draws at the table's content height, with no padding.

use crate::geom::{Insets, Rect};
use crate::board::align::Span;
use crate::board::band::TitleShift;
use crate::title::TitleMetrics;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Extent, Node, Shape};

/// What a chart is asked to be tall.
/// How far a height may sit under a floor or over a cell: the rounding of a measured height.
pub(crate) const TOLERANCE: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Height {
    /// The chart decides: the root extent of its nodes is its preferred height.
    Natural,
    /// The chart fills this height, which is never below its `min_height`.
    Fill(f64),
}

impl Height {
    /// The height to draw at: `Natural` is `natural`, a `Fill` below `min_height` is an error naming
    /// the chart and both heights, never a squash or a clip.
    pub fn resolve(self, id: &str, natural: f64, min_height: f64) -> Result<f64, Diagnostic> {
        match self {
            Height::Natural => Ok(natural),
            Height::Fill(height) if height < min_height - TOLERANCE => Err(diag::err_internal(format!("chart {id} is asked to fill {height} but cannot draw below its min_height {min_height}"))),
            Height::Fill(height) => Ok(height),
        }
    }
}

/// Boxes the board imposes on a chart so its plot lines up with its neighbors'. `Align::default()`
/// imposes nothing; a family refuses by name every field it does not honor ([`Align::refuse_unhonored`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Align {
    /// The plot's left and right edges in the cell's x, which a column's charts share ([`crate::board::align`]).
    pub x: Option<Span>,
    /// The plot's top and bottom edges in the cell's y, which a row's charts share.
    pub y: Option<Span>,
    /// The radius a wheel draws at most: the smallest wheel of its row or column, which every wheel there shares.
    pub ring: Option<f64>,
    /// The x a wheel centers on where its plot holds it there: the line its column's wheels share.
    pub center_x: Option<f64>,
    /// The same across a row: the y its wheels share.
    pub center_y: Option<f64>,
}

/// A drawn wheel, in its cell: its radius and where its center sits along each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub r: f64,
    pub x: Reach,
    pub y: Reach,
}

/// A wheel's center along one axis, and the least and most it fits at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub at: f64,
    pub least: f64,
    pub most: f64,
}

impl Align {
    pub fn refuse_unhonored(&self, family: &str) -> Result<(), Diagnostic> {
        match (self.x, self.y, self.ring.or(self.center_x).or(self.center_y)) {
            (Some(_), _, _) => Err(diag::err_internal(format!("{family} does not honor the alignment field `x`"))),
            (_, Some(_), _) => Err(diag::err_internal(format!("{family} does not honor the alignment field `y`"))),
            (_, _, Some(_)) => Err(diag::err_internal(format!("{family} does not honor the alignment field `ring`, `center_x` or `center_y`"))),
            (None, None, None) => Ok(()),
        }
    }
}

pub struct Constraints<D> {
    pub width: f64,
    pub height: Height,
    /// The cols-row baseline (D-30).
    pub band: Option<TitleShift>,
    /// The decisions of this chart's natural-box layout; `None` decides them here.
    pub frozen: Option<D>,
    pub align: Align,
}

impl<D: Clone> Constraints<D> {
    pub fn natural(width: f64) -> Self {
        Constraints { width, height: Height::Natural, band: None, frozen: None, align: Align::default() }
    }

    /// Refuses by name what a card family that reads no title band does not honor: an alignment
    /// field, and a band.
    pub fn refuse_unhonored(&self, family: &str) -> Result<(), Diagnostic> {
        self.align.refuse_unhonored(family)?;
        match self.band {
            Some(band) if band != crate::board::band::TitleShift::default() => Err(diag::err_internal(format!("{family} does not honor a constraint `band`"))),
            _ => Ok(()),
        }
    }

    /// The frozen decisions, or the ones `decide` makes with the diagnostics they raise. Frozen
    /// decisions raise none: the natural pass that made them did.
    pub(crate) fn decided(&self, decide: impl FnOnce() -> Result<(D, Vec<Diagnostic>), Diagnostic>) -> Result<(D, Vec<Diagnostic>), Diagnostic> {
        match &self.frozen {
            None => decide(),
            Some(frozen) => Ok((frozen.clone(), Vec::new())),
        }
    }
}

#[derive(Debug)]
pub struct Layout<D> {
    /// The whole chart as typed scene nodes.
    pub nodes: Vec<Node>,
    pub data_box: Rect,
    /// Chrome between the cell edge and `data_box`.
    pub insets: Insets,
    /// The least height this chart can draw at.
    pub min_height: f64,
    pub title: Option<TitleMetrics>,
    /// What this layout decided, to freeze for the final one.
    pub decisions: D,
    pub diagnostics: Vec<Diagnostic>,
    /// The wheel a pie draws; `None` for every other chart.
    pub wheel: Option<Ring>,
}

impl<D> Layout<D> {
    /// A card's layout: its one root `<svg>` is its box, with no chrome around it.
    pub(crate) fn card(nodes: Vec<Node>, min_height: f64, title: Option<TitleMetrics>, decisions: D, diagnostics: Vec<Diagnostic>) -> Result<Layout<D>, Diagnostic> {
        Layout::boxed(nodes, |extent| Rect { x: 0.0, y: 0.0, width: extent.width, height: extent.height }, min_height, title, decisions, diagnostics)
    }

    /// A chart's layout whose data occupies the `data_box` of its root `<svg>`'s extent: the insets
    /// are the chrome between the root's edges and that box.
    pub fn boxed(nodes: Vec<Node>, data_box: impl FnOnce(Extent) -> Rect, min_height: f64, title: Option<TitleMetrics>, decisions: D, diagnostics: Vec<Diagnostic>) -> Result<Layout<D>, Diagnostic> {
        let extent = card_extent(&nodes)?;
        let data_box = data_box(extent);
        let insets = Rect { x: 0.0, y: 0.0, width: extent.width, height: extent.height }.insets_of(&data_box);
        Ok(Layout { nodes, data_box, insets, min_height, title, decisions, diagnostics, wheel: None })
    }

    /// The extent of the root `<svg>`: the chart's box.
    pub fn extent(&self) -> Result<Extent, Diagnostic> {
        card_extent(&self.nodes)
    }
}

/// A card's nodes are its root `<svg>`, last, preceded by the chrome it paints beside it (outside its
/// box, where the `<svg>` would clip it); its extent is the `<svg>`'s.
pub(crate) fn card_extent(nodes: &[Node]) -> Result<Extent, Diagnostic> {
    match nodes.last() {
        Some(Node { shape: Shape::Svg { extent, .. }, .. }) if nodes[..nodes.len() - 1].iter().all(|chrome| !matches!(chrome.shape, Shape::Svg { .. })) => Ok(*extent),
        _ => Err(diag::err_internal("a card lays out to its chrome and one root <svg>, last")),
    }
}

/// A family that lays out under the contract. `book` holds the served faces a card measures in.
pub trait Family {
    /// What this family decides at a width, frozen for the layouts after the natural one.
    type Decisions: Clone;

    fn layout(&self, constraints: &Constraints<Self::Decisions>, book: &FontBook) -> Result<Layout<Self::Decisions>, Diagnostic>;

    /// The warnings of a card drawn at a height other than its natural one: the natural pass's, unless a family judges some at the
    /// height it draws at, which `drawn`, the fill pass's, then holds.
    fn settled(natural: Vec<Diagnostic>, _drawn: Vec<Diagnostic>) -> Vec<Diagnostic> {
        natural
    }
}
