//! A plot of facet panels (`multiples:`): one point layer on shared linear scales, one line or area layer on a
//! shared time x, or one bar layer on a shared band, split into panels and composed by the facet composer
//! ([`crate::facet::compose`]). Each panel is the cartesian plan of its own datums on the plot the composer hands it
//! ([`cartesian::plan_panel`]), drawn without its x axis; the composer paints that axis once below the grid through
//! [`PanelX`].
//!
//! The per-panel law: the panel's fit is
//! the plot, the value axis's gutter and the marks' ink (`pad_plot`; a bar's reach is the cell's ink alone,
//! its own outline counted once there), and its canvas starts at its plot's top edge and keeps
//! only the left ink as a margin. The last column of a row paints the shared value axis, and a single
//! column folds that axis's gutter into its row's ink. Panels in columns mirror their value axis
//! (`mirrors_by_default`): each carries the ghost's paint, which the composer draws left of the grid, and
//! the invisible rule layer the mirror adds over its points. What the arm does not draw yet is refused by
//! name.
//!
//! A line's or a bar's layers are painted over each panel's base marks as the single plot paints them, over the panel's own
//! datums ([`Facet::over`], [`over_bars`]).

use bind::context::Context;
use bind::bound::{self, Grid, Key, Line, Mark, Orient, Side as Edge, ScaleKind};
use bind::multiples::{canonical_key, Panel, PartitionAxis};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use board_model::style::legend::LegendAlign;
use board_model::style::style::Style;
use scene::{Attrs, Node, Role};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use serde_json::Value;

use crate::chrome::axis_style::{AxisGrid, AxisTicks, AxisTitleStyle, AXIS_TRANSLATE};
use crate::contract::{ghost_layer, ghost_rule, GhostRule, GhostRun};
use crate::chrome::wrap::wrap_axis_title;
use crate::facet::budget::{extra_axis_is_affordable, facet_panel_width, facet_title_boxes};
use crate::facet::chrome::{facet_legend_edge, FacetChrome, LegendChrome, LegendOrient, TitleChrome};
use crate::facet::compose::{compose_facet_full, EdgeLabel, EdgeLabels, FacetAxes, FacetBox, FacetSpec, FacetXAxis, GhostCaption, GhostStyle, PanelGeometry, XLabels};
use crate::facet::panel::{union_embedded_label_ink, PanelInk, RowAxisSpec, ValueAxisAt};
use crate::geom::{EdgePad, Insets, Size};
use crate::title::{facet_title, ChartTitle, TitleMetrics};
use crate::knockout::placed_scope;
use crate::plot::seat::Seats;
use crate::plot::bars::{bars, ink as bar_ink, over_bars, painted_bar_layer, value_label_inks, CHROME_PX};
use crate::plot::cartesian::{canvas_hex, CAP_HEIGHT_EM, AuthoredAngle, caption, EndLabels, parts, Ink, Parts, marks_background, plan_panel, plot_body, x_axis_group, x_grid_reach, Env, Heading, Painted, PanelAt, Planned, PlotPlan, XPlanned};
use crate::plot::label::Align;
use crate::plot::time_axis::PlacedLabel;
use crate::plot::time_axis::TimeAxis;
use crate::plot::gradient_legend::GradientLegend;
use crate::plot::legend::{self, Legends};
use crate::plot::lines::{self, Metrics};
use crate::plot::points::{self, points};
use crate::plot::rules::{points_group, Rules};
use crate::plot::xray;
use crate::plot::tear::snap;
use crate::tier::WidthTier;
use crate::vega_bounds::Bounds;

/// The shared x axis of a faceted plot as the composer reads it: the plot's own value x axis, placed
/// again on each plot width the composer asks for.
pub struct PanelX<'a> {
    chart: &'a bound::Chart,
    plot: &'a bound::Plane,
    env: &'a Env<'a>,
    marks: Option<Metrics>,
    /// The panel this axis was planned beside: the composer paints each column's from its last row's.
    index: usize,
    height: f64,
    decision_width: f64,
    title_extent: (f64, f64),
    x_title_extent: (f64, f64),
    left_primary: bool,
    /// How far the value axis's labels hang past the plot's left and right ends (`HorizontalValueAxis::with_reach`):
    /// a centered label on a tick near either end. Zero for an axis whose first label sits inside the cell.
    reach: (f64, f64),
}

impl PanelX<'_> {
    fn plan(&self, width: f64) -> Result<(PlotPlan, Size), Diagnostic> {
        let size = Size { width, height: self.height };
        Ok((plan_panel(self.chart, PanelAt { index: self.index, size, stand_off: 0.0, marks: self.marks, decision_width: self.decision_width, title_extent: self.title_extent, x_title_extent: self.x_title_extent, left_primary: self.left_primary, row_title: self.plot.orient() == Orient::Horizontal }, self.env)?, size))
    }
}

impl FacetXAxis for PanelX<'_> {
    type Style = ();
    type Fonts = FontBook;

    /// A scatter's linear or a bar's band axis reaches none, nor a line's time axis; a line's number or text axis,
    /// how far its labels' ink hangs left of the plot (`LineXAxis::label_left_reach`); a scatter's
    /// time axis, how far its first label's ink hangs left of the plot (`TemporalXAxis::label_left_reach`); a
    /// horizontal bar's value axis, both ends' (`HorizontalValueAxis`).
    fn label_left_reach(&self, plot_w: f64, _fonts: &FontBook) -> Result<f64, String> {
        match &self.plan(plot_w).map_err(|e| e.to_string())?.0.x {
            XPlanned::Time(time) if self.marks.is_none() => Ok(time.placement.labels.iter().filter(|label| label.visible).map(|label| -label.ink.x1).fold(0.0, f64::max)),
            // A line's number or text axis centers its first label on the plot's left edge: its half width hangs past it.
            XPlanned::Value(planned) if matches!(self.plot.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_) | Mark::Areas(_))) => Ok(planned.placement.rungs.iter().filter(|rung| rung.visible && !rung.text.is_empty()).map(|rung| -rung.ink.x1).fold(0.0, f64::max)),
            XPlanned::Value(_) | XPlanned::Time(_) => Ok(self.reach.0),
        }
    }

    fn label_right_reach(&self) -> f64 {
        self.reach.1
    }

    /// A turned label column hangs from its anchor, which the composer's reading of the painted footer leaves out:
    /// its ink's bottom edge below the plot (`BandXAxis::rotated_footer_reach`, `LineXAxis`'s `rotated_reach`).
    fn rotated_footer_reach(&self, plot_w: f64, _fonts: &FontBook) -> Result<Option<f64>, String> {
        let (plan, size) = self.plan(plot_w).map_err(|e| e.to_string())?;
        let reaches: Vec<f64> = match &plan.x {
            XPlanned::Value(planned) if planned.angle != 0.0 => planned.placement.rungs.iter().filter(|rung| !rung.text.is_empty()).map(|rung| rung.space.y2 - size.height).collect(),
            // A date axis's ink is measured below the axis line (`PlacedLabel`), which hangs `top_offset` below the plot; the
            // composer reads the reach from the plot (`ink.y2 - ph`, or `-ink.y1` over a top
            // axis), whose axis hangs by the same `PanelXAxis::top_offset`.
            XPlanned::Time(planned) => planned
                .placement
                .labels
                .iter()
                .filter(|label| label.visible && label.angle != 0.0)
                .map(|label| if planned.above { TimeAxis::rise(label, planned.labels.size) } else { label.ink.y2 } + self.top_offset())
                .collect(),
            XPlanned::Value(_) => Vec::new(),
        };
        Ok(reaches.into_iter().reduce(f64::max))
    }

    /// A linear axis keeps Vega's crisp half pixel off the plot; a band axis hangs from the plot itself, as a
    /// horizontal bar's value axis does.
    fn top_offset(&self) -> f64 {
        if matches!(self.plot.x().kind, ScaleKind::Band(_)) || self.plot.orient() == Orient::Horizontal {
            0.0
        } else {
            1.0
        }
    }

    /// The axis drawn as a single plot draws it, its plot origin at `(plot_left, plot_bottom)` less
    /// the plot's height.
    fn nodes(&self, style: &(), plot_left: f64, plot_w: f64, edge: (f64, f64), fonts: &FontBook) -> Result<Vec<Node>, String> {
        self.nodes_flushed((false, false), style, plot_left, plot_w, edge, fonts)
    }

    /// Only a date axis's flat labels hang centered on a plot's edge and can turn inward.
    fn end_labels(&self, plot_w: f64) -> Result<Option<EdgeLabels>, String> {
        let (plan, _) = self.plan(plot_w).map_err(|e| e.to_string())?;
        let XPlanned::Time(planned) = &plan.x else { return Ok(None) };
        let Some(labels) = &self.plot.axis_styles().x.labels else { return Ok(None) };
        let shown: Vec<_> = planned.placement.labels.iter().filter(|label| label.visible && label.angle == 0.0).collect();
        let (Some(first), Some(last)) = (shown.first(), shown.last()) else { return Ok(None) };
        let starts = |label: &PlacedLabel, width: f64| match label.align {
            Align::Left => label.x,
            Align::Center => label.x - width / 2.0,
            Align::Right => label.x - width,
        };
        // The least distance, row by row, from an edge label turned inward to its neighbor.
        let room = |edge: &PlacedLabel, next: Option<&&PlacedLabel>, ahead: bool| {
            next.map_or(f64::INFINITY, |next| {
                edge.rows.iter().zip(&next.rows).map(|(&own, &other)| if ahead { starts(next, other) - (edge.x + own) } else { edge.x - own - (starts(next, other) + other) }).fold(f64::INFINITY, f64::min)
            })
        };
        Ok(Some(EdgeLabels {
            first: EdgeLabel { hang: first.rows.iter().map(|&width| -starts(first, width)).collect(), room: room(first, shown.get(1), true) },
            last: EdgeLabel { hang: last.rows.iter().map(|&width| starts(last, width) + width - plot_w).collect(), room: room(last, shown.iter().rev().nth(1), false) },
            min_gap: labels.min_gap,
        }))
    }

    fn nodes_flushed(&self, flush: (bool, bool), _style: &(), plot_left: f64, plot_w: f64, (plot_bottom, floor_y): (f64, f64), fonts: &FontBook) -> Result<Vec<Node>, String> {
        // A top axis hangs from the plot's top edge less its own offset, which the composer passes as the edge; the floor is the plot's.
        let origin = if self.plot.axis_styles().x.side == Edge::Top { plot_bottom } else { plot_bottom - self.height };
        let draw = || -> Result<Option<Node>, Diagnostic> {
            let (mut plan, size) = self.plan(plot_w)?;
            if let XPlanned::Time(planned) = &mut plan.x {
                for label in planned.placement.labels.iter_mut().filter(|label| label.visible && label.angle == 0.0) {
                    if flush.0 && label.ink.x1 < 0.0 {
                        label.align = Align::Left;
                    } else if flush.1 && label.ink.x2 > plot_w {
                        label.align = Align::Right;
                    }
                }
            }
            x_axis_group(fonts, &plan, (self.height, floor_y - origin), &Rules::of_panel(self.plot, self.index, size)?)
        };
        Ok(draw().map_err(|e| e.to_string())?.into_iter().map(|axis| axis.translate(plot_left, origin)).collect())
    }
}

