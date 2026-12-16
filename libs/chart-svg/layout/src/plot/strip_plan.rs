//! A support strip over one categorical bar plot or one single-series line on a text x: the
//! composed arm
//! for the shapes the engine draws. The strip floats above the plot, or stands below its category labels, in its own `autosize: pad` margins
//! ([`crate::plot::pad`]), one column per band at the band's center, or per point of a line. Every shape it does not
//! model is refused by name.

use bind::context::Context;
use crate::geom::{Insets, EdgePad, Rect, Size};
use crate::plot::pad::{pad, Reach};
use crate::plot::support_table::{sub_band_center_offsets, sub_band_step, label_gap_growth, support_table_title_offset_correction};
use crate::title::ChartTitle;
use std::cell::RefCell;
use crate::plot::bars::band_of;
use crate::chrome::divider::{Divider, GappedDivider};
use crate::chrome::font::Font;
use crate::plot::bar_labels::weight_value;
use board_model::primitives::DividerStyle;
use board_model::style::font::{FontSlant, FontStyle};
use board_model::style::table::{SupportTablePosition, SupportTableStyle as SupportStyle};
use model_core::Engine;
use crate::plot::support_table::{LabelStyle, RowPadding, RowStyle, clear_left_stubs, clear_right_stubs, band_columns, axis_offset, composed_ink, composed_left_bound, composed_left_overhang, composed_rows_nodes, fit_strip, strip_height, strip_rows, thinned_strip, warn_cell_overflow, CellAria, Column, ComposedRow, SupportTableStyle};
use crate::vega_bounds::Bounds;
use bind::bound::{Mark, Orient, Plane, Pos, ScaleKind};
use crate::plot::points::x_at;
use bind::support_table::SupportStrip;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use crate::contract::link;
use scene::{Attrs, Node};
use std::collections::HashMap;

/// The category axis a strip below the plot clears: what `axis_offset` reads of it.
pub(crate) struct XAxisInk {
    pub(crate) label_padding: f64,
    pub(crate) label_size: f64,
    /// The axis title's padding and size, when one shows.
    pub(crate) title: Option<(f64, f64)>,
}

pub(crate) struct StripPlan<'a> {
    plane: &'a Plane,
    strip: &'a SupportStrip,
    pub(crate) style: SupportTableStyle,
    /// The strip's own height, which an untitled chart's top padding holds.
    pub(crate) height: f64,
    /// The padding between the value axis and the row labels standing in its gutter.
    label_padding: f64,
    /// Whether the row labels stand past the plot's right edge: a right value axis, or the column of a line's endpoint rail.
    on_right: bool,
    /// A line's rail stands its row labels in the rail's column, past pane 0's ink (a left value axis's line only).
    in_rail_column: bool,
    /// For a strip below the plot, the gap between the plot's bottom edge and its first row before tilted labels grow
    /// it (`support_table_axis_offset`, which compile bakes).
    below: Option<f64>,
    /// The size the x axis's labels draw at.
    label_size: f64,
    /// Whether the cells crowded their columns: the chart is drawn again as authored without a
    /// strip, in the
    /// margins a padded plot keeps, so the plan holds no height, rows or ink.
    hidden: bool,
    /// The width an endpoint rail's pane and its spacing take right of the plot, which the strip's concat counts as pane ink (0 with no rail).
    rail_w: f64,
    /// The rail pane's own width, whose left edge a line's row labels in the rail's column stand at.
    rail_pane_w: f64,
    /// A rail's concat sizes the value axis's gutter once, from the strip at the uncorrected width, and every later pass clears the row labels by it.
    reserved_left: std::cell::Cell<Option<f64>>,
    /// The link each category's first datum carries, by `(category, "")`: what a plain entry's cell reads. `None` on a
    /// chart whose marks do not link.
    links: Option<HashMap<(String, String), String>>,
}

