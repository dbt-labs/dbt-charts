//! A bar layer's marks in plot-local coordinates, as a bar is painted
//! (`bar/vertical.rs`, `bar/horizontal.rs`, `bar/marks.rs::bar_passes`): one filled path per datum in
//! its own `rect` mark group, rounded at the end away from zero, outlined in the canvas color that
//! [`crate::knockout`] cuts into the grid beneath. A band bind splits into columns holds one column
//! per series, a step apart (`Columns`); any other band holds its one bar. A horizontal plot lays the
//! bands down the plot's height and the measure along its width; its canvas grows to the height its
//! categories need ([`horizontal_floor`]). Bind draws bars only on a band and a linear measure from
//! the zero baseline and an opaque fill per series, and a horizontal bar is one series, so anything
//! else reaching the painter is an engine bug. Bind binds the text layers over the bars (value labels, genuine-zero
//! labels, stack totals); [`crate::plot::bar_labels`] places and paints each, after the rules. A bar plot's line layers are
//! [`crate::plot::lines::layer_lines`]'s, centered on the bands this module lays; its bar layers are [`layer_bars`]'s.

use bind::context::Context;
use bind::mark_conditional::MarkPatch;
use bind::bound::{ValueDomain, BarLabels, BarLayerMark, BarStyle, Datum, Href, LabelAria, LabelKind, LabelSite, Mark, MarkLayer, Orient, Panels, Plane, Pos, ScaleKind, SeriesKey, TimeSizing, HOVER_BAND_TRIGGER_FRACTION};
use crate::plot::annotation::DataMark;
use crate::plot::bins::{bucket_reference, offset_columns};
use crate::plot::continuous_bars;
use crate::plot::tear;
use crate::plot::time_axis::{day_extent, x_on_range};
use bind::plot::bar_width::bar_px;
use d3rs::scale::Band;
use measure::shaped::FontBook;
use diagnostic::{diag, Diagnostic};
use scene::{Affine, Attrs, Bounds as SceneBounds, Node, PathData, Role, Shape};
use crate::vega_bounds::Bounds;

use crate::contract::{aria_attrs, ghost_layer, ghost_rule, linked, linked_receded, mark_group, GhostRule, GhostRun, ItemRole};
use crate::geom::{bar_corner_radius, Insets, EdgePad, Size};
use crate::chrome::font::weight_css;
use crate::plot::bar_labels::{band_thickness, crowds, Rephase, weight_value, grouped_column, label_center, place, sub_band_start, thinned, value_labels, zero_layer_drawn, Site};
use std::collections::HashMap;
use crate::plot::cartesian::Painted;
use crate::plot::rules::{layer_rule, Rules};
use crate::plot::seat::Seats;
use crate::selected::{Recede, Selection};
use crate::plot::lines::layer_lines;
use crate::plot::points::layer_dots;
use crate::knockout::plot_clipped;
use crate::knockout::{knock_out, Knocked};
use crate::pattern::{LabelOn, Paint as PatternPaint, Tiling};
use crate::plot::points::{linear, x_at};
use crate::plot::ribbons::{label_node, LabelFace, RibbonDraft};
use crate::plot::off_chart::OffChart;
use crate::plot::torn_outlier::{CapLabels, Caps, Seg, Torn};
use crate::plot::value_axis::{direction, fraction, pixel};
use d3rs::scale::Continuous;

/// `bar.rs::CHROME_PX`: the chrome a horizontal bar's height floor reserves beside its bands, and the chrome an axis title's
/// wrap budget leaves beside its panel (`chrome::wrap::wrap_axis_title`).
pub(crate) const CHROME_PX: f64 = 72.0;
/// `bar.rs::BAND_LABEL_LEADING`: the air above and below a category label in its band.
const BAND_LABEL_LEADING: f64 = 6.0;
/// `constants/bar.rs::CONTINUOUS_BAR_MAX_SIZE`: the bar thickness the floor assumes when none is set.
const MAX_SIZE: f64 = 20.0;

/// `all_marks_degenerate` (`mark_extents`) over a bar chart's rects, and the `ERR-CHART-PAINTED-NO-MARKS` raised when some
/// measure should have painted (an all-zero chart is a faithful blank render). A vertical bar is never thinner than a
/// quarter pixel (Vega-Lite's `max(0.25, bandwidth)`), so only a plot with no height flattens them; a horizontal bar's length is its
/// width, so only a plot with no width does. Stroked layer marks keep a collapsed plot from reading as blank. `holds_value` is whether
/// any row's value is nonzero.
pub fn collapsed_bars(horizontal: bool, (plot_w, plot_h): (f64, f64), stroked_layer_marks: bool, (chart_id, card_width): (&str, f64), row_count: usize, holds_value: bool) -> Result<(), Diagnostic> {
    let flat = if horizontal { plot_w <= 0.0 } else { plot_h <= 0.0 };
    if flat && !stroked_layer_marks && holds_value {
        return Err(crate::labels_expr::painted_no_marks(card_width, chart_id.into(), row_count));
    }
    Ok(())
}

/// The plot extent along the category axis at which a bar is exactly `cap` thick, or `extent` when it is already no thicker
/// (`style.charts.bar.max_thickness`). A band bar's thickness is `extent` times a constant, so one proportion reaches the cap; the
/// width law of a bar on a date axis has a ceiling or an offset, so the proportion is repeated until it settles. A thickness that does
/// not follow the extent (an authored size, a ceiling or floor) never reaches the cap by shrinking, so the plot keeps its extent.
/// `thickness_at` reads it through the code the draw path uses. The only place the cap shrinks a plot; the card's height floor is a floor
/// the cap never lowers.
pub fn capped_category_extent(extent: f64, thickness_at: impl Fn(f64) -> f64, cap: f64) -> f64 {
    if thickness_at(extent) <= cap {
        return extent;
    }
    let capped = (0..4).fold(extent, |capped, _| (capped * cap / thickness_at(capped)).min(extent));
    // Half a pixel is the settling the repeated proportion leaves on a width law with an offset.
    if thickness_at(capped) <= cap + 0.5 { capped } else { extent }
}

/// How far the first of a horizontal bar's names set above their bars hangs above the plot: the room every row leaves for its name.
pub fn names_top(plot: &Plane) -> f64 {
    match plot.mark_style().bars.as_ref() {
        Some(style) if style.names_above && plot.orient() == Orient::Horizontal => name_room(),
        _ => 0.0,
    }
}

/// What each row of names above their bars leaves for its name: the row less the bar's own height.
fn name_room() -> f64 {
    bind::plot::bar_width::NAME_ABOVE_ROW_PX - bind::plot::bar_width::NAME_ABOVE_BAR_PX
}

/// The widest bar of the plot's base layer when its category axis is `extent` px long: the one thickness law the draw path and the
/// max thickness share.
fn category_thickness(plot: &Plane, extent: f64) -> Result<f64, Diagnostic> {
    let context = plot.context();
    let marks = plot.layers().first().ok_or_else(|| diag::err_internal("a capped plot has a base layer"))?;
    let spots = Spots::of(plot, 0, marks, extent, 0, None)?;
    marks.panels.first().map_or(&[][..], Vec::as_slice).iter().filter(|datum| datum.defined).try_fold(0.0_f64, |widest, datum| Ok(widest.max(spots.extent(context, datum)?.1)))
}

/// Whether the width of a bar on `plot`'s category axis grows with the axis: a bar on a band, a share of its calendar bucket, or the law
/// over the spacing of its closest neighbors. A point scale's step, an authored size and a lone instant do not (`time_x.rs`: `widens_with_plot`).
fn widens_with_plot(plot: &Plane) -> bool {
    match (&plot.x().kind, plot.mark_style().bars.as_ref()) {
        (ScaleKind::Band(_), Some(style)) => style.point.is_none(),
        (ScaleKind::Time(_), Some(style)) => match style.time.as_ref().map(|time| &time.sizing) {
            Some(TimeSizing::Bucket | TimeSizing::Centered) => style.size.is_none(),
            Some(TimeSizing::Instant { width, closest }) => closest.is_some() && !width.has_authored_size(),
            None => false,
        },
        _ => false,
    }
}

/// The extent along the category axis a plot whose fit settled at `natural` shrinks to, where `style.max_thickness` caps its bars:
/// a horizontal bar's cap is a share of the plot's width, a column's of its height. `None` where nothing is capped, or where
/// the bars are already no thicker than the cap.
pub fn capped_extent(plot: &Plane, natural: Size) -> Result<Option<f64>, Diagnostic> {
    // Names above fix the row, so the plot packs from the top like a capped one.
    if let (Some(style), ScaleKind::Band(domain), Orient::Horizontal) = (plot.mark_style().bars.as_ref(), &plot.x().kind, plot.orient()) {
        if style.names_above {
            let rows = domain.keys().len() as f64 * bind::plot::bar_width::NAME_ABOVE_ROW_PX - name_room();
            return Ok((rows < natural.height).then_some(rows));
        }
    }
    let Some(cap) = plot.mark_style().bars.as_ref().and_then(|style| style.max_thickness) else { return Ok(None) };
    let horizontal = plot.orient() == Orient::Horizontal;
    let ((along, across), cap) = if horizontal { ((natural.height, natural.width), Some(cap.horizontal)) } else { ((natural.width, natural.height), cap.vertical) };
    if cap.is_none() || !(horizontal || widens_with_plot(plot)) || plot.layers()[0].mark != Mark::Bars {
        return Ok(None);
    }
    let cap = cap.map_or(f64::INFINITY, |cap| cap.px(across));
    // The shared law takes an infallible thickness, so the first error the thickness law raises is kept and returned.
    let failed = std::cell::RefCell::new(None);
    let extent = capped_category_extent(along, |extent| category_thickness(plot, extent).unwrap_or_else(|error| { failed.borrow_mut().get_or_insert(error); f64::INFINITY }), cap);
    if let Some(error) = failed.into_inner() {
        return Err(error);
    }
    Ok((extent < along).then_some(extent))
}

/// The cap on a plot of columns on a band whose names wrap to its pitch; `None` where nothing is capped that way.
pub fn capped_columns(plot: &Plane) -> Option<bind::bound::Cap> {
    let cap = plot.mark_style().bars.as_ref().and_then(|style| style.max_thickness).and_then(|cap| cap.vertical)?;
    // A dated band speaks its labels through the calendar ladder, which a wrap never touches.
    (plot.orient() == Orient::Vertical && matches!(&plot.x().kind, ScaleKind::Band(domain) if domain.grain().is_none()) && widens_with_plot(plot) && plot.layers()[0].mark == Mark::Bars).then_some(cap)
}

/// Whether a capped column's names are set to wrap, and within how many px (`vertical.rs`: `cat_labels` under `wrap_follows_plot_h`): a
/// name wider than the pitch its column leaves wraps onto two lines, cut past them, where the plot's bands would otherwise be wider
/// than that pitch. `plot_h` is the height the cap is judged at, the plot the last pass drew, and `plot_w` the width before the cap.
/// `None` where the columns are not capped, or the names' pitch is the plot's own.
pub fn column_pitch(plot: &Plane, plot_h: f64, plot_w: f64) -> Result<Option<f64>, Diagnostic> {
    let Some(cap) = capped_columns(plot) else { return Ok(None) };
    let thickness_per_extent = category_thickness(plot, 1.0)?;
    let pitch_per_extent = band_of(plot, 0, 1.0)?.0.step;
    let pitch = cap.px(plot_h) / thickness_per_extent * pitch_per_extent;
    Ok((plot_w * pitch_per_extent > pitch).then_some(pitch))
}

/// How far past its bar's start a name above a horizontal bar begins.
const NAME_INSET_PX: f64 = 1.5;

/// What a horizontal bar's names set above their bars, as the labels of its category axis (`horizontal.rs`: the `names_above` arm of
/// `cat_labels`): each name one line, starting [`NAME_INSET_PX`] past where its bar starts, its baseline a gap above the bar and its text cut to the room
/// the plot leaves past it, which the cut name's hover reads whole.
/// `advance` measures a name; `cut` cuts it to a width.
pub fn name_rungs(plot: &Plane, size: Size, names: &[String], font_size: f64, (advance, cut): (&dyn Fn(&str) -> Result<f64, Diagnostic>, &dyn Fn(&str, f64) -> Result<String, Diagnostic>)) -> Result<(Vec<crate::plot::value_axis::PlacedRung>, Vec<Option<String>>), Diagnostic> {
    use crate::plot::label::{vega_space, Align, Baseline};
    let (band, style) = band_of(plot, 0, size.height)?;
    let layer = plot.layers().first().ok_or_else(|| diag::err_internal("a plot of names above its bars has a base layer"))?;
    let y = &linear(&plot.y()[plot.y_scale(layer, 0)], "y")?.domain;
    let at = |value: f64| pixel(y, value, 0.0, size.width);
    let pad = Columns::of(style, band.bandwidth, plot, layer, 0).pad;
    let datums = layer.panels.first().map_or(&[][..], Vec::as_slice);
    let mut rungs = Vec::with_capacity(names.len());
    let mut fulls = Vec::with_capacity(names.len());
    for (slot, name) in names.iter().enumerate() {
        // A category with no painted bar names itself at the plot's start.
        let left = datums
            .iter()
            .filter(|datum| datum.defined && matches!(datum.x, Pos::Band(band) if band == slot))
            .map(|datum| at(datum.y0).min(at(datum.y1)))
            .fold(f64::INFINITY, f64::min);
        let left = if left.is_finite() { left.clamp(0.0, size.width) } else { 0.0 };
        // The axis group adds its crisp half pixel to the rung's x when it draws.
        let left = left + NAME_INSET_PX - crate::plot::band_axis::CRISP;
        let shown = cut(name, size.width - left)?;
        let width = advance(&shown)?;
        let baseline_y = band.position(slot) + pad - bind::plot::bar_width::NAME_ABOVE_BASELINE_GAP_PX;
        let anchor = baseline_y - measure::baseline_shift("bottom", font_size);
        let ink = SceneBounds { x1: left, y1: baseline_y - font_size, x2: left + width, y2: baseline_y };
        rungs.push(crate::plot::value_axis::PlacedRung { dx: 0.0, gap: 0.0, value: slot as f64, text: shown.clone(), x: left, y: anchor, align: Align::Left, baseline: Baseline::Bottom, visible: true, ink, space: vega_space((ink.x1, ink.x2), (left, anchor), Baseline::Bottom, font_size, 1, 0.0), width });
        fulls.push(Some(name.clone()).filter(|full| *full != shown));
    }
    Ok((rungs, fulls))
}

/// The y where the capitals of the topmost of `rungs`' names begin (the rungs [`name_rungs`] set, painted on their baseline), `font_size` tall with capitals `cap_em` of it: how far
/// up the zero line runs so the first name has the line beside it.
pub fn first_name_cap_top(rungs: &[crate::plot::value_axis::PlacedRung], font_size: f64, cap_em: f64) -> Option<f64> {
    rungs.iter().map(|rung| crate::plot::label::vega_baseline(rung.y, rung.baseline, font_size) + crate::plot::band_axis::CRISP - cap_em * font_size).reduce(f64::min)
}

/// A horizontal bar's category labels, shown or hidden: a hidden axis still sizes its bands by the face it would wear.
pub(crate) fn category_labels(axis: &bind::bound::AxisStyle) -> Result<&bind::bound::Labels, Diagnostic> {
    axis.labels.as_ref().or(axis.hidden_labels.as_ref()).ok_or_else(|| diag::err_internal("a horizontal bar's category axis carries no labels, shown or hidden"))
}

