//! A drawn plot body's family arms: the mark kind picks the gutter law its frame is laid out under
//! and the painter that draws its marks. One arm per kind; a family's lane adds its own.

use bind::bound::{self, Family, Mark};
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use layout::board::align::Reading;
use layout::families::plot::{DrawMemo, PlotCard};
use layout::family::{Align, Constraints, Family as LayoutFamily, Height};
use layout::geom::{Rect, Size};
use layout::plot::bins::bins;
use layout::plot::legend::Strip;
use layout::plot::value_axis::GutterRule;
use layout::plot::cartesian::floor;
use layout::board::band::TitleShift;
use layout::board::cut_marker::CutMarker;
use layout::plot::{draw, empty, plan, Env, Heading, Painted};
use measure::shaped::FontBook;
use scene::Node;

type Painter = Box<dyn Fn(&bound::Plane, Size, &str) -> Result<Painted, Diagnostic>>;

/// The gutter law, the x inset (the mark pad a continuous x keeps off the plot edges) and the painter of a plot whose one layer is `mark`.
fn family(mark: &Mark) -> Result<(GutterRule, Option<layout::geom::EdgePad>, Painter), Diagnostic> {
    match mark {
        Mark::Bins => Ok((GutterRule::BAR_FIT, None, Box::new(|plot, size, chart_id| {
            let layer = &plot.layers()[0];
            bins(plot, 0, layer, &layer.panels[0], size, ("marks", chart_id)).map(|(marks, defs)| Painted { marks, y_first: false, rules_at: 0, nested_rules: Vec::new(), labels: Vec::new(), late: None, names: None, early_ends: None, diagnostics: Vec::new(), foreground: Vec::new(), defs, line_slots: Vec::new() })
        }))),
        Mark::Points { .. } | Mark::Bars | Mark::Lines(_) | Mark::Dots(_) | Mark::BarLayer(_) | Mark::Areas(_) => Err(diag::err_internal("a scatter, a bar, a line or an area is laid out as a card")),
    }
}

/// Whether a plot whose first layer is `mark` is laid out as a `PlotCard`; any other draws through [`family`].
fn as_card(mark: &Mark) -> bool {
    matches!(mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Bars | Mark::Points { .. })
}

/// The chart's root `<svg>` for a cell of `cell`: planned by layout's cartesian frame under its
/// family's gutter law, its marks painted by the family. A title is laid out by the frame in the
/// width-tier face of `placed`'s chart title slot (`layout::title::chart_title`), and the warnings
/// its width raised against it come back with the nodes. A chart bound over no rows is its title and
/// subtitle, its marks background and the "No results" card. The height drawn is the cell's, but
/// for a strip card, whose canvas the strip's overshoot decides.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_plot(chart: &bound::Chart, (chart_id, placement): (&str, usize), cell: Size, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, (in_cols, room): (bool, layout::board::assemble::Room), title_width: f64, cut: Option<&CutMarker>, align: Align) -> Result<(f64, Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let Ok(Family::Cartesian(cartesian)) = &chart.family else {
        return Err(diag::err_internal("a plot is drawn from a plot body"));
    };
    let frame = chart.frame.as_ref().ok_or_else(|| diag::err_internal("a plot carries its frame"))?;
    let bound::Cartesian::Plane(plot) = cartesian else {
        let heading = (chart.title.is_some() || chart.subtitle.is_some() || cut.is_some()).then_some(Heading { chart_id, style: placed, title: &frame.title, tier: title_width, cut });
        return empty::draw(chart, heading.as_ref(), cell, book, card_padding, band).map(|(nodes, warnings)| (cell.height, nodes, warnings));
    };
    let [layer, over @ ..] = plot.layers() else {
        return Err(diag::err_internal("a plot has a mark layer"));
    };
    let layered_lines = matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_)) && over.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_)));
    let dots_over_points = matches!(layer.mark, Mark::Points { .. }) && over.iter().all(|layer| matches!(layer.mark, Mark::Dots(_) | Mark::Lines(_) | Mark::Areas(_) | Mark::BarLayer(_)));
    if !layered_lines && !dots_over_points && (over.iter().any(|layer| !matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_))) || (!over.is_empty() && layer.mark != Mark::Bars)) {
        return Err(diag::err_internal("a plot of several mark layers is line, area, dot or bar layers under lines or an area, line or dot layers under points, or bars under line, dot, area or bar layers"));
    }
    let cell = floored(chart, (chart_id, placement), cell, band, book, draws, placed, card_padding, title_width, cut)?;
    let context = plot.context();
    let fill = Constraints { height: Height::Fill(cell.height), band: Some(band), align, ..Constraints::natural(cell.width) };
    if as_card(&layer.mark) {
        let card = PlotCard { id: chart_id, placement, chart, style: placed, context, card_padding, in_cols, room, title_width, cut, draws: Some(draws) };
        let (laid, hidden) = card.layout_hiding(&fill, book)?;
        // A faceted card stamps the canvas it drew, which may fall short of the box its slot holds.
        let height = if (plot.support().is_some() && !hidden && !in_cols) || plot.panels() != &bound::Panels::Single { laid.extent()?.height } else { cell.height };
        return Ok((height, laid.nodes, laid.diagnostics));
    }
    fill.align.refuse_unhonored("a histogram")?;
    let (rule, x_inset, paint) = family(&layer.mark)?;
    let heading = (chart.title.is_some() || chart.subtitle.is_some() || cut.is_some()).then_some(Heading { chart_id, style: placed, title: &frame.title, tier: title_width, cut });
    let env = Env { book, context, rule, card_padding, x_inset, x_spill: Default::default(), chart_id, placement, legend: Strip::Decide, strip_hidden: false, band, railless: false, right_reserve: 0.0, legend_standoff: 0.0 };
    let planned = plan(chart, heading.as_ref(), cell, &env)?;
    let drawn = draw(plot, &planned, |plot, size, _off| paint(plot, size, chart_id), book)?;
    Ok((cell.height, drawn.nodes, [planned.diagnostics(), drawn.warnings].concat()))
}

