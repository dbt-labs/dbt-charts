//! A support strip over one horizontal bar plot: the column block beside the plot (`attach_support_table_columns`), one
//! column per entry, a cell on each category band and a header row above. The block stands between the category labels and the
//! plot on the labels' side, where it widens the labels' padding by its footprint, or past the plot on the far side. The plot is
//! padded around it ([`crate::plot::pad`]): its view width is the card's less what stands beside it.

use bind::context::Context;
use crate::chrome::frame::{fit_from, AUTOSIZE_PADDING_PASSES};
use crate::geom::{Insets, Rect, Size};
use crate::plot::bars::band_of;
use crate::plot::pad::{pad, Reach};
use crate::plot::strip_plan::{first_datum_links, style_of, Padded};
use crate::plot::support_table::{row_height, sub_band_center_offsets, CellAria, SupportTableStyle};
use crate::plot::support_table_columns::{block_of, warn_block_share, ColumnBlock, Side};
use crate::plot::constants::SUPPORT_TABLE_COLUMN_BLOCK_SHARE_WARN_RATIO;
use crate::contract::link;
use crate::families::table::numeral_paint_family;
use crate::title::ChartTitle;
use crate::vega_bounds::Bounds;
use bind::bound::{Plane, ScaleKind};
use bind::support_table::SupportStrip;
use board_model::style::table::SupportTablePosition;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use model_core::Engine;
use scene::Attrs;
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) struct BlockPlan<'a> {
    strip: &'a SupportStrip,
    style: SupportTableStyle,
    block: ColumnBlock,
    /// The plot height the block's cells were centered on.
    height: f64,
    paint: String,
    links: Option<HashMap<(String, String), String>>,
}

impl<'a> BlockPlan<'a> {
    /// The plan of `plane`'s strip over a plot `height` tall, `label_padding` the measure axis's label padding, which the block's
    /// standoff from the plot adds to.
    pub(crate) fn of(context: &Context, plane: &'a Plane, strip: &'a SupportStrip, height: f64, label_padding: f64, book: &FontBook) -> Result<BlockPlan<'a>, Diagnostic> {
        match &plane.x().kind {
            ScaleKind::Band(domain) if domain.grain().is_none() => {}
            ScaleKind::Band(_) => return Err(diag::err_internal("a horizontal strip's category axis is a dated band, which bind refuses (`date_bands`: a horizontal bar on a date x)")),
            _ => return Err(diag::err_internal("a horizontal strip's category axis is a band scale")),
        }
        let style = style_of(&strip.style)?;
        let side = match &strip.style.position {
            Engine::Value(SupportTablePosition::Left) => Side::Left,
            Engine::Value(SupportTablePosition::Right) => Side::Right,
            _ => return Err(diag::err_internal("bind resolves a horizontal strip's position to left or right")),
        };
        let (band, _) = band_of(plane, 0, height)?;
        let centers: Vec<f64> = (0..band.n).map(|i| band.position(i) + band.bandwidth / 2.0).collect();
        let links = first_datum_links(plane, &strip.body.domain)?;
        let numeral = &strip.numeral_family;
        // A grouped bar's per_series entry puts each series' cell on its own sub-band of the category band (the `yOffset` scale).
        let grouped = plane.mark_style().bars.as_ref().is_some_and(|bars| bars.column_steps.is_some());
        let sub_offsets = (grouped && strip.body.entries.iter().any(|entry| entry.entry.per_series.is_some())).then(|| sub_band_center_offsets(band.bandwidth, strip.body.series.len(), false));
        let mut block = block_of(context, &strip.body.entries, strip.body.cell_copies, &strip.body.domain, &centers, book, &style, measure::Typeface { family: numeral, features: &strip.numeral_features }, side, label_padding, &strip.body.series, Some(&strip.series_ink), sub_offsets.as_deref(), links.as_ref())?;
        block.describe(&CellAria { x: strip.body.domain.iter().map(|category| format!("{}: {category}", strip.x_title)).collect(), color_title: strip.color_title.clone() });
        Ok(BlockPlan { strip, height, paint: numeral_paint_family(numeral), style, block, links })
    }

    /// What the block adds to the category labels' padding: its footprint, when it stands between them and the plot (it is on the
    /// labels' side, `labels_left` saying which that is).
    pub(crate) fn label_footprint(&self, labels_left: bool) -> f64 {
        if (self.block.side == Side::Left) == labels_left { self.block.footprint() } else { 0.0 }
    }

    /// The ink the block reaches past a plot of `size`: each header above the plot and each cell at its band.
    fn ink(&self, size: Size) -> Insets {
        let mut bounds = Bounds::new(0.0, 0.0, size.width, size.height);
        self.block.ink(&mut bounds, &self.style, size.width, size.height / self.height);
        Insets { top: (-bounds.y1).max(0.0), right: (bounds.x2 - size.width).max(0.0), bottom: (bounds.y2 - size.height).max(0.0), left: (-bounds.x1).max(0.0) }
    }

    /// `WARN-PLOT-WIDTH-BELOW-MINIMUM`, when the block claims more of a card `card` wide than its share allows.
    pub(crate) fn share_warning(&self, chart_id: &str, plot_width: f64) -> Option<Diagnostic> {
        warn_block_share(chart_id, self.block.footprint(), plot_width, SUPPORT_TABLE_COLUMN_BLOCK_SHARE_WARN_RATIO)
    }

    /// How far the headers reach above the plot: what a top rail's concat spaces itself from.
    pub(crate) fn header_reach(&self) -> f64 {
        let mut bounds = Bounds::new(0.0, 0.0, 0.0, 0.0);
        self.block.ink(&mut bounds, &self.style, 0.0, 1.0);
        -bounds.y1
    }

    /// The block's nodes beside a plot of `size`, in the plot's coordinates, its cells moved to the bands of that height.
    fn nodes(&self, size: Size, fonts: &impl crate::plot::rail::RailFonts) -> Result<Vec<scene::Node>, Diagnostic> {
        let mut block = self.block.clone();
        block.rescale(size.height / self.height);
        block
            .nodes(fonts, &self.style, size.width, size.height, 0.0, 0.0, &self.paint, &|href, node| match (&self.links, href) {
                (Some(_), Some(href)) => link(Attrs::new().quick("href", href), self.strip.link_open, vec![node]),
                _ => node,
            })
            .map_err(diag::err_internal)
    }
}