/// The height a horizontal bar's categories need to stay readable (`domain.rs::horizontal_min_height`):
/// one step per category, each the thicker of its bar and its label's line, plus the labels' gap.
/// `None` for a plot that is not a horizontal bar.
pub fn horizontal_floor(plot: &Plane) -> Result<Option<f64>, Diagnostic> {
    Ok(horizontal_categories(plot)?.map(|(_, floor)| floor))
}

/// [`horizontal_floor`] with the number of categories it counts, which `WARN-LAYOUT-MIN-EXCEEDS-HEIGHT` names.
pub fn horizontal_categories(plot: &Plane) -> Result<Option<(usize, f64)>, Diagnostic> {
    if plot.orient() != Orient::Horizontal {
        return Ok(None);
    }
    let (Some(style), ScaleKind::Band(domain)) = (&plot.mark_style().bars, &plot.x().kind) else {
        return Err(diag::err_internal("a horizontal plot is a bar on a band"));
    };
    let labels = category_labels(&plot.axis_styles().x)?;
    let mark = style.size.unwrap_or_else(|| style.max_size.unwrap_or(MAX_SIZE));
    let step = if style.names_above { bind::plot::bar_width::NAME_ABOVE_ROW_PX } else { mark.max(labels.face.size + 2.0 * BAND_LABEL_LEADING) + labels.min_gap };
    // A faceted card holds a row of panels per grid row, each as tall as the categories need (`bar/facet.rs`).
    let rows = match plot.panels() {
        Panels::Grid(grid) => grid.rows().map_or(1, <[bind::bound::Key]>::len),
        Panels::Single => 1,
    };
    // Narrowed panels each need their own categories alone, and the card grows to the fullest of them.
    let panels = match plot.panels() {
        Panels::Grid(grid) if plot.panels_narrow_x() => grid.panel_count(),
        _ => 0,
    };
    let fullest = (0..panels).filter_map(|panel| match &plot.x_scale(panel).kind {
        ScaleKind::Band(own) => Some(own.keys().len()),
        _ => None,
    });
    let categories = fullest.max().unwrap_or(domain.keys().len());
    Ok(Some((categories, (CHROME_PX + categories as f64 * step) * rows as f64)))
}

use crate::contract::ROLE_HEADER;

/// How far the hover band extends, and the paint of its hit targets, which are never on screen.
const HOVER_BAND_EXTEND_FRACTION: f64 = 0.05;
const HOVER_FILL: &str = "transparent";

/// The end of a bar that rounds: the one away from zero along its measure.
#[derive(Clone, Copy, PartialEq)]
enum Far {
    Top,
    Bottom,
    Right,
    Left,
    /// A ranged bar that rises rounds both ends, as one plain stroked shape.
    Both { horizontal: bool },
}

impl Far {
    fn horizontal(self) -> bool {
        matches!(self, Far::Right | Far::Left | Far::Both { horizontal: true })
    }
}

/// A rectangle with all four corners rounded: a rising ranged bar's outline, for either orientation.
pub fn all_corners_path(x: f64, y: f64, w: f64, h: f64, r: f64) -> PathData {
    let (x2, y2) = (x + w, y + h);
    PathData::new()
        .move_to(x + r, y)
        .line_to(x2 - r, y)
        .arc_to(r, true, x2, y + r)
        .line_to(x2, y2 - r)
        .arc_to(r, true, x2 - r, y2)
        .line_to(x + r, y2)
        .arc_to(r, true, x, y2 - r)
        .line_to(x, y + r)
        .arc_to(r, true, x + r, y)
        .close()
}

/// A stack's whole-pile outline on a continuous time axis, from its baseline `bottom` up to its `top`: one clipped
/// group whose top corners round by `radius` (`vertical.rs`, the stacked arm), stroked once over the segments.
pub fn pile_outline(x: f64, width: f64, top: f64, bottom: f64, radius: f64) -> PathData {
    rounded(x, top, width, bottom - top, bar_corner_radius(radius, width, bottom - top), Far::Top)
}

/// The path of a bar whose `far` end is rounded by `r`, its corners traced clockwise from the
/// zero end (the arcs' sweep flips with the mirror).
fn rounded(x: f64, y: f64, w: f64, h: f64, r: f64, far: Far) -> PathData {
    let (x2, y2) = (x + w, y + h);
    match far {
        Far::Top => PathData::new().move_to(x, y2).line_to(x, y + r).arc_to(r, true, x + r, y).line_to(x2 - r, y).arc_to(r, true, x2, y + r).line_to(x2, y2).close(),
        Far::Bottom => PathData::new().move_to(x, y).line_to(x, y2 - r).arc_to(r, false, x + r, y2).line_to(x2 - r, y2).arc_to(r, false, x2, y2 - r).line_to(x2, y).close(),
        Far::Right => PathData::new().move_to(x, y).line_to(x2 - r, y).arc_to(r, true, x2, y + r).line_to(x2, y2 - r).arc_to(r, true, x2 - r, y2).line_to(x, y2).close(),
        Far::Left => PathData::new().move_to(x, y + r).arc_to(r, true, x + r, y).line_to(x2, y).line_to(x2, y2).line_to(x + r, y2).arc_to(r, true, x, y2 - r).close(),
        Far::Both { .. } => all_corners_path(x, y, w, h, r),
    }
}

/// The outline of a bar standing on the zero line, open along its base: its two sides and its `far` end, so its visible edge
/// reaches the line. A leftward bar's base is its right side, a downward column's its top.
fn open_edge(x: f64, y: f64, w: f64, h: f64, r: f64, far: Far) -> PathData {
    let (x2, y2) = (x + w, y + h);
    let round = |path: PathData, sweep: bool, (to_x, to_y): (f64, f64)| if r > 0.0 { path.arc_to(r, sweep, to_x, to_y) } else { path };
    match far {
        Far::Right => round(round(PathData::new().move_to(x, y).line_to(x2 - r, y), true, (x2, y + r)).line_to(x2, y2 - r), true, (x2 - r, y2)).line_to(x, y2),
        Far::Top => round(round(PathData::new().move_to(x, y2).line_to(x, y + r), true, (x + r, y)).line_to(x2 - r, y), true, (x2, y + r)).line_to(x2, y2),
        Far::Bottom => round(round(PathData::new().move_to(x, y).line_to(x, y2 - r), false, (x + r, y2)).line_to(x2 - r, y2), false, (x2, y2 - r)).line_to(x2, y),
        _ => round(round(PathData::new().move_to(x2, y).line_to(x + r, y), false, (x, y + r)).line_to(x, y2 - r), false, (x + r, y2)).line_to(x2, y2),
    }
}

/// A patterned bar thinner than this draws its own outline in place of the wider line it shares with its neighbors.
const THIN_BAR_PX: f64 = 6.0;

/// One bar: its filled shape and, where it is outlined, the stroke-only pass drawn over it
/// (`bar_passes`). A stack's inner segments stay square (`round_end` false): only its outermost is rounded (`round_end`).
/// `halo` is whether an outline that would leave a column under half a pixel of fill draws none (`halo_w`, a base bar's
/// law, which a horizontal bar and a bar layer's segment do not follow). A patterned bar fills with its tile and strokes
/// once, in the line it shares with its neighbors ([`MarkPaint::seam`]) unless thinner than [`THIN_BAR_PX`], ringed by its ink in
/// `data-dbt-ink`.
fn bar(
    style: &BarStyle,
    (x, y, w, h): (f64, f64, f64, f64),
    (far, round_end): (Far, bool),
    paint: &PatternPaint,
    label: &str,
    role: Role,
    href: Option<&Href>,
    (halo, shared, patch, canvas): (bool, bool, &MarkPatch, &str),
    zero: f64,
    recede: Option<Recede>,
) -> Result<Vec<Node>, Diagnostic> {
    let (thickness, length) = if far.horizontal() { (h, w) } else { (w, h) };
    let r = if round_end { bar_corner_radius(style.radius, thickness, length) } else { 0.0 };
    let outline = style.outline.as_ref().filter(|(_, width)| !halo || far.horizontal() || thickness - width >= 0.5);
    let mark = paint.for_mark(thickness.min(length), outline.map_or("none", |(color, _)| color.as_str()), outline.map_or(0.0, |(_, width)| *width));
    // A single series' tile strokes as any bar does: it has no neighbor to share an edge with. So does a bar too thin for the
    // shared line, which would fill it: a hollow one would read as solid.
    let (stroke, stroke_w) = if shared && thickness.min(length) >= THIN_BAR_PX { mark.seam() } else { (mark.stroke.as_str(), mark.stroke_w) };
    // A matched rule's color replaces the fill, and the tile's ink with it, but not the tile's stroke.
    let fill = patch.color.as_deref().unwrap_or(&mark.fill);
    let ink = mark.ink.as_deref().filter(|_| patch.color.is_none());
    // A rule's border color or width replaces its half of the bar's outline; either one makes the outline the rule's.
    let (stroke, stroke_w) = (patch.stroke.as_deref().unwrap_or(stroke), patch.stroke_width.unwrap_or(stroke_w));
    let outlined_by_rule = patch.stroke.is_some() || patch.stroke_width.is_some() || (patch.color.is_some() && mark.ink.is_some());
    let stroked = if outlined_by_rule { stroke_w > 0.0 && stroke != "none" && !stroke.is_empty() } else { ink.is_some() || outline.is_some() };
    // A ladder tile is cut from the bar's own center line and base, so the bar is drawn at that origin and shifted back.
    let (ax, ay) = if far.horizontal() { mark.anchor(zero, y + h / 2.0) } else { mark.anchor(x + w / 2.0, zero) };
    let base = match far {
        Far::Right => Some(x),
        Far::Left => Some(x + w),
        Far::Top => Some(y + h),
        Far::Bottom => Some(y),
        Far::Both { .. } => None,
    };
    let open = base.is_some_and(|base| (base - zero).abs() < 0.005);
    let (x, y) = (x - ax, y - ay);
    // A zero-width rect paints nothing; the path of the same box still prints and strokes its edge (`bar_passes`'s square arm).
    let collapsed = !far.horizontal() && w == 0.0;
    let shape = |role: Role, attrs: Attrs| {
        if r > 0.0 {
            Node::path(role, rounded(x, y, w, h, r, far), attrs)
        } else if collapsed {
            Node::path(role, PathData::new().move_to(x, y).line_to(x + w, y).line_to(x + w, y + h).line_to(x, y + h).close(), attrs)
        } else {
            Node::rect(role, (x, y, w, h), attrs)
        }
    };
    let swatch = mark.key.as_deref().filter(|_| patch.color.is_none());
    let mut filled = Attrs::new().set("fill", fill).quick_some("data-dbt-ink", ink).quick_some("data-dbt-swatch", swatch);
    if let Some(opacity) = patch.opacity.or(style.opacity) {
        filled = filled.num("fill-opacity", opacity);
    }
    if stroked && !open {
        filled = filled.set("stroke", stroke).num("stroke-width", stroke_w);
    }
    if mark.crisp && r == 0.0 {
        filled = filled.set("shape-rendering", "crispEdges");
    }
    let filled = filled.extend(aria_attrs((!label.is_empty()).then_some(label), ItemRole::Bar).map_err(diag::err_internal)?);
    // A linked bar's `<a>` holds its fill; the second stroke pass sits outside it (`bar_passes`).
    let mark_node = shape(role, filled);
    // A bar the board's selection does not name has its paints mixed toward the canvas, inside its `<a>` (`href::linked`).
    let mut nodes = vec![linked_receded(href, style.link_open, recede, &["fill", "stroke"], mark_node)];
    // A stack's segments, a ranged bar and a grainless time bar stroke once (`bar_passes` with `double_stroke` false), and so does a patterned bar.
    let ring = |fill: &str| Attrs::new().set("fill", fill).set("stroke", stroke).num("stroke-width", stroke_w);
    if stroked && open {
        // In the canvas color the knockout lifts the ring into its undercoat, and the first pass keeps the bar's fill so the undercoat
        // still hides what lies under a translucent bar; any other border stays on the bar, and must not paint the fill again.
        let edge = open_edge(x, y, w, h, r, far);
        nodes.push(Node::path(Role::Chrome, edge.clone(), ring(if ink.is_none() && stroke.eq_ignore_ascii_case(canvas) { fill } else { "none" })));
        if style.double_stroke && ink.is_none() {
            nodes.push(Node::path(Role::Chrome, edge, ring("none")));
        }
    } else if stroked && style.double_stroke && ink.is_none() {
        nodes.push(shape(Role::Chrome, ring("none")));
    }
    let group = mark_group("rect", "layer_0_marks", nodes).map_err(diag::err_internal)?;
    Ok(vec![if (ax, ay) == (0.0, 0.0) { group } else { Node::group(Role::Chrome, Attrs::new(), vec![group]).translate(ax, ay) }])
}

/// The selection a bar chart's link makes over the variable it sets, from its category or its color.
pub(crate) fn link_selection(link: &bind::bound::SetterLink) -> Selection {
    let recede = || Ok::<_, std::convert::Infallible>(link.recede_contrast.map(|contrast| Recede::new(&link.canvas, contrast)));
    let Ok(selection) = Selection::of(Some(&link.template), &[("x", "x"), ("color", "color")], false, |_| Ok(link.held.clone()), recede);
    selection
}

/// How far `series`' name recedes under the variable the chart's link sets from its color.
pub(crate) fn series_recede(plot: &Plane, series: &str) -> Option<Recede> {
    link_selection(plot.mark_style().link.as_ref()?).recede_of_series(series)
}

/// How far a bar recedes under the variable the chart's link sets: the bars whose href is not the held value's (`Selection`).
fn selection_recede(plot: &Plane, datum: &Datum) -> Option<Recede> {
    link_selection(plot.mark_style().link.as_ref()?).recede_of(datum.href.as_ref().map(Href::as_str))
}

/// Where a band's bars stand and how wide they are (`BandColumns::new`): the column of series `slot`
/// starts `slot` steps into its band, a step being the band split among the series. A column of
/// `column_steps` steps is centered on its sub-band.
struct Columns {
    step: f64,
    width: f64,
    pad: f64,
    /// The sub-bands ahead of the series' own: a support strip's rows carry no series, and that missing value joins the offset
    /// scale ahead of them (`ColumnSplit::lead`).
    lead: usize,
    /// Where a value label centers, in from its sub-band's start.
    anchor: f64,
    /// The series, by index, that take the columns once a legend view hides some: a series' column is its place among them.
    among: Option<Vec<usize>>,
    /// Every series' bar stands on the one extent, as on grouped dates a point scale spaces: only the labels split.
    coincident: bool,
}

