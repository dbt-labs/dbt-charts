//! A heatmap of facet panels (`multiples:`): one cell grid per panel on the chart's shared bands and color
//! scale, composed by the facet composer ([`crate::facet::compose`]).
//! A panel's cells, its y axis and its right-hand
//! axis are drawn by [`panel`], over a [`PanelPlan`].
//!
//! What the composite draws: the x band axis once per column under the last row ([`PanelX`], the single
//! heatmap's own band axis planned on the panel's width), the shared y axis once per row at the grid's left
//! (the composer's `row_header`, fed each panel's labels and [`RowAxisSpec`]), and one color bar on the strip the legend's
//! `position.edge` names: upright beside the grid as long as a panel is tall, or lying across it as wide as a panel; a category color
//! is a symbol legend there instead. A panel's canvas starts at its plot's left edge less the cells' stroke
//! (`pad_plot` over the plot and that stroke alone, since no axis hangs in a panel).
//!
//! Other shapes of the same chart narrow a panel's bands, draw a panel's own axes, mirror the y axis
//! or paint a category legend; bind refuses the ones that read the card's width or the data
//! (`bind::families::heatmap`). A y axis on the right is the composer's far-edge axis of the last column (or each cell's own,
//! beside narrowed bands), a mirror repeats the labels there and turns the color bar into a ladder of discs, and a facet
//! paints its y labels whatever `labels.visible` says.

use bind::context::Context;
use bind::legend_position::Placement;
use bind::bound::{GradientKey, Grid, HeatColoring, Side as Edge};
use bind::legend::runs_vertical;
use board_model::rule::Auto;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use board_model::style::legend::LegendStyleBase;
use model_core::Engine;
use scene::Node;

use crate::chrome::axis_style::{AxisTicks, AxisTitleStyle, AXIS_TRANSLATE};
use crate::chrome::axis_ticks::value_ticks;
use crate::chrome::axis_title::{axis_title_rotated, y_title_extra};
use crate::chrome::wrap::wrap_axis_title;
use crate::contract::axis_frame;
use crate::facet::solve::fit_box;
use crate::facet::budget::{extra_axis_is_affordable, facet_panel_width, facet_title_boxes};
use crate::facet::chrome::{facet_legend_edge, FacetChrome, LegendChrome};
use crate::facet::compose::{compose_facet_full, ghost_label, FacetAxes, FacetBox, FacetSpec, FacetXAxis, GhostCaption, GhostStyle, PanelGeometry, XLabels};
use crate::facet::panel::{PanelInk, RowAxisSpec};
use crate::family::{Constraints, Height, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::placed_scope;
use crate::plot::band_axis::BandPlan;
use crate::plot::band_axis::CRISP;
use crate::plot::cartesian::{AuthoredAngle, axis_group, x_baseline, band_axis, databox_rect, discrete_description, marks_background, parts, plot_height, Bands, Env, Heading, Parts};
use crate::plot::facet::{grid_style, heading_title, partition, ticks_style, title_chrome, warn_title_cut};
use crate::plot::gradient_legend::GradientLegend;
use crate::plot::key::Key;
use crate::plot::label::Align;
use crate::plot::legend::{entry_flow, wrap_columns, SideLegend, Unfit};
use crate::plot::rules::Rules;
use crate::pattern::Paint as PatternPaint;
use crate::plot::value_axis::Side;
use crate::vega_bounds::Bounds;

use super::heatmap::{band_planned, cell_nodes, x_tick_nodes, CellMarks, Decisions, HeatmapCard, SYMBOL_LEGEND_TICK_COUNT};
use crate::plot::bars::CHROME_PX;
use crate::plot::cartesian::Planned;
use crate::plot::facet::cell_axis_ink;
use crate::contract::axis_description;

/// The shared x axis of a faceted heatmap as the composer reads it: the heatmap's band axis, placed again on
/// each plot width the composer asks for.
struct PanelX<'a> {
    domain: &'a [String],
    axis: &'a BandPlan<'a>,
    parts: &'a Parts,
    height: f64,
}

impl PanelX<'_> {
    /// The axis stands above its plot (`axis_x.position: top`).
    fn above(&self) -> bool {
        self.parts.edge == Edge::Top
    }

    fn planned(&self, plot_w: f64) -> Result<Planned, Diagnostic> {
        let at = Size { width: plot_w, height: self.height };
        let mut planned = band_planned(self.axis.place(at)?, self.parts, ("X", true), (self.domain, self.axis.blanks), (self.axis.axis.angle().rem_euclid(360.0), &[]));
        // Only the labels the ladder keeps stand over a tick, as in a single heatmap.
        planned.boundaries = self.axis.boundary_xs(plot_w);
        planned.parity = self.axis.axis.parity();
        planned.above = self.above();
        Ok(planned)
    }
}

