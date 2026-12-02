//! A drawn plot body's family arms: the mark kind picks the gutter law its frame is laid out under
//! and the painter that draws its marks. One arm per kind; a family's lane adds its own.

use bind::formats::locale::active_number_locale;
use bind::bound::{self, Family, Mark};
use board_model::style::style::Style;
use diagnostic::{diag, refuse, Diagnostic};
use layout::families::plot::{DrawMemo, PlotCard};
use layout::family::{Constraints, Family as LayoutFamily, Height};
use layout::geom::Size;
use layout::plot::bins::bins;
use layout::plot::legend::Strip;
use layout::plot::value_axis::GutterRule;
use layout::plot::cartesian::floor;
use layout::board::band::TitleShift;
use layout::plot::{draw, empty, plan, Env, Heading, Painted};
use measure::shaped::FontBook;
use scene::Node;

type Painter = Box<dyn Fn(&bound::Plane, Size) -> Result<Painted, Diagnostic>>;

/// The gutter law, the x inset (the mark pad a continuous x keeps off the plot edges) and the painter of a plot whose one layer is `mark`.
fn family(mark: &Mark) -> Result<(GutterRule, Option<f64>, Painter), Diagnostic> {
    match mark {
        Mark::Bins => Ok((GutterRule::BAR_FIT, None, Box::new(|plot, size| {
            let layer = &plot.layers()[0];
            bins(plot, 0, layer, &layer.panels[0], size, "marks").map(|marks| Painted { marks, y_first: false, rules_at: 0, nested_rules: Vec::new(), labels: Vec::new(), late: None, names: None, diagnostics: Vec::new(), foreground: Vec::new(), defs: None, line_slots: Vec::new() })
        }))),
        Mark::Points { .. } | Mark::Bars | Mark::Lines(_) | Mark::Dots(_) | Mark::BarLayer(_) | Mark::Areas(_) => Err(diag::err_internal("a scatter, a bar, a line or an area is laid out as a card")),
    }
}

/// The chart's root `<svg>` for a cell of `cell`: planned by layout's cartesian frame under its
/// family's gutter law, its marks painted by the family. A title is laid out by the frame in the
/// width-tier face of `placed`'s chart title slot (`layout::title::chart_title`), and the warnings
/// its width raised against it come back with the nodes. A chart bound over no rows is its title,
/// its marks background and production's "No results" card: a subtitle on it is refused. The height drawn is the cell's, but
/// for a strip card, whose canvas the strip's overshoot decides.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_plot(chart: &bound::Chart, (chart_id, placement): (&str, usize), cell: Size, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, in_cols: bool, title_width: f64) -> Result<(f64, Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    // Its weeks start on the day its rows stand on, as bound: the marks, the ticks and an annotation band all read it.
    match &chart.family {
        Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) => bind::time_locale::with_week_start(plot.week_start(), || draw_plot_in_week(chart, (chart_id, placement), cell, band, book, draws, placed, card_padding, in_cols, title_width)),
        _ => draw_plot_in_week(chart, (chart_id, placement), cell, band, book, draws, placed, card_padding, in_cols, title_width),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_plot_in_week(chart: &bound::Chart, (chart_id, placement): (&str, usize), cell: Size, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, in_cols: bool, title_width: f64) -> Result<(f64, Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let Ok(Family::Cartesian(cartesian)) = &chart.family else {
        return Err(diag::err_internal("a plot is drawn from a plot body"));
    };
    let frame = chart.frame.as_ref().ok_or_else(|| diag::err_internal("a plot carries its frame"))?;
    let bound::Cartesian::Plane(plot) = cartesian else {
        if chart.subtitle.is_some() {
            return Err(Diagnostic::refused(refuse!("a plot with a subtitle is not supported")));
        }
        if band != TitleShift::default() {
            return Err(Diagnostic::refused(refuse!("a plot with no rows given a title shift in a `cols` row is not supported")));
        }
        let heading = chart.title.as_ref().map(|_| Heading { chart_id, style: placed, title: &frame.title, tier: title_width });
        return empty::draw(chart, heading.as_ref(), cell, book, card_padding).map(|(nodes, warnings)| (cell.height, nodes, warnings));
    };
    let [layer, over @ ..] = plot.layers() else {
        return Err(diag::err_internal("a plot has a mark layer"));
    };
    let layered_lines = matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_)) && over.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_)));
    let dots_over_points = matches!(layer.mark, Mark::Points { .. }) && over.iter().all(|layer| matches!(layer.mark, Mark::Dots(_) | Mark::Lines(_) | Mark::Areas(_) | Mark::BarLayer(_)));
    if !layered_lines && !dots_over_points && (over.iter().any(|layer| !matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_))) || (!over.is_empty() && layer.mark != Mark::Bars)) {
        return Err(diag::err_internal("a plot of several mark layers is line, area, dot or bar layers under lines or an area, line or dot layers under points, or bars under line, dot, area or bar layers"));
    }
    // A cell below the plot's floor is a request: the plot draws at its floor and the board stacks by that.
    // The floor is measured on a layout the board never paints: its warnings are not the chart's.
    let (floor, _) = diagnostic::collect(|| {
        plot_floor(
            chart,
            (chart_id, placement),
            cell.width,
            band,
            book,
            draws,
            placed,
            card_padding,
            title_width,
        )
    });
    let cell = Size {
        height: cell.height.max(floor?.unwrap_or(0.0)),
        ..cell
    };
    let locale = active_number_locale();
    let fill = Constraints { height: Height::Fill(cell.height), band: Some(band), ..Constraints::natural(cell.width) };
    if matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Bars | Mark::Points { .. }) {
        let card = PlotCard { id: chart_id, placement, chart, style: placed, locale: &locale, card_padding, in_cols, title_width, draws: Some(draws) };
        let (laid, hidden) = card.layout_hiding(&fill, book)?;
        let height = if plot.support().is_some() && !hidden && !in_cols { laid.extent()?.height } else { cell.height };
        return Ok((height, laid.nodes, laid.diagnostics));
    }
    let (rule, x_inset, paint) = family(&layer.mark)?;
    let heading = (chart.title.is_some() || chart.subtitle.is_some()).then_some(Heading { chart_id, style: placed, title: &frame.title, tier: title_width });
    let env = Env { book, locale: &locale, rule, card_padding, x_inset, chart_id, placement, legend: Strip::Decide, strip_hidden: false, band };
    let planned = plan(chart, heading.as_ref(), cell, &env)?;
    let drawn = draw(&**plot, &planned, |plot, size, _off| paint(plot, size), book)?;
    Ok((cell.height, drawn.nodes, [planned.diagnostics(), drawn.warnings].concat()))
}