impl Columns {
    fn of(style: &BarStyle, bandwidth: f64, plot: &Plane, marks: &MarkLayer, lead: usize) -> Self {
        let Some(steps) = style.column_steps else {
            let filled = (bandwidth * style.band_width).min(bandwidth);
            // Patterned bars too close to read a gap between share one ink edge instead.
            let filled = if plot.pattern().is_some() && bandwidth - filled < style.gap { bandwidth } else { filled };
            let width = band_thickness(filled, style.size, style.max_size);
            return Self { step: bandwidth, width, pad: (bandwidth - width) / 2.0, anchor: bandwidth / 2.0, lead: 0, among: None, coincident: false };
        };
        // The band splits among the bars' own series, which lead the plot's: a layer's take no column. An unlayered plot's
        // series are all its bars', among which a list `y:`'s measure that holds no value still owns a column.
        let drawn = marks.panels.iter().flatten().map(|datum| datum.column() + 1).max().unwrap_or(1);
        let owned = style.groups.unwrap_or(if plot.layers().len() == 1 { plot.plotted_series().len() } else { 0 });
        let series = style.columns_among.as_ref().map_or(drawn.max(owned), Vec::len) + lead;
        let step = bandwidth / series as f64;
        let (width, pad) = grouped_column(step, steps, (style.size, style.max_size));
        let columns = Self { step, width, pad, anchor: step / 2.0, lead, among: style.columns_among.clone(), coincident: false };
        if plot.pattern().is_some() && !style.gapped { columns.touched(series) } else { columns }
    }

    /// These columns closed up to touch (`BandColumns::touched`): patterned columns on the chart's own ground share one ink edge, each
    /// as wide as the spacing, the group keeping its footprint and its first column's edge. A split with overlap or no gap to close is left as it is.
    fn touched(self, series: usize) -> Self {
        if self.width >= self.step {
            return self;
        }
        let width = ((series as f64 - 1.0) * self.step + self.width) / series as f64;
        Self { step: width, width, anchor: self.pad + width / 2.0, ..self }
    }

    /// The bar of a point scale of dates: centered on its band's start, which a point scale has no width to (`bandwidth` 0), as
    /// wide as the law gives over one `step`, or its ceiling where one date has no neighbor.
    fn on_point(step: f64, point: &bind::bound::PointBars) -> Self {
        let width = if point.paired { point.width.at(step) } else { point.width.lone() };
        Self { step: 0.0, width, pad: -width / 2.0, anchor: 0.0, lead: 0, among: None, coincident: false }
    }

    /// The grouped bars of a point scale of dates: every series' bar is the law's width over a band, centered on it, and a value label
    /// sits in its series' sub-band.
    fn on_grouped_point(bandwidth: f64, point: &bind::bound::PointBars, style: &BarStyle, plot: &Plane, marks: &MarkLayer) -> Self {
        // A lone date has no pair to size against: its labels all stand at its bar's left edge (`BandColumns::coincident`), not in a sub-band.
        let drawn = marks.panels.iter().flatten().map(|datum| datum.column() + 1).max().unwrap_or(1);
        let owned = style.groups.unwrap_or(if plot.layers().len() == 1 { plot.plotted_series().len() } else { 0 });
        let series = style.columns_among.as_ref().map_or(drawn.max(owned), Vec::len);
        let (width, step) = if point.paired { (point.width.at(bandwidth), bandwidth / series as f64) } else { (point.width.lone(), 0.0) };
        Self { step, width, pad: (bandwidth - width) / 2.0, anchor: if point.paired { step / 2.0 } else { (bandwidth - width) / 2.0 }, lead: 0, among: style.columns_among.clone(), coincident: true }
    }

    /// The column of `series`: its index, or its place among the series a legend view leaves.
    fn slot(&self, series: usize) -> usize {
        match &self.among {
            Some(among) => among.iter().position(|shown| *shown == series).expect("a drawn bar's series takes a column"),
            None => series,
        }
    }

    /// The left edge of `series`' column in the band starting at `band_x`.
    fn left(&self, band_x: f64, series: usize, split: bool) -> f64 {
        if self.coincident {
            return band_x + self.pad;
        }
        sub_band_start(band_x, self.step, self.slot(series) + self.lead, split) + self.pad
    }
}

