//! The side legend of a cartesian plot: Vega's symbol legend on a left or right strip,
//! one column of entries under an optional title.
//!
//! A size channel's legend is [`SizeLegend`], one for scatter's plane and for a point map's bound `SizeKey` alike.
//!
//! What a plot with a side legend carries: bind's [`Legend`] (ordered, labeled, titled; `legend.values`
//! and the title's letter case are bind's) and the walked [`AuthoredLegend`] style, whose `auto`
//! leaves are decided here as `decide_legend_position` and `decide_legend_direction`
//! decide them: no authored edge and no overlay
//! is the right edge, a side legend is vertical.
//!
//! The strip joins the plot's fit through its far edge alone (`legend_fit_bounds`), so it is one
//! more gutter in [`SideLegend::widen`]: the plot's own axes and the legend each reach past the
//! plot and the wider wins.
//!
//! A point mark's authored `shape` and `filled: false` change the swatch (`Swatch`): the mark's own
//! symbol, a ring over the mark's interior; the strip's rows are then as tall as that symbol reaches
//! (`legend_grid`'s `Glyph` and `Ring` extents). A shape channel draws a legend of its own
//! (`ShapeLegend`, `scatter_shape.rs`: `ShapeLegend`), stacked under the side legend on the right strip
//! (`stack_legends`): [`Legends`] holds both.
//!
//! A color bar's legend with no layers over it is the one other exception to the side strip: its
//! series are named
//! in a single row above the plot, with no title, as long as the row fits (the first rung of
//! `cartesian_series_naming`'s top-legend ladder). A stacked bar's legend stays a column beside the plot.
//!
//! A family that asks for a top strip (`Naming::asks_top_strip`: a bar with line layers, a faceted series), or a color bar's legend, gets one single row
//! above the plot when its entries fit the card (`wrap`), which grows the plot's top gutter by the strip and
//! the marks' ink above the plot (`SideLegend::origin`); its entries draw the bar's square or a line's stroke.
//!
//! An authored top or bottom edge gets that strip: one row, the bottom strip `OFFSET` below the x axis's ink, drawn after the
//! plot.
//!
//! A legend placed with `align: center` slides along its edge in the plot's own extent ([`slide_union`]); one with
//! `overlay: true` reserves no strip and floats at its edge's corner over the marks ([`overlay_origin`]), its labels outlined in the
//! canvas ([`halo`]). `ERR-LEGEND-POSITION-UNSUPPORTED` is raised for the placements never drawn
//! (`decided_strip`), and
//! `ERR-LEGEND-ALIGN-UNSUPPORTED` for a slide with no room. A floating one over small multiples is refused.
//!
//! Refused by name, because their laws are not ported here: a scatter on a tiny card whose legends
//! fold by their own row law.
//! The endpoint rail is refused by the caller: bind binds none yet, and its probe-shrink concat has no port.
//!
//! A text wider than its limit is cut per family ([`Cut`]), the full label kept as its hover title.
//!
//! A categorical map's legend is the same strip over one disc per domain entry ([`SideLegend::symbols`]): measured as
//! Vega shapes it, ringed in the map's stroke, a folded tail closed by Vega's own `Overflow` note ([`Note::Overflow`]).
//!
//! A legend that hides series (`Legend::toggle`, built by bind where the chart's view can hide a
//! series) makes each label a button: its group carries the board param a click sets and the value it
//! sets, which from all series shown is the one series as a JSON list (`LegendView::clickable`).
//! Nothing is hidden at default variables, so no entry recedes and none is marked hidden.

use bind::context::Context;
use bind::legend_view::Press;
use bind::legend_numerals::LegendNumeral;
use bind::legend::{hides_title, runs_vertical, SYMBOL_LIMIT};
use bind::legend_position::{decide, placed_edge, Placement};
use super::cartesian::Env;
use super::constants::{COMPACT_LEGEND_ROW_PX, LEGEND_DIMENSION_AXIS_RESERVE_CHROME_PX, LEGEND_MIN_RESERVE_PX, PLOT_HEIGHT_FLOOR_IRREDUCIBLE_PX, PLOT_HEIGHT_FLOOR_RATIO};
use crate::chrome::axis_labels::DEFAULT_VL_LABEL_LIMIT;
use crate::facet::constants::VEGA_SUBTITLE_PADDING;
use crate::legend_view::{legend_clear, ClearBox, Inset, LegendView};
use crate::selected::Recede;
use crate::chrome::axis_ladder::column_text;
use bind::bound::{SizeKey, AuthoredLegend, GradientKey, Dash, Face, Legend, LineStyle, Mark, MarkLayer, Orient, Panels, Plane, Series, SeriesKey, Shape, Sharing, Toggle, Unfilled};
use board_model::rule::Auto;
use board_model::style::font::{FontSlant, FontStyle};
use board_model::facet::FontWeightValue;
use board_model::style::legend::{LegendAlign, LegendDirection, LegendEdge, LegendStyleBase};
use d3rs::vega_symbol::{Extents, VegaSymbol};
use diagnostic::{codes, diag, Diagnostic, ModelPath};
use measure::shaped::{Font, FontBook};
use measure::baseline_shift;
use model_core::Engine;
use scene::{Attrs, Node, Role};

use crate::pattern::library;
use crate::plot::lines::{layer_point_area, Metrics};
use crate::contract::{legend_attrs, legend_entries_attrs, legend_label_attrs, more_series_attrs, press_attrs, legend_symbol_attrs, legend_title_attrs, MoreSeries};
use crate::geom::{Insets, Size};
use crate::plot::points::miter_limit;
use crate::plot::annotation::DataMark;
use crate::plot::cartesian::Ink;
use crate::plot::gradient_legend::GradientLegend;
use crate::scene_path::scene_path;
use crate::spacing::{Space, SpaceBox};
use crate::text_ink::text_ink;
use crate::tier::WidthTier;

/// Vega's default legend `offset` from the anchoring edge (`VEGA_LEGEND_OFFSET`).
pub const OFFSET: f64 = 18.0;
/// Vega's default legend `titlePadding` (`VEGA_LEGEND_TITLE_PADDING`).
pub(super) const TITLE_PADDING: f64 = 5.0;
/// Vega's `labelLimit` and `titleLimit` when the theme names none (`VEGA_LEGEND_LABEL_LIMIT`,
/// `VEGA_LEGEND_TITLE_LIMIT`).
const LABEL_LIMIT: f64 = 160.0;
const TITLE_LIMIT: f64 = 180.0;
/// A legend's border as its backdrop box strokes it.
pub struct BoxBorder<'a> {
    pub width: f64,
    pub color: &'a str,
    pub radius: f64,
    pub dash_array: Option<&'a [f64]>,
    pub line_cap: Option<&'a str>,
    pub dash_offset: Option<f64>,
}

/// The box behind a legend: `size` at `origin`, filled in `fill` at `opacity`, its border stroke kept inside the box.
pub fn box_node(fill: &str, opacity: f64, border: &BoxBorder, (w, h): (f64, f64), (x, y): (f64, f64)) -> Node {
    let half = border.width / 2.0;
    let mut attrs = Attrs::new().set("class", "mark-rect role-legend-box").set("pointer-events", "none").set("fill", fill).num("fill-opacity", opacity);
    let (rect_w, rect_h) = (w - border.width, h - border.width);
    if border.width > 0.0 {
        attrs = attrs.set("stroke", border.color).num("stroke-width", border.width);
        let perimeter = crate::dash::rect_perimeter(rect_w, rect_h, border.radius);
        for (name, value) in crate::dash::border_dash_pairs(border.dash_array, border.line_cap, border.dash_offset, Some(perimeter)) {
            attrs = attrs.set(name, value);
        }
    }
    Node::new(Role::Legend, attrs, scene::Shape::Rect { x: x + half, y: y + half, w: rect_w, h: rect_h, rx: border.radius })
}

/// The default side of a legend glyph box (`symbol.size`): Vega's `symbolSize` 100.
const SQUARE: f64 = bind::constants::LEGEND_SYMBOL_SIDE_PX;
pub(super) const STROKE: f64 = 1.5;
/// A line's legend disc under a columns facet, which Vega-Lite draws without the line's own symbol stroke width.
const THIN_STROKE: f64 = 1.0;
/// `VEGA_ROW_PADDING`.
pub(super) const ROW_PADDING: f64 = 2.0;

/// Per kept entry, whether its series is a gray one drawn by bars: the swatch then matches the hollow bar.
fn hollow_entries(plot: &Plane, legend: &Legend, kept: usize, chart_id: &str) -> Result<Vec<bool>, Diagnostic> {
    let steps = crate::plot::patterns::gray_steps(&crate::plot::patterns::plan(plot, chart_id)?, plot)?;
    Ok(legend.entries[..kept]
        .iter()
        .map(|entry| plot.series()[entry.series].gray && steps[entry.series].is_none() && plot.layers().iter().any(|layer| matches!(layer.mark, Mark::Bars | Mark::BarLayer(_)) && layer.panels.iter().flatten().any(|datum| datum.series == entry.series)))
        .collect())
}

/// What each entry of `legend` draws beyond the swatch of a point mark's disc, a histogram's or a color bar's square or a line chart's disc, in
/// entry order (`None`: the strip's own swatch): nothing for those, and for a layered bar's top strip the bar's
/// square, a line layer's stroke or a scatter or area layer's circle, by the layer that paints the entry's series. A line
/// or area layer mixes the strip: its entries stroke, a colored scatter layer's circle and the
/// rest draw the bar's square stroked in their fill. Without one the strip is the bar's own, and only the circles
/// a scatter layer asks for (`circle_datums`) differ. A line chart's disc stroked in its own fill
/// (`LegendSymbol::Circle`) is placed by `line.rs`'s own right-strip rule (it reads the line stroke's overhang).
/// Solid lines differ by color alone, so a plot of them draws the strip's dots, however many layers paint it; a line palette
/// or a per-series dash (`style.dashes`) draws each series' own stroke. Otherwise a layered line's entries all take the family's
/// stroke (`base_glyph`: `Glyph::Line` beside a plain line layer, else `Glyph::ShortStroke`), a colored scatter layer's values
/// aside, which draw circles.
fn glyphs_of(plot: &Plane, legend: &Legend) -> Result<Vec<Option<Glyph>>, Diagnostic> {
    let glyphs = glyphs_by_mark(plot, legend)?;
    // A gray series a line draws keys as that line's light-ink dots, whatever else draws it.
    let dotted = |series: usize| plot.series()[series].gray && plot.layers().iter().any(|layer| matches!(layer.mark, Mark::Lines(_)) && layer.panels.iter().flatten().any(|datum| datum.series == series));
    if !legend.entries.iter().any(|entry| dotted(entry.series)) {
        return Ok(glyphs);
    }
    Ok(legend
        .entries
        .iter()
        .enumerate()
        .map(|(at, entry)| if dotted(entry.series) { Some(Glyph::LightInk) } else { glyphs.get(at).cloned().flatten() })
        .collect())
}

/// [`glyphs_of`] by the marks that paint each entry alone.
fn glyphs_by_mark(plot: &Plane, legend: &Legend) -> Result<Vec<Option<Glyph>>, Diagnostic> {
    let layers = plot.layers();
    // A scatter's dot layers draw the points' own disc.
    let dots_over_points = matches!(layers, [MarkLayer { mark: Mark::Points { .. }, .. }, over @ ..] if over.iter().all(|layer| matches!(layer.mark, Mark::Dots(_))));
    if dots_over_points || layers.iter().all(|layer| matches!(layer.mark, Mark::Points { .. } | Mark::Bins | Mark::Bars)) {
        return Ok(Vec::new());
    }
    let solid = |layer: &MarkLayer| match &layer.mark {
        Mark::Lines(LineStyle { dash: Dash::Solid, .. }) => true,
        Mark::Lines(LineStyle { dash: Dash::Authored(lengths), .. }) => lengths.is_empty(),
        _ => false,
    };
    if layers.len() > 1 && plot.line_palette().is_empty() && layers.iter().all(solid) {
        return Ok(Vec::new());
    }
    // A mixed plot's line entries each stroke (a line layer's `set_glyph`).
    if layers.len() == 1 && layers.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_))) {
        return Ok(match layers {
            [MarkLayer { mark: Mark::Lines(_), .. }] if !plot.line_palette().is_empty() => {
                let widest = plot.line_palette().iter().map(|style| style.width).fold(0.0, f64::max);
                legend.entries.iter().map(|entry| Some(Glyph::Palette { layer: 0, series: entry.series, widest, slot: None })).collect()
            }
            [MarkLayer { mark: Mark::Lines(LineStyle { dash: Dash::PerSeries(lists), .. }), .. }] => legend.entries.iter().map(|entry| Some(Glyph::Dash(lists[entry.series].clone()))).collect(),
            _ => Vec::new(),
        });
    }
    let mixed = layers.iter().any(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_)));
    // Every circle of a strip with an area layer draws at the last area layer's opacity (`shared_area_opacity`).
    let faded = layers.iter().rev().find_map(|layer| match &layer.mark {
        Mark::Areas(area) => Some(area.opacity),
        _ => None,
    });
    // An entry's glyph is keyed by its label: the labels a line layer paints as a stroke, outranking a circle, which
    // outranks the bars' square (`set_glyph`).
    let line_based = matches!(layers.first(), Some(MarkLayer { mark: Mark::Lines(_), .. }));
    let area_based = matches!(layers.first(), Some(MarkLayer { mark: Mark::Areas(_), .. }));
    let plain_line_layer = layers.iter().skip(1).any(|layer| matches!(layer.mark, Mark::Lines(_)));
    let line_layer = layers.iter().skip(1).any(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_)));
    let bar_layer = layers.iter().skip(1).any(|layer| matches!(layer.mark, Mark::BarLayer(_)));
    let grouped_base = layers.first().is_some_and(|base| base.panels.iter().flatten().map(|datum| datum.series).collect::<std::collections::HashSet<_>>().len() > 1);
    let stroked: Vec<&str> = layers.iter().filter(|layer| matches!(layer.mark, Mark::Lines(_))).flat_map(|layer| layer.panels.iter().flatten()).map(|datum| plot.series()[datum.series].display.as_str()).collect();
    legend
        .entries
        .iter()
        .map(|entry| {
            // The last DASHED line layer to paint an entry's label names its pattern (`set_dash`, which only a dashed layer calls).
            let mut dashed = layers.iter().filter(|layer| layer.panels.iter().flatten().any(|datum| plot.series()[datum.series].display == entry.label)).filter_map(|layer| match &layer.mark {
                Mark::Lines(LineStyle { dash: Dash::Authored(lengths), .. }) if !lengths.is_empty() => Some(lengths),
                _ => None,
            });
            let paints = |mark: fn(&Mark) -> bool| layers.iter().filter(|layer| mark(&layer.mark)).any(|layer| layer.panels.iter().flatten().any(|datum| datum.series == entry.series));
            let unpainted_base = matches!(layers.first(), Some(MarkLayer { mark: Mark::Bars, panels, .. }) if panels.iter().all(Vec::is_empty)) && !layers.iter().any(|layer| layer.panels.iter().flatten().any(|datum| datum.series == entry.series));
            if unpainted_base {
                // A bar base with no rows keeps its series' entry, drawn as the bars' square.
                Ok(mixed.then_some(Glyph::Square))
            } else if let Some(lengths) = dashed.next_back() {
                Ok(Some(Glyph::Dash(lengths.clone())))
            } else if line_based && (paints(|mark| matches!(mark, Mark::BarLayer(_))) || layers.iter().skip(1).any(|layer| matches!(layer.mark, Mark::BarLayer(_)) && layer.name == entry.label && layer.panels.iter().all(Vec::is_empty))) {
                // A bar layer's entry is the bars' own square, stroked in its fill, beside the line's strokes.
                Ok(Some(Glyph::Square))
            } else if line_based {
                // Every entry of a layered line, a dot layer's included, takes the family's stroke (`base_glyph`), but for the values
                // of a colored scatter layer, which draw circles.
                // A label a line layer also paints strokes: a stroke outranks a circle whatever the layer order.
                let layer_stroked = layers.iter().skip(1).filter(|layer| matches!(layer.mark, Mark::Lines(_))).any(|layer| layer.panels.iter().flatten().any(|datum| plot.series()[datum.series].display == entry.label));
                Ok(Some(if legend.circles.contains(&entry.series) && !layer_stroked {
                    Glyph::Circle(faded.unwrap_or(1.0))
                } else if grouped_base && !line_layer && !bar_layer {
                    // A grouped base with no line or bar layer keeps its circle glyphs (`base_glyph`).
                    Glyph::Disc
                } else if plain_line_layer {
                    Glyph::Line
                } else {
                    Glyph::ShortStroke
                }))
            } else if stroked.contains(&entry.label.as_str()) {
                Ok(Some(Glyph::Line))
            } else if legend.circles.contains(&entry.series) {
                Ok(Some(if mixed { Glyph::Circle(faded.unwrap_or(1.0)) } else { Glyph::Disc }))
            } else if matches!(layers.first(), Some(MarkLayer { mark: Mark::Points { .. }, .. })) && layers.iter().skip(1).any(|layer| matches!(layer.mark, Mark::BarLayer(_)) && layer.panels.iter().flatten().any(|datum| datum.series == entry.series)) {
                // A bar layer over the points names its series by the bars' own square, unstroked beside no line or area layer.
                let border = layers.iter().skip(1).find_map(|layer| match &layer.mark {
                    Mark::BarLayer(bars) if layer.panels.iter().flatten().any(|datum| datum.series == entry.series) => Some(bars.bars.outline.as_ref().map_or("none", |(color, _)| color.as_str())),
                    _ => None,
                });
                Ok(Some(match border {
                    // A category y's colorless legend strokes each bar layer's square in the bars' own border (`LegendSymbol::Square`).
                    Some(border) if !mixed && matches!(plot.y()[0].kind, bind::bound::ScaleKind::Point { .. }) => Glyph::Bordered(border.to_string()),
                    _ if mixed => Glyph::Square,
                    _ => Glyph::FilledSquare,
                }))
            } else if paints(|mark| matches!(mark, Mark::Dots(_))) && !paints(|mark| matches!(mark, Mark::Bars | Mark::BarLayer(_))) {
                // A dot layer's entry is its dot.
                Ok(Some(Glyph::Circle(1.0)))
            } else if paints(|mark| matches!(mark, Mark::Bars | Mark::BarLayer(_))) {
                Ok(mixed.then_some(Glyph::Square))
            } else if let Some(opacity) = layers.iter().skip(1).find_map(|layer| match &layer.mark {
                Mark::Areas(area) if layer.panels.iter().flatten().any(|datum| datum.series == entry.series) => Some(area.opacity),
                _ => None,
            }) {
                // An area layer over the points names its series by a circle at the fill's opacity beside the points' discs.
                Ok(Some(Glyph::Circle(opacity)))
            } else if paints(|mark| matches!(mark, Mark::Points { .. })) {
                // The points' own entry beside an area layer's keeps its full-strength ring; beside bars it stays the plain unstroked swatch.
                Ok(layers.iter().any(|layer| matches!(layer.mark, Mark::Areas(_))).then_some(Glyph::Circle(1.0)))
            } else if area_based {
                // An area's own entry is its disc, whatever the layers' entries draw beside it.
                Ok(Some(Glyph::Disc))
            } else if let Some(idle) = layers.iter().skip(1).find(|layer| layer.panels.iter().all(Vec::is_empty)) {
                // A layer none of whose rows place draws nothing, yet its entries (its name, or the colors its rows carry) keep the glyph its mark would have drawn.
                match idle.mark {
                    Mark::Lines(_) => Ok(Some(Glyph::Line)),
                    Mark::BarLayer(_) => Ok(mixed.then_some(Glyph::Square)),
                    Mark::Dots(_) => Ok(Some(Glyph::Circle(1.0))),
                    _ => Err(diag::err_internal(format!("the legend entry {:?} is painted by no mark layer", entry.label))),
                }
            } else {
                Err(diag::err_internal(format!("the legend entry {:?} is painted by no mark layer", entry.label)))
            }
        })
        .collect::<Result<Vec<_>, Diagnostic>>()
        .map(|glyphs| {
            // A line palette draws a line's stroke entry in its series' slot style (`with_line_styles`).
            let widest = plot.line_palette().iter().map(|style| style.width).fold(0.0, f64::max);
            glyphs
                .into_iter()
                .zip(&legend.entries)
                .map(|(glyph, entry)| match glyph {
                    Some(Glyph::Line) if !plot.line_palette().is_empty() => {
                        // A label the base paints reads the base's slot, else the first line layer that paints it (`legend_slot_map`: first wins).
                        let painted_by = |index: usize, layer: &MarkLayer| {
                            layer.panels.iter().flatten().find(|datum| plot.series()[datum.series].display == entry.label).map(|datum| (index, datum.series))
                        };
                        let owner = layers.iter().enumerate().skip(1).any(|(_, layer)| matches!(layer.mark, Mark::Lines(_)) && painted_by(0, layer).is_some());
                        // A lone measure's series is keyed by its fill, so a layer that reads its
                        // label has the label to itself.
                        let base_series: std::collections::HashSet<usize> = layers.first().into_iter().flat_map(|base| base.panels.iter().flatten()).map(|datum| datum.series).collect();
                        let base_named = base_series.len() > 1 || base_series.iter().any(|series| matches!(plot.series()[*series].key, bind::bound::SeriesKey::Value(_)));
                        let found = layers.first().filter(|_| base_named).and_then(|base| painted_by(0, base)).or_else(|| layers.iter().enumerate().skip(1).filter(|(_, layer)| matches!(layer.mark, Mark::Lines(_))).find_map(|(index, layer)| painted_by(index, layer)));
                        match found.filter(|_| owner) {
                            Some((layer, series)) => Some(Glyph::Palette { layer, series, widest, slot: None }),
                            None => glyph,
                        }
                    }
                    other => other,
                })
                .collect()
        })
}

/// Whether the plot's base layer is bars: only a bar family draws a forced top strip ahead of the plot, a line's
/// (`layered`, `multiples:`) follows it like an authored one.
fn bar_based(plot: &Plane) -> bool {
    plot.layers().first().is_some_and(|layer| layer.mark == Mark::Bars)
}

/// Whether the plot's marks are bars alone.
fn bars_only(plot: &Plane) -> bool {
    plot.layers().iter().all(|layer| layer.mark == Mark::Bars)
}

/// Whether the plot's color bar names its series in a row above the plot rather than a stack's column.
fn bar_row(plot: &Plane) -> bool {
    bars_only(plot) && !piled(plot)
}

/// Whether the plot's bars pile up in a stack, whose legend is a column beside the plot.
fn piled(plot: &Plane) -> bool {
    plot.mark_style().bars.as_ref().is_some_and(|bars| bars.stack.is_some())
}

/// How far a swatch reaches from the center of its cell, sideways and above and below it: the
/// disc a filled mark's entry draws (`half_extent_x` and `extent_y` of `legend_grid`), or a ring's own
/// symbol and stroke.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    x: f64,
    up: f64,
    down: f64,
    /// A stroke glyph (`LegendSymbol::Stroke`), which collapses the swatch cell to the font size.
    stroke: bool,
    /// A disc stroked [`THIN_STROKE`] wide (`LegendSymbol::ThinCircle`), which narrows the swatch cell.
    thin: bool,
    /// A dash segment's length (`LegendSymbol::Dash`), which sizes the swatch cell to hold it.
    dash: Option<f64>,
    /// A pattern key (`LegendSymbol::PatternKey`), which widens the swatch column to hold the key's width.
    key: bool,
}

impl Reach {
    const BARE: Reach = Reach { x: 0.0, up: 0.0, down: 0.0, stroke: false, dash: None, thin: false, key: false };

    /// A filled symbol of side `size`: its half side, whatever the symbol (`FilledGlyph`).
    const fn filled(size: f64) -> Reach {
        Reach { x: size / 2.0, up: size / 2.0, down: size / 2.0, ..Reach::BARE }
    }
    /// The disc of side `size` and its stroke.
    const fn stroked(size: f64) -> Reach {
        Reach { x: size / 2.0 + STROKE, up: size / 2.0 + STROKE, down: size / 2.0 + STROKE, ..Reach::BARE }
    }
    /// A line layer's glyph, the segment `M-10,0L10,0` at [`LINE_STROKE`] (twice `size` long): `boundStroke` grows its bounds by the
    /// stroke's full width along it and its half across (`stroke_half_extent`).
    const fn line(size: f64) -> Reach {
        Reach { x: size + LINE_STROKE, up: LINE_STROKE / 2.0, down: LINE_STROKE / 2.0, stroke: true, ..Reach::BARE }
    }
    /// A short stroke's glyph, the segment `M-5,0L5,0` at [`STROKE`] (`size` long), bounded as [`Reach::line`] is.
    const fn short_line(size: f64) -> Reach {
        Reach { x: size / 2.0 + STROKE, up: STROKE / 2.0, down: STROKE / 2.0, ..Reach::BARE }
    }
    /// The disc of side `size` under [`THIN_STROKE`].
    const fn thin(size: f64) -> Reach {
        Reach { x: size / 2.0 + THIN_STROKE, up: size / 2.0 + THIN_STROKE, down: size / 2.0 + THIN_STROKE, thin: true, ..Reach::BARE }
    }

    /// A `symbol` of side `size` and the stroke around it (`LegendSymbol::Glyph` and `Ring`).
    fn ringed(symbol: VegaSymbol, size: f64) -> Reach {
        Reach::ringed_at(symbol, size * size)
    }

    /// `symbol` drawn at `area`, and the stroke around it.
    fn ringed_at(symbol: VegaSymbol, area: f64) -> Reach {
        let Extents { x, up, down } = symbol.extents(area);
        Reach { x: x + STROKE, up: up + STROKE, down: down + STROKE, ..Reach::BARE }
    }
}

/// A line layer's legend glyph: the segment `M-10,0L10,0` (`VEGA_STROKE_SYMBOL_SIZE`, 400) stroked at 2
/// (`LegendSymbol::Stroke(2.0)`).
const LINE_STROKE: f64 = 2.0;
/// The width a point on a line entry paints, ring included: the legend's own proportion to [`LINE_STROKE`], whatever the
/// plot's point size.
const POINT_ACROSS: f64 = 6.8;
/// A hollow point's ring.
const POINT_RING: f64 = 1.75;