impl FacetXAxis for PanelX<'_> {
    type Style = ();
    type Fonts = FontBook;

    /// None: a band axis centers its first label half a step in.
    fn label_left_reach(&self, _plot_w: f64, _fonts: &FontBook) -> Result<f64, String> {
        Ok(0.0)
    }

    fn label_right_reach(&self) -> f64 {
        0.0
    }

    /// A turned label column hangs from its anchor, which the composer's reading of the painted footer leaves out: its
    /// ink's bottom edge below the plot. Flat ones' painted `y` carries their own reach.
    fn rotated_footer_reach(&self, plot_w: f64, _fonts: &FontBook) -> Result<Option<f64>, String> {
        let planned = self.planned(plot_w).map_err(|e| e.to_string())?;
        if planned.angle == 0.0 {
            return Ok(None);
        }
        let labels = planned.placement.rungs.iter().filter(|rung| !rung.text.is_empty());
        if self.above() {
            return Ok(labels.map(|rung| -rung.space.y1).reduce(f64::max));
        }
        Ok(labels.map(|rung| rung.space.y2).reduce(f64::max).map(|bottom| bottom - self.height))
    }

    /// A band axis hangs from the plot itself.
    fn top_offset(&self) -> f64 {
        0.0
    }

    /// The axis as a single heatmap draws it, its plot origin at `(plot_left, plot_bottom)` less the plot's
    /// height; its ticks start at the panel's own plot floor (`floor_y`), which the footer may hang below.
    fn nodes(&self, _style: &(), plot_left: f64, plot_w: f64, (plot_bottom, floor_y): (f64, f64), fonts: &FontBook) -> Result<Vec<Node>, String> {
        // A top axis hangs from the plot's top edge, which the composer passes as the edge.
        let origin = if self.above() { plot_bottom } else { plot_bottom - self.height };
        let draw = || -> Result<Node, Diagnostic> {
            let planned = self.planned(plot_w)?;
            let ticks = self.parts.ticks.as_ref().map(|ticks| x_tick_nodes(&planned, ticks, (floor_y - origin, self.height))).unwrap_or_default();
            axis_group(fonts, &planned, ("x-axis", (CRISP, x_baseline(self.height, planned.offset, planned.above))), None, (self.height, self.height), false, &Rules::none(), ticks, true)
        };
        Ok(vec![draw().map_err(|e| e.to_string())?.translate(plot_left, origin)])
    }
}


/// What every panel of a faceted heatmap shares: the y axis the cells hang their labels from. Chart-renderer builds it
/// from its payload and the engine from the bound heatmap; [`panel`] draws from it.
pub struct RowStyle {
    /// The labels' face.
    pub size: f64,
    pub weight: String,
    pub style: Option<String>,
    pub color: String,
    pub family: String,
    pub features: Vec<String>,
    /// `ticks.length` of a visible tick mark, else 0.
    pub tick_len: f64,
    pub ticks: AxisTicks,
    /// The labels' room past the tick, from `labelPadding`.
    pub pad: f64,
    /// How far right of the plot the labels reach: their anchor plus, hanging away from the axis, their widest.
    pub reach: f64,
    /// The axis is the primary one (`position: right`): titled, labels `end`-anchored when on their own side.
    pub primary: bool,
    /// `axis_y.mirror`: the left axis repeats, untitled, on the right.
    pub mirror: bool,
    pub own_side: bool,
    pub title: String,
    pub title_style: AxisTitleStyle,
    pub title_extra: f64,
    /// Every cell draws its own y axis: an independent scale, or a y a panel narrows.
    pub own: bool,
    /// How far the cells' ink reaches past the plot.
    pub mark_reach: f64,
}

/// One band of a panel's y axis: the text its labels print (the right-hand copy may read differently) and its width,
/// capped at the label limit.
pub struct RowBand {
    pub shown: String,
    pub ghost: String,
    pub width: f64,
}

/// Where a panel sits in its facet row, for the right-hand axis.
pub struct RightAxis {
    /// Only the last column of a row paints the axis.
    pub paint: bool,
    /// A rows-only facet folds the gutter into the cell's ink.
    pub fold: bool,
    /// `ceil(cell x2) - plot_w`: where `row_footer` anchors past the plot.
    pub overhang: f64,
}

/// An x axis's nodes with the plot's left edge at the `f64`.
pub type AxisNodes<'a, X> = &'a dyn Fn(&X, f64) -> Result<Vec<Node>, Diagnostic>;

/// A cell's own x axis, drawn inside it where x is narrowed.
pub struct CellX<'a, X> {
    /// What the axis hangs below and beside the plot, in the plot's frame.
    pub ink: Bounds,
    pub nodes: AxisNodes<'a, X>,
}

/// One panel of a faceted heatmap, as [`panel`] reads it.
pub struct PanelPlan<'a, X> {
    pub size: Size,
    /// The panel's cell marks, drawn at the plot origin.
    pub cells: Vec<Node>,
    /// The y bands the panel draws, in order.
    pub bands: Vec<RowBand>,
    /// The y axis's descriptions; `None` for an axis authored away, which leaves labels alone.
    pub caption: Option<GhostCaption>,
    pub axis: X,
    pub cell_x: Option<CellX<'a, X>>,
    pub right: RightAxis,
}

impl RowStyle {
    /// The face a y axis's labels are painted in.
    fn face(&self, caption: Option<GhostCaption>) -> GhostStyle {
        GhostStyle { caption, val_font_size: self.size, val_weight: self.weight.clone(), val_style: self.style.clone(), val_color: self.color.clone(), val_family: self.family.clone(), val_features: self.features.clone() }
    }

    fn on_right(&self) -> bool {
        self.primary || self.mirror
    }

    /// How far past the plot the right-hand axis's labels reach: its own, or the mirror ghost's, which starts at the
    /// primary's `labelPadding`.
    fn reach_past(&self) -> f64 {
        if self.primary { self.reach } else { self.pad }
    }
}