/// Where each bar of a plot stands along its category axis: on a band's columns, or on a time scale at its
/// instant or across its bucket.
enum Spots<'a> {
    Band { band: Band, columns: Columns, split: bool },
    /// `columns`: the grouped series' columns of a bucket, from its start (a bucket bar of a `color:` that is not stacked).
    Time { extent: (f64, f64), pad: EdgePad, width: f64, sizing: &'a TimeSizing, style: &'a BarStyle, columns: Option<Columns> },
    /// A bar layer over a category x that Vega bands: each bar `share` of its band wide, centered on it.
    Point { band: Band, share: f64 },
    /// On a numeric x whose domain `along` px settle: every bar the one width the law gives there, centered on its number.
    Numeric { domain: (f64, f64), along: f64, width: f64, law: &'a bind::plot::bar_width::ContinuousWidth },
    /// A bar layer over a line or scatter base's number x: each bar `width` wide (its own mark's law over the range the base's
    /// `inset` leaves), centered on its number.
    Inset { plot: &'a Plane, along: f64, inset: EdgePad, width: f64 },
}

impl<'a> Spots<'a> {
    /// The spots of `marks` on a plot whose category axis is `along` px long. `line_inset` is the pixels a line base's
    /// time scale keeps off each edge, where `marks` is a bar layer over one: that scale already runs on to the end of the
    /// layer's last bucket, so the bars do not widen it again.
    fn of(plot: &'a Plane, panel: usize, marks: &'a MarkLayer, along: f64, lead: usize, line_inset: Option<EdgePad>) -> Result<Self, Diagnostic> {
    let context = plot.context();
        if let ScaleKind::Time(domain) = &plot.x().kind {
            // A bar layer is sized by its own mark (`TimeX::layer_columns`).
            let style = match &marks.mark {
                Mark::BarLayer(layer) => Some(&layer.bars),
                _ => plot.mark_style().bars.as_ref(),
            };
            let Some(style) = style else {
                return Err(diag::err_internal("a bar layer on a plot with no bar mark"));
            };
            let Some(time) = &style.time else {
                return Err(diag::err_internal("bars on a time scale carry their sizing"));
            };
            let extent = day_extent(domain, time.sizing == TimeSizing::Bucket && line_inset.is_none());
            let columns = match (&time.sizing, style.column_steps, domain.unit) {
                (TimeSizing::Bucket, Some(steps), Some(unit)) => {
                    // Vega-Lite sizes the offset scale against a canonical bucket of the grain, scaled by the pixels the
                    // first bucket spans over its days (`time_x.rs`: `columns_sized`).
                    let first = domain.buckets.iter().min_by(|a, b| a.pos.total_cmp(&b.pos)).ok_or_else(|| diag::err_internal("a time scale of bars has a bucket"))?;
                    let end = first.end.ok_or_else(|| diag::err_internal("a bucketed bar's instant has its bucket's end"))?;
                    let span = (x_on_range(extent, time.pad, end, along) - x_on_range(extent, time.pad, first.pos, along)).abs();
                    let reference = bucket_reference(unit, span, first.pos, end);
                    // A layer over grouped bars has no column of its own: it stands zero wide at the center of the base's columns.
                    let drawn = if style.collapsed { plot.layers().first().map_or(marks, |base| base) } else { marks };
                    let series = drawn.panels.iter().flatten().map(|datum| datum.column() + 1).max().unwrap_or(1);
                    let (step, width, pad) = offset_columns(reference, series, steps);
                    if style.collapsed {
                        Some(Columns { step: 0.0, width: 0.0, pad: pad + ((series - 1) as f64 * step + width) / 2.0, anchor: 0.0, lead: 0, among: None, coincident: true })
                    } else {
                        Some(Columns { step, width, pad, anchor: step / 2.0, lead: 0, among: None, coincident: false })
                    }
                }
                _ => None,
            };
            return Ok(Spots::Time { extent, pad: line_inset.unwrap_or(time.pad.into()), width: along, sizing: &time.sizing, style, columns });
        }
        if let ScaleKind::Padded(padded) = &plot.x_scale(panel).kind {
            let Some(numeric) = plot.mark_style().bars.as_ref().and_then(|style| style.numeric.as_ref()) else {
                return Err(diag::err_internal("bars on a numeric x carry their sizing"));
            };
            let bounds = padded.at(context, along)?.domain.bounds.extent;
            let domain = (bounds.lo(), bounds.hi());
            return Ok(Spots::Numeric { domain, along, width: bar_px(&numeric.width, numeric.min_step, along, domain), law: &numeric.width });
        }
        if let (ScaleKind::Linear(axis), Mark::BarLayer(layer), Some(inset)) = (&plot.x_scale(panel).kind, &marks.mark, line_inset) {
            let Some(numeric) = &layer.bars.numeric else {
                return Err(diag::err_internal("a bar layer on a number x carries its sizing over a line's scale"));
            };
            // The law reads the pixels the closest pair stands apart on the range the inset leaves, over the data's own extent.
            let width = bar_px(&numeric.width, numeric.min_step, along - (inset.left + inset.right), (axis.domain.extent.lo(), axis.domain.extent.hi()));
            return Ok(Spots::Inset { plot, along, inset, width });
        }
        if let (ScaleKind::Point { domain, padding, as_band: true, .. }, Mark::BarLayer(layer)) = (&plot.x_scale(panel).kind, &marks.mark) {
            return Ok(Spots::Point { band: Band::new(domain.keys().len(), [0.0, along], *padding, *padding, 0.5, false), share: layer.bars.band_width });
        }
        let (band, style) = band_of(plot, panel, along)?;
        let columns = match &style.point {
            Some(point) if point.grouped => Columns::on_grouped_point(band.bandwidth, point, style, plot, marks),
            Some(point) => Columns::on_point(band.step, point),
            None => Columns::of(style, band.bandwidth, plot, marks, lead),
        };
        Ok(Spots::Band { band, columns, split: style.column_steps.is_some() })
    }

    /// `(left, width)` of band `slot`'s bar of a stack, which every series of a pile shares.
    fn band_extent(&self, slot: usize) -> Result<(f64, f64), Diagnostic> {
        match self {
            Spots::Band { band, columns, .. } => Ok((columns.left(band.position(slot), 0, false), columns.width)),
            _ => Err(diag::err_internal("an imputed stack cell on a scale that is not a band")),
        }
    }

    /// `(left, width)` of `datum`'s bar along the category axis (`time_x.rs`: `extents_sized`).
    fn extent(&self, context: &Context, datum: &Datum) -> Result<(f64, f64), Diagnostic> {
        match (self, &datum.x) {
            (Spots::Band { band, columns, split }, Pos::Band(slot)) => Ok((columns.left(band.position(*slot), datum.column(), *split), columns.width)),
            (Spots::Time { extent, pad, width, sizing, style, columns }, Pos::Time(instant)) => {
                let at = |day: f64| x_on_range(*extent, *pad, day, *width);
                match sizing {
                    TimeSizing::Bucket | TimeSizing::Centered => {
                        let end = instant.end.ok_or_else(|| diag::err_internal("a bucketed bar's instant has its bucket's end"))?;
                        let span = (at(end) - at(instant.pos)).abs();
                        if **sizing == TimeSizing::Centered {
                            let width = style.size.unwrap_or_else(|| crate::plot::bins::bucket_bar_extent(0.0, span, style.band_width).1);
                            return Ok((at(instant.pos) - width / 2.0, width));
                        }
                        let start = at(instant.pos);
                        if let Some(columns) = columns {
                            return Ok((columns.left(start, datum.column(), true), columns.width));
                        }
                        match style.size {
                            Some(size) => Ok((start + (span - size) / 2.0, size)),
                            None => {
                                let (left, width) = crate::plot::bins::bucket_bar_extent(0.0, span, style.band_width);
                                Ok((start + left, width))
                            }
                        }
                    }
                    TimeSizing::Instant { width: law, closest } => {
                        let width = closest.map_or_else(|| law.lone(), |(from, to)| law.at((at(to) - at(from)).abs()));
                        Ok((at(instant.pos) - width / 2.0, width))
                    }
                }
            }
            (Spots::Point { band, share }, Pos::Band(slot)) => {
                let width = (band.bandwidth * share).min(band.bandwidth);
                Ok((band.position(*slot) + (band.bandwidth - width) / 2.0, width))
            }
            (Spots::Numeric { domain: (lo, hi), along, width, .. }, Pos::Num(x)) => Ok((continuous_bars::place_bars([*x], (*lo, *hi), *width, *along)[0].left, *width)),
            (Spots::Inset { plot, along, inset, width }, x @ Pos::Num(_)) => Ok((x_at(context, plot.x(), x, *inset, *inset, *along)? - width / 2.0, *width)),
            (_, x) => Err(diag::err_internal(format!("a bar at x {x:?} on a scale that does not place it"))),
        }
    }

    /// Where a label over `datum`'s bar centers, and the width of its bar.
    fn center(&self, context: &Context, datum: &Datum) -> Result<(f64, f64), Diagnostic> {
        match (self, &datum.x) {
            (Spots::Band { band, columns, split }, Pos::Band(slot)) => Ok((label_center(band.position(*slot), columns.step, columns.slot(datum.column()), *split, columns.anchor), columns.width)),
            // A bucket bar's label centers on its bucket's start (`BandColumns::unsplit` carries anchor 0), or on its
            // grouped column's middle, not on the bar: the label sits half a bucket left of its bar.
            (Spots::Time { extent, pad, width: along, sizing: TimeSizing::Bucket, columns, .. }, Pos::Time(instant)) => {
                let (_, width) = self.extent(context, datum)?;
                let start = x_on_range(*extent, *pad, instant.pos, *along);
                Ok((columns.as_ref().map_or(start, |columns| label_center(start, columns.step, columns.slot(datum.column()) + columns.lead, true, columns.anchor)), width))
            }
            _ => {
                let (left, width) = self.extent(context, datum)?;
                Ok((left + width / 2.0, width))
            }
        }
    }
}

/// The pile a datum belongs to: its band, or its instant on a time scale, and its bar of a `group:`.
fn pile_of(datum: &Datum) -> (u64, Option<usize>) {
    let at = match &datum.x {
        Pos::Band(slot) => *slot as u64,
        Pos::Time(instant) => instant.pos.to_bits(),
        Pos::Num(x) => x.to_bits(),
        other => unreachable!("a bar stands on a band, a time scale or a number: {other:?}"),
    };
    (at, datum.group)
}

/// The datums of `marks`, the plot's layer `layer`, on a plot of `size`, with the knockout of their
/// canvas-colored outlines: the undercoat the grid is cut by, then the masked marks; and the value labels,
/// which paint after the rules. `canvas` is
/// the chart's background and `scope` its id as an SVG id stem; `panel` is the facet panel the datums
/// are of (0 for a plot of one), which keeps the knockout ids of two panels apart.
///
/// A panel of a mirrored facet passes the value labels' ink as `ghost` and carries the mirror's rule layer in
/// `foreground`: an invisible rule from the top of each bar to the plot's floor (a horizontal bar's, from its end to the plot's
/// left edge), in the series color of a `color:` bar and that ink otherwise (`vertical.rs`, `horizontal.rs`: `ghost_points`).
///
/// `over` paints the layers over the bars into the painting it is given; the labels are placed against what it paints, and the
/// returned seats hold every mark of the plot and the labels placed, which the layers' own labels keep clear of (`over_bars`).
pub fn bars(plot: &Plane, layer: usize, panel: usize, marks: &MarkLayer, datums: &[Datum], (size, cell, free): (Size, Size, (f64, f64)), (canvas, scope, ghost): (&str, &str, Option<&str>), book: &FontBook, chart_id: &str, patterns: &crate::pattern::PatternPlan, strip_hidden: bool, mut off: Option<&mut OffChart>, over: &dyn Fn(&mut Painted) -> Result<(), Diagnostic>) -> Result<(Painted, Seats), Diagnostic> {
    let context = plot.context();
    if marks.mark != Mark::Bars {
        return Err(diag::err_internal(format!("bars painting a {:?} layer", marks.mark)));
    }
    let value_axis = linear(&plot.y()[plot.y_scale(marks, panel)], "y")?;
    let y = &value_axis.domain;
    let horizontal = plot.orient() == Orient::Horizontal;
    let spots = Spots::of(plot, panel, marks, if horizontal { size.height } else { size.width }, usize::from(plot.support().is_some() && !strip_hidden && !horizontal && plot.naming().rail.is_none()), None)?;
    let Some(style) = &plot.mark_style().bars else {
        return Err(diag::err_internal("a bar layer on a plot with no bar mark"));
    };
    let repainted = crate::plot::bar_labels::with_runs(context, style, value_axis, if horizontal { size.width } else { size.height }, if horizontal { d3rs::ticks::HORIZONTAL } else { d3rs::ticks::VERTICAL })?;
    let style = repainted.as_ref().unwrap_or(style);
    // A vertical bar's bands are judged only when no endpoint rail names its series (`show_rail_v`); a horizontal bar's
    // always.
    let railed = !horizontal && plot.naming().rail.is_some();
    let band_warning = if plot.panels() == &Panels::Single && !railed {
        match (&spots, &plot.x_scale(panel).kind) {
            (Spots::Band { .. }, ScaleKind::Band(domain)) => {
                let series = match (&style.columns_among, style.column_steps.is_some() && plot.layers().len() == 1) {
                    (Some(among), true) => among.len(),
                    (None, true) => style.groups.unwrap_or(plot.plotted_series().len()),
                    (_, false) => 1,
                };
                continuous_bars::band_too_narrow(chart_id, if horizontal { cell.height } else { cell.width }, domain.keys().len(), series)
            }
            (Spots::Numeric { law, .. }, _) => {
                let xs = marks.panels.iter().flatten().filter_map(|datum| if let Pos::Num(x) = datum.x { Some(x) } else { None }).collect();
                continuous_bars::continuous_overlap(chart_id, law, xs, cell.width)
            }
            _ => None,
        }
    } else {
        None
    };
    let at = |value: f64| if horizontal { pixel(y, value, 0.0, size.width) } else { pixel(y, value, size.height, 0.0) };
    // A vertical bar on a numeric x stands on zero clamped into the domain, not on a zero below the plot (`continuous.rs`, `zero_ref`).
    let numeric = !horizontal && matches!(spots, Spots::Numeric { .. });
    let mut torn = torn_of(plot, y, size, cell);
    let mut caps = match (&torn, &spots) {
        (Some((law, linear)), Spots::Band { band, .. }) => law.caps_on(linear, if horizontal { size.height } else { size.width }, if horizontal { size.width } else { size.height }, band.bandwidth),
        // Torn bars on a numeric x collapse to zero width, which is raised as the chart's painted-no-marks error.
        (Some(_), Spots::Numeric { .. }) => return Err(crate::labels_expr::painted_no_marks(cell.width, chart_id.into(), plot.rows())),
        (Some(_), Spots::Time { .. } | Spots::Point { .. } | Spots::Inset { .. }) => return Err(diag::err_internal("bind refuses a bar on a time scale torn at an outlier")),
        (None, _) => Caps::default(),
    };
    // A stack declares its hover band only over a near-zero pile, a plain bar over a near-zero value, a list `y:`'s bars never.
    // A time scale with a genuine-zero label layer declares none: that layer's text takes the hover's place (`vertical.rs`: `time.is_some() && zero_text.is_some()`).
    let zero_text = matches!(spots, Spots::Time { .. }) && style.labels.iter().any(|layer| {
        let full = if horizontal { cell.width } else { cell.height };
        let px = |value: f64| at(value) * full / if horizontal { size.width } else { size.height };
        let range = if horizontal { (0.0, full) } else { (full, 0.0) };
        layer.kind == LabelKind::Zero && zero_layer_drawn(layer.sites.iter().map(|site| site.value), &px, range)
    });
    // Names above their bars make every category's row a target, so no pointer position between a name and its bar leaves the hover.
    let hover_declared = style.names_above
        || match &style.stack {
            Some(stack) => !stack.carriers.is_empty(),
            None => !style.folded && hover_fires(datums) && !zero_text,
        };
    // The plot's pixel size along the measure axis, which a hover band's trigger and reach are shares of.
    let extent = if horizontal { size.width } else { size.height };
    let negative = |datum: &Datum| style.stack.as_ref().map_or(datum.y1 < 0.0 || datum.y0 < 0.0, |stack| stack.negative.contains(&datum.row));
    // The outermost segment of each pile's sign layer is the last one drawn in it (the non-negative layer first).
    let mut outer = HashMap::new();
    let mut last = HashMap::new();
    for (index, datum) in datums.iter().enumerate().filter(|(_, datum)| datum.defined) {
        outer.insert((pile_of(datum), negative(datum)), index);
        last.insert(pile_of(datum), index);
    }
    // A stack on a continuous time axis outlines each pile once its segments are drawn.
    let pile_stroke = style.outline.as_ref().filter(|_| style.stack.is_some() && style.time.is_some());
    let mut pile_ends: HashMap<(u64, Option<usize>), (f64, f64)> = HashMap::new();
    let mut painted = Vec::new();
    let mut hovers = Vec::new();
    let mut hover_places = Vec::new();
    let mut ghosts = Vec::new();
    let in_facet = plot.panels() != &Panels::Single;
    let single_series = plot.pattern().is_some_and(|pattern| !pattern.rows.is_empty());
    let mut thickness = f64::INFINITY;
    // Each category's span across the bars: the bars drawn at one x are siblings, whose label may rise past one another's ends.
    let mut categories: Vec<(&Pos, (f64, f64))> = Vec::new();
    for datum in datums.iter().filter(|datum| datum.defined) {
        let (left, width) = spots.extent(context, datum)?;
        thickness = thickness.min(width);
        match categories.iter_mut().find(|(x, _)| **x == datum.x) {
            Some((_, span)) => *span = (span.0.min(left), span.1.max(left + width)),
            None => categories.push((&datum.x, (left, left + width))),
        }
    }
    patterns.fit_tiles(thickness);
    let paints = crate::plot::patterns::hollowed(crate::plot::patterns::series_paints(patterns, plot)?, patterns, plot, canvas)?;
    let none = MarkPatch::default();
    let mut decors: HashMap<usize, (LabelOn, SceneBounds, Option<Tiling>)> = HashMap::new();
    let mut ribbons = style.ribbons.as_ref().map(|ribbons| RibbonDraft::new(ribbons.by_category[panel]));
    for (index, datum) in datums.iter().enumerate() {
        if !datum.defined {
            continue;
        }
        let fill = plot.series()[datum.series].paint.rgba();
        if fill.3 != 1.0 {
            return Err(diag::err_internal(format!("a translucent bar fill {fill:?}")));
        }
        let label = hover_label(plot, panel, datum)?;
        let (end, from) = (at(datum.y1), at(if numeric { floor_anchor(y, datum.y0) } else { datum.y0 }));
        let (left, bar_width) = spots.extent(context, datum)?;
        let fill = dbt_charts_color::rgb01_to_hex(fill.0, fill.1, fill.2);
        let series = (plot.plotted_series().len() > 1).then(|| plot.series()[datum.series].display.clone());
        let role = Role::Mark { layer, series: series.clone(), datum: Some(index) };
        let short = match &style.stack {
            Some(stack) => stack.carriers.contains(&datum.row),
            None => (end - at(0.0)).abs() < extent * HOVER_BAND_TRIGGER_FRACTION,
        };
        hovers.push(Hover { left, width: bar_width, negative: negative(datum), short, label: label.clone(), href: datum.href.clone() });
        if let (Some(stack), Pos::Band(band)) = (&style.stack, &datum.x) {
            hover_places.push((*band, negative(datum), stack.slots[&datum.row]));
        }
        if let Some(ink) = ghost {
            // A series' ghost rule takes its plain color, which under a pattern is the tile's flat tint; a single series' pattern names
            // no series, so its rules take the mirror's ink like any one-series bar's.
            let stroke = match plot.series()[datum.series].key {
                SeriesKey::Value(_) if !single_series => paints[datum.series].color(),
                _ => ink,
            };
            let (rule, run) = if horizontal {
                (GhostRule { aria: Some(&label), x: end, y: left + bar_width / 2.0, stroke }, GhostRun::ToLeftEdge)
            } else {
                (GhostRule { aria: Some(&label), x: left + bar_width / 2.0, y: end.min(from), stroke }, GhostRun::Down(size.height))
            };
            ghosts.push(linked(datum.href.as_ref(), style.link_open, ghost_rule(&rule, run).map_err(diag::err_internal)?));
        }
        // A bar under a row strip keeps square corners (`corner_r` of the composed arm), unless a rail's concat draws it; a column block's bars round as any horizontal bar.
        let round_end = (style.stack.is_none() || outer.get(&(pile_of(datum), negative(datum))) == Some(&index)) && (plot.support().is_none() || strip_hidden || plot.orient() == Orient::Horizontal || plot.naming().rail.is_some());
        // A ranged bar rounds both ends when it rises and the far pair (bottom or left) when it falls
        // (`marks.rs::ranged_extent`); any other bar rounds its end away from zero.
        let rises = if style.ranged { datum.y1 >= datum.y0 } else { !negative(datum) };
        let (rect, far) = if horizontal {
            ((end.min(from), left, (end - from).abs(), bar_width), if style.ranged && rises { Far::Both { horizontal: true } } else if rises { Far::Right } else { Far::Left })
        } else {
            ((left, end.min(from), bar_width, (end - from).abs()), if style.ranged && rises { Far::Both { horizontal: false } } else if rises { Far::Top } else { Far::Bottom })
        };
        if let Some(ribbons) = &mut ribbons {
            let multi = plot.plotted_series().iter().filter(|series| !matches!(series.key, SeriesKey::Layer(_))).count() > 1;
            let series = if multi { plot.series()[datum.series].display.trim() } else { "" };
            ribbons.record(&(match datum.x { Pos::Band(slot) => plot_text(plot, panel, slot)?.to_string(), _ => pile_of(datum).0.to_string() }, series.to_string()), rect, Some(&label), multi.then(|| series.to_string()), fill.clone(), Some(datum.row.0));
        }
        let single = match plot.pattern() {
            Some(pattern) if !pattern.rows.is_empty() && !plot.series()[datum.series].gray => {
                let at = pattern.rows[datum.row.0].expect("bind paints every row a bar stands on");
                Some(patterns.single_series(at, &plot.series()[0].paint.css())?)
            }
            _ => None,
        };
        let paint = single.as_ref().unwrap_or(&paints[datum.series]);
        // A rule that replaces the fill takes the plain-color label rule.
        let patch = style.patches.get(&datum.row.0).unwrap_or(&none);
        let on = if patch.color.is_some() { LabelOn::Color } else { paint.label_on_mark(rect.2.min(rect.3)) };
        let tile_anchor = if far.horizontal() { (at(0.0), rect.1 + rect.3 / 2.0) } else { (rect.0 + rect.2 / 2.0, at(0.0)) };
        let tiling = if patch.color.is_some() { None } else { paint.tiling(rect.2.min(rect.3), tile_anchor) };
        let whole = SceneBounds { x1: rect.0, y1: rect.1, x2: rect.0 + rect.2, y2: rect.1 + rect.3 };
        let segment = bar(style, rect, (far, round_end), paint, &label, role.clone(), datum.href.as_ref(), (true, single.is_none() && !matches!(paint, PatternPaint::Hollow { .. }), patch, canvas), at(0.0), selection_recede(plot, datum))?;
        let segment = match off.as_deref_mut() {
            Some(off) => {
                let ink = patch.color.as_deref().unwrap_or_else(|| paint.ink());
                // The hover runtime draws against the hover's own scale onto the plot's pixels, not the unit scale `at` goes through.
                let (start, stop) = direction(y);
                let pixels = Continuous::new(y.scale.transform(), [start, stop], if horizontal { [0.0, size.width] } else { [size.height, 0.0] });
                let (top, foot) = (pixels.scale(datum.y1), pixels.scale(datum.y0));
                let baseline = if horizontal { foot } else { top.min(foot) + (top - foot).abs() };
                off.tear(datum.y1, (left, left + bar_width), (baseline, top, pixels.scale(off.max())), ink, segment)
            }
            None => segment,
        };
        // A label stands on the piece of the bar that is drawn: a torn bar's stub, and nothing of one lifted whole onto its caps.
        let (segment, drawn) = match &torn {
            Some((law, linear)) => {
                let (stroke, stroke_w) = style.outline.as_ref().map_or(("none", 0.0), |(color, width)| (color.as_str(), *width));
                // A patterned bar's cap takes its tile and the tile's stroke, as the bar does.
                let mark = plot.pattern().is_some().then(|| paint.for_mark(rect.2.min(rect.3), stroke, stroke_w));
                let paint = mark.as_ref().map_or((fill.as_str(), stroke, stroke_w), |mark| (mark.fill.as_str(), mark.stroke.as_str(), mark.stroke_w));
                // A matched rule restyles the cap as it does the bar (`bar`).
                let paint = (patch.color.as_deref().unwrap_or(paint.0), patch.stroke.as_deref().unwrap_or(paint.1), patch.stroke_width.unwrap_or(paint.2));
                let seg = Seg { span: (datum.y0, datum.y1), along: (left, left + bar_width), rect: whole, paint: (paint.0, paint.1, paint.2, patch.opacity.or(style.opacity)), role, aria: Some(&label) };
                law.segment(&mut caps, seg, linear, segment)
            }
            None => (segment, Some(whole)),
        };
        painted.extend(segment);
        if let Some(drawn) = drawn {
            decors.insert(datum.row.0, (on, drawn, tiling));
        }
        if let Some((color, width)) = pile_stroke.filter(|(_, width)| bar_width - width >= 0.5) {
            let ends = pile_ends.entry(pile_of(datum)).or_insert((f64::INFINITY, f64::NEG_INFINITY));
            *ends = (ends.0.min(rect.1), ends.1.max(rect.1 + rect.3));
            if last.get(&pile_of(datum)) == Some(&index) {
                let outline = pile_outline(left, bar_width, ends.0, ends.1, style.radius);
                painted.push(Node::path(Role::Chrome, outline, Attrs::new().set("fill", "none").set("stroke", color.as_str()).num("stroke-width", *width)));
            }
        }
    }
    // Ribbons paint under the bars, inside the knockout; their labels follow the bars.
    let mut ribbon_labels = None;
    if let (Some(ribbons), Some(texts)) = (ribbons, &style.ribbons) {
        // On a time scale a category is an instant, the bars' own, in date order.
        let cats = match &plot.x_scale(panel).kind {
            bind::bound::ScaleKind::Band(_) => (0..band_of(plot, panel, size.width)?.0.n).map(|slot| plot_text(plot, panel, slot).map(str::to_string)).collect::<Result<Vec<_>, _>>()?,
            _ => {
                let mut at: Vec<(f64, u64)> = datums.iter().filter(|datum| datum.defined).map(|datum| (match &datum.x { Pos::Time(instant) => instant.pos, Pos::Num(x) => *x, _ => unreachable!("a bar on a time scale stands at an instant") }, pile_of(datum).0)).collect();
                at.sort_by(|a, b| a.0.total_cmp(&b.0));
                at.dedup_by_key(|(_, pile)| *pile);
                at.into_iter().map(|(_, pile)| pile.to_string()).collect()
            }
        };
        let mut labels = Vec::new();
        ribbons
            .paint(&mut painted, 0, horizontal, &cats, canvas, |(_, from, to), flow, fill| {
                let Some(face) = &texts.face else { return Ok(()) };
                let (Some(from_row), Some(to_row)) = (from.row, to.row) else { return Err("a ribbon joins bars with no row".to_string()) };
                let text = texts.text(from_row, to_row).ok_or_else(|| format!("no label text for the ribbon from row {from_row} to row {to_row}"))?;
                let width = book.run(text, &measure::shaped::Font { family: &face.family, size: face.size, weight: None, italic: false, features: &[] }).map(|run| run.advance).map_err(|error| format!("{error:?}"))?;
                let weight = weight_css(face.weight.as_ref().map(weight_value).transpose()?.as_ref());
                let face = LabelFace { family: &face.family, size: face.size, weight: &weight, color: face.color.as_deref(), neutral: &face.neutral, board_ink: face.board_ink.as_deref() };
                labels.push(label_node(&face, text, width, (from, to), flow, fill, canvas)?);
                Ok(())
            })
            .map_err(diag::err_internal)?;
        let group = Attrs::new().set("class", "role-ribbon-label").set("data-dct-role", "ribbon-label");
        ribbon_labels = (!labels.is_empty()).then(|| Node::group(Role::Chrome, group, labels));
    }
    let knocked = knock_out(painted, canvas, &format!("ko{panel}"), scope, (0.0, 0.0, size.width, size.height));
    let mut nodes = knocked.undercoat;
    let marks_from = nodes.len();
    nodes.extend(knocked.marks);
    nodes.extend(ribbon_labels);
    // The labels are placed against what the layers over the bars paint, so the layers are painted once ahead (their warnings are
    // the real painting's, which `over` repeats after the bars): the bars' labels place first, and the layers' labels keep off them.
    let mut rings = Vec::new();
    let (under, outlines) = if plot.layers().len() > 1 {
        let mut ahead = Painted { marks: nodes.clone(), y_first: false, rules_at: 0, nested_rules: Vec::new(), labels: Vec::new(), late: None, names: None, early_ends: None, diagnostics: Vec::new(), foreground: Vec::new(), defs: None, line_slots: Vec::new() };
        diagnostic::collect(|| over(&mut ahead)).0?;
        rings = canvas_rings(&ahead.marks[nodes.len()..], canvas);
        (DataMark::plot_marks(&ahead.marks), DataMark::outlines(&ahead.marks))
    } else {
        (DataMark::plot_marks(&nodes), DataMark::outlines(&nodes))
    };
    let strikes = crate::plot::placement::strikes(&nodes, canvas)?;
    let mut seats = Seats::of(&under, &strikes);
    seats.outline(&outlines);
    seats.free = free;
    seats.categories = categories.into_iter().map(|(_, span)| span).collect();
    let mut left_out = Vec::new();
    let mut layer_at = Rules::of(plot, size)?.past_rules();
    let mut labels = Vec::new();
    let mut diagnostics = Vec::new();
    diagnostics.extend(band_warning);
    let mut labeled = false;
    let mut rephased = Vec::new();
    let mut resting = Vec::new();
    let mut resting_totals = Vec::new();
    let crowded = crowded_layers(plot, size, cell, book)?;
    for (index, (layer, sites)) in label_layers(plot, panel, datums, &spots, (style, &style.labels), size, cell, &at, &paints, &decors, &|datum| selection_recede(plot, datum))?.into_iter().enumerate() {
        let (layer, sites) = thinned(layer, horizontal, sites_of(&sites), &at, size, torn.as_ref().map(|(law, _)| law), book, crowded.get(index).copied().ok_or_else(|| diag::err_internal("a bar label layer counted in no panel"))?)?;
        let earlier = rephased.len();
        let (group, out, printed) = value_labels(&layer, horizontal, &sites, &at, size, torn.as_ref().map(|(law, _)| law), layer_at, (canvas, &under, &strikes), &mut seats, &mut rephased, book, style.link_open)?;
        rephase_marks(&mut nodes, patterns, &rephased[earlier..])?;
        labeled |= !printed.is_empty();
        if layer.kind == LabelKind::Total {
            resting_totals.extend(printed.iter().copied());
        }
        resting.extend(printed);
        labels.extend(group);
        if layer.asked {
            left_out.extend(out);
        }
        // A stack total's group takes the next layer's name without claiming it (`vertical.rs`, `painted_layers`).
        if layer.kind != LabelKind::Total {
            layer_at += 1;
        }
    }
    // The x-ray's segment values paint last through the same law.
    if let Some(xray) = plot.axis_styles().xray.as_ref() {
        labels.extend(xray_labels(plot, panel, datums, &spots, (style, xray.on_hover, &resting, &resting_totals), (size, cell), &at, (&paints, &decors), (horizontal, layer_at, torn.as_ref().map(|(law, _)| law)), (canvas, &under, &strikes), (&mut nodes, &mut rephased, patterns), book)?);
    }
    if let (Some((law, linear)), Some(torn_style)) = (&mut torn, style.torn.as_ref()) {
        law.set_labeled(labeled);
        let text = |value: f64| torn_text(torn_style, value);
        let weight = weight_css(torn_style.weight.as_ref().map(weight_value).transpose()?.as_ref());
        let width = |text: &str| book.run(text, &torn_font(torn_style)).map(|run| run.advance).map_err(|error| format!("{error:?}"));
        let cap_labels = CapLabels { family: &torn_style.family, size: torn_style.size, weight: &weight, color: torn_style.color.as_deref(), ink: &torn_style.ink, canvas, text: &text, width: &width };
        // The caps' own refusal (`torn_outlier::caps`) is a cap band too short for them; any other error is internal.
        nodes.extend(law.caps(caps, linear, &cap_labels, book, &mut seats).map_err(|message| if message.starts_with("bar: outlier caps") { diag::err_torn_outlier_unsupported(chart_id, "when its caps do not fit the cap band; raise style.outliers.cap.band or the chart height") } else { diag::err_internal(message) })?);
    }
    if let (Some(off), Some(cut)) = (off, &style.off_chart) {
        nodes.extend(off.labels(&cut.texts, book)?);
    }
    // A bar under layers or in a facet panel draws no hover layer (`hover_band_for`).
    if hover_declared && plot.layers().len() == 1 && !in_facet {
        // A dated stack's pair with no row lists in its pile's place, ahead of the negative layer.
        if let Some(stack) = style.stack.as_ref().filter(|stack| !stack.imputed.is_empty()) {
            let mut listed: Vec<((usize, bool, usize), Hover)> = hover_places.into_iter().zip(hovers).collect();
            for cell in &stack.imputed {
                let (left, width) = spots.band_extent(cell.band)?;
                listed.push(((cell.band, false, cell.slot), Hover { left, width, negative: false, short: false, label: cell.label.clone(), href: None }));
            }
            listed.sort_by_key(|(place, _)| *place);
            hovers = listed.into_iter().map(|(_, hover)| hover).collect();
        }
        if style.names_above {
            // One target per category, the row its name and bar share, painted under the bars.
            let mut seen = std::collections::HashSet::new();
            let rows: Vec<&Hover> = hovers.iter().zip(datums.iter().filter(|datum| datum.defined)).filter(|(_, datum)| seen.insert(pile_of(datum))).map(|(hover, _)| hover).collect();
            nodes.insert(marks_from, hover_rows(&rows, extent, style.link_open)?);
        } else {
            nodes.push(hover_band(&hovers, extent, at(0.0), !horizontal, style.link_open)?);
        }
    }
    // A layer dot's canvas ring on a bar of dots stands in a moat a label's knockout pad wide: every dot of the tile within it is
    // covered whole, in the tile's phase after any label's knockout moved it, so the dot reads as its own mark.
    // A bar a label's knockout phased keeps that phase; any other takes the phase that centers its first dot's moat, as a label's.
    let mut moats: Vec<(SceneBounds, crate::pattern::Tiling)> = decors.values().filter_map(|(_, mark, tiling)| Some((*mark, tiling.clone()?))).collect();
    moats.sort_by(|a, b| (a.0.x1, a.0.y1).partial_cmp(&(b.0.x1, b.0.y1)).unwrap_or(std::cmp::Ordering::Equal));
    for (mark, tiling) in moats {
        for &((cx, cy), reach) in rings.iter().filter(|((cx, cy), _)| (mark.x1..mark.x2).contains(cx) && (mark.y1..mark.y2).contains(cy)) {
            let ink = SceneBounds { x1: cx - reach, y1: cy - reach, x2: cx + reach, y2: cy + reach };
            let pad = crate::plot::bar_labels::LABEL_FIT_PADDING;
            let rect = SceneBounds { x1: ink.x1 - pad, y1: ink.y1 - pad, x2: ink.x2 + pad, y2: ink.y2 + pad };
            let taken = rephased.iter().find(|rephase| rephase.mark == mark).map(|rephase| rephase.shift);
            let (shift, dots) = tiling.lattice.seat(tiling.origin, &rect, &mark, &ink, taken);
            if taken.is_none() {
                let rephase = Rephase { mark, from: tiling.id.clone(), shift };
                rephase_marks(&mut nodes, patterns, std::slice::from_ref(&rephase))?;
                rephased.push(rephase);
            }
            nodes.extend(crate::plot::bar_labels::dot_covers(&dots, &mark, canvas));
        }
    }
    let foreground = if ghost.is_some() { vec![ghost_layer(ghosts).map_err(diag::err_internal)?] } else { Vec::new() };
    if !left_out.is_empty() {
        diagnostics.push(bind::value_labels::left_out(chart_id, &left_out).with_sink_param("panel", serde_json::Value::from(panel)));
    }
    Ok((Painted { marks: nodes, y_first: false, rules_at: 0, nested_rules: Vec::new(), labels, late: None, names: None, early_ends: None, diagnostics, foreground, defs: patterns.finish(!in_facet)?, line_slots: Vec::new() }, seats))
}

/// The share a vertical torn bar chart's content height grows by: its cap band sits on top of
/// the plot a chart of its width would have, unless the author set the height. A horizontal chart's band sits in its width.
pub fn torn_growth(plot: &Plane, authored_height: Option<f64>) -> f64 {
    // A held view's card keeps the cap band of the chart with no view, which a view that hides the outlier draws no tear for.
    let plot = plot.view().and_then(|view| view.unviewed.as_ref()).unwrap_or(plot);
    match (&plot.mark_style().bars, authored_height) {
        (Some(BarStyle { torn: Some(torn), .. }), None) if plot.orient() == Orient::Vertical => torn.band,
        _ => 0.0,
    }
}

/// How far a torn bar's cap band, with the bars' outline, reaches past the plot's top edge on a vertical chart in a cell of
/// `cell`; a horizontal chart's band is laid out by its width.
pub fn torn_top(plot: &Plane, cell: Size) -> f64 {
    let Some(style) = &plot.mark_style().bars else { return 0.0 };
    match torn_law(style, plot.orient() == Orient::Horizontal, cell) {
        Some(law) if plot.orient() == Orient::Vertical => law.band_len() + style.outline.as_ref().map_or(0.0, |(_, width)| *width),
        _ => 0.0,
    }
}

/// How far a horizontal torn bar's cap band, its caps' labels and the bars' outline reach past the plot's right edge in a cell
/// of `cell`; a vertical chart's band is laid out by its height.
pub fn torn_right(plot: &Plane, cell: Size, book: &FontBook) -> Result<f64, Diagnostic> {
    let (Some(style), [marks, ..]) = (&plot.mark_style().bars, plot.layers()) else { return Ok(0.0) };
    let (Some(torn), Some(law)) = (&style.torn, torn_law(style, true, cell)) else { return Ok(0.0) };
    if plot.orient() != Orient::Horizontal {
        return Ok(0.0);
    }
    let datums = marks.panels.first().map_or(&[][..], Vec::as_slice);
    let text = |value: f64| torn_text(torn, value);
    let width = |text: &str| book.run(text, &torn_font(torn)).map(|run| run.advance).map_err(|error| format!("{error:?}"));
    let room = law.label_room(datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1), &text, &width).map_err(diag::err_internal)?;
    Ok(law.band_len() + room + style.outline.as_ref().map_or(0.0, |(_, width)| *width))
}