/// `style` as layout's strip reads it, over the inks and position bind baked.
pub(crate) fn style_of(style: &SupportStyle) -> Result<SupportTableStyle, Diagnostic> {
    let font = |font: &FontStyle| -> Result<Font, Diagnostic> {
        let weight = weight_value(&font.weight)?;
        Ok(Font {
            family: Some(font.family.as_ref().to_string()),
            features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(),
            color: Some(font.color.as_ref().to_string()),
            size: Some(font.size),
            weight: Some(weight),
            line_height: Some(font.line_height),
            case: None,
            style: Some(if font.style == FontSlant::Normal { "normal" } else { "italic" }.to_string()),
            tabular_figures: false,
        })
    };
    let divider = |divider: &DividerStyle| Divider { visible: divider.visible, color: divider.color.as_ref().to_string(), width: divider.width, dasharray: divider.dasharray.as_ref().map(|dash| dash.as_str().to_string()) };
    let position = match &style.position {
        Engine::Value(SupportTablePosition::Top) => "top",
        Engine::Value(SupportTablePosition::Bottom) => "bottom",
        Engine::Value(SupportTablePosition::Left | SupportTablePosition::Right) => "side",
        Engine::Rule(_) => return Err(diag::err_internal("bind resolves a strip's position")),
    };
    Ok(SupportTableStyle {
        font: font(&style.font)?,
        ribbon_color: style.ribbon_color.as_ref().to_string(),
        divider: GappedDivider { line: divider(&style.divider.divider), gap: style.divider.gap.get() },
        row: RowStyle { padding: RowPadding { vertical: style.row.padding.vertical, horizontal: style.row.padding.horizontal }, divider: divider(&style.row.divider) },
        label: LabelStyle { font: font(&style.label.font)? },
        padding_top: style.padding_top,
        padding_bottom: style.padding_bottom,
        label_max_lines: f64::from(style.label_max_lines),
        position: position.to_string(),
    })
}

/// `first_datum_links`: the link of the first row at each category, when the chart's marks link. Datums stand in row order,
/// one per row; the x of a band or point datum is its slot in the domain, a time datum's the text whose instant it is, as production keys links by the row's text.
pub(crate) fn first_datum_links(plane: &Plane, domain: &[String]) -> Result<Option<HashMap<(String, String), String>>, Diagnostic> {
    let mut links = HashMap::new();
    let mut datums: Vec<_> = plane.layers().iter().flat_map(|layer| layer.panels.iter().flatten()).collect();
    datums.sort_by_key(|datum| datum.row.0);
    for datum in datums {
        let (category, href) = match (&datum.x, &datum.href, &plane.x().kind) {
            (_, None, _) => continue,
            (Pos::Band(slot), Some(href), _) => (domain[*slot].clone(), href),
            (Pos::Time(instant), Some(href), ScaleKind::Time(time)) => match domain.iter().find(|text| time.axis.get(text.as_str()).is_some_and(|at| at.at == instant.at)) {
                Some(text) => (text.clone(), href),
                None => return Err(diag::err_internal(format!("no strip column stands on the time datum at {}", instant.at))),
            },
            (x, ..) => return Err(diag::err_internal(format!("a strip's datum stands at {x:?}, on no category"))),
        };
        links.entry((category, String::new())).or_insert_with(|| href.as_str().to_string());
    }
    Ok((!links.is_empty()).then_some(links))
}