/// Panel `plan` under the shared y axis `y`: the cells it holds, with the y axis's labels as the composer's row axis
/// paints them, or in a cell's own axis. Every cell's group origin is its plot origin less the ink's reach past the
/// plot's left edge (`pad_plot` over the plot, the stroke, and the axes the cell draws).
pub fn panel<X: FacetXAxis>(fonts: &FontBook, y: &RowStyle, plan: PanelPlan<'_, X>) -> Result<PanelGeometry<X>, Diagnostic> {
    let PanelPlan { size, cells, mut bands, caption, axis, cell_x, right } = plan;
    let reach = y.mark_reach;
    let own_right = y.own && y.primary;
    // The labels hang away from the axis (`end` on the left) unless they stand on its own side.
    let away = !y.primary && !y.own_side;
    let label_x = if own_right { size.width + AXIS_TRANSLATE + y.pad } else { AXIS_TRANSLATE - y.pad };
    let align = if (own_right && y.own_side) || (!own_right && away) { "right" } else { "left" };
    let band = d3rs::scale::Band::new(bands.len(), [0.0, size.height], 0.0, 0.0, 0.5, false);
    let shift = measure::baseline_shift("middle", y.size);
    let centers: Vec<f64> = (0..bands.len()).map(|at| band.position(at) + band.bandwidth / 2.0).collect();
    // Hanging away from the axis, a label bounds at its own geometry, without the axis group's crisp translate.
    let label_ink = |cy: f64, width: f64| crate::text_ink::text_ink(label_x - if away { AXIS_TRANSLATE } else { 0.0 }, cy, width, y.size, align, "middle");
    let title_ink = if own_right {
        let at = size.width + AXIS_TRANSLATE + y.reach;
        Bounds::new(at, 0.0, at + y.title_extra, size.height)
    } else {
        let outer = AXIS_TRANSLATE - y.reach;
        Bounds::new(outer - y.title_extra, 0.0, outer, size.height)
    };
    // Names its rows have no room for are blanked: the composer hangs the shared axis from the texts it is handed.
    let shown = crate::plot::band_axis::Thin::Parity.shown(centers.iter().zip(&bands).map(|(&cy, band)| (band.shown.as_str(), band.width, cy)), y.size, 0.0, Align::Left);
    for (band, _) in bands.iter_mut().zip(shown).filter(|(_, shown)| !shown) {
        *band = RowBand { shown: String::new(), ghost: String::new(), width: 0.0 };
    }
    let mut own_ink: Vec<Bounds> = Vec::new();
    if y.own {
        own_ink.extend(bands.iter().zip(&centers).map(|(band, &cy)| label_ink(cy, band.width)));
        own_ink.extend((y.title_extra > 0.0).then_some(title_ink));
    }
    let mut margin = Bounds::new(0.0, 0.0, size.width, size.height).expand(reach);
    own_ink.iter().chain(cell_x.iter().map(|x| &x.ink)).for_each(|ink| margin.union(ink));
    let left = (-margin.x1).max(0.0).ceil();
    let mut head = vec![Node::group(scene::Role::Chrome, scene::Attrs::new(), cells).translate(left, 0.0)];
    let described = |titled: bool| caption.as_ref().map(|c| if titled { c.titled.as_str() } else { c.untitled.as_str() });
    let mut ink = Bounds::new(left, 0.0, left + size.width, size.height).expand(reach);
    if y.own && !own_right {
        let at = YAxisAt { tick_edge: left + AXIS_TRANSLATE, outward: -1.0, label_x: left + label_x, anchor: if away { "end" } else { "start" }, title_edge: Some(left + AXIS_TRANSLATE - y.reach), origin_x: left + label_x };
        let labels: Vec<&str> = bands.iter().map(|band| band.shown.as_str()).collect();
        head.extend(y_axis(fonts, y, &at, (&labels, &centers, shift), size.height, described(true))?);
    }
    if let Some(x) = &cell_x {
        head.extend((x.nodes)(&axis, left)?);
    }
    // A right-hand axis (`position: right`, or the mirror's copy) is the row's `row_footer`: drawn once, at the last
    // column, anchored `ceil(cell x2)` past the plot; a cell's own axis stands at its plot.
    let shared_right = y.on_right() && !y.own;
    let title_extra = if y.primary { y.title_extra } else { 0.0 };
    let mut right_nodes = Vec::new();
    if own_right || (shared_right && right.paint) {
        let edge_x = left + size.width + if own_right { 0.0 } else { right.overhang } + AXIS_TRANSLATE;
        let at = YAxisAt { tick_edge: edge_x, outward: 1.0, label_x: edge_x + y.pad, anchor: if y.primary && y.own_side { "end" } else { "start" }, title_edge: y.primary.then_some(edge_x + y.reach), origin_x: edge_x };
        let labels: Vec<&str> = bands.iter().map(|band| if y.primary { band.shown.as_str() } else { band.ghost.as_str() }).collect();
        right_nodes = y_axis(fonts, y, &at, (&labels, &centers, shift), size.height, described(y.primary))?;
    }
    let drawn = PanelInk::flat(head, right_nodes);
    let content = drawn.content.clone();
    let value_axis = (shared_right && right.paint).then(|| drawn.value_axis((0.0, 0.0)));
    if shared_right && right.fold {
        ink.union(&Bounds::new(left, 0.0, left + size.width + right.overhang + y.reach_past() + title_extra, size.height));
    }
    if let Some(x) = &cell_x {
        ink.union(&Bounds::new(left + x.ink.x1, x.ink.y1, left + x.ink.x2, x.ink.y2));
    }
    for own in &own_ink {
        ink.union(&Bounds::new(left + own.x1, own.y1, left + own.x2, own.y2));
    }
    let shown = !y.own;
    // The composer's copy of the axis reads the label on the side it is not drawn on.
    let composer_text = |band: &RowBand| if y.primary { band.ghost.clone() } else { band.shown.clone() };
    Ok(PanelGeometry {
        content,
        top_axis_overhang: (-ink.y1).max(0.0),
        value_title_w: 0.0,
        scale_reach: 0.0,
        legend: None,
        ink,
        axis_w_overhang: if shared_right { left + y.reach_past() + title_extra } else { left },
        left_mark_overhang: left,
        plot_top: 0.0,
        raw_right_reach: 0.0,
        widest_val_tick_label_width: 0.0,
        val_gutter: 0.0,
        val_tick_size: y.tick_len,
        val_tick_marks: if shown && y.tick_len != 0.0 { centers.clone() } else { Vec::new() },
        ghost_labels: Vec::new(),
        val_label_ys: if shown { centers.iter().map(|cy| cy + shift).collect() } else { Vec::new() },
        val_gaps: if shown { vec![0.0; centers.len()] } else { Vec::new() },
        val_hover_only: Vec::new(),
        val_ticks: if shown { centers.iter().zip(&bands).map(|(cy, band)| (cy + shift, composer_text(band))).collect() } else { Vec::new() },
        mirror_style: shown.then(|| y.face(caption)),
        axis,
        value_axis,
    })
}