/// What the cap of a segment ending at `value` prints.
fn torn_text(torn: &bind::bound::TornOutlier, value: f64) -> Result<String, String> {
    torn.texts.iter().find(|(end, _)| *end == value).map(|(_, text)| text.clone()).ok_or_else(|| format!("a torn cap at {value}, which no bar ends at"))
}

fn torn_font(torn: &bind::bound::TornOutlier) -> measure::shaped::Font<'_> {
    measure::shaped::Font { family: &torn.family, size: torn.size, weight: None, italic: false, features: &[] }
}

/// The tear law of bars torn at an outlier, its cap band sized by the `cell`'s length along the measure.
fn torn_law(style: &BarStyle, horizontal: bool, cell: Size) -> Option<Torn> {
    let torn = style.torn.as_ref()?;
    let mut law = Torn::new(torn.break_value, horizontal, torn.band, torn.cap);
    law.size_band(if horizontal { cell.width } else { cell.height });
    Some(law)
}

/// The tear of a plot of `size` in a cell of `cell`, `None` for bars drawn whole, and the scale it breaks the value axis by.
fn torn_of(plot: &Plane, y: &ValueDomain, size: Size, cell: Size) -> Option<(Torn, Continuous)> {
    let horizontal = plot.orient() == Orient::Horizontal;
    let law = torn_law(plot.mark_style().bars.as_ref()?, horizontal, cell)?;
    Some((law, Continuous::linear([y.bounds.extent.lo(), y.bounds.extent.hi()], if horizontal { [0.0, size.width] } else { [size.height, 0.0] })))
}