impl<'a> StripPlan<'a> {
    /// The plan of `plane`'s strip, `label_padding` the value axis's label padding, `on_right` whether
    /// that axis stands on the right, and `x_axis` the category axis the strip clears below the plot.
    pub(crate) fn of(plane: &'a Plane, strip: &'a SupportStrip, hidden: bool, label_padding: f64, on_right: bool, (rail_pane_w, rail_spacing): (f64, f64), x_axis: XAxisInk) -> Result<StripPlan<'a>, Diagnostic> {
        if plane.orient() == Orient::Horizontal {
            return Err(diag::err_internal("a horizontal bar's strip is a column block"));
        }
        let Some((base, over)) = plane.layers().split_first() else { return Err(diag::err_internal("a strip is bound over a bar or a line plot")) };
        let line = match base.mark {
            Mark::Lines(_) | Mark::Areas(_) => true,
            Mark::Bars if over.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_))) => false,
            _ => return Err(diag::err_internal("a strip is bound over a bar or a line plot")),
        };
        match (&plane.x().kind, line) {
            (ScaleKind::Band(_) | ScaleKind::Time(_), false) => {}
            (ScaleKind::Point { .. } | ScaleKind::Plateau { .. } | ScaleKind::Time(_) | ScaleKind::Linear(_) | ScaleKind::Padded(_), true) => {}
            _ => return Err(diag::err_internal("a strip's category axis is a band or a point scale")),
        }
        let style = style_of(&strip.style)?;
        let below = match style.position.as_str() {
            "top" => None,
            "bottom" => Some(axis_offset(&style, x_axis.label_padding, x_axis.label_size, x_axis.title)),
            _ => return Err(diag::err_internal("a support table beside the plot belongs to a horizontal bar, which draws no strip plan")),
        };
        let (height, below) = if hidden { (0.0, None) } else { (strip_height(&style, strip.body.row_count()), below) };
        let in_rail_column = line && !on_right && rail_pane_w > 0.0;
        Ok(StripPlan { plane, strip, style, height, label_padding, on_right: on_right || in_rail_column, in_rail_column, below, label_size: x_axis.label_size, hidden, rail_w: rail_pane_w + rail_spacing, rail_pane_w, reserved_left: std::cell::Cell::new(None), links: first_datum_links(plane, &strip.body.domain)? })
    }

    /// Where each category stands on a plot `width` wide: a bar's band center, a line's point.
    pub(crate) fn band_columns(&self, context: &Context, width: f64, period_centers: Option<&[Option<f64>]>, inset: EdgePad) -> Result<Vec<Column>, Diagnostic> {
        let centers = match &self.plane.x().kind {
            ScaleKind::Band(_) => {
                let (band, _) = band_of(self.plane, 0, width)?;
                (0..band.n).map(|i| period_centers.and_then(|centers| centers[i]).map_or(band.position(i) + band.bandwidth / 2.0, |at| crate::plot::band_axis::bucket_x(&band, band.n, at))).collect::<Vec<_>>()
            }
            ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } => (0..domain.keys().len()).map(|slot| x_at(context, self.plane.x(), &Pos::Band(slot), 0.0, 0.0, width)).collect::<Result<Vec<_>, _>>()?,
            ScaleKind::Linear(_) | ScaleKind::Padded(_) => self
                .strip
                .body
                .domain
                .iter()
                .map(|text| {
                    let value = text.parse::<f64>().map_err(|_| diag::err_internal(format!("the numeric axis read every x, but {text:?} is no number")))?;
                    x_at(context, self.plane.x(), &Pos::Num(value), 0.0, inset, width)
                })
                .collect::<Result<Vec<_>, _>>()?,
            _ => return Err(diag::err_internal("a strip's category axis is a band or a point scale")),
        };
        Ok(band_columns(centers.into_iter().map(Some)))
    }

    /// The day each bucket of a strip over a time axis stands on, in the strip's domain order.
    pub(crate) fn days(&self) -> Result<Vec<f64>, Diagnostic> {
        let ScaleKind::Time(domain) = &self.plane.x().kind else { return Err(diag::err_internal("a strip's days are read off a time axis")) };
        self.strip.body.domain.iter().map(|text| domain.axis.get(text).map(|instant| instant.pos).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")))).collect()
    }

    /// The columns a band axis' strip keeps, given the buckets its labels thinned to: only those with data.
    pub(crate) fn carrying(&self, labeled: Option<Vec<bool>>) -> Option<Vec<bool>> {
        Some(crate::plot::support_table::keep_carrying(labeled, &self.strip.body.carries))
    }

    /// Whether the strip floats above the plot, rather than standing below its labels.
    pub(crate) fn floats_above(&self) -> bool {
        self.below.is_none()
    }

    /// Whether the strip hid itself, leaving the chart as authored.
    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }

    /// The strip's rows at `columns`, the row labels cleared of the cells, and the narrowest gap between the cells of a
    /// dated strip. A strip over a category axis whose cells crowd each other is hidden, and the
    /// chart is then drawn
    /// without it: the error is `WARN-SUPPORT-TABLE-CELL-OVERFLOW`, which [`is_hidden`] names and
    /// the card's layout answers by planning the chart again with no strip. A dated strip keeps the columns `keep` marks and leaves its crowding to the
    /// caller's warning.
    pub(crate) fn rows(&self, context: &Context, columns: &[Column], keep: Option<&[bool]>, width: f64, chart_id: &str, book: &FontBook) -> Result<(Vec<ComposedRow>, f64), Diagnostic> {
        if self.hidden {
            return Ok((Vec::new(), f64::INFINITY));
        }
        let ordered = bind::support_table::is_ordered(self.plane.x());
        let rows = strip_rows(context, &self.strip.body, columns, book, &self.style, &self.strip.series_ink, self.links.as_ref())?;
        let Some(mut rows) = fit_strip(chart_id, rows, self.style.row.padding.horizontal, ordered) else {
            return Err(diag::warn_support_table_cell_overflow(chart_id, String::new()));
        };
        let aria = CellAria { x: self.aria_x(context)?, color_title: self.strip.color_title.clone() };
        rows.iter_mut().for_each(|row| row.describe(&aria));
        // A grouped bar's strip layers inherit its `xOffset` channel: a series-less row stands in the sub-band the missing value
        // opens ahead of the series, a `per_series` row's cells in their own series' sub-band. A rail's concat builds its strip
        // without the offsets (`vertical.rs`'s `rail_strip_rows`).
        if let (true, ScaleKind::Band(_), true) = (self.plane.mark_style().bars.as_ref().is_some_and(|bars| bars.column_steps.is_some()), &self.plane.x().kind, self.rail_w == 0.0) {
            let (band, _) = band_of(self.plane, 0, width)?;
            let (offsets, step) = (sub_band_center_offsets(band.bandwidth, self.plane.series().len() + 1, false), sub_band_step(band.bandwidth, self.plane.series().len() + 1, false));
            for row in rows.iter_mut() {
                let slot = match &row.series {
                    None => 0,
                    Some(name) => 1 + self.plane.series().iter().position(|series| series.display == *name).ok_or_else(|| diag::err_internal("a per_series row prints a series of the plot"))?,
                };
                row.cells.iter_mut().for_each(|cell| cell.x += offsets[slot]);
                row.stub_dx = step / 2.0;
            }
        }
        let (mut rows, gap) = if ordered { thinned_strip(&rows, keep) } else { (rows, f64::INFINITY) };
        if self.in_rail_column {
            // `pad_strip` stands them at the rail's column once the concat's margins settle.
        } else if self.on_right {
            clear_right_stubs(&mut rows, width);
        } else {
            let reach = if self.rail_w > 0.0 {
                let reserved = self.reserved_left.get().unwrap_or_else(|| composed_left_bound(&rows, 0.0));
                self.reserved_left.set(Some(reserved));
                reserved
            } else {
                composed_left_overhang(&rows)
            };
            clear_left_stubs(&mut rows, reach);
        }
        Ok((rows, gap))
    }

    /// Each bucket's description, led by the x axis's title: a category by its text, a date as its grain prints it.
    fn aria_x(&self, context: &Context) -> Result<Vec<String>, Diagnostic> {
        // A time axis that dropped its grain has no unit to print a bucket in: a bar's description is a bare date, as Vega-Lite's default prints it; a line's is the text the row has.
        // A line's dated point scale (an authored `type: ordinal`) texts a bucket as its grain prints it; a bar's dated band keeps the
        // bucket's ISO start, except under value labels, where its dates stand on a point scale by instant and print as the bare date.
        let point_grain = match &self.plane.x().kind {
            ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } if domain.grain().is_some() => Some(domain.grain()),
            _ if self.plane.mark_style().bars.as_ref().and_then(|bars| bars.point.as_ref()).is_some_and(|point| point.instants) => Some(None),
            _ => None,
        };
        if let Some(grain) = point_grain {
            return self
                .strip
                .body
                .domain
                .iter()
                .map(|text| {
                    let date = bind::time_axis::parse_iso_date(&context.zone, text).ok_or_else(|| diag::err_internal(format!("a dated point scale's bucket {text:?} is no ISO date")))?;
                    Ok(format!("{}: {}", self.strip.x_title, bind::temporal::default_time_unit_text(context, date, grain).map_err(diag::err_internal)?))
                })
                .collect();
        }
        let domain = match &self.plane.x().kind {
            ScaleKind::Time(domain) if domain.grain_drop.is_none() || matches!(self.plane.layers()[0].mark, Mark::Bars) => domain,
            _ => return Ok(self.strip.body.domain.iter().map(|category| format!("{}: {category}", self.strip.x_title)).collect()),
        };
        self.strip
            .body
            .domain
            .iter()
            .map(|text| {
                let date = domain.axis.get(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")))?.date;
                Ok(format!("{}: {}", self.strip.x_title, bind::temporal::default_time_unit_text(context, date, domain.grain()).map_err(diag::err_internal)?))
            })
            .collect()
    }

    /// `WARN-SUPPORT-TABLE-CELL-OVERFLOW` when the dated cells `rows` keeps run together (`skip_strip`).
    fn warn_crowded(&self, chart_id: &str, gap: f64) {
        if gap < self.style.row.padding.horizontal {
            warn_cell_overflow(chart_id, self.style.row.padding.horizontal, gap);
        }
    }

    /// The gap from a plot's bottom edge to a strip below it, once labels `label_block` tall have grown it.
    fn axis_gap(&self, label_block: f64) -> f64 {
        self.below.map_or(0.0, |offset| offset + label_gap_growth(&self.style, self.label_size, label_block))
    }

    /// What the strip reaches past a plot of `size` over x labels `label_block` tall: its own ink, and below the plot
    /// the box it holds there.
    pub(crate) fn reach(&self, rows: &[ComposedRow], size: Size, label_block: f64) -> Reach {
        if self.hidden {
            return Reach { ink: Insets::ZERO, bottom_box: 0.0 };
        }
        let mut ink = Bounds::empty_new();
        let gap = self.axis_gap(label_block);
        composed_ink(&mut ink, rows, &self.style, self.label_padding, size.width, self.on_right, if self.below.is_some() { size.height } else { 0.0 }, gap);
        let ink = Insets { top: (-ink.y1).max(0.0), right: (ink.x2 - size.width).max(0.0), bottom: (ink.y2 - size.height).max(0.0), left: (-ink.x1).max(0.0) };
        // A rail's concat holds no box for a strip below the plot: the margin is the ink alone (`vertical.rs`'s `bottom_margin`).
        Reach { ink, bottom_box: if self.below.is_some() && self.rail_w == 0.0 { gap + self.height } else { 0.0 } }
    }

    /// The strip's nodes under a plot box `plot` in the canvas, over x labels `label_block` tall.
    pub(crate) fn nodes(&self, fonts: &impl crate::plot::rail::RailFonts, rows: &[ComposedRow], plot: Rect, label_block: f64) -> Result<Vec<Node>, Diagnostic> {
        if self.hidden {
            return Ok(Vec::new());
        }
        let origin_y = if self.below.is_some() { plot.y + plot.height } else { plot.y };
        composed_rows_nodes(fonts, rows, &self.style, self.label_padding, plot.width, plot.x, origin_y, self.on_right, self.axis_gap(label_block), &|href, node| match (&self.links, href) {
            (Some(_), Some(href)) => link(Attrs::new().quick("href", href), self.strip.link_open, vec![node]),
            _ => node,
        }).map_err(diag::err_internal)
    }
}