/// A pattern key's left edge sits where the 10 px square's does: 5 px left of the cell center.
const PATTERN_KEY_LEFT: f64 = 5.0;


/// `legend_grid` over `entries` at `font_size`: per grid slot, its label advance and the reach of its swatch.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    /// The swatch cell's side.
    pub size: f64,
    /// The label's x within the cell: `size + labelOffset`.
    pub label_x: f64,
    /// Each column's left.
    pub col_x: Vec<f64>,
    /// Each row's top.
    pub rows: Vec<f64>,
    pub height: f64,
    /// The entries' ink width: the widest `col_x + label_x + width`, unceiled.
    pub width: f64,
}

/// `legend_wrap_columns` over the entries' full `widths`: none when one row of them fits `width` (`legend_row_fits`: each entry but
/// the last counts its ceiled width and the `gap`, the sum ceiled), else the most columns whose cells (as wide as the widest entry,
/// ceiled) and gaps fit, at most `compact` and never fewer than one. `extra` is the width the box's padding and border add around the
/// entries, once per side.
pub fn wrap(widths: &[f64], gap: f64, width: f64, compact: usize, extra: f64) -> Option<usize> {
    let (last, rest) = widths.split_last()?;
    if (rest.iter().map(|w| w.ceil() + gap).sum::<f64>() + last).ceil() + extra <= width {
        return None;
    }
    let cell = widths.iter().copied().fold(0.0, f64::max).ceil();
    let fitted = ((width - extra + gap) / (cell + gap)).floor() as usize;
    Some(fitted.min(compact).min(widths.len()).max(1))
}

/// The cell is the default symbol and its stroke, at least the font size; `columns` is how many columns the
/// slots fill row by row (0 is one row of them all). A row is as tall as its swatches or label text reach
/// (`y1`, `y2` of `legend_grid`), a row a `ROW_PADDING` and the part of its top above the cell from the
/// last, a column an `entry_gap` (and its swatches' overhang behind the cell) past the widest label of
/// the last, and only a grid of several columns centers its first row. `overflow` is the slot of Vega's
/// `Overflow` note, which `legend_grid` bounds as a stroked symbol whose label alone is its width.
pub fn grid(font_size: f64, label_offset: f64, (entry_gap, symbol_size): (f64, f64), entries: &[(f64, Reach)], columns: usize, overflow: Option<usize>) -> Grid {
    // A stroke glyph among the entries collapses the cell to the font size, unless a dash segment
    // among them sets it to hold the longest (`widest_dash`).
    let stroke = if entries.iter().any(|(_, reach)| reach.thin) { THIN_STROKE } else { STROKE };
    let size = match entries.iter().filter_map(|(_, reach)| reach.dash).reduce(f64::max) {
        Some(len) => crate::dash::swatch_cell(len, font_size),
        None if entries.iter().any(|(_, reach)| reach.stroke) => font_size + 2.0 * (symbol_size - SQUARE).max(0.0),
        None => cell(symbol_size * symbol_size, stroke, font_size),
    };
    let key_extra = if entries.iter().any(|(_, reach)| reach.key) { (library::KEY_W - SQUARE) * symbol_size / SQUARE } else { 0.0 };
    let label_x = size + key_extra + label_offset;
    if entries.is_empty() {
        return Grid { size, label_x, col_x: Vec::new(), rows: Vec::new(), height: 0.0, width: 0.0 };
    }
    let noted: Vec<(f64, Reach)> = entries.iter().enumerate().map(|(slot, &(width, reach))| if overflow == Some(slot) { (width - label_x, Reach::stroked(symbol_size)) } else { (width, reach) }).collect();
    sized_grid(font_size, label_x - size, entry_gap, &noted, &vec![size; noted.len()], columns)
}

/// A swatch cell's side for a symbol of `area`: the symbol and its stroke, at least the font size.
fn cell(area: f64, stroke: f64, font_size: f64) -> f64 {
    (area.sqrt() + stroke).ceil().max(font_size)
}

/// [`grid`] over entries whose cells differ (`cells`, one side per entry: a size legend's symbols grow with
/// their value). Every entry centers in the widest cell, so labels start at one x. `entries` is not empty.
fn sized_grid(font_size: f64, label_offset: f64, entry_gap: f64, entries: &[(f64, Reach)], cells: &[f64], columns: usize) -> Grid {
    let n = entries.len();
    let size = cells.iter().copied().fold(0.0, f64::max);
    let text_top = |slot: usize| cells[slot] / 2.0 + (0.3 * font_size).round() - (0.8 * font_size).round();
    let label_x = size + label_offset;
    let columns = if columns == 0 { n } else { columns.min(n) };
    let rows = n.div_ceil(columns);
    let behind = |edge: f64| if edge < 0.0 { (-edge).ceil() } else { 0.0 };
    let row_of = |row: usize| (row * columns..n).take(columns);
    let column_of = |col: usize| (col..n).step_by(columns);
    let top = |row: usize| row_of(row).map(|slot| (cells[slot] / 2.0 - entries[slot].1.up).min(text_top(slot))).fold(f64::INFINITY, f64::min);
    let bottom = |row: usize| row_of(row).map(|slot| (cells[slot] / 2.0 + entries[slot].1.down).max(text_top(slot) + font_size)).fold(f64::NEG_INFINITY, f64::max);
    let mut col_x = vec![0.0; columns];
    for col in 1..columns {
        let last = column_of(col - 1).map(|slot| (label_x + entries[slot].0).ceil()).fold(0.0, f64::max);
        let overhang = column_of(col).map(|slot| behind(cells[slot] / 2.0 - entries[slot].1.x)).fold(0.0, f64::max);
        col_x[col] = col_x[col - 1] + entry_gap + overhang + last;
    }
    let first = if columns == 1 { 0.0 } else { (bottom(0).ceil() - bottom(0)) / 2.0 };
    let mut row_y = vec![first; rows];
    let mut at = 0.0;
    for (row, y) in row_y.iter_mut().enumerate().skip(1) {
        at += ROW_PADDING + behind(top(row)) + bottom(row - 1).ceil();
        *y = at;
    }
    let height = (row_y[rows - 1] + bottom(rows - 1)).ceil();
    let width = entries.iter().enumerate().map(|(slot, (width, _))| col_x[slot % columns] + label_x + width).fold(0.0, f64::max);
    Grid { size, label_x, col_x, rows: row_y, height, width }
}

/// The band a title takes: `titleFontSize + titlePadding` over entries, the title's own ink (clipped at the origin)
/// when there are none.
pub fn title_band(width: f64, size: f64, bare: bool) -> f64 {
    if bare { text_ink(0.0, 0.0, width, size, "left", "top").y2 } else { size + TITLE_PADDING }
}

/// The legend box: `ceil(max(title, entries))` wide, the entries under a band of
/// `titleFontSize + titlePadding` when titled (`legend_from_widths`).
pub fn boxed((entries_w, entries_h): (f64, f64), bare: bool, title: Option<(f64, f64)>) -> (f64, f64, f64) {
    let (width, band) = title.map_or((0.0, 0.0), |(width, size)| (width, title_band(width, size, bare)));
    (entries_w.max(width).ceil(), band + entries_h, band)
}

/// What a family's legend cuts at Vega's `labelLimit`/`titleLimit`: a line
/// or scatter legend cuts both, a bar's cuts its labels and leaves its title whole, and a heatmap's, histogram's or map's
/// cuts neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    Nothing,
    Labels,
    LabelsAndTitle,
}

/// How a folded legend's closing "+N more" note is laid out: it draws no swatch and its label starts at the column's
/// edge either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Note {
    None,
    /// Vega's own `Overflow` symbol (a map's legend): bounded as a stroked symbol, its label alone its width.
    Overflow,
}

/// A legend entry whose click writes the board variable the chart's link names (`crate::selected::LegendLink`).
#[derive(Debug, Clone, PartialEq)]
pub struct EntryLink {
    /// The entry's series' own href, or the one that clears the variable when the entry names the held series.
    pub href: String,
    /// Set when the held series is another.
    pub recede: Option<Recede>,
}

/// How the entries fill the grid: `columns` of them per row (0 is every entry in one row), and whether a
/// vertical legend fills its columns top to bottom (`entry_columns`, `legend_from_widths`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flow {
    pub columns: usize,
    pub vertical: bool,
}

/// Why a strip does not lay out; each caller words the ones it can reach.
pub enum Unfit {
    Empty,
    /// Taller than the card it was asked to fit.
    TooTall,
    Failed(Diagnostic),
}

impl Unfit {
    /// The refusal the cartesian side legend gives.
    pub fn side(self) -> Diagnostic {
        match self {
            Unfit::Empty => Diagnostic::refused("a side legend with no entries is not supported"),
            Unfit::TooTall => Diagnostic::refused("a side legend taller than its card is not supported"),
            Unfit::Failed(error) => error,
        }
    }
}

impl From<Diagnostic> for Unfit {
    fn from(error: Diagnostic) -> Self {
        Unfit::Failed(error)
    }
}

/// The box behind a legend (`background`, `opacity`, `border`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Backdrop {
    fill: String,
    opacity: f64,
    border: board_model::primitives::BorderStyle,
    /// A floating legend paints its box whatever its color.
    floats: bool,
}

impl Backdrop {
    pub(crate) fn of(base: &LegendStyleBase, floats: bool) -> Self {
        Self { fill: base.background.as_str().to_string(), opacity: base.opacity.get(), border: base.border.clone(), floats }
    }

    /// Whether the box paints: not when it is the canvas's own fill with no border, unless it floats. A `background` left at `theme.background` is the
    /// canvas by name.
    pub(crate) fn paints(&self, canvas: &str) -> bool {
        self.floats || self.border.width > 0.0 || !(self.fill == "theme.background" || self.fill.eq_ignore_ascii_case(canvas))
    }

    /// The color the legend's fill names: the canvas when it is left at `theme.background`.
    fn ground<'a>(&'a self, canvas: &'a str) -> &'a str {
        if self.fill == "theme.background" { canvas } else { &self.fill }
    }

    pub(crate) fn node(&self, size: (f64, f64), at: (f64, f64)) -> Node {
        let border = BoxBorder {
            width: self.border.width,
            color: self.border.color.as_str(),
            radius: self.border.radius,
            dash_array: self.border.dash_array.as_deref(),
            line_cap: self.border.line_cap.as_ref().map(|cap| cap.as_str()),
            dash_offset: self.border.dash_offset,
        };
        box_node(&self.fill, self.opacity, &border, size, at)
    }
}

/// The space between a legend's entries and its box's edge: its `padding` (`auto` is none beside the plot and
/// [`bind::constants::LEGEND_OVERLAID_PADDING_PX`] on a floating legend) and its border's width (`LegendConfig::inset`).
pub(crate) fn inset(base: &LegendStyleBase, floats: bool) -> f64 {
    let padding = match base.padding {
        Engine::Value(padding) => padding.get(),
        Engine::Rule(_) if floats => bind::constants::LEGEND_OVERLAID_PADDING_PX,
        Engine::Rule(_) => 0.0,
    };
    padding + base.border.width
}

/// A laid-out side legend, in plot-local coordinates once placed.
#[derive(Debug, Clone, PartialEq)]
pub struct SideLegend {
    side: LegendEdge,
    labels: Ink,
    title: Option<(Ink, String)>,
    /// The title's measured width, 0 with no title.
    title_width: f64,
    entries: Vec<(String, String)>,
    /// What each entry's label measures, drawn.
    label_widths: Vec<f64>,
    /// Per entry, whether its bars draw hollow (`bind::bound::Series::gray`): its swatch is the canvas under an outline in the entry's color.
    hollow: Vec<bool>,
    /// Per entry, what its click sets and how it is marked (`bind::legend_view::Press`); empty for a legend that
    /// hides no series, an entry with none a lone series.
    clicks: Vec<Option<Press>>,
    /// Per entry, how far it recedes toward the canvas: its series is not held by the variable its click sets.
    recedes: Vec<Option<Recede>>,
    /// Per entry, the link its click follows when the chart's link writes a board variable from its color, and
    /// how it recedes; empty for a legend that links nowhere.
    links: Vec<Option<EntryLink>>,
    /// Whether each label carries its series name as its join key.
    stamps_series: bool,
    /// Whether the entries run down a column rather than along a row.
    vertical: bool,
    /// The view the board holds on the chart, which a click on an entry sets and a clear control undoes; `None` for a
    /// legend that hides no series.
    view: Option<LegendView>,
    grid: Grid,
    /// The entry each grid slot draws: legend order, except a vertical legend over several columns, which
    /// fills column by column (`legend_from_widths`).
    order: Vec<usize>,
    /// The entry that is the "+N more" note a folded legend closes on: no swatch, its label at the column's edge.
    note: Option<usize>,
    /// The entries that note stands for, which its hover lists.
    hidden: Vec<MoreSeries>,
    width: f64,
    band: f64,
    /// The stroke color of each swatch; none draws the bare disc (`LegendSymbol::StrokedCircle` or
    /// `FilledCircle`).
    stroke: Option<String>,
    swatch: Swatch,
    /// The side of the glyph box (`symbol.size`).
    size: f64,
    /// The width of the knockout outline under each label (`label.halo`); 0 draws none.
    halo: f64,
    /// The space between the entries and the box's edge: the `padding` and the border's width.
    pad: f64,
    /// The gap between two columns of entries (`entry_gap`).
    entry_gap: f64,
    /// The box behind the legend, painted when it is not the canvas's own fill or has a border.
    backdrop: Backdrop,
    /// What each entry draws on a layered bar's strip, in entry order, `None` for the swatch; empty where every
    /// entry draws the swatch.
    glyphs: Vec<Option<Glyph>>,
    /// What drawing a legend folded for want of room warns; a layout tried and dropped warns nothing.
    fold_warning: Option<Diagnostic>,
    /// The point over each entry's stroke ([`pointed`]).
    points: Vec<Option<LegendPoint>>,
    /// The strokes of a line palette in slot order, which a [`Glyph::Palette`] entry draws one of.
    line_styles: Vec<crate::plot::line_styles::PaletteLineStyle>,
    /// A row legend that reverses a pile: the pile's series top down, as a column lists them, which the hover box reads.
    pile: Option<String>,
    /// The canvas the palette's inline strokes draw in, set with the slots.
    line_canvas: String,
    /// Whether the strip is drawn ahead of the plot's own group, at the card's coordinates: a
    /// bar's, and any top strip.
    ahead_of_plot: bool,
    /// The columns a top strip wrapped into on a card too narrow for one row (`legend_wrap_columns`); `None` for one row.
    wrapped: Option<usize>,
    /// Where the legend stands along its edge, or whether it floats at the edge's corner instead of reserving a strip.
    placement: Placement,
    /// The corners a floating legend tries in order ([`bind::legend_position::corners`]); its own placement for any other.
    corners: Vec<(LegendEdge, LegendAlign)>,
    /// Per entry, the untruncated name of a label cut at its limit, which rides the label as its hover title; empty where none is cut.
    full: Vec<Option<String>>,
    /// A sectioned legend's headings and where each slot's entry stands, which replace the grid's rows and columns.
    blocks: Option<Blocks>,
}

/// Where a sectioned legend's headings and entries stand, from the box's content corner.
#[derive(Debug, Clone, PartialEq)]
struct Blocks {
    ink: Ink,
    /// Each heading's text, its measured width and its corner.
    heads: Vec<(String, f64, (f64, f64))>,
    /// Each slot's cell corner.
    spots: Vec<(f64, f64)>,
}

/// What an entry of a layered bar's strip draws: the bar's own square (`LegendSymbol::SquareInFill`), a
/// line layer's stroke (`LegendSymbol::Stroke(2.0)`), a dashed line's own pattern as a segment (`LegendSymbol::Dash`; an
/// empty list is a solid segment of the line glyph's length), or a scatter layer's circle: stroked in its own fill beside a
/// line layer (`LegendSymbol::FadedCircle`), in the strip's border without one (`LegendSymbol::BorderedCircle`).
#[derive(Debug, Clone, PartialEq)]
enum Glyph {
    Square,
    /// A bar layer's square stroked in the bars' own border color.
    Bordered(String),
    /// A bar layer's square beside no stroke: filled, with no stroke of its own (`LegendSymbol::FilledSquare`).
    FilledSquare,
    Line,
    /// The line family's own entry where its layers draw no stroke of their own (`LegendSymbol::ShortStroke`): the default
    /// symbol's width of segment at the strip's stroke.
    ShortStroke,
    Dash(Vec<f64>),
    /// A gray line's key: a segment of its light-ink dither (`dash::light_ink_swatch`).
    LightInk,
    /// A line palette's stroke style, the segment drawn in the style of `series`' slot (`LegendSymbol::LineStyle`); `widest` is the
    /// palette's widest style, which sizes the cell (`LegendSymbol::Stroke`). `slot` is set once the plot's lines are placed.
    Palette { layer: usize, series: usize, widest: f64, slot: Option<usize> },
    Circle(f64),
    Disc,
    /// A pattern fill's key: a [`library::KEY_W`] by [`library::KEY_H`] rect painted with the key tile.
    PatternKey,
    /// What the author's `legend.symbol_shape` or `symbol_fill: false` makes the entry draw.
    Authored(Authored),
}

/// How an authored glyph is painted (`LegendSymbol::BorderedGlyph`, `FilledGlyph`, `Ring`).
#[derive(Debug, Clone, PartialEq)]
enum Inking {
    /// The entry's fill under the mark's own border: a bordered disc's authored shape.
    Bordered(String),
    /// The entry's fill alone: a stroke-less mark's authored shape.
    Bare,
    /// The shape stroked in the entry's color over its fill, or over `transparent` when `symbol_fill` is false.
    Ring { hollow: bool },
}

/// The glyph an entry draws once the author sets `legend.symbol_shape`, or hollows the entry's own symbol with
/// `legend.symbol_fill: false` (`authored_glyph`): Vega's symbol at the legend's size, its opacity and how it is inked.
#[derive(Debug, Clone, PartialEq)]
struct Authored {
    symbol: VegaSymbol,
    inking: Inking,
    opacity: f64,
}

/// The one law of an authored legend glyph: a named `symbol_shape` replaces whatever the entry drew, at full opacity; a
/// hollow `symbol_fill` reshapes only an entry that is a square or a disc (`own`: its symbol and opacity); else it keeps its own.
pub fn authored_symbol(named: Option<VegaSymbol>, hollow: bool, own: Option<(VegaSymbol, f64)>) -> Option<(VegaSymbol, f64)> {
    match named {
        Some(symbol) => Some((symbol, 1.0)),
        None if hollow => own,
        None => None,
    }
}

impl Authored {
    fn attrs(&self, fill: &str) -> Attrs {
        let miter = |attrs: Attrs| attrs.set_if(miter_limit(self.symbol).is_some(), "stroke-miterlimit", miter_limit(self.symbol).unwrap_or_default());
        match &self.inking {
            Inking::Bare => Attrs::new().set("fill", fill).num("stroke-width", STROKE),
            Inking::Bordered(border) => miter(Attrs::new().set("fill", fill).set("stroke", border.as_str()).num("stroke-width", STROKE)),
            Inking::Ring { hollow } => miter(Attrs::new().set("fill", if *hollow { "transparent" } else { fill }).set("stroke", fill).num("stroke-width", STROKE)).num("opacity", self.opacity),
        }
    }

    fn reach(&self, size: f64) -> Reach {
        match self.inking {
            Inking::Bare => {
                let Extents { x, up, down } = self.symbol.extents(size * size);
                Reach { x, up, down, ..Reach::filled(size) }
            }
            _ => Reach::ringed(self.symbol, size),
        }
    }

    /// What `entry` draws under `base`'s authored shape and fill, `None` where it keeps its own glyph. A shape replaces whatever
    /// the entry drew; a hollow fill only reshapes the symbols that are a square or a disc.
    fn of(base: &LegendStyleBase, swatch: &Swatch, stroke: Option<&str>, entry: usize, glyph: Option<&Glyph>) -> Option<Glyph> {
        let hollow = base.symbol.fill == Engine::Value(false);
        let named = match &base.symbol.shape {
            Engine::Value(shape) => Some(VegaSymbol::from_name(shape.as_str()).expect("a symbol shape names a Vega symbol")),
            _ => None,
        };
        let own = match glyph {
            Some(Glyph::Square | Glyph::Bordered(_) | Glyph::FilledSquare) => Some((VegaSymbol::Square, 1.0)),
            Some(Glyph::Circle(opacity)) => Some((VegaSymbol::Circle, *opacity)),
            Some(Glyph::Disc) | None if swatch.ring.is_some() => None,
            Some(Glyph::Disc) | None if swatch.rect => Some((VegaSymbol::Square, 1.0)),
            Some(Glyph::Disc) | None => Some((swatch.symbol_at(entry), 1.0)),
            Some(Glyph::Line | Glyph::ShortStroke | Glyph::Dash(_) | Glyph::LightInk | Glyph::Palette { .. } | Glyph::PatternKey | Glyph::Authored(_)) => None,
        };
        let (symbol, opacity) = authored_symbol(named, hollow, own)?;
        let disc = matches!(glyph, Some(Glyph::Disc) | None) && !swatch.rect && swatch.ring.is_none() && !swatch.own_stroke;
        let inking = match (disc, stroke) {
            (true, Some(border)) => Inking::Bordered(border.to_string()),
            (true, None) if swatch.bare && named.is_some() => Inking::Bare,
            _ => Inking::Ring { hollow },
        };
        Some(Glyph::Authored(Authored { symbol, inking, opacity }))
    }
}

impl Glyph {
    fn reach(&self, size: f64) -> Reach {
        let scale = size / SQUARE;
        match self {
            Glyph::Square | Glyph::Bordered(_) | Glyph::Circle(_) | Glyph::Disc => Reach::stroked(size),
            Glyph::FilledSquare => Reach::filled(size),
            Glyph::ShortStroke => Reach::short_line(size),
            Glyph::Line => Reach::line(size),
            Glyph::Palette { widest, .. } => Reach { x: size + widest, up: widest / 2.0, down: widest / 2.0, stroke: true, dash: None, thin: false, key: false },
            Glyph::Authored(authored) => authored.reach(size),
            Glyph::PatternKey => Reach { x: PATTERN_KEY_LEFT * scale, up: library::KEY_H * scale / 2.0 + 0.5, down: library::KEY_H * scale / 2.0 + 0.5, key: true, ..Reach::BARE },
            Glyph::Dash(lengths) => {
                let len = crate::dash::swatch_len(lengths) * scale;
                Reach { x: len / 2.0 + STROKE, up: STROKE / 2.0, down: STROKE / 2.0, dash: Some(len), ..Reach::BARE }
            }
            Glyph::LightInk => {
                let len = crate::dash::light_ink_swatch_len(scale);
                Reach { x: len / 2.0 + STROKE, up: STROKE / 2.0, down: STROKE / 2.0, dash: Some(len), ..Reach::BARE }
            }
        }
    }
}

/// The symbol every entry of a side legend draws, in its series' color: a filled mark's own symbol
/// (`LegendSymbol::FilledGlyph`; the disc when none is authored), or, for an unfilled mark, a ring of it
/// over the mark's interior (`LegendSymbol::Ring`), or a histogram's square (`LegendSymbol::Square`), a rect
/// where the others are paths.
#[derive(Debug, Clone, PartialEq)]
struct Swatch {
    symbol: VegaSymbol,
    /// The interior and opacity of an unfilled mark's ring.
    ring: Option<(String, f64)>,
    rect: bool,
    /// A line's disc is stroked in the entry's own fill.
    own_stroke: bool,
    /// The own-stroked disc is [`THIN_STROKE`] wide.
    thin: bool,
    /// Each entry's own symbol where a shape channel on the `color:` field rides this legend (`color_legend_glyph_names`);
    /// empty where every entry draws `symbol`.
    by_entry: Vec<VegaSymbol>,
    /// An authored `symbol_shape` over an unstroked disc draws the shape bare, with no ring (a map's `FilledShape`); a point
    /// mark's own filled disc rings it in the entry's color.
    bare: bool,
    /// A line layer colored by a number lists no entry of its own, but its stroke glyph still collapses the cells of the entries
    /// beside it to the font size.
    collapses: bool,
}

impl Swatch {
    const DISC: Swatch = Swatch { symbol: VegaSymbol::Circle, ring: None, rect: false, own_stroke: false, thin: false, by_entry: Vec::new(), bare: false, collapses: false };
    /// A square: a bar's or a histogram's, stroked in its border, or a heatmap's, filled with no stroke
    /// (`LegendSymbol::FilledSquare`).
    const SQUARE: Swatch = Swatch { symbol: VegaSymbol::Square, ring: None, rect: true, own_stroke: false, thin: false, by_entry: Vec::new(), bare: false, collapses: false };