/// The ink of one panel's outlined bars on a plot of `size`, in plot coordinates: their rects span the outer
/// columns' edges across and the value extent's ends down (from zero to the tallest pile, whatever the panel
/// holds), grown by the outline's full width (`boundStroke`; `vertical.rs`, the panel's `bar_ink`). `None` for
/// bars with no outline, or none drawn.
pub fn ink(plot: &Plane, marks: &MarkLayer, panel: usize, datums: &[Datum], size: Size) -> Result<Option<Bounds>, Diagnostic> {
    let context = plot.context();
    let horizontal = plot.orient() == Orient::Horizontal;
    let Some(style) = &plot.mark_style().bars else {
        return Err(diag::err_internal("a bar layer on a plot with no bar mark"));
    };
    let y = &linear(&plot.y()[plot.y_scale(marks, panel)], "y")?.domain;
    // Bars past an authored domain reach beyond the plot, outlined or not (`bar_ink`).
    let stroke = match (&style.outline, y.authored) {
        (Some((_, stroke)), _) => stroke,
        (None, Some(_)) => &0.0,
        (None, None) => return Ok(None),
    };
    let spots = Spots::of(plot, panel, marks, if horizontal { size.height } else { size.width }, 0, None)?;
    let mut drawn = datums.iter().filter(|datum| datum.defined).peekable();
    if drawn.peek().is_none() {
        return Ok(None);
    }
    // A ranged bar spans its two ends with no zero to seed from (`bar_value_extent`).
    let seed = if style.ranged { (f64::INFINITY, f64::NEG_INFINITY) } else { (0.0, 0.0) };
    let (mut across, mut value) = ((f64::INFINITY, f64::NEG_INFINITY), seed);
    for datum in drawn {
        let (left, width) = spots.extent(context, datum)?;
        across = (across.0.min(left), across.1.max(left + width));
        value = (value.0.min(datum.y0).min(datum.y1), value.1.max(datum.y0).max(datum.y1));
    }
    // A torn bar ends at its break.
    if let Some(torn) = &style.torn {
        value.1 = value.1.min(torn.break_value);
    }
    // A cut bar leaves the fit entirely: the plot is what it would be without it (`vertical.rs`, `off_chart_max`).
    if let Some(off) = &style.off_chart {
        value.1 = datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1).filter(|end| *end <= off.max).fold(0.0, f64::max);
    }
    // A horizontal bar's rects reach along its measure alone: each stays inside its band across (`horizontal.rs`, `bar_ink`).
    if horizontal {
        let at = |value: f64| pixel(y, value, 0.0, size.width);
        return Ok(Some(Bounds::spanning(at(value.0), size.height / 2.0, at(value.1), size.height / 2.0).expand(*stroke)));
    }
    let at = |value: f64| pixel(y, value, size.height, 0.0);
    Ok(Some(Bounds::spanning(across.0, at(value.1), across.1, at(value.0)).expand(*stroke)))
}

/// A bar's `type: bar` layer `layer` of `plot` in facet panel `panel` on a plot of `size`, `marks` under `mark`: each segment centered on its
/// band at the band share the layer's own bar mark gives it (uncapped), spanning its pile from `y0` to `y1` with both
/// ends kept on the plot (a ranged layer's span, from its start to its end, on the scale), rounded at the end away from zero and outlined in its own mark, knocked out as the `kind`th bar
/// layer (`paint_bar_layer`). No hover band is drawn for a layer.
fn layer_bars(plot: &Plane, (layer, kind, panel): (usize, usize, usize), (marks, mark): (&MarkLayer, &BarLayerMark), size: Size, canvas: &str, scope: &str, line_inset: Option<EdgePad>) -> Result<Knocked, Diagnostic> {
    let context = plot.context();
    let BarLayerMark { bars: style, split, clip } = mark;
    let datums = marks.panels.get(panel).ok_or_else(|| diag::err_internal(format!("no panel {panel} of bar layer {layer}")))?;
    let horizontal = plot.orient() == Orient::Horizontal;
    let y = &linear(&plot.y()[plot.y_scale(marks, panel)], "y")?.domain;
    // On a time scale a segment spans its instant or bucket by the layer's own mark (`TimeX::layer_columns`); on a numeric x it stands
    // centered on its number at the base bars' width.
    let spots = (matches!(plot.x().kind, ScaleKind::Time(_) | ScaleKind::Padded(_)) || (matches!(plot.x().kind, ScaleKind::Linear(_)) && line_inset.is_some())).then(|| Spots::of(plot, panel, marks, size.width, 0, line_inset)).transpose()?;
    // A numeric x's bar layer stands at its own mark's width over its own x spacing, not the bars'.
    let spots = match (spots, &style.numeric) {
        (Some(Spots::Numeric { domain, along, .. }), Some(own)) => Some(Spots::Numeric { domain, along, width: bar_px(&own.width, own.min_step, along, domain), law: &own.width }),
        (spots, _) => spots,
    };
    // Over a line's text x the segments stand on the unpadded band its points are placed at.
    let point_step = match &plot.x().kind {
        ScaleKind::Point { domain, as_band: true, .. } => Some(size.width / domain.keys().len() as f64),
        _ => None,
    };
    let band = if spots.is_none() && point_step.is_none() { Some(band_of(plot, panel, if horizontal { size.height } else { size.width })?.0) } else { None };
    // A ranged layer's rects keep their ends where the scale puts them (`ranged_extent`); a pile's stay on the plot, which a
    // horizontal layer's do not clamp at all.
    let at = |value: f64| {
        if horizontal {
            return pixel(y, value, 0.0, size.width);
        }
        // Over a line a torn range stands the segments on the line's padded scale (`tear::down`), as its marks are.
        let top = tear::down(tear::LineTear::on(plot, plot.y_scale(marks, panel)).as_ref(), y, value, size.height);
        // Over a line or a number x a clipped segment keeps its end past the plot (`ceiling` is infinite when clipped); over bars it stops at the plot.
        if style.ranged || (*clip && (line_inset.is_some() || matches!(plot.x().kind, ScaleKind::Padded(_)))) { top } else { top.min(size.height) }
    };
    let mut painted = Vec::new();
    for datum in datums {
        let drawn = &plot.series()[datum.series];
        let (from, to) = (at(datum.y0), at(datum.y1));
        let (left, width) = match (&spots, &band, point_step, &datum.x) {
            (Some(spots), ..) => spots.extent(context, datum)?,
            (None, Some(band), _, Pos::Band(slot)) => {
                let width = (band.bandwidth * style.band_width).min(band.bandwidth);
                (band.position(*slot) + (band.bandwidth - width) / 2.0, width)
            }
            (None, None, Some(step), Pos::Band(_)) => {
                let width = (step * style.band_width).min(step);
                (x_at(context, plot.x(), &datum.x, 0.0, 0.0, size.width)? - width / 2.0, width)
            }
            (None, _, _, other) => return Err(diag::err_internal(format!("a bar layer's segment at x {:?}", other))),
        };
        // A ranged segment rounds both ends when it rises and only its lower end when it falls (`Rounded`).
        let (far, rect) = match (horizontal, style.ranged, datum.y1 >= datum.y0, datum.y1 >= 0.0) {
            (false, true, true, _) => (Far::Both { horizontal: false }, (left, from.min(to), width, (to - from).abs())),
            (false, true, false, _) | (false, false, _, false) => (Far::Bottom, (left, from.min(to), width, (to - from).abs())),
            (false, false, _, true) => (Far::Top, (left, from.min(to), width, (to - from).abs())),
            (true, true, true, _) => (Far::Both { horizontal: true }, (from.min(to), left, (to - from).abs(), width)),
            (true, true, false, _) | (true, false, _, false) => (Far::Left, (from.min(to), left, (to - from).abs(), width)),
            (true, false, _, true) => (Far::Right, (from.min(to), left, (to - from).abs(), width)),
        };
        let role = Role::Mark { layer, series: split.then(|| drawn.display.clone()), datum: Some(datum.row.0) };
        painted.extend(bar(style, rect, (far, true), &if drawn.gray { PatternPaint::Hollow { canvas: canvas.to_string(), ink: drawn.paint.css() } } else { PatternPaint::Color(drawn.paint.css()) }, &hover_label(plot, panel, datum)?, role, datum.href.as_ref(), (false, !drawn.gray, &MarkPatch::default(), canvas), at(0.0), None)?);
    }
    Ok(knock_out(painted, canvas, &format!("ko0-layer{kind}"), scope, (0.0, 0.0, size.width, size.height)))
}

/// Moves each rephased mark's fill to its phased tile, so the opening a label's knockout leaves drops every dot whole.
fn rephase_marks(nodes: &mut [Node], patterns: &crate::pattern::PatternPlan, rephased: &[Rephase]) -> Result<(), Diagnostic> {
    for rephase in rephased {
        let phased = format!("url(#{})", patterns.phased(&rephase.from, rephase.shift)?);
        let from = format!("url(#{})", rephase.from);
        if !swap_fill(nodes, &mut Vec::new(), &rephase.mark, &from, &phased) {
            return Err(diag::err_internal(format!("a knockout moved the tile of a bar at {:?} that draws no {from}", rephase.mark)));
        }
    }
    Ok(())
}

/// Swaps `from` for `to` on each node filled with it that stands at `mark` once its `parents`' shifts apply: a bar is drawn at
/// its tile's origin and shifted back, so bars of one size share their own bounds.
fn swap_fill(nodes: &mut [Node], parents: &mut Vec<Affine>, mark: &SceneBounds, from: &str, to: &str) -> bool {
    let mut swapped = false;
    for node in nodes {
        parents.push(node.affine());
        let stands = node.bounds().map(|own| parents.iter().rev().fold(own, |b, shift| b.transformed(shift)));
        let on_mark = stands.is_some_and(|b| [b.x1, b.y1, b.x2, b.y2].iter().zip([mark.x1, mark.y1, mark.x2, mark.y2]).all(|(a, b)| (a - b).abs() < 1e-6));
        if on_mark && node.attrs.get("fill") == Some(from) {
            node.attrs = std::mem::replace(&mut node.attrs, Attrs::new()).map_values(&["fill"], |_| to.to_string());
            swapped = true;
        }
        if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
            swapped |= swap_fill(children, parents, mark, from, to);
        }
        parents.pop();
    }
    swapped
}

/// What a label stands on: where it centers, the width of its bar, the label, its bar's description and, for a
/// `color:` bar's own labels, the series color an outside label takes.
type SiteParts<'a> = (f64, f64, &'a LabelSite, Option<String>, Option<String>, Option<&'a Href>, Option<&'a MarkPatch>, (LabelOn, Option<SceneBounds>, Option<Tiling>), Option<Recede>, Option<&'a str>);

/// The text layers a bar plot paints on a plot of `size` in a cell of `cell`, each with its labels' sites. A
/// genuine-zero layer draws only where some bar is too short to see on a plot of `MIN_PLOT_SHARE` of the cell
/// ([`zero_layer_drawn`]).
fn label_layers<'a>(plot: &'a Plane, panel: usize, datums: &'a [Datum], spots: &Spots, (style, of): (&'a BarStyle, &'a [BarLabels]), size: Size, cell: Size, at: &dyn Fn(f64) -> f64, paints: &[PatternPaint], decors: &HashMap<usize, (LabelOn, SceneBounds, Option<Tiling>)>, recede: &dyn Fn(&Datum) -> Option<Recede>) -> Result<Vec<(&'a BarLabels, Vec<SiteParts<'a>>)>, Diagnostic> {
    let context = plot.context();
    let horizontal = plot.orient() == Orient::Horizontal;
    let by_row: HashMap<usize, &Datum> = datums.iter().map(|datum| (datum.row.0, datum)).collect();
    let mut layers = Vec::new();
    for layer in of {
        // A facet panel labels its own bars: a layer is decided over the sites of the panel's rows.
        let own: Vec<&LabelSite> = layer.sites.iter().filter(|site| by_row.contains_key(&site.row.0)).collect();
        if layer.kind == LabelKind::Zero {
            let full = if horizontal { cell.width } else { cell.height };
            let px = |value: f64| at(value) * full / if horizontal { size.width } else { size.height };
            let range = if horizontal { (0.0, full) } else { (full, 0.0) };
            if !zero_layer_drawn(own.iter().map(|site| site.value), &px, range) {
                continue;
            }
        }
        let mut sites = Vec::with_capacity(own.len());
        for label in own {
            let datum = by_row.get(&label.row.0).ok_or_else(|| diag::err_internal("a value label's row has no bar"))?;
            let series = &plot.series()[datum.series];
            // A value reads the neutral ink unless its series' is asked for; a stack's segments and totals always read neutral.
            let own_series = layer.kind != LabelKind::Total && !layer.stacked && layer.series_ink;
            // A total's label takes the matched rules of the bar it is keyed on (the pile's last segment), as any other does.
            let patch = style.patches.get(&label.row.0);
            // The text mark inherits the patched fill where it inherits the series color.
            let series_fill = own_series.then(|| patch.and_then(|patch| patch.color.clone()).unwrap_or_else(|| paints[datum.series].color().to_string()));
            let (center, bar_width) = spots.center(context, datum)?;
            let aria = match &label.aria {
                LabelAria::Bar => Some(hover_label(plot, panel, datum)?),
                LabelAria::Own(aria) => Some(aria.clone()),
                LabelAria::Bare => None,
            };
            let name = (plot.series().len() > 1).then_some(series.display.as_str());
            sites.push((center, bar_width, label, aria, series_fill, datum.href.as_ref(), patch, decors.get(&label.row.0).map_or((LabelOn::Color, None, None), |(on, rect, tiling)| (on.clone(), Some(*rect), tiling.clone())), recede(datum), name));
        }
        layers.push((layer, sites));
    }
    Ok(layers)
}

/// The x-ray's segment values over a bar plot: those that show with the chart, and on a hover page the hovered column's and a
/// stack's hovered totals, hidden until it shows them. A value above a `torn` bar's break prints on its cap, as any value label's.
fn xray_labels(plot: &Plane, panel: usize, datums: &[Datum], spots: &Spots, (style, on_hover, resting, resting_totals): (&BarStyle, bool, &[bind::bound::RowRef], &[bind::bound::RowRef]), (size, cell): (Size, Size), at: &dyn Fn(f64) -> f64, (paints, decors): (&[PatternPaint], &HashMap<usize, (LabelOn, SceneBounds, Option<Tiling>)>), (horizontal, layer_at, torn): (bool, usize, Option<&Torn>), (canvas, under, strikes): (&str, &[DataMark], &[crate::plot::placement::Obstacle]), (marks, rephased, patterns): (&mut Vec<Node>, &mut Vec<crate::plot::bar_labels::Rephase>, &crate::pattern::PatternPlan), book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
    let mut labels = Vec::new();
    // A value's knockout moves its bar's tile through the bars' one phase record, so its dot covers sit on the dots drawn.
    let mut print = |layer: &BarLabels, sites: &[Site]| -> Result<Vec<Node>, Diagnostic> {
        let earlier = rephased.len();
        let (nodes, _, _) = value_labels(layer, horizontal, sites, at, size, torn, layer_at, (canvas, under, strikes), &mut Seats::of(under, strikes), rephased, book, style.link_open)?;
        rephase_marks(marks, patterns, &rephased[earlier..])?;
        Ok(nodes)
    };
    let shown = match style.xray_shown.as_deref() {
        Some(layer) => label_layers(plot, panel, datums, spots, (style, std::slice::from_ref(layer)), size, cell, at, paints, decors, &|datum| selection_recede(plot, datum))?,
        None => Vec::new(),
    };
    // Without a hover page they are all there is.
    if !on_hover {
        for (layer, parts) in &shown {
            labels.push(crate::plot::xray::values(print(layer, &sites_of(parts))?, false));
        }
        return Ok(labels);
    }
    let shown: Vec<(&BarLabels, Vec<Site>)> = shown.iter().map(|(layer, parts)| (*layer, sites_of(parts))).collect();
    let Some(values) = style.xray_values.as_deref() else { return Ok(labels) };
    for (layer, parts) in label_layers(plot, panel, datums, spots, (style, std::slice::from_ref(values)), size, cell, at, paints, decors, &|datum| selection_recede(plot, datum))? {
        let sites = sites_of(&parts);
        // One series: a value that rests reads there, and each other one waits for its own bar, so none gives way to
        // another. A page that shows no value on hover (and a static render) holds only the resting ones.
        if !layer.stacked {
            if on_hover {
                let mut own = Vec::new();
                for site in sites.iter().filter(|site| !resting.contains(&site.label.row)) {
                    own.extend(print(layer, std::slice::from_ref(site))?);
                }
                labels.push(crate::plot::xray::segment_values(crate::plot::xray::per_column(own).collect()));
            }
            continue;
        }
        if shown.is_empty() {
            labels.push(crate::plot::xray::segment_values(crate::plot::xray::per_column(print(layer, &sites)?).collect()));
            continue;
        }
        let mut nodes = Vec::new();
        for site in &sites {
            nodes.extend(crate::plot::xray::per_column(print(layer, std::slice::from_ref(site))?));
            for (layer, sites) in &shown {
                for site in sites.iter().filter(|own| own.label.row == site.label.row) {
                    nodes.push(crate::plot::xray::kept(print(layer, std::slice::from_ref(site))?));
                }
            }
        }
        labels.push(crate::plot::xray::segment_values(nodes));
    }
    // Hovered, a stack's column total that doesn't rest stands over it, hidden until the page shows it.
    for (layer, parts) in label_layers(plot, panel, datums, spots, (style, style.xray_totals.as_deref().unwrap_or_default()), size, cell, at, paints, decors, &|datum| selection_recede(plot, datum))? {
        let mut sites = sites_of(&parts);
        sites.retain(|site| !resting_totals.contains(&site.label.row));
        if !sites.is_empty() {
            labels.push(crate::plot::xray::hovered(print(layer, &sites)?));
        }
    }
    Ok(labels)
}