/// The mirror's ghost layer of a line, area or point panel: an invisible rule from each datum to the plot's floor, in its
/// series' color under a color channel, else the value labels' ink `ink` (`scatter/layout.rs`: `ghost_points`), then the
/// ghost points a shape channel draws. A plot alone paints it as each panel of a facet does.
pub(crate) fn mirror_ghosts(plot: &bound::Plane, (panel, layer, datums): (usize, &bind::bound::MarkLayer, &[bound::Datum]), marks: Option<Metrics>, size: Size, ink: &str) -> Result<Vec<Node>, Diagnostic> {
    let places: Vec<(f64, f64, String, usize)> = match marks {
        Some(metrics) => lines::datum_places(plot, panel, metrics, size)?,
        None => datums.iter().zip(&points::reaches(plot, Some(panel), size)?).map(|(datum, &(x, y, _))| (x, y, datum.tooltip.text(), datum.series)).collect(),
    };
    let stroke_of = |series: usize| {
        let series = &plot.series()[series];
        let fill = series.paint.rgba();
        match series.key {
            bound::SeriesKey::Value(_) => dbt_charts_color::rgb01_to_hex(fill.0, fill.1, fill.2),
            _ => ink.to_string(),
        }
    };
    let rules = places
        .iter()
        .map(|(x, y, aria, series)| ghost_rule(&GhostRule { aria: Some(aria), x: *x, y: *y, stroke: &stroke_of(*series) }, GhostRun::Down(size.height)))
        .collect::<Result<Vec<_>, String>>()
        .map_err(diag::err_internal)?;
    let mut nodes = vec![ghost_layer(rules).map_err(diag::err_internal)?];
    nodes.extend(points::ghost_symbols(plot, layer, datums, size)?);
    Ok(nodes)
}

/// The bar band's x axis (planned as a value axis) that a faceted bar's plan placed.
fn value_x(plan: &PlotPlan) -> Result<&Planned, Diagnostic> {
    match &plan.x {
        XPlanned::Value(planned) => Ok(planned),
        XPlanned::Time(_) => Err(diag::err_internal("a faceted plot's x axis is a value axis")),
    }
}

/// The ink of a panel's own x axis in its cell, `left` from the cell's origin: each shown label's box, a crisp half
/// pixel wider, and its title's (`vertical.rs`: `axis_ink`).
pub(crate) fn cell_axis_ink(planned: &Planned, left: f64) -> Bounds {
    let mut ink = Bounds::empty_new();
    // A band axis's labels sit inside the axis group's crisp half pixel; a value axis's do not.
    let crisp = if planned.exact_x { 0.5 } else { 0.0 };
    for rung in planned.placement.rungs.iter().filter(|rung| rung.visible && !rung.text.is_empty()) {
        ink.union(&Bounds::new(rung.ink.x1 - crisp, rung.space.y1, rung.ink.x2 + crisp, rung.space.y2));
    }
    // The title's reach runs from the plot's top to its own height below the labels (`title_reach`).
    if let (Some(title), Some(face)) = (&planned.placement.title, &planned.title) {
        let bottom = title.ink.y1 + face.size + crate::title::dy_quirk(face.size);
        ink.union(&Bounds::new(title.ink.x1, 0.0, title.ink.x2, bottom));
    }
    ink.translate(left, 0.0);
    ink
}

/// A facet key as the composer's partition reads it: the wire value it was decoded from.
fn key_value(key: &Key) -> Result<Value, Diagnostic> {
    Ok(match key {
        Key::Null => Value::Null,
        Key::Bool(b) => Value::Bool(*b),
        Key::Int(i) => Value::from(*i),
        Key::Num { text, .. } => serde_json::from_str(text).map_err(|e| diag::err_internal(format!("a numeric facet key {text:?}: {e}")))?,
        Key::Text(text) | Key::Date { text, .. } => Value::String(text.clone()),
    })
}

/// The composer's partition of `grid`: an axis per faceted track (rows first), named by its role, and
/// a key per drawn panel in cell order. The panels carry no rows: the composer reads only their keys.
pub(crate) fn partition(grid: &Grid) -> Result<(Vec<PartitionAxis>, Vec<Panel>), Diagnostic> {
    let tracks: Vec<(&str, &[Key])> = [("rows", grid.rows()), ("columns", grid.cols())].into_iter().filter_map(|(name, keys)| keys.map(|keys| (name, keys))).collect();
    let values: Vec<Vec<Value>> = tracks.iter().map(|(_, keys)| keys.iter().map(key_value).collect()).collect::<Result<_, _>>()?;
    let axes = tracks.iter().zip(&values).map(|((name, _), values)| PartitionAxis { field: (*name).to_string(), values: values.iter().map(canonical_key).collect() }).collect();
    let cols = grid.cols().map_or(1, <[Key]>::len);
    let panels = grid
        .cells()
        .iter()
        .enumerate()
        .filter(|(_, cell)| cell.is_some())
        .map(|(at, _)| {
            let (row, col) = (at / cols, at % cols);
            let mut key = Vec::new();
            let mut axis = values.iter();
            if grid.rows().is_some() {
                key.push(axis.next().expect("a rows track")[row].clone());
            }
            if grid.cols().is_some() {
                key.push(axis.next().expect("a columns track")[col].clone());
            }
            Panel { key, rows: Vec::new() }
        })
        .collect();
    Ok((axes, panels))
}

/// A gridline as the composer's ghost and row axis copy it; a hidden grid draws none.
pub(crate) fn grid_style(line: Option<&Line>) -> AxisGrid {
    AxisGrid {
        visible: Some(line.is_some()),
        opacity: line.map(|line| line.opacity),
        dash: line.and_then(|line| line.dash.clone()),
        width: line.map(|line| line.width),
        color: line.map(|line| line.color.clone()),
        threshold: None,
        torn_baseline: None,
    }
}

/// Tick marks as the composer's ghost and row axis copy them; hidden ticks draw none.
pub(crate) fn ticks_style(ticks: Option<&bound::Ticks>) -> AxisTicks {
    AxisTicks {
        visible: Some(ticks.is_some()),
        color: ticks.map(|ticks| ticks.line.color.clone()),
        width: ticks.map(|ticks| ticks.line.width),
        length: ticks.map(|ticks| ticks.length),
        count: None,
        step: None,
        time_unit: None,
        offset: None,
    }
}

/// The width the card's budget gives each panel (`multiples.rs::panel_width`), which sizes a line's marks
/// and the composer's first pass. A card the facet chrome leaves no width sizes its panels by the theme's default view
/// width for the x scale, as Vega-Lite does when the spec leaves `width` out (`view_width`).
pub(crate) fn budgeted_width(card: f64, grid: &Grid, extra_axis_px: f64) -> Result<f64, Diagnostic> {
    let width = facet_panel_width(card, grid.cols().map_or(1, <[Key]>::len), grid.mirror(), extra_axis_px);
    if width > 0.0 {
        return Ok(width);
    }
    let view = grid.view();
    view.width.ok_or_else(|| diag::err_internal(format!("a card with no width needs board_style.{}", view.key)))
}

/// What every panel of a faceted plot shares.
struct Facet<'a> {
    /// The chart's one pattern plan, which every panel's bars take their tiles from and whose tiles the composite defines once.
    patterns: crate::pattern::PatternPlan,
    chart: &'a bound::Chart,
    plot: &'a bound::Plane,
    env: &'a Env<'a>,
    /// A line's marks, sized once by the budget's panel width.
    marks: Option<Metrics>,
    /// The marks of each line layer past the base, in order: over a line's x the base's inset and the layer's own
    /// stroke and points, over bars none.
    layer_marks: Vec<Option<Metrics>>,
    cols: usize,
    /// Every panel paints and folds its own value axis ([`bound::Plane::panels_own_scales`]).
    independent: bool,
    /// The grid's leading empty cells (`empty_leading_cells`), which shift which panel ends a row.
    missing: usize,
    /// The value axis is mirrored on the grid's left edge: each panel carries the ghost's paint and the
    /// invisible rule layer the mirror adds over its marks.
    mirror: bool,
    /// What the ghost says in place of the primary's labels.
    relabel: Option<&'a bind::bound::MirrorRelabel>,
    /// The chart's canvas color and id stem, which a bar's knockout and a line's halo are cut with.
    canvas: &'a str,
    scope: &'a str,
    /// What `PanelAt::decision_width` is for every panel.
    decision_width: f64,
    /// What `PanelAt::title_extent` is for every panel.
    title_extent: (f64, f64),
    /// What `PanelAt::x_title_extent` is for every panel.
    x_title_extent: (f64, f64),
    left_primary: bool,
    /// A line palette's slots (`line_slots`), chosen once before any pass over every panel's lines: every pass and the legend read them,
    /// so a series draws the same style in each panel and in the legend.
    line_slots: Vec<Vec<usize>>,
    /// A scatter's left value axis, which the composer's row header paints from the panels' labels.
    row_left: bool,
    /// A horizontal bar's panels each hold their own categories, so each draws its category axis in its cell.
    cell_categories: bool,
    /// The categories stand in cells because each panel holds its own (`x_narrowed`), not because the axis is on the right.
    categories_narrowed: bool,
}

impl<'a> Facet<'a> {
    /// A left axis with no mirror, or one the row header paints: the composer paints it alone, and a panel draws and
    /// reserves no axis of its own.
    fn ghost_only(&self) -> bool {
        (self.left_primary && !self.mirror) || self.row_left
    }

    /// The line and dot layers past the base, painted over panel `index`'s base marks, their labels clear of `ahead` (the bars' marks
    /// and values, once the bars have placed them).
    fn over(&self, index: usize, size: Size, painted: &mut Vec<Node>, ahead: &Seats) -> Result<(), Diagnostic> {
        let env = (self.env.book, self.env.chart_id);
        // The first panel defines the plot clip the other panels' clipped bar layers name.
        let (mut undercoat, mut bar_layers, mut clip_defined) = (Vec::new(), 0, index > 0);
        // A clipped line or area layer defines the clip in every panel that holds one (`line/layout.rs`: each panel's own cut).
        let mut layer_clip_defined = false;
        for (at, metrics) in self.layer_marks.iter().enumerate() {
            let ground = (self.canvas, painted.as_slice(), ahead);
            let layer = match (&self.plot.layers()[at + 1].mark, self.marks) {
                (Mark::Dots(_), _) => points::layer_dots(self.plot, (at + 1, index), size, lines::layer_pad_of(self.plot, self.marks)?, env, ground, None)?,
                (Mark::BarLayer(mark), Some(base)) => {
                    bar_layers += 1;
                    let (nodes, crowded) = painted_bar_layer(self.plot, (at + 1, bar_layers - 1, index), (&self.plot.layers()[at + 1], mark), size, (self.canvas, self.scope), Some(base.pad), &mut clip_defined, (&mut undercoat, painted.as_slice(), ahead), env)?;
                    crowded.into_iter().for_each(diagnostic::warn);
                    nodes
                }
                _ => lines::layer_lines(self.plot, (at + 1, index), *metrics, size, Some((self.scope, &mut layer_clip_defined)), env, ground, &self.line_slots)?,
            };
            painted.extend(layer);
        }
        painted.splice(0..0, undercoat);
        Ok(())
    }