    /// The swatch of the plot's point layer, a disc where it has none, and the stroke its symbol carries: a
    /// histogram's squares stroke in the bar's border. A shape channel's own symbols ride the shape legend
    /// (`color_legend_glyph_names`), so a side legend beside one draws the circle, unless the channel is the `color:`
    /// field (`ShapeScale::on_color`): then each entry draws its own series' symbol.
    fn of(plot: &Plane, legend: &Legend) -> (Swatch, Option<String>) {
        // A scatter layer over bars leaves the bars' strip as it is, but for the circles its entries ask for (`glyphs_of`).
        if bars_only(plot) || plot.layers().iter().all(|layer| matches!(layer.mark, Mark::Bars | Mark::BarLayer(_) | Mark::Dots(_))) {
            // Vega-Lite drops a bar's constant stroke from the swatches of a vertical facet in columns on shared
            // scales (`legend_swatch_stroke_is_fill`): each strokes in its own color.
            if plot.orient() == bind::bound::Orient::Vertical && matches!(plot.panels(), Panels::Grid(grid) if grid.cols().is_some() && grid.x() == Sharing::Shared && grid.y() == Sharing::Shared) && plot.layers().len() == 1 {
                return (Swatch { own_stroke: true, ..Swatch::SQUARE }, None);
            }
            let border = plot.mark_style().bars.as_ref().map(|bars| bars.swatch_stroke.clone());
            return (Swatch::SQUARE, border);
        }
        if let (Some(Mark::Bins), Some(style)) = (plot.layers().first().map(|layer| &layer.mark), plot.mark_style().bins.as_ref()) {
            return (Swatch::SQUARE, Some(style.border.clone()));
        }
        let Some((Mark::Points { shape, .. }, Some(style))) = plot.layers().first().map(|layer| (&layer.mark, plot.mark_style().points.as_ref())) else {
            let first = plot.layers().first().map(|layer| &layer.mark);
            // Panels on their own scales keep the line's symbol stroke (`render_facet`: `default_circle`).
            let columns = matches!(plot.panels(), Panels::Grid(grid) if grid.cols().is_some()) && !plot.panels_own_scales();
            return (Swatch { own_stroke: matches!(first, Some(Mark::Lines(_) | Mark::Areas(_))), thin: columns && matches!(first, Some(Mark::Lines(_))), ..Swatch::DISC }, None);
        };
        // A mirrored facet's invisible rule layer makes every entry a stroked disc, whatever the points' symbol
        // (`render_facet`: `default_symbol` is `LegendSymbol::Circle` beside a mirror).
        // A scatter beside a mirrored y axis draws the same ghost layer without panels, so the same stroked discs.
        let mirrored = match plot.panels() {
            Panels::Grid(grid) => grid.mirror(),
            Panels::Single => plot.axis_styles().y.first().is_some_and(|axis| axis.mirror),
        };
        if style.unfilled.is_none() && mirrored {
            return (Swatch { own_stroke: true, ..Swatch::DISC }, None);
        }
        let (symbol, by_entry) = match shape {
            Shape::Symbol(symbol) => (*symbol, Vec::new()),
            // Beside layers every entry draws the layers' plain disc.
            Shape::Channel(scale) if scale.on_color && plot.layers().len() == 1 => (VegaSymbol::Circle, legend.entries.iter().map(|entry| scale.symbol(entry.series)).collect()),
            Shape::Channel(_) => (VegaSymbol::Circle, Vec::new()),
        };
        (Swatch { symbol, ring: style.unfilled.as_ref().map(|Unfilled { interior, .. }| (interior.clone(), style.opacity)), rect: false, own_stroke: false, thin: false, by_entry, bare: false, collapses: false }, None)
    }

    fn symbol_at(&self, entry: usize) -> VegaSymbol {
        self.by_entry.get(entry).copied().unwrap_or(self.symbol)
    }

    fn reach(&self, entry: usize, stroked: bool, size: f64) -> Reach {
        match (&self.ring, stroked) {
            (Some(_), _) => Reach::ringed(self.symbol_at(entry), size),
            (None, true) => Reach::stroked(size),
            (None, false) if self.own_stroke && self.thin => Reach::thin(size),
            (None, false) if self.own_stroke => Reach::stroked(size),
            (None, false) => Reach::filled(size),
        }
    }
}

/// The point an entry's stroke runs through, for a line that draws points: the mark's own color and hollow interior.
#[derive(Debug, Clone, PartialEq)]
struct LegendPoint {
    color: Option<String>,
    ring: Option<String>,
}

/// `glyphs` where a line that draws points paints a stroke entry: the entry strokes at the full line glyph and takes the
/// point to draw over it, in entry order. A legend that tells line styles apart takes no point, which would cover them.
fn pointed(plot: &Plane, legend: &Legend, width: f64, glyphs: Vec<Option<Glyph>>) -> Result<(Vec<Option<Glyph>>, Vec<Option<LegendPoint>>), Diagnostic> {
    let layers = plot.layers();
    let mut glyphs = glyphs;
    let mut points = vec![None; legend.entries.len()];
    if glyphs.iter().any(|glyph| matches!(glyph, Some(Glyph::Dash(_) | Glyph::Palette { .. }))) {
        return Ok((glyphs, points));
    }
    for (at, entry) in legend.entries.iter().enumerate() {
        if !matches!(glyphs.get(at), Some(Some(Glyph::Line | Glyph::ShortStroke))) {
            continue;
        }
        let painter = layers.iter().enumerate().find_map(|(index, layer)| match &layer.mark {
            Mark::Lines(style) if layer.panels.iter().flatten().any(|datum| datum.series == entry.series || plot.series()[datum.series].display == entry.label) => Some((index, layer, style)),
            _ => None,
        });
        let Some((index, layer, style)) = painter else { continue };
        // A layer over bars has no density to follow.
        let metrics = matches!(layers[0].mark, Mark::Lines(_) | Mark::Areas(_)).then(|| Metrics::of_layer(plot, width, index)).transpose()?;
        let area = match index {
            0 => metrics.filter(|metrics| !metrics.labeled_only).and_then(|metrics| metrics.point),
            _ => layer.panels.iter().find(|datums| !datums.is_empty()).and_then(|datums| layer_point_area(style, datums, metrics.filter(|metrics| !metrics.labeled_only))),
        };
        if area.is_some_and(|area| area > 0.0) {
            glyphs[at] = Some(Glyph::Line);
            points[at] = Some(LegendPoint { color: style.point_color.clone(), ring: style.ring.clone() });
        }
    }
    Ok((glyphs, points))
}

/// `legend` with each run of [`Legend::top_down`] entries reversed within its section, the toggle's keys with them.
fn baseline_first(legend: &Legend) -> Legend {
    let mut read = legend.clone();
    let mut order: Vec<usize> = (0..read.entries.len()).collect();
    let mut ends: Vec<usize> = legend.sections.iter().scan(0, |at, section| { *at += section.len; Some(*at) }).collect();
    ends.push(order.len());
    let mut start = 0;
    for end in ends {
        for run in order[start..end].chunk_by_mut(|&a, &b| legend.top_down.contains(&legend.entries[a].series) == legend.top_down.contains(&legend.entries[b].series)) {
            if legend.top_down.contains(&legend.entries[run[0]].series) {
                run.reverse();
            }
        }
        start = end;
    }
    read.entries = order.iter().map(|&at| legend.entries[at].clone()).collect();
    if let Some(toggle) = read.toggle.as_mut() {
        toggle.keys = order.iter().map(|&at| toggle.keys[at].clone()).collect();
    }
    read
}

/// What a click on each entry of a legend that hides series sets, and how far the entry recedes while the board's view
/// hides its series.
fn entry_views(view: &LegendView, toggle: &Toggle) -> (Vec<Option<Press>>, Vec<Option<Recede>>) {
    (toggle.keys.iter().map(|key| view.press(key)).collect(), toggle.keys.iter().map(|key| view.recede_of(key)).collect())
}

pub(super) fn ink(font: &FontStyle) -> Result<Ink, Diagnostic> {
    let face = Face { family: font.family.as_ref().to_string(), features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(), size: font.size, weight: font.weight.clone(), color: font.color.as_ref().to_string(), italic: font.style == FontSlant::Italic };
    Ink::of(&face)
}

/// The strip an authored legend sits on, and its style.
fn strip(authored: &AuthoredLegend, top_strip: bool) -> (&LegendStyleBase, LegendEdge) {
    (&authored.style.base, edge_of(authored, top_strip))
}

/// The CSS family stack an authored legend's labels are set in.
pub(crate) fn label_family(authored: &AuthoredLegend) -> String {
    authored.style.base.label.element.font.family.as_ref().to_string()
}

/// The error a card of width `width` raises instead of drawing `plot`, which binds as a tiny card
/// draws it where it
/// raises above the tiny tier.
pub fn wide_error(plot: &Plane, width: f64) -> Option<&Diagnostic> {
    plot.wide_error().filter(|_| WidthTier::of(width) != WidthTier::Tiny)
}

/// The plane a card of width `width` draws: `plot` itself, or the one that names its series in a legend where a tiny card
/// has no room for a rail and where a horizontal stack's rail labels would collide.
pub(crate) fn plane<'a>(plot: &'a Plane, width: f64, env: &Env) -> Result<&'a Plane, Diagnostic> {
    let collides = match (&plot.naming().rail, &plot.naming().crowd) {
        (Some(_), Some(crowd)) if plot.orient() == Orient::Horizontal => rail_labels_collide(plot, crowd, width, env)?,
        _ => false,
    };
    if WidthTier::of(width) == WidthTier::Tiny || collides || env.railless {
        plot.without_rail()
    } else {
        Ok(plot)
    }
}

/// The room `measured_label_padding` adds past the widest category label.
const CATEGORY_GUTTER_BREATHING_ROOM_PX: f64 = 4.0;

/// Whether a horizontal stack's top rail's labels overlap a neighbor at card width `width`:
/// each series name, measured by family and size alone, centered on its segment's midpoint over the plot width the card keeps
/// past the category axis' gutter, collides with its neighbor where their half widths and a space exceed the distance between.
fn rail_labels_collide(plot: &Plane, crowd: &bind::bound::RailCrowd, width: f64, env: &Env) -> Result<bool, Diagnostic> {
    let Some((lo, hi)) = crowd.span else { return Ok(true) };
    let measure = |family: &str, features: &[String], size: f64, text: &str| env.book.run(text, &measure::shaped::Font { family, size, weight: None, italic: false, features }).map(|run| run.advance).map_err(diag::err_internal);
    let narrow = matches!(WidthTier::of(width), WidthTier::Tiny | WidthTier::Narrow);
    let size = if narrow { crowd.font.compact_size } else { crowd.font.font.size };
    let family = crowd.font.font.family.as_ref();
    let features: Vec<String> = crowd.font.font.features.iter().map(|tag| tag.as_ref().to_string()).collect();
    let gap = measure(family, &features, size, " ")?;
    let gutter = match &plot.axis_styles().x.labels {
        Some(labels) if !crowd.gutter.is_empty() => {
            let mut widest = 0.0f64;
            for text in &crowd.gutter {
                widest = widest.max(measure(&labels.face.family, &labels.face.features, labels.face.size, text)?);
            }
            let limit = match labels.max_width {
                Engine::Value(limit) => limit,
                Engine::Rule(Auto::Auto) => DEFAULT_VL_LABEL_LIMIT,
            };
            (widest + CATEGORY_GUTTER_BREATHING_ROOM_PX).min(limit + CATEGORY_GUTTER_BREATHING_ROOM_PX)
        }
        _ => 0.0,
    };
    let usable = (width - gutter).max(0.0);
    let mut spots = Vec::new();
    for mark in &crowd.marks {
        spots.push(((mark.mid - lo) / (hi - lo) * usable, measure(family, &features, size, &mark.text)?));
    }
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(spots.windows(2).any(|pair| (pair[0].1 + pair[1].1) / 2.0 + gap > pair[1].0 - pair[0].0))
}

/// Whether the author hid the legend (`style.key.visible: false`): none is then drawn and no strip
/// is reserved.
pub(crate) fn hidden(authored: &AuthoredLegend) -> bool {
    !authored.visible
}

/// The placement an authored legend's leaves decide (`decide_legend_position`). A family that asks for a top strip puts an
/// unplaced legend there; the strip is turned off when the author moved the edge.
pub(crate) fn decided(authored: &AuthoredLegend, top_strip: bool) -> Placement {
    let position = &authored.style.position;
    decide(&position.edge, &position.leaves, top_strip && placed_edge(&position.edge).is_none(), false)
}

fn edge_of(authored: &AuthoredLegend, top_strip: bool) -> LegendEdge {
    decided(authored, top_strip).edge
}

/// Whether a layout decides where the side legend stands or keeps the position an earlier layout decided.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Strip {
    Decide,
    Keep(Option<LegendEdge>),
}

impl Strip {
    pub fn of(self, plot: &Plane, authored: &AuthoredLegend, card_width: f64, env: &Env) -> Result<Option<LegendEdge>, Diagnostic> {
        match self {
            Strip::Decide => position(plot, authored, card_width, env),
            Strip::Keep(side) => Ok(side),
        }
    }
}

/// Where the plot's side legend stands, or `None` where it names no series in one: the decision a
/// layout makes once at the natural box and every later layout keeps ([`SideLegend::of`] lays the strip
/// out on it). A floating legend stands on the edge its corner is named for (a tiny card's, in the top corner); it reserves no strip.
pub fn position(plot: &Plane, authored: &AuthoredLegend, card_width: f64, env: &Env) -> Result<Option<LegendEdge>, Diagnostic> {
    // A scatter on a card with no room past its padding has no plot: the engine names the width the
    // card needs instead of drawing one at the theme's 360px view width
    // inside an empty wrapper (a faceted one is drawn).
    if card_width <= 2.0 * env.card_padding && matches!(plot.panels(), Panels::Single) && plot.layers().iter().any(|layer| matches!(layer.mark, Mark::Points { .. })) {
        return Err(diag::err_chart_card_too_narrow(env.chart_id, card_width, 2.0 * env.card_padding));
    }
    // A hidden legend draws no strip and takes no side: the plot takes its room.
    if hidden(authored) {
        return Ok(None);
    }
    let [_] = plot.legends() else {
        return if plot.legends().is_empty() { Ok(None) } else { Err(Diagnostic::refused("a side legend with several legends is not supported")) };
    };
    // A card of the tiny width tier names a bar's series in a compact top legend whatever edge was authored
    // (`tiny_top_legend`), a floating one included.
    // A histogram has no such fold: its resolver never reads the width tier, so its legend stays where the cascade left it.
    let tiny = folds_tiny(plot, card_width);
    let side = edge_of(authored, forced_top(plot, card_width));
    // `tiny_top_legend` has no overlay exemption (`decide_legend_position`): a floating
    // legend folds to the top corner like any other.
    if tiny {
        return Ok(Some(LegendEdge::Top));
    }
    // An unplaced top strip that neither fits a row nor clears the plot-height floor wrapped is the family's side legend
    // (`top_legend: off`).
    if side == LegendEdge::Top && authored.style.position.edge == Engine::Rule(Auto::Auto) && !decided(authored, false).overlay && !top_strip_stands(plot, authored, card_width, env)? {
        return Ok(Some(LegendEdge::Right));
    }
    Ok(Some(side))
}

fn edge_name(edge: LegendEdge) -> &'static str {
    match edge {
        LegendEdge::Left => "left",
        LegendEdge::Right => "right",
        LegendEdge::Top => "top",
        LegendEdge::Bottom => "bottom",
    }
}

/// `WARN-LEGEND-POSITION-WIDTH-FALLBACK` (`legend_position_overridden_by_width`): a tiny card folds the key up to the top
/// whatever edge the author wrote. It names `key.type: direct` when the rail was asked for, else the side a shown legend was
/// moved to; an authored `top` loses nothing. A hidden key that wrote `direct` is still warned, naming the edge it stays on.
pub fn width_fallback(plot: &Plane, card_width: f64, chart_id: &str) -> Option<Diagnostic> {
    width_fallback_of(&plot.naming().authored, plot.naming().asked_endpoints, plot.tier_width(card_width), chart_id)
}

/// [`width_fallback`] over the legend a chart authored, for a family that holds no plot.
pub fn width_fallback_of(authored_legend: &AuthoredLegend, asked_endpoints: bool, card_width: f64, chart_id: &str) -> Option<Diagnostic> {
    if WidthTier::of(card_width) != WidthTier::Tiny {
        return None;
    }
    let authored = match (asked_endpoints, &authored_legend.style.position.edge) {
        (true, _) => "key.type: direct".to_string(),
        (false, Engine::Value(LegendEdge::Top)) => return None,
        (false, Engine::Value(edge)) if !hidden(authored_legend) => authored_edge(*edge),
        _ => return None,
    };
    // A hidden key is not folded up: it stays on the edge the cascade left it (`top_legend: off`).
    let resolved = if hidden(authored_legend) { edge_name(edge_of(authored_legend, false)) } else { "top" };
    Some(width_fallback_warning(chart_id, authored, resolved))
}

/// How the warning names an authored edge.
pub(crate) fn authored_edge(edge: LegendEdge) -> String {
    format!("key.legend.position.edge: {}", edge_name(edge))
}

/// The warning every family's detector builds: at the chart's `style.key`, with the code's fix.
pub(crate) fn width_fallback_warning(chart_id: &str, authored: String, resolved: &str) -> Diagnostic {
    let at = ["charts", chart_id, "style", "key"].into_iter().map(String::from).collect();
    let fix = codes::WARN_LEGEND_POSITION_WIDTH_FALLBACK.fix.expect("the width fallback names its fix");
    diag::warn_legend_position_width_fallback(chart_id, authored, resolved).at_path(ModelPath(at)).with_field("key").with_fix(fix)
}

/// What the plot's left axis reserves before a top row can begin (`estimate_left_axis_reserve_px`): the label limit and chrome
/// of a horizontal bar's `labels.expr` text (which cannot be measured), else its widest category in the legend's font, no
/// wider than that limit, and the chrome, else the fixed floor.
fn left_reserve(plot: &Plane, base: &LegendStyleBase, book: &FontBook) -> Result<f64, Diagnostic> {
    let Some(fit) = &plot.naming().top_fit else { return Ok(LEGEND_MIN_RESERVE_PX) };
    if plot.orient() != Orient::Horizontal {
        return Ok(LEGEND_MIN_RESERVE_PX);
    }
    let dimension = &plot.axis_styles().x;
    let limit = dimension.labels.as_ref().map_or(DEFAULT_VL_LABEL_LIMIT, |labels| match labels.max_width {
        Engine::Value(width) => width,
        Engine::Rule(Auto::Auto) => DEFAULT_VL_LABEL_LIMIT,
    });
    if dimension.labels.as_ref().is_some_and(|labels| labels.expr.is_some()) {
        return Ok(LEGEND_MIN_RESERVE_PX.max(limit + LEGEND_DIMENSION_AXIS_RESERVE_CHROME_PX));
    }
    // They are measured in the legend's own font by family and size alone.
    let face = ink(&base.label.element.font)?;
    let mut widest = 0.0f64;
    for text in &fit.dimension {
        let run = book.run(text, &measure::shaped::Font { weight: None, ..face.font() }).map_err(diag::err_internal)?;
        widest = widest.max(run.advance);
    }
    Ok(if fit.dimension.is_empty() { LEGEND_MIN_RESERVE_PX } else { LEGEND_MIN_RESERVE_PX.max(widest.min(limit) + LEGEND_DIMENSION_AXIS_RESERVE_CHROME_PX) })
}

/// The columns a top strip would wrap the plot's legend into on a card `width` wide (`legend_wrap_columns`); `None` for one row.
pub fn top_wrap_columns(plot: &Plane, authored: &AuthoredLegend, width: f64, book: &FontBook) -> Result<Option<usize>, Diagnostic> {
    let base = &authored.style.base;
    let labels: Vec<&str> = plot.legends().first().map_or_else(Vec::new, |legend| legend.entries.iter().map(|entry| entry.label.as_str()).collect());
    wrap_columns(base, &labels, width - left_reserve(plot, base, book)?, book)
}

/// Whether a top strip names the plot's series: one row fits the card, a faceted chart's one legend over the panels, or a
/// wrapped strip still leaves the plot the share of its card's height the floor asks (`legend_wrap_fits_height_budget`).
fn top_strip_stands(plot: &Plane, authored: &AuthoredLegend, card_width: f64, env: &Env) -> Result<bool, Diagnostic> {
    let (Some(fit), [legend]) = (&plot.naming().top_fit, plot.legends()) else { return Ok(true) };
    // A stack names its series in a column (`top_legend_series` is none): no rung to climb.
    if piled(plot) {
        return Ok(true);
    }
    let base = &authored.style.base;
    let labels: Vec<&str> = legend.entries.iter().map(|entry| entry.label.as_str()).collect();
    let width = card_width - left_reserve(plot, base, env.book)?;
    let Some(columns) = wrap_columns(base, &labels, width, env.book)? else { return Ok(true) };
    if fit.multiples {
        return Ok(true);
    }
    let shown = base.limit.filter(|limit| *limit > 0).map_or(labels.len(), |limit| labels.len().min(limit as usize));
    let legend_height = shown.div_ceil(columns) as f64 * COMPACT_LEGEND_ROW_PX;
    let padding = env.card_padding;
    let card_height = fit.sizing.content_height(card_width)? + 2.0 * padding;
    let rail = match plot.orient() {
        Orient::Horizontal => plot.axis_styles().y.first(),
        Orient::Vertical => Some(&plot.axis_styles().x),
    };
    let axis_title = rail.and_then(|axis| axis.title.as_ref()).map_or(0.0, |title| title.face.size + title.padding);
    let subtitle = fit.subtitle.map_or(0.0, |size| size + VEGA_SUBTITLE_PADDING);
    let plot_height = card_height - 2.0 * padding - PLOT_HEIGHT_FLOOR_IRREDUCIBLE_PX - legend_height - axis_title - subtitle;
    Ok(plot_height >= card_height * PLOT_HEIGHT_FLOOR_RATIO)
}

/// A card of the tiny width tier stands its legend on a compact top strip whatever edge was authored, unless it floats
/// over the plot (`tiny_top_legend`).
pub fn tiny_top(placement: Placement, card_width: f64) -> Placement {
    if WidthTier::of(card_width) == WidthTier::Tiny && !placement.overlay {
        return Placement { edge: LegendEdge::Top, ..placement };
    }
    placement
}

/// `text`'s advance at the weight `font` paints it at (`Font::measure_weighted`).
fn painted_width(text: &str, font: &FontStyle, ink: &Ink, book: &FontBook) -> Result<f64, Diagnostic> {
    let axis = measure::fonts::css_weight_axis(&crate::families::failed::Weight::of(&font.weight).attr()).map_err(diag::err_internal)?;
    let family = font.family.as_ref();
    book.run(text, &measure::shaped::Font { family, size: ink.size, weight: axis, italic: false, features: ink.features() }).map(|run| run.advance).map_err(diag::err_internal)
}

/// The box a one-row legend of `labels` takes (`legend_from_widths` over default discs, `box_w`): what a key holding only the series a
/// plot could not name must fit across the card. Its labels are measured as `limit_legend_text`
/// measures them (shaped, the
/// legend's label limit as the cap), not as the legend's drawn text is.
pub fn key_row_width<S: AsRef<str>>(base: &LegendStyleBase, labels: &[S], book: &FontBook) -> Result<f64, Diagnostic> {
    let font = &base.label.element.font;
    let face = ink(font)?;
    let limit = base.label.max_width.unwrap_or(LABEL_LIMIT);
    let shaped = measure::shaped::Font { family: font.family.as_ref(), size: face.size, weight: None, italic: false, features: face.features() };
    let slots = labels.iter().map(|text| Ok((book.run(text.as_ref(), &shaped).map_err(diag::err_internal)?.advance.min(limit), Reach::stroked(base.symbol.size)))).collect::<Result<Vec<_>, Diagnostic>>()?;
    Ok(grid(face.size, base.label.element.padding, (base.entry_gap.get(), base.symbol.size), &slots, 0, None).width.ceil())
}

/// `legend_wrap_columns`: the columns a horizontal legend wraps into within `width`, none when one row holds every entry of the
/// color `domain`, not only those a symbol limit keeps (`legend_row_fits`). Every column is as wide as the widest entry, whose
/// width is its swatch box, the label padding and the whole label in the legend's own font, never cut at `label.max_width`.
pub fn wrap_columns<S: AsRef<str>>(base: &LegendStyleBase, domain: &[S], width: f64, book: &FontBook) -> Result<Option<usize>, Diagnostic> {
    let font = &base.label.element.font;
    let face = ink(font)?;
    // The symbol cell is the glyph and its stroke, rounded up, at least the font size; the glyph's stroke reaches left of it by the
    // overhang, which the renderer adds to every column gap.
    let cell = (base.symbol.size + STROKE).ceil().max(font.size);
    let overhang = (base.symbol.size / 2.0 + STROKE - cell / 2.0).max(0.0).ceil();
    let chrome = cell + base.label.element.padding;
    let widths = domain.iter().map(|text| Ok(chrome + painted_width(text.as_ref(), font, &face, book)?)).collect::<Result<Vec<f64>, Diagnostic>>()?;
    Ok(wrap(&widths, base.entry_gap.get() + overhang, width, base.compact_columns as usize, 2.0 * inset(base, false)))
}

/// `entry_columns`: the authored columns, else the columns a horizontal legend wraps into (`wrapped`, which the caller answers
/// with none where its legend may not wrap), else one column of a vertical legend. Authored `horizontal` and inferred `auto`
/// flow alike: a row that fits stays one row.
pub fn entry_flow(base: &LegendStyleBase, vertical: bool, wrapped: impl FnOnce() -> Result<Option<usize>, Diagnostic>) -> Result<Flow, Diagnostic> {
    let columns = match (base.columns, vertical) {
        (0, true) => 1,
        (0, false) => wrapped()?.unwrap_or(0),
        (authored, _) => authored as usize,
    };
    Ok(Flow { columns, vertical })
}

/// Where a legend of `size` stands: at its corner over a `plot` when it floats (`overlay_origin`), else at `start`, its
/// strip's start along its edge, and either slid along that edge for `align` ([`slide_block`], which reads the block from the
/// plot's own origin, a reserved strip's start along its edge).
pub fn placed_at(chart_id: &str, placement: Placement, start: (f64, f64), size: (f64, f64), plot: Size) -> Result<(f64, f64), Diagnostic> {
    let Placement { edge, align, overlay } = placement;
    let plot = (plot.width, plot.height);
    let origin = if overlay { overlay_origin(edge, align, plot, size) } else { start };
    let (dx, dy) = slide_block(chart_id, edge, align, overlay, size, plot)?;
    Ok((origin.0 + dx, origin.1 + dy))
}

/// Where a floating legend's group sits, in plot coordinates: Vega's corner orient for the placement (`legend_orient`:
/// `{edge}-right` for an end-aligned top or bottom legend, `{edge}-left` otherwise, `top-{edge}` for a side), inset
/// [`OFFSET`] from the plot's two edges (`legendParams`' corner branches), the far-edge coordinate rounded. Probed on
/// recorded specs: a 222x30 box on a 449x300.67 plot sits at (18, 18), (209, 18), (18, 253) and
/// (209, 253); the plot
/// keeps its size, since a corner legend joins no view bound (`ViewLayout.js`).
pub fn overlay_origin(edge: LegendEdge, align: LegendAlign, plot: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    let far_x = d3rs::js_math::js_round(plot.0 - OFFSET - size.0);
    let far_y = d3rs::js_math::js_round(plot.1 - OFFSET - size.1);
    match (edge, align) {
        (LegendEdge::Top, LegendAlign::End) => (far_x, OFFSET),
        (LegendEdge::Top | LegendEdge::Left, _) => (OFFSET, OFFSET),
        (LegendEdge::Bottom, LegendAlign::End) => (far_x, far_y),
        (LegendEdge::Bottom, _) => (OFFSET, far_y),
        (LegendEdge::Right, _) => (far_x, OFFSET),
    }
}