fn sites_of<'a>(parts: &'a [SiteParts<'a>]) -> Vec<Site<'a>> {
    parts.iter().map(|(center, bar_width, label, aria, series_fill, href, patch, (on, rect, tiling), recede, series)| Site { center: *center, bar_width: *bar_width, label, aria: aria.as_deref(), series_fill: series_fill.as_deref(), href: *href, recede: *recede, patch: *patch, on, rect: *rect, tiling: tiling.as_ref(), series: *series }).collect()
}

/// For each label layer of a bar plot on a plot of `size` in a cell of `cell`, whether its labels crowd in any panel: small
/// multiples are read together, so one rule thins them all.
fn crowded_layers(plot: &Plane, size: Size, cell: Size, book: &FontBook) -> Result<Vec<bool>, Diagnostic> {
    let (Some(style), [marks, ..]) = (&plot.mark_style().bars, plot.layers()) else { return Ok(Vec::new()) };
    let Mark::Bars = &marks.mark else { return Ok(Vec::new()) };
    let horizontal = plot.orient() == Orient::Horizontal;
    let plain = crate::plot::patterns::series_paints(&crate::pattern::PatternPlan::default(), plot)?;
    let mut crowded: Vec<bool> = Vec::new();
    for (panel, datums) in marks.panels.iter().enumerate() {
        let y = &linear(&plot.y()[plot.y_scale(marks, panel)], "y")?.domain;
        let spots = Spots::of(plot, panel, marks, if horizontal { size.height } else { size.width }, 0, None)?;
        let at = |value: f64| if horizontal { pixel(y, value, 0.0, size.width) } else { pixel(y, value, size.height, 0.0) };
        let torn = torn_of(plot, y, size, cell);
        for (index, (layer, parts)) in label_layers(plot, panel, datums, &spots, (style, &style.labels), size, cell, &at, &plain, &HashMap::new(), &|_| None)?.into_iter().enumerate() {
            let here = crowds(layer, horizontal, &sites_of(&parts), &at, size, torn.as_ref().map(|(law, _)| law), book)?;
            match crowded.get_mut(index) {
                Some(any) => *any |= here,
                None => crowded.push(here),
            }
        }
    }
    Ok(crowded)
}

/// The labels of a bar plot placed on a plot of `size` in a cell of `cell`, each as its category's band and its ink,
/// which the plan's fit grows the plot's margins by ([`label_reach`]) and the category labels clear; none on a plot with
/// no labels.
pub fn value_label_inks(plot: &Plane, panel: usize, size: Size, cell: Size, book: &FontBook) -> Result<Vec<(Option<usize>, SceneBounds)>, Diagnostic> {
    let (Some(style), [marks, ..]) = (&plot.mark_style().bars, plot.layers()) else { return Ok(Vec::new()) };
    let (Mark::Bars, Some(datums)) = (&marks.mark, marks.panels.get(panel)) else { return Ok(Vec::new()) };
    let value_axis = linear(&plot.y()[plot.y_scale(marks, panel)], "y")?;
    let y = &value_axis.domain;
    let horizontal = plot.orient() == Orient::Horizontal;
    // The fit measures the labels as `bars` draws them: each run repainted beside the axis it will stand by.
    let repainted = crate::plot::bar_labels::with_runs(plot.context(), style, value_axis, if horizontal { size.width } else { size.height }, if horizontal { d3rs::ticks::HORIZONTAL } else { d3rs::ticks::VERTICAL })?;
    let style = repainted.as_ref().unwrap_or(style);
    let spots = Spots::of(plot, panel, marks, if horizontal { size.height } else { size.width }, 0, None)?;
    let at = |value: f64| if horizontal { pixel(y, value, 0.0, size.width) } else { pixel(y, value, size.height, 0.0) };
    let torn = torn_of(plot, y, size, cell);
    let by_row: HashMap<usize, &Datum> = datums.iter().map(|datum| (datum.row.0, datum)).collect();
    let mut inks = Vec::new();
    // A label's ink never reads its bar's paint, so the bars' plain hues stand in for their tiles.
    let plain = crate::plot::patterns::series_paints(&crate::pattern::PatternPlan::default(), plot)?;
    let crowded = crowded_layers(plot, size, cell, book)?;
    for (index, (layer, parts)) in label_layers(plot, panel, datums, &spots, (style, &style.labels), size, cell, &at, &plain, &HashMap::new(), &|_| None)?.into_iter().enumerate() {
        let (layer, sites) = thinned(layer, horizontal, sites_of(&parts), &at, size, torn.as_ref().map(|(law, _)| law), book, crowded.get(index).copied().ok_or_else(|| diag::err_internal("a bar label layer counted in no panel"))?)?;
        for label in place(&layer, horizontal, &sites, &at, size, torn.as_ref().map(|(law, _)| law), book)? {
            let Some(ink) = label.ink else { continue };
            // Only a horizontal bar's category clearance reads the band; a bar standing at its number has none.
            inks.push((match by_row[&label.site.label.row.0].x { Pos::Band(slot) => Some(slot), _ => None }, ink));
        }
    }
    // A 100% stack's columns reach the plot's top, so its hovered total has its seat there at rest: nothing moves on hover.
    if !horizontal {
        for (layer, parts) in label_layers(plot, panel, datums, &spots, (style, style.xray_totals.as_deref().unwrap_or_default()), size, cell, &at, &plain, &HashMap::new(), &|_| None)? {
            inks.extend(place(layer, horizontal, &sites_of(&parts), &at, size, torn.as_ref().map(|(law, _)| law), book)?.into_iter().filter_map(|label| Some((None, label.ink?))));
        }
    }
    Ok(inks)
}

/// A drawn bar's hover target: its column's left edge and width, which way its value points, whether its band
/// extends, and the hover text.
struct Hover {
    left: f64,
    width: f64,
    negative: bool,
    short: bool,
    label: String,
    href: Option<Href>,
}

/// Whether some drawn value is under `HOVER_BAND_TRIGGER_FRACTION` of the largest magnitude, which
/// is when the hover band layer is declared.
fn hover_fires(datums: &[Datum]) -> bool {
    let magnitudes = || datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1.abs());
    let largest = magnitudes().fold(0.0_f64, f64::max);
    largest > 0.0 && magnitudes().any(|value| value < largest * HOVER_BAND_TRIGGER_FRACTION)
}