/// `cell` raised to the plot's floor: a cell below it is a request, and the plot draws at its floor and the board stacks by
/// that. The floor is measured on a layout the board never paints: its warnings are not the chart's.
#[allow(clippy::too_many_arguments)]
fn floored(chart: &bound::Chart, (chart_id, placement): (&str, usize), cell: Size, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, title_width: f64, cut: Option<&CutMarker>) -> Result<Size, Diagnostic> {
    let (floor, _) = diagnostic::collect(|| plot_floor(chart, (chart_id, placement), cell.width, band, book, draws, placed, card_padding, title_width, cut));
    Ok(Size { height: cell.height.max(floor?.unwrap_or(0.0)), ..cell })
}

/// The plot box `draw_plot` draws `chart` at in `cell` with no alignment, where the plot can take its neighbors' shared edges
/// (`PlotCard::alignable_plot`); `None` for any other chart, and for a plot too narrow for its legend, which draws its error card.
/// Measured on a layout the board never paints: its warnings are not the chart's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn alignable_plot(chart: &bound::Chart, (chart_id, placement): (&str, usize), cell: Size, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, (in_cols, room): (bool, layout::board::assemble::Room), title_width: f64, cut: Option<&CutMarker>) -> Result<Option<(Rect, Reading)>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    if !plot.layers().first().is_some_and(|layer| as_card(&layer.mark)) || layout::plot::legend::wide_error(plot, cell.width).is_some() {
        return Ok(None);
    }
    let cell = floored(chart, (chart_id, placement), cell, band, book, draws, placed, card_padding, title_width, cut)?;
    let card = PlotCard { id: chart_id, placement, chart, style: placed, context: plot.context(), card_padding, in_cols, room, title_width, cut, draws: Some(draws) };
    let fill = Constraints { height: Height::Fill(cell.height), band: Some(band), ..Constraints::natural(cell.width) };
    diagnostic::collect(|| card.alignable_plot(&fill, book)).0
}

/// The least height `draw_plot` draws `chart` at, by the arm it draws through: a line, bar or points
/// layer's `PlotCard` `min_height`, any other layer's plan floor (`cartesian::floor`, a side legend's
/// box and the padding). A body with no plane (no rows) is drawn at any height: `None`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plot_floor(chart: &bound::Chart, (chart_id, placement): (&str, usize), width: f64, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, title_width: f64, cut: Option<&CutMarker>) -> Result<Option<f64>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    let [layer, ..] = plot.layers() else {
        return Err(diag::err_internal("a plot floor reached a plot with no layer"));
    };
    let context = plot.context();
    if as_card(&layer.mark) {
        let card = PlotCard { id: chart_id, placement, chart, style: placed, context, card_padding, in_cols: false, room: Default::default(), title_width, cut, draws: Some(draws) };
        // A horizontal bar's canvas also grows to the height its categories need (`horizontal.rs`: `payload_height.max(derived)`).
        let categories = layout::plot::bars::horizontal_floor(plot)?.unwrap_or(0.0);
        return Ok(Some(card.layout(&Constraints { band: Some(band), ..Constraints::natural(width) }, book)?.min_height.max(categories)));
    }
    let (rule, x_inset, _) = family(&layer.mark)?;
    let env = Env { book, context, rule, card_padding, x_inset, x_spill: Default::default(), chart_id, placement, legend: Strip::Decide, strip_hidden: false, band, railless: false, right_reserve: 0.0, legend_standoff: 0.0 };
    let heading = chart.frame.as_ref().filter(|_| chart.title.is_some() || chart.subtitle.is_some() || cut.is_some()).map(|frame| Heading { chart_id, style: placed, title: &frame.title, tier: title_width, cut });
    Ok(Some(floor(chart, heading.as_ref(), width, &env)?))
}