/// How far a legend of `block` (w, h) slides from its start along its edge: a floating one starts at its corner
/// ([`overlay_origin`]), and a corner is already end-aligned, so only a centered one slides (`vega_lite.py`: `needs_slide`);
/// the slide reads the block's own start off the scenegraph.
pub fn slide_block(chart_id: &str, edge: LegendEdge, align: LegendAlign, overlay: bool, block: (f64, f64), plot: (f64, f64)) -> Result<(f64, f64), Diagnostic> {
    let start = if overlay { overlay_origin(edge, align, plot, block) } else { (0.0, 0.0) };
    slide_union(chart_id, edge, align, overlay, &[(start.0, start.1, block.0, block.1)], plot)
}

/// Whether a legend slides along its edge for `align`: a start-aligned legend, and a floating one in its end
/// corner, stay put.
pub fn slides(align: LegendAlign, overlay: bool) -> bool {
    !(align == LegendAlign::Start || (overlay && align == LegendAlign::End))
}

/// The slide of every legend in one view as a block (`legend_shifts`): `rects` are the legends'
/// `(x, y, w, h)` in plot coordinates, the block runs from the first start to the last end along the edge, and one shift
/// moves them all so stacked legends keep their order. A start-aligned legend, and a floating one in its end corner, stay
/// put.
pub fn slide_union(chart_id: &str, edge: LegendEdge, align: LegendAlign, overlay: bool, rects: &[(f64, f64, f64, f64)], plot: (f64, f64)) -> Result<(f64, f64), Diagnostic> {
    if !slides(align, overlay) || rects.is_empty() {
        return Ok((0.0, 0.0));
    }
    let unsupported = |reason: String| diag::err_legend_align_unsupported(chart_id, reason);
    let along_x = matches!(edge, LegendEdge::Top | LegendEdge::Bottom);
    let span = if along_x { plot.0 } else { plot.1 };
    let (block_start, block_end) = rects.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(x, y, w, h)| {
        let (start, size) = if along_x { (x, w) } else { (y, h) };
        (lo.min(start), hi.max(start + size))
    });
    // An empty span refuses before the block is compared.
    if span <= 0.0 {
        return Err(unsupported("its plot has no size to align in".to_string()));
    }
    let block = block_end - block_start;
    if block >= span {
        // Both extents print through `:g`.
        return Err(unsupported(format!("its legend ({}px) is larger than its plot ({}px)", d3rs::py_float::format_g(block), d3rs::py_float::format_g(span))));
    }
    // Center is `(span - block) / 2 - start` and end `span - end`.
    let shift = match align {
        LegendAlign::Center => (span - block) / 2.0 - block_start,
        LegendAlign::End => span - block_end,
        LegendAlign::Start => unreachable!("a start-aligned legend returned above"),
    };
    Ok(if along_x { (shift, 0.0) } else { (0.0, shift) })
}

/// The canvas-colored outline under a floating legend's labels, in px.
pub const HALO_WIDTH: f64 = 5.0;

/// A legend label drawn as its knockout: `label`'s attributes before its paint, with the legend's `fill` for fill and a round-joined
/// outline of it `width` px wide, so the label reads over what is beneath it (`LegendConfig::label_halo`).
pub fn halo(face: Attrs, fill: &str, width: f64) -> Attrs {
    face.without(&["fill"]).set("fill", fill).set("stroke", fill).num("stroke-width", width).set("stroke-linejoin", "round").set("aria-hidden", "true")
}

/// `WARN-LEGEND-OVERLAY-COVERS-MARKS` when a floating legend's drawn box (`origin` and `size`, in the frame of `plot`, the
/// plot group's nodes) meets a stroked line or a point among the plot's marks; a filled area is no mark the legend hides.
/// It reports and moves nothing.
pub fn covers_marks(chart_id: &str, plot: &[Node], origin: (f64, f64), size: (f64, f64)) -> Option<Diagnostic> {
    let legend = crate::vega_bounds::Bounds::new(origin.0, origin.1, origin.0 + size.0, origin.1 + size.1);
    DataMark::plot_marks(plot).iter().any(|mark| mark.hidden_by(&legend)).then(|| diag::warn_legend_overlay_covers_marks(chart_id))
}

/// A card of the tiny width tier folds its legend into the compact top strip (`tiny_top_legend`),
/// whatever the mark but a histogram, whose resolver never reads the width tier.
pub(crate) fn folds_tiny(plot: &Plane, card_width: f64) -> bool {
    WidthTier::of(card_width) == WidthTier::Tiny && !plot.layers().iter().any(|layer| layer.mark == Mark::Bins)
}

/// Whether the family puts the legend on the top strip whatever edge was authored: it asks for one, bars name
/// their series in a row, or a tiny card (`top_legend` is not `off`). An authored direction is then
/// ignored.
fn forced_top(plot: &Plane, card_width: f64) -> bool {
    let authored_bar = plot.naming().authored_gradient || plot.layer_gradients().iter().any(|gradient| gradient.authored);
    plot.naming().asks_top_strip || (bar_row(plot) && !authored_bar) || (bars_only(plot) && WidthTier::of(card_width) == WidthTier::Tiny)
}

/// The narrowest a label is cut to, in px, when the legend must shrink to its room.
pub const MIN_FIT_LABEL_LIMIT: f64 = 40.0;

/// How a top or bottom legend gives way when its box is wider than its room (`limited_labels`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    /// The legend as laid out fits.
    Natural,
    /// It wraps into this many columns.
    Columns(u32),
    /// Even one entry per row is too wide: the labels are cut at this limit, in `columns` where a horizontal legend tried them.
    Cut { columns: Option<u32>, limit: f64 },
}