/// The invisible hit-target layer of the hover band: one `opacity: 0` rectangle
/// per drawn bar, anchored on the zero baseline, which reaches `HOVER_BAND_EXTEND_FRACTION` of the
/// plot's `extent` along the measure axis toward the value's sign (up, or right) where the bar is `short`: a plain bar under `HOVER_BAND_TRIGGER_FRACTION`
/// of the plot, a stack's carrier row of a near-zero pile. The caller declares the layer only where `hover_fires`
/// holds; it is drawn after the bars, outside their knockout. A linked bar's target sits in the bar's own `<a>`.
fn hover_band(hovers: &[Hover], extent: f64, baseline: f64, vertical: bool, link_open: board_model::primitives::LinkOpen) -> Result<Node, Diagnostic> {
    let paths = hovers
        .iter()
        .map(|hover| {
            let sign = if hover.negative { -1.0 } else { 1.0 };
            let reach = match (hover.short, vertical) {
                (false, _) => 0.0,
                (true, true) => -sign * extent * HOVER_BAND_EXTEND_FRACTION,
                (true, false) => sign * extent * HOVER_BAND_EXTEND_FRACTION,
            };
            let (from, len) = (baseline.min(baseline + reach), reach.abs());
            let (x, y, w, h) = if vertical { (hover.left, from, hover.width, len) } else { (from, hover.left, len, hover.width) };
            let d = PathData::new().move_to(x, y).line_to(x + w, y).line_to(x + w, y + h).line_to(x, y + h).close();
            let label = aria_attrs(Some(&hover.label), ItemRole::Bar).map_err(diag::err_internal)?;
            Ok(linked(hover.href.as_ref(), link_open, Node::path(Role::Chrome, d, Attrs::new().set("fill", HOVER_FILL).num("opacity", 0.0).extend(label))))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    mark_group("rect", "hover_band_marks", paths).map_err(diag::err_internal)
}

/// A horizontal bar's hover layer under names set above its bars: each category's row, `NAME_ABOVE_ROW_PX` tall and as wide as the plot,
/// ending where its bar does.
fn hover_rows(hovers: &[&Hover], width: f64, link_open: board_model::primitives::LinkOpen) -> Result<Node, Diagnostic> {
    let height = bind::plot::bar_width::NAME_ABOVE_ROW_PX;
    let paths = hovers
        .iter()
        .map(|hover| {
            let y = hover.left + hover.width - height;
            let d = PathData::new().move_to(0.0, y).line_to(width, y).line_to(width, y + height).line_to(0.0, y + height).close();
            let label = aria_attrs(Some(&hover.label), ItemRole::Bar).map_err(diag::err_internal)?;
            Ok(linked(hover.href.as_ref(), link_open, Node::path(Role::Chrome, d, Attrs::new().set("fill", HOVER_FILL).num("opacity", 0.0).extend(label))))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    mark_group("rect", "hover_band_marks", paths).map_err(diag::err_internal)
}

/// The band `panel`'s bars and the line layers over them stand on, in a plot `width` wide, and the bar mark.
pub fn band_of(plot: &Plane, panel: usize, width: f64) -> Result<(Band, &BarStyle), Diagnostic> {
    // A line or area over a band x stands on the first bar layer's band: its own bars carry the padding.
    let own = plot.layers().iter().find_map(|layer| match &layer.mark {
        Mark::BarLayer(mark) => Some(&mark.bars),
        _ => None,
    });
    let Some(style) = plot.mark_style().bars.as_ref().or(own) else {
        return Err(diag::err_internal("a bar layer on a plot with no bar mark"));
    };
    let count = match &plot.x_scale(panel).kind {
        bind::bound::ScaleKind::Band(domain) | bind::bound::ScaleKind::Plateau { domain, .. } => domain.keys().len(),
        _ => return Err(diag::err_internal("bars on a scale that is not a band")),
    };
    Ok((Band::new(count, [0.0, width], style.padding_inner, style.padding_outer, 0.5, false), style))
}

/// How far the base bars' rects reach past a plot of `size` whose value domain is authored or whose bars are outlined: the fit
/// unions the bars' value extent, from zero to the tallest pile and grown by the outline's full width, in either case
/// (`vertical.rs`, `drawn_ends`), so a floor above zero leaves the columns hanging past the plot's bottom edge.
pub fn authored_reach(plot: &Plane, size: Size) -> Result<Insets, Diagnostic> {
    let (Some(style), Some(base)) = (&plot.mark_style().bars, plot.layers().first().filter(|layer| layer.mark == Mark::Bars)) else { return Ok(Insets::ZERO) };
    let [datums] = base.panels.as_slice() else { return Ok(Insets::ZERO) };
    let domain = &linear(&plot.y()[base.y_scale], "y")?.domain;
    let stroke = style.outline.as_ref().map_or(0.0, |(_, width)| *width);
    // A torn bar's cap band stands past the plot's top, which `torn_top` clears.
    if plot.orient() == Orient::Horizontal || style.torn.is_some() || (domain.authored.is_none() && stroke <= 0.0) {
        return Ok(Insets::ZERO);
    }
    // A numeric x's columns (`continuous.rs`) stand from the zero clamped into the domain.
    let numeric = matches!(plot.x().kind, ScaleKind::Linear(_) | ScaleKind::Padded(_));
    let base = |value: f64| if numeric { floor_anchor(domain, value) } else { value };
    // A cut bar leaves the fit: it adds no ink above the plot (`vertical.rs`, `off_chart_max`).
    let cut = |datum: &Datum| style.off_chart.as_ref().is_some_and(|off| datum.y1 > off.max);
    // A ranged bar's rect spans its own two ends; a plain bar's stands on zero.
    let seed = if style.ranged { (f64::INFINITY, f64::NEG_INFINITY) } else { (base(0.0), base(0.0)) };
    let (low, high) = datums.iter().filter(|datum| datum.defined).fold(seed, |(low, high), datum| (low.min(base(datum.y0)).min(datum.y1), high.max(base(datum.y0)).max(if cut(datum) { f64::NEG_INFINITY } else { datum.y1 })));
    if low > high {
        return Ok(Insets::ZERO);
    }
    let at = |value: f64| pixel(domain, value, size.height, 0.0);
    Ok(Insets { top: (stroke - at(high)).max(0.0), bottom: (at(low) + stroke - size.height).max(0.0), ..Insets::ZERO })
}

/// How far the bars' outline reaches above a plot of `size`: a bar standing on the domain's top has its
/// outline's full width past it (`boundStroke`), which a top legend clears (`base_bars_top`) only for rounded bars; a torn
/// chart's cap band stands there too.
pub fn top_reach(plot: &Plane, size: Size, cell: Size) -> Result<f64, Diagnostic> {
    // A horizontal bar's value runs along the plot's width: its ends never stand on the top edge.
    if plot.orient() == Orient::Horizontal {
        return Ok(0.0);
    }
    // Each bar mark that is rounded and outlined: the bars', and each bar layer's own (`layer_bars_top`).
    let marks = plot.layers().iter().filter_map(|layer| match (&layer.mark, &plot.mark_style().bars) {
        // A ranged bar's rect spans its own two ends: the fit counts that extent (`authored_reach`), and the legend clears none of it.
        (Mark::Bars, Some(style)) if !style.ranged => Some((layer, style)),
        (Mark::BarLayer(mark), _) => Some((layer, &mark.bars)),
        _ => None,
    });
    let mut reach = 0.0_f64;
    for (layer, style) in marks {
        let Some((_, stroke)) = style.outline.as_ref().filter(|_| style.radius > 0.0) else { continue };
        for (panel, datums) in layer.panels.iter().enumerate() {
            let y = &linear(&plot.y()[plot.y_scale(layer, panel)], "y")?.domain;
            // A torn bar ends at its break.
            let end = |datum: &Datum| style.torn.as_ref().map_or(datum.y1.max(datum.y0), |torn| datum.y1.max(datum.y0).min(torn.break_value));
            let top = datums.iter().filter(|datum| datum.defined && !style.off_chart.as_ref().is_some_and(|off| datum.y1 > off.max)).map(|datum| pixel(y, end(datum), size.height, 0.0)).fold(f64::INFINITY, f64::min);
            // A ranged bar layer's top stops at its domain's (`layer_bars_top`: the scale's `value_max`), however far its own end goes past it.
            let top = if style.ranged { top.max(0.0) } else { top };
            reach = reach.max(stroke - top);
        }
    }
    Ok(reach.max(torn_top(plot, cell)))
}

/// Where a numeric x's columns stand for a base at zero: Vega-Lite anchors them at the zero rule only when the domain, as
/// authored, holds zero; an authored pair without it, and any domain whose zero is off the plot, hang them from the
/// plot's near edge (`continuous.rs`: `zero_ref`, `rule_at`).
fn floor_anchor(y: &ValueDomain, value: f64) -> f64 {
    if value != 0.0 {
        return value;
    }
    let (start, stop) = direction(y);
    // The authored pair is read in the author's order, so a descending one never holds zero and takes the scale's start.
    match y.authored {
        Some(authored) if authored.reversed || !(start.min(stop) <= 0.0 && 0.0 <= start.max(stop)) => start,
        _ => 0.0_f64.clamp(start.min(stop), start.max(stop)),
    }
}

/// Whether the base bars hang past the plot, which the fit measures with its three bounded passes, not at a fixed
/// point: a vertical bar's columns stand on a zero the value scale leaves below the plot, a horizontal bar's reach beyond an
/// authored domain's end.
pub fn hangs_past(plot: &Plane) -> Result<bool, Diagnostic> {
    let Some(style) = &plot.mark_style().bars else { return Ok(false) };
    for layer in plot.layers().iter().filter(|layer| layer.mark == Mark::Bars && !style.ranged) {
        let y = &linear(&plot.y()[plot.y_scale(layer, 0)], "y")?.domain;
        let drawn = layer.panels[0].iter().filter(|datum| datum.defined);
        let past = match plot.orient() {
            // Only a band or time x's columns hang (`vertical.rs`); a numeric x is a continuous panel whose columns stand on the plot.
            Orient::Vertical => fraction(y, 0.0) < 0.0 && !matches!(plot.x().kind, ScaleKind::Linear(_) | ScaleKind::Padded(_)),
            Orient::Horizontal => y.authored.is_some() && style.torn.is_none() && drawn.clone().any(|datum| fraction(y, datum.y1.max(datum.y0)) > 1.0),
        };
        if past && layer.panels[0].iter().any(|datum| datum.defined) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How far the base columns of a vertical bar hang below a plot of `size`: they stand on zero, which a floor above it
/// leaves past the plot, unclipped, and the fit shrinks the plot to hold them with their outline (`vertical.rs`: the
/// base's own columns).
pub fn bottom_reach(plot: &Plane, size: Size) -> Result<f64, Diagnostic> {
    let (Orient::Vertical, Some(style)) = (plot.orient(), &plot.mark_style().bars) else { return Ok(0.0) };
    if matches!(plot.x().kind, ScaleKind::Linear(_) | ScaleKind::Padded(_)) {
        return Ok(0.0);
    }
    let mut reach = 0.0_f64;
    for layer in plot.layers().iter().filter(|layer| layer.mark == Mark::Bars && !style.ranged) {
        let y = &linear(&plot.y()[plot.y_scale(layer, 0)], "y")?.domain;
        if layer.panels[0].iter().any(|datum| datum.defined) {
            let stroke = style.outline.as_ref().map_or(0.0, |(_, stroke)| *stroke);
            reach = reach.max(pixel(y, 0.0, size.height, 0.0) + stroke - size.height);
        }
    }
    Ok(reach)
}

/// How far the bars' outlines reach left and right of a plot of `size`: a horizontal bar standing on the domain's end has the
/// outline's full width past it, and a vertical band that fills its slot has it past each outer column (`boundStroke`;
/// `horizontal.rs`, `vertical.rs`, `bar_ink`), which a side legend clears.
pub fn across_reach(plot: &Plane, size: Size) -> Result<(f64, f64), Diagnostic> {
    let mut reach = (0.0_f64, 0.0_f64);
    for layer in plot.layers().iter().filter(|layer| layer.mark == Mark::Bars) {
        // A single plot's one panel; a facet's cells size their own ink.
        for (panel, datums) in layer.panels.iter().enumerate().take(1) {
            if let Some(rects) = ink(plot, layer, panel, datums, size)? {
                // A horizontal bar's rects reach along its measure alone, so only its right end can pass the plot: a ranged bar's start
                // can pass its left too.
                let ranged = plot.mark_style().bars.as_ref().is_some_and(|style| style.ranged);
                let left = if plot.orient() == Orient::Horizontal && !ranged { 0.0 } else { -rects.x1 };
                reach = (reach.0.max(left), reach.1.max(rects.x2 - size.width));
            }
        }
    }
    // A horizontal bar layer outside the plot's clip reaches wherever its ends do, in the fit's `xBounds` (`horizontal.rs`).
    if plot.orient() == Orient::Horizontal {
        for layer in plot.layers() {
            let Mark::BarLayer(mark) = &layer.mark else { continue };
            if mark.clip {
                continue;
            }
            let bars = &mark.bars;
            let y = &linear(&plot.y()[plot.y_scale(layer, 0)], "y")?.domain;
            let stroke = bars.outline.as_ref().map_or(0.0, |(_, stroke)| *stroke);
            for datum in layer.panels[0].iter().filter(|datum| datum.defined) {
                let at = |value: f64| pixel(y, value, 0.0, size.width);
                let (near, far) = (at(datum.y0.min(datum.y1)) - stroke, at(datum.y0.max(datum.y1)) + stroke);
                reach = (reach.0.max(-near), reach.1.max(far - size.width));
            }
        }
    }
    Ok(reach)
}

/// A datum's hover text: its category's header, then the tooltip's rows.
pub fn hover_label(plot: &Plane, panel: usize, datum: &Datum) -> Result<String, Diagnostic> {
    if bind_heads(plot, panel, datum) {
        return Ok(datum.tooltip.text());
    }
    let Pos::Band(slot) = datum.x else {
        return Err(diag::err_internal(format!("a hover over bars at x {:?}", datum.x)));
    };
    Ok(format!("{ROLE_HEADER}{}; {}", plot_text(plot, panel, slot)?, datum.tooltip.text()))
}

/// Whether the bind heads a bar's hover itself. A dated band's bind heads each hover with its date: the band's own text is an ISO
/// bucket start. So does a point scale of dates', whose text is the axis label, and a time scale's, and a linear x's hover names
/// its x among its rows. A band whose bind heads the hover with the date its text reads as (a horizontal bar's) names no second
/// header.
fn bind_heads(plot: &Plane, panel: usize, datum: &Datum) -> bool {
    plot.mark_style().bars.as_ref().is_some_and(|bars| bars.point.is_some())
        || matches!(&plot.x_scale(panel).kind, bind::bound::ScaleKind::Band(domain) if domain.grain().is_some())
        || matches!(&plot.x_scale(panel).kind, ScaleKind::Time(_) | ScaleKind::Linear(_) | ScaleKind::Padded(_) | ScaleKind::Point { .. })
        || datum.tooltip.heads.first().is_some_and(|head| head.marker == ROLE_HEADER)
}

fn plot_text(plot: &Plane, panel: usize, slot: usize) -> Result<&str, Diagnostic> {
    match &plot.x_scale(panel).kind {
        bind::bound::ScaleKind::Band(domain) => domain.text().get(slot).map(String::as_str).ok_or_else(|| diag::err_internal("a bar's band is in its domain")),
        _ => Err(diag::err_internal("bars on a scale that is not a band")),
    }
}

/// A plain bar layer's value labels on a plot of `size`, placed as the base's are over the bars and the layers painted before it
/// (`paint_layer_labels`, whose label group is always named for layer 0): each layer's own text sites at its own scale, `after` the marks already painted and its own `nodes`.
fn layer_bar_labels(plot: &Plane, (index, panel): (usize, usize), (over, mark): (&MarkLayer, &BarLayerMark), size: Size, (canvas, painted, nodes, ahead): (&str, &[Node], &[Node], &Seats), (book, chart_id): (&FontBook, &str), line_inset: Option<EdgePad>) -> Result<(Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let y = &linear(&plot.y()[plot.y_scale(over, panel)], "y")?.domain;
    let horizontal = plot.orient() == Orient::Horizontal;
    // A layer's label stands at the center of its band whatever columns the base's series split it into, over its own mark's width.
    let spots = match Spots::of(plot, panel, over, if horizontal { size.height } else { size.width }, 0, line_inset)? {
        Spots::Band { band, .. } => Spots::Point { band, share: mark.bars.band_width },
        other => other,
    };
    let tear = tear::LineTear::on(plot, plot.y_scale(over, panel));
    let at = |value: f64| if horizontal { pixel(y, value, 0.0, size.width) } else { tear::down(tear.as_ref(), y, value, size.height) };
    let paints = crate::plot::patterns::series_paints(&crate::pattern::PatternPlan::default(), plot)?;
    let datums = over.panels.get(panel).map(Vec::as_slice).unwrap_or_default();
    let under = DataMark::plot_marks(&painted.iter().chain(nodes).cloned().collect::<Vec<_>>());
    let strikes = crate::plot::placement::strikes(&painted.iter().chain(nodes).cloned().collect::<Vec<_>>(), canvas)?;
    let mut seats = crate::plot::layer_labels::seats_over(painted, nodes, &[], ahead);
    seats.add_strokes(&strikes);
    let (mut group, mut left_out) = (Vec::new(), Vec::new());
    for (layer, sites) in label_layers(plot, panel, datums, &spots, (&mark.bars, &mark.bars.labels), size, size, &at, &paints, &HashMap::new(), &|_| None)? {
        let (nodes, out, _) = value_labels(layer, horizontal, &sites_of(&sites), &at, size, None, 0, (canvas, &under, &strikes), &mut seats, &mut Vec::new(), book, mark.bars.link_open)?;
        group.extend(nodes);
        if layer.asked {
            left_out.extend(out);
        }
    }
    let told = (!left_out.is_empty()).then(|| bind::value_labels::left_out(chart_id, &left_out).with_sink_param("layer", serde_json::Value::from(index - 1)).with_sink_param("panel", serde_json::Value::from(panel)));
    Ok((group, told.into_iter().collect()))
}

/// A bar layer's marks and its own value labels after them (`paint_layer_labels`), its undercoat added to `undercoat`: marks
/// and undercoat under the plot's clip (`clip_defined`: whether the chart's clip is defined yet) where the layer is clipped.
/// The labels are placed over `painted`, the marks already drawn, and the layer's own; over a line or scatter base
/// (`line_inset`) a clipped layer clips its labels with it, over bars they stand outside the clip. Its crowding warnings come
/// with them.
pub(crate) fn painted_bar_layer(plot: &Plane, at: (usize, usize, usize), (marks, mark): (&MarkLayer, &BarLayerMark), size: Size, (canvas, scope): (&str, &str), line_inset: Option<EdgePad>, clip_defined: &mut bool, (undercoat, painted, ahead): (&mut Vec<Node>, &[Node], &Seats), fonts: (&FontBook, &str)) -> Result<(Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let knocked = layer_bars(plot, at, (marks, mark), size, canvas, scope, line_inset)?;
    let (labels, crowded) = if mark.bars.labels.is_empty() { (Vec::new(), Vec::new()) } else { layer_bar_labels(plot, (at.0, at.2), (marks, mark), size, (canvas, painted, &knocked.marks, ahead), fonts, line_inset)? };
    if !mark.clip {
        undercoat.extend(knocked.undercoat);
        return Ok(([knocked.marks, labels].concat(), crowded));
    }
    let plot = (size.width, size.height);
    undercoat.extend(plot_clipped(scope, plot, clip_defined, knocked.undercoat));
    let nodes = if line_inset.is_some() {
        plot_clipped(scope, plot, clip_defined, [knocked.marks, labels].concat())
    } else {
        [plot_clipped(scope, plot, clip_defined, knocked.marks), labels].concat()
    };
    Ok((nodes, crowded))
}

/// The layers past the bars of facet panel `panel` on a plot of `size`, painted into the bars' own `painted` in authored order
/// (`render_vertical`'s layer loop; a facet panel's is the same over its own rows): the bar layers' undercoats ahead of the
/// bars, a clipped bar layer under the plot's clip, and, beside a layer on a scale of its own, each layer's zero rule nested
/// after its marks and the base's rules after the bars.
pub(crate) fn over_bars(plot: &Plane, panel: usize, painted: &mut Painted, ahead: &Seats, size: Size, (canvas, scope): (&str, &str), (book, chart_id): (&FontBook, &str)) -> Result<(), Diagnostic> {
    let mut undercoat = Vec::new();
    let mut bar_layers = 0;
    let mut clip_defined = false;
    let bars_end = painted.marks.len();
    // The rules paint after every label is seated. A bar's value, the base's or a bar layer's, stands on its bar's end, which
    // at zero is the rule; a line's or a point's caption keeps off them.
    let mut ruled = ahead.clone();
    ruled.add_strokes(&Rules::of_panel(plot, panel, size)?.obstacles(size));
    for (index, over) in plot.layers().iter().enumerate().skip(1) {
        painted.marks.extend(match &over.mark {
            Mark::Dots(_) => layer_dots(plot, (index, panel), size, EdgePad::default(), (book, chart_id), (canvas, &painted.marks, &ruled), Some((scope, &mut clip_defined)))?,
            Mark::BarLayer(mark) => {
                bar_layers += 1;
                // The layer's own value labels follow its marks (`paint_layer_labels`).
                let (nodes, crowded) = painted_bar_layer(plot, (index, bar_layers - 1, panel), (over, mark), size, (canvas, scope), None, &mut clip_defined, (&mut undercoat, &painted.marks, ahead), (book, chart_id))?;
                painted.diagnostics.extend(crowded);
                nodes
            }
            _ => layer_lines(plot, (index, panel), None, size, Some((scope, &mut clip_defined)), (book, chart_id), (canvas, &painted.marks, &ruled), &[])?,
        });
        if plot.y().len() > plot.layer_scales_from() {
            painted.nested_rules.extend(layer_rule(plot, index, size, painted.marks.len(), Rules::of(plot, size)?.past_rules())?);
        }
    }
    let undercoated = undercoat.len();
    painted.marks.splice(0..0, undercoat);
    if plot.y().len() > plot.layer_scales_from() {
        painted.rules_at = bars_end + undercoated;
        painted.nested_rules.iter_mut().for_each(|nested| nested.at += undercoated);
    }
    Ok(())
}

/// The center and outer radius of each canvas ring a layer dot stands in ([`crate::contract::haloed`]) among `nodes`.
fn canvas_rings(nodes: &[Node], canvas: &str) -> Vec<((f64, f64), f64)> {
    scene::drawn(nodes, |role| matches!(role, Role::Chrome))
        .into_iter()
        .filter(|drawn| matches!(drawn.node.shape, scene::Shape::Path(_)) && drawn.paint("fill") == Some(canvas) && drawn.paint("stroke") == Some(canvas) && drawn.node.attrs.get("pointer-events") == Some("none"))
        .filter_map(|drawn| {
            let b = drawn.bounds;
            Some((((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0), (b.x2 - b.x1) / 2.0 + drawn.paint_num("stroke-width")? / 2.0))
        })
        .collect()
}