/// A y axis: ticks out from `tick_edge`, a label per band at `label_x`, and the rotated title when it is drawn,
/// in a group described by `caption`; a chart whose axis is authored away has labels alone.
fn y_axis(fonts: &FontBook, y: &RowStyle, at: &YAxisAt, (labels, centers, shift): (&[&str], &[f64], f64), plot_h: f64, caption: Option<&str>) -> Result<Vec<Node>, Diagnostic> {
    let face = y.face(None);
    let mut ink = value_ticks(&y.ticks, centers.iter().copied(), at.tick_edge, at.outward, y.tick_len, &[]).map_err(diag::err_internal)?;
    for (cy, label) in centers.iter().zip(labels) {
        ink.push(ghost_label(fonts, &face, at.anchor, (at.label_x, cy + shift), (label, 0.0)).map_err(diag::err_internal)?);
    }
    if let Some(title_edge) = at.title_edge {
        ink.extend(axis_title_rotated(fonts, &y.title, &y.title_style, title_edge, plot_h / 2.0, at.outward, None).map_err(diag::err_internal)?);
    }
    Ok(match caption {
        Some(label) => vec![axis_frame("y-axis", label, (at.origin_x, 0.0), ink)],
        None => ink,
    })
}

/// Where a y axis hangs: the edge its ticks start at and the way they point, its labels, and its group's origin.
struct YAxisAt {
    tick_edge: f64,
    outward: f64,
    label_x: f64,
    anchor: &'static str,
    title_edge: Option<f64>,
    origin_x: f64,
}


/// What every panel of a faceted heatmap draws on, besides the y axis: the chart's bands and cells.
struct Shared<'a> {
    heat: &'a bind::bound::Heatmap,
    /// The x axis of each panel when the panels narrow their bands, else the one every panel reads.
    x: &'a [BandPlan<'a>],
    x_parts: &'a Parts,
    y_parts: &'a Parts,
    marks: &'a CellMarks,
    y: &'a RowStyle,
    /// Panels hold their own bands of a dimension where `Narrowing` lists them and layout kept them.
    narrow_x: bool,
    narrow_y: bool,
    /// Each cell's paint: its plain fill, or its step's flat tint under `tints` (the model forbids a tiled pattern with `multiples:`).
    paints: &'a [PatternPaint],
    book: &'a FontBook,
    canvas: &'a str,
    /// `style.charts.plot.background`: each panel's databox fill.
    plot_fill: Option<&'a str>,
}

impl<'a> Shared<'a> {
    /// Panel `index` on a plot of `size`.
    fn panel(&self, context: &Context, index: usize, size: Size, right: RightAxis) -> Result<PanelGeometry<PanelX<'a>>, Diagnostic> {
        let heat = self.heat;
        let cells = heat.cells.iter().zip(self.paints).filter(|(cell, _)| cell.panel.0 == index);
        let x_domain: &'a [String] = if self.narrow_x { &heat.narrowing.x[index] } else { &heat.x.domain };
        let y_domain: &'a [String] = if self.narrow_y { &heat.narrowing.y[index] } else { &heat.y.domain };
        let axis = PanelX { domain: x_domain, axis: &self.x[if self.narrow_x { index } else { 0 }], parts: self.x_parts, height: size.height };
        let edge = if axis.above() { 0.0 } else { size.height };
        let drawn = |x: &PanelX<'_>, left: f64| x.nodes(&(), left, size.width, (edge, edge), self.book).map_err(diag::err_internal);
        let cell_x = if self.narrow_x { Some(CellX { ink: cell_axis_ink(&axis.planned(size.width)?, 0.0), nodes: &drawn }) } else { None };
        let described = discrete_description(y_domain.len(), y_domain);
        let caption = (!heat.y_axis_bare).then(|| GhostCaption {
            titled: axis_description("Y", heat.y.title.as_deref(), "discrete", &described),
            untitled: axis_description("Y", None, "discrete", &described),
        });
        let bands = self
            .y_parts
            .band_texts(context, "y", y_domain)?
            .into_iter()
            .map(|text| Ok(RowBand { width: self.y_parts.widest_label(std::slice::from_ref(&text), self.book)?.min(self.y_parts.limit), ghost: text.clone(), shown: text }))
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let plan = PanelPlan { size, cells: self.plot_fill.map(|fill| databox_rect(fill, size.width, size.height)).into_iter().chain(cell_nodes(context, heat, (x_domain, y_domain), cells, size, self.marks, self.y.mirror, (self.canvas, self.book))?).collect(), bands, caption, axis, cell_x, right };
        panel(self.book, self.y, plan)
    }
}