/// `plan`'s plot padded to land on `cell`, the card's width corrected to leave the plot its readability floor. `axes_at` is the ink
/// the axes reach past a plot of the size it is given and `title_at` the title block drawn over a plot of the width it
/// is given, which rises over the block's header.
pub(crate) fn pad_block(
    plan: &BlockPlan<'_>,
    cell: Size,
    padding: Insets,
    held_width: Option<f64>,
    title_at: impl Fn(f64) -> Result<Option<ChartTitle>, Diagnostic>,
    (chart_id, book): (&str, &measure::shaped::FontBook),
    mut axes_at: impl FnMut(Size) -> Result<Insets, Diagnostic>,
) -> Result<Padded, Diagnostic> {
    // The header row rides in the top padding, which holds the title too: the title stands that far below the card's padded top.
    let header = row_height(&plan.style);
    let padding = Insets { top: padding.top + header, ..padding };
    let last = RefCell::new(None);
    let padded = pad(cell, padding, held_width, Some(chart_id), |view| {
            let title = title_at(view.width)?;
            let title_rise = title.as_ref().map_or(0.0, |title| title.band.height());
            let (axes, block) = (axes_at(view)?, plan.ink(view));
            let ink = Insets { top: axes.top.max(block.top) + title_rise, right: axes.right.max(block.right), bottom: axes.bottom.max(block.bottom), left: axes.left.max(block.left) };
            *last.borrow_mut() = Some((ink, title));
            Ok(Reach { ink, bottom_box: 0.0 })
        })?;
    let (ink, title) = last.into_inner().ok_or_else(|| diag::err_internal("a pad ran no pass"))?;
    let nodes = plan.nodes(padded.plot.size(), book)?;
    let title_shift = (padded.margins.left - ink.left.max(0.0), if title.is_some() { header + padded.margins.top - ink.top.max(0.0) } else { 0.0 });
    Ok(Padded { plot: padded.plot, canvas: padded.canvas, nodes, title, title_shift, strip_top: 0.0, strip_right: 0.0, strip_below_axes: 0.0 })
}

/// [`pad_block`] for a chart whose top rail's concat holds the card to its height (`fit_plot_height`): the width is corrected as
/// a padded plot's, but the height is fitted, so the plot gives up what the ink above and below it takes of the card (three
/// passes, the margins of the last) instead of the canvas growing around it. The headers ride in the rail's own reach, so the
/// top padding carries no bump for them.
pub(crate) fn fit_block(
    plan: &BlockPlan<'_>,
    cell: Size,
    padding: Insets,
    held_width: Option<f64>,
    title_at: impl Fn(f64) -> Result<Option<ChartTitle>, Diagnostic>,
    (chart_id, book): (&str, &measure::shaped::FontBook),
    mut axes_at: impl FnMut(Size) -> Result<Insets, Diagnostic>,
) -> Result<Padded, Diagnostic> {
    let mut ink_at = |view: Size| -> Result<(Insets, Option<ChartTitle>), Diagnostic> {
        let title = title_at(view.width)?;
        let title_rise = title.as_ref().map_or(0.0, |title| title.band.height());
        let (axes, block) = (axes_at(view)?, plan.ink(view));
        Ok((Insets { top: axes.top.max(block.top) + title_rise, right: axes.right.max(block.right), bottom: axes.bottom.max(block.bottom), left: axes.left.max(block.left) }, title))
    };
    let width = pad(cell, padding, held_width, Some(chart_id), |view| Ok(Reach { ink: ink_at(view)?.0, bottom_box: 0.0 }))?.plot.width;
    let measured = RefCell::new(None);
    let failed = RefCell::new(None);
    let margins = fit_from(
        (cell.width, cell.height),
        (padding.left, padding.right, padding.top, padding.bottom),
        AUTOSIZE_PADDING_PASSES,
        true,
        (width, cell.height),
        None,
        |plot_w, plot_h, bounds| match ink_at(Size { width: plot_w, height: plot_h }) {
            Ok((ink, title)) => {
                bounds.union(&Bounds::new(-ink.left, -ink.top, plot_w + ink.right, plot_h + ink.bottom));
                *measured.borrow_mut() = Some((ink, title));
            }
            Err(diagnostic) => *failed.borrow_mut() = Some(diagnostic),
        },
        None,
    );
    if let Some(diagnostic) = failed.into_inner() {
        return Err(diagnostic);
    }
    let (ink, title) = measured.into_inner().expect("a fit runs at least one pass");
    let plot = Rect { x: padding.left + margins.left, y: padding.top + margins.top, width, height: margins.plot_h };
    let canvas = Size { width: (padding.left + margins.left + width + margins.right + padding.right).ceil(), height: padding.top + margins.top + margins.plot_h + margins.bottom + padding.bottom };
    let nodes = plan.nodes(plot.size(), book)?;
    let title_shift = (margins.left - ink.left.max(0.0), if title.is_some() { margins.top - ink.top.max(0.0) } else { 0.0 });
    Ok(Padded { plot, canvas, nodes, title, title_shift, strip_top: 0.0, strip_right: 0.0, strip_below_axes: 0.0 })
}
