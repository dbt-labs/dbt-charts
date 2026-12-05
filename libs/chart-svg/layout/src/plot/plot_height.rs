//! The plot-height estimates of a bar: the legend height a wrapped top
//! legend charges the plot, the floor a plot must clear to stay readable, and the stacked legend that yields where it would
//! squeeze its own segments away. They are calibrated estimates over the card's own sizing, never measurements of the
//! drawn plot.

use bind::bound::PlotHeight;
use diagnostic::Diagnostic;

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

/// Whether a stack's legend yields over a compact top legend wrapped into `columns` on a card
/// `width` wide: it needs more height than
/// the plot has once the subtitle and the axis title take theirs. Only a vertical stack's legend yields.
pub fn yields(height: &PlotHeight, width: f64, vertical: bool, columns: Option<usize>) -> Result<bool, Diagnostic> {
    if !can_yield(height, vertical) {
        return Ok(false);
    }
    let required = wrapped_rows(height.series, None, columns) as f64 * LEGEND_ROW_HEIGHT_PX + LEGEND_CHROME_HEIGHT_PX;
    Ok(required > height.sizing.content_height(width)? - subtitle_cost(height) - height.axis_title)
}

/// Whether a legend can yield at all: only a vertical stack's names its series.
pub fn can_yield(height: &PlotHeight, vertical: bool) -> bool {
    height.stacked && height.series > 0 && vertical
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

#[cfg(test)]
mod tests {
    use super::*;
    use bind::bound::Sizing;

    fn height(content: f64, subtitle: Option<f64>, axis_title: f64) -> PlotHeight {
        let sizing = Sizing { height: Some(content), aspect_ratio: 1.5, min_height: 150.0, max_height: 400.0, own_max_height: None, default_height: 300.0 };
        PlotHeight { series: 3, floor_entries: 9, subtitle, axis_title, stacked: false, sizing }
    }

    fn facts(height: &PlotHeight, padding: f64, top: Option<TopLegend>) -> Facts {
        Estimate::of(height, 300.0, padding).unwrap().facts(top, None)
    }

    #[test]
    fn the_plot_is_the_card_less_its_padding_the_floor_s_reserve_the_legend_and_the_chrome() {
        let wrapped = Some(TopLegend::Compact { columns: Some(3) });
        let starved = facts(&height(200.0, Some(11.0), 21.0), 16.0, wrapped);
        assert_eq!((starved.card, starved.plot, starved.floor), (232.0, 232.0 - 32.0 - 52.0 - 63.0 - 21.0 - 14.0, 232.0 * 0.3));
        assert!(starved.below_floor());
        let roomy = facts(&height(400.0, Some(11.0), 21.0), 16.0, Some(TopLegend::Row));
        assert_eq!(roomy.plot, 432.0 - 32.0 - 52.0 - 31.0 - 21.0 - 14.0);
        assert!(!roomy.below_floor());
        let bare = facts(&height(200.0, None, 0.0), 16.0, None);
        assert_eq!(bare.plot, 232.0 - 32.0 - 52.0);
        assert!(!bare.below_floor());
    }

    #[test]
    fn a_squeezed_card_s_estimate_goes_negative_instead_of_clamping() {
        let squeezed = facts(&height(58.0, Some(11.0), 21.0), 16.0, Some(TopLegend::Compact { columns: Some(3) }));
        assert_eq!(squeezed.plot, 90.0 - 32.0 - 52.0 - 63.0 - 21.0 - 14.0);
        assert!(squeezed.plot < 0.0 && squeezed.below_floor());
    }

    #[test]
    fn padding_moves_the_floor_with_the_card_but_never_the_plot() {
        let flush = facts(&height(200.0, None, 0.0), 0.0, None);
        let padded = facts(&height(200.0, None, 0.0), 16.0, None);
        assert_eq!((padded.plot, padded.card), (flush.plot, flush.card + 32.0));
        assert_eq!(padded.floor, padded.card * 0.3);
    }

    #[test]
    fn a_subtitle_costs_its_font_size_and_vega_s_padding_and_an_axis_title_its_own_cost() {
        let bare = facts(&height(200.0, None, 0.0), 16.0, None);
        assert_eq!(bare.plot - facts(&height(200.0, Some(16.0), 0.0), 16.0, None).plot, 16.0 + VEGA_SUBTITLE_PADDING);
        assert_eq!(bare.plot - facts(&height(200.0, None, 23.0), 16.0, None).plot, 23.0);
    }

    #[test]
    fn a_legend_charges_by_its_wrapped_rows_and_stops_at_its_symbol_limit() {
        let plain = height(200.0, None, 0.0);
        let estimate = Estimate::of(&plain, 300.0, 16.0).unwrap();
        let none = estimate.facts(None, None).plot;
        assert_eq!(none - estimate.facts(Some(TopLegend::Compact { columns: Some(3) }), None).plot, 3.0 * COMPACT_LEGEND_ROW_PX);
        assert_eq!(none - estimate.facts(Some(TopLegend::Compact { columns: Some(3) }), Some(3)).plot, COMPACT_LEGEND_ROW_PX, "three entries fit one row of three");
        assert_eq!(none - estimate.facts(Some(TopLegend::Row), None).plot, ROW_LEGEND_TOTAL_PX);
        assert_eq!((wrapped_rows(9, None, Some(3)), wrapped_rows(9, Some(4), Some(2)), wrapped_rows(9, None, None), wrapped_rows(0, None, None)), (3, 2, 1, 0));
    }
}
