//! Production's plot-height estimates of a bar (`bar.py`, `_axes.py`, `plot_height_floor.py`): the legend height a wrapped top
//! legend charges the plot, the floor a plot must clear to stay readable, and the stacked legend that yields where it would
//! squeeze its own segments away. They are calibrated estimates over the card's own sizing, never measurements of the
//! drawn plot.

use bind::bound::PlotHeight;
use diagnostic::{diag, Diagnostic};

use crate::facet::constants::VEGA_SUBTITLE_PADDING;
use crate::plot::constants::{COMPACT_LEGEND_ROW_PX, LEGEND_CHROME_HEIGHT_PX, LEGEND_ROW_HEIGHT_PX, PLOT_HEIGHT_FLOOR_IRREDUCIBLE_PX, PLOT_HEIGHT_FLOOR_RATIO, ROW_LEGEND_TOTAL_PX};

/// `legend_wrapped_row_count`: the rows a legend naming `entries` takes in `columns` (`None` is one row), over the entries Vega
/// draws (at most `symbol_limit`).
pub fn wrapped_rows(entries: usize, symbol_limit: Option<usize>, columns: Option<usize>) -> usize {
    let capped = symbol_limit.filter(|limit| *limit > 0).map_or(entries, |limit| entries.min(limit));
    columns.map_or(capped.min(1), |columns| capped.div_ceil(columns))
}

/// How a top legend is laid out, as the plot-height floor charges it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TopLegend {
    /// One flat row above the plot.
    Row,
    /// Wrapped into `columns` (`None` when one row holds every entry).
    Compact { columns: Option<usize> },
}

/// `bar.py`'s plot-height verdict over a card `card_padding` deep.
pub struct Estimate<'a> {
    pub height: &'a PlotHeight,
    /// `estimate_cartesian_plot_height`: the card's content height.
    content: f64,
    card_padding: f64,
}

/// `_stack_legend_should_yield` over a compact top legend wrapped into `columns` on a card `width` wide: it needs more height than
/// the plot has once the subtitle and the axis title take theirs. Only a vertical stack's legend yields.
pub fn yields(height: &PlotHeight, width: f64, vertical: bool, columns: Option<usize>) -> Result<bool, Diagnostic> {
    if !height.stacked || height.series == 0 || !vertical {
        return Ok(false);
    }
    let required = wrapped_rows(height.series, None, columns) as f64 * LEGEND_ROW_HEIGHT_PX + LEGEND_CHROME_HEIGHT_PX;
    Ok(required > height.sizing.content_height(width)? - subtitle_cost(height) - height.axis_title)
}

fn subtitle_cost(height: &PlotHeight) -> f64 {
    height.subtitle.map_or(0.0, |size| size + VEGA_SUBTITLE_PADDING)
}

impl<'a> Estimate<'a> {
    /// The estimates of a bar in a card `width` wide.
    pub fn of(height: &'a PlotHeight, width: f64, card_padding: f64) -> Result<Self, Diagnostic> {
        Ok(Self { height, content: height.sizing.content_height(width)?, card_padding })
    }

    /// The plot's height once its legend (`top`, charged by `symbol_limit`) and chrome are subtracted from the card, beside the
    /// card and the floor it must clear.
    pub fn facts(&self, top: Option<TopLegend>, symbol_limit: Option<usize>) -> Facts {
        let entries = match symbol_limit.filter(|limit| *limit > 0) {
            Some(limit) => self.height.floor_entries.min(limit),
            None => self.height.floor_entries,
        };
        let legend = match top {
            Some(TopLegend::Compact { columns }) if entries > 0 => wrapped_rows(entries, None, columns) as f64 * COMPACT_LEGEND_ROW_PX,
            Some(TopLegend::Row) if entries > 0 => ROW_LEGEND_TOTAL_PX,
            _ => 0.0,
        };
        let card = self.content + 2.0 * self.card_padding;
        let plot = card - 2.0 * self.card_padding - PLOT_HEIGHT_FLOOR_IRREDUCIBLE_PX - legend - self.height.axis_title - subtitle_cost(self.height);
        Facts { plot, card, floor: card * PLOT_HEIGHT_FLOOR_RATIO }
    }
}

/// A bar's estimated plot and card heights and the floor the plot must clear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facts {
    pub plot: f64,
    pub card: f64,
    pub floor: f64,
}

impl Facts {
    pub fn below_floor(&self) -> bool {
        self.plot < self.floor
    }
}