/// The composer's partition of `grid`; a faceted heatmap's panels are a grid.
fn grid_of(heat: &bind::bound::Heatmap) -> Result<&Grid, Diagnostic> {
    match &heat.panels {
        bind::bound::Panels::Grid(grid) => Ok(grid),
        bind::bound::Panels::Single => Err(diag::err_internal("a faceted heatmap's panels are a grid")),
    }
}

/// A title inside its panel's budget: an axis title wraps to two lines by shaped advances at the weight it
/// paints (`wrap_axis_title`), warning of text it cuts. The lines are one `\n`-joined text, as a horizontal bar's row title.
pub(super) fn wrapped_title(text: &str, face: &crate::plot::cartesian::Ink, (extent, panels): (f64, f64), key: &str, env: &Env) -> Result<String, Diagnostic> {
    let font = face.font();
    let (lines, truncated) = wrap_axis_title(text, extent, panels, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
    if truncated {
        diagnostic::warn(diag::warn_axis_title_truncated(env.chart_id, key, text));
    }
    Ok(lines.join("\n"))
}

/// The widest y label as painted (cased, at its weight), capped at the label limit: what an extra y axis costs a panel beyond its chrome
/// (`facet_extra_axis_width_px`).
fn y_parts_for_budget(context: &Context, heat: &bind::bound::Heatmap, style: &bind::bound::AxisStyle, book: &FontBook) -> Result<f64, Diagnostic> {
    let parts = parts(style, true, heat.y.title.as_deref(), AuthoredAngle::Ignored)?;
    let font = parts.labels.font();
    let widest = parts.band_texts(context, "y", &heat.y.domain)?.iter().try_fold(0.0_f64, |widest, text| book.run(text, &font).map(|run| run.advance).map(|advance| widest.max(advance))).map_err(diag::err_internal)?;
    Ok(widest.min(parts.limit))
}

/// The facet card of `card` under `c`: its one root `<svg>`.
pub(crate) fn draw_boxed(card: &HeatmapCard, c: &Constraints<Decisions>, env: &Env, book: &FontBook, placement: Placement) -> Result<Layout<Decisions>, Diagnostic> {
    c.refuse_unhonored("a heatmap")?;
    let padding = card.frame.padding.top + card.card_padding + card.frame.padding.bottom + card.card_padding;
    let natural = plot_height(card.frame, 0.0, card.card_padding, c.width)?;
    let slot = match c.height {
        Height::Fill(height) => Some(height),
        Height::Natural => None,
    };
    let laid = fit_box(natural, slot, |height, sizing| {
        // The facet's warnings are the composite's: the pass whose layout is kept reports them, as one chart's.
        let (laid, warned) = diagnostic::collect(|| draw(card, c, env, book, placement, (height, sizing)));
        let mut laid = laid?;
        laid.diagnostics = warned;
        let canvas = laid.extent()?.height;
        Ok((laid, canvas))
    })?;
    c.height.resolve(card.id, natural, padding)?;
    Ok(laid)
}

/// The legend's style as the card draws it: a card of the tiny width tier runs it across its top strip whatever direction was
/// authored (`tiny_top_legend`).
fn legend_base(heat: &bind::bound::Heatmap, placement: &Placement, width: f64) -> LegendStyleBase {
    if crate::tier::WidthTier::of(width) == crate::tier::WidthTier::Tiny && !placement.overlay {
        LegendStyleBase { direction: Engine::Rule(Auto::Auto), ..heat.legend.style.base.clone() }
    } else {
        heat.legend.style.base.clone()
    }
}

/// Whether a color bar stands upright on the strip above the panels at this card width. Such a card's box is sized at its
/// natural estimate, though the chart draws shorter (a box is clamped only where the sizing render
/// overshoots it).
pub(crate) fn stands_upright_on_top(heat: &bind::bound::Heatmap, width: f64) -> bool {
    let placement = crate::plot::legend::tiny_top(heat.placement, width);
    heat.legend.visible
        && !placement.overlay
        && placement.edge == board_model::style::legend::LegendEdge::Top
        && !matches!(heat.coloring, HeatColoring::Categories { .. })
        && runs_vertical(&legend_base(heat, &placement, width), placement.edge)
}

/// The faceted heatmap drawn in a card `height` tall; a `sizing` render is the estimate's own.
fn draw(card: &HeatmapCard, c: &Constraints<Decisions>, env: &Env, book: &FontBook, placement: Placement, (height, sizing): (f64, bool)) -> Result<Layout<Decisions>, Diagnostic> {
    let context = env.context;
    let heat = card.heat;
    let grid = grid_of(heat)?;
    let [authored_y] = heat.axes.y.as_slice() else {
        return Err(diag::err_internal("a heatmap binds its one y axis"));
    };
    // The labels' alignment is read off the authored style below (`labels_own_side`); the axis plan itself takes the rule.
    // A facet paints its y labels whatever `labels.visible` says (`render_panel` reads no visibility).
    let mut ruled_y = authored_y.clone();
    ruled_y.labels = authored_y.labels.clone().or_else(|| authored_y.hidden_labels.clone());
    if let Some(labels) = ruled_y.labels.as_mut() {
        labels.align = Engine::Rule(Auto::Auto);
    }
    let y_style = &ruled_y;
    let y_right = y_style.side == Edge::Right;
    let mirror = y_style.mirror;
    let Some(y_labels) = authored_y.labels.as_ref().or(authored_y.hidden_labels.as_ref()) else {
        return Err(diag::err_internal("a heatmap's y axis walks its labels"));
    };
    let width = c.width;
    let padding = Insets {
        top: card.frame.padding.top + card.card_padding,
        right: card.frame.padding.right + card.card_padding,
        bottom: card.frame.padding.bottom + card.card_padding,
        left: card.frame.padding.left + card.card_padding,
    };
    let min_height = padding.top + padding.bottom;
    let (rows, cols) = (grid.rows().map_or(1, <[bind::bound::Key]>::len), grid.cols().map_or(1, <[bind::bound::Key]>::len));
    // A y that panels narrow draws an axis in each cell, worth its width only while a panel stays legible
    // (`extra_axis_is_affordable`); an independent scale draws one whatever the panels hold, at no budgeted cost.
    let widest_y = y_parts_for_budget(context, heat, y_style, book)?;
    let y_extra_px = if grid.cols().is_some() { CHROME_PX + widest_y } else { 0.0 };
    let narrow_y = !mirror && !heat.narrowing.y.is_empty() && extra_axis_is_affordable(facet_panel_width(width, cols, false, 0.0), y_extra_px);
    let narrow_x = !heat.narrowing.x.is_empty();
    let independent = grid.y() == bind::bound::Sharing::Independent;
    let extra_axis_px = if narrow_y { y_extra_px } else { 0.0 };
    // A card the facet chrome leaves no width sizes its panels by the theme's discrete view width (`Payload::view_width`).
    let declared_panel_w = facet_panel_width(width, cols, mirror, extra_axis_px);
    let panel_w_guess = if declared_panel_w > 0.0 {
        declared_panel_w
    } else {
        card.placed.charts.plot.discrete_width.ok_or_else(|| diag::err_internal("a card with no width needs board_style.discrete_width"))?
    };
    let (axes, panels) = partition(grid)?;

    let (x_box, y_box) = facet_title_boxes((width, height), (cols, rows), mirror, extra_axis_px);
    let (mut x_parts, y_parts) = (parts(&heat.axes.x, true, heat.x.title.as_deref(), AuthoredAngle::Tilts)?, parts(y_style, true, heat.y.title.as_deref(), AuthoredAngle::Ignored)?);
    // The crowding width the x labels' tilt is decided at is the panel's budget, not the card's, and no card the chrome fills crowds them.
    let crowd_w = facet_panel_width(width, cols, false, extra_axis_px);
    if let (Some(text), Some(face)) = (heat.x.title.as_deref(), &x_parts.title) {
        let wrapped = wrapped_title(text, face, x_box, "x_label", env)?;
        x_parts.title_text = Some(wrapped);
        x_parts.wraps_title = true;
    } else if let Some(warning) = crate::plot::cartesian::hidden_title_warning(&heat.axes.x, "x_label", x_box, env)? {
        diagnostic::warn(warning);
    }
    // The calendar ladder is read once over the chart's own bands; a narrowed panel draws what it gave the bands the panel holds.
    let x_held: Vec<Option<Vec<usize>>> = if narrow_x {
        heat.narrowing.x.iter().map(|text| text.iter().map(|band| heat.x.domain.iter().position(|own| own == band).ok_or_else(|| diag::err_internal("a narrowed panel holds a band the chart's x lacks"))).collect::<Result<_, _>>().map(Some)).collect::<Result<_, _>>()?
    } else {
        vec![None]
    };
    let x_axes = x_held.iter().map(|within| band_axis(Bands::Grid { text: heat.x.domain.as_slice(), grain: heat.x_grain, fiscal: heat.x_fiscal, frozen: None, format: heat.x_format.as_deref(), within: within.as_deref(), pad_over: None }, &heat.axes.x, &x_parts, if x_parts.edge == Edge::Top { Side::Top } else { Side::Bottom }, (crowd_w, crowd_w), false, env)).collect::<Result<Vec<_>, _>>()?;

    let widest = y_parts.widest_label(&heat.y.domain, book)?.min(y_parts.limit);
    let own_side = y_parts.labels_own_side(&y_labels.align, false);
    let tick_len = y_parts.ticks.as_ref().map_or(0.0, |ticks| ticks.length);
    // Own-side labels grow back across the axis from their baked `labelPadding`; any other hangs away from it.
    let label_pad = if own_side { y_parts.own_side_padding(&heat.y.domain, book)? + tick_len } else { tick_len + y_parts.padding };
    let label_reach = if own_side { label_pad } else { label_pad + widest };
    let title_style = y_parts.title_style();
    let y_title = match (&y_parts.title_text, &y_parts.title) {
        (Some(text), Some(face)) => wrapped_title(text, face, y_box, "y_label", env)?,
        _ => {
            if let Some(warning) = crate::plot::cartesian::hidden_title_warning(y_style, "y_label", y_box, env)? {
                diagnostic::warn(warning);
            }
            String::new()
        }
    };
    let title_extra = y_title_extra(&title_style, &y_title);
    let marks = CellMarks::of(&heat.rect)?;
    // A hidden tick still leaves a zero-length stub per band, stroked as the axis's own stub.
    let (stub_stroke, stub_len) = y_parts.ticks.as_ref().map_or((&authored_y.tick_look.line, 0.0), |ticks| (&ticks.line, ticks.length));
    let cells_y = narrow_y || independent;
    let y_face = RowStyle {
        size: y_parts.labels.size,
        weight: y_parts.labels.written.clone(),
        style: Some(y_parts.labels.slant().to_string()),
        color: y_parts.labels.color.clone(),
        family: y_parts.labels.family().to_string(),
        features: y_parts.labels.features().to_vec(),
        tick_len: stub_len,
        ticks: AxisTicks { color: Some(stub_stroke.color.clone()), width: Some(stub_stroke.width), length: Some(stub_len), ..ticks_style(None) },
        pad: label_pad,
        reach: label_reach,
        primary: y_right,
        mirror,
        own_side,
        title: y_title.clone(),
        title_style: title_style.clone(),
        title_extra,
        own: cells_y,
        mark_reach: marks.reach,
    };
    let row_axis = RowAxisSpec {
        title: &y_title,
        title_style: &title_style,
        reserve: label_reach + title_extra,
        label_x: AXIS_TRANSLATE - label_pad,
        label_anchor: if own_side { "start" } else { "end" },
        title_x: AXIS_TRANSLATE - label_reach,
        hugs_labels: None,
    };
    let (y_grid, y_ticks) = (grid_style(y_style.grid.as_ref()), ticks_style(y_style.ticks.as_ref()));
    let x_size = heat.axes.x.labels.as_ref().or(heat.axes.x.hidden_labels.as_ref()).ok_or_else(|| diag::err_internal("a heatmap's x axis draws its labels"))?.face.size;
    let header_font_family = heat.legend.style.base.label.element.font.family.as_ref().to_string();
    let spec = FacetSpec {
        family: "heatmap",
        panels: &panels,
        axes: &axes,
        panel_rows_n: rows,
        panel_cols_n: cols,
        row_axis_idx: grid.rows().map(|_| 0),
        col_axis_idx: grid.cols().map(|_| usize::from(grid.rows().is_some())),
        has_mirror: mirror,
        left_axis_only: false,
        left_primary: false,
        left_title: None,
        mirror_in_panel: true,
        own_value_axes: independent,
        y_axes_in_cells: cells_y,
        cell_x_axis: narrow_x,
        extra_axis_px,
        x_style: &(),
        axis_facts: FacetAxes { x_top: x_parts.edge == Edge::Top, x_labels: XLabels::Shown { size: x_size }, y_label_size: y_face.size, y_labels_above: false, y_labels_start_outer: false, y_grid: &y_grid, y_ticks: &y_ticks },
        header_font_family: &header_font_family,
        background: &marks_background(card.frame),
        panel_w_guess,
    };

    let heading = (card.title.is_some() || card.subtitle.is_some() || card.cut.is_some()).then_some(Heading { chart_id: card.id, style: card.placed, title: &card.frame.title, tier: card.title_width, cut: card.cut });
    let title = heading_title((card.title, card.subtitle), heading.as_ref(), width, padding, book)?;
    warn_title_cut(title.as_ref());
    let gradient_id = format!("heat_grad-{}", placed_scope(card.id, card.placement));
    let canvas = crate::plot::cartesian::canvas_hex(card.frame);
    let side = placement.edge;
    let legend_edge = facet_legend_edge(&placement);
    let legend_base = legend_base(heat, &placement, width);
    let across = !runs_vertical(&legend_base, side);
    let drawn = heat.legend.visible;
    let legend_title = heat.legend_title.as_deref().filter(|_| !bind::legend::hides_title(&legend_base, side, !across));
    // The bar's length follows the unit it sits beside: an upright one its height, one across a strip its width. A category's
    // squares are the same at any unit.
    let bar_at = |unit: Size| -> Result<Key, Diagnostic> {
        match &heat.coloring {
            // A mirror's ghost rules stroke the cells' colors, which turns the bar into a disc per rung of its ladder.
            HeatColoring::Gradient { min, max, ticks, colors } if mirror => {
                let entries: Vec<_> = heat.gradient_labels.iter().zip(ticks).map(|(label, &tick)| (label.clone(), colors.fill(tick))).collect();
                let flow = entry_flow(&legend_base, !across, || wrap_columns(&legend_base, &[] as &[&str], width, book))?;
                Ok(Key::Symbols(SideLegend::discs(placement, flow, &entries, legend_title, &legend_base, book).map_err(Unfit::side)?))
            }
            HeatColoring::Dates { scale, ends } if mirror => {
                let (days, labels) = crate::plot::gradient_legend::ladder_at(context, scale, ends.as_deref(), None, SYMBOL_LEGEND_TICK_COUNT)?;
                let entries: Vec<_> = labels.into_iter().zip(days).map(|(label, day)| (label, scale.fill(day))).collect();
                let flow = entry_flow(&legend_base, !across, || wrap_columns(&legend_base, &[] as &[&str], width, book))?;
                Ok(Key::Symbols(SideLegend::discs(placement, flow, &entries, legend_title, &legend_base, book).map_err(Unfit::side)?))
            }
            HeatColoring::Gradient { min, max, ticks, colors } => Ok(Key::Bar(GradientLegend::over_ladder(context, (colors, (*min, *max)), (ticks, &heat.gradient_labels), (&legend_base, legend_title, &heat.legend.tick), (placement, across), &gradient_id, book, unit)?)),
            HeatColoring::Dates { scale, ends } => {
                let key = GradientKey { scale: scale.clone(), ends: ends.clone(), title: legend_title.map(str::to_string), base: legend_base.clone(), plain: true, placement, format: None, tick: heat.legend.tick.clone() };
                Ok(Key::Bar(GradientLegend::lay_out(context, &key, &gradient_id, book, unit)?.labels_outside_block()))
            }
            HeatColoring::Categories { domain, fills } => {
                let entries = heat.legend_order.iter().map(|&at| (domain[at].clone(), fills[at].clone())).collect::<Vec<_>>();
                let flow = entry_flow(&legend_base, !across, || wrap_columns(&legend_base, &heat.wrap_entries, width, book))?;
                Ok(Key::Symbols(SideLegend::squares(placement, flow, &entries, legend_title, &legend_base, book).map_err(Unfit::side)?))
            }
        }
    };
    // Nothing a unit's size changes can fail, so one build raises the bar's refusals for the closures below.
    let bar = drawn.then(|| bar_at(Size { width: 0.0, height: 0.0 })).transpose()?;
    let sized = |unit: Size| bar_at(unit).expect("the probe build raised every refusal");
    let chrome = FacetChrome {
        title: title_chrome(title.as_ref()),
        legends: bar
            .iter()
            .map(|_| LegendChrome {
                edge: legend_edge,
                width: Box::new(|panel_w, panel_h| sized(Size { width: panel_w, height: panel_h }).size().0),
                height: Box::new(|panel_h| sized(Size { width: 0.0, height: panel_h }).size().1),
                paint: Box::new(|x, y, panel_w, panel_h, _| Ok(sized(Size { width: panel_w, height: panel_h }).nodes((x, y), &canvas))),
            })
            .collect(),
    };
    let x_plans: &[BandPlan<'_>] = &x_axes;
    let missing = bind::multiples::empty_leading_cells(panels.len(), rows, cols).map_err(diag::err_internal)?;
    let (_, paints) = super::heatmap::paints(heat, card.id)?;
    let shared = Shared { heat, x: x_plans, x_parts: &x_parts, y_parts: &y_parts, marks: &marks, y: &y_face, narrow_x, narrow_y, paints: &paints, book, canvas: &canvas, plot_fill: card.frame.plot_fill.as_deref() };
    let render_pass = |plot_w: f64, plot_h: f64, stand_off: f64| -> Result<Vec<PanelGeometry<PanelX<'_>>>, Diagnostic> {
        let size = Size { width: plot_w, height: plot_h };
        (0..grid.panel_count()).map(|index| shared.panel(context, index, size, RightAxis { paint: (missing + index) % cols == cols - 1, fold: cols == 1, overhang: stand_off })).collect()
    };
    let at = FacetBox { width, height, padding, continuous_height: None, measuring: sizing, chart_id: card.id };
    let composed = compose_facet_full(context, &at, book, &spec, Some(&chrome), (!cells_y && !y_right).then_some(&row_axis), &render_pass)?;
    let inside = |extent: scene::Extent| Rect { x: padding.left, y: padding.top, width: extent.width - padding.left - padding.right, height: extent.height - padding.top - padding.bottom };
    let band = title.as_ref().map(|facet| facet.title.band);
    Layout::boxed(vec![composed], inside, min_height, band, Decisions { x_angle: 0.0 }, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A y axis is a node group whose ticks, labels and rotated title print as the string helpers wrote them.
    #[test]
    fn a_y_axis_prints_its_ticks_labels_and_title() {
        let ticks: AxisTicks = serde_json::from_value(json!({"visible": true, "color": "#D0D3D9", "width": 1.5, "length": 6.0})).unwrap();
        let title_style: AxisTitleStyle = serde_json::from_value(json!({
            "font": {"family": "'Inter Variable', 'Noto Emoji', Inter, system-ui, sans-serif", "size": 11.0, "weight": 600, "color": "#8A8C8F", "style": "normal"},
            "padding": 10.0,
            "visible": true
        }))
        .unwrap();
        let y = RowStyle {
            size: 11.0,
            weight: "400".to_string(),
            style: None,
            color: "#626366".to_string(),
            family: "'Inter Variable', Inter".to_string(),
            features: Vec::new(),
            tick_len: 6.0,
            ticks,
            pad: 0.0,
            reach: 0.0,
            primary: false,
            mirror: false,
            own_side: false,
            title: "Series".to_string(),
            title_style,
            title_extra: 0.0,
            own: true,
            mark_reach: 0.0,
        };
        let at = YAxisAt { tick_edge: 25.0, outward: -1.0, label_x: 14.0, anchor: "end", title_edge: Some(2.0), origin_x: 20.5 };
        let bands = ["A<b".to_string(), "B".to_string()];
        let caption = axis_description("Y", None, "discrete", &discrete_description(bands.len(), &bands));
        let nodes = y_axis(crate::test_book(), &y, &at, (&["A<b", "B"], &[10.0, 30.0], 3.0), 40.0, Some(&caption)).expect("draws");
        assert_eq!(print::print(&nodes), include_str!("../../assets/heatmap_facet_row_axis.svg").trim_end_matches('\n'));
    }
}