/// `limited_labels`: where the legend of `entries` is wider than its room, a horizontal one wraps into the most columns that
/// fit, below the `wrap` it was set to (every entry but one when it was not), and only when one entry per row is still too
/// wide are labels cut, at the widest limit in `[min_limit, theme_limit]` that fits. `fits(columns, limit)` asks whether the
/// legend laid out in `columns` (`None` its own) with labels cut at `limit` fits its room.
pub fn fit_to_room<E>(theme_limit: f64, min_limit: f64, wrap: Option<u32>, entries: usize, horizontal: bool, mut fits: impl FnMut(Option<u32>, f64) -> Result<bool, E>) -> Result<Fit, E> {
    if fits(None, theme_limit)? {
        return Ok(Fit::Natural);
    }
    let mut columns = None;
    if horizontal {
        let most = match wrap {
            Some(set) if set > 0 => set - 1,
            _ => (entries as u32).saturating_sub(1),
        };
        for tried in (1..=most).rev() {
            columns = Some(tried);
            if fits(columns, theme_limit)? {
                return Ok(Fit::Columns(tried));
            }
        }
    }
    let (mut lo, mut hi) = (min_limit.min(theme_limit), theme_limit);
    while hi - lo > 1.0 {
        let mid = ((lo + hi) / 2.0).floor();
        if fits(columns, mid)? {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(Fit::Cut { columns, limit: lo })
}

impl SideLegend {
    /// The plot's one legend, laid out under the walked style on the `side` [`position`] decided, or `None`
    /// where the plot names no series in a legend. `card` is the chart's cell: a top row must fit its
    /// width, a column its height.
    pub fn of(plot: &Plane, authored: &AuthoredLegend, side: Option<LegendEdge>, book: &FontBook, card: Size, room: Option<f64>, chart_id: &str) -> Result<Option<Self>, Diagnostic> {
        match (plot.legends(), side) {
            ([], None) => Ok(None),
            (_, None) if hidden(authored) => Ok(None),
            ([legend], Some(side)) => {
                let placement = decided(authored, false);
                let top_strip = side == LegendEdge::Top && (forced_top(plot, card.width) || folds_tiny(plot, card.width));
                let position = &authored.style.position;
                let corners = bind::legend_position::corners(&position.edge, &position.leaves, Placement { edge: side, ..placement }, top_strip);
                Ok(Self::lay_out(plot, legend, &authored.style.base, (side, placement), book, card, room, chart_id)?.map(|laid| Self { corners, ..laid }))
            }
            _ => Err(diag::err_internal("a side legend is laid out exactly where the plot names one, on its decided position")),
        }
    }

    fn lay_out(plot: &Plane, legend: &Legend, base: &LegendStyleBase, (side, placement): (LegendEdge, Placement), book: &FontBook, card: Size, room: Option<f64>, chart_id: &str) -> Result<Option<Self>, Diagnostic> {
        // A top strip a family forces, or a tiny card folds (`tiny_top_legend`), ignores an authored direction:
        // it is one row, or the columns a tiny card wraps it into ("The top strip ignores an authored direction").
        let forced = side == LegendEdge::Top && (forced_top(plot, card.width) || folds_tiny(plot, card.width));
        let flat;
        let base = if forced {
            flat = LegendStyleBase { direction: Engine::Rule(Auto::Auto), ..base.clone() };
            &flat
        } else {
            base
        };
        // A legend with no series to name draws neither the strip nor its title; one whose authored `values` list is empty still draws its title.
        if legend.entries.is_empty() && base.values.is_none() {
            return Ok(None);
        }
        let limit = base.limit.map_or(SYMBOL_LIMIT, |limit| limit as usize);
        if legend.folds && legend.entries.len() > limit {
            return Err(Diagnostic::refused("a side legend with more entries than its symbol limit is not supported"));
        }
        let vertical = runs_vertical(base, side);
        // A grouped bar's sections are its headings: the color field's title is dropped, and the entries past the last section
        // (a layer's) stand in a block of their own with none.
        let covered: usize = legend.sections.iter().map(|section| section.len).sum();
        let blocks: Vec<(Option<&str>, usize)> = if legend.sections.is_empty() {
            Vec::new()
        } else {
            legend.sections.iter().map(|section| (Some(section.heading.as_str()), section.len)).chain((covered < legend.entries.len()).then_some((None, legend.entries.len() - covered))).collect()
        };
        let title = legend.title.as_deref().filter(|_| blocks.is_empty() && !hides_title(base, side, vertical));
        // A strip a family forces keeps the one row `build` fits or wraps; any other flows by its authored columns and
        // direction, a horizontal one on the top or bottom wrapping into the columns its card holds.
        let mut wrapped: Option<usize> = None;
        let flow = if forced {
            // One row when `legend_row_fits`: the entries' whole widths and their gaps within the card less what the left
            // axis reserves; past it the strip wraps into the columns that fit (`legend_wrap_columns`). Whether a wrapped
            // strip may stand on top at all is the ladder's ([`position`]).
            let domain: Vec<String> = legend.entries.iter().map(|entry| entry.label.clone()).collect();
            let columns = if blocks.is_empty() { wrap_columns(base, &domain, card.width - left_reserve(plot, base, book)?, book)? } else { None };
            wrapped = columns.filter(|_| WidthTier::of(card.width) == WidthTier::Tiny);
            Flow { columns: columns.unwrap_or(0), vertical: false }
        } else {
            let wraps = !placement.overlay && matches!(side, LegendEdge::Top | LegendEdge::Bottom) && blocks.is_empty();
            let domain: Vec<String> = legend.entries.iter().map(|entry| entry.label.clone()).collect();
            entry_flow(base, vertical, || if wraps { wrap_columns(base, &domain, card.width - left_reserve(plot, base, book)?, book) } else { Ok(None) })?
        };
        // A row (any flow of more than one column across) reads a pile from the baseline up.
        let rows_read_up = !flow.vertical && flow.columns != 1 && !legend.top_down.is_empty();
        let read = rows_read_up.then(|| baseline_first(legend));
        let pile = read.is_some().then(|| serde_json::Value::from(legend.entries.iter().map(|entry| plot.series()[entry.series].display.clone()).collect::<Vec<_>>()).to_string());
        let legend = read.as_ref().unwrap_or(legend);
        let labels: Vec<&str> = legend.entries.iter().map(|entry| entry.label.as_str()).collect();
        let (glyphs, points) = pointed(plot, legend, card.width, glyphs_of(plot, legend)?)?;
        let swatches = || -> Result<Vec<String>, Diagnostic> {
            let plan = crate::plot::patterns::plan(plot, chart_id)?;
            let paints = crate::plot::patterns::series_paints(&plan, plot)?;
            let steps = crate::plot::patterns::gray_steps(&plan, plot)?;
            legend
                .entries
                .iter()
                .map(|entry| {
                    let paint = match &steps[entry.series] {
                        Some(step) => step.clone(),
                        None => match crate::plot::patterns::ladder_end(&plan, plot, &plot.series()[entry.series], paints[entry.series].ink()) {
                            Some(end) => end?,
                            None => paints[entry.series].clone(),
                        },
                    };
                    Ok(paint.swatch("none", 0.0).fill)
                })
                .collect()
        };
        let view = legend.toggle.as_ref().map(LegendView::of_toggle);
        let (clicks, recedes) = legend.toggle.as_ref().zip(view.as_ref()).map(|(toggle, view)| entry_views(view, toggle)).unwrap_or_default();
        // The strip's row is asked against the card less what the plot's left axis reserves (`left_axis_reserve_px`).
        let fitted = card.width - left_reserve(plot, base, book)?;
        let (swatch, swatch_stroke) = Swatch::of(plot, legend);
        let swatch = Swatch { collapses: plot.layer_gradients().iter().any(|gradient| gradient.unlisted_line), ..swatch };
        let cut = match plot.layers().first() {
            Some(MarkLayer { mark: Mark::Bins, .. }) => Cut::Nothing,
            Some(MarkLayer { mark: Mark::Bars | Mark::BarLayer(_), .. }) => Cut::Labels,
            _ => Cut::LabelsAndTitle,
        };
        // `kept` entries and a swatchless "+N more" note standing for the rest (`fold_symbol_limit`), or every entry.
        let built = |kept: Option<usize>| -> Result<Self, Unfit> {
            let keep = kept.unwrap_or(labels.len());
            let note = kept.map(|kept| bind::legend::more_note(labels.len() - kept));
            let shown: Vec<&str> = labels[..keep].iter().copied().chain(note.as_deref()).collect();
            let (mut glyphs, mut clicks) = (glyphs.clone(), clicks.clone());
            if kept.is_some() {
                if !glyphs.is_empty() {
                    glyphs.truncate(keep);
                    glyphs.push(None);
                }
                if !clicks.is_empty() {
                    clicks.truncate(keep);
                    clicks.push(None);
                }
            }
            let fills = || {
                let mut fills = swatches()?;
                if kept.is_some() {
                    fills.truncate(keep);
                    fills.push("none".to_string());
                }
                Ok(fills)
            };
            Self::build(Placement { edge: side, ..placement }, &shown, title, base, book, fitted, (swatch.clone(), swatch_stroke.clone()), glyphs, flow, cut, if kept.is_some() { Note::Overflow } else { Note::None }, clicks, legend.stamps_series, false, true, room, &blocks, fills)
        };
        let mut strip = built(None).map_err(Unfit::side)?;
        // A tiny card's compact top legend yields to the plot where its rows would squeeze a vertical stack's segments away
        // (`drop_legend`): the plot takes the strip's room and the series go unnamed. The rows are those of the columns the strip
        // is fitted to, which a refit to the plot's room can take more of than the card's width first wrapped.
        if let (LegendEdge::Top, WidthTier::Tiny, Some(height)) = (side, WidthTier::of(card.width), plot.mark_style().bars.as_ref().and_then(|bars| bars.height.as_ref())) {
            if crate::plot::plot_height::yields(height, card.width, plot.orient() == Orient::Vertical, Some(strip.grid.col_x.len()).filter(|columns| *columns > 0))? {
                return Ok(None);
            }
        }
        // A side legend taller than its room keeps the entries that fit and folds the rest into the note, which lists them for the
        // hover. A room of nothing asks for the smallest the legend can be: that fold, or the whole strip where it cannot fold.
        let mut kept = legend.entries.len();
        let least = card.height == 0.0;
        if strip.size().1 > card.height {
            let folds = matches!(side, LegendEdge::Left | LegendEdge::Right) && !placement.overlay && blocks.is_empty();
            let mut fitting = None;
            for count in (1..kept.saturating_sub(1)).rev().filter(|_| folds) {
                let folded = built(Some(count)).map_err(Unfit::side)?;
                if folded.size().1 <= card.height || (least && count == 1) {
                    fitting = Some((count, folded));
                    break;
                }
            }
            match fitting {
                Some((count, folded)) => {
                    let inks = swatches()?;
                    let hidden = legend.entries[count..].iter().zip(&inks[count..]).map(|(entry, ink)| MoreSeries { name: entry.label.clone(), ink: ink.clone(), value: None }).collect();
                    let fold_warning = (!least).then(|| {
                        let dropped: Vec<&str> = labels[count..].to_vec();
                        diag::warn_legend_entries_folded(chart_id, dropped.len(), labels.len()).with_sink_param("dropped_series", serde_json::json!(dropped))
                    });
                    (kept, strip) = (count, SideLegend { hidden, fold_warning, ..folded });
                }
                None if least => {}
                None => return Err(Unfit::TooTall.side()),
            }
        }
        // A chart whose link sets a variable from its color, with no view of it, links each entry as the series' own marks link.
        let links = plot.mark_style().link.as_ref().filter(|_| legend.toggle.is_none()).map(|link| {
            let selection = crate::plot::bars::link_selection(link);
            // An entry that is no series of the color (a layer's, a y title) never recedes and links nowhere.
            legend.entries[..kept].iter().map(|entry| {
                let series = &plot.series()[entry.series];
                let key = series.display.as_str();
                selection.legend_link(key).filter(|_| matches!(series.key, SeriesKey::Value(_))).map(|entry_link| EntryLink { href: entry_link.href(), recede: selection.recede_of_series(key) })
            }).collect::<Vec<_>>()
        });
        let strip = SideLegend { points, ..strip };
        let strip = match links {
            Some(links) => strip.linked(links),
            None => strip,
        };
        Ok(Some(Self { hollow: hollow_entries(plot, legend, kept, chart_id)?, ahead_of_plot: bars_only(plot) || (bar_based(plot) && (side != LegendEdge::Top || forced_top(plot, card.width))), wrapped, recedes: recedes.into_iter().take(kept).collect(), view, line_styles: plot.line_palette().iter().map(Into::into).collect(), pile, ..strip }))
    }

    /// A strip over `labels` and their swatch fills (`swatches`, read once the texts are measured), under
    /// an optional `title`: each label and the title measured whole (one cut at its limit is refused),
    /// the grid and the box laid out.
    fn build(
        placement: Placement,
        labels: &[&str],
        title: Option<&str>,
        base: &LegendStyleBase,
        book: &FontBook,
        card_width: f64,
        (swatch, stroke): (Swatch, Option<String>),
        glyphs: Vec<Option<Glyph>>,
        mut flow: Flow,
        cut: Cut,
        note: Note,
        clicks: Vec<Option<Press>>,
        stamps_series: bool,
        plain: bool,
        empty_ok: bool,
        room: Option<f64>,
        blocks: &[(Option<&str>, usize)],
        swatches: impl FnOnce() -> Result<Vec<String>, Diagnostic>,
    ) -> Result<Self, Unfit> {
        let side = placement.edge;
        let ink_of = ink(&base.label.element.font)?.plain(plain);
        let label_limit = base.label.max_width.unwrap_or(LABEL_LIMIT);
        // Vega measures a legend's text by family and size alone, whatever weight it paints at (`vega_legend`).
        let width_of = |text: &str, ink: &Ink| -> Result<f64, Diagnostic> {
            Ok(book.run(text, &measure::shaped::Font { weight: None, ..ink.font() }).map_err(diag::err_internal)?.advance)
        };
        // A line or scatter legend's text is cut with an ellipsis and its entry is as wide as the limit (`limit_legend_text`); a
        // bar's labels are cut to the limit and the entry is as wide as the text drawn (`limited_labels`); any other text is drawn
        // whole. A cut label keeps its full text as its hover title.
        let measure = |text: &str, ink: &Ink, limit: f64, cut: Cut| -> Result<(String, f64), Diagnostic> {
            let width = |text: &str| width_of(text, ink);
            match cut {
                Cut::LabelsAndTitle => crate::chrome::axis_labels::limit_text(text, limit, |candidate| width(candidate).map_err(|error| error.to_string())).map_err(diag::err_internal),
                Cut::Labels => {
                    // The cut is found on the raw measure while the entry is as wide as the shaped text (`limited_labels`).
                    let drawn = measure::fit::truncate(text, limit, |candidate| book.run(candidate, &measure::shaped::Font { weight: None, ..ink.font() }).map(|run| run.advance)).map_err(diag::err_internal)?;
                    let drawn_width = width(&drawn)?;
                    Ok((drawn, drawn_width))
                }
                Cut::Nothing => Ok((text.to_string(), width(text)?)),
            }
        };
        let cut_at = |limit: f64| labels.iter().map(|label| measure(label, &ink_of, limit, cut)).collect::<Result<Vec<_>, Diagnostic>>();
        let mut measured_labels = cut_at(label_limit)?;
        let title = title.map(|text| Ok::<_, Diagnostic>((ink(&base.title.element.font)?.plain(plain), text))).transpose()?;
        let title = title.map(|(face, text)| Ok::<_, Diagnostic>((measure(text, &face, TITLE_LIMIT, if cut == Cut::LabelsAndTitle { cut } else { Cut::Nothing })?, face))).transpose()?;
        let title_width = title.as_ref().map(|((_, width), face)| (*width, face.size));
        let title = title.map(|((drawn, _), face)| (face, drawn));
        let head_face = if blocks.is_empty() { None } else { Some(ink(&base.title.element.font)?.plain(plain)) };
        let heads = blocks
            .iter()
            .map(|&(text, _)| text.map(|text| measure(text, head_face.as_ref().expect("sections have a heading face"), TITLE_LIMIT, if cut == Cut::LabelsAndTitle { cut } else { Cut::Nothing })).transpose())
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        if measured_labels.is_empty() && !empty_ok {
            return Err(Unfit::Empty);
        }
        let fills = swatches()?;
        // A pattern fill's key replaces whatever symbol the chart gave the entry.
        let glyphs: Vec<Option<Glyph>> = fills.iter().enumerate().map(|(idx, fill)| if fill.strip_prefix("url(#").is_some_and(|id| id.starts_with(library::KEY_PREFIX)) { Some(Glyph::PatternKey) } else { glyphs.get(idx).cloned().flatten() }).collect();
        let glyphs: Vec<Option<Glyph>> = glyphs.iter().enumerate().map(|(idx, glyph)| Authored::of(base, &swatch, stroke.as_deref(), idx, glyph.as_ref()).or_else(|| glyph.clone())).collect();
        // `legend_from_widths`: a vertical legend over several columns fills them column by column (entries
        // sorted by `[index % rows, index]`); a horizontal one keeps legend order.
        let count = measured_labels.len();
        let mut order: Vec<usize> = (0..count).collect();
        if flow.columns > 1 && flow.vertical && blocks.is_empty() {
            let rows = count.div_ceil(flow.columns.min(count));
            order.sort_by_key(|&idx| (idx % rows, idx));
        }
        let pad = inset(base, placement.overlay);
        let slots_of = |measured: &[(String, f64)]| -> Vec<(f64, Reach)> {
            order
                .iter()
                .map(|&idx| {
                    let reach = glyphs.get(idx).and_then(Option::as_ref).map_or_else(|| swatch.reach(idx, stroke.is_some(), base.symbol.size), |glyph| glyph.reach(base.symbol.size));
                    (measured[idx].1, Reach { stroke: swatch.collapses || reach.stroke, ..reach })
                })
                .collect()
        };
        // Only its drawing leaves the swatch out; its layout is the `Note` kind's.
        let last = count.saturating_sub(1);
        let overflow = (note == Note::Overflow).then(|| order.iter().position(|&idx| idx == last)).flatten();
        let note = (note != Note::None).then_some(last);
        let vertical = flow.vertical;
        let laid = |columns: usize, measured: &[(String, f64)]| {
            let slots = slots_of(measured);
            let whole = |columns: usize| grid(ink_of.size, base.label.element.padding, (base.entry_gap.get(), base.symbol.size), &slots, columns, overflow);
            let Some(face) = &head_face else {
                let grid = whole(columns);
                let (width, height, band) = boxed((grid.width, grid.height), grid.rows.is_empty(), title_width);
                return (grid, width + 2.0 * pad, height + 2.0 * pad, band, None);
            };
            // Each section is a grid of its own, its entries' cells as wide as the whole legend's; sections stand side by side and
            // wrap whole to a new line past the room, or stack in a column, a gap of two entry gaps apart. A headless block in a row
            // keeps a heading's band so its entries stand on the others' line.
            let cell = whole(0);
            let gap = 2.0 * base.entry_gap.get();
            let line = room.unwrap_or(card_width) - 2.0 * pad;
            let (mut x, mut y, mut line_height, mut at, mut right) = (0.0, 0.0, 0.0f64, 0, 0.0f64);
            let (mut heads_at, mut spots) = (Vec::new(), Vec::new());
            for (&(_, len), head) in blocks.iter().zip(&heads) {
                let section = sized_grid(ink_of.size, cell.label_x - cell.size, base.entry_gap.get(), &slots[at..at + len], &vec![cell.size; len], columns);
                let (w, h, band) = boxed((section.width, section.height), section.rows.is_empty(), head.as_ref().map(|(_, width)| (*width, face.size)).or((!vertical).then_some((0.0, face.size))));
                if at > 0 && (vertical || x + w > line) {
                    x = 0.0;
                    y += line_height + gap;
                    line_height = 0.0;
                }
                let across = section.col_x.len().max(1);
                spots.extend((0..len).map(|slot| (x + section.col_x[slot % across], y + band + section.rows[slot / across])));
                if let Some((drawn, width)) = head {
                    heads_at.push((drawn.clone(), *width, (x, y)));
                }
                right = right.max(x + w);
                line_height = line_height.max(h);
                x += w + gap;
                at += len;
            }
            let grid = Grid { size: cell.size, label_x: cell.label_x, col_x: vec![0.0], rows: Vec::new(), height: y + line_height, width: right };
            (grid, right + 2.0 * pad, y + line_height + 2.0 * pad, 0.0, Some((heads_at, spots)))
        };
        // A top or bottom strip wider than its room wraps into fewer columns, refit once the plot
        // is known
        // (`limited_labels`); one still too wide with an entry to a row cuts every label to the widest limit that fits.
        if let (Some(room), LegendEdge::Top | LegendEdge::Bottom) = (room, side) {
            let wrap = Some(flow.columns as u32);
            let fit = fit_to_room(label_limit, MIN_FIT_LABEL_LIMIT, wrap, count, true, |columns, limit| {
                let columns = columns.map_or(flow.columns, |columns| columns as usize);
                Ok::<_, Unfit>(laid(columns, &cut_at(limit)?).1 <= room)
            })?;
            match fit {
                Fit::Natural => {}
                Fit::Columns(columns) => flow.columns = columns as usize,
                Fit::Cut { columns, limit } => {
                    flow.columns = columns.map_or(flow.columns, |columns| columns as usize);
                    measured_labels = cut_at(limit)?;
                }
            }
        }
        let full: Vec<Option<String>> = measured_labels.iter().zip(labels).map(|((drawn, _), label)| (drawn != label).then(|| label.trim().to_string())).collect();
        let labels: Vec<&str> = measured_labels.iter().map(|(drawn, _)| drawn.as_str()).collect();
        let (grid, width, _, band, spread) = laid(flow.columns, &measured_labels);
        let label_widths: Vec<f64> = measured_labels.iter().map(|(_, width)| *width).collect();
        let blocks = spread.zip(head_face).map(|((heads, spots), ink)| Blocks { ink, heads, spots });
        let entries = fills.into_iter().zip(labels).map(|(fill, label)| (fill, label.to_string())).collect();
        Ok(Self { side, labels: ink_of, title, title_width: title_width.map_or(0.0, |(width, _)| width), entries, label_widths, clicks, recedes: Vec::new(), hollow: Vec::new(), links: Vec::new(), stamps_series, vertical: flow.vertical, view: None, grid, order, note, hidden: Vec::new(), width, band, stroke, swatch, size: base.symbol.size, halo: base.label.halo.get(), pad, entry_gap: base.entry_gap.get(), backdrop: Backdrop::of(base, placement.overlay), glyphs, fold_warning: None, points: Vec::new(), line_styles: Vec::new(), pile: None, line_canvas: String::new(), ahead_of_plot: false, wrapped: None, placement, corners: vec![(placement.edge, placement.align)], full, blocks })
    }

    /// A map's legend: `entries` (label, fill hex) under an optional `title` on the `side` strip, in `flow`'s columns, each a disc in its fill ringed in `stroke` (bare when none) and measured as Vega shapes it
    /// (`legend_from_widths` through `vega_legend`). With `folded` (the `(label, fill)` of the entries past the symbol limit) the last entry is the "+N more"
    /// note, whose hover lists them. A legend taller than the card is still drawn.
    pub fn symbols(placement: Placement, entries: &[(String, String)], folded: &[(String, String)], title: Option<&str>, base: &LegendStyleBase, stroke: Option<&str>, flow: Flow, plain: bool, book: &FontBook) -> Result<Self, Unfit> {
        let labels: Vec<&str> = entries.iter().map(|(label, _)| label.as_str()).collect();
        let fills = || Ok(entries.iter().map(|(_, fill)| fill.clone()).collect());
        let note = if folded.is_empty() { Note::None } else { Note::Overflow };
        let hidden = folded.iter().map(|(name, ink)| MoreSeries { name: name.clone(), ink: ink.clone(), value: None }).collect();
        Self::build(placement, &labels, title, base, book, f64::INFINITY, (Swatch { bare: true, ..Swatch::DISC }, stroke.map(str::to_string)), Vec::new(), flow, Cut::Nothing, note, Vec::new(), false, plain, true, None, &[], fills).map(|legend| Self { hidden, ..legend })
    }

    /// A heatmap's category legend (`heatmap/layout.rs`: `category_legend_entries` drawn as `LegendSymbol::FilledSquare`):
    /// `entries` (label, fill hex) under an optional `title` on the `side` strip in `flow`, filled squares with no
    /// stroke, measured as Vega shapes them (`vega_legend`). Every entry is drawn, past the symbol limit and taller than
    /// the card, and none at all under an authored empty `values` (the title alone); any symbol but
    /// the automatic one is refused.
    pub fn squares<L: AsRef<str>>(placement: Placement, flow: Flow, entries: &[(L, String)], title: Option<&str>, base: &LegendStyleBase, book: &FontBook) -> Result<Self, Unfit> {
        Self::grid_of(placement, flow, entries, title, base, Swatch::SQUARE, book)
    }

    /// A mirrored heatmap's numeric legend (`heatmap/bind.rs::symbol_ladder` drawn as `LegendSymbol::Circle`): one disc
    /// per rung of the color ladder, stroked in its own fill, laid out as [`SideLegend::squares`] lays its squares.
    pub fn discs(placement: Placement, flow: Flow, entries: &[(LegendNumeral, String)], title: Option<&str>, base: &LegendStyleBase, book: &FontBook) -> Result<Self, Unfit> {
        Self::grid_of(placement, flow, entries, title, base, Swatch { own_stroke: true, ..Swatch::DISC }, book)
    }

    fn grid_of<L: AsRef<str>>(placement: Placement, flow: Flow, entries: &[(L, String)], title: Option<&str>, base: &LegendStyleBase, swatch: Swatch, book: &FontBook) -> Result<Self, Unfit> {
        let labels: Vec<&str> = entries.iter().map(|(label, _)| label.as_ref()).collect();
        let fills = || Ok(entries.iter().map(|(_, fill)| fill.clone()).collect());
        Self::build(placement, &labels, title, base, book, f64::INFINITY, (swatch, None), Vec::new(), flow, Cut::Nothing, Note::None, Vec::new(), false, false, true, None, &[], fills)
    }

    /// The edge the strip sits on.
    pub fn side(&self) -> LegendEdge {
        self.side
    }

    /// The columns a top strip wrapped into on a tiny card; `None` for one row.
    pub fn wrapped(&self) -> Option<usize> {
        self.wrapped
    }

    /// Where the legend stands: its edge, its align along it and whether it floats.
    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// The strip's box.
    pub fn size(&self) -> (f64, f64) {
        (self.width, self.band + self.grid.height + 2.0 * self.pad)
    }

    /// The group's top-left in plot-local coordinates on a plot of `plot`, whose y axis reaches
    /// `axis` past its edges: a side legend sits `OFFSET` past the plot rect and the axis, the near
    /// edge ceiled and the far one floored (`legend_origin`).
    ///
    /// A top strip sits `OFFSET` above the plot's top, which the marks' ink above the plot (`marks_top`)
    /// pushes up, floored; a bottom one `OFFSET` under the plot and the x axis's ink (`x_bottom`), ceiled (`legend_edge_origin`).
    pub fn origin(&self, plot: Size, axis: Insets, marks_top: f64, x_bottom: f64) -> (f64, f64) {
        strip_origin(self.side, self.size(), plot, axis, marks_top, x_bottom)
    }

    /// `gutters` with the strip's reach: it joins the view bounds by its far edge alone
    /// (`legend_fit_bounds`), however tall it is; a top strip by its outer edge, the box and an offset
    /// above the plot, a bottom one by its far edge. A left strip is placed by `legend_origin`'s rounded
    /// bounds, fit and draw alike; a right one is fit unceiled and drawn ceiled. A floating legend joins no bound.
    pub fn widen(&self, gutters: Insets, plot: Size, axis: Insets, marks_top: f64, x_bottom: f64) -> Insets {
        if self.floats() {
            return gutters;
        }
        strip_reach(self.side, self.origin(plot, axis, marks_top, x_bottom), self.size(), gutters, plot, axis)
    }

    /// Whether the legend floats at its edge's corner over the plot instead of reserving a strip.
    pub fn floats(&self) -> bool {
        self.placement.overlay
    }

    /// Where the legend's group stands, in plot-local coordinates, once placed: a floating one at its corner
    /// ([`overlay_origin`]), a reserved one at `start`, and either slid along its edge for `align`
    /// ([`slide_block`], which reads the block from the plot's own origin, a reserved strip's start along its edge).
    pub fn placed(&self, chart_id: &str, start: (f64, f64), plot: Size) -> Result<(f64, f64), Diagnostic> {
        placed_at(chart_id, self.placement, start, self.size(), plot)
    }

    /// The control that clears the board's view of the chart, for the strip drawn with its box's top-left at `origin` (in the
    /// coordinates `inset` is in), or `None` where the view hides nothing or no spot fits. Numeric legends beside the strip
    /// (`numeric_beside`) make the box wider than its entries.
    pub fn clear(&self, origin: (f64, f64), numeric_beside: bool, inset: Inset, fonts: &FontBook) -> Result<Option<Node>, Diagnostic> {
        let Some(view) = &self.view else { return Ok(None) };
        let boxed = ClearBox {
            last_row: self.grid.rows.last().copied().unwrap_or(0.0),
            grid_width: self.grid.width,
            swatch: self.grid.size,
            pad: self.pad,
            title_band: self.band,
            height: self.size().1,
            vertical: self.vertical,
            numeric_beside,
        };
        let weight = self.labels.written.as_str();
        let font = (self.labels.family(), self.labels.size, weight, self.labels.slant());
        let axis = measure::fonts::css_weight_axis(weight).map_err(diag::err_internal)?;
        let family = self.labels.family();
        legend_clear(view, &boxed, &self.labels.color, font, origin, inset, |text, size| fonts.run(text, &measure::shaped::Font { family, size, weight: axis, italic: false, features: self.labels.features() }).map(|run| run.advance)).map_err(diag::err_internal)
    }

    /// This legend with each entry a button that sets the variable `presses` name, receded as `recedes` say.
    pub fn pressed(self, presses: Vec<Option<Press>>, recedes: Vec<Option<Recede>>) -> Self {
        Self { clicks: presses, recedes, ..self }
    }

    /// This legend with each entry's click following `links`.
    pub fn linked(self, links: Vec<Option<EntryLink>>) -> Self {
        Self { links, ..self }
    }

    /// Each line-palette entry draws the style of its series' slot (`slots` by series), its inline strokes in `canvas`.
    fn with_line_slots(mut self, slots: &[Vec<usize>], canvas: &str) -> Self {
        for glyph in self.glyphs.iter_mut().flatten() {
            if let Glyph::Palette { layer, series, slot, .. } = glyph {
                *slot = slots.get(*layer).and_then(|layer| layer.get(*series)).copied();
            }
        }
        self.line_canvas = canvas.to_string();
        self
    }

    /// The legend at `at`, its labels outlined in `canvas` when it floats over the marks; Vega draws no group for a legend
    /// with neither a title nor an entry, though its strip is still reserved.
    pub fn paint(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        if self.entries.is_empty() && self.title.is_none() {
            return Vec::new();
        }
        if let Some(warning) = &self.fold_warning {
            diagnostic::warn(warning.clone());
        }
        vec![self.draw(at, canvas)]
    }

    /// The padding around the entries, the gap between columns and the gap from each symbol to its label, as [`Self::draw`] lays
    /// them out at `at`.
    fn spacing(&self, at: (f64, f64)) -> Vec<SpaceBox> {
        let (width, height) = self.size();
        let mut boxes = Vec::new();
        let ring = [(at.0, at.1, width, self.pad), (at.0, at.1 + height - self.pad, width, self.pad), (at.0, at.1, self.pad, height), (at.0 + width - self.pad, at.1, self.pad, height)];
        boxes.extend(ring.into_iter().map(|rect| SpaceBox { kind: Space::Padding, setting: "style.key.legend.padding".to_string(), px: self.pad, rect }));
        let (left, top) = (at.0 + self.pad, at.1 + self.pad + self.band);
        let columns = self.grid.col_x.len().max(1);
        let gap = self.grid.label_x - self.grid.size;
        for slot in 0..self.order.len() {
            let (x, y) = (left + self.grid.col_x[slot % columns], top + self.grid.rows[slot / columns]);
            boxes.push(SpaceBox { kind: Space::Padding, setting: "style.key.legend.label.padding".to_string(), px: gap, rect: (x + self.grid.size, y, gap, self.grid.size) });
            if slot % columns != 0 {
                boxes.push(SpaceBox { kind: Space::Gap, setting: "style.key.legend.entry_gap".to_string(), px: self.entry_gap, rect: (x - self.entry_gap, y, self.entry_gap, self.grid.size) });
            }
        }
        boxes.retain(|b| b.rect.2 > 0.0 && b.rect.3 > 0.0);
        boxes
    }

    /// The legend as Vega draws it (`symbol_legend`), at `at`.
    fn draw(&self, at: (f64, f64), canvas: &str) -> Node {
        let mut children = Vec::new();
        if self.backdrop.paints(canvas) {
            children.push(self.backdrop.node(self.size(), at));
        }
        let at = (at.0 + self.pad, at.1 + self.pad);
        if let Some((face, text)) = &self.title {
            let at = (at.0, at.1 + baseline_shift("top", face.size));
            children.push(Node::group(Role::Legend, legend_title_attrs(), vec![Node::text(Role::Legend, at, face.attrs(Some("start")), text.as_str(), crate::text::line_ink(at, self.title_width, face.size, "start"))]));
        }
        if let Some(blocks) = &self.blocks {
            for (text, width, (x, y)) in &blocks.heads {
                let at = (at.0 + x, at.1 + y + baseline_shift("top", blocks.ink.size));
                children.push(Node::group(Role::Legend, legend_title_attrs(), vec![Node::text(Role::Legend, at, blocks.ink.attrs(Some("start")), text.as_str(), crate::text::line_ink(at, *width, blocks.ink.size, "start"))]));
            }
        }
        let top = at.1 + self.band;
        let c = self.grid.size / 2.0;
        let mut cells = Vec::new();
        let columns = self.grid.col_x.len().max(1);
        for (slot, &idx) in self.order.iter().enumerate() {
            let (fill, label) = &self.entries[idx];
            let entry_symbol = self.swatch.symbol_at(idx);
            let (x, y) = match &self.blocks {
                Some(blocks) => (at.0 + blocks.spots[slot].0, top + blocks.spots[slot].1),
                None => (at.0 + self.grid.col_x[slot % columns], top + self.grid.rows[slot / columns]),
            };
            let noted = self.note == Some(idx);
            let hollow = self.hollow.get(idx).copied().unwrap_or(false);
            let paint = match &self.swatch.ring {
                Some((interior, opacity)) => Attrs::new()
                    .set("fill", interior.as_str())
                    .set("stroke", fill.as_str())
                    .num("stroke-width", STROKE)
                    .set_if(miter_limit(entry_symbol).is_some(), "stroke-miterlimit", miter_limit(entry_symbol).unwrap_or_default())
                    .num("opacity", *opacity),
                None => {
                    let stroke = if self.swatch.own_stroke { Some(fill.as_str()) } else { self.stroke.as_deref() };
                    let width = if self.swatch.thin { THIN_STROKE } else { STROKE };
                    let stroke = if hollow { Some(fill.as_str()) } else { stroke };
                    Attrs::new().set("fill", if hollow { canvas } else { fill.as_str() }).set_if(stroke.is_some(), "stroke", stroke.unwrap_or("")).num("stroke-width", width)
                }
            };
            let link = self.links.get(idx).and_then(Option::as_ref);
            let recede = link.and_then(|link| link.recede).or(self.recedes.get(idx).copied().flatten());
            let receded = |attrs: Attrs| match recede {
                Some(recede) => recede.recede_attrs(attrs, &["fill", "stroke"]),
                None => attrs,
            };
            let mut entry = Vec::new();
            if !noted {
                let symbol = match self.glyphs.get(idx).and_then(Option::as_ref) {
                    Some(Glyph::FilledSquare) => {
                        let attrs = Attrs::new().set("fill", fill.as_str()).num("stroke-width", STROKE);
                        Node::rect(Role::Legend, (x + c - self.size / 2.0, y + c - self.size / 2.0, self.size, self.size), attrs)
                    }
                    Some(Glyph::Bordered(border)) => {
                        let attrs = Attrs::new().set("fill", fill.as_str()).set("stroke", border.as_str()).num("stroke-width", STROKE);
                        Node::rect(Role::Legend, (x + c - self.size / 2.0, y + c - self.size / 2.0, self.size, self.size), receded(attrs))
                    }
                    Some(Glyph::Square) => {
                        let attrs = Attrs::new().set("fill", if hollow { canvas } else { fill.as_str() }).set("stroke", fill.as_str()).num("stroke-width", STROKE);
                        Node::rect(Role::Legend, (x + c - self.size / 2.0, y + c - self.size / 2.0, self.size, self.size), receded(attrs))
                    }
                    Some(Glyph::Line) => {
                        let attrs = Attrs::new().set("fill", fill.as_str()).set("stroke", fill.as_str()).num("stroke-width", LINE_STROKE);
                        Node::path(Role::Legend, scene_path(&VegaSymbol::Stroke.draw((2.0 * self.size).powi(2))), receded(attrs)).translate(x + c, y + c)
                    }
                    Some(Glyph::ShortStroke) => {
                        let attrs = Attrs::new().set("fill", fill.as_str()).set("stroke", fill.as_str()).num("stroke-width", STROKE);
                        Node::path(Role::Legend, scene_path(&VegaSymbol::Stroke.draw(self.size.powi(2))), receded(attrs)).translate(x + c, y + c)
                    }
                    Some(Glyph::Circle(opacity)) => {
                        let attrs = Attrs::new().set("fill", fill.as_str()).set("stroke", fill.as_str()).num("stroke-width", STROKE).num("opacity", *opacity);
                        Node::path(Role::Legend, scene_path(&VegaSymbol::Circle.draw(self.size.powi(2))), receded(attrs)).translate(x + c, y + c)
                    }
                    Some(Glyph::Palette { slot, .. }) => {
                        let style = &self.line_styles[slot.expect("the plot hands its line slots to the legend before it draws")];
                        let segment = scene_path(&VegaSymbol::Stroke.draw((2.0 * self.size).powi(2)));
                        let ink = Node::path(Role::Legend, segment.clone(), receded(style.ink(fill, "round", None, None)));
                        let inline = style.inline(&self.line_canvas, "round").map(|attrs| Node::path(Role::Legend, segment, attrs));
                        Node::group(Role::Legend, Attrs::new(), std::iter::once(ink).chain(inline).collect()).translate(x + c, y + c)
                    }
                    Some(Glyph::Disc) => Node::path(Role::Legend, scene_path(&VegaSymbol::Circle.draw(self.size.powi(2))), receded(paint)).translate(x + c, y + c),
                    // Drawn at the origin and translated, so the key pattern's tile origin is the key's own corner.
                    Some(Glyph::PatternKey) => Node::rect(Role::Legend, (0.0, 0.0, library::KEY_W * (self.size / SQUARE), library::KEY_H * (self.size / SQUARE)), Attrs::new().set("fill", fill.as_str())).translate(x + c - PATTERN_KEY_LEFT * (self.size / SQUARE), y + c - library::KEY_H * (self.size / SQUARE) / 2.0),
                    Some(Glyph::Authored(authored)) => Node::path(Role::Legend, scene_path(&authored.symbol.draw(self.size.powi(2))), receded(authored.attrs(fill))).translate(x + c, y + c),
                    Some(Glyph::Dash(lengths)) => crate::dash::swatch(lengths, &crate::dash::svg_value(lengths, false), fill, (x + c, y + c), self.size / SQUARE),
                    Some(Glyph::LightInk) => crate::dash::light_ink_swatch(fill, (x + c, y + c), self.size / SQUARE),
                    None if self.swatch.rect => Node::rect(Role::Legend, (x + c - self.size / 2.0, y + c - self.size / 2.0, self.size, self.size), receded(paint)),
                    None => Node::path(Role::Legend, scene_path(&entry_symbol.draw(self.size.powi(2))), receded(paint)).translate(x + c, y + c),
                };
                // An authored shape or a pattern key replaces the stroke, and the point with it.
                let point = self.points.get(idx).and_then(Option::as_ref).filter(|_| matches!(self.glyphs.get(idx), Some(Some(Glyph::Line)))).map(|point| {
                    let ink = point.color.as_deref().unwrap_or(fill);
                    let across = POINT_ACROSS.min(self.size);
                    let (across, attrs) = match &point.ring {
                        Some(interior) => (across - POINT_RING, Attrs::new().set("fill", interior.as_str()).set("stroke", ink).num("stroke-width", POINT_RING)),
                        None => (across, Attrs::new().set("fill", ink)),
                    };
                    Node::path(Role::Legend, scene_path(&VegaSymbol::Circle.draw(across.powi(2))), receded(attrs)).translate(x + c, y + c)
                });
                entry.push(Node::group(Role::Legend, legend_symbol_attrs(link.is_some()), std::iter::once(symbol).chain(point).collect()));
            }
            let text_at = (x + if noted { 0.0 } else { self.grid.label_x }, y + c + baseline_shift("middle", self.labels.size));
            let label_attrs = self.labels.attrs(Some("start"));
            let ink = crate::text::line_ink(text_at, self.label_widths[idx], self.labels.size, "start");
            let knockout = (self.halo > 0.0).then(|| Node::text(Role::Legend, text_at, halo(label_attrs.clone(), self.backdrop.ground(canvas), self.halo), label.as_str(), ink));
            let full = self.full.get(idx).and_then(Option::as_deref);
            let label_attrs = if noted && !self.hidden.is_empty() { more_series_attrs(label_attrs, &self.hidden) } else { label_attrs };
            let text = crate::text::text_revealing_full_name(Role::Legend, text_at, receded(label_attrs), (label.as_str(), self.label_widths[idx]), self.labels.size, full);
            let key = self.stamps_series.then(|| full.unwrap_or(label.as_str()));
            let button = match self.clicks.get(idx) {
                Some(Some(press)) => press_attrs(legend_label_attrs(key, false), press),
                _ => legend_label_attrs(key, link.is_some()),
            };
            entry.push(Node::group(Role::Legend, button, knockout.into_iter().chain([text]).collect()));
            match link {
                Some(link) => {
                    let anchor = Attrs::new().set("href", link.href.as_str()).set_if(link.recede.is_some(), "data-dbt-receded", "true");
                    cells.push(Node::new(Role::Chrome, anchor, scene::Shape::Link(entry)));
                }
                None => cells.extend(entry),
            }
        }
        children.push(Node::group(Role::Legend, legend_entries_attrs(), cells));
        let attrs = legend_attrs(self.aria().as_deref());
        Node::group(Role::Legend, match &self.pile {
            Some(pile) => attrs.set("data-dbt-pile", pile.as_str()),
            None => attrs,
        }, children)
    }

    /// Vega joins the entries with ", " for its own aria-label, ambiguous once a name holds a
    /// comma: the legend then says only how many series it names.
    fn aria(&self) -> Option<String> {
        self.entries.iter().any(|(_, label)| label.contains(',')).then(|| {
            let distinct = self.entries.iter().map(|(_, label)| label).collect::<std::collections::BTreeSet<_>>().len();
            display_text::language::tr("series.count", Some(distinct as u64), &[]).expect("every language catalog words series.count")
        })
    }
}

/// `gutters` with a right strip `width` wide joined at the unceiled ink edge (`scatter/layout.rs`'s fit
/// pass: `right_edge + VEGA_LEGEND_OFFSET + w`); Vega ceils it after the fit, when it is drawn.
pub(crate) fn right_reach(gutters: Insets, axis: Insets, width: f64) -> Insets {
    let origin = edge_origin(LegendEdge::Right, (0.0, axis.right.max(0.0)), (0.0, 0.0), (width, 0.0));
    Insets { right: gutters.right.max(fit_point(LegendEdge::Right, origin, (width, 0.0)).0), ..gutters }
}

/// `gutters` with a strip of `size` on `side`, standing at `origin`, joined to the view bounds by its far edge alone.
pub(crate) fn strip_reach(side: LegendEdge, origin: (f64, f64), size: (f64, f64), gutters: Insets, plot: Size, axis: Insets) -> Insets {
    match side {
        LegendEdge::Right => right_reach(gutters, axis, size.0),
        LegendEdge::Left => Insets { left: gutters.left.max(-fit_point(LegendEdge::Left, origin, size).0), ..gutters },
        LegendEdge::Top => Insets { top: gutters.top.max(-origin.1), ..gutters },
        LegendEdge::Bottom => Insets { bottom: gutters.bottom.max(origin.1 + size.1 - plot.height), ..gutters },
    }
}

/// Where a reserved strip of `size` on `edge` stands beside the plot, before any `align` slide.
fn strip_origin(edge: LegendEdge, size: (f64, f64), plot: Size, axis: Insets, marks_top: f64, x_bottom: f64) -> (f64, f64) {
    match edge {
        LegendEdge::Right => (right_origin(plot, axis), 0.0),
        LegendEdge::Left => (left_origin(axis, size.0), 0.0),
        LegendEdge::Top => reserved_origin(LegendEdge::Top, (0.0, 0.0), (-marks_top, 0.0), size),
        LegendEdge::Bottom => reserved_origin(LegendEdge::Bottom, (0.0, 0.0), (0.0, plot.height + x_bottom.max(0.0)), size),
    }
}

/// The x of a left strip `width` wide beside the plot and its y axis.
fn left_origin(axis: Insets, width: f64) -> f64 {
    reserved_origin(LegendEdge::Left, (-axis.left.max(0.0), 0.0), (0.0, 0.0), (width, 0.0)).0
}

/// The x of a right strip beside the plot and its y axis.
pub(crate) fn right_origin(plot: Size, axis: Insets) -> f64 {
    reserved_origin(LegendEdge::Right, (0.0, plot.width + axis.right.max(0.0)), (0.0, 0.0), (0.0, 0.0)).0
}

/// Vega's `legend.layout` margin between legends stacked on a strip (`VEGA_LEGEND_GROUP_MARGIN`).
pub const GROUP_MARGIN: f64 = 8.0;

/// Legend boxes `(w, h)` in registration order, stacked `GROUP_MARGIN` apart along x (`along_x`) or y: each
/// box's offset along the stack, and the stack's `(width, height)`.
pub fn stack_legends(blocks: &[(f64, f64)], along_x: bool) -> (Vec<f64>, (f64, f64)) {
    let mut cursor = 0.0_f64;
    let (mut across, mut offsets) = (0.0_f64, Vec::new());
    for &(w, h) in blocks {
        offsets.push(cursor);
        cursor += if along_x { w } else { h } + GROUP_MARGIN;
        across = across.max(if along_x { h } else { w });
    }
    let along = (cursor - GROUP_MARGIN).max(0.0);
    (offsets, if along_x { (along, across) } else { (across, along) })
}

/// A reserved strip's origin on bounds taken as given: a side legend sits `OFFSET` past (right) or short of
/// (left) `x_bounds`, a top or bottom one the same off `y_bounds` (`legend_edge_origin`).
pub fn edge_origin(edge: LegendEdge, x_bounds: (f64, f64), y_bounds: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    match edge {
        LegendEdge::Left => (x_bounds.0 - OFFSET - size.0, 0.0),
        LegendEdge::Right => (x_bounds.1 + OFFSET, 0.0),
        LegendEdge::Top => (0.0, y_bounds.0 - OFFSET - size.1),
        LegendEdge::Bottom => (0.0, y_bounds.1 + OFFSET),
    }
}

/// A reserved strip's origin on Vega's rounded bounds: the far edges floor and the near edges ceil
/// (`legend_origin`).
pub fn reserved_origin(edge: LegendEdge, x_bounds: (f64, f64), y_bounds: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    edge_origin(edge, (x_bounds.0.floor(), x_bounds.1.ceil()), (y_bounds.0.floor(), y_bounds.1.ceil()), size)
}

/// The one point a reserved strip at `origin` with `size` adds to the view bounds: its own axis only, so a legend taller
/// (or wider) than its plot gives the plot nothing to shrink by (`legend_fit_bounds`).
pub fn fit_point(edge: LegendEdge, origin: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    match edge {
        LegendEdge::Left => (origin.0, 0.0),
        LegendEdge::Right => (origin.0 + size.0, 0.0),
        LegendEdge::Top => (0.0, origin.1),
        LegendEdge::Bottom => (0.0, origin.1 + size.1),
    }
}

/// `ShapeLegend`'s faces: Vega-Lite gives the shape encoding no legend config, so Vega's own `guide-title`
/// (11px bold `#000`) and `guide-label` (10px `#000`) apply (`vega-parser/src/config.js`), `labelOffset` 4.
const SHAPE_TITLE_SIZE: f64 = 11.0;
const SHAPE_LABEL_SIZE: f64 = 10.0;
const SHAPE_LABEL_OFFSET: f64 = 4.0;
const SHAPE_INK: &str = "#000";

/// How a shape legend's symbols are filled (`legend/encode.ts` `symbols()` in vega-lite): an unfilled mark
/// keeps its interior, ringed in the mark's own color unless a color channel makes the stroke a field
/// reference, which leaves it unset; a rule layer's point makes it the rules' ink; beside a color channel the fill is a
/// field reference, black; else the mark's own fill survives.
#[derive(Debug, Clone, PartialEq)]
enum ShapeFill {
    Mark(String),
    Black,
    Ring { interior: String, stroke: Option<String> },
}

/// A shape channel's legend, which no legend config styles: its title (the field as authored) over one
/// row per category in the scale's order, each bounded by its own symbol.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeLegend {
    title: (Ink, String),
    title_width: f64,
    /// `None` at regular weight, which writes no attribute.
    label_weight: Option<String>,
    labels: Ink,
    entries: Vec<(VegaSymbol, String)>,
    label_widths: Vec<f64>,
    fill: ShapeFill,
    opacity: f64,
    /// The side of the glyph box (`symbol.size`).
    size: f64,
    grid: Grid,
    width: f64,
    height: f64,
    band: f64,
    /// The space between the entries and the box's edge, and the box behind them.
    pad: f64,
    backdrop: Backdrop,
}

/// Whether the plot's points are painted by a color channel rather than one mark color: it has a legend of series, and
/// that is not just a color-less base named beside its layers.
fn color_channel(plot: &Plane) -> bool {
    let layered = plot.layers().len() > 1;
    let split = base_split(plot);
    plot.gradient().is_some() || (!plot.legends().is_empty() && (split || !layered))
}

/// Whether the base mark's own points split into color series: a layer's `color:` splits only its own marks, and the legend's
/// symbols stay in the base's one fill.
fn base_split(plot: &Plane) -> bool {
    plot.layers().first().is_some_and(|base| base.panels.iter().flatten().any(|datum| matches!(plot.series()[datum.series].key, SeriesKey::Value(_))))
}

/// The series that paints a color-less plot's points: its one series, or the base ahead of its layers' own.
fn mark_series(plot: &Plane) -> Result<&Series, Diagnostic> {
    match plot.series() {
        [series] => Ok(series),
        [base, ..] if plot.layers().len() > 1 && matches!(base.key, SeriesKey::Measure(_)) => Ok(base),
        _ => Err(diag::err_internal("a legend with no color channel beside several series")),
    }
}

impl ShapeLegend {
    /// The legend of the plot's shape channel, or `None` where it has none. `colored` is whether the plot names a color
    /// channel, drawn or hidden.
    fn of(plot: &Plane, authored: &AuthoredLegend, book: &FontBook, colored: bool) -> Result<Option<Self>, Diagnostic> {
        let Some((scale, style)) = plot.layers().iter().find_map(|layer| match (&layer.mark, plot.mark_style().points.as_ref()) {
            (Mark::Points { shape: Shape::Channel(scale), .. }, Some(style)) => Some((scale, style)),
            _ => None,
        }) else {
            return Ok(None);
        };
        if scale.on_color {
            return Ok(None);
        }
        let fill = match (&style.unfilled, colored) {
            (Some(Unfilled { interior, stroke }), _) => ShapeFill::Ring { interior: interior.clone(), stroke: stroke.clone() },
            (None, true) => ShapeFill::Black,
            (None, false) => {
                let fill = mark_series(plot)?.paint.rgba();
                ShapeFill::Mark(dbt_charts_color::rgb01_to_hex(fill.0, fill.1, fill.2))
            }
        };
        let label_weight = authored.style.base.label.element.font.weight.clone();
        let face = |size: f64, weight: FontWeightValue| Ink::of(&Face { family: scale.font.clone(), features: scale.font_features.clone(), size, weight, color: SHAPE_INK.to_string(), italic: false });
        let (title_ink, labels_ink) = (face(SHAPE_TITLE_SIZE, FontWeightValue::Number(400.0))?, face(SHAPE_LABEL_SIZE, label_weight.clone())?);
        let label_weight = Some(crate::families::failed::Weight::of(&label_weight).attr()).filter(|weight| weight != "400");
        let advance = |text: &str, ink: &Ink| book.run(text, &ink.font()).map(|run| run.advance).map_err(diag::err_internal);
        let entries: Vec<(VegaSymbol, String)> = scale.domain.iter().enumerate().map(|(index, label)| (scale.symbol(index), label.clone())).collect();
        let size = authored.style.base.symbol.size;
        let rows = entries.iter().map(|(symbol, label)| Ok((advance(label, &labels_ink)?, Reach::ringed(*symbol, size)))).collect::<Result<Vec<_>, Diagnostic>>()?;
        let grid = grid(SHAPE_LABEL_SIZE, SHAPE_LABEL_OFFSET, (authored.style.base.entry_gap.get(), size), &rows, 1, None);
        // The title is measured at the default weight: vl-convert's layout does not re-instance a
        // variable font for its bold.
        let title_width = advance(&scale.title, &title_ink)?;
        let (width, height, band) = boxed((grid.width, grid.height), grid.rows.is_empty(), Some((title_width, SHAPE_TITLE_SIZE)));
        let floats = decided(authored, false).overlay;
        let pad = inset(&authored.style.base, floats);
        let backdrop = Backdrop::of(&authored.style.base, floats);
        Ok(Some(Self { title: (title_ink, scale.title.clone()), title_width, label_weight, labels: labels_ink, entries, label_widths: rows.iter().map(|(width, _)| *width).collect(), fill, opacity: style.opacity, size, grid, width: width + 2.0 * pad, height: height + 2.0 * pad, band, pad, backdrop }))
    }

    /// The legend at `at`, as bare marks: Vega-Lite draws no legend group for it.
    fn nodes(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        let (title_ink, title) = &self.title;
        let boxed = self.backdrop.paints(canvas).then(|| self.backdrop.node((self.width, self.height), at));
        let at = (at.0 + self.pad, at.1 + self.pad);
        let text = |ink: &Ink, weight: Option<&str>, at: (f64, f64), (text, width): (&str, f64)| {
            let attrs = Attrs::new().vega("font-family", ink.family()).num("font-size", ink.size);
            let attrs = match weight {
                Some(weight) => attrs.set("font-weight", weight),
                None => attrs,
            };
            Node::text(Role::Legend, at, attrs.set("fill", SHAPE_INK), text, crate::text::line_ink(at, width, ink.size, "start"))
        };
        let mut nodes: Vec<Node> = boxed.into_iter().collect();
        nodes.push(text(title_ink, Some("bold"), (at.0, at.1 + baseline_shift("top", SHAPE_TITLE_SIZE)), (title, self.title_width)));
        let top = at.1 + self.band;
        let c = self.grid.size / 2.0;
        for (((symbol, label), row), width) in self.entries.iter().zip(&self.grid.rows).zip(&self.label_widths) {
            let y = top + row;
            let glyph = match &self.fill {
                ShapeFill::Mark(color) => Attrs::new().set("fill", color.as_str()),
                ShapeFill::Black => Attrs::new().set("fill", "black").set("fill-opacity", "1"),
                ShapeFill::Ring { interior, stroke } => {
                    let ring = Attrs::new().set("fill", interior.as_str());
                    match stroke {
                        Some(stroke) => ring.set("stroke", stroke.as_str()),
                        None => ring,
                    }
                }
            };
            let glyph = glyph.num("stroke-width", STROKE).num("opacity", self.opacity);
            nodes.push(Node::path(Role::Legend, scene_path(&symbol.draw(self.size.powi(2))), glyph).translate(at.0 + c, y + c));
            nodes.push(text(&self.labels, self.label_weight.as_deref(), (at.0 + self.grid.label_x, y + c + baseline_shift("middle", self.labels.size)), (label, *width)));
        }
        nodes
    }
}

/// `SIZE_LEGEND_LABEL_OFFSET`: the gap from a size legend's symbol cell to its label, which is
/// Vega-Lite's own `labelOffset` whatever the legend's label padding.
const SIZE_LABEL_OFFSET: f64 = 8.0;
/// The gap between a size legend's last entry and the scale note under it.
const SIZE_FOOTNOTE_GAP: f64 = 6.0;

/// A non-proportional size scale's note under the rows: its face, text and measured width, and the y the rows end at.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SizeFootnote {
    face: Ink,
    text: String,
    pub(crate) width: f64,
    bottom: f64,
}