    /// Panel `index` on a plot of `size`, its value axis standing `stand_off` farther off the plot, its plot
    /// at least `left_overhang` from its canvas's left edge.
    fn panel(&self, context: &Context, index: usize, size: Size, stand_off: f64, left_overhang: f64) -> Result<PanelGeometry<PanelX<'a>>, Diagnostic> {
        let layer = &self.plot.layers()[0];
        // A line facet's independent panels embed their axis at the plot edge: the line layout
        // ignores the row-footer overhang there.
        let stand_off = if self.independent && matches!(layer.mark, Mark::Lines(_)) { 0.0 } else { stand_off };
        let datums = layer.panels.get(index).ok_or_else(|| diag::err_internal(format!("no facet panel {index}")))?;
        if self.plot.orient() == Orient::Horizontal {
            return self.horizontal_panel(context, index, size, left_overhang, datums);
        }
        // The whole chart's categories and series are judged over the naive panel width
        // (`decision_width`), once: the
        // shared x domain holds every category, where a panel's own band may hold fewer.
        if index == 0 && layer.mark == Mark::Bars {
            if let (Some(style), ScaleKind::Band(domain)) = (&self.plot.mark_style().bars, &self.plot.x().kind) {
                let series = if style.column_steps.is_some() && self.plot.layers().len() == 1 { style.groups.unwrap_or(self.plot.series().len()) } else { 1 };
                crate::plot::continuous_bars::band_too_narrow(self.env.chart_id, self.decision_width, domain.keys().len(), series).into_iter().for_each(diagnostic::warn);
            }
        }
        let mut plan = plan_panel(self.chart, PanelAt { index, size, stand_off, marks: self.marks, decision_width: self.decision_width, title_extent: self.title_extent, x_title_extent: self.x_title_extent, left_primary: self.left_primary, row_title: false }, self.env)?;
        crate::observed::panel_axes(self.env.chart_id, index, plan.axes.clone());
        // Only the last column of a row paints the shared value axis; the rules of a panel that paints none keep inside it, as above-gridline labels
        // run the rules of the painting panel out under them alone.
        let paints = !self.ghost_only() && (self.independent || (self.missing + index) % self.cols == self.cols - 1);
        plan.y.labels_above &= paints;
        let reaches = points::reaches(self.plot, Some(index), size)?;
        let y_labels = &plan.y.labels;
        // A narrowed panel draws its own x axis in its cell (`cell_x_axis`).
        let narrowed = self.plot.panels_narrow_x();
        let (mut body, y_at, _, _, _, _, _) = plot_body(
            self.env.book,
            self.plot,
            &plan,
            index,
            |plot, size, _off| {
                if layer.mark == Mark::Bars {
                    let over = |painted: &mut Painted| over_bars(plot, index, painted, &Seats::default(), size, (self.canvas, self.scope), (self.env.book, self.env.chart_id));
                    let (mut painted, ahead) = bars(plot, 0, index, layer, datums, (size, size, (0.0, 0.0)), (self.canvas, self.scope, self.mirror.then_some(y_labels.color.as_str())), self.env.book, self.env.chart_id, &self.patterns, false, None, &over)?;
                    over_bars(plot, index, &mut painted, &ahead, size, (self.canvas, self.scope), (self.env.book, self.env.chart_id))?;
                    crate::plot::annotation::over_bars(plot, index, size, plan.ink, (self.env.book, self.env.chart_id, self.canvas, self.scope), &mut painted)?;
                    return Ok(painted);
                }
                let mut painted = match self.marks {
                    Some(metrics) => {
                        lines::lines(plot, index, metrics, self.env.chart_id, (self.canvas, self.scope), self.env.book, size, crate::plot::annotation::Reach::default(), &mut false, &self.line_slots)?
                    }
                    None => {
                        let late = points::late_labels(plot, index, size, (self.env.book, self.env.chart_id))?;
                        Painted { marks: points(plot, (0, index), layer, datums, size, &points_group(plot), self.canvas)?, y_first: false, rules_at: 0, nested_rules: Vec::new(), labels: Vec::new(), late, names: None, early_ends: None, diagnostics: Vec::new(), foreground: Vec::new(), defs: None, line_slots: Vec::new() }
                    }
                };
                // The rules lie over every layer's marks, as a single plot's do.
                if !self.layer_marks.is_empty() {
                    self.over(index, size, &mut painted.marks, &Seats::default())?;
                    painted.rules_at = painted.marks.len();
                }
                // The mirror's ghost layer: an invisible rule from each point to the plot's floor, in its series' color
                // under a color channel, else the value labels' ink (`scatter/layout.rs`: `ghost_points`).
                if self.mirror {
                    let ghosts = mirror_ghosts(plot, (index, layer, datums), self.marks, size, &y_labels.color)?;
                    // A point panel's ghost layer is a mark set ahead of the axes, a line's or area's a foreground one over them.
                    if self.marks.is_none() { painted.marks.extend(ghosts) } else { painted.foreground.extend(ghosts) }
                }
                if self.marks.is_none() {
                    crate::plot::annotation::over_points(plot, index, size, crate::plot::annotation::Reach::default(), (self.env.book, self.env.chart_id, self.canvas, self.scope), &mut painted)?;
                }
                Ok(painted)
            },
            false,
            None,
        )?;
        // A narrowed panel's own x axis follows its marks and ghost layer.
        if narrowed {
            body.extend(x_axis_group(self.env.book, &plan, (size.height, size.height), &Rules::of_panel(self.plot, index, size)?)?);
        }
        // Every panel draws the x-ray's gridlines under its marks; the panels share one scale, printed by the panel that paints the value axis.
        let (under, over) = crate::plot::cartesian::xray_layers(self.plot, crate::plot::cartesian::xray_scale(self.plot, &plan, &mut body, self.env.book, paints)?);
        // The y axis's index moves past gridlines laid ahead of it.
        let y_at = match crate::plot::cartesian::lay_under_marks(&mut body, under) {
            Some(at) if at <= y_at => y_at + 1,
            _ => y_at,
        };
        body.extend(over);
        let (left_marks, right_marks) = match self.marks {
            Some(metrics) => lines::edge_overhang(self.plot, index, metrics, size)?,
            None => points::edge_overhang(self.plot, Some(index), size)?,
        };
        // The value labels' ink, at the spots they prefer: each label of a point mark and each layer's. A label standing past the
        // plot's left or right edge widens the cell's margins (`pad_plot`), like any mark.
        let label_inks = match self.marks {
            Some(metrics) => lines::label_inks(self.plot, index, metrics, size, (self.env.book, self.env.chart_id))?,
            None => points::label_inks(self.plot, index, size, (self.env.book, self.env.chart_id))?,
        };
        // A line's labels fold into the left margin of a rows facet's cell; a point layer's stand past the plot into the composite instead (`scatter/layout.rs`).
        let (left_marks, right_marks) = if self.marks.is_some() && self.cols == 1 {
            (label_inks.iter().map(|label| -label.x1).fold(left_marks, f64::max), right_marks)
        } else {
            (left_marks, right_marks)
        };
        // A layer's captions are no cell ink, but they size the plot's margins: a panel is fitted
        // over the layer's rows of the
        // whole chart, each caption at the place this panel's own scale gives its value, and the
        // composer sees none.
        let panels = match self.plot.panels() {
            bound::Panels::Grid(grid) => grid.panel_count(),
            bound::Panels::Single => 1,
        };
        let mut layer_inks = Vec::new();
        for rows in 0..panels {
            layer_inks.extend(lines::layer_label_inks_on(self.plot, (rows, index), self.marks, size, self.env.book)?);
        }
        let (left_marks, right_marks) = layer_inks.iter().fold((left_marks, right_marks), |(left, right), ink| (left.max(-ink.x1), right.max(ink.x2 - size.width)));
        let y = &plan.y.placement;
        let shown: Vec<&crate::plot::value_axis::PlacedRung> = y.rungs.iter().filter(|rung| rung.visible && !rung.text.is_empty()).collect();
        // The fit's ink (`pad_plot`): the plot, the value axis's gutter, its labels (a label past the
        // row's top or bottom edge is the composite's `row_footer`'s, not the cell's), the points and the
        // baseline rules' strokes.
        let rules = Rules::of_panel(self.plot, index, size)?;
        let rule_reach = rules.ink(size);
        // An independent scale's left axis stands in its cell: its gutter is cell ink left of the plot.
        let own_left = if self.independent && self.plot.axis_styles().y[0].side == Edge::Left { y.gutter.left } else { 0.0 };
        // Its labels reach left past a plot narrower than they are wide, which is cell ink too (the fit unions each visible label's ink).
        let own_left = if self.independent { shown.iter().map(|rung| -rung.ink.x1).fold(own_left, f64::max) } else { own_left };
        let raw_left = left_marks.max(rule_reach.left).max(own_left).max(0.0);
        // A value label standing at the plot's right edge, wider than the axis's widest tick label, stands a right axis out by the
        // difference (the gutter reads the labels beside the axis).
        let widest_tick = shown.iter().map(|rung| rung.ink.x2 - rung.ink.x1).fold(0.0, f64::max);
        let label_extra = if self.marks.is_some() && self.cols == 1 && self.plot.axis_styles().y[0].side == Edge::Right { label_inks.iter().filter(|label| label.x2 > size.width).map(|label| label.x2 - label.x1 - widest_tick).fold(0.0, f64::max) } else { 0.0 };
        let right_marks = right_marks.max(label_extra);
        // A bar's annotation text past the plot's right edge widens the panel's right margin as it does a single chart's (`pad_plot`).
        let text_right = if layer.mark == Mark::Bars { crate::plot::annotation::text_reach(self.plot, index, size, plan.ink, (self.env.book, self.env.chart_id, self.canvas))?.0.right } else { 0.0 };
        let raw_right = if self.ghost_only() { right_marks.max(rule_reach.right) } else { y.gutter.right.max(right_marks).max(rule_reach.right) }.max(text_right);
        let left_margin = raw_left.ceil().max(left_overhang);
        let right = raw_right.ceil();
        let top_overhang = shown.iter().map(|rung| rung.space.y1).fold(0.0_f64, f64::min);
        let (width, height) = (size.width, size.height);
        let mut ink = Bounds::new(left_margin, 0.0, left_margin + width, height);
        if let Some(Some(reach)) = self.marks.map(|metrics| lines::lone_edge_ink(self.plot, metrics)) {
            ink.union(&Bounds::new(left_margin - reach, 0.0, left_margin + width + reach, height));
        }
        for &(x, y, reach) in &reaches {
            let (px, py) = (left_margin + x, y);
            ink.union(&Bounds::new(px, py, px, py).expand(reach));
        }
        // A bar's cell holds its horizontal rules (`vertical.rs`: the zero and 100% rules, grown by their strokes) and
        // its outlined rects, whose reach on its neighbors is counted here alone.
        if layer.mark == Mark::Bars {
            for (at, stroke) in rules.horizontal_in_cell(height) {
                ink.union(&Bounds::new(left_margin, at, left_margin + width, at).expand(stroke));
            }
            if let Some(mut rects) = bar_ink(self.plot, layer, index, datums, size)? {
                rects.translate(left_margin, 0.0);
                ink.union(&rects);
            }
            // A facet cell's bounds carry its value labels' ink; the grid lays rows out around it.
            for (_, label) in value_label_inks(self.plot, index, size, size, self.env.book)? {
                ink.union(&Bounds::new(left_margin + label.x1, label.y1, left_margin + label.x2, label.y2));
            }
        }
        if narrowed {
            ink.union(&cell_axis_ink(value_x(&plan)?, left_margin));
        }
        // An independent scale embeds the value axis in the cell: its labels' ink past the plot is cell ink.
        if self.independent {
            let above = self.plot.axis_styles().y[0].labels_above;
            for rung in &shown {
                // A label above its gridline is cell ink as the composer measures it: a bottom-baselined text at its tick, the lift unread.
                match above {
                    true => union_embedded_label_ink(&mut ink, rung.y, plan.y.labels.size, "bottom", (left_margin, 0.0, left_margin + width, height)),
                    false => union_embedded_label_ink(&mut ink, rung.y, plan.y.labels.size, "middle", (left_margin, 0.0, left_margin + width, height)),
                }
            }
        }
        // So are the x-ray's numbers, which stand where the axis would. A shared scale's are reserved once, past the grid.
        let mut scale = xray_labels(&body);
        let scale_reach = scale.map_or(0.0, |scale| scale.x2 - width);
        if let Some(scale) = scale.as_mut().filter(|_| self.independent || self.cols == 1) {
            scale.translate(left_margin, 0.0);
            ink.union(scale);
        }
        // So are a vertical rule's strokes (`ax_x.grid.threshold`), whatever the cell's other ink.
        for (at, stroke) in rules.vertical() {
            let rx = left_margin + at;
            ink.union(&Bounds::new(rx, 0.0, rx, height).expand(stroke));
        }
        // So are a horizontal rule's, grown by the full stroke on every side (`Bounds.expand`): one on the plot's floor
        // reaches below it.
        // Only a line's cell counts them; a scatter's has x-threshold rules alone (`scatter/layout.rs`).
        if self.marks.is_some() {
            for (at, stroke) in rules.horizontal_in_cell(height) {
                ink.union(&Bounds::new(left_margin, at, left_margin + width, at).expand(stroke));
            }
        }
        // A point panel's annotation text reaches past its plot as a line's does.
        if self.marks.is_none() && layer.mark != Mark::Bars {
            let (text, ..) = crate::plot::annotation::text_reach(self.plot, index, size, crate::plot::annotation::Reach::default(), (self.env.book, self.env.chart_id, self.canvas))?;
            ink.union(&Bounds::new(left_margin - text.left, -text.top, left_margin + width + text.right, height + text.bottom));
        }
        // A line's own extent and its marks' reach.
        if let Some(metrics) = self.marks {
            if let Some(span) = lines::ink_box(self.plot, (0, index), metrics, size)? {
                ink.union(&Bounds::new(left_margin + span.x1, span.y1, left_margin + span.x2, span.y2));
            }
            // A facet's layers draw this panel's own rows: their marks are cell ink too (`line/layout.rs`: the overlays' union).
            for (at, layer_metrics) in self.layer_marks.iter().enumerate() {
                // A dot layer sits on the base's x (its own metrics are none), a line layer on its own density.
                let Some(layer_metrics) = layer_metrics.or(Some(metrics)).filter(|_| self.plot.layers()[at + 1].sliced && !matches!(self.plot.layers()[at + 1].mark, Mark::BarLayer(_))) else { continue };
                if let Some(span) = lines::ink_box(self.plot, (at + 1, index), layer_metrics, size)? {
                    ink.union(&Bounds::new(left_margin + span.x1, span.y1, left_margin + span.x2, span.y2));
                }
            }
            let text = lines::annotation_ink(self.plot, index, metrics, size, crate::plot::annotation::Reach::default(), (self.env.book, self.env.chart_id, self.canvas))?.0;
            ink.union(&Bounds::new(left_margin - text.left, -text.top, left_margin + width + text.right, height + text.bottom));
        }
        for label in label_inks {
            ink.union(&Bounds::new(left_margin + label.x1, label.y1, left_margin + label.x2, label.y2));
        }
        let captions_top = layer_inks.iter().map(|label| label.y1).fold(f64::INFINITY, f64::min);
        // The cell's x gridlines run to the axis's offset below the plot (`bboxFull` counts a cell's
        // axis-grid child), whatever their stroke.
        if let Some((stops, offset)) = x_grid_reach(&plan) {
            for stop in stops {
                let gx = left_margin + stop;
                let (y1, y2) = if self.plot.axis_styles().x.side == Edge::Top { (-offset, height) } else { (0.0, height + offset) };
                ink.union(&Bounds::new(gx, y1, gx, y2));
            }
        }
        // Only the last column of a row paints the shared value axis; a single column folds its gutter into
        // the row's ink. An independent scale does both for every panel.
        if self.independent || (self.cols == 1 && !self.row_left) {
            ink.union(&Bounds::new(0.0, 0.0, left_margin + width + stand_off + right, height));
        }
        // The plot stands below the cell's ink above it (`pad_plot`'s `ceil(-b.y1)`): a mark at the domain's top reaches past it.
        // A bar's annotation text above the plot lifts it as it lifts a single chart's (`pad_plot`'s margin), but is no ink of the cell:
        // the composer sizes the plot as if it held none, and the text overruns into the row's gap (`vertical.rs`: `PanelGeometry.ink`).
        let text_top = if layer.mark == Mark::Bars { crate::plot::annotation::text_reach(self.plot, index, size, plan.ink, (self.env.book, self.env.chart_id, self.canvas))?.0.top } else { 0.0 };
        let top = (-ink.y1.min(captions_top)).max(text_top).max(0.0).ceil();
        ink.translate(0.0, top);
        let label_shift = measure::baseline_shift("middle", plan.y.labels.size) + 0.5 + top;
        // Labels above their gridlines stand a fixed gap over their rule's pixel row, which the composer's ghost gridlines recover from `val_ticks`.
        let grid_width = self.plot.axis_styles().y[0].grid.as_ref().map_or(0.0, |grid| grid.width);
        let label_ys: Vec<f64> = if self.plot.axis_styles().y[0].labels_above {
            shown.iter().map(|rung| crate::chrome::axis_ticks::above_label_y(&[], top + snap(rung.y), grid_width, plan.y.labels.size)).collect()
        } else {
            shown.iter().map(|rung| rung.y + label_shift).collect()
        };
        // The labels' anchor past the plot, without the stand-off the axis was placed with.
        let point_off = if matches!(self.plot.y()[0].kind, ScaleKind::Point { .. }) { 0.0 } else { points::stand_off(self.plot, Some(index), size)? };
        let tick_len = self.plot.axis_styles().y[0].ticks.as_ref().map_or(0.0, |ticks| ticks.length);
        // A left axis stands its labels off the plot's left edge, where a right one stands them off its right.
        let label_off = shown.first().map_or(0.0, |rung| if self.row_left { -rung.x } else { rung.x - width - stand_off - point_off });
        let value_title_w = y.title.as_ref().filter(|_| paints).map_or(0.0, |title| title.ink.y2 - title.ink.y1);
        let plot_group = |children: Vec<Node>| Node::group(Role::Chrome, Attrs::new(), children).translate(left_margin, top);
        let (content, value_axis) = if paints {
            let cuts = PanelInk::new(&[], plot_group, &body, &[], Some(ValueAxisAt::Plot(y_at..y_at + 1)));
            (cuts.content.clone(), Some(cuts.value_axis((left_margin, top))))
        } else {
            body.remove(y_at);
            (PanelInk::new(&[], plot_group, &body, &[], None).content, None)
        };
        // The ghost paints the primary's labels as drawn; it draws no title (`mirror_axis.py`).
        let mirror_style = (self.mirror || self.left_primary || self.row_left).then(|| -> Result<GhostStyle, Diagnostic> {
            let ladder: Vec<f64> = plan.y.placement.rungs.iter().map(|rung| rung.value).collect();
            // A left primary's ghost repeats the plain labels ([`Mirror::Swapped`]), as does the one across from a row's left axis.
            let labels = self.relabel.filter(|_| self.mirror && !self.left_primary && !self.row_left).and_then(|relabel| relabel.format.as_ref()).map_or(EndLabels::Own, EndLabels::FacetRelabeled);
            let untitled = caption(context, "Y", None, &self.plot.y()[0], (labels, &ladder), None, false)?;
            Ok(GhostStyle {
                caption: Some(GhostCaption { titled: plan.y.caption.clone(), untitled }),
                val_font_size: y_labels.size,
                val_weight: y_labels.written.clone(),
                val_style: Some(y_labels.slant().to_string()),
                val_color: y_labels.color.clone(),
                val_family: y_labels.family().to_string(),
                val_features: y_labels.features().to_vec(),
            })
        });
        Ok(PanelGeometry {
            content,
            ink,
            axis_w_overhang: left_margin + right,
            left_mark_overhang: left_margin,
            plot_top: top,
            raw_right_reach: (raw_left - left_marks + right_marks).max(0.0),
            widest_val_tick_label_width: shown.iter().map(|rung| rung.ink.x2 - rung.ink.x1).fold(0.0, f64::max),
            val_gutter: label_off - tick_len,
            val_tick_size: tick_len,
            val_ticks: label_ys.iter().zip(&shown).map(|(&y, rung)| (y, rung.text.clone())).collect(),
            val_label_ys: label_ys,
            val_gaps: shown.iter().map(|rung| rung.gap).collect(),
            val_hover_only: shown.iter().enumerate().filter(|(_, rung)| plan.y.ends_at_rest && !xray::at_rest(rung.value)).map(|(at, _)| at).collect(),
            // A left primary's in-cell axis is the mirror, which wears the relabeling; the composer's left ghost repeats the plain labels.
            ghost_labels: match (&plan.y.placement.ghost, self.left_primary && self.relabel.is_some()) {
                (Some(ghost), true) => ghost.labels.iter().map(|label| label.text.clone()).collect(),
                _ => self.ghost_texts(context, &shown)?,
            },
            val_tick_marks: if tick_len > 0.0 && matches!(layer.mark, Mark::Bars | Mark::Points { .. }) { y.rungs.iter().map(|rung| top + snap(rung.y)).filter(|row| *row >= top - 1.0 && *row <= top + height + 1.0).collect() } else { Vec::new() },
            mirror_style: mirror_style.transpose()?,
            axis: PanelX { chart: self.chart, plot: self.plot, env: self.env, marks: self.marks, index, height, decision_width: self.decision_width, title_extent: self.title_extent, x_title_extent: self.x_title_extent, left_primary: self.left_primary, reach: (0.0, 0.0) },
            top_axis_overhang: (-top_overhang).max(0.0),
            value_title_w,
            scale_reach,
            legend: None,
            value_axis,
        })
    }

    /// The ghost's own label for each of the shown rungs (`mirror: { format, expr }`); none where it repeats the primary's.
    fn ghost_texts(&self, context: &Context, shown: &[&crate::plot::value_axis::PlacedRung]) -> Result<Vec<String>, Diagnostic> {
        let Some(relabel) = self.relabel.filter(|_| self.mirror) else { return Ok(Vec::new()) };
        shown
            .iter()
            .enumerate()
            .map(|(index, rung)| {
                let base = match &relabel.format {
                    Some(format) => format.paint_tick(&self.env.context.number_locale, rung.value)?,
                    None => rung.text.clone(),
                };
                match &relabel.expr {
                    Some(src) => crate::labels_expr::speak_value(context, "y", src, rung.value, &base, index, shown.len(), &crate::labels_expr::env()).map_err(crate::labels_expr::raised),
                    None => Ok(base),
                }
            })
            .collect()
    }

    /// Panel `index` of a horizontal bar on a plot of `size` (`horizontal.rs`: `render_horizontal_panel` under
    /// `HorizontalFacetOpts`): the bars and their rules in the cell, whose ink is the plot, the rules' strokes and
    /// the rects' reach along the measure. The category axis is the composer's `row_header` (its labels ride on
    /// `val_ticks`) and the value axis its shared footer ([`PanelX`]), so the cell draws neither.
    fn horizontal_panel(&self, context: &Context, index: usize, size: Size, left_overhang: f64, datums: &[bound::Datum]) -> Result<PanelGeometry<PanelX<'a>>, Diagnostic> {
        let plan = plan_panel(self.chart, PanelAt { index, size, stand_off: 0.0, marks: None, decision_width: self.decision_width, title_extent: self.title_extent, x_title_extent: self.x_title_extent, left_primary: false, row_title: !self.cell_categories }, self.env)?;
        let layer = &self.plot.layers()[0];
        let (mut body, y_at, _, _, _, _, _) = plot_body(
            self.env.book,
            self.plot,
            &plan,
            index,
            |plot, size, _off| {
                let over = |painted: &mut Painted| self.over(index, size, &mut painted.marks, &Seats::default());
                let (mut painted, ahead) = bars(plot, 0, index, layer, datums, (size, size, (0.0, 0.0)), (self.canvas, self.scope, None), self.env.book, self.env.chart_id, &self.patterns, false, None, &over)?;
                self.over(index, size, &mut painted.marks, &ahead)?;
                crate::plot::annotation::over_bars(plot, index, size, crate::plot::annotation::Reach::default(), (self.env.book, self.env.chart_id, self.canvas, self.scope), &mut painted)?;
                Ok(painted)
            },
            false,
            None,
        )?;
        // The composer's row header paints the categories' axis, unless each panel holds its own. A right axis is a copy only a row's
        // last column paints.
        let paints_categories = self.cell_categories && (self.categories_narrowed || (self.missing + index) % self.cols == self.cols - 1);
        // A rows-only facet folds the copy into its cell; a wider grid reserves it once, past the grid (`axis_w_overhang`).
        let folded_right = self.categories_narrowed || self.cols == 1;
        if paints_categories {
            body[y_at] = body[y_at].clone().translate(0.0, -0.5);
        } else {
            body.remove(y_at);
        }
        let (width, height) = (size.width, size.height);
        let rules = Rules::of_panel(self.plot, index, size)?;
        let mut ink = Bounds::new(0.0, 0.0, width, height);
        if paints_categories {
            ink.union(&Bounds::new(-plan.y.placement.gutter.left, 0.0, if folded_right { width + plan.y.placement.gutter.right } else { width }, height));
            if let Some(title) = plan.y.placement.title.as_ref().filter(|_| folded_right) {
                ink.union(&Bounds::new(title.ink.x1, title.ink.y1, title.ink.x2, title.ink.y2));
            }
        }
        // Independent scales: each cell draws its own value axis along its bottom, which is cell ink.
        if self.independent {
            body.extend(x_axis_group(self.env.book, &plan, (height, height), &rules)?);
            ink.union(&cell_axis_ink(value_x(&plan)?, 0.0));
        }
        // Every panel draws the x-ray's gridlines over its bars; the scale prints where each column's value axis stands, under its last row.
        let count = self.plot.layers()[0].panels.len();
        let scale = crate::plot::cartesian::xray_scale(self.plot, &plan, &mut body, self.env.book, self.independent || index + self.cols >= count)?;
        body.extend(scale);
        for (at, stroke) in rules.vertical() {
            ink.union(&Bounds::new(at, 0.0, at, height).expand(stroke));
        }
        if let Some(rects) = bar_ink(self.plot, layer, index, datums, size)? {
            ink.union(&rects);
        }
        for (_, label) in value_label_inks(self.plot, index, size, size, self.env.book)? {
            ink.union(&Bounds::new(label.x1, label.y1, label.x2, label.y2));
        }
        let (text, ..) = crate::plot::annotation::text_reach(self.plot, index, size, crate::plot::annotation::Reach::default(), (self.env.book, self.env.chart_id, self.canvas))?;
        ink.union(&Bounds::new(-text.left, -text.top, width + text.right, height + text.bottom));
        let (left, top) = ((-ink.x1).max(0.0).ceil().max(left_overhang), (-ink.y1).max(0.0).ceil());
        let plot_group = |children: Vec<Node>| Node::group(Role::Chrome, Attrs::new(), children).translate(left, top);
        let content = PanelInk::new(&[], plot_group, &body, &[], None).content;
        let labels = &plan.y.labels;
        // The row header paints in the panel canvas's frame, whose origin is the cell's top ink.
        // A name wrapped onto rows centers their ink on its band (`horizontal.rs`: `cat_paint`).
        let shift = |text: &str| match crate::text::line_count(text) {
            1 => measure::baseline_shift("middle", labels.size) + top,
            rows => CAP_HEIGHT_EM * labels.size / 2.0 - crate::text::line_height(labels.size) * (rows - 1) as f64 / 2.0 + top,
        };
        let rows: Vec<(f64, String)> = plan.y.placement.rungs.iter().map(|rung| (rung.y + shift(&rung.text), rung.text.clone())).collect();
        let untitled = caption(context, "Y", None, self.plot.x(), (EndLabels::Own, &[]), None, false)?;
        // The category axis' own title, where it has one, heads its description (`Y-axis titled 'Region' for a discrete scale`).
        // It names the text the composer draws: the title wrapped and cut in the facet's budget.
        let drawn = category_title(self.plot, self.env, self.title_extent)?.0;
        let titled = caption(context, "Y", Some(drawn.as_str()).filter(|title| !title.is_empty()), self.plot.x(), (EndLabels::Own, &[]), None, false)?;
        let (reach_left, reach_right) = value_label_reach(&plan, width)?;
        Ok(PanelGeometry {
            content,
            ink: Bounds::new(left + ink.x1, top + ink.y1, left + ink.x2, top + ink.y2),
            axis_w_overhang: left + if self.cell_categories && !folded_right { plan.y.placement.title.as_ref().map_or(plan.y.placement.gutter.right, |title| (title.ink.x2 - width).max(plan.y.placement.gutter.right)) } else { 0.0 },
            left_mark_overhang: left,
            plot_top: top,
            raw_right_reach: (ink.x2 - width).max(0.0),
            widest_val_tick_label_width: 0.0,
            val_gutter: 0.0,
            val_tick_size: 0.0,
            val_label_ys: rows.iter().map(|(y, _)| *y).collect(),
            val_gaps: vec![0.0; rows.len()],
            val_hover_only: Vec::new(),
            val_ticks: rows,
            val_tick_marks: Vec::new(),
            ghost_labels: Vec::new(),
            mirror_style: Some(GhostStyle {
                caption: Some(GhostCaption { titled, untitled }),
                val_font_size: labels.size,
                val_weight: labels.written.clone(),
                val_style: Some(labels.slant().to_string()),
                val_color: labels.color.clone(),
                val_family: labels.family().to_string(),
                val_features: labels.features().to_vec(),
            }),
            axis: PanelX { chart: self.chart, plot: self.plot, env: self.env, marks: None, index, height, decision_width: self.decision_width, title_extent: self.title_extent, x_title_extent: self.x_title_extent, left_primary: false, reach: (reach_left, reach_right) },
            top_axis_overhang: 0.0,
            value_title_w: 0.0,
            scale_reach: 0.0,
            legend: None,
            value_axis: None,
        })
    }

    /// Every panel at one plot size. Every cell's group origin is its plot origin, so the composite
    /// places one shared plot offset inside every panel canvas: the widest left ink any panel measures.
    fn panels(&self, context: &Context, width: f64, height: f64, stand_off: f64) -> Result<Vec<PanelGeometry<PanelX<'a>>>, Diagnostic> {
        let size = Size { width, height };
        self.patterns.reset_fallbacks();
        let count = self.plot.layers()[0].panels.len();
        // An independent panel's own axis sits at its plot edge: no shared footer rides the marks' right reach.
        let stand_off = if self.independent { 0.0 } else { stand_off };
        let each = |left: f64| (0..count).map(|index| self.panel(context, index, size, stand_off, left)).collect::<Result<Vec<_>, _>>();
        let panels = each(0.0)?;
        let left = panels.iter().map(|panel| panel.left_mark_overhang).fold(0.0, f64::max);
        // Each cell's own left axis sets its own left margin (`embedded_y && left_axis`).
        if self.independent && self.plot.axis_styles().y[0].side == Edge::Left || panels.iter().all(|panel| panel.left_mark_overhang == left) {
            return Ok(panels);
        }
        each(left)
    }
}