/// The least height `draw_plot` draws `chart` at, by the arm it draws through: a line, bar or points
/// layer's `PlotCard` `min_height`, any other layer's plan floor (`cartesian::floor`, a side legend's
/// box and the padding). A body with no plane (no rows) is drawn at any height: `None`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plot_floor(chart: &bound::Chart, (chart_id, placement): (&str, usize), width: f64, band: TitleShift, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, title_width: f64) -> Result<Option<f64>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    let [layer, ..] = plot.layers() else {
        return Err(diag::err_internal("a plot floor reached a plot with no layer"));
    };
    let locale = active_number_locale();
    if matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Bars | Mark::Points { .. }) {
        let card = PlotCard { id: chart_id, placement, chart, style: placed, locale: &locale, card_padding, in_cols: false, title_width, draws: Some(draws) };
        // A horizontal bar's canvas also grows to the height its categories need (`horizontal.rs`: `payload_height.max(derived)`).
        let categories = layout::plot::bars::horizontal_floor(plot)?.unwrap_or(0.0);
        return Ok(Some(card.layout(&Constraints { band: Some(band), ..Constraints::natural(width) }, book)?.min_height.max(categories)));
    }
    let (rule, x_inset, _) = family(&layer.mark)?;
    let env = Env { book, locale: &locale, rule, card_padding, x_inset, chart_id, placement, legend: Strip::Decide, strip_hidden: false, band };
    Ok(Some(floor(chart, width, &env)?))
}

/// The box a faceted plot's card draws at: its natural layout's canvas, which `PlotCard::layout` solves from the estimate and
/// production records as the chart's height whether it falls short of the estimate or overshoots it. `None` for a plot of one panel.
pub(crate) fn facet_box_height(chart: &bound::Chart, chart_id: &str, width: f64, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, title_width: f64) -> Result<Option<f64>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    if plot.panels() == &bound::Panels::Single {
        return Ok(None);
    }
    let locale = active_number_locale();
    let card = PlotCard { id: chart_id, placement: 0, chart, style: placed, locale: &locale, card_padding, in_cols: false, title_width, draws: Some(draws) };
    Ok(Some(card.layout(&Constraints::natural(width), book)?.extent()?.height))
}

/// The height a plot with a support strip draws at: its natural card, grown around the strip, and in a `cols` row
/// the canvas its row's fixing draws it at, which a row in a tab's pane does not size by (production's pane sums the natural canvas). A single-layer
/// railed line or area with no strip draws its natural canvas too, which a rail concat's probe wrap can grow. `None` for any other plot.
pub(crate) fn strip_canvas_height(chart: &bound::Chart, chart_id: &str, width: f64, book: &FontBook, draws: &DrawMemo, placed: &Style, card_padding: f64, (in_cols, in_pane): (bool, bool), title_width: f64) -> Result<Option<f64>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    // A plot with no strip has its estimate for a height, unless its rail concat's sizing render outgrows it, or its names set above the
    // bars give each category a row the card grows to hold.
    if plot.names_above().is_none() && plot.support().is_none() && (plot.naming().rail.is_none() || plot.panels() != &bound::Panels::Single || plot.layers().len() != 1) {
        return Ok(None);
    }
    let locale = active_number_locale();
    let card = PlotCard { id: chart_id, placement: 0, chart, style: placed, locale: &locale, card_padding, in_cols, title_width, draws: Some(draws) };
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
    card_padding: f64,
) -> Result<Option<layout::plot::plot_height::Facts>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Ok(None);
    };
    let locale = active_number_locale();
    let x_inset = plot
        .mark_style()
        .bars
        .as_ref()
        .and_then(|bars| bars.time.as_ref())
        .map(|time| time.pad);
    let env = Env {
        book,
        locale: &locale,
        rule: GutterRule::BAR_FIT,
        card_padding,
        x_inset,
        chart_id,
        placement,
        legend: Strip::Decide,
        strip_hidden: false,
        band,
    };
    bind::time_locale::with_week_start(plot.week_start(), || {
        layout::plot::cartesian::plot_height_facts(plot, width, &env)
    })
}