/// What a plot's sizing renders read: its chart, its width and the card around it.
#[derive(Clone, Copy)]
pub(crate) struct PlotSizing<'a> {
    pub chart: &'a bound::Chart,
    pub chart_id: &'a str,
    pub width: f64,
    pub book: &'a FontBook,
    pub draws: &'a DrawMemo,
    pub placed: &'a Style,
    pub card_padding: f64,
    pub title_width: f64,
}

/// The box a faceted plot's card draws at: its natural layout's canvas, which `PlotCard::layout` solves from the estimate and
/// is recorded as the chart's height whether it falls short of the estimate or overshoots it.
/// `None` for a plot of one panel.
pub(crate) fn facet_box_height(sizing: PlotSizing<'_>) -> Result<Option<f64>, Diagnostic> {
    let PlotSizing { chart, chart_id, width, book, draws, placed, card_padding, title_width } = sizing;
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    if plot.panels() == &bound::Panels::Single {
        return Ok(None);
    }
    let context = plot.context();
    let card = PlotCard { id: chart_id, placement: 0, chart, style: placed, context, card_padding, in_cols: false, room: Default::default(), title_width, cut: None, draws: Some(draws) };
    let canvas = card.layout(&Constraints::natural(width), book)?.extent()?.height;
    // Only a line's or area's sizing render clamps to the estimate; a scatter's or bar's box is its canvas.
    if !matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_) | Mark::Areas(_))) {
        return Ok(Some(canvas));
    }
    let Some(frame) = &chart.frame else {
        return Err(diag::err_internal(format!("chart {chart_id} is a plot with no frame")));
    };
    // The box is the estimate the sizing render fell within, or that render's canvas where it overshot (`fit_box`).
    let natural = layout::plot::cartesian::plot_height(frame, layout::plot::bars::torn_growth(plot, frame.sizing.height), card_padding, width)?;
    Ok(Some(if canvas - natural > layout::facet::solve::SIZING_CLAMP_PX { canvas } else { natural }))
}

/// The height a plot with a support strip draws at: its natural card, grown around the strip, and in a `cols` row
/// the canvas its row's fixing draws it at, which a row in a tab's pane does not size by (a pane
/// sums the natural canvas). A single-layer railed line or area with no strip draws its natural
/// canvas too, which a rail concat's probe wrap can grow. `None` for any other plot.
pub(crate) fn strip_canvas_height(sizing: PlotSizing<'_>, (in_cols, in_pane): (bool, bool)) -> Result<Option<f64>, Diagnostic> {
    let PlotSizing { chart, chart_id, width, book, draws, placed, card_padding, title_width } = sizing;
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    // A plot with no strip has its estimate for a height, unless its rail concat's sizing render outgrows it, or its names set above the
    // bars give each category a row the card grows to hold.
    if plot.names_above().is_none() && plot.support().is_none() && (plot.naming().rail.is_none() || plot.panels() != &bound::Panels::Single || plot.layers().len() != 1) {
        return Ok(None);
    }
    let context = plot.context();
    let card = PlotCard { id: chart_id, placement: 0, chart, style: placed, context, card_padding, in_cols, room: Default::default(), title_width, cut: None, draws: Some(draws) };
    let (laid, hidden) = card.layout_hiding(&Constraints::natural(width), book)?;
    // A strip that hid itself grows no card: the chart draws at the slot as authored.
    if hidden {
        return Ok(None);
    }
    let natural = laid.extent()?.height;
    // The card is drawn at its natural canvas, which the row's height then holds it to.
    let fill = Constraints { height: Height::Fill(natural), ..Constraints::natural(width) };
    Ok(Some(if in_cols && !in_pane { card.layout(&fill, book)?.extent()?.height } else { natural }))
}

/// The plot-height estimate of `chart` in a card `width` wide (`layout::plot::cartesian::plot_height_facts`); `None` for a chart that is no bar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plot_height(
    chart: &bound::Chart,
    (chart_id, placement): (&str, usize),
    width: f64,
    band: TitleShift,
    book: &FontBook,
    (placed, title_width, card_padding): (&Style, f64, f64),
) -> Result<Option<layout::plot::plot_height::Facts>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    let frame = chart.frame.as_ref().ok_or_else(|| diag::err_internal("a plot carries its frame"))?;
    let heading = (chart.title.is_some() || chart.subtitle.is_some()).then_some(Heading { chart_id, style: placed, title: &frame.title, tier: title_width, cut: None });
    let context = plot.context();
    let x_inset = plot
        .mark_style()
        .bars
        .as_ref()
        .and_then(|bars| bars.time.as_ref())
        .map(|time| time.pad.into());
    let env = Env {
        book,
        context,
        rule: GutterRule::BAR_FIT,
        card_padding,
        x_inset,
        x_spill: Default::default(),
        chart_id,
        placement,
        legend: Strip::Decide,
        strip_hidden: false,
        band,
        railless: false,
        right_reserve: 0.0,
        legend_standoff: 0.0,
    };
    layout::plot::cartesian::plot_height_facts(chart, heading.as_ref(), width, &env)
}