/// How far a horizontal bar's value labels hang past the plot's left and right ends: a centered label on a tick near
/// either end (`HorizontalValueAxis::with_reach`).
fn value_label_reach(plan: &PlotPlan, width: f64) -> Result<(f64, f64), Diagnostic> {
    let planned = value_x(plan)?;
    let shown = planned.placement.rungs.iter().filter(|rung| rung.visible && !rung.text.is_empty());
    Ok(shown.fold((0.0_f64, 0.0_f64), |(left, right), rung| (left.max(-rung.ink.x1), right.max(rung.ink.x2 - width))))
}

/// The composer's `row_header` for a horizontal bar's category axis, read off a panel's plan: labels anchored at the
/// axis's own distance from the plot, the axis reaching its gutter out. Its title is `title`, wrapped inside its row's
/// budget ([`category_title`]).
fn category_axis<'a>(plan: &PlotPlan, title: &'a str, title_style: &'a AxisTitleStyle) -> Result<RowAxisSpec<'a>, Diagnostic> {
    let placement = &plan.y.placement;
    let Some(first) = placement.rungs.first() else {
        return Err(diag::err_internal("a faceted horizontal bar has a category"));
    };
    Ok(RowAxisSpec {
        title,
        title_style,
        reserve: placement.gutter.left + crate::chrome::axis_title::y_title_extra(title_style, title),
        label_x: AXIS_TRANSLATE + first.x,
        label_anchor: if first.align == Align::Right { "end" } else { "start" },
        title_x: AXIS_TRANSLATE - placement.gutter.left,
        hugs_labels: None,
    })
}