impl SizeFootnote {
    pub(crate) fn lay_out(face: Ink, text: String, bottom: f64, advance: &impl Fn(&str, &Ink) -> Result<f64, Diagnostic>) -> Result<Self, Diagnostic> {
        Ok(Self { width: advance(&text, &face)?, face, text, bottom })
    }

    /// The band the note adds under the rows, one label line past the gap.
    pub(crate) fn band(label_size: f64) -> f64 {
        SIZE_FOOTNOTE_GAP + label_size
    }

    pub(crate) fn node(&self, (x, y): (f64, f64)) -> Node {
        let at = (x, y + self.bottom + SIZE_FOOTNOTE_GAP + baseline_shift("top", self.face.size));
        Node::text(Role::Legend, at, self.face.attrs(None), self.text.as_str(), crate::text::line_ink(at, self.width, self.face.size, "start"))
    }
}

/// How a size legend's circles are painted (`legend/encode.ts` `symbols()`, `SizePaint`): the mark's own constant
/// fill at its opacity, black beside a color channel, or an unfilled mark's interior under its ring.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SizePaint {
    Static(String),
    Field,
    /// Black beside a color channel, drawn as a point map's marks are: the marks' opacity on the fill and the circle.
    FieldAtOpacity,
    Ring { interior: String, stroke: Option<String> },
}

/// A size channel's legend: a title over one symbol per tick of the size scale's domain, each row as tall as its
/// own symbol and the symbol column as wide as the largest (`SizeLegend`; its rows are `sized_grid`). It stacks under
/// the side legend on the strip its legend's edge names.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeLegend {
    title: Option<(Ink, String)>,
    title_width: f64,
    labels: Ink,
    /// Per entry: its label, the symbol's area and its cell in the entries' frame.
    rows: Vec<SizeRow>,
    /// A non-proportional scale's note under the entries: its face, text and the y their bottom stands at in the legend.
    footnote: Option<SizeFootnote>,
    symbol: VegaSymbol,
    paint: SizePaint,
    opacity: f64,
    band: f64,
    width: f64,
    height: f64,
    /// The space between the entries and the box's edge, and the box behind them.
    pad: f64,
    backdrop: Backdrop,
}

#[derive(Debug, Clone, PartialEq)]
struct SizeRow {
    label: String,
    /// Where a column's labels end, standing their numbers on one decimal mark; none in a row or over dates.
    ends_at: Option<f64>,
    label_width: f64,
    area: f64,
    cell: SizeCell,
}

/// One entry of a size legend in its legend's frame: the entry cell's top `y`, the symbol center's
/// `(symbol_x, c)` and the label's `label_x` (the label shares the symbol's vertical center `y + c`).
#[derive(Debug, Clone, PartialEq)]
pub struct SizeCell {
    pub y: f64,
    pub c: f64,
    pub symbol_x: f64,
    pub label_x: f64,
}

/// A size legend laid out as one horizontal row, one column per entry (`direction: horizontal`): each
/// entry's cell is its own symbol size, the columns `gridLayout`'s `columnPadding` (10) past the last
/// column's ceiled right bound and any negative left bound of their own, and every entry vertically
/// centered in the row (whose height is its lowest entry bottom, ceiled): a probe of Vega's
/// `gridLayout` on a size legend. `glyph` is the symbol's extents at radius 1. Returns the
/// cells, the row's height and its ink width.
pub fn size_legend_row(sizes: &[f64], label_ws: &[f64], font_size: f64, label_offset: f64, glyph: Extents, entry_gap: f64) -> (Vec<SizeCell>, f64, f64) {
    let n = sizes.len();
    let cell = |size: f64| (size.sqrt() + STROKE).ceil().max(font_size);
    let c: Vec<f64> = sizes.iter().map(|&s| cell(s) / 2.0).collect();
    let half_x: Vec<f64> = sizes.iter().map(|&s| s.sqrt() / 2.0 * glyph.x).collect();
    let half_y: Vec<f64> = sizes.iter().map(|&s| s.sqrt() / 2.0 * glyph.down).collect();
    let text_y1 = |c: f64| c + (0.3 * font_size).round() - (0.8 * font_size).round();
    let x1: Vec<f64> = (0..n).map(|i| c[i] - half_x[i] - STROKE).collect();
    let label_x: Vec<f64> = (0..n).map(|i| 2.0 * c[i] + label_offset).collect();
    let x2: Vec<f64> = (0..n).map(|i| (c[i] + half_x[i] + STROKE).max(label_x[i] + label_ws[i])).collect();
    let y2: Vec<f64> = (0..n).map(|i| (c[i] + half_y[i] + STROKE).max(text_y1(c[i]) + font_size)).collect();
    let neg = |v: f64| if v < 0.0 { (-v).ceil() } else { 0.0 };
    let mut col_x = vec![0.0; n];
    for i in 1..n {
        col_x[i] = col_x[i - 1] + entry_gap + neg(x1[i]) + x2[i - 1].ceil();
    }
    // The row is as tall as its lowest entry's bottom: an entry group's top edge is its own origin, so ink
    // above it adds no height.
    let box_h = y2.iter().copied().fold(0.0, f64::max).ceil();
    let cells = (0..n).map(|i| SizeCell { y: (box_h - y2[i]) / 2.0, c: c[i], symbol_x: col_x[i] + c[i], label_x: col_x[i] + label_x[i] }).collect();
    let width = (0..n).map(|i| col_x[i] + x2[i]).fold(0.0, f64::max);
    (cells, box_h, width)
}

/// A size legend before layout: what a scatter's plane and authored legend resolve to, and what bind hands a point map as its
/// [`SizeKey`]. `entries` are each tick's label and symbol area, bottom of the domain first; `row` lays them in one horizontal
/// row, small to big, and a column draws them biggest on top; `floats` is a legend over the marks, which pads its box.
struct SizeInput<'a> {
    title: Option<(Ink, String)>,
    labels: Ink,
    entries: Vec<(LegendNumeral, f64)>,
    symbol: VegaSymbol,
    paint: SizePaint,
    opacity: f64,
    footnote: Option<&'a bind::bound::SizeFootnote>,
    label_offset: f64,
    row: bool,
    base: &'a LegendStyleBase,
    floats: bool,
}

impl SizeInput<'_> {
    fn lay_out(self, context: &Context, book: &FontBook) -> Result<SizeLegend, Diagnostic> {
        let Self { title, labels, entries, symbol, paint, opacity, footnote, label_offset, row, base, floats } = self;
        let column = !row && !entries.iter().any(|(label, _)| label.is_date());
        let labels = if row { labels } else { labels.tabular() };
        let mut entries = entries
            .into_iter()
            .map(|(label, area)| Ok((column_text(context, label.as_ref(), label.pad().filter(|_| column), (labels.family(), labels.features()), book)?, area)))
            .collect::<Result<Vec<(String, f64)>, Diagnostic>>()?;
        if !row {
            entries.reverse();
        }
        // Vega measures a legend's text by family and size alone, whatever weight it paints at.
        let advance = |text: &str, ink: &Ink| book.run(text, &Font { weight: None, ..ink.font() }).map(|run| run.advance).map_err(diag::err_internal);
        let widths = entries.iter().map(|(label, _)| advance(label, &labels)).collect::<Result<Vec<_>, _>>()?;
        let title_width = title.as_ref().map(|(face, text)| advance(text, face)).transpose()?.unwrap_or(0.0);
        let font = labels.size;
        let (cells, laid) = if entries.is_empty() {
            (Vec::new(), (0.0, 0.0))
        } else if row {
            let areas: Vec<f64> = entries.iter().map(|(_, area)| *area).collect();
            let (cells, height, width) = size_legend_row(&areas, &widths, font, label_offset, symbol.extents(4.0), base.entry_gap.get());
            (cells, (width, height))
        } else {
            let slots: Vec<(f64, Reach)> = entries.iter().zip(&widths).map(|((_, area), width)| (*width, Reach::ringed_at(symbol, *area))).collect();
            let sizes: Vec<f64> = entries.iter().map(|(_, area)| cell(*area, STROKE, font)).collect();
            let laid = sized_grid(font, label_offset, base.entry_gap.get(), &slots, &sizes, 1);
            let cells = sizes.iter().zip(&laid.rows).map(|(size, &y)| SizeCell { y, c: size / 2.0, symbol_x: laid.size / 2.0, label_x: laid.label_x }).collect();
            (cells, (laid.width, laid.height))
        };
        let (width, height, band) = boxed(laid, entries.is_empty(), title.as_ref().map(|(face, _)| (title_width, face.size)));
        let footnote = footnote.map(|note| SizeFootnote::lay_out(labels.inked(&note.ink), note.text.clone(), height, &advance)).transpose()?;
        let (width, height) = footnote.as_ref().map_or((width, height), |note| (width.max(note.width.ceil()), height + SizeFootnote::band(font)));
        let widest = widths.iter().copied().fold(0.0_f64, f64::max);
        let rows = entries.into_iter().zip(cells).zip(&widths).map(|(((label, area), cell), &label_width)| SizeRow { label, ends_at: column.then_some(cell.label_x + widest), label_width, area, cell }).collect();
        let pad = inset(base, floats);
        Ok(SizeLegend { title, title_width, labels, rows, footnote, symbol, paint, opacity, band, width: width + 2.0 * pad, height: height + 2.0 * pad, pad, backdrop: Backdrop::of(base, floats) })
    }
}

impl SizeLegend {
    /// The legend of the plot's size channel, or `None` where it has none or its legend is hidden. `beside` is the
    /// edge of a side legend naming a color channel, whose strip this legend shares: along a top strip it is one
    /// untitled row, as the color legend's row is.
    fn of(plot: &Plane, authored: &AuthoredLegend, book: &FontBook, beside: Option<LegendEdge>) -> Result<Option<Self>, Diagnostic> {
    let context = plot.context();
        let colored = color_channel(plot);
        let Some((scale, shape, style)) = plot.layers().iter().find_map(|layer| match (&layer.mark, plot.mark_style().points.as_ref()) {
            (Mark::Points { shape, size: Some(scale) }, Some(style)) => Some((scale, shape, style)),
            _ => None,
        }) else {
            return Ok(None);
        };
        if hidden(authored) {
            return Ok(None);
        }
        let (base, side) = strip(authored, false);
        let side = beside.unwrap_or(side);
        // A legend reads along a top strip and down a side one unless its direction is authored.
        let row = match base.direction {
            Engine::Value(direction) => direction == LegendDirection::Horizontal,
            _ => matches!(side, LegendEdge::Top | LegendEdge::Bottom),
        };
        let symbol = match shape {
            Shape::Symbol(symbol) => *symbol,
            Shape::Channel(_) => VegaSymbol::Circle,
        };
        let paint = match (&style.unfilled, colored) {
            (Some(Unfilled { interior, stroke }), _) => SizePaint::Ring { interior: interior.clone(), stroke: stroke.clone() },
            (None, true) => SizePaint::Field,
            (None, false) => {
                let fill = mark_series(plot)?.paint.rgba();
                SizePaint::Static(dbt_charts_color::rgb01_to_hex(fill.0, fill.1, fill.2))
            }
        };
        let labels = ink(&base.label.element.font)?;
        let (ticks, names) = scale.ladder(context)?;
        let entries = names.into_iter().zip(ticks.iter().map(|&tick| scale.area(tick))).collect();
        // A top row drops its title unless the title is authored visible.
        let shown = match base.title.visible {
            Engine::Value(visible) => visible,
            _ => !(row && side == LegendEdge::Top),
        };
        let title = shown.then(|| Ok::<_, Diagnostic>((ink(&base.title.element.font)?, scale.title.clone()))).transpose()?;
        let floats = decided(authored, false).overlay;
        let input = SizeInput { title, labels, entries, symbol, paint, opacity: style.opacity, footnote: scale.footnote.as_ref(), label_offset: SIZE_LABEL_OFFSET, row, base, floats };
        input.lay_out(context, book).map(Some)
    }

    /// A point map's size legend over the bound key: the circles the map draws, in Vega's own faces, at the marks' `opacity`.
    pub fn keyed(context: &Context, key: &SizeKey, opacity: f64, book: &FontBook) -> Result<Self, Diagnostic> {
        let labels = ink(&key.base.label.element.font)?.plain(true);
        let title = (!key.title.is_empty()).then(|| Ok::<_, Diagnostic>((ink(&key.base.title.element.font)?.plain(true), key.title.clone()))).transpose()?;
        let paint = match &key.paint {
            bind::bound::SizePaint::Fill(fill) => SizePaint::Static(fill.clone()),
            bind::bound::SizePaint::Black => SizePaint::FieldAtOpacity,
            bind::bound::SizePaint::Ring { interior, stroke } => SizePaint::Ring { interior: interior.clone(), stroke: Some(stroke.clone()) },
        };
        let entries = key.labels.iter().cloned().zip(key.areas.iter().copied()).collect();
        let input = SizeInput { title, labels, entries, symbol: VegaSymbol::Circle, paint, opacity, footnote: key.footnote.as_ref(), label_offset: key.base.label.element.padding, row: false, base: &key.base, floats: false };
        input.lay_out(context, book)
    }

    /// The box `(width, height)`.
    pub fn size(&self) -> (f64, f64) {
        (self.width, self.height)
    }

    /// The legend at `at`, as bare marks.
    pub fn nodes(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        let mut nodes: Vec<Node> = self.backdrop.paints(canvas).then(|| self.backdrop.node((self.width, self.height), at)).into_iter().collect();
        let at = (at.0 + self.pad, at.1 + self.pad);
        if let Some((face, text)) = &self.title {
            let title_at = (at.0, at.1 + baseline_shift("top", face.size));
            nodes.push(Node::text(Role::Legend, title_at, face.attrs(None), text.as_str(), crate::text::line_ink(title_at, self.title_width, face.size, "start")));
        }
        let top = at.1 + self.band;
        for row in &self.rows {
            let (y, c) = (top + row.cell.y, row.cell.c);
            let attrs = match &self.paint {
                SizePaint::Static(fill) => Attrs::new().set("fill", fill.as_str()).num("opacity", self.opacity).num("stroke-width", STROKE),
                SizePaint::Field => Attrs::new().set("fill", "black").set("stroke", "transparent").num("stroke-width", STROKE),
                SizePaint::FieldAtOpacity => Attrs::new().set("fill", "black").num("fill-opacity", self.opacity).num("stroke-width", STROKE).num("opacity", self.opacity),
                SizePaint::Ring { interior, stroke } => {
                    let ring = Attrs::new().set("fill", interior.as_str());
                    let ring = match stroke {
                        Some(stroke) => ring.set("stroke", stroke.as_str()),
                        None => ring,
                    };
                    ring.num("stroke-width", STROKE).num("opacity", self.opacity)
                }
            };
            // An outlined circle's stroke sits inside its radius, as an outlined point's does.
            let area = if matches!(self.paint, SizePaint::Ring { .. }) { crate::plot::points::inset_area(row.area, STROKE) } else { row.area };
            nodes.push(Node::path(Role::Legend, scene_path(&self.symbol.draw(area)), attrs).translate(at.0 + row.cell.symbol_x, y + c));
            let anchor = if row.ends_at.is_some() { "end" } else { "start" };
            let label_at = (at.0 + row.ends_at.unwrap_or(row.cell.label_x), y + c + baseline_shift("middle", self.labels.size));
            let text = Node::text(Role::Legend, label_at, self.labels.attrs(row.ends_at.map(|_| "end")), row.label.as_str(), crate::text::line_ink(label_at, row.label_width, self.labels.size, anchor));
            nodes.push(Node::group(Role::Legend, legend_label_attrs(None, false), vec![text]));
        }
        nodes.extend(self.footnote.as_ref().map(|note| note.node(at)));
        nodes
    }
}

