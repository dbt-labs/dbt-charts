//! Where a faceted chart's panels and headers sit: Vega's `gridLayout` over each panel's ink, and the
//! offsets `trellisLayout` gives the row and column headers. Pure geometry over what a family's
//! per-panel pass measured; no family and no painter appears here.

use scene::{Attrs, Node, Role};

use super::grid::{grid_layout, GridCell, GridOpt};
use crate::vega_bounds::Bounds;

pub const HEADER_FONT_SIZE: f64 = 10.0;
pub const HEADER_COLOR: &str = "#000000";
/// VL's `config.header.labelPadding`, also the gap between a row header and its band.
pub const HEADER_TITLE_OFFSET: f64 = 10.0;
/// A column header's band above row 0.
pub const COLUMN_HEADER_BAND_HEIGHT: f64 = HEADER_TITLE_OFFSET + HEADER_FONT_SIZE;
const GRID_PADDING: f64 = 20.0;

/// The grid's tracks. Vega's `cross` aggregate gives the `missing` empty combinations the first
/// slots; the populated panels fill the rest in row-major order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tracks {
    pub rows: usize,
    pub cols: usize,
    pub missing: usize,
}

impl Tracks {
    /// The first slot of the last row.
    pub fn last_row_start(&self) -> usize {
        self.rows.saturating_sub(1) * self.cols
    }
}

/// What a panel's pass measured: its ink box in the panel canvas, how far that ink reaches left of the
/// plot, and where the plot's top sits in the canvas. Vega lays a cell out in its own plot frame, so
/// the cell is the ink moved by both.
#[derive(Clone, Copy, Debug)]
pub struct PanelInk {
    pub ink: Bounds,
    pub left_mark_overhang: f64,
    pub plot_top: f64,
}

impl PanelInk {
    fn cell(&self) -> GridCell {
        GridCell::new(Bounds::new(
            self.ink.x1 - self.left_mark_overhang,
            self.ink.y1 - self.plot_top,
            self.ink.x2 - self.left_mark_overhang,
            self.ink.y2 - self.plot_top,
        ))
    }
}

/// The panels placed on the grid.
#[derive(Clone)]
pub struct Placed {
    missing: usize,
    pub cells: Vec<GridCell>,
    /// Each cell's offset, empty leading cells included.
    pub offsets: Vec<(f64, f64)>,
    pub bounds: Bounds,
}

impl Placed {
    /// `align: none` advances each column and row by its own cell's ink (a facet with an x axis in
    /// every cell, or independent scales down one column), `all` by one shared pitch. An empty cell
    /// keeps its plot rectangle `plot` and no ink.
    pub fn new(tracks: Tracks, panels: impl Iterator<Item = PanelInk>, plot: (f64, f64), align_none: bool) -> Self {
        let empty = GridCell::new(Bounds::new(0.0, 0.0, plot.0, plot.1));
        let cells: Vec<GridCell> = std::iter::repeat_n(empty, tracks.missing).chain(panels.map(|panel| panel.cell())).collect();
        let (offsets, bounds) = grid_layout(&cells, &GridOpt { padding: GRID_PADDING, columns: tracks.cols, align_none });
        Placed { missing: tracks.missing, cells, offsets, bounds }
    }

    /// The offset of the `i`th populated panel, past the empty leading cells.
    pub fn panel_offset(&self, i: usize) -> (f64, f64) {
        self.offsets[self.missing + i]
    }

    /// The shared footer's y: `ceil` of the widest `y2` over the last row (`grid.js`'s `agg`).
    pub fn footer_y(&self, tracks: Tracks) -> f64 {
        let start = tracks.last_row_start();
        (0..tracks.cols).map(|col| self.offsets[start + col].1 + self.cells[start + col].bounds.y2).fold(0.0_f64, f64::max).ceil()
    }

    /// The highest ink over the first row, at most the plot's own top.
    pub fn first_row_top(&self, tracks: Tracks) -> f64 {
        self.cells.iter().take(tracks.cols).map(|cell| cell.bounds.y1).fold(0.0_f64, f64::min)
    }
}

/// The canvas the grid sits in: the padding, the ink margins the view reserves, and the first panel's
/// plot top, with the size every panel's plot is drawn at.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub pad_l: f64,
    pub pad_t: f64,
    pub margin_left: f64,
    pub margin_top: f64,
    pub top0: f64,
    pub panel_w: f64,
    pub panel_h: f64,
    /// How far left of the cells the row header band ends.
    pub row_header_offset: f64,
}

impl Frame {
    /// A cell's plot origin x, `dx` past the grid's.
    pub fn plot_x(&self, dx: f64) -> f64 {
        self.pad_l + self.margin_left + dx
    }

    /// A cell's plot origin y.
    pub fn plot_y(&self, dy: f64) -> f64 {
        self.pad_t + self.margin_top + self.top0 + dy
    }

    /// A panel canvas's left edge: its ink reaches `left_mark_overhang` left of its plot.
    pub fn canvas_x(&self, dx: f64, left_mark_overhang: f64) -> f64 {
        self.plot_x(dx) - left_mark_overhang
    }

    /// A panel canvas's top edge.
    pub fn canvas_y(&self, dy: f64, plot_top: f64) -> f64 {
        self.plot_y(dy) - plot_top
    }

    /// The baseline origin of a row header `label_width` wide, for a row `dy` down: its right edge
    /// is one place whatever its width, centered on the row's declared panel height.
    pub fn row_header_at(&self, dy: f64, label_width: f64) -> (f64, f64) {
        let right_edge = self.pad_l + self.margin_left - self.row_header_offset - HEADER_TITLE_OFFSET;
        (right_edge - label_width, self.plot_y(dy) + self.panel_h / 2.0 + measure::baseline_shift("middle", HEADER_FONT_SIZE))
    }

    /// The origin of a column header: centered on its column's plot, its top
    /// `COLUMN_HEADER_BAND_HEIGHT` above the first row's highest ink `first_row_top`.
    pub fn column_header_at(&self, dx: f64, first_row_top: f64) -> (f64, f64) {
        let top = self.plot_y(0.0) + first_row_top - COLUMN_HEADER_BAND_HEIGHT;
        (self.plot_x(dx) + self.panel_w / 2.0, top + measure::baseline_shift("top", HEADER_FONT_SIZE))
    }
}

/// The group Vega draws around a facet header (`role-title-text`), holding its text. The
/// authored-kind stamp is the converter's regex over every such group, so a header carries the
/// chart-title kind exactly as the chart's own title does.
pub fn header_node(fonts: &impl crate::plot::rail::RailFonts, label: &str, at: (f64, f64), anchor: &str, font_family: &str) -> Result<Node, String> {
    let text = crate::text::plain(
        fonts,
        Role::Title,
        at,
        Attrs::new().set("text-anchor", anchor).vega("font-family", font_family).num("font-size", HEADER_FONT_SIZE).set("fill", HEADER_COLOR),
        label,
    )?;
    let attrs = Attrs::new()
        .set("class", "mark-text role-title-text")
        .set("data-authored-kind", "title")
        .set("role", "graphics-symbol")
        .set("aria-roledescription", display_text::language::tr("aria.title", None, &[])?)
        .set("aria-label", display_text::language::tr("aria.title_text", None, &[("header", label)])?)
        .set("pointer-events", "none");
    Ok(Node::group(Role::Title, attrs, vec![text]))
}