/// A horizontal bar's category axis title and the face it paints in: the title wraps to two lines inside the card's
/// height shared across the rows (`wrap_axis_title`), a cut word or third line warning.
fn category_title(plot: &bound::Plane, env: &Env, extent: (f64, f64)) -> Result<(String, AxisTitleStyle), Diagnostic> {
    let styles = plot.axis_styles();
    let mut category = styles.x.clone();
    category.side = styles.y[0].side;
    let axis = parts(&category, true, plot.x().title.as_deref(), AuthoredAngle::Ignored)?;
    let (Some(text), Some(face)) = (&axis.title_text, &axis.title) else { return Ok((String::new(), axis.title_style())) };
    let font = face.font();
    let (lines, truncated) = wrap_axis_title(text, extent.0, extent.1, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
    if truncated {
        diagnostic::warn(diag::warn_axis_title_truncated(env.chart_id, "x_label", text.as_str()));
    }
    Ok((lines.join("\n"), axis.title_style()))
}

/// A vertical facet's x axis title wraps in the panel width the budget declares, shown or hidden,
/// and warns of
/// one it cuts (`wrapped_axis_title` over `facet_title_boxes`' x box).
fn warn_cut_x_title(plot: &bound::Plane, env: &Env, extent: (f64, f64)) -> Result<(), Diagnostic> {
    let x = &plot.axis_styles().x;
    let (Some(title), Some(text)) = (x.title.as_ref().or(x.hidden_title.as_ref()), x.title.as_ref().and(plot.x().title.as_ref()).or(x.hidden_title_text.as_ref())) else { return Ok(()) };
    let ink = Ink::of(&title.face)?;
    let font = ink.font();
    let (_, cut) = wrap_axis_title(text, extent.0, extent.1, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
    if cut {
        diagnostic::warn(diag::warn_axis_title_truncated(env.chart_id, "x_label", text.as_str()));
    }
    Ok(())
}

/// What each narrowed panel's own category axis costs the card's budget (`facet_extra_axis_width_px`): the chrome and the
/// widest category label at its weight, capped at the label limit, paid once per panel in a column (a rows-only facet pays
/// none). `None` where that leaves a panel too narrow to read: one shared band is kept, which the
/// narrowed bind does
/// not model.
fn narrowed_axis_px<'a>(mut texts: impl Iterator<Item = &'a str>, axis: &Parts, grid: &Grid, card: f64, env: &Env) -> Result<Option<f64>, Diagnostic> {
    if grid.cols().is_none() {
        return Ok(Some(0.0));
    }
    let font = axis.labels.font();
    let widest = texts.try_fold(0.0_f64, |widest, text| env.book.run(text, &font).map(|run| run.advance).map(|advance| widest.max(advance))).map_err(diag::err_internal)?;
    let px = CHROME_PX + widest.min(axis.limit);
    Ok(extra_axis_is_affordable(facet_panel_width(card, grid.cols().map_or(1, <[Key]>::len), false, 0.0), px).then_some(px))
}

/// A horizontal bar's narrowed categories: its band, on the category side the x style swaps to. `None` where the panels
/// cannot afford their own axes.
fn category_axis_px(plot: &bound::Plane, grid: &Grid, card: f64, env: &Env) -> Result<Option<f64>, Diagnostic> {
    let ScaleKind::Band(domain) = &plot.x().kind else {
        return Err(diag::err_internal("a narrowed plot's categories are a band"));
    };
    let styles = plot.axis_styles();
    let mut category = styles.x.clone();
    category.side = styles.y[0].side;
    let axis = parts(&category, true, plot.x().title.as_deref(), AuthoredAngle::Ignored)?;
    // The categories are measured as the rows spell them: a date axis' own labels name the dates,
    // which are wider or narrower.
    let spelled = domain.listed();
    narrowed_axis_px(spelled.iter().map(String::as_str), &axis, grid, card, env)
}

/// A scatter's narrowed category y: the labels of every category any panel holds, which the shared axis would print.
fn point_y_axis_px(plot: &bound::Plane, grid: &Grid, card: f64, env: &Env) -> Result<Option<f64>, Diagnostic> {
    let mut texts: Vec<&str> = Vec::new();
    for scale in plot.y() {
        let ScaleKind::Point { domain, .. } = &scale.kind else {
            return Err(diag::err_internal("a narrowed plot's y scales are point scales"));
        };
        for text in domain.text() {
            if !texts.contains(&text.as_str()) {
                texts.push(text);
            }
        }
    }
    let axis = parts(&plot.axis_styles().y[0], true, plot.y()[0].title.as_deref(), AuthoredAngle::Ignored)?;
    // Only panels that hold fewer categories than the chart narrow, and the axis then costs its width.
    let narrowed = plot.y().iter().any(|scale| matches!(&scale.kind, ScaleKind::Point { domain, .. } if domain.keys().len() < texts.len()));
    if !narrowed {
        return Ok(Some(0.0));
    }
    narrowed_axis_px(texts.into_iter(), &axis, grid, card, env)
}

/// The chart's title and subtitle resolved over a card of `width`, with the style whose slot set them: present
/// exactly when `heading` is. The block reserves what Vega's facet root reads of it ([`facet_title`]).
pub(crate) fn heading_title<'a>((title, subtitle): (Option<&str>, Option<&str>), heading: Option<&Heading<'a>>, width: f64, padding: Insets, book: &FontBook) -> Result<Option<FacetTitle<'a>>, Diagnostic> {
    let Some(h) = heading else { return Ok(None) };
    let limit = width - padding.left - padding.right;
    let titled = facet_title(h.chart_id, title.unwrap_or_default(), subtitle, h.cut, h.style, h.title, h.tier, limit, book)?;
    Ok(titled.map(|(title, ink)| FacetTitle { title, style: h.style, ink }))
}