/// The legends a plot draws: the side legend, then the size legend, each `GROUP_MARGIN` under the last on the strip their
/// legend's edge names (`stack_legends`), their boxes sharing the strip's origin, and the shape legend, which always
/// stands on the right strip: under the others when that is their strip, alone at its top beside a left one.
/// The shape legend paints ahead of the size legend, though it stacks below it. A continuous
/// color's bar stands alone on its strip,
/// sized to the plot's height on every fit pass.
#[derive(Debug, Clone)]
pub struct Legends {
    side: Option<SideLegend>,
    size: Option<SizeLegend>,
    shape: Option<ShapeLegend>,
    gradient: Option<Gradient>,
    /// The legend of each layer colored by a number, stacked after the side and size legends on the side legend's strip.
    layers: Vec<LayerLegend>,
    /// The card the plot stands in: each layer's color bar is sized against the chart's own box,
    /// not the fitted plot
    /// (`NumericLegends::stack`'s unit), so a narrow card shortens it.
    card: Size,
    /// The edge the authored legend names, where a side, size or shape legend is drawn: the shape legend takes the
    /// right strip whatever it is, but fits by its whole box unless it is `Right` (`right_strip`).
    edge: Option<LegendEdge>,
    /// How far right of the stack's origin the shape legend stands beside a left stack, once the fitted plot is known
    /// ([`Self::at_plot`]); it draws only then, as a color bar does.
    shape_at: Option<(f64, f64)>,
    /// Where the shape legend stands from the floating legend's origin, once the fitted plot is known: it keeps the right strip, and
    /// the two slide along it as one block.
    shape_float: Option<(f64, f64)>,
    /// Where a size legend stands that floats over the plot with no color legend or bar to float beside: a tiny card's in its top corner.
    size_float: Option<Placement>,
    /// A top or bottom strip whose legends side by side would run past the room a top row has: it stacks them one under the next.
    stacks_down: bool,
}

/// One of a plot's legends on its own: the edge it stands on, its box, and its marks.
pub struct LegendPart<'a> {
    pub side: LegendEdge,
    pub size: (f64, f64),
    drawn: Drawn<'a>,
}