/// Whether `error` is a strip hiding itself: its cells crowd their columns (`fit_strip`).
pub fn is_hidden(error: &Diagnostic) -> bool {
    error.code == diagnostic::codes::WARN_SUPPORT_TABLE_CELL_OVERFLOW.id
}

/// What an x axis laid out on a plot hands its strip: the ink the axes reach past the plot, the height of the labels, and
/// each bucket's column (with the buckets that keep one, for a dated axis).
pub(crate) struct AxisPass {
    pub(crate) axes: Insets,
    pub(crate) label_block: f64,
    pub(crate) columns: Vec<Column>,
    pub(crate) keep: Option<Vec<bool>>,
    /// How far a top legend's band reaches above the plot, which the strip stands below.
    pub(crate) legend_top: f64,
    /// How far a side legend's column reaches past the right ink, which the strip's own ink is placed before.
    pub(crate) legend_right: f64,
    /// How far a bottom legend's band reaches below the axes, which the strip stands above.
    pub(crate) legend_bottom: f64,
}

/// A plot padded around its strip: the plot box and canvas, the strip's nodes, the title block at the corrected
/// width, and how far it moves right and down from the card's padded corner (it sits where the unrounded margins
/// put it).
pub(crate) struct Padded {
    pub(crate) plot: Rect,
    pub(crate) canvas: Size,
    pub(crate) nodes: Vec<Node>,
    pub(crate) title: Option<ChartTitle>,
    pub(crate) title_shift: (f64, f64),
    /// How far the strip's own ink reaches above the plot: a top legend stands above it.
    pub(crate) strip_top: f64,
    /// How far the strip's own ink reaches past the plot's right edge, which a side legend stands beyond.
    pub(crate) strip_right: f64,
    /// How far the strip's own ink reaches below the plot past the axes' own ink: a bottom legend stands below it.
    pub(crate) strip_below_axes: f64,
}