/// `WARN-CHART-TITLE-TRUNCATED` for the title and subtitle the card's width or line cap cut: a facet's title is the
/// composite's, so no panel's plan reports it.
pub(crate) fn warn_title_cut(title: Option<&FacetTitle>) {
    title.into_iter().flat_map(|facet| &facet.title.diagnostics).cloned().for_each(diagnostic::warn);
}

/// A facet's chart title: the block, the style whose slot set it and the ink the composite stacks above its grid.
pub(crate) struct FacetTitle<'a> {
    pub(crate) title: ChartTitle,
    style: &'a Style,
    ink: crate::title::TitleInk,
}

/// What the composer stacks above the grid for `title`.
pub(crate) fn title_chrome<'a>(title: Option<&'a FacetTitle<'a>>) -> Option<TitleChrome<'a>> {
    title.map(|facet| TitleChrome { ink: facet.ink.clone(), paint: Box::new(move |x, y| facet.title.nodes((x, y), &facet.style.charts.title)) })
}

/// The card a faceted plot is composed into.
#[derive(Clone, Copy)]
pub struct FacetCard<'a> {
    pub cell: Size,
    pub padding: Insets,
    pub frame: &'a bound::Frame,
    /// A sizing render, which keeps its own canvas where the card's height is the estimate (`FacetBox::measuring`).
    pub sizing: bool,
}

/// The faceted plot `plot` of `chart` composed into a card of `cell`, inside `padding`; see [`draw`]. Narrowed panels whose
/// own category axes the card cannot afford are drawn on the chart's one shared axis
/// ([`bound::Plane::on_shared_band`], [`bound::Plane::on_shared_y`]).
pub fn draw_fitted(chart: &bound::Chart, plot: &bound::Plane, card: FacetCard, heading: Option<&Heading>, env: &Env) -> Result<(Vec<Node>, Option<TitleMetrics>), Diagnostic> {
    let bound::Panels::Grid(grid) = plot.panels() else {
        return Err(diag::err_internal("a faceted plot's panels are a grid"));
    };
    // The detector reads the chart at the card's width; a facet's panels carry no plan warnings, so
    // the card says it once.
    if let Some(warning) = crate::plot::legend::width_fallback(plot, card.cell.width, env.chart_id) {
        diagnostic::warn(warning);
    }
    let horizontal = plot.orient() == Orient::Horizontal;
    let own_point_y = !horizontal && plot.panels_own_scales() && matches!(plot.y()[0].kind, ScaleKind::Point { .. });
    let narrowed_bands = horizontal && plot.panels_narrow_x();
    let width = card.cell.width;
    // Panels that cannot afford their own category axes keep the chart's one axis, with the gaps their missing categories leave.
    let affordable = if narrowed_bands {
        category_axis_px(plot, grid, width, env)?
    } else if own_point_y {
        point_y_axis_px(plot, grid, width, env)?
    } else {
        Some(0.0)
    };
    let on_plane = |plane: bound::Plane| {
        let shared = bound::Chart { title: chart.title.clone(), subtitle: chart.subtitle.clone(), frame: chart.frame.clone(), family: Ok(bound::Family::Cartesian(bound::Cartesian::Plane(Box::new(plane)))) };
        draw(&shared, card, heading, env, 0.0)
    };
    match affordable {
        Some(px) => draw(chart, card, heading, env, px),
        None if narrowed_bands => on_plane(plot.on_shared_band()),
        None if grid.y() == bind::bound::Sharing::Narrowed => on_plane(plot.on_shared_y()?),
        // An authored independent scale draws each panel's own axis whatever the card affords, at no budgeted cost.
        None => draw(chart, card, heading, env, 0.0),
    }
}