enum Drawn<'a> {
    LegendEdge(&'a SideLegend),
    Size(&'a SizeLegend),
    Shape(&'a ShapeLegend),
    /// Every legend of the plot as one block, stacked as a layered plot stacks them (`Legends::nodes`).
    Stack(&'a Legends),
}

impl LegendPart<'_> {
    /// Whether this is the shape legend, which stands on the right whatever edge the others name.
    pub fn is_shape(&self) -> bool {
        matches!(self.drawn, Drawn::Shape(_))
    }

    /// The legend with its box's top-left at `at`, a floating one's labels outlined in `canvas`; a line palette's entries draw the
    /// style of the slot each series was given (`slots`, by layer then series).
    pub fn nodes_with_slots(&self, at: (f64, f64), canvas: &str, slots: &[Vec<usize>]) -> Vec<Node> {
        match self.drawn {
            Drawn::LegendEdge(side) => side.clone().with_line_slots(slots, canvas).paint(at, canvas),
            Drawn::Size(size) => size.nodes(at, canvas),
            Drawn::Shape(shape) => shape.nodes(at, canvas),
            Drawn::Stack(all) => Legends { shape: None, ..(*all).clone() }.with_line_slots(slots, canvas).nodes(at, canvas),
        }
    }

    /// The clear control of the color legend drawn with its box's top-left at `at` (see [`SideLegend::clear`]).
    pub fn clear(&self, at: (f64, f64), inset: Inset, fonts: &FontBook) -> Result<Option<Node>, Diagnostic> {
        match self.drawn {
            Drawn::LegendEdge(side) => side.clear(at, false, inset, fonts),
            Drawn::Stack(all) => all.clear(at, inset, fonts),
            Drawn::Size(_) | Drawn::Shape(_) => Ok(None),
        }
    }

    /// The legend with its box's top-left at `at`, a floating one's labels outlined in `canvas`.
    pub fn nodes(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        match self.drawn {
            Drawn::LegendEdge(side) => side.paint(at, canvas),
            Drawn::Size(size) => size.nodes(at, canvas),
            Drawn::Shape(shape) => shape.nodes(at, canvas),
            Drawn::Stack(all) => Legends { shape: None, ..(*all).clone() }.nodes(at, canvas),
        }
    }
}

/// A layer's legend over its own color scale: the circles of a line or area layer's, or a scatter or bar layer's color bar, which
/// is laid out against the card's box.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // one per layer
enum LayerLegend {
    Discs(SideLegend),
    Bar(Gradient),
}

impl LayerLegend {
    /// The box, which a bar has once laid out beside a plot ([`Legends::at_plot`]).
    fn size(&self) -> (f64, f64) {
        match self {
            Self::Discs(discs) => discs.size(),
            Self::Bar(bar) => bar.laid.as_ref().map_or((0.0, 0.0), GradientLegend::size),
        }
    }

    fn paint(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        match self {
            Self::Discs(discs) => discs.paint(at, canvas),
            Self::Bar(bar) => bar.drawn.iter().chain(&bar.laid).take(1).flat_map(|laid| laid.nodes(at, canvas)).collect(),
        }
    }

    fn laid_beside(mut self, context: &Context, unit: Size, book: &FontBook) -> Result<Self, Diagnostic> {
        if let Self::Bar(bar) = &mut self {
            bar.laid = Some(GradientLegend::lay_out(context, &bar.key, &bar.id, book, unit)?);
        }
        Ok(self)
    }

    /// A bar drawn for the plot it stands beside, in the box [`Self::laid_beside`] measured for the card.
    fn drawn_beside(mut self, context: &Context, plot: Size, book: &FontBook) -> Result<Self, Diagnostic> {
        if let Self::Bar(bar) = &mut self {
            bar.drawn = Some(GradientLegend::lay_out(context, &bar.key, &bar.id, book, plot)?);
        }
        Ok(self)
    }
}

/// A color bar to lay out beside each candidate plot, and the one laid out beside the fitted plot.
#[derive(Debug, Clone)]
struct Gradient {
    key: GradientKey,
    id: String,
    laid: Option<GradientLegend>,
    /// A layer's bar as drawn: a stack of numeric legends is measured against the card and each bar
    /// is drawn for the plot's own
    /// unit (`nodes_after`), so a narrow card's bar is shorter than the box it was given.
    drawn: Option<GradientLegend>,
}

/// The symbol limit the authored legend sets, which the plot-height floor charges its entries by.
pub fn symbol_limit(authored: &AuthoredLegend) -> Option<usize> {
    authored.style.base.limit.map(|limit| limit as usize)
}

impl Legends {
    /// Whether the side legend keeps only the entries its card holds, folding the rest into its "+N more" note.
    pub(crate) fn folded(&self) -> bool {
        self.side.as_ref().is_some_and(|side| !side.hidden.is_empty())
    }

    /// Each layer's color bar laid out beside a panel of `unit`, which a facet's strip measures it against.
    pub fn layers_beside(mut self, context: &Context, unit: Size, book: &FontBook) -> Result<Self, Diagnostic> {
        self.layers = self.layers.into_iter().map(|layer| layer.laid_beside(context, unit, book).and_then(|layer| layer.drawn_beside(context, unit, book))).collect::<Result<_, _>>()?;
        Ok(self)
    }

    /// The legends with their line-palette entries drawing the style of each series' slot, `slots` by series.
    pub fn with_line_slots(mut self, slots: &[Vec<usize>], canvas: &str) -> Self {
        self.side = self.side.map(|side| side.with_line_slots(slots, canvas));
        self
    }

    /// The edge the legends stand on, where any is drawn.
    pub fn edge(&self) -> Option<LegendEdge> {
        self.edge
    }

    /// The color bar's key as the legends decided it (a tiny card's folded into an untitled top row).
    pub fn gradient_key(&self) -> Option<&GradientKey> {
        self.gradient.as_ref().map(|gradient| &gradient.key)
    }

    /// The clear control of the side strip drawn at `origin` (see [`SideLegend::clear`]).
    pub fn clear(&self, origin: (f64, f64), inset: Inset, fonts: &FontBook) -> Result<Option<Node>, Diagnostic> {
        match &self.side {
            Some(side) => side.clear(origin, !self.layers.is_empty(), inset, fonts),
            None => Ok(None),
        }
    }

    /// The side strip, where it stands above the plot.
    pub fn top_strip(&self) -> Option<&SideLegend> {
        self.side.as_ref().filter(|side| side.side == LegendEdge::Top)
    }

    /// The plot's legends, or `None` where it names none; a color bar's gradient is named `gradient_id`.
    pub fn of(plot: &Plane, authored: &AuthoredLegend, position: Option<LegendEdge>, book: &FontBook, card: Size, room: Option<f64>, (gradient_id, layer_id, chart_id): (Option<&str>, &str, &str)) -> Result<Option<Self>, Diagnostic> {
        let side = SideLegend::of(plot, authored, position, book, card, room, chart_id)?;
        // A tiny card folds a size legend beside no color legend into one untitled row on the top
        // strip.
        let folded = (folds_tiny(plot, card.width) && !decided(authored, false).overlay).then_some(LegendEdge::Top);
        // A tiny card folds a floating size legend, with no color legend beside it, into the top corner as it folds every other.
        let tiny_float = (side.is_none() && folds_tiny(plot, card.width) && decided(authored, false).overlay).then_some(LegendEdge::Top);
        let size = SizeLegend::of(plot, authored, book, side.as_ref().map(SideLegend::side).or(folded).or(tiny_float))?;
        // A hidden key leaves a number color no gradient, but its `Value`-keyed series still paint the points: the shape legend beside it is the hidden-color case.
        let colored = color_channel(plot) || (hidden(authored) && base_split(plot));
        let shape = ShapeLegend::of(plot, authored, book, colored)?;
        // A tiny card folds a number-colored line's legend into the compact top strip as it folds every other (`tiny_top_legend`).
        let top = forced_top(plot, card.width) || (folds_tiny(plot, card.width) && plot.magnitude_colored() && !plot.layer_gradients().is_empty());
        let layers = Self::layer_circles(plot, authored, side.as_ref().map(SideLegend::side), top, book, layer_id)?;
        let gradient = match (plot.gradient(), gradient_id) {
            (None, _) => None,
            // A tiny card folds a color bar into an untitled row on the top strip unless its title
            // is authored visible.
            (Some(key), Some(id)) if side.is_none() && layers.is_empty() && (folded.is_some() || tiny_float.is_some()) => Some(Gradient { key: GradientKey { placement: Placement { edge: LegendEdge::Top, ..key.placement }, title: key.title.clone().filter(|_| authored.style.base.title.visible == Engine::Value(true)), base: LegendStyleBase { direction: Engine::Rule(Auto::Auto), ..key.base.clone() }, ..key.clone() }, id: id.to_string(), laid: None, drawn: None }),
            (Some(key), Some(id)) if side.is_none() && layers.is_empty() => Some(Gradient { key: key.clone(), id: id.to_string(), laid: None, drawn: None }),
            (Some(_), Some(_)) => return Err(diag::err_internal("a color bar shares its strip with a side legend or a layer's numeric legend")),
            (Some(_), None) => return Err(diag::err_internal("a color bar with no gradient id")),
        };
        let edge = match &side {
            Some(side) => Some(side.side()),
            None if size.is_some() && folded.is_some() => folded,
            None if size.is_some() && tiny_float.is_some() => tiny_float,
            None if size.is_some() || shape.is_some() || !layers.is_empty() => Some(edge_of(authored, top && size.is_none() && shape.is_none())),
            None => None,
        };
        let size_float = (side.is_none() && gradient.is_none() && size.is_some() && decided(authored, false).overlay).then(|| Placement { edge: tiny_float.unwrap_or_else(|| edge_of(authored, false)), ..decided(authored, false) });
        if !(side.is_some() || size.is_some() || shape.is_some() || gradient.is_some() || !layers.is_empty()) {
            return Ok(None);
        }
        let mut legends = Self { side, size, shape, gradient, layers, card, edge, shape_at: None, shape_float: None, size_float, stacks_down: false };
        let blocks = legends.stacked_blocks();
        legends.stacks_down = legends.along_x() && blocks.len() > 1 && stack_legends(&blocks, true).1 .0 > card.width - left_reserve(plot, &authored.style.base, book)?;
        Ok(Some(legends))
    }

    /// One legend per layer colored by a number, on the side legend's strip (`side`) or the one the author names: discs for a line
    /// or area layer, a color bar for a scatter or bar layer. Vega draws a legend per scale, so each layer's own scale has its own
    /// beside the shared one.
    fn layer_circles(plot: &Plane, authored: &AuthoredLegend, side: Option<LegendEdge>, top: bool, book: &FontBook, id_stem: &str) -> Result<Vec<LayerLegend>, Diagnostic> {
        if hidden(authored) {
            return Ok(Vec::new());
        }
        let edge = side.unwrap_or_else(|| edge_of(authored, top));
        let placement = Placement { edge, ..decided(authored, top) };
        let vertical = runs_vertical(&authored.style.base, edge);
        // A bar's legends are numbered after the plot's own color bar, if it has one.
        let first = usize::from(plot.gradient().is_some());
        plot.layer_gradients()
            .iter()
            .enumerate()
            .map(|(index, gradient)| {
                let title = (!hides_title(&authored.style.base, edge, vertical)).then_some(gradient.title.as_str());
                if let Some(scale) = &gradient.bar {
                    let key = GradientKey { scale: scale.clone(), ends: None, title: title.map(str::to_string), base: authored.style.base.clone(), plain: true, placement, format: gradient.format.clone(), tick: authored.tick.clone() };
                    return Ok(LayerLegend::Bar(Gradient { key, id: format!("{id_stem}-{}", first + index), laid: None, drawn: None }));
                }
                let flow = entry_flow(&authored.style.base, vertical, || Ok(None))?;
                SideLegend::discs(placement, flow, &gradient.entries, title, &authored.style.base, book).map(LayerLegend::Discs).map_err(Unfit::side)
            })
            .collect()
    }

    /// `gutters` with every strip's reach beside a plot of `plot`: the widest wins. A color bar is laid out at the plot's
    /// height and joins the fit by its far edge alone, as a side legend does.
    pub fn widen(&self, context: &Context, gutters: Insets, plot: Size, axis: Insets, marks_top: f64, x_bottom: f64, book: &FontBook) -> Result<Insets, Diagnostic> {
        let laid = Self { layers: self.layers.iter().cloned().map(|layer| layer.laid_beside(context, self.card, book)).collect::<Result<_, _>>()?, ..self.clone() };
        laid.widen_laid(context, gutters, plot, axis, marks_top, x_bottom, book)
    }

    fn widen_laid(&self, context: &Context, gutters: Insets, plot: Size, axis: Insets, marks_top: f64, x_bottom: f64, book: &FontBook) -> Result<Insets, Diagnostic> {
        if self.floats() {
            // The shape legend does not float with the rest: it keeps its strip on the right.
            // Under a floating legend it is not on a right strip, so it joins the fit by its whole box.
            return Ok(self.shape.iter().fold(gutters, |gutters, shape| {
                let gutters = right_reach(gutters, axis, shape.width);
                Insets { bottom: gutters.bottom.max(shape.height - plot.height), ..gutters }
            }));
        }
        if let Some(gradient) = &self.gradient {
            let laid = GradientLegend::lay_out(context, &gradient.key, &gradient.id, book, plot)?;
            let stack = self.bar_stack(&laid);
            let gutters = match laid.side() {
                LegendEdge::Left => Insets { left: gutters.left.max(-laid.origin_of_stack(plot, axis, stack, marks_top).0), ..gutters },
                LegendEdge::Right => right_reach(gutters, axis, laid.size().0),
                edge @ (LegendEdge::Top | LegendEdge::Bottom) => {
                    strip_reach(edge, laid.origin_of_stack(plot, Insets { bottom: x_bottom, ..axis }, stack, marks_top), stack, gutters, plot, axis)
                }
            };
            // The size and shape legends stack on the bar's strip: beside a side strip each is as wide as its own box, on a top or
            // bottom one the row's far edge joins the fit by the stack alone (above).
            let strip = laid.side();
            let gutters = self.size.iter().map(|size| size.width).fold(gutters, |gutters, width| match strip {
                LegendEdge::Left => Insets { left: gutters.left.max(-fit_point(LegendEdge::Left, (left_origin(axis, width), 0.0), (width, 0.0)).0), ..gutters },
                LegendEdge::Right => right_reach(gutters, axis, width),
                LegendEdge::Top | LegendEdge::Bottom => gutters,
            });
            // The shape legend keeps the right strip whatever edge the bar names.
            // Beside every strip but a right one it joins the fit by its whole box, so one taller than its plot costs the plot its height.
            return Ok(self.shape.iter().fold(gutters, |gutters, shape| {
                let gutters = right_reach(gutters, axis, shape.width);
                if strip == LegendEdge::Right { gutters } else { Insets { bottom: gutters.bottom.max(shape.height - plot.height), ..gutters } }
            }));
        }
        let left = self.edge == Some(LegendEdge::Left);
        let stacked = if let (Some(edge @ (LegendEdge::Top | LegendEdge::Bottom)), true) = (self.edge, self.size.is_some() || !self.layers.is_empty()) {
            let stack = self.stack_size();
            strip_reach(edge, strip_origin(edge, stack, plot, axis, marks_top, x_bottom), stack, gutters, plot, axis)
        } else if !left {
            let widened = self.side.as_ref().map_or(gutters, |side| side.widen(gutters, plot, axis, marks_top, x_bottom));
            let widened = self.size.iter().fold(widened, |gutters, size| right_reach(gutters, axis, size.width));
            self.layers.iter().fold(widened, |gutters, layer| right_reach(gutters, axis, layer.size().0))
        } else if self.side.is_some() || self.size.is_some() || !self.layers.is_empty() {
            let stack = self.stack_size();
            let origin = (left_origin(axis, stack.0), 0.0);
            Insets { left: gutters.left.max(-fit_point(LegendEdge::Left, origin, stack).0), ..gutters }
        } else {
            gutters
        };
        // Beside a left strip the shape legend joins the fit by its whole box (`Bounds::new(lx, 0, lx + w, h)`), so one taller
        // than its plot costs the plot its height; on the right strip it joins by its far edge alone.
        Ok(self.shape.iter().fold(stacked, |gutters, shape| {
            let gutters = right_reach(gutters, axis, shape.width);
            if left { Insets { bottom: gutters.bottom.max(shape.height - plot.height), ..gutters } } else { gutters }
        }))
    }

    /// The strip the color bar `bar` shares with the size legend: side by side on a top or bottom one, one under the next on a side one
    /// (`stack_legends`).
    fn bar_stack(&self, bar: &GradientLegend) -> (f64, f64) {
        let blocks: Vec<(f64, f64)> = std::iter::once(bar.size()).chain(self.size.iter().map(|size| (size.width, size.height))).collect();
        stack_legends(&blocks, matches!(bar.side(), LegendEdge::Top | LegendEdge::Bottom)).1
    }

    /// The strip the side and size legends share: the wider of the two, as tall as both stacked (`stack_legends`).
    fn stack_size(&self) -> (f64, f64) {
        stack_legends(&self.stacked_blocks(), self.along_x()).1
    }

    /// The block the legends place as one, floating at their corner or sliding along their edge: the stack, with the shape legend
    /// that stands under it on the right strip (beside a left strip it stands apart).
    fn placed_block(&self) -> (f64, f64) {
        let mut blocks = self.stacked_blocks();
        if !matches!(self.edge, Some(LegendEdge::Left | LegendEdge::Top | LegendEdge::Bottom)) && !self.floats() {
            blocks.extend(self.shape.iter().map(|shape| (shape.width, shape.height)));
        }
        stack_legends(&blocks, self.along_x()).1
    }

    /// A top or bottom strip stacks its legends side by side, a side strip one under the next (Vega's legend `layout`).
    fn along_x(&self) -> bool {
        matches!(self.edge, Some(LegendEdge::Top | LegendEdge::Bottom)) && !self.stacks_down
    }

    /// The boxes of the side and size legends, in the order they stack.
    fn stacked_blocks(&self) -> Vec<(f64, f64)> {
        self.own_blocks().into_iter().chain(self.layers.iter().map(LayerLegend::size)).collect()
    }

    /// The boxes of the color bar, the side and the size legends, without the layers' own legends.
    fn own_blocks(&self) -> Vec<(f64, f64)> {
        let bar = self.gradient.iter().filter_map(|gradient| gradient.laid.as_ref()).map(GradientLegend::size);
        bar.chain(self.side.iter().map(SideLegend::size)).chain(self.size.iter().map(|size| (size.width, size.height))).collect()
    }

    /// The legends beside the fitted plot `plot`, whose y axis reaches `axis` past its edges: a color bar laid out at its
    /// height, and a shape legend beside a left strip told how far right of it to stand.
    pub fn at_plot(mut self, context: &Context, plot: Size, axis: Insets, (marks_top, x_bottom): (f64, f64), book: &FontBook) -> Result<Self, Diagnostic> {
        if let Some(gradient) = &mut self.gradient {
            gradient.laid = Some(GradientLegend::lay_out(context, &gradient.key, &gradient.id, book, plot)?);
        }
        self.layers = self.layers.into_iter().map(|layer| layer.laid_beside(context, self.card, book)?.drawn_beside(context, plot, book)).collect::<Result<_, _>>()?;
        if self.edge == Some(LegendEdge::Left) {
            self.shape_at = Some((right_origin(plot, axis) - left_origin(axis, self.stack_size().0), 0.0));
        }
        // Beside a top or bottom strip the shape legend stands at the top of the right strip, not on the strip with the others.
        let bar = self.gradient.as_ref().and_then(|gradient| gradient.laid.as_ref());
        if let (Some(edge @ (LegendEdge::Top | LegendEdge::Bottom)), Some(_), false) = (bar.map(GradientLegend::side).or(self.edge), &self.shape, self.floats()) {
            let start = match bar {
                Some(laid) => laid.origin_of_stack(plot, Insets { bottom: x_bottom, ..axis }, stack_legends(&self.own_blocks(), self.along_x()).1, marks_top),
                None => strip_origin(edge, self.stack_size(), plot, axis, marks_top, x_bottom),
            };
            self.shape_at = Some((right_origin(plot, axis) - start.0, -start.1));
        }
        if let (Some((Placement { edge, align, .. }, block)), Some(_)) = (self.floating(), &self.shape) {
            let corner = overlay_origin(edge, align, (plot.width, plot.height), block);
            self.shape_float = Some((right_origin(plot, axis) - corner.0, -corner.1));
        }
        Ok(self)
    }

    /// The placement and block of the legends that float over the plot, once their sizes are known: the side legend with its size and
    /// layer legends, or a color bar with its size legend.
    fn floating(&self) -> Option<(Placement, (f64, f64))> {
        if let Some(side) = self.side.as_ref().filter(|side| side.floats()) {
            return Some((side.placement, self.placed_block()));
        }
        if let Some(placement) = self.size_float {
            return Some((placement, self.placed_block()));
        }
        let laid = self.gradient.as_ref().and_then(|gradient| gradient.laid.as_ref()).filter(|laid| laid.placement().overlay)?;
        Some((laid.placement(), stack_legends(&self.own_blocks(), self.along_x()).1))
    }

    /// How far a legend that floats beside a shape legend slides along its edge for `align`: the
    /// floating block and the
    /// shape legend slide as one block, the shape legend staying at the top of its right strip (at
    /// the x it is drawn, which a slide along x reads) (`legend_shifts`). `None` where nothing
    /// floats or there is no shape legend.
    fn float_shift(&self, chart_id: &str, plot: Size, axis: Insets) -> Result<Option<(f64, f64)>, Diagnostic> {
        let (Some((Placement { edge, align, overlay }, block)), Some(shape)) = (self.floating(), &self.shape) else { return Ok(None) };
        let plot_size = plot;
        let plot = (plot.width, plot.height);
        let corner = overlay_origin(edge, align, plot, block);
        let rects = [(corner.0, corner.1, block.0, block.1), (right_origin(plot_size, axis), 0.0, shape.width, shape.height)];
        slide_union(chart_id, edge, align, overlay, &rects, plot).map(Some)
    }

    /// The strip's top-left in plot-local coordinates: where the strip is reserved, slid along its edge for an authored
    /// `align`, or its corner when it floats ([`SideLegend::placed`]).
    pub fn origin(&self, chart_id: &str, plot: Size, axis: Insets, marks_top: f64, x_bottom: f64) -> Result<(f64, f64), Diagnostic> {
        if let Some(laid) = self.gradient.as_ref().and_then(|gradient| gradient.laid.as_ref()) {
            let placement = laid.placement();
            let mut blocks = self.own_blocks();
            let start = laid.origin_of_stack(plot, Insets { bottom: x_bottom, ..axis }, stack_legends(&blocks, self.along_x()).1, marks_top);
            return match &self.shape {
                // The shape legend stacks under the bar on a right strip; beside a left one it stands apart at the top of its own strip,
                // and the two slide as one block (`legend_shifts`).
                Some(_) if placement.overlay => {
                    let (dx, dy) = self.float_shift(chart_id, plot, axis)?.unwrap_or((0.0, 0.0));
                    let corner = overlay_origin(placement.edge, placement.align, (plot.width, plot.height), stack_legends(&blocks, self.along_x()).1);
                    Ok((corner.0 + dx, corner.1 + dy))
                }
                Some(shape) if self.edge == Some(LegendEdge::Left) => {
                    let block = stack_legends(&blocks, self.along_x()).1;
                    let rects = [(start.0, start.1, block.0, block.1), (start.0, 0.0, shape.width, shape.height)];
                    let (dx, dy) = slide_union(chart_id, placement.edge, placement.align, false, &rects, (plot.width, plot.height))?;
                    Ok((start.0 + dx, start.1 + dy))
                }
                Some(_) if self.shape_at.is_some() => placed_at(chart_id, placement, start, stack_legends(&blocks, self.along_x()).1, plot),
                Some(shape) => {
                    blocks.push((shape.width, shape.height));
                    placed_at(chart_id, placement, start, stack_legends(&blocks, self.along_x()).1, plot)
                }
                _ => placed_at(chart_id, placement, start, stack_legends(&blocks, self.along_x()).1, plot),
            };
        }
        let start = match self.edge {
            Some(edge @ (LegendEdge::Left | LegendEdge::Top | LegendEdge::Bottom)) => strip_origin(edge, self.stack_size(), plot, axis, marks_top, x_bottom),
            _ => (right_origin(plot, axis), 0.0),
        };
        match &self.side {
            Some(side) => match self.float_shift(chart_id, plot, axis)? {
                Some((dx, dy)) => {
                    let corner = overlay_origin(side.placement.edge, side.placement.align, (plot.width, plot.height), self.placed_block());
                    Ok((corner.0 + dx, corner.1 + dy))
                }
                None => match (&self.shape, self.edge) {
                    // Beside a left strip the shape legend stands apart at the top of its own strip, and the two slide as one block.
                    (Some(shape), Some(LegendEdge::Left)) if !side.floats() => {
                        let block = self.placed_block();
                        let rects = [(start.0, start.1, block.0, block.1), (start.0, 0.0, shape.width, shape.height)];
                        let (dx, dy) = slide_union(chart_id, side.placement.edge, side.placement.align, false, &rects, (plot.width, plot.height))?;
                        Ok((start.0 + dx, start.1 + dy))
                    }
                    _ => placed_at(chart_id, side.placement, start, self.placed_block(), plot),
                },
            },
            None => match self.size_float {
                Some(placement) => match self.float_shift(chart_id, plot, axis)? {
                    Some((dx, dy)) => {
                        let corner = overlay_origin(placement.edge, placement.align, (plot.width, plot.height), self.placed_block());
                        Ok((corner.0 + dx, corner.1 + dy))
                    }
                    None => placed_at(chart_id, placement, start, self.placed_block(), plot),
                },
                None => Ok(start),
            },
        }
    }

    /// Whether a legend here slides along its edge for `align`, which is read off the scenegraph of
    /// a plot whose margins
    /// are rounded up to whole pixels.
    pub fn slides(&self) -> bool {
        let slid = |placement: Placement| slides(placement.align, placement.overlay);
        self.side.as_ref().is_some_and(|side| slid(side.placement)) || self.gradient.as_ref().is_some_and(|gradient| slid(gradient.key.placement))
    }

    /// Whether the side legend floats over the plot: it reserves no strip, and is drawn after the plot's marks.
    pub fn floats(&self) -> bool {
        self.side.as_ref().is_some_and(SideLegend::floats) || self.size_float.is_some() || self.gradient.as_ref().is_some_and(|gradient| gradient.key.placement.overlay)
    }

    /// Whether any legend, a color bar or a size, shape or layer legend included, stands on the edge above the plot rather than floating.
    pub fn on_top_edge(&self) -> bool {
        !self.floats() && (self.edge == Some(LegendEdge::Top) || self.gradient.as_ref().is_some_and(|gradient| gradient.key.placement.edge == LegendEdge::Top))
    }

    /// How wide the top or bottom strip is, where the legends stand on one: a floating legend is given no room to refit in.
    pub fn strip_width(&self) -> Option<f64> {
        self.side.as_ref().filter(|side| !side.floats() && matches!(side.side, LegendEdge::Top | LegendEdge::Bottom)).map(|side| side.size().0)
    }

    /// How tall the side legend's box is, 0 with none or where it floats and takes the plot no room.
    pub fn height(&self) -> f64 {
        self.side.as_ref().filter(|side| !side.floats()).map_or(0.0, |side| side.size().1)
    }

    /// Whether the legend is drawn after the plot's own group, at the card's coordinates: a
    /// floating one, over the
    /// marks, or an authored top or bottom strip that no family forced there and no bar draws ahead of it.
    pub fn after_plot(&self) -> bool {
        self.floats() || self.side.as_ref().is_some_and(|side| !side.ahead_of_plot && matches!(side.side, LegendEdge::Top | LegendEdge::Bottom))
    }

    /// The box of the floating side legend standing at `origin`, in the coordinates `origin` is in.
    pub fn floating_box(&self, origin: (f64, f64)) -> Option<scene::Bounds> {
        (self.side.as_ref().is_some_and(SideLegend::floats) || self.size_float.is_some()).then_some(())?;
        let (width, height) = self.placed_block();
        Some(scene::Bounds { x1: origin.0, y1: origin.1, x2: origin.0 + width, y2: origin.1 + height })
    }

    /// How far the floating side legend moves from its first corner: to the first of its corners whose box touches none of `marks`
    /// (`overlay_corner_shift`), none when every corner is covered or there is no choice. `marks` is built only when there is one.
    pub fn corner_shift(&self, plot: Size, marks: impl FnOnce() -> Vec<DataMark>) -> (f64, f64) {
        let Some(side) = self.side.as_ref().filter(|side| side.floats() && side.corners.len() > 1) else { return (0.0, 0.0) };
        let marks = marks();
        let block = self.placed_block();
        let at = |&(edge, align): &(LegendEdge, LegendAlign)| overlay_origin(edge, align, (plot.width, plot.height), block);
        let first = at(&side.corners[0]);
        let free = side.corners.iter().map(at).find(|&(x, y)| {
            let legend = crate::vega_bounds::Bounds::new(x, y, x + block.0, y + block.1);
            !marks.iter().any(|mark| mark.touches(&legend))
        });
        free.map_or((0.0, 0.0), |(x, y)| (x - first.0, y - first.1))
    }

    /// `WARN-LEGEND-OVERLAY-COVERS-MARKS` when the floating legend at `origin` meets the marks among `plot`, the plot
    /// group's nodes ([`covers_marks`]).
    pub fn covers_marks(&self, chart_id: &str, plot: &[Node], origin: (f64, f64)) -> Option<Diagnostic> {
        (self.side.as_ref().is_some_and(SideLegend::floats) || self.size_float.is_some()).then(|| covers_marks(chart_id, plot, origin, self.placed_block())).flatten()
    }

    /// Whether a bar's strip is drawn ahead of the plot's own group, at the card's coordinates.
    pub fn ahead_of_plot(&self) -> bool {
        self.side.as_ref().is_some_and(|side| side.ahead_of_plot)
    }

    /// Each symbol legend as a facet composite stacks it, in order on its edge (`render_facet`'s
    /// `FacetChrome.legends`): the side legend, the size legend on the same edge, and the shape legend, which
    /// always takes the right. A color bar is not one of them.
    pub fn parts(&self) -> Vec<LegendPart<'_>> {
        let side = self.side.iter().map(|side| LegendPart { side: side.side(), size: side.size(), drawn: Drawn::LegendEdge(side) });
        let size = self.size.iter().zip(self.edge).map(|(size, edge)| LegendPart { side: edge, size: (size.width, size.height), drawn: Drawn::Size(size) });
        // A layer's number legend joins the side and size legends in one block, as they stack onto
        // one legend.
        let shape = self.shape.iter().map(|shape| LegendPart { side: LegendEdge::Right, size: (shape.width, shape.height), drawn: Drawn::Shape(shape) });
        if let (false, Some(edge)) = (self.layers.is_empty(), self.edge) {
            let stack = LegendPart { side: edge, size: self.stack_size(), drawn: Drawn::Stack(self) };
            return std::iter::once(stack).chain(shape).collect();
        }
        side.chain(size).chain(shape).collect()
    }

    /// The spacing of a lone side legend drawn at `at`; the stacked legends' own offsets are not measured.
    pub fn spacing(&self, at: (f64, f64)) -> Vec<SpaceBox> {
        match (&self.side, &self.size, &self.shape, &self.gradient, self.layers.is_empty()) {
            (Some(side), None, None, None, true) => side.spacing(at),
            _ => Vec::new(),
        }
    }

    /// The legends' nodes at `at` over a plot on `canvas`; a color bar draws only once laid out beside the fitted plot
    /// ([`Self::at_plot`]).
    pub fn nodes(&self, at: (f64, f64), canvas: &str) -> Vec<Node> {
        let offsets = stack_legends(&self.stacked_blocks(), self.along_x()).0;
        let along = offsets.get(usize::from(self.side.is_some() || self.gradient.is_some())).copied().unwrap_or(0.0);
        let size_at = if self.along_x() { (at.0 + along, at.1) } else { (at.0, at.1 + along) };
        let shape_at = if let Some((dx, dy)) = self.shape_float {
            Some((at.0 + dx, at.1 + dy))
        } else if let Some((dx, dy)) = self.shape_at {
            Some((at.0 + dx, at.1 + dy))
        } else {
            let blocks = self.stacked_blocks().into_iter().chain(self.shape.iter().map(|shape| (shape.width, shape.height))).collect::<Vec<_>>();
            stack_legends(&blocks, false).0.last().map(|&below| (at.0, at.1 + below))
        };
        let shape = self.shape.iter().zip(shape_at).flat_map(|(shape, at)| shape.nodes(at, canvas));
        let sized = self.size.iter().flat_map(|size| size.nodes(size_at, canvas));
        let bar = self.gradient.iter().filter_map(|gradient| gradient.laid.as_ref()).flat_map(|laid| laid.nodes(at, canvas));
        let first_layer = self.own_blocks().len();
        let circles = self.layers.iter().enumerate().flat_map(|(index, circles)| {
            let along = offsets[first_layer + index];
            circles.paint(if self.along_x() { (at.0 + along, at.1) } else { (at.0, at.1 + along) }, canvas)
        });
        bar.chain(self.side.iter().flat_map(|side| side.paint(at, canvas))).chain(shape).chain(sized).chain(circles).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `VEGA_COLUMN_PADDING`: the entry gap a legend's style leaves.
    const COLUMN_PADDING: f64 = 10.0;

    /// An entry group's top edge is its own origin, so a symbol's ink above it
    /// adds no height: the 338.7-size entry (r 9.202) of a size
    /// legend is `ceil(10 + 9.202 + 1.5) = 21` tall, probed on
    /// `engine/tests/it/boards/multiples-legend-layers/06-scatter-size-reach.yml`.
    #[test]
    #[allow(clippy::approx_constant)] // the board's own size value, not π
    fn a_size_legend_row_is_as_tall_as_its_lowest_entry_bottom() {
        let (_, box_h, _) = size_legend_row(&[3.14, 338.7], &[4.0, 4.0], 11.0, 8.0, VegaSymbol::Circle.extents(4.0), COLUMN_PADDING);
        assert_eq!(box_h, 21.0);
    }

    /// Hand-derived from `gridLayout`'s column law for two entries at an 11px
    /// font, 8px label offset, 4px labels: sizes 4 and 324.38 give cells 11
    /// and 20 (centers 5.5 and 10); the first entry's right bound is
    /// `max(8, 19 + 4) = 23`, the second's left bound is -0.505, so the second
    /// column starts at `23 + 10 + 1 = 34`; the tallest entry's bottom is
    /// `10 + 9.0 + 1.5 = 20.51`, so the row is 21 tall, each entry centered in it.
    #[test]
    fn size_legend_row_lays_entries_out_as_columns() {
        let (cells, box_h, width) = size_legend_row(&[4.0, 324.3846153846154], &[4.0, 4.0], 11.0, 8.0, VegaSymbol::Circle.extents(4.0), COLUMN_PADDING);
        assert_eq!((box_h, width), (21.0, 66.0));
        assert_eq!((cells[0].symbol_x, cells[0].label_x, cells[0].c), (5.5, 19.0, 5.5));
        assert_eq!((cells[1].symbol_x, cells[1].label_x, cells[1].c), (44.0, 62.0, 10.0));
        assert!((cells[0].y - 5.25).abs() < 1e-9 && (cells[1].y - 0.2465).abs() < 1e-3, "{:?}", (cells[0].y, cells[1].y));
    }

    /// `legend_wrap_columns`: a row that fits wraps nowhere; else as many columns as the widest entry's cell
    /// and the gaps leave room for, capped at `compact_columns` and the entry count, and at least one.
    #[test]
    fn a_horizontal_legend_wraps_into_the_columns_its_widest_entry_leaves_room_for() {
        let entries = [100.0; 5];
        assert_eq!(wrap(&entries, 16.0, 564.0, 4, 0.0), None);
        assert_eq!(wrap(&entries, 16.0, 563.9, 4, 0.0), Some(4));
        assert_eq!(wrap(&entries, 16.0, 400.0, 4, 0.0), Some(3));
        assert_eq!(wrap(&entries, 16.0, 400.0, 2, 0.0), Some(2));
        assert_eq!(wrap(&[100.0, 40.0], 16.0, 130.0, 4, 0.0), Some(1));
        assert_eq!(wrap(&[100.0; 3], 16.0, 90.0, 4, 0.0), Some(1));
        assert_eq!(wrap(&[], 16.0, 0.0, 4, 0.0), None);
        // Each entry counts its ceiled width: 10.4 + 10 + 10.4 fits 31 unrounded, 11 + 10 + 10.4 does not.
        assert_eq!(wrap(&[10.4, 10.4], 10.0, 31.0, 4, 0.0), Some(1));
    }

    /// `legend_grid`'s one-column rows. A default disc at 11 px: cell 12, the swatch (5) inside the
    /// text line (y 0..11), so rows pitch `2 + ceil(11)`. At 13 px the text top moves to 0.5 and the
    /// line below it grows to 13.5.
    #[test]
    fn rows_pitch_by_the_swatch_or_the_text_line_that_reaches_further() {
        let at = |size| grid(size, 6.0, (COLUMN_PADDING, SQUARE), &[(10.0, Reach::filled(SQUARE)); 3], 1, None);
        let small = at(11.0);
        assert_eq!((small.size, small.rows.clone(), small.height), (12.0, vec![0.0, 13.0, 26.0], 37.0));
        let big = at(13.0);
        assert_eq!((big.size, big.rows.clone(), big.height), (13.0, vec![0.0, 16.0, 32.0], 46.0));
    }

    /// A dash segment is two cycles of its pattern (an odd list repeating to even), never shorter than the line glyph, and the
    /// longest among the entries sets the cell (`swatch_len`, `widest_dash`): 2 x (12 + 16) = 56 px and its 1.5 stroke, rounded up.
    #[test]
    fn a_dash_segment_is_two_cycles_long_and_the_longest_sets_the_cell() {
        let laid = grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &[(30.0, Glyph::Dash(vec![]).reach(SQUARE)), (30.0, Glyph::Dash(vec![12.0, 16.0]).reach(SQUARE))], 1, None);
        assert_eq!((laid.size, laid.label_x), (58.0, 64.0));
    }

    /// An unfilled mark's ring and its stroke reach 6.5 px from the cell's center, so rows pitch 16 rather
    /// than 13 (`scatter_unfilled_color`'s twin: entries at y 23, 39 and 55); a ring after a filled row also
    /// adds the part of its top above its cell, a whole pixel here (`legend_grid`'s `neg`).
    #[test]
    fn a_ringed_row_pitches_by_its_symbol_s_reach() {
        let ring = Reach::ringed(VegaSymbol::Circle, SQUARE);
        assert_eq!(ring, Reach { x: 6.5, up: 6.5, down: 6.5, stroke: false, dash: None, thin: false, key: false });
        let laid = grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &[(10.0, ring); 3], 1, None);
        assert_eq!((laid.rows, laid.height), (vec![0.0, 16.0, 32.0], 45.0));
        let mixed = grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &[(10.0, Reach::filled(SQUARE)), (10.0, ring), (10.0, Reach::filled(SQUARE))], 1, None);
        assert_eq!(mixed.rows, vec![0.0, 14.0, 29.0]);
    }

    /// A line layer's stroke glyph among the entries collapses the cell to the font size, and the bar's square beside
    /// it still reaches 6.5 px from the cell's center: a row of both is 12 px tall at 11 px (the square's reach, not
    /// the text line's 10.5), and the glyph's 12 px half width pushes the next column by the overhang it leaves behind.
    #[test]
    fn a_stroke_glyph_collapses_the_cell_and_a_square_beside_it_sets_the_row() {
        let laid = grid(11.0, 8.0, (COLUMN_PADDING, SQUARE), &[(7.0, Reach::stroked(SQUARE)), (7.0, Reach::line(SQUARE)), (7.0, Reach::line(SQUARE))], 0, None);
        assert_eq!((laid.size, laid.label_x, laid.rows.clone(), laid.height), (11.0, 19.0, vec![0.0], 12.0));
        // Each column starts a column padding, the glyph's overhang behind its cell (ceil(12 - 5.5)) and the last label's ceiled end on.
        assert_eq!(laid.col_x, vec![0.0, 10.0 + 7.0 + 26.0, 10.0 + 7.0 + 26.0 + 10.0 + 7.0 + 26.0]);
    }

    /// The label starts `labelOffset` after the cell and the ink is the widest label's end.
    #[test]
    fn labels_start_after_the_cell_and_the_widest_one_sets_the_width() {
        let laid = grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &[(30.5, Reach::filled(SQUARE)), (44.25, Reach::filled(SQUARE))], 1, None);
        assert_eq!((laid.label_x, laid.width), (18.0, 62.25));
        assert_eq!(grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &[], 1, None).height, 0.0);
    }

    /// Vega's `Overflow` note is bounded as a stroked symbol and is its label alone wide (`legend_grid`'s `x2`): a note wider
    /// than the entries above sets the width without the swatch offset, and its row reaches the stroked symbol's 6.5.
    #[test]
    fn an_overflow_note_is_its_label_wide_and_reaches_as_a_stroked_symbol() {
        let entries = [(30.0, Reach::filled(SQUARE)), (60.0, Reach::filled(SQUARE))];
        let plain = grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &entries, 1, None);
        let noted = grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &entries, 1, Some(1));
        assert_eq!((plain.width, noted.width), (78.0, 60.0));
        assert!(noted.height > plain.height, "{} {}", noted.height, plain.height);
    }

    /// The box is `ceil(max(title, entries))` wide: a 55.45 px column makes 56 (probe-pinned), a
    /// wider title wins; a title adds `size + 5` (17 under a 12 px title, 19 under 14 px).
    #[test]
    fn the_box_takes_the_wider_of_title_and_entries_under_a_title_band() {
        let laid = Grid { size: 12.0, label_x: 18.0, col_x: vec![0.0], rows: vec![0.0], height: 11.0, width: 55.45 };
        assert_eq!(boxed((laid.width, laid.height), laid.rows.is_empty(), None), (56.0, 11.0, 0.0));
        assert_eq!(boxed((laid.width, laid.height), laid.rows.is_empty(), Some((30.0, 12.0))), (56.0, 28.0, 17.0));
        assert_eq!(boxed((laid.width, laid.height), laid.rows.is_empty(), Some((160.2, 14.0))), (161.0, 30.0, 19.0));
    }

    /// A size legend's rows pitch by their own symbol (`scatter_size_legend@paper`, a 0..400 domain at 11 px): the
    /// recorded circles sit at y 22.5, 37, 55, 76 and 99.5 under a 17 px title band, in a column 21 wide.
    #[test]
    fn size_rows_pitch_by_their_own_symbol() {
        let areas = [4.0, 93.25, 182.5, 271.75, 361.0];
        let slots: Vec<(f64, Reach)> = areas.iter().map(|&area| (10.0, Reach::ringed_at(VegaSymbol::Circle, area))).collect();
        let cells: Vec<f64> = areas.iter().map(|&area| cell(area, STROKE, 11.0)).collect();
        let laid = sized_grid(11.0, SIZE_LABEL_OFFSET, COLUMN_PADDING, &slots, &cells, 1);
        let centers: Vec<f64> = laid.rows.iter().zip(&cells).map(|(y, cell)| 17.0 + y + cell / 2.0).collect();
        assert_eq!(centers, vec![22.5, 37.0, 55.0, 76.0, 99.5]);
        assert_eq!((laid.size, laid.label_x), (21.0, 29.0));
    }

    fn key(areas: &[f64]) -> SizeKey {
        let mut base = board_model::fixtures::resolved_style("clarity").unwrap().charts.key.legend.base.clone();
        base.label.element.font.size = 11.0;
        let labels = bind::legend_numerals::legend_numerals(&Context::default(), &bind::formats::ResolvedFormat::default(), areas, true).unwrap();
        SizeKey { title: "Population".into(), labels, areas: areas.to_vec(), base, paint: bind::bound::SizePaint::Fill("#4c78a8".into()), footnote: None }
    }

    fn book() -> FontBook {
        FontBook::load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dbt-charts/src/dbt_charts/core/render/fonts")).expect("served faces")
    }

    /// A point map's size key lays its rows by the scatter legend's law (`size_rows_pitch_by_their_own_symbol`): one function lays both.
    #[test]
    fn a_point_maps_size_key_pitches_its_rows_as_a_scatter_legend_does() {
        let laid = SizeLegend::keyed(&Context::default(), &key(&[4.0, 93.25, 182.5, 271.75, 361.0]), 1.0, &book()).unwrap();
        let centers: Vec<f64> = laid.rows.iter().map(|row| row.cell.y + row.cell.c).collect();
        assert_eq!(centers, vec![10.5, 34.0, 55.0, 73.0, 88.5]);
    }

    /// RJ 2026-12-21: a vertical size key reads biggest first, so the entry that carries the unit leads.
    #[test]
    fn a_vertical_size_key_puts_the_biggest_on_top() {
        let laid = SizeLegend::keyed(&Context::default(), &key(&[4.0, 361.0]), 1.0, &book()).unwrap();
        assert_eq!(laid.rows.iter().map(|row| row.area).collect::<Vec<_>>(), [361.0, 4.0]);
        assert!(laid.rows[0].cell.y < laid.rows[1].cell.y);
    }

    /// A key with no entries (no drawn row left its domain) keeps its title alone.
    #[test]
    fn a_size_key_with_no_entries_is_its_title_alone() {
        let laid = SizeLegend::keyed(&Context::default(), &key(&[]), 1.0, &book()).unwrap();
        assert!(laid.rows.is_empty());
        assert_eq!(laid.size().1, laid.band);
    }

    /// A size legend measures its title by family and size alone, whatever weight it paints at: a bold title wider than the rows is as wide as a regular one.
    #[test]
    fn a_size_legends_title_is_measured_at_the_default_weight() {
        let regular = key(&[4.0, 361.0]);
        let mut bold = regular.clone();
        bold.base.title.element.font.weight = FontWeightValue::Number(700.0);
        let book = book();
        let width = |key: &SizeKey| SizeLegend::keyed(&Context::default(), key, 1.0, &book).unwrap().size().0;
        assert!(width(&regular) > 40.0, "the title is the widest element");
        assert_eq!(width(&bold), width(&regular));
    }

    /// A legend's authored `padding` surrounds a point map's size legend as it does a color legend's, and a `border` draws its box.
    #[test]
    fn a_point_maps_size_key_wears_the_legends_padding_and_border() {
        let book = book();
        let bare = SizeLegend::keyed(&Context::default(), &key(&[4.0, 361.0]), 1.0, &book).unwrap();
        let mut styled = key(&[4.0, 361.0]);
        styled.base.padding = Engine::Value(board_model::unit::Px::try_from(6.0).unwrap());
        styled.base.border.width = 1.0;
        let boxed = SizeLegend::keyed(&Context::default(), &styled, 1.0, &book).unwrap();
        assert_eq!(boxed.size(), (bare.size().0 + 14.0, bare.size().1 + 14.0));
        let canvas = styled.base.background.as_str();
        assert_eq!(boxed.nodes((0.0, 0.0), canvas).len(), bare.nodes((0.0, 0.0), canvas).len() + 1);
    }

    fn legend(side: LegendEdge, width: f64) -> SideLegend {
        let ink = Ink::of(&Face { family: "x".into(), features: Vec::new(), size: 11.0, weight: board_model::facet::FontWeightValue::Number(400.0), color: "#000".into(), italic: false }).unwrap();
        let theme = board_model::fixtures::resolved_style("clarity").unwrap();
        SideLegend { size: SQUARE, halo: 0.0, pad: 0.0, entry_gap: COLUMN_PADDING, backdrop: Backdrop::of(&theme.charts.key.legend.base, false), side, labels: ink, title: None, entries: vec![], label_widths: vec![], title_width: 0.0, clicks: vec![], recedes: vec![], hollow: vec![], links: vec![], stamps_series: false, vertical: false, view: None, grid: grid(11.0, 6.0, (COLUMN_PADDING, SQUARE), &[], 1, None), width, band: 0.0, stroke: None, order: Vec::new(), note: None, hidden: Vec::new(), swatch: Swatch::DISC, glyphs: Vec::new(), fold_warning: None, points: Vec::new(), line_styles: Vec::new(), pile: None, line_canvas: String::new(), ahead_of_plot: false, wrapped: None, full: Vec::new(), placement: Placement { edge: side, align: LegendAlign::Start, overlay: false }, corners: vec![(side, LegendAlign::Start)], blocks: None }
    }

    /// A right strip is drawn 18 px past the ceiled plot-and-axis edge but fits at the unceiled one
    /// (`scatter/layout.rs`: `right_edge + 18 + w` in the fit pass, `x2.ceil() + 18` when drawn); a
    /// left strip sits 18 px short of the floored near edge, its box ending there, in both.
    #[test]
    fn a_strip_sits_an_offset_past_the_axis_and_reaches_the_view_by_its_far_edge() {
        let plot = Size { width: 449.4, height: 300.0 };
        let axis = Insets { top: 0.0, right: 3.2, bottom: 0.0, left: 40.5 };
        let right = legend(LegendEdge::Right, 56.0);
        assert_eq!(right.origin(plot, axis, 0.0, 0.0), (471.0, 0.0));
        let reach = right.widen(Insets { top: 1.0, right: 3.2, bottom: 2.0, left: 40.5 }, plot, axis, 0.0, 0.0);
        assert_eq!((reach.right, reach.left, reach.top), (3.2 + 18.0 + 56.0, 40.5, 1.0));
        let left = legend(LegendEdge::Left, 56.0);
        assert_eq!(left.origin(plot, axis, 0.0, 0.0), (-115.0, 0.0));
        assert_eq!(left.widen(Insets::ZERO, plot, axis, 0.0, 0.0).left, 115.0);
    }
}