/// `plan`'s plot padded to land on `cell` (see [`crate::plot::pad`]). `axes_at` is the ink the axes reach past a plot of the
/// size it is given and the height of the x labels there, `title_at` the title block drawn over a
/// plot of the width it is given. An untitled chart's
/// top padding holds the strip's height; a titled one's top margin holds the title block, floated
/// by the
/// closed-form correction. `held_width` is the view width an earlier render
/// settled on, which a height-corrected render keeps.
pub(crate) fn pad_strip(context: &Context,
    plan: &StripPlan<'_>,
    cell: Size,
    padding: Insets,
    held_width: Option<f64>,
    title_at: impl Fn(f64) -> Result<Option<ChartTitle>, Diagnostic>,
    chart_id: &str,
    book: &FontBook,
    mut axes_at: impl FnMut(Size) -> Result<AxisPass, Diagnostic>,
) -> Result<Padded, Diagnostic> {
    let titled = title_at(cell.width)?.is_some();
    // A rail's concat carries no padding bump for an untitled strip: its ink alone sets the top margin.
    let padding = if titled || plan.below.is_some() || plan.rail_w > 0.0 { padding } else { Insets { top: padding.top + plan.height, ..padding } };
    let last = RefCell::new(None);
    let passes = std::cell::Cell::new(0_usize);
    let padded = pad(cell, padding, held_width, None, |view| {
        let title = title_at(view.width)?;
        // A strip below the plot leaves the title as an unstripped padded plot has it.
        let correction = |title: &ChartTitle| if plan.below.is_some() || plan.hidden { 0.0 } else { support_table_title_offset_correction(title.size) };
        let title_rise = title.as_ref().map_or(0.0, |title| title.band.height() + correction(title));
        let AxisPass { axes, label_block, columns, keep, legend_top, legend_right, legend_bottom } = axes_at(view)?;
        // Whether the cells crowd is judged at the width the card was laid out at; the pass at the
        // corrected
        // width only decides whether the strip hides, without a warning of its own.
        let corrected = passes.replace(passes.get() + 1) > 0;
        let (rows, gap) = if corrected {
            diagnostic::collect(|| plan.rows(context, &columns, keep.as_deref(), view.width, chart_id, book)).0?
        } else {
            plan.rows(context, &columns, keep.as_deref(), view.width, chart_id, book)?
        };
        let strip = plan.reach(&rows, view, label_block);
        let ink = Insets { top: axes.top.max(strip.ink.top) + legend_top + title_rise, right: axes.right.max(if plan.in_rail_column { 0.0 } else { strip.ink.right }) + legend_right + plan.rail_w, bottom: axes.bottom.max(strip.ink.bottom) + legend_bottom, left: axes.left.max(strip.ink.left) };
        *last.borrow_mut() = Some((rows, gap, ink, title, label_block, (strip.ink.top, strip.ink.right, (strip.ink.bottom - axes.bottom).max(0.0))));
        Ok(Reach { ink, bottom_box: strip.bottom_box })
    })?;
    let (mut rows, gap, ink, title, label_block, (strip_top, strip_right, strip_below_axes)) = last.into_inner().ok_or_else(|| diag::err_internal("a pad ran no pass"))?;
    if plan.in_rail_column {
        // The rail's pane stands at the canvas's right, inside its padding: a line's row labels start at its left edge.
        let rail_x = padded.canvas.width - padding.right - plan.rail_pane_w - padded.plot.x;
        rows.iter_mut().for_each(|row| row.stub_dx = rail_x - padded.plot.width - plan.label_padding);
    }
    plan.warn_crowded(chart_id, gap);
    let nodes = plan.nodes(book, &rows, padded.plot, label_block)?;
    let title_shift = (padded.margins.left - ink.left.max(0.0), if title.is_some() { padded.margins.top - ink.top.max(0.0) } else { 0.0 });
    Ok(Padded { plot: padded.plot, canvas: padded.canvas, nodes, title, title_shift, strip_top, strip_right, strip_below_axes })
}