/// The faceted plot `plot` of `chart` composed into a card of `cell`, inside `padding`: its one root
/// `<svg>` and its title's band, as a single plot's layout reports it. `heading` is the chart's title resolved, present exactly when the chart has a title or a
/// subtitle, which the composer stacks above the grid.
fn draw(chart: &bound::Chart, card: FacetCard, heading: Option<&Heading>, env: &Env, extra_axis_px: f64) -> Result<(Vec<Node>, Option<TitleMetrics>), Diagnostic> {
    let context = env.context;
    let Ok(bound::Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Err(diag::err_internal("a faceted plot's chart is a plane"));
    };
    let FacetCard { cell, padding, frame, sizing } = card;
    let bound::Panels::Grid(grid) = plot.panels() else {
        return Err(diag::err_internal("a faceted plot's panels are a grid"));
    };
    let [layer, over @ ..] = plot.layers() else {
        return Err(diag::err_internal("a faceted plot has a layer"));
    };
    let marks = match (&layer.mark, &plot.x().kind) {
        (Mark::Points { .. }, ScaleKind::Linear(_) | ScaleKind::Padded(_) | ScaleKind::Time(_) | ScaleKind::Point { .. }) | (Mark::Bars, ScaleKind::Band(_) | ScaleKind::Time(_) | ScaleKind::Padded(_)) => None,
        (Mark::Lines(_) | Mark::Areas(_), ScaleKind::Time(_) | ScaleKind::Linear(_) | ScaleKind::Point { .. } | ScaleKind::Plateau { .. }) => Some(Metrics::of_plot(plot, cell.width)?),
        _ => return Err(diag::err_internal("a faceted plot is a point layer on a linear, time or point x, a bar layer on a band or time x or a line or area layer on a time, linear or point x")),
    };
    let layer_marks = match marks {
        Some(base) => (1..plot.layers().len())
            .map(|at| match plot.layers()[at].mark {
                Mark::Dots(_) | Mark::BarLayer(_) => Ok(None),
                _ => Ok(Some(Metrics { pad: base.pad, spill: base.spill, ..Metrics::of_layer(plot, cell.width, at)? })),
            })
            .collect::<Result<_, Diagnostic>>()?,
        None => vec![None; over.len()],
    };
    let (axes, panels) = partition(grid)?;
    let rows = grid.rows().map_or(1, <[Key]>::len);
    let cols = grid.cols().map_or(1, <[Key]>::len);
    let missing = bind::multiples::empty_leading_cells(panels.len(), rows, cols).map_err(diag::err_internal)?;
    let styles = plot.axis_styles();
    let horizontal = plot.orient() == Orient::Horizontal;
    // A horizontal bar swaps the screen axes: the measure runs along the footer, the categories down the row header.
    let (along, beside) = if horizontal { (&styles.y[0], &styles.x) } else { (&styles.x, &styles.y[0]) };
    // No labels on the value axis means it is silent: no label band under the panels and no title.
    let (x_labels, y_labels) = match (&along.labels, beside.labels.as_ref().or(beside.hidden_labels.as_ref())) {
        (x, Some(y)) => (x.as_ref(), y),
        _ => return Err(diag::err_internal("a faceted plot's category axis is labeled")),
    };
    let (y_grid, y_ticks) = (grid_style(beside.grid.as_ref()), ticks_style(beside.ticks.as_ref()));
    let row_left = !horizontal && !plot.panels_own_scales() && matches!(layer.mark, Mark::Points { .. }) && styles.y[0].side == Edge::Left;
    let left_primary = !horizontal && !plot.panels_own_scales() && !row_left && styles.y[0].side == Edge::Left;
    // A rotated y title wraps in the card's height divided across the rows, which a panel does not see (`facet_title_boxes`).
    let (x_title_extent, title_extent) = facet_title_boxes((cell.width, cell.height), (cols, rows), grid.mirror(), extra_axis_px);
    let (left_title_text, left_title_style) = match x_labels {
        Some(_) => {
            let mut value_style = styles.y[0].clone();
            value_style.labels = value_style.labels.or(value_style.hidden_labels.clone());
            let left_title = parts(&value_style, false, plot.y()[0].title.as_deref(), AuthoredAngle::Ignored)?;
            let text = left_title.title_text.clone().unwrap_or_default();
            // A row-header title (`row_left`) wraps here; a `left_primary` title stays raw.
            let text = match (&left_title.title, row_left && !text.is_empty()) {
                (Some(face), true) => {
                    let font = face.font();
                    let (lines, truncated) = wrap_axis_title(&text, title_extent.0, title_extent.1, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
                    if truncated {
                        diagnostic::warn(diag::warn_axis_title_truncated(env.chart_id, "y_label", text.as_str()));
                    }
                    lines.join("\n")
                }
                _ => text,
            };
            (text, left_title.title_style())
        }
        None => (String::new(), crate::plot::cartesian::no_title_style()),
    };
    let cell_categories = horizontal && (plot.panels_narrow_x() || styles.y[0].side == Edge::Right);
    let panel_w_guess = budgeted_width(cell.width, grid, extra_axis_px)?;
    // A line's, area's and point's crowding, cadence and tilt are judged at the panel width the budget declared, which a card with no room
    // leaves at zero (the view width only sizes the panels); a bar's panel is fitted at the width it is drawn at.
    let decision_width = if layer.mark == Mark::Bars { panel_w_guess } else { facet_panel_width(cell.width, cols, grid.mirror(), extra_axis_px) };
    // The panels are headed in the theme's base sans stack, the legend labels' face
    // (`r.legend.label.font.family`).
    let header_font_family = crate::plot::legend::label_family(&plot.naming().authored);
    let (canvas, scope, background) = (canvas_hex(frame), placed_scope(env.chart_id, env.placement), marks_background(frame));
    // Each panel of an independent scale paints and folds its own value axis inside its cell, whatever the column count.
    let independent = plot.panels_own_scales();
    // The ends a drawn line stands on are decided once, from the ticks of panel 0 at the naive size, as a single plot decides them:
    // every panel's marks and axes then stand where the shared x does.
    let seated = match marks.filter(|_| lines::seatable(plot)) {
        Some(base) => {
            let size = Size { width: panel_w_guess, height: cell.height / rows as f64 };
            let probe = plan_panel(chart, PanelAt { index: 0, size, stand_off: 0.0, marks: Some(base), decision_width, title_extent, x_title_extent, left_primary, row_title: false }, env)?;
            let (left, right) = probe.ends_on_lines(plot)?;
            Some((EdgePad { left: if left { 0.0 } else { base.pad.left }, right: if right { 0.0 } else { base.pad.right } }, EdgePad { left: if left { base.pad.left } else { 0.0 }, right: if right { base.pad.right } else { 0.0 } }))
        }
        None => None,
    };
    let (seated, spill) = (seated.map(|(seated, _)| seated), seated.map_or(env.x_spill, |(_, spill)| spill));
    let env_seated = Env { x_inset: seated.or(env.x_inset), x_spill: spill, ..*env };
    let env = &env_seated;
    let reseated = |metrics: Metrics| Metrics { pad: seated.unwrap_or(metrics.pad), spill, ..metrics };
    let marks = marks.map(reseated);
    let layer_marks: Vec<Option<Metrics>> = layer_marks.into_iter().map(|layer| layer.map(reseated)).collect();
    // A line palette's slots are chosen once, before any pass, over every panel's lines at the
    // naive size they are fitted at
    // (`line.rs`: the panel width the budget gives, the card's height over its rows).
    let line_slots = match marks {
        Some(metrics) if !plot.line_palette().is_empty() => lines::line_slots(plot, metrics, Size { width: panel_w_guess, height: cell.height / rows as f64 })?,
        _ => Vec::new(),
    };
    let facet = Facet { patterns: crate::plot::patterns::plan(plot, env.chart_id)?, chart, plot, env, marks, layer_marks, cols, missing, independent, mirror: grid.mirror(), relabel: plot.axis_styles().y[0].mirror_relabel.as_ref(), canvas: &canvas, scope: &scope, decision_width, title_extent, x_title_extent, left_primary, line_slots, row_left, cell_categories, categories_narrowed: horizontal && plot.panels_narrow_x() };
    let spec = FacetSpec {
        family: match layer.mark {
            Mark::Lines(_) => "line",
            Mark::Areas(_) => "area",
            Mark::Bars => "bar",
            _ => "scatter",
        },
        panels: &panels,
        axes: &axes,
        panel_rows_n: rows,
        panel_cols_n: cols,
        row_axis_idx: grid.rows().map(|_| 0),
        col_axis_idx: grid.cols().map(|_| usize::from(grid.rows().is_some())),
        has_mirror: grid.mirror(),
        left_primary,
        left_axis_only: left_primary && !grid.mirror(),
        left_title: left_primary.then_some((left_title_text.as_str(), &left_title_style)),
        mirror_in_panel: horizontal,
        own_value_axes: independent && !horizontal,
        y_axes_in_cells: (independent && !horizontal) || cell_categories,
        // A horizontal bar swaps the screen axes: its own value axes run along the cells' bottoms.
        cell_x_axis: if horizontal { independent } else { plot.panels_narrow_x() },
        extra_axis_px,
        x_style: &(),
        axis_facts: FacetAxes {
            x_top: !horizontal && styles.x.side == Edge::Top,
            x_labels: x_labels.map_or(XLabels::Hidden { tick_width: along.tick_look.line.width }, |labels| XLabels::Shown { size: labels.face.size }),
            y_label_size: y_labels.face.size,
            y_labels_above: styles.y[0].labels_above,
            y_labels_start_outer: styles.y[0].side == Edge::Left && styles.y[0].labels.as_ref().is_some_and(|labels| matches!(&labels.align, model_core::Engine::Value(board_model::style::axis::TextAlign::Left))),
            y_grid: &y_grid,
            y_ticks: &y_ticks,
        },
        header_font_family: &header_font_family,
        background: &background,
        panel_w_guess,
    };
    let none_title = AxisTitleStyle { font: crate::chrome::font::Font::default(), padding: None, visible: Some(false) };
    // A date axis that turns its labels, as a horizontal bar's category axis, is read off a panel's plan.
    let probe = (horizontal || matches!(plot.x().kind, ScaleKind::Time(_))).then(|| plan_panel(chart, PanelAt { index: 0, size: Size { width: panel_w_guess, height: cell.height }, stand_off: 0.0, marks, decision_width, title_extent, x_title_extent, left_primary, row_title: horizontal }, env)).transpose()?;
    if !horizontal {
        warn_cut_x_title(plot, env, facet_title_boxes((cell.width, cell.height), (cols, rows), grid.mirror(), extra_axis_px).0)?;
    }
    let (category_text, category_style) = if horizontal { category_title(plot, env, facet_title_boxes((cell.width, cell.height), (cols, rows), grid.mirror(), 0.0).1)? } else { (String::new(), none_title) };
    // The bottom title, drawn or hidden, wraps inside the card's width divided across the columns,
    // and warns when it cuts it.
    // A bar's composer also wraps it as the row header's title, in the card's height divided across the rows, whatever its
    // orientation (`bar/facet.rs`'s `cat_title`): a vertical bar warns when either cuts it.
    if !horizontal {
        let (x_box, row_box) = facet_title_boxes((cell.width, cell.height), (cols, rows), grid.mirror(), extra_axis_px);
        let title = plot.x().title.as_deref();
        let warning = match crate::plot::cartesian::axis_title_warning(along, title, "x_label", x_box, env)? {
            None if layer.mark == Mark::Bars => crate::plot::cartesian::axis_title_warning(along, title, "x_label", row_box, env)?,
            found => found,
        };
        if let Some(warning) = warning {
            diagnostic::warn(warning);
        }
    }
    let row_axis = probe.filter(|_| horizontal && !cell_categories).map(|probe| category_axis(&probe, &category_text, &category_style)).transpose()?;
    let row_axis = match row_axis {
        None if row_left => Some(RowAxisSpec { title: &left_title_text, title_style: &left_title_style, reserve: 0.0, label_x: 0.0, label_anchor: "end", title_x: 0.0, hugs_labels: Some(crate::chrome::axis_title::y_title_extra(&left_title_style, &left_title_text)) }),
        other => other,
    };
    let mut title = heading_title((chart.title.as_deref(), chart.subtitle.as_deref()), heading, cell.width, padding, env.book)?;
    warn_title_cut(title.as_ref());
    // `title_shift.rs::shift_vega_payload`: the padding carries the shift, and the title's offset takes back what lifts it off the plot.
    if let Some(facet) = title.as_mut() {
        facet.ink.offset += env.band.padded((0.0, 0.0, 0.0, 0.0)).1;
    }
    // The legends stand where the authored legend names, beside the whole grid (`facet_legend_edge`).
    // The rail names series for one panel, which a facet has none of: a card of the tiny tier names them in a compact top legend
    // instead, any wider one is an error.
    if plot.naming().asked_endpoints && plot.naming().authored.visible && (!plot.legends().is_empty() || plot.layers().len() > 1) && WidthTier::of(cell.width) != WidthTier::Tiny {
        return Err(diag::err_multiples_endpoint_labels(env.chart_id));
    }
    let authored = &plot.naming().authored;
    let gradient_id = match plot.layers().first().map(|layer| &layer.mark) {
        Some(Mark::Bars) => format!("layer_grad-{}-0", crate::knockout::safe_scope(env.chart_id)),
        _ => format!("scatter_grad-{}", crate::knockout::safe_scope(env.chart_id)),
    };
    let side = legend::position(plot, authored, cell.width, env)?;
    let placement = legend::decided(authored, false);
    // Several panels have no single plot to slide a legend along.
    if side.is_some() && placement.align == LegendAlign::Center {
        return Err(diag::err_legend_align_unsupported(env.chart_id, "small multiples and endpoint-label rails have no single plot to align in"));
    }
    let legends = Legends::of(plot, authored, side, env.book, cell, None, (Some(&gradient_id), &format!("layer_grad-{}", crate::knockout::safe_scope(env.chart_id)), env.chart_id))?
        .map(|legends| legends.layers_beside(context, if layer.mark == Mark::Bars && !plot.layer_gradients().is_empty() { Size { width: panel_w_guess, height: cell.height / rows as f64 } } else { cell }, env.book))
        .transpose()?;
    let parts = legends.as_ref().map(Legends::parts).unwrap_or_default();
    // A continuous color's bar follows the unit panel it stands beside (`GradientAt::measure`), and no other legend shares its strip.
    // A bar chart's color bar is lifted once from the first panel of a pass over a naive row height (`bar/facet.rs`'s `facet_legend`), so
    // it keeps that panel's length however the panels finally size.
    let lifted = layer.mark == Mark::Bars;
    let lifted_unit = lifted
        .then(|| plan_panel(chart, PanelAt { index: 0, size: Size { width: panel_w_guess, height: cell.height / rows as f64 }, stand_off: 0.0, marks, decision_width, title_extent, x_title_extent, left_primary, row_title: horizontal }, env))
        .transpose()?
        // A layer's color bar is measured beside the panel's whole canvas (`NumericLegends::stack_onto`), the bars' own beside its plot.
        .map(|plan| if plot.layer_gradients().is_empty() { Size { width: plan.plot.width, height: plan.plot.height } } else { Size { width: panel_w_guess, height: cell.height / rows as f64 } });
    let bar_at = |unit: Size| legends.as_ref().and_then(Legends::gradient_key).map(|key| GradientLegend::lay_out(context, key, &gradient_id, env.book, lifted_unit.unwrap_or(unit))).transpose();
    let bar = bar_at(Size { width: 0.0, height: 0.0 })?;
    let sized = |unit: Size| bar_at(unit).expect("the probe build raised every refusal").expect("the probe build drew a bar");
    let part_chrome = |part| part_legend_chrome(part, placement, &canvas, &facet.line_slots, env.book);
    // The shape legend stacks on the right strip after the color bar (`scatter/layout.rs`: "a shape legend always stacks").
    let chrome = FacetChrome {
        title: title_chrome(title.as_ref()),
        // The color legend registers first, then the size legend, the shape legend last (`scatter/layout.rs`'s `legend_stack`).
        legends: bar
            .iter()
            .map(|laid| LegendChrome {
                edge: facet_legend_edge(&laid.placement()),
                width: Box::new(|panel_w, panel_h| sized(Size { width: panel_w, height: panel_h }).size().0),
                height: Box::new(|panel_h| sized(Size { width: 0.0, height: panel_h }).size().1),
                paint: Box::new(|x, y, panel_w, panel_h, _| Ok(sized(Size { width: panel_w, height: panel_h }).nodes((x, y), &canvas))),
            })
            .chain(parts.iter().filter(|part| !part.is_shape()).map(part_chrome))
            .chain(parts.iter().filter(|part| part.is_shape()).map(part_chrome))
            .collect(),
    };
    let at = FacetBox { width: cell.width, height: cell.height, padding, continuous_height: None, measuring: sizing, chart_id: env.chart_id };
    let render_pass = |width: f64, height: f64, stand_off: f64| facet.panels(context, width, height, stand_off);
    let band = title.as_ref().map(|facet| facet.title.band);
    let mut composite = compose_facet_full(context, &at, env.book, &spec, Some(&chrome), row_axis.as_ref(), &render_pass)?;
    // The x-ray's scale stands in the margin beside the panel that prints it and may run past the card, as a single plot's does.
    if crate::plot::cartesian::xray_of(plot).is_some() {
        composite.attrs = std::mem::take(&mut composite.attrs).set("overflow", "visible");
    }
    // The tiles the panels painted with are defined once, ahead of everything the card draws.
    if let Some(defs) = facet.patterns.finish(true)? {
        match &mut composite.shape {
            scene::Shape::Svg { children, .. } => children.insert(0, defs),
            _ => return Err(diag::err_internal("facet composite root: expected an svg node")),
        }
    }
    // The panels and the legend of a patterned area paint the one set of tiles, which the chart's root defines once ahead of the composite.
    let defs = if matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_)) && plot.pattern().is_some() {
        let patterns = crate::plot::patterns::plan(plot, env.chart_id)?;
        crate::plot::patterns::series_paints(&patterns, plot)?;
        patterns.finish(true)?
    } else {
        None
    };
    Ok((defs.into_iter().chain([composite]).collect(), band))
}

/// One of a faceted plot's legends as chrome: the shape legend stands on the right strip whatever edge the others name. A color
/// legend whose view hides series carries the clear control a single plot's does.
fn part_legend_chrome<'a>(part: &'a legend::LegendPart<'a>, placement: bind::legend_position::Placement, canvas: &'a str, line_slots: &'a [Vec<usize>], book: &'a FontBook) -> LegendChrome<'a> {
    LegendChrome {
        edge: if part.is_shape() { LegendOrient::Right } else { facet_legend_edge(&bind::legend_position::Placement { edge: part.side, ..placement }) },
        width: Box::new(|_, _| part.size.0),
        height: Box::new(|_| part.size.1),
        paint: Box::new(move |x, y, _, _, inset| Ok(part.nodes_with_slots((x, y), canvas, line_slots).into_iter().chain(part.clear((x, y), inset, book)?).collect())),
    }
}

/// The facet draws of one render. The board lays a faceted card out for its height and again to place it, and each
/// layout makes the same draws; a draw is found by everything it depends on, so the second layout reuses the first's.
/// A hit gives back the nodes and the warnings the draw raised, as drawing it again would.
#[derive(Debug, Default)]
pub struct DrawMemo(RefCell<HashMap<String, Rc<Drawn>>>);

#[derive(Debug)]
struct Drawn {
    nodes: Vec<Node>,
    title: Option<TitleMetrics>,
    warnings: Vec<Diagnostic>,
    #[cfg(debug_assertions)]
    ambient: String,
}

/// The scope state a draw reads from a thread-local, which is not among the draw's arguments: the board's language,
/// set once for the render, which a hit asserts is what the draw saw. A thread-local the draw reads beyond it must be
/// added here or to the key.
#[cfg(debug_assertions)]
fn ambient() -> String {
    ::display_text::language::active_language().to_string()
}

impl DrawMemo {
    fn draw(&self, key: String, draw: impl FnOnce() -> Result<(Vec<Node>, Option<TitleMetrics>), Diagnostic>) -> Result<(Vec<Node>, Option<TitleMetrics>), Diagnostic> {
        let found = self.0.borrow().get(&key).cloned();
        let drawn = match found {
            Some(hit) => {
                #[cfg(debug_assertions)]
                assert_eq!(hit.ambient, ambient(), "a memoized facet draw is reused under other scope state");
                hit
            }
            None => {
                let (result, warnings) = diagnostic::collect(draw);
                let (nodes, title) = match result {
                    Ok(ok) => ok,
                    Err(refusal) => {
                        warnings.into_iter().for_each(diagnostic::warn);
                        return Err(refusal);
                    }
                };
                let fresh = Rc::new(Drawn { nodes, title, warnings, #[cfg(debug_assertions)] ambient: ambient() });
                self.0.borrow_mut().insert(key, fresh.clone());
                fresh
            }
        };
        drawn.warnings.iter().cloned().for_each(diagnostic::warn);
        Ok((drawn.nodes.clone(), drawn.title))
    }
}


/// [`draw_fitted`] through `memo`: found by a key that destructures every input of the draw, so a field added to
/// [`Env`], [`FacetCard`] or [`Heading`] does not compile until the key covers it. What the draw borrows from
/// the bound board (the chart, its plane, frame, title slot and the placed style) is keyed by identity: the board
/// outlives the render's memo, and a copy of a chart is a different key.
pub fn draw_fitted_memoized(memo: &DrawMemo, chart: &bound::Chart, plot: &bound::Plane, card: FacetCard, heading: Option<&Heading>, env: &Env) -> Result<(Vec<Node>, Option<TitleMetrics>), Diagnostic> {
    let FacetCard { cell, padding, frame, sizing } = card;
    let Env { book, context, rule, card_padding, x_inset, x_spill, chart_id, placement, legend, strip_hidden, band, railless, right_reserve, legend_standoff } = env;
    let heading_key = heading.map(|Heading { chart_id, style, title, tier, cut }| format!("{chart_id}/{:p}/{:p}/{:?}/{cut:?}", *style, *title, tier));
    let key = format!("{chart:p} {plot:p} {cell:?} {padding:?} {frame:p} {sizing} {:p} {context:?} {rule:?} {card_padding:?} {x_inset:?} {x_spill:?} {chart_id} {placement} {legend:?} {strip_hidden} {band:?} {railless} {right_reserve} {legend_standoff} {heading_key:?}", *book);
    memo.draw(key, || draw_fitted(chart, plot, card, heading, env))
}

/// The extent of the x-ray's numbers among `body`'s nodes, in their frame.
fn xray_labels(body: &[Node]) -> Option<Bounds> {
    let drawn = scene::drawn(body, |role| matches!(role, Role::Xray));
    drawn.iter().filter(|drawn| matches!(drawn.node.shape, scene::Shape::Text { .. })).fold(None, |all, drawn| {
        let own = Bounds::new(drawn.bounds.x1, drawn.bounds.y1, drawn.bounds.x2, drawn.bounds.y2);
        Some(all.map_or(own, |mut all: Bounds| {
            all.union(&own);
            all
        }))
    })
}

#[cfg(test)]
mod memo_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_draw_of_the_same_key_is_made_once_and_its_warnings_replayed() {
        let memo = DrawMemo::default();
        let made = Cell::new(0);
        let draw = || {
            made.set(made.get() + 1);
            diagnostic::warn(Diagnostic::refused("crowded"));
            Ok((Vec::new(), None))
        };
        let (first, first_warnings) = diagnostic::collect(|| memo.draw("a".into(), draw));
        let (second, second_warnings) = diagnostic::collect(|| memo.draw("a".into(), draw));
        assert!(first.is_ok() && second.is_ok());
        assert_eq!(made.get(), 1);
        assert_eq!(first_warnings.len(), 1);
        assert_eq!(first_warnings, second_warnings);
        let (_, other_warnings) = diagnostic::collect(|| memo.draw("b".into(), draw));
        assert_eq!((made.get(), other_warnings.len()), (2, 1));
    }

    #[test]
    fn a_refused_draw_is_not_kept() {
        let memo = DrawMemo::default();
        let refuse = || Err(Diagnostic::refused("no"));
        assert!(memo.draw("a".into(), refuse).is_err());
        assert!(memo.draw("a".into(), || Ok((Vec::new(), None))).is_ok());
    }
}
