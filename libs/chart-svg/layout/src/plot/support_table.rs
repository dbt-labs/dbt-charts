//! Attached `chart.support_table` strip — shared by `bar.rs`/`line.rs`.
//!
//! Ports the subset of `support_table_attachment.py` this renderer supports:
//! `source`/`aggregate` entries (one text row each; a `by_measure: true`
//! `per_series:` entry is one, see `SupportTableEntry`) plus a `per_series:`
//! entry, which expands to one row per series in the caller's `series_order`
//! — see `build_rows_composed`'s per_series branch. A `per_series` entry also refuses on the legacy splice arm (`build_rows`)
//! and when the caller has no color field/`series_order`
//! (`build_rows_composed`). Every other entry becomes one text row of
//! formatted values, one cell per x-domain position, plus a row label.
//!
//! Two layout models coexist, matching the two production shapes:
//!
//! * **Composed** (`build_rows_composed`/`composed_rows_nodes`/`composed_ink`,
//!   driven by bar.rs's and line.rs's composed arms): production's
//!   `autosize: pad` shape — the plot keeps the payload view verbatim, the
//!   strip floats above it, and the canvas grows around the ink, the strip's
//!   own cells and stubs included. Carries bare numerals (`StripNumerals`,
//!   below: digits alone, the unit in the row label) and, off a band scale
//!   only, the centering cell dx. Cells and stubs anchor from the value axis's orient.
//!
//! Row-y convention: `_row_y_pixel` (`support_table_attachment.py`) measures
//! every row/divider/inter-row-rule pixel from the plot edge (`y=0` for
//! `position: top`) — row 0 always closest to the plot. `row_y_base`/`divider_y_base` below reproduce those
//! same formulas with the plot edge pinned at local origin 0 (i.e.
//! `spec_height` fixed to 0.0).

use crate::chrome::divider::{Divider, GappedDivider};
use crate::chrome::font::Font;
use bind::support_table::{entry_lines, format_cell, CellValue, EntryLines, StripBody, StripEntry, StripNumerals, SupportTableConfig, SupportTableEntry};
use bind::temporal::TimeUnit;
use diagnostic::{codes, Diagnostic};
use display_text::slug_to_display;
use measure::shaped::Font as ShapedFont;
use measure::FontBook;
use scene::{Attrs, Node, Role};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

/// What the strip measures with: the spine's measurer, a shaped run's advance (an unweighted, default-instance
/// face, as production's `measure_shaped` is), or chart-renderer's own book.
pub trait StripFonts {
    /// The sum of the glyphs' advances.
    fn measure(&self, text: &str, family: &str, size: f64) -> Result<f64, String>;
    /// The shaped width, kerning included.
    fn measure_shaped(&self, text: &str, family: &str, size: f64) -> Result<f64, String>;
}

impl StripFonts for FontBook {
    fn measure(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        FontBook::measure(self, text, family, size)
    }
    fn measure_shaped(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        FontBook::measure_shaped(self, text, family, size)
    }
}

impl StripFonts for measure::shaped::FontBook {
    fn measure(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        self.raw_advance(text, &ShapedFont { family, size, weight: None, italic: false })
    }
    fn measure_shaped(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        Ok(self.run(text, &ShapedFont { family, size, weight: None, italic: false })?.advance)
    }
}

/// The href of a mark whose datum carries no link value (a stack's total label reads an aggregate
/// row): Vega writes `undefined`, which Vega-Lite's converter resolves against its data URL base.
pub const UNDEFINED_HREF: &str = "https://vega.github.io/vega-datasets/undefined";

// Per-row base height before padding — mirrors `_ROW_HEIGHT_BASE` in
// `compile/support_table.py`.
const ROW_HEIGHT_BASE: f64 = 14.0;
// Row-label gutter cap — mirrors `_LABEL_STUB_LIMIT_PX` in
// `support_table_attachment.py`. Vega-Lite's `labelLimit` truncates with an
// ellipsis at this pixel width; a long `label:` would otherwise overrun the
// gutter the caller reserved for it.
const LABEL_STUB_LIMIT_PX: f64 = 80.0;

#[derive(Deserialize, Clone)]
pub struct RowPadding {
    pub vertical: f64,
    pub horizontal: f64,
}

#[derive(Deserialize, Clone)]
pub struct RowStyle {
    pub padding: RowPadding,
    /// The line under each strip row, and between support-table columns.
    pub divider: Divider,
}

#[derive(Deserialize, Clone)]
pub struct LabelStyle {
    pub font: Font,
}

#[derive(Deserialize, Clone)]
pub struct SupportTableStyle {
    pub font: Font,
    /// A funnel's ribbon rows: one step quieter than the stage rows.
    pub ribbon_color: String,
    /// The line between the plot and the strip, and the gap it reserves.
    pub divider: GappedDivider,
    pub row: RowStyle,
    pub label: LabelStyle,
    pub padding_top: f64,
    pub padding_bottom: f64,
    /// Lines of horizontal x label the baked axis gap already reserves.
    pub label_max_lines: f64,
    pub position: String,
}

/// The distance between a grouped bar's `n` sub-bands inside a category band
/// (`bandwidth / n`, the `xOffset`/`yOffset` scale the bar marks use). A color
/// 1:1 with the category carries no offset scale: the one bar takes the band.
/// The only place the split is computed: the grouped marks, vertical and
/// horizontal, and the strip's cells all read it.
pub fn sub_band_step(bandwidth: f64, n: usize, one_to_one: bool) -> f64 {
    if one_to_one {
        bandwidth
    } else if n == 0 {
        0.0
    } else {
        bandwidth / n as f64
    }
}

/// Each of `n` sub-bands' center, from the category band's center.
pub fn sub_band_center_offsets(bandwidth: f64, n: usize, one_to_one: bool) -> Vec<f64> {
    let step = sub_band_step(bandwidth, n, one_to_one);
    (0..n).map(|i| crate::plot::bar_labels::sub_band_start(0.0, step, i, !one_to_one) + step / 2.0 - bandwidth / 2.0).collect()
}

/// Total pixel height of the strip. Port of `_strip_height`
/// (`support_table_attachment.py`) — `n_rows` is the caller's own
/// `visual_row_count` result, already accounting for per_series expansion.
pub fn strip_height(style: &SupportTableStyle, n_rows: usize) -> f64 {
    let row_h = ROW_HEIGHT_BASE + style.row.padding.vertical * 2.0;
    let divider = divider_offset(style);
    let inter_row =
        if style.row.divider.visible && n_rows > 1 { style.row.divider.width * (n_rows - 1) as f64 } else { 0.0 };
    style.padding_top + divider + row_h * n_rows as f64 + inter_row + style.padding_bottom
}

/// Divider offset from the plot edge (0.0 when the divider is hidden).
fn divider_offset(style: &SupportTableStyle) -> f64 {
    if style.divider.line.visible { style.divider.line.width + style.divider.gap } else { 0.0 }
}

/// One strip line, as the Vega-Lite `rule` mark production draws it: the
/// divider's own color and width, dashed as Vega serializes `strokeDash`.
pub(crate) fn divider_line(x1: f64, y1: f64, x2: f64, y2: f64, divider: &Divider) -> Node {
    let line = crate::contract::rule(Role::Chrome, (x1, y1), (x2, y2), &divider.color, divider.width);
    match divider.vega_dash((x2 - x1).hypot(y2 - y1)) {
        Some(dash) => Node { attrs: line.attrs.set("stroke-dasharray", dash), ..line },
        None => line,
    }
}

pub fn row_height(style: &SupportTableStyle) -> f64 {
    ROW_HEIGHT_BASE + style.row.padding.vertical * 2.0
}

/// Port of `_row_y_pixel` with `spec_height` fixed at 0.0 — see the module
/// doc for why this is a faithful reframing. `axis_offset_value` is only
/// consulted for `position: bottom`.
fn row_y_base(index: usize, style: &SupportTableStyle, axis_offset_value: f64) -> f64 {
    let row_h = row_height(style);
    let divider_off = divider_offset(style);
    let inter_row = if style.row.divider.visible && index > 0 { style.row.divider.width * index as f64 } else { 0.0 };
    if style.position == "bottom" {
        style.padding_top + axis_offset_value + divider_off + index as f64 * row_h + inter_row + row_h / 2.0
    } else {
        // top: measured from the plot top going upward (negative). Row 0 is
        // closest to the plot; row N is furthest above.
        -(style.padding_bottom + divider_off + index as f64 * row_h + inter_row + row_h / 2.0)
    }
}

/// Port of `_divider_y_pixel` with `spec_height` fixed at 0.0.
fn divider_y_base(style: &SupportTableStyle, axis_offset_value: f64) -> f64 {
    if style.position == "bottom" {
        style.padding_top + axis_offset_value
    } else {
        -style.padding_bottom
    }
}

/// Port of `_inter_row_rule_y_pixel` with `spec_height` fixed at 0.0 — the
/// rule between row `index` and row `index + 1`.
fn inter_row_y_base(index: usize, style: &SupportTableStyle, axis_offset_value: f64) -> f64 {
    let half_gap = row_height(style) / 2.0 + style.row.divider.width / 2.0;
    let row_y = row_y_base(index, style, axis_offset_value);
    if style.position == "bottom" {
        row_y + half_gap
    } else {
        row_y - half_gap
    }
}

/// What production's description of a strip cell is built from: the cell's x
/// as the parent chart's own mark would describe it (`week: 2024-01-01`), one
/// per domain entry, and the color field's title for a `per_series:` row's
/// `; Category: Electronics` tail.
pub struct CellAria {
    pub x: Vec<String>,
    pub color_title: Option<String>,
}

impl CellAria {
    pub(crate) fn label(&self, i: usize, series: Option<&str>) -> String {
        match (series, &self.color_title) {
            (Some(s), Some(title)) => format!("{}; {title}: {s}", self.x[i]),
            _ => self.x[i].clone(),
        }
    }
}

impl ComposedRow {
    pub fn describe(&mut self, aria: &CellAria) {
        for (i, cell) in self.cells.iter_mut().enumerate() {
            cell.aria = aria.label(i, self.series.as_deref());
        }
    }
}

/// One composed-layout cell, its text painted ending at `x + row.dx`
/// (`text-anchor: end`, on every axis side): `x` is the cell's center on the
/// parent chart's own x encoding.
/// `w` is the shaped width Vega's autosize-pad bounds union reads (S6 — a cell
/// past the plot's edge overhangs it by that width).
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComposedCell {
    pub x: f64,
    pub text: String,
    pub w: f64,
    /// How far right of its column's x the cell centers to align as the column's
    /// axis label does (`Column::center_dx`), 0 under a centered label.
    pub align_dx: f64,
    /// Production's description of the cell, set by `describe`; empty until then.
    pub aria: String,
    /// The chart's link around the cell, when it has one (`link_cells`).
    pub href: Option<String>,
}

/// One composed-layout row. Each cell's digits end `dx` right of its center
/// (the strip's one cell width, `CellWidth::digits_edge`, shared by every row).
/// The row label is a stub in the value axis's own gutter,
/// painted in `label_color` when set — a `per_series:` row's series-ink
/// (`_per_series_row_layers`'s `mark["fill"] = dark_fill`,
/// support_table_attachment.py:1473-1474) — else the style's own label ink.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComposedRow {
    pub label: String,
    pub label_w: f64,
    pub cells: Vec<ComposedCell>,
    pub dx: f64,
    pub label_color: Option<String>,
    /// How far the stub sits from its own axis-side anchor: a grouped bar's
    /// `xOffset` channel moves it by the sub-band its series-less row opens.
    pub stub_dx: f64,
    /// The series a `per_series:` row prints; `None` on every other row.
    pub series: Option<String>,
    /// Each cell paints once per entry, shifted along the category axis: a wide
    /// chart carries one entry per measure, every other row a single `0.0`.
    pub copy_dx: Vec<f64>,
}

/// The links a chart's `link` puts on an entry's cells, one per category of
/// `domain`: a plain source entry reads its category's datum, while an
/// aggregate or per-series entry reads an aggregate row whose link Vega
/// writes as `undefined`. `links` is the chart's hrefs by `(category, series)`,
/// `None` on a chart with no link.
pub(crate) fn link_cells(
    cells: &mut [ComposedCell],
    entry: &SupportTableEntry,
    domain: &[String],
    links: Option<&HashMap<(String, String), String>>,
) {
    let Some(links) = links else { return };
    let aggregated = entry.aggregate.is_some() || entry.per_series.is_some();
    for (cell, cat) in cells.iter_mut().zip(domain) {
        cell.href = Some(if aggregated {
            UNDEFINED_HREF.to_string()
        } else {
            links.get(&(cat.clone(), String::new())).cloned().unwrap_or_else(|| UNDEFINED_HREF.to_string())
        });
    }
}

/// Where a bucket's column stands: at the x of the bucket's axis label, aligned as
/// that label is. A cell sits in its label's cell: centered under a centered label,
/// beginning at a label flushed to the plot's start, ending at one flushed to its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub x: f64,
    pub align: Align,
}

/// An axis label's alignment on its x, in Vega's `align` vocabulary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    /// The alignment a label's `text-anchor` paints.
    pub fn of_text_anchor(anchor: &str) -> Align {
        match anchor {
            "start" => Align::Left,
            "end" => Align::Right,
            _ => Align::Center,
        }
    }
}

/// A column at each center that exists (`None`: a category the scale does not hold, which has no column).
pub fn band_columns(centers: impl IntoIterator<Item = Option<f64>>) -> Vec<Column> {
    centers.into_iter().flatten().map(Column::centered).collect()
}

impl Column {
    pub fn centered(x: f64) -> Column {
        Column { x, align: Align::Center }
    }

    /// How far right of the column's x a cell `cell_w` wide centers.
    fn center_dx(self, cell_w: f64) -> f64 {
        match self.align {
            Align::Left => cell_w / 2.0,
            Align::Center => 0.0,
            Align::Right => -cell_w / 2.0,
        }
    }
}

/// Cells + their width (dx input) for one row's own values —
/// factored out of `build_rows_composed` so the per_series branch can build
/// N rows off the same logic a normal entry uses for one. Every cell ends at
/// its `x`; a column block's `x` is the column's right edge.
pub(crate) fn build_cells(
    values: &[Option<CellValue>],
    x_positions: &[f64],
    numerals: &Option<StripNumerals>,
    spec: Option<&str>,
    fonts: &impl StripFonts,
    font_family: &str,
    font_size: f64,
) -> Result<(Vec<ComposedCell>, f64), String> {
    let mut width = 0.0_f64;
    let mut cells = Vec::with_capacity(values.len());
    for (v, &x) in values.iter().zip(x_positions.iter()) {
        let text = match (v, numerals) {
            (Some(CellValue::Num(num)), Some(n)) if num.is_finite() => n.cell_text(*num)?,
            _ => format_cell(v.as_ref(), spec)?,
        };
        if matches!(v, Some(CellValue::Num(_))) {
            width = width.max(fonts.measure(&text, font_family, font_size)?);
        }
        let w = fonts.measure_shaped(&text, font_family, font_size)?;
        cells.push(ComposedCell { x, text, w, align_dx: 0.0, aria: String::new(), href: None });
    }
    Ok((cells, width))
}

/// Build the composed strip's rows: bare numerals per entry, the strip's one
/// cell width measured with its own font (the tabular font production's
/// `numeric=True` measurer picks) over every value of every row, and the stub
/// label truncated at `LABEL_STUB_LIMIT_PX`.
///
/// Each cell sits in its column's label cell (`columns`, one per bucket of
/// `domain`), band or point alike, and its digits end at one edge whichever side
/// the value axis is on. This departs
/// from production, which centers a lane on a bar's band only and ends a line's
/// digits on the point.
///
/// `color_field`/`series_order`/`series_ink` are the caller's own resolved
/// color domain — `series_order[i]`'s dark-companion ink is
/// `series_ink[i]` (`common::series_ink` on the chart's color scale, the
/// SAME lookup the endpoint rail's own label ink uses). This module never
/// resolves a color scale itself; a `per_series:` entry with no
/// `color_field` or an empty `series_order` refuses by name, mirroring
/// production's own guard (`attach_support_table`, :1910-1921).
#[allow(clippy::too_many_arguments)]
pub fn strip_rows(
    strip: &StripBody,
    columns: &[Column],
    fonts: &impl StripFonts,
    style: &SupportTableStyle,
    series_ink: &[String],
    links: Option<&HashMap<(String, String), String>>,
) -> Result<Vec<ComposedRow>, Diagnostic> {
    let (domain, series_order) = (&strip.domain, &strip.series);
    if domain.len() != columns.len() {
        return Err("support_table: domain/columns length mismatch".into());
    }
    let x_positions: Vec<f64> = columns.iter().map(|column| column.x).collect();
    let (font_family, font_size) = cell_font(style)?;
    let (label_family, label_size) = label_font_resolved(style);

    let mut out: Vec<ComposedRow> = Vec::new();
    let mut width = 0.0_f64;
    for StripEntry { entry, lines: resolved } in &strip.entries {
        let series_labels = series_order.iter().map(|name| stub(&resolved.numerals, fonts, label_family, label_size, name)).collect::<Result<Vec<_>, _>>()?;
        let row_label = if entry.per_series.is_some() { String::new() } else { stub(&resolved.numerals, fonts, label_family, label_size, &entry_label(entry)?)? };
        let EntryLines { spec, lines, numerals, .. } = resolved;
        let spec = spec.as_deref();
        if entry.per_series.is_some() {
            if series_ink.len() != series_order.len() {
                return Err(
                    "support_table: internal error — series_ink/series_order length \
                     mismatch"
                        .to_string().into(),
                );
            }
            // Every series row's values join the strip's one cell width, like any
            // other row's.
            let mut cells_by_series: Vec<Vec<ComposedCell>> = Vec::with_capacity(lines.len());
            for values in lines {
                let (mut cells, row_width) =
                    build_cells(values, &x_positions, numerals, spec, fonts, font_family, font_size)?;
                link_cells(&mut cells, entry, domain, links);
                width = width.max(row_width);
                cells_by_series.push(cells);
            }
            for (i, cells) in cells_by_series.into_iter().enumerate() {
                // A per_series row is always headed by the series name
                // (a `by_measure` entry reads as a `source` one).
                let label = series_labels[i].clone();
                let label_w = fonts.measure_shaped(&label, label_family, label_size)?;
                out.push(ComposedRow {
                    label,
                    label_w,
                    cells,
                    dx: 0.0,
                    label_color: Some(series_ink[i].clone()),
                    stub_dx: 0.0,
                    series: Some(series_order[i].clone()),
                    copy_dx: vec![0.0],
                });
            }
            continue;
        }

        let (mut cells, entry_width) =
            build_cells(&lines[0], &x_positions, numerals, spec, fonts, font_family, font_size)?;
        width = width.max(entry_width);
        link_cells(&mut cells, entry, domain, links);
        let label = row_label;
        let label_w = fonts.measure_shaped(&label, label_family, label_size)?;
        out.push(ComposedRow {
            label,
            label_w,
            cells,
            dx: 0.0,
            label_color: entry.ink.clone(),
            stub_dx: 0.0,
            series: None,
            copy_dx: vec![0.0; strip.cell_copies],
        });
    }
    // One cell width for the strip, so every row's digits share one edge.
    for row in &mut out {
        row.dx = width / 2.0;
        for (cell, column) in row.cells.iter_mut().zip(columns) {
            cell.align_dx = column.center_dx(width);
            cell.x += cell.align_dx;
        }
    }
    Ok(out)
}

//// [`strip_rows`] over a payload's support table: its entries resolved against `rows` first.
#[allow(clippy::too_many_arguments)]
pub fn build_rows_composed(
    config: &SupportTableConfig,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
    columns: &[Column],
    fonts: &impl StripFonts,
    style: &SupportTableStyle,
    color_field: Option<&str>,
    series_order: &[String],
    series_ink: &[String],
    links: Option<&HashMap<(String, String), String>>,
    ordered_x: bool,
) -> Result<Vec<ComposedRow>, Diagnostic> {
    let strip = bind::support_table::strip(config, rows, x_field, domain, color_field, series_order, (ordered_x, false))?;
    strip_rows(&strip, columns, fonts, style, series_ink, links)
}

/// The row label as the strip paints it: the name cut to `LABEL_STUB_LIMIT_PX`, then the unit
/// it is missing, which is never cut (`Accessories…, $K`).
pub(crate) fn stub(numerals: &Option<StripNumerals>, fonts: &impl StripFonts, family: &str, size: f64, name: &str) -> Result<String, String> {
    let kept = truncate_label(fonts, family, size, name, true)?;
    let suffix = numerals.as_ref().map_or_else(String::new, |n| n.unit_suffix(&kept));
    Ok(format!("{kept}{suffix}"))
}

// What a source or aggregate entry's row label reads: its `label`, else its
/// source column spelled for display.
fn entry_label(entry: &SupportTableEntry) -> Result<String, String> {
    match entry.label.clone() {
        Some(label) => Ok(label),
        None => slug_to_display(entry.source.as_deref().expect("entry_values already required a source"), "none"),
    }
}

/// The widest row label the strip would paint, unit included, as `build_rows_composed`
/// truncates and measures it: a chart that parks the labels in another
/// column sizes that column before any row is built.
#[allow(clippy::too_many_arguments)]
pub fn widest_stub(
    config: &SupportTableConfig,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
    color_field: Option<&str>,
    series_order: &[String],
    fonts: &impl StripFonts,
    style: &SupportTableStyle,
) -> Result<f64, Diagnostic> {
    let (family, size) = label_font_resolved(style);
    let rows = config.source_rows(rows);
    let mut widest = 0.0_f64;
    for entry in &config.entries {
        let lines = entry_lines(entry, rows, x_field, domain, color_field, series_order, false)?;
        let labels = if entry.per_series.is_some() {
            series_order.iter().map(|name| stub(&lines.numerals, fonts, family, size, name)).collect::<Result<Vec<_>, _>>()?
        } else {
            vec![stub(&lines.numerals, fonts, family, size, &entry_label(entry)?)?]
        };
        for label in labels {
            widest = widest.max(fonts.measure_shaped(&label, family, size)?);
        }
    }
    Ok(widest)
}

/// The typeface a strip cell is measured and painted in.
fn cell_font(style: &SupportTableStyle) -> Result<(&str, f64), String> {
    let family = style.font.family.as_deref().ok_or("support_table: font.family absent")?;
    let size = style.font.size.ok_or("support_table: font.size absent")?;
    Ok((family, size))
}

/// The strip's fit verdict, its formats already compact (settled at resolve).
/// An ordered (date) axis keeps every row for the caller's [`skip_strip`] to thin
/// to the axis labels. An unordered (categorical) one keeps them when every cell
/// clears the next by the row padding ([`narrowest_gap`]), else hides whole: a
/// number is never dropped from some of its buckets, never rotated, never
/// clipped. `None` means hidden, and the caller reserves no height or ink.
pub fn fit_strip(chart_id: &str, rows: Vec<ComposedRow>, row_padding_horizontal: f64, ordered_x: bool) -> Option<Vec<ComposedRow>> {
    if ordered_x {
        return Some(rows);
    }
    let gap = narrowest_gap(&rows, &columns_kept(rows.first().map_or(0, |row| row.cells.len()), None));
    if gap >= row_padding_horizontal {
        return Some(rows);
    }
    warn_cell_overflow(chart_id, row_padding_horizontal, gap);
    None
}

/// The buckets of an `n`-bucket strip that get a column: the first and, when the
/// axis thinned its labels (`labeled`), the buckets it labels; else all of them.
fn columns_kept(n: usize, labeled: Option<&[bool]>) -> Vec<usize> {
    (0..n).filter(|&i| i == 0 || labeled.is_none_or(|l| l[i])).collect()
}

/// The narrowest space between two neighboring `kept` cells (bucket indices,
/// ascending) of any of `rows`, as painted: a cell ends at its aligned edge and
/// reaches back by its own width. Infinite when fewer than two cells are kept.
fn narrowest_gap<'a>(rows: impl IntoIterator<Item = &'a ComposedRow>, kept: &[usize]) -> f64 {
    let edges = |row: &ComposedRow, i: usize| {
        let cell = &row.cells[i];
        let right = cell.x + row.dx;
        (right - cell.w, right)
    };
    rows.into_iter()
        .flat_map(|row| kept.windows(2).map(move |pair| edges(row, pair[1]).0 - edges(row, pair[0]).1))
        .fold(f64::INFINITY, f64::min)
}

/// `WARN-SUPPORT-TABLE-CELL-OVERFLOW`: the cells a strip paints at the axis's
/// label cadence run together.
pub(crate) fn warn_cell_overflow(chart_id: &str, clearance: f64, gap: f64) {
    diagnostic::warn(Diagnostic::new(
        &codes::WARN_SUPPORT_TABLE_CELL_OVERFLOW,
        [
            ("chart_id", serde_json::json!(chart_id)),
            ("detail", serde_json::json!(format!("{clearance:.0}px needed between cells, {gap:.0}px available"))),
        ],
    ));
}

/// The label that names each of `days`' period, as an index into `spans`: the last label whose span opens at or before the
/// day, if the day is inside it. A label that names nothing (unpainted) has an empty span; a day with no date names no label.
pub fn strip_owners(spans: &[(f64, f64)], days: &[Option<f64>]) -> Vec<Option<usize>> {
    days.iter()
        .map(|&day| {
            let day = day?;
            let at = spans.iter().rposition(|&(from, _)| from <= day)?;
            (day < spans[at].1).then_some(at)
        })
        .collect()
}

/// The column of a bucket whose period a label at `x` names, aligned as the label is: a tilted label counts as centered on
/// its tick, and a flushed one stands at the outer edge of its snapped rule (`edge_half` is half that rule's stroke; `None`
/// leaves the label's own x).
pub fn strip_column(x: f64, align: Align, angle: f64, edge_half: Option<f64>) -> Column {
    let align = if angle != 0.0 { Align::Center } else { align };
    let x = match (align, edge_half) {
        (Align::Center, _) | (_, None) => x,
        (Align::Left, Some(half)) => x.round() - half,
        (Align::Right, Some(half)) => x.round() + half,
    };
    Column { x, align }
}

/// The buckets that keep a column on an axis whose painted labels name periods:
/// the first bucket of each label's period, given each bucket's label (`labels`,
/// the index of the painted label whose period holds it). `None` when no bucket
/// has a label to follow, so every bucket keeps its column.
pub fn first_bucket_of_each_label(labels: &[Option<usize>]) -> Option<Vec<bool>> {
    labels.iter().any(Option::is_some).then(|| {
        labels.iter().enumerate().map(|(i, label)| label.is_some() && (i == 0 || labels[i - 1] != *label)).collect()
    })
}

/// The buckets an axis labels once its labels thinned from the data grain to
/// `visibility_tu` (the openers it names), `None` while it labels every bucket.
/// `dates` are the buckets' dates, as the chart's time axis read them.
pub fn label_period_keep(dates: &[Option<(i32, u8, u8)>], data_tu: TimeUnit, visibility_tu: TimeUnit, fiscal_start: u8) -> Option<Vec<bool>> {
    (visibility_tu != data_tu).then(|| {
        dates
            .iter()
            .map(|date| date.is_some_and(|(y, m, d)| crate::time_labels::is_opener(y, m, d, data_tu, visibility_tu, fiscal_start)))
            .collect()
    })
}

/// `labeled` narrowed to the buckets with data (`carries`): an empty gap-fill bucket has no figure to open a label's period
/// on, so the next bucket with data does. `None` labeled keeps every bucket with data.
pub fn keep_carrying(labeled: Option<Vec<bool>>, carries: &[bool]) -> Vec<bool> {
    let Some(labeled) = labeled else { return carries.to_vec() };
    let mut pending = false;
    labeled
        .iter()
        .zip(carries)
        .map(|(&opens, &carries)| {
            pending |= opens;
            let keep = pending && carries;
            pending &= !carries;
            keep
        })
        .collect()
}

/// Reduces an ordered (date) strip to the columns the axis labels: the first
/// bucket and the buckets `labeled` marks, or all of them when it is `None`.
/// Every row keeps the same buckets, so a column stays a column. A strip never
/// thins past the axis labels: when its kept cells crowd each other
/// ([`narrowest_gap`]), every one still paints and `WARN-SUPPORT-TABLE-CELL-OVERFLOW`
/// fires. Each row's first carrying kept cell declares the unit ([`thinned`]).
pub fn skip_strip(chart_id: &str, rows: &mut Vec<ComposedRow>, labeled: Option<&[bool]>, row_padding_horizontal: f64) {
    let (kept, gap) = thinned_strip(rows, labeled);
    if gap < row_padding_horizontal {
        warn_cell_overflow(chart_id, row_padding_horizontal, gap);
    }
    *rows = kept;
}

/// [`skip_strip`]'s verdict without its side effects: the rows it keeps and the
/// narrowest gap between their kept cells. A fit that reads the strip's ink
/// calls this before it measures, so it sizes what the strip will paint.
pub fn thinned_strip(rows: &[ComposedRow], labeled: Option<&[bool]>) -> (Vec<ComposedRow>, f64) {
    let kept = thinned(rows, &columns_kept(rows.first().map_or(0, |row| row.cells.len()), labeled));
    let gap = narrowest_gap(kept.iter(), &(0..kept.first().map_or(0, |r| r.cells.len())).collect::<Vec<_>>());
    (kept, gap)
}

/// Whether `rows`, fitted at the pane the reserved gutter left, stay where the layout
/// put them: within `reserved_left` px left of the plot, with no bucket past its right
/// edge (a hung suffix is not a bucket). Thinning drops cells, but a bucket can still land outside the
/// plot (a date past an authored x domain) and a first cell can sit nearer the plot's
/// edge on a narrower pane: that strip hides with a warning. A lane's overhang past the
/// edge is not a bucket past it.
pub fn gutter_holds(chart_id: &str, rows: &[ComposedRow], reserved_left: f64, plot_w: f64) -> bool {
    let left = composed_left_overhang(rows);
    let past_plot = rows.iter().flat_map(|row| &row.cells).any(|cell| cell.x - cell.align_dx > plot_w + 0.01);
    let detail = if left > reserved_left + 0.01 {
        format!("the first cell reaches {left:.0}px left of the plot, the gutter holds {reserved_left:.0}px")
    } else if past_plot {
        "a cell lands past the plot's right edge".to_string()
    } else {
        return true;
    };
    diagnostic::warn(Diagnostic::new(
        &codes::WARN_SUPPORT_TABLE_CELL_OVERFLOW,
        [("chart_id", serde_json::json!(chart_id)), ("detail", serde_json::json!(detail))],
    ));
    false
}

/// The farthest left of the plot any of `rows`' cells can reach if no column sits
/// nearer the plot's edge than `first_x`: each cell right-aligned at its widest
/// with its column there. A cell aligned on its column's start reaches nothing past
/// it; a cell ending at its column reaches a whole cell past it only when the first
/// column does too (an authored right alignment), since a column flushed to the
/// plot's end never comes near its start. A scale's first bucket sits nearer the
/// plot's edge on a narrower pane, so a gutter sized to this holds the strip at
/// every pane.
pub fn composed_left_bound(rows: &[ComposedRow], first_x: f64) -> f64 {
    rows.iter()
        .filter_map(|row| {
            let floor = row.cells.first()?.align_dx.min(0.0);
            Some(row.cells.iter().map(move |cell| cell.w - row.dx - cell.align_dx.max(floor) - first_x).fold(0.0_f64, f64::max))
        })
        .fold(0.0_f64, f64::max)
}

/// Moves row labels on the left of the plot `reach` px out from under cells that
/// reach past its left edge: right-aligned cells grow leftward, so the first
/// bucket's cell can run where the labels end.
pub fn clear_left_stubs(rows: &mut [ComposedRow], reach: f64) {
    rows.iter_mut().for_each(|row| row.stub_dx -= reach);
}

/// Moves row labels on the right of the plot out from under the last column: cells end at
/// `x + dx`, so a column centered on the plot's end reaches into the gutter where the labels begin.
/// Every label moves together, so the stubs stay one column.
pub fn clear_right_stubs(rows: &mut [ComposedRow], plot_w: f64) {
    let reach = composed_right_overhang(rows, plot_w);
    rows.iter_mut().for_each(|row| row.stub_dx += reach);
}

/// `rows` reduced to the `kept` buckets.
fn thinned(rows: &[ComposedRow], kept: &[usize]) -> Vec<ComposedRow> {
    rows.iter()
        .map(|row| {
            let mut row = row.clone();
            row.cells = kept.iter().map(|&i| row.cells[i].clone()).collect();
            row
        })
        .collect()
}

/// Vertical ink extent the strip's topmost row reaches above the plot top,
/// as a positive pixel count — |top row's mark y| plus the text box's rise
/// above its mark anchor (`vega_fit::text_ink`: `round(0.8·fs) −
/// baseline_shift("middle")`, 6px at the themed 11). This is what Vega's
/// autosize-pad bounds clear above the view, on top of the title's own
/// offset.
pub fn composed_ink_extent(style: &SupportTableStyle, n_rows: usize) -> f64 {
    if n_rows == 0 {
        return 0.0;
    }
    let fs = style.font.size_or(11.0);
    let rise = crate::text_ink::middle_rise(fs);
    -row_y_base(n_rows - 1, style, 0.0) + rise
}

/// How far a bottom strip's axis gap grows to clear x labels whose block is
/// `block_height` tall (`_tilted_label_axis_offset`,
/// `support_table_attachment.py:4549`): the compile-baked gap reserves
/// `label_max_lines` flat lines, and a label rotated toward vertical is as tall
/// as it is long (`AxisLabelLayout.label_block_height`). Hidden labels reserve
/// nothing.
pub fn tilted_axis_gap_growth(
    style: &SupportTableStyle,
    labels: &crate::chrome::axis_labels::AxisLabels,
    font_size: f64,
    block_height: f64,
) -> f64 {
    if labels.visible == Some(false) {
        return 0.0;
    }
    label_gap_growth(style, font_size, block_height)
}

/// [`tilted_axis_gap_growth`] of labels that are shown.
pub fn label_gap_growth(style: &SupportTableStyle, font_size: f64, block_height: f64) -> f64 {
    if font_size <= 0.0 {
        return 0.0;
    }
    (block_height - font_size * style.label_max_lines).max(0.0)
}

/// `axis_offset` (`compile/support_table.py`): the gap from the plot's bottom edge to the bottom of the x axis a
/// bottom strip stands under, the labels' padding and their `label_max_lines` rows of `label_size`, then the axis
/// title's padding and size when one shows.
pub fn axis_offset(style: &SupportTableStyle, label_padding: f64, label_size: f64, title: Option<(f64, f64)>) -> f64 {
    let labels = if label_size > 0.0 { label_padding + label_size * style.label_max_lines } else { 0.0 };
    let title = title.filter(|(_, size)| *size > 0.0).map_or(0.0, |(padding, size)| padding + size);
    labels + title
}

/// Round-half-to-even, matching Python's `round()` — production's own
/// `_support_table_title_offset_correction` calls bare `round()`, which ties
/// to even, not Rust's `f64::round` (half-away-from-zero). Kept as its own
/// copy, same reasoning as `sizing.rs`'s and `table.rs`'s: each family module
/// keeps a private copy rather than reaching across module boundaries for
/// one three-line helper.
fn python_round(x: f64) -> f64 {
    let floor = x.floor();
    let diff = x - floor;
    if diff < 0.5 {
        floor
    } else if diff > 0.5 {
        floor + 1.0
    } else if (floor as i64) % 2 == 0 {
        floor
    } else {
        floor + 1.0
    }
}

/// Closed-form `title.offset` correction for a titled `position: top`
/// support_table strip — ports `support_table_attachment.py::
/// _support_table_title_offset_correction` (`:4425`); production writes
/// `title.offset = existing_offset + correction` once, at spec-build time
/// (`:4951-4962`), and renders once. Under
/// `autosize: pad`, the strip's own negative-y text marks
/// already grow the view-bounds top margin by their own ink
/// (`composed_ink_extent`, added separately at the `plot_top` call site) —
/// `title.offset` never reserves `strip_h` itself. It only needs
/// to cancel Vega's own title-baseline algebra (vega-scenegraph `text.js`'s
/// `offset()`: a "top"-baseline title's text sits `round(0.79 * font_size)`
/// px below its group's nominal top). The `11.0` constant is production's
/// own empirical measurement (not derived from Vega's source), verified
/// independent of strip height, series count and chart type at the three
/// font-size tiers the board renders at (14/18/24).
pub fn support_table_title_offset_correction(title_font_size: f64) -> f64 {
    11.0 - title_font_size + python_round(0.79 * title_font_size)
}

/// Union the composed strip's own text ink into `b`, in plot coordinates —
/// what Vega's autosize-pad bounds read above and beside the plot. The cells
/// anchor on the parent's x per S4, so the edge cell facing the aligned side
/// overhangs the plot by its full shaped width and joins the canvas
/// (`weekly_line`: 1200 marks + 46 cells + 25 stubs = 1271). The vertical
/// reach of the topmost row is what [`composed_ink_extent`] gives callers
/// that compose their margins term by term instead of from bounds.
pub fn composed_ink(
    b: &mut crate::vega_bounds::Bounds,
    rows: &[ComposedRow],
    style: &SupportTableStyle,
    ay_label_padding: f64,
    plot_w: f64,
    stubs_on_right: bool,
    origin_y: f64,
    axis_offset: f64,
) {
    let font_size = style.font.size_or(11.0);
    let (_, label_size) = label_font_resolved(style);
    let stub_align = if stubs_on_right { "left" } else { "right" };
    let stub_x = if stubs_on_right { plot_w + ay_label_padding } else { -ay_label_padding };
    for (i, row) in rows.iter().enumerate() {
        let y = origin_y + row_y_base(i, style, axis_offset);
        for cell in &row.cells {
            b.union(&crate::text_ink::text_ink(cell.x + row.dx, y, cell.w, font_size, "right", "middle"));
        }
        b.union(&crate::text_ink::text_ink(
            stub_x + row.stub_dx,
            y,
            row.label_w,
            label_size,
            stub_align,
            "middle",
        ));
    }
}

/// S8's strip term in the rail-concat arm's own `pane0_x2` union: how far
/// past `pane_w` the composed strip's own cells reach, in plot-local
/// coordinates (0 when every cell stays inside the pane) — an ink AMOUNT,
/// added to `pane_w` the same way the arm's mark-reach/label-overhang terms
/// are. Cells end at `cell.x + row.dx` and grow leftward, so only a column
/// centered near the plot's end reaches past it.
pub fn composed_right_overhang(rows: &[ComposedRow], pane_w: f64) -> f64 {
    rows.iter()
        .flat_map(|row| row.cells.iter().map(move |cell| cell.x + row.dx - pane_w))
        .fold(0.0_f64, f64::max)
}

/// How far the strip's cells reach left of the plot's origin: the widest cell's
/// width past its right edge (`cell.x + row.dx`), 0 when every cell stays
/// inside. The value axis's gutter holds it.
pub fn composed_left_overhang(rows: &[ComposedRow]) -> f64 {
    rows.iter()
        .flat_map(|row| row.cells.iter().map(move |cell| cell.w - (cell.x + row.dx)))
        .fold(0.0_f64, f64::max)
}

/// Emit the composed strip above the plot, in absolute canvas coordinates.
/// `origin` is the plot's top-left corner; rows sit at production's
/// `_row_y_pixel` offsets above it (`row_y_base`), painted at Vega's
/// middle-baseline shift.
///
/// S4: every cell ends at `x + dx` whichever side the value axis is on; the
/// stubs are what follow `stubs_on_right`: they start at
/// `plot_w + axis_y.labels.padding` on the right and end at
/// `−axis_y.labels.padding` on the left.
#[allow(clippy::too_many_arguments)]
pub fn composed_rows_nodes(
    rows: &[ComposedRow],
    style: &SupportTableStyle,
    ay_label_padding: f64,
    plot_w: f64,
    origin_x: f64,
    origin_y: f64,
    stubs_on_right: bool,
    axis_offset: f64,
    link: &dyn Fn(Option<&str>, Node) -> Node,
) -> Result<Vec<Node>, String> {
    // The row labels and dividers read no datum: on a linked chart each carries an undefined link.
    let undefined = Some(UNDEFINED_HREF);
    let font_family = style.font.family_or("sans-serif");
    let font_size = style.font.size_or(11.0);
    let font_color = style.font.color.as_deref().unwrap_or("#333");
    let font_weight = style.font.weight_str();
    let (label_family, label_size) = label_font_resolved(style);
    let label_color = style.label.font.color.as_deref().unwrap_or(font_color);
    let label_weight = style.label.font.weight_str();
    let baseline = measure::baseline_shift("middle", font_size);

    let mut out = Vec::new();
    if style.divider.line.visible {
        let y = origin_y + divider_y_base(style, axis_offset);
        out.push(link(undefined, divider_line(origin_x, y, origin_x + plot_w, y, &style.divider.line)));
    }
    let stub_anchor = if stubs_on_right { "start" } else { "end" };
    let stub_x = if stubs_on_right {
        origin_x + plot_w + ay_label_padding
    } else {
        origin_x - ay_label_padding
    };
    for (i, row) in rows.iter().enumerate() {
        let row_y = origin_y + row_y_base(i, style, axis_offset) + baseline;
        let mut cells = Vec::new();
        for (cell, copy_dx) in row.cells.iter().flat_map(|cell| row.copy_dx.iter().map(move |dx| (cell, dx))) {
            let text = Node::text(
                Role::Label,
                (origin_x + cell.x + row.dx + copy_dx, row_y),
                crate::contract::cell_label_attrs(&cell.aria)?
                    .set("text-anchor", "end")
                    .vega("font-family", font_family)
                    .num("font-size", font_size).quick_some("font-style", style.font.style.as_deref())
                    .set("font-weight", font_weight.clone())
                    .set("fill", font_color),
                cell.text.as_str(),
            );
            cells.push(link(cell.href.as_deref(), text));
        }
        out.push(crate::contract::mark_group("text", "strip", cells)?);
        let row_label_color = row.label_color.as_deref().unwrap_or(label_color);
        let stub = Node::text(Role::Label, (stub_x + row.stub_dx, row_y), Attrs::new().set("text-anchor", stub_anchor).vega("font-family", label_family).num("font-size", label_size).quick_some("font-style", style.label.font.style.as_deref()).set("font-weight", label_weight.clone()).set("fill", row_label_color), row.label.as_str());
        out.push(link(undefined, stub));
        if style.row.divider.visible && i + 1 < rows.len() {
            let y = origin_y + inter_row_y_base(i, style, axis_offset);
            out.push(link(undefined, divider_line(origin_x, y, origin_x + plot_w, y, &style.row.divider)));
        }
    }
    Ok(out)
}

/// Row-label font resolution shared by `build_rows`'s truncation measurement
/// and `render_rows`'s paint — a single source of truth so the two can never
/// diverge (measuring against one fallback family while painting another
/// would truncate to the wrong pixel width, or worse, measure a family
/// `face_for` can't find and error the whole render).
pub(crate) fn label_font_resolved(style: &SupportTableStyle) -> (&str, f64) {
    let body_family = style.font.family_or("sans-serif");
    let family = style.label.font.family.as_deref().unwrap_or(body_family);
    let size = style.label.font.size_or(style.font.size_or(11.0));
    (family, size)
}

/// Truncate `text` with a trailing ellipsis so it fits `LABEL_STUB_LIMIT_PX`
/// — port of Vega-Lite's `labelLimit` truncation on the row-label stub
/// (`_LABEL_STUB_LIMIT_PX`, `support_table_attachment.py:127`). `shaped`
/// selects the measurer: the composed arm truncates with the same
/// GPOS-shaped widths vl-convert's own labelLimit uses; the legacy splice
/// keeps raw advance sums (its pre-existing approximation).
fn truncate_label(
    fonts: &impl StripFonts,
    family: &str,
    size: f64,
    text: &str,
    shaped: bool,
) -> Result<String, String> {
    let measure = |t: &str| -> Result<f64, String> {
        if shaped { fonts.measure_shaped(t, family, size) } else { fonts.measure(t, family, size) }
    };
    if measure(text)? <= LABEL_STUB_LIMIT_PX {
        return Ok(text.to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    for n in (0..chars.len()).rev() {
        let candidate: String = chars[..n].iter().collect::<String>() + "…";
        if measure(&candidate)? <= LABEL_STUB_LIMIT_PX {
            return Ok(candidate);
        }
    }
    Ok("…".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bind::constants::SUPPORT_TABLE_MAX_X_TICKS;
    use bind::formats::ResolvedFormat;
    use bind::support_table::{parse_config, validate_against_data, visual_row_count};
    use chart_renderer::common::predefined_number_spec;

    /// A divider payload: a zero width stands for "not visible" here, since the
    /// engine now gates on `visible` and every theme carries a positive width.
    fn divider_json(width: f64) -> serde_json::Value {
        serde_json::json!({
            "visible": width > 0.0,
            "color": "#626366",
            "width": if width > 0.0 { width } else { 1.0 },
            "dasharray": null,
        })
    }

    fn style(padding_top: f64, padding_bottom: f64, row_pad_v: f64, divider_w: f64, rule_w: f64) -> SupportTableStyle {
        style_positioned(padding_top, padding_bottom, row_pad_v, divider_w, rule_w, "top")
    }

    fn style_positioned(
        padding_top: f64,
        padding_bottom: f64,
        row_pad_v: f64,
        divider_w: f64,
        rule_w: f64,
        position: &str,
    ) -> SupportTableStyle {
        serde_json::from_value(serde_json::json!({
            "font": {"family": "sans", "size": 11.0, "color": "#333"},
            "divider": {"gap": 4.0, "visible": divider_w > 0.0, "color": "#626366", "width": if divider_w > 0.0 { divider_w } else { 1.0 }, "dasharray": null},
            "row": {"padding": {"vertical": row_pad_v, "horizontal": 4.0}, "divider": divider_json(rule_w)},
            "label": {"font": {"family": "sans", "size": 11.0, "color": "#333"}},
            "padding_top": padding_top,
            "padding_bottom": padding_bottom,
            "label_max_lines": 2,
            "ribbon_color": "#999999",
            "position": position,
        }))
        .unwrap()
    }

    /// A composed row read the way these tests assert it: `(x, text, aria)` cells.
    #[derive(Debug)]
    struct TestRow {
        label: String,
        cells: Vec<(f64, String, String)>,
        label_color: Option<String>,
        series: Option<String>,
    }

    impl TestRow {
        fn painted(&self) -> Vec<(f64, String)> {
            self.cells.iter().map(|(x, text, _)| (*x, text.clone())).collect()
        }
    }

    /// The composed builder with every cell spelling its own full spec.
    #[allow(clippy::too_many_arguments)]
    fn build_rows(
        config: &SupportTableConfig,
        rows: &[serde_json::Map<String, Value>],
        x_field: &str,
        domain: &[String],
        x_positions: &[f64],
        fonts: &FontBook,
        style: &SupportTableStyle,
        color_field: Option<&str>,
        series_order: &[String],
        series_ink: &[String],
    ) -> Result<Vec<TestRow>, Diagnostic> {
        build_rows_composed( config, rows, x_field, domain, &centered(x_positions), fonts, style, color_field,
            series_order, series_ink, None, false)
        .map(|rows| {
            rows.into_iter()
                .map(|r| TestRow {
                    label: r.label,
                    cells: r.cells.into_iter().map(|c| (c.x, c.text, c.aria)).collect(),
                    label_color: r.label_color,
                    series: r.series,
                })
                .collect()
        })
    }

    /// Load the shipped fonts so `build_rows`'s label-truncation measurement
    /// has real font metrics — mirrors `bar.rs`'s `test_fonts()`.
    fn centered(xs: &[f64]) -> Vec<Column> {
        xs.iter().map(|&x| Column::centered(x)).collect()
    }

    fn test_fonts() -> FontBook {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let dir = format!("{manifest}/../../../src/dbt_charts/core/render/fonts");
        FontBook::load_dir(&dir).expect("test fonts load")
    }

    // Real font family present in InterVariable.ttf; "sans-serif" is skipped
    // by `face_for()` (mirrors `bar.rs`'s `TEST_FONT`).
    const TEST_FONT: &str = "'Inter Variable', Inter, sans-serif";

    /// A row label cut to fit is given the unit its kept text is missing, not the unit the
    /// whole name was missing: a `$` past the cut is named again after it.
    #[test]
    fn a_cut_row_label_never_loses_a_unit_named_past_the_cut() {
        let lines = EntryLines {
            spec: Some("$.3~s".to_string()),
            lines: Vec::new(),
            numerals: Some(StripNumerals::for_values(&[412_000.0, 388_000.0], "$.3~s").unwrap()),
            nums: Vec::new(),
            ribbons: Vec::new(),
        };
        let stub = stub(&lines.numerals, &test_fonts(), TEST_FONT, 11.0, "Pipeline value across every region in $").unwrap();
        assert!(stub.contains('\u{2026}') && stub.ends_with(", $K"), "{stub}");
    }

    /// `build_rows`'s style param needs a full `SupportTableStyle` (not just the
    /// label font) since `label_font_resolved` falls back to the body font.
    fn label_style() -> SupportTableStyle {
        serde_json::from_value(serde_json::json!({
            "font": {"family": TEST_FONT, "size": 11.0, "color": "#333"},
            "divider": {"gap": 4.0, "visible": false, "color": "#626366", "width": 1.0, "dasharray": null},
            "row": {"padding": {"vertical": 2.0, "horizontal": 4.0}, "divider": divider_json(0.0)},
            "label": {"font": {"family": TEST_FONT, "size": 11.0}},
            "padding_top": 8.0,
            "padding_bottom": 4.0,
            "label_max_lines": 2,
            "ribbon_color": "#999999",
            "position": "top",
        }))
        .unwrap()
    }

    /// Pins production's own measured formula: weekly_bar (3 rows, no
    /// divider, no inter-row rule, padding_top=8, padding_bottom=4, row
    /// vertical padding=2) reserves exactly 66px — verified against a real
    /// render (`support_table_attachment.support_table_strip_height`).
    #[test]
    fn strip_height_matches_production_measured_value() {
        let s = style(8.0, 4.0, 2.0, 0.0, 0.0);
        assert_eq!(strip_height(&s, 3), 66.0);
    }

    #[test]
    fn strip_height_includes_divider_and_inter_row_rule() {
        let s = style(8.0, 4.0, 2.0, 1.0, 1.0);
        // row_h = 18; divider = 1 + 4 = 5; inter_row = 1 * (3-1) = 2
        // total = 8 + 5 + 18*3 + 2 + 4 = 73
        assert_eq!(strip_height(&s, 3), 73.0);
    }

    #[test]
    fn the_divider_reserves_its_own_gap_before_the_first_row() {
        let mut s = style(8.0, 4.0, 2.0, 1.0, 0.0);
        s.divider.gap = 9.0;
        // divider = 1 + 9; padding_top 8 + 10 + one 18px row + padding_bottom 4
        assert_eq!(strip_height(&s, 1), 8.0 + 10.0 + 18.0 + 4.0);
    }

    /// `_strip_height`/`_row_y_pixel` gate on `visible`, never on `width`: a
    /// hidden divider keeps its theme width and reserves nothing.
    #[test]
    fn a_hidden_divider_reserves_no_strip_space_whatever_its_width() {
        let mut s = style(8.0, 4.0, 2.0, 3.0, 3.0);
        s.divider.line.visible = false;
        s.row.divider.visible = false;
        // padding_top + 3 rows of 18 + padding_bottom, no divider band, no inter-row.
        assert_eq!(strip_height(&s, 3), 8.0 + 54.0 + 4.0);
        assert_eq!(row_y_base(1, &s, 0.0), -(4.0 + 18.0 + 9.0));
    }

    /// `_divider_mark`: color and width from the divider, `strokeDash` as the
    /// comma-joined pattern Vega serializes; a solid divider adds no dash.
    #[test]
    fn a_strip_line_carries_the_dividers_color_width_and_vega_dash() {
        let dashed: Divider = serde_json::from_value(serde_json::json!(
            {"visible": true, "color": "#cc7700", "width": 2.0, "dasharray": "6 3.5"}
        ))
        .unwrap();
        // 100px holds 11 periods less the last gap: the authored 6,3.5 scaled by 100/101.
        assert_eq!(
            print::print(&[divider_line(10.0, 20.0, 110.0, 20.0, &dashed)]),
            "<line x1=\"10\" y1=\"20\" x2=\"110\" y2=\"20\" \
             stroke=\"#cc7700\" stroke-width=\"2\" stroke-dasharray=\"5.9405940594059405,3.4653465346534653\"/>"
        );
        let solid = Divider { dasharray: None, ..dashed };
        assert!(!print::print(&[divider_line(0.0, 0.0, 1.0, 0.0, &solid)]).contains("dasharray"));
    }

    #[test]
    fn a_dasharray_that_is_not_numbers_refuses_by_name() {
        let err = serde_json::from_value::<Divider>(serde_json::json!(
            {"visible": true, "color": "red", "width": 1.0, "dasharray": "dashed"}
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("dasharray must be space-joined numbers"), "{err}");
    }

    #[test]
    fn a_divider_missing_visible_refuses_by_name() {
        let err = serde_json::from_value::<Divider>(serde_json::json!(
            {"color": "red", "width": 1.0, "dasharray": null}
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("missing field `visible`"), "{err}");
    }

    /// Pinned against the corpus values: `weekly_bar`/`weekly_line` (18px
    /// title) and `weekly_bar_grouped` (a taller per_series strip, also 18px
    /// title) all land on `title.offset` 17 — `existing_offset` (10, the
    /// theme offset) + this function's `correction(18)` — independent of
    /// strip height.
    #[test]
    fn support_table_title_offset_correction_matches_production_probe() {
        assert_eq!(support_table_title_offset_correction(18.0), 7.0);
        assert_eq!(10.0 + support_table_title_offset_correction(18.0), 17.0);
    }

    /// The other two width-tier font sizes the board renders at, so a
    /// change that only happens to work at 18px doesn't silently regress.
    #[test]
    fn support_table_title_offset_correction_tracks_other_font_tiers() {
        assert_eq!(support_table_title_offset_correction(14.0), 8.0);
        assert_eq!(support_table_title_offset_correction(24.0), 6.0);
    }

    #[test]
    fn parse_config_accepts_a_normal_per_series_entry() {
        let v = serde_json::json!({"entries": [{"per_series": "revenue", "format": ",d"}]});
        let config = parse_config(&v, "bar").unwrap();
        assert_eq!(config.entries[0].per_series.as_deref(), Some("revenue"));
    }

    /// A `by_measure` entry is one row reading the column directly, headed by
    /// the raw column name unless it authors a label.
    #[test]
    fn a_by_measure_entry_is_a_source_row_headed_by_the_column() {
        let v = serde_json::json!({"entries": [
            {"per_series": "edge_share", "by_measure": true, "format": ",d"},
            {"per_series": "edge_share", "by_measure": true, "label": "Edge", "format": ",d"},
        ]});
        let config = parse_config(&v, "bar").unwrap();
        assert_eq!(config.entries[0].source.as_deref(), Some("edge_share"));
        assert_eq!(config.entries[0].per_series, None);
        assert_eq!(config.entries[0].label.as_deref(), Some("edge_share"));
        assert_eq!(config.entries[1].label.as_deref(), Some("Edge"));
        assert_eq!(visual_row_count(&config, 0).unwrap(), 2);
    }

    #[test]
    fn visual_row_count_expands_a_per_series_entry_by_series_count() {
        let config = SupportTableConfig::new(vec![
                SupportTableEntry {
                    source: None,
                    aggregate: None,
                    format: Some(",d".into()),
                    label: None,
                    per_series: Some("revenue".into()),
                    by_measure: false,
                    percent: false,
                    ink: None,
                },
                SupportTableEntry {
                    source: Some("revenue".into()),
                    aggregate: Some("sum".into()),
                    format: Some(",d".into()),
                    label: Some("Total".into()),
                    per_series: None,
                    by_measure: false,
                    percent: false,
                    ink: None,
                },
            ]);
        assert_eq!(visual_row_count(&config, 3).unwrap(), 4, "3 series rows + 1 aggregate row");
    }

    #[test]
    fn visual_row_count_refuses_a_per_series_entry_with_no_series_count() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: None,
                aggregate: None,
                format: Some(",d".into()),
                label: None,
                per_series: Some("revenue".into()),
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let err = visual_row_count(&config, 0).unwrap_err();
        assert!(err.contains("series_count"), "names the missing input: {err}");
    }

    /// A `source:` row whose resolve baked an ink paints its label in it: with the
    /// legend hidden the label is what names the series.
    #[test]
    fn a_source_row_label_takes_its_baked_ink() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: None,
                format: Some(",d".into()),
                label: None,
                per_series: None,
                by_measure: false,
                percent: false,
                ink: Some("#123456".into()),
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "revenue": 100.0}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let out =
            build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap();
        assert_eq!(out[0].label_color.as_deref(), Some("#123456"));
    }

    #[test]
    fn build_rows_refuses_a_per_series_entry_with_no_color_field() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: None,
                aggregate: None,
                format: Some(",d".into()),
                label: None,
                per_series: Some("revenue".into()),
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "revenue": 10.0}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let err = build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[])
            .unwrap_err();
        assert!(err.contains("per_series"), "names the unsupported shape: {err}");
        assert!(err.contains("color"), "names the missing input: {err}");
    }

    /// The legacy splice arm expands a `per_series:` entry too — every cell
    /// formats its full spec (no `StripNumerals` declare-once affix on this
    /// path, see the module doc).
    #[test]
    fn build_rows_expands_a_per_series_entry_one_row_per_series() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: None,
                aggregate: None,
                format: Some(",d".into()),
                label: None,
                per_series: Some("revenue".into()),
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "category": "A", "revenue": 100.0})
                .as_object()
                .unwrap()
                .clone(),
            serde_json::json!({"week": "2024-01-01", "category": "B", "revenue": 50.0})
                .as_object()
                .unwrap()
                .clone(),
        ];
        let domain = vec!["2024-01-01".to_string()];
        let series_order = vec!["A".to_string(), "B".to_string()];
        let series_ink = vec!["#111111".to_string(), "#222222".to_string()];
        let out = build_rows(
            &config,
            &rows,
            "week",
            &domain,
            &[10.0],
            &test_fonts(),
            &label_style(),
            Some("category"),
            &series_order,
            &series_ink,
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].label, "A");
        assert_eq!(out[0].painted(), vec![(10.0, "100".to_string())]);
        assert_eq!(out[0].label_color.as_deref(), Some("#111111"));
        assert_eq!(out[1].label, "B");
        assert_eq!(out[1].painted(), vec![(10.0, "50".to_string())]);
        assert_eq!(out[1].label_color.as_deref(), Some("#222222"));
    }

    #[test]
    fn build_rows_aggregates_multiple_rows_per_x() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: Some("sum".into()),
                format: Some(ResolvedFormat { raw: Some("currency_whole".into()), ..ResolvedFormat::from("$,.0f") }),
                label: Some("Total".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "revenue": 100.0}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-01", "revenue": 50.0}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-08", "revenue": 20.0}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let strip_rows =
            build_rows(&config, &rows, "week", &domain, &[10.0, 20.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap();
        assert_eq!(strip_rows.len(), 1);
        assert_eq!(strip_rows[0].painted(), vec![(10.0, "150".to_string()), (20.0, "20".to_string())]);
    }

    #[test]
    fn build_rows_defaults_label_to_sentence_cased_source() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("avg_order_revenue".into()),
                aggregate: None,
                format: Some(",d".into()),
                label: None,
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "avg_order_revenue": 42.0}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let strip_rows =
            build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap();
        // Sentence-cased ("Avg order revenue") overruns `LABEL_STUB_LIMIT_PX`
        // (80px) at real Inter Variable 11px metrics, so this also exercises
        // `truncate_label` on a realistic corpus label — exact expected
        // string, not just "ends with … and fits" (see the truncation test
        // above for why an exact pin matters).
        assert_eq!(strip_rows[0].label, "Avg order rev…");
    }

    #[test]
    fn build_rows_renders_unformatted_when_format_absent() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("units".into()),
                aggregate: None,
                format: None,
                label: Some("Units".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "units": 150.0}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let strip_rows =
            build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap();
        assert_eq!(strip_rows[0].painted(), vec![(10.0, "150".to_string())]);
    }




    /// Regression: `count`/`count_distinct` must count matching *rows*, not
    /// filter to numeric values first — a text column used to collapse to
    /// an empty numeric vec and paint every cell "-".
    #[test]
    fn count_and_count_distinct_work_on_non_numeric_columns() {
        let config = SupportTableConfig::new(vec![
                SupportTableEntry {
                    source: Some("product".into()),
                    aggregate: Some("count".into()),
                    format: Some(",d".into()),
                    label: Some("Count".into()),
                    per_series: None,
                    by_measure: false,
                    percent: false,
                    ink: None,
                },
                SupportTableEntry {
                    source: Some("product".into()),
                    aggregate: Some("count_distinct".into()),
                    format: Some(",d".into()),
                    label: Some("Distinct".into()),
                    per_series: None,
                    by_measure: false,
                    percent: false,
                    ink: None,
                },
            ]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "product": "Alpha"}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-01", "product": "Alpha"}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-01", "product": "Beta"}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string()];
        let strip_rows =
            build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap();
        assert_eq!(strip_rows[0].painted(), vec![(10.0, "3".to_string())]);
        assert_eq!(strip_rows[1].painted(), vec![(10.0, "2".to_string())]);
    }


    /// A bare number cell paints the way JavaScript spells it, exponent form
    /// past `1e21` and below `1e-6`.
    #[test]
    fn an_unformatted_number_cell_paints_as_javascript_spells_it() {
        assert_eq!(format_cell(Some(&CellValue::Num(2.5e-7)), None).unwrap(), "2.5e-7");
        assert_eq!(format_cell(Some(&CellValue::Num(1.5e20)), None).unwrap(), "150000000000000000000");
    }

    /// Deletion counterfactual: without the fix, `format_cell` swallows a
    /// d3rs format error into `"-"`, indistinguishable from missing data.
    #[test]
    fn format_cell_propagates_format_errors_instead_of_swallowing() {
        let err = format_cell(Some(&CellValue::Num(5.0)), Some("not-a-real-spec")).unwrap_err();
        assert!(err.contains("not-a-real-spec"));
    }

    /// HIGH: a bare `source:` entry with no baked `format` over a text
    /// column paints the strings verbatim, matching production's
    /// `_vl_format_calc` with `format_spec is None` (a string is *valid* and
    /// painted as-is, not "-"). Mutation counterfactual: reverting
    /// `entry_values`'s source branch to `and_then(Value::as_f64)` (the old
    /// numeric-only filter) drops every string value and fails this.
    #[test]
    fn source_entry_without_format_renders_text_column_verbatim() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("product".into()),
                aggregate: None,
                format: None,
                label: Some("Product".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "product": "Alpha"}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-08", "product": "Beta"}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let strip_rows =
            build_rows(&config, &rows, "week", &domain, &[10.0, 20.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap();
        assert_eq!(
            strip_rows[0].painted(),
            vec![(10.0, "Alpha".to_string()), (20.0, "Beta".to_string())],
            "text values painted verbatim, not '-'"
        );
    }

    /// HIGH: a bare `source:` entry with no baked `format` must never coerce
    /// a numeric-*looking* string — production's `isNumber` guard
    /// (`_vl_format_calc`) is a `typeof` test, so `"007"`/`"1.10"`/`"1e3"`
    /// stay exactly as authored, never re-parsed and re-stringified.
    /// Mutation counterfactual: reverting `entry_values`'s bare-source match
    /// back to `coerce_numeric(raw)` (parsing any numeric-looking string)
    /// turns `"007"` into `"7"`/"7"-ish output and fails every assertion.
    #[test]
    fn source_entry_without_format_never_coerces_numeric_looking_strings() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("code".into()),
                aggregate: None,
                format: None,
                label: Some("Code".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "code": "007"}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-08", "code": "1.10"}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-15", "code": "1e3"}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string(), "2024-01-15".to_string()];
        let strip_rows = build_rows(&config, &rows, "week", &domain, &[10.0, 20.0, 30.0], &test_fonts(), &label_style(), None, &[], &[])
            .unwrap();
        assert_eq!(
            strip_rows[0].painted(),
            vec![(10.0, "007".to_string()), (20.0, "1.10".to_string()), (30.0, "1e3".to_string())],
            "numeric-looking strings painted exactly as authored, never re-parsed: {:?}",
            strip_rows[0].painted()
        );
    }

    /// A bare `source:` entry with a baked `format` over a non-number raises
    /// production's code, never a silent text fallback that ignores the format;
    /// a boolean is no number either.
    #[test]
    fn source_entry_with_format_over_non_numeric_value_errors() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: None,
                format: Some(",d".into()),
                label: Some("Revenue".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "revenue": "not-a-number"}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let err = build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap_err();
        assert_eq!(err.code, "ERR-SUPPORT-TABLE-FORMAT-NOT-NUMERIC");
        assert_eq!(err.params["source"], serde_json::json!("revenue"));
        assert_eq!(err.params["format_spec"], serde_json::json!(",d"));
        assert_eq!(err.params["value"], serde_json::json!("not-a-number"));

        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "revenue": true}).as_object().unwrap().clone()];
        let err = build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap_err();
        assert_eq!(err.params["value"], serde_json::json!(true));
    }

    /// HIGH: a non-numeric value under a numeric aggregate is a query
    /// authoring error in production (`_aggregate_by_x` lets `float()`
    /// raise) — this must surface as a named `Err`, not silently reduce over
    /// the numeric subset. Mutation counterfactual: reverting the reduce
    /// branch to `filter_map(... .and_then(Value::as_f64))` drops "Alpha"
    /// and returns `Ok` with a sum of only the numeric rows.
    #[test]
    fn aggregate_over_non_numeric_value_errors_instead_of_dropping_it() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: Some("sum".into()),
                format: None,
                label: Some("Total".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "revenue": 100.0}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-01", "revenue": "Alpha"}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string()];
        let err = build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap_err();
        assert!(err.contains("revenue") && err.contains("sum"), "names the source and op: {err}");
    }

    /// HIGH: a bare `source:` entry is ambiguous when the query returns
    /// multiple rows per x — production raises `ERR-INPUT-INVALID` naming
    /// `aggregate: sum` as the fix; this renderer's own resolved payload
    /// never passed through that check (it lives only in the Vega-Lite
    /// emission pass this renderer replaces), so `build_rows` must check it
    /// itself rather than silently showing whichever row came last.
    #[test]
    fn bare_source_entry_over_multi_row_per_x_errors() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: None,
                format: None,
                label: Some("Revenue".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "category": "A", "revenue": 100.0})
                .as_object()
                .unwrap()
                .clone(),
            serde_json::json!({"week": "2024-01-01", "category": "B", "revenue": 200.0})
                .as_object()
                .unwrap()
                .clone(),
        ];
        let domain = vec!["2024-01-01".to_string()];
        let err = build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap_err();
        assert!(err.contains("revenue") && err.contains("aggregate"), "names the fix: {err}");
    }

    /// HIGH: an entry referencing a column absent from the query output must
    /// error, not silently paint every cell "-" (production's
    /// `validate_support_table_against_data` source-column-presence check).
    #[test]
    fn entry_source_column_absent_from_rows_errors() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("nonexistent_column".into()),
                aggregate: None,
                format: None,
                label: Some("Missing".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "revenue": 100.0}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let err = build_rows(&config, &rows, "week", &domain, &[10.0], &test_fonts(), &label_style(), None, &[], &[]).unwrap_err();
        assert!(err.contains("nonexistent_column"), "names the missing column: {err}");
    }

    /// HIGH: an ordinal/nominal x past the tick cap must hard-error
    /// (production's fail-closed cap, `chart_support_table_max_x_ticks`) rather
    /// than silently paint an unbounded number of cells.
    #[test]
    fn x_domain_past_the_tick_cap_errors() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: None,
                format: None,
                label: Some("Revenue".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let n = SUPPORT_TABLE_MAX_X_TICKS + 1;
        let rows: Vec<serde_json::Map<String, Value>> = (0..n)
            .map(|i| serde_json::json!({"week": format!("2024-{i:03}"), "revenue": 1.0}).as_object().unwrap().clone())
            .collect();
        let domain: Vec<String> = (0..n).map(|i| format!("2024-{i:03}")).collect();
        let x_positions: Vec<f64> = (0..n).map(|i| i as f64).collect();
        let err =
            build_rows(&config, &rows, "week", &domain, &x_positions, &test_fonts(), &label_style(), None, &[], &[]).unwrap_err();
        assert!(err.contains(&SUPPORT_TABLE_MAX_X_TICKS.to_string()), "names the cap: {err}");
    }

    /// MEDIUM: the row-label stub caps at `LABEL_STUB_LIMIT_PX`, matching
    /// Vega-Lite's `labelLimit` truncation (`_LABEL_STUB_LIMIT_PX` in
    /// production) — a long authored `label:` must not overrun the gutter.
    #[test]
    fn build_rows_truncates_a_label_past_the_stub_limit() {
        let config = SupportTableConfig::new(vec![SupportTableEntry {
                source: Some("revenue".into()),
                aggregate: None,
                format: None,
                label: Some("A Very Long Row Label That Overruns The Gutter Width".into()),
                per_series: None,
                by_measure: false,
                percent: false,
                ink: None,
            }]);
        let rows: Vec<serde_json::Map<String, Value>> =
            vec![serde_json::json!({"week": "2024-01-01", "revenue": 1.0}).as_object().unwrap().clone()];
        let domain = vec!["2024-01-01".to_string()];
        let fonts = test_fonts();
        let strip_rows = build_rows(&config, &rows, "week", &domain, &[10.0], &fonts, &label_style(), None, &[], &[]).unwrap();
        // Exact truncation point (not just "ends with … and fits") — pins
        // where `truncate_label`'s binary-search-from-the-end actually
        // lands against real Inter Variable metrics at 11px, so a change to
        // the truncation algorithm that still "fits" but truncates at a
        // different length is caught.
        assert_eq!(strip_rows[0].label, "A Very Long …");
        assert!(
            fonts.measure(&strip_rows[0].label, TEST_FONT, 11.0).unwrap() <= LABEL_STUB_LIMIT_PX,
            "fits the stub limit: {:?}",
            strip_rows[0].label
        );
    }

    fn tilt_labels(visible: bool) -> crate::chrome::axis_labels::AxisLabels {
        serde_json::from_value(serde_json::json!({
            "font": {"family": "Inter", "size": 11.0, "weight": "400"},
            "visible": visible,
        }))
        .expect("axis labels parse")
    }

    /// The baked gap reserves `label_max_lines` flat rows; only the label block
    /// beyond them grows it, hidden labels reserve nothing, flat labels fit.
    #[test]
    fn the_axis_gap_grows_by_the_tilted_block_beyond_the_reserved_rows() {
        let style = style_positioned(8.0, 4.0, 2.0, 0.0, 0.0, "bottom");
        let reserved = 11.0 * style.label_max_lines;
        let block = |w: f64, angle: f64| crate::plot::tilt::label_block_height(w, 11.0, angle);
        let growth = tilted_axis_gap_growth(&style, &tilt_labels(true), 11.0, block(60.0, 45.0));
        assert!((growth - (block(60.0, 45.0) - reserved)).abs() < 1e-9, "{growth}");
        assert_eq!(tilted_axis_gap_growth(&style, &tilt_labels(true), 11.0, block(5.0, 45.0)), 0.0, "a short label fits the rows");
        assert_eq!(tilted_axis_gap_growth(&style, &tilt_labels(true), 11.0, block(60.0, 0.0)), 0.0, "flat labels fit");
        assert_eq!(tilted_axis_gap_growth(&style, &tilt_labels(false), 11.0, block(60.0, 45.0)), 0.0, "hidden labels reserve nothing");
    }

    /// `axis_offset`: the label rows' room, then the axis title's when one shows; hidden text reserves nothing.
    #[test]
    fn a_bottom_strips_axis_offset_sums_the_visible_label_and_title_room() {
        let style = style_positioned(8.0, 4.0, 2.0, 0.0, 0.0, "bottom");
        let cases = [
            ("labels alone", axis_offset(&style, 6.0, 11.0, None), 6.0 + 11.0 * style.label_max_lines),
            ("labels and title", axis_offset(&style, 6.0, 11.0, Some((4.0, 12.0))), 6.0 + 11.0 * style.label_max_lines + 16.0),
            ("a zero-size title shows nothing", axis_offset(&style, 6.0, 11.0, Some((4.0, 0.0))), 6.0 + 11.0 * style.label_max_lines),
            ("zero-size labels reserve nothing", axis_offset(&style, 6.0, 0.0, Some((4.0, 12.0))), 16.0),
        ];
        for (name, got, want) in cases {
            assert!((got - want).abs() < 1e-9, "{name}: {got} not {want}");
        }
    }

    /// S4: every cell ends at `band_center + dx` on either value axis; only the
    /// stub follows the side — past `plot_w + axis_y.labels.padding` on the
    /// right, `-padding` on the left.
    #[test]
    fn composed_cells_end_at_one_edge_and_stubs_follow_the_axis_side() {
        let s = style(8.0, 4.0, 2.0, 0.0, 0.0);
        let rows = vec![ComposedRow {
            label: "Revenue".into(),
            label_w: 40.0,
            cells: vec![ComposedCell { x: 50.0, text: "$1".into(), w: 12.0, align_dx: 0.0, aria: String::new(), href: None }],
            dx: 7.0,
            label_color: None,
            stub_dx: 0.0,
            series: None,
            copy_dx: vec![0.0],
        }];
        let attr = |svg: &str, tag: &str, name: &str| -> String {
            let idx = svg.find(&format!(">{tag}<")).unwrap();
            let start = svg[..idx].rfind("<text").unwrap();
            svg[start..idx].split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap().to_string()
        };

        let right = print::print(&composed_rows_nodes(&rows, &s, 6.0, 100.0, 200.0, 300.0, true, 0.0, &|_, node| node).unwrap());
        assert_eq!(attr(&right, "$1", "text-anchor"), "end");
        assert_eq!(attr(&right, "$1", "x"), "257", "cell right-aligned at center + dx");
        assert_eq!(attr(&right, "Revenue", "text-anchor"), "start");
        assert_eq!(attr(&right, "Revenue", "x"), "306", "stub past plot_w + padding");

        let left = print::print(&composed_rows_nodes(&rows, &s, 6.0, 100.0, 200.0, 300.0, false, 0.0, &|_, node| node).unwrap());
        assert_eq!(attr(&left, "$1", "text-anchor"), "end", "a left axis right-aligns its cells too");
        assert_eq!(attr(&left, "$1", "x"), "257");
        assert_eq!(attr(&left, "Revenue", "text-anchor"), "end");
        assert_eq!(attr(&left, "Revenue", "x"), "194", "stub left of the plot by padding");
    }

    /// One band, one right edge: whichever side the value axis is on, every cell
    /// of every row ends at the same x, the declaring anchor included, and no
    /// cell carries a pad space.
    #[test]
    fn every_cells_digits_end_at_one_right_edge_with_no_pad_spaces_and_the_unit_hangs() {
        let domain: Vec<String> = ["2024-01-01", "2024-01-08", "2024-01-15"].map(String::from).to_vec();
        let rows: Vec<serde_json::Map<String, Value>> = domain
            .iter()
            .zip([(279_890.0, 9_511.0, 0.032), (283_211.0, 9_624.0, 0.033), (278_100.0, 10_302.0, 0.0334)])
            .map(|(d, (rev, units, share))| serde_json::json!({"week": d, "rev": rev, "units": units, "share": share}).as_object().unwrap().clone())
            .collect();
        let entry = |source: &str, format: ResolvedFormat| SupportTableEntry { format: Some(format), ..source_entry(source) };
        let config = SupportTableConfig::new(vec![
                entry("rev", house("currency_compact")),
                entry("units", house("compact")),
                entry("share", ResolvedFormat::from(".1%")),
            ]);
        let out = build_rows_composed( &config, &rows, "week", &domain, &centered(&[40.0, 120.0, 200.0]), &test_fonts(), &label_style(), None, &[], &[], None, true)
        .unwrap();
        for row in &out {
            for cell in &row.cells {
                assert!(!cell.text.contains(['\u{2007}', '\u{2008}', '\u{200b}']), "{:?} carries a pad", cell.text);
            }
        }
        let s = label_style();
        for stubs_on_right in [true, false] {
            let svg = print::print(&composed_rows_nodes(&out, &s, 6.0, 240.0, 0.0, 0.0, stubs_on_right, 0.0, &|_, node| node).unwrap());
            let cells: Vec<(f64, String)> = svg
                .split("<g class=\"mark-text role-mark strip\"")
                .skip(1)
                .flat_map(|group| group.split("</g>").next().unwrap().split("<text ").skip(1))
                .map(|tag| {
                    let attr = |name: &str| tag.split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap().to_string();
                    (attr("x").parse::<f64>().unwrap(), attr("text-anchor"))
                })
                .collect();
            assert_eq!(cells.len(), 9);
            assert!(cells.iter().all(|(_, anchor)| anchor == "end"), "stubs_on_right {stubs_on_right}: {cells:?}");
            for band in 0..3 {
                let edges: Vec<f64> = (0..3).map(|row| cells[row * 3 + band].0).collect();
                assert!(edges.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01), "band {band} digit edges differ: {edges:?}");
            }
        }
        // A row's cells carry no unit: the row label names it.
        assert_eq!(out[0].cells[0].text, "280");
        assert_eq!(out[0].label, "rev, $K");
    }

    fn per_series_config(label: Option<&str>) -> SupportTableConfig {
        SupportTableConfig::new(vec![SupportTableEntry {
                source: None,
                aggregate: None,
                format: Some(",d".into()),
                label: label.map(str::to_string),
                per_series: Some("revenue".into()),
                by_measure: false,
                percent: false,
                ink: None,
            }])
    }

    fn per_series_rows() -> Vec<serde_json::Map<String, Value>> {
        vec![
            serde_json::json!({"week": "2024-01-01", "category": "A", "revenue": 100.0})
                .as_object()
                .unwrap()
                .clone(),
            serde_json::json!({"week": "2024-01-01", "category": "B", "revenue": 50.0})
                .as_object()
                .unwrap()
                .clone(),
            serde_json::json!({"week": "2024-01-08", "category": "A", "revenue": 20.0})
                .as_object()
                .unwrap()
                .clone(),
            // No row for B at 2024-01-08 — that cell must render "-".
        ]
    }

    /// One row per series in `series_order`, each cell the SUM of
    /// `per_series` grouped by (x, color), skipping a null (x, series) pair
    /// — `_per_series_row_layers`, support_table_attachment.py:1387-1426.
    /// The row label is always the series name — `entry.label` (authored
    /// here as "Ignored") is never read on this path.
    #[test]
    fn build_rows_composed_expands_a_per_series_entry_one_row_per_series() {
        let config = per_series_config(Some("Ignored"));
        let rows = per_series_rows();
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let series_order = vec!["A".to_string(), "B".to_string()];
        let series_ink = vec!["#111111".to_string(), "#222222".to_string()];
        let out = build_rows_composed(
            &config,
            &rows,
            "week",
            &domain,
            &centered(&[10.0, 20.0]),
            &test_fonts(),
            &label_style(),
            Some("category"),
            &series_order,
            &series_ink, None, false)
        .unwrap();
        assert_eq!(out.len(), 2, "one row per series, not one row per entry");
        assert_eq!(out[0].label, "A");
        assert_eq!(out[0].label_color.as_deref(), Some("#111111"));
        assert_eq!(
            out[0].cells.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
            vec!["100".to_string(), "20".to_string()]
        );
        assert_eq!(out[1].label, "B");
        assert_eq!(out[1].label_color.as_deref(), Some("#222222"));
        assert_eq!(
            out[1].cells.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
            vec!["50".to_string(), "-".to_string()],
            "B has no row at 2024-01-08 — that cell dashes rather than reading 0"
        );
    }

    /// dx is shared across the WHOLE per_series block — `_compute_support_
    /// table_entry_dx` is per ENTRY, fed by the pooled sum-per-(x,series)
    /// width measurement (`_aggregate_by_x_and_color`,
    /// support_table_attachment.py:2121-2145) — not recomputed per row off
    /// only that row's own cells.
    #[test]
    fn build_rows_composed_per_series_dx_is_pooled_across_every_row_in_the_block() {
        let config = per_series_config(None);
        let rows = per_series_rows();
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let series_order = vec!["A".to_string(), "B".to_string()];
        let series_ink = vec!["#111111".to_string(), "#222222".to_string()];
        let fonts = test_fonts();
        let out = build_rows_composed(
            &config,
            &rows,
            "week",
            &domain,
            &centered(&[10.0, 20.0]),
            &fonts,
            &label_style(),
            Some("category"),
            &series_order,
            &series_ink, None, false)
        .unwrap();
        let expected_max_bare = ["100", "20", "50"]
            .iter()
            .map(|t| fonts.measure(t, TEST_FONT, 11.0).unwrap())
            .fold(0.0_f64, f64::max);
        assert_eq!(out[0].dx, expected_max_bare / 2.0);
        assert_eq!(out[1].dx, out[0].dx, "the block shares one dx, not one per row");
    }

    fn source_entry(source: &str) -> SupportTableEntry {
        SupportTableEntry {
            source: Some(source.into()),
            aggregate: None,
            format: Some(",d".into()),
            label: Some(source.into()),
            per_series: None,
            by_measure: false,
            percent: false,
            ink: None,
        }
    }

    /// The numbers under one band form one column: every row's lane is the
    /// widest cell of any row, so their right edges share one x.
    #[test]
    fn rows_of_different_widths_share_one_lane_per_band() {
        let config = SupportTableConfig::new(vec![source_entry("big"), source_entry("small")]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "big": 1234567.0, "small": 5.0}).as_object().unwrap().clone(),
            serde_json::json!({"week": "2024-01-08", "big": 7.0, "small": 8.0}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let fonts = test_fonts();
        let out = build_rows_composed( &config, &rows, "week", &domain, &centered(&[10.0, 20.0]), &fonts, &label_style(), None, &[], &[], None, false)
        .unwrap();
        assert_eq!(out[0].dx, out[1].dx, "one lane for the column, not one per row");
        let widest = fonts.measure("1,234,567", TEST_FONT, 11.0).unwrap();
        assert_eq!(out[1].dx, widest / 2.0, "the lane is the widest cell of any row");
    }

    /// A strip has one cell width: the widest text before any trailing unit of every
    /// value of every row (the anchor's `$` counts) plus one unit slot, the widest
    /// unit. Each cell is centered on its column, so a row's digits end at the cell's
    /// right edge less the slot, with or without a band under it.
    #[test]
    fn one_cell_width_centers_every_row_on_its_column() {
        let config = SupportTableConfig::new(vec![
                SupportTableEntry { format: Some(house("currency_compact")), ..source_entry("rev") },
                SupportTableEntry { format: Some(",d".into()), ..source_entry("units") },
            ]);
        let rows: Vec<serde_json::Map<String, Value>> = [("2024-01-01", 279_890.0, 283.0), ("2024-01-08", 283_211.0, 9.0)]
            .iter()
            .map(|(d, rev, units)| serde_json::json!({"week": d, "rev": rev, "units": units}).as_object().unwrap().clone())
            .collect();
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let out = build_rows_composed( &config, &rows, "week", &domain, &centered(&[10.0, 20.0]), &test_fonts(), &label_style(), None, &[], &[], None, true)
        .unwrap();
        let anchor = &out[0].cells[0];
        assert_eq!(anchor.text, "280");
        let digits = anchor.w;
        assert_eq!(out[0].dx, out[1].dx, "one cell width for the strip");
        assert!((out[0].dx - digits / 2.0).abs() < 0.01, "dx {} vs {}", out[0].dx, digits / 2.0);
    }

    /// A column aligns as its axis label does: the cell under a label flushed to the
    /// plot's start begins at the label's x, the one under a label flushed to its end
    /// ends there, and every other cell centers on its label.
    #[test]
    fn a_cell_aligns_on_its_column_as_the_columns_axis_label_does() {
        let config = SupportTableConfig::new(vec![source_entry("units")]);
        let rows: Vec<serde_json::Map<String, Value>> = [("2024-01-01", 206.0), ("2024-02-01", 9.0), ("2024-03-01", 1_234.0)]
            .iter()
            .map(|(d, units)| serde_json::json!({"month": d, "units": units}).as_object().unwrap().clone())
            .collect();
        let domain: Vec<String> = rows.iter().map(|row| row["month"].as_str().unwrap().to_string()).collect();
        let columns = [
            Column { x: 0.0, align: Align::Left },
            Column { x: 100.0, align: Align::Center },
            Column { x: 200.0, align: Align::Right },
        ];
        let fonts = test_fonts();
        let out = build_rows_composed( &config, &rows, "month", &domain, &columns, &fonts, &label_style(), None, &[], &[], None, true)
            .unwrap();
        let cell_w = fonts.measure("1,234", TEST_FONT, 11.0).unwrap();
        let ends: Vec<f64> = out[0].cells.iter().map(|cell| cell.x + out[0].dx).collect();
        assert!((ends[0] - cell_w).abs() < 0.01, "a left-flushed cell begins at its label: {ends:?}, cell {cell_w}");
        assert!((ends[1] - (100.0 + cell_w / 2.0)).abs() < 0.01, "a centered cell centers on its label: {ends:?}, cell {cell_w}");
        assert!((ends[2] - 200.0).abs() < 0.01, "a right-flushed cell ends at its label: {ends:?}");
        assert!(
            (composed_left_bound(&out, 0.0) - cell_w / 2.0).abs() < 0.01,
            "a column flushed to the plot's end counts as centered: it never comes near the plot's start"
        );
        let starts = [Column { x: 0.0, align: Align::Left }, Column { x: 100.0, align: Align::Left }, Column { x: 200.0, align: Align::Left }];
        let out = build_rows_composed( &config, &rows, "month", &domain, &starts, &fonts, &label_style(), None, &[], &[], None, true)
            .unwrap();
        assert!(composed_left_bound(&out, 0.0) <= 1e-9, "cells that start at their labels reach nothing left of the plot");
    }

    /// Twelve 8-digit values at `pitch`, in the compact `number` resolve leaves them in
    /// (`14m`, 13 more): the rows the fit keeps.
    fn crowded_strip(pitch: f64, ordered_x: bool) -> Option<Vec<ComposedRow>> {
        let domain: Vec<String> = (0..12).map(|i| format!("region {i}")).collect();
        let rows: Vec<serde_json::Map<String, Value>> = domain
            .iter()
            .enumerate()
            .map(|(i, d)| serde_json::json!({"region": d, "rev": 13_579_012.0 + 1_111_111.0 * i as f64}).as_object().unwrap().clone())
            .collect();
        let positions: Vec<f64> = (0..12).map(|i| pitch * (i as f64 + 0.5)).collect();
        let config = SupportTableConfig::new(vec![SupportTableEntry { format: Some(house("number")), ..source_entry("rev") }]);
        let (fonts, style) = (test_fonts(), label_style());
        let composed = build_rows_composed( &config, &rows, "region", &domain, &centered(&positions), &fonts, &style, None, &[], &[], None, ordered_x)
            .unwrap();
        fit_strip("c", composed, style.row.padding.horizontal, ordered_x)
    }

    #[test]
    fn a_crowded_categorical_strip_hides_whole_with_a_warning() {
        assert!(crowded_strip(90.0, false).is_some_and(|rows| rows[0].cells.len() == 12), "room to spare: every cell paints");
        let (rows, warnings) = diagnostic::collect(|| crowded_strip(12.0, false));
        assert!(rows.is_none(), "a category never loses some of its numbers");
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    #[test]
    fn a_crowded_date_strip_comes_back_whole_for_skipping() {
        let (rows, warnings) = diagnostic::collect(|| crowded_strip(12.0, true));
        let mut out = rows.expect("an ordered strip is never hidden");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(out[0].cells.len(), 12);
        let warnings = diagnostic::collect(|| skip_strip("c", &mut out, None, 4.0)).1;
        assert_eq!(out[0].cells.len(), 12, "an axis labeling every bucket keeps every cell");
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    /// The gutter reserved from the authored strip holds a fitted strip that
    /// reaches no farther left; one that reaches farther hides with a warning.
    #[test]
    fn a_strip_that_reaches_past_its_gutter_is_refused_with_a_warning() {
        let rows = vec![strip_row(30.0, &[40.0, 10.0])];
        assert_eq!(composed_left_overhang(&rows), 40.0, "the first cell ends at the plot's edge and is 40 wide");
        let (holds, warnings) = diagnostic::collect(|| gutter_holds("c", &rows, 40.0, 100.0));
        assert!(holds && warnings.is_empty());
        let (holds, warnings) = diagnostic::collect(|| gutter_holds("c", &rows, 30.0, 100.0));
        assert!(!holds);
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    /// A bucket past the plot hides the strip, a lane overhanging the edge does not.
    #[test]
    fn only_a_bucket_past_the_plot_refuses_a_strip_at_the_right_edge() {
        let mut rows = vec![strip_row(30.0, &[10.0, 10.0])];
        rows[0].dx = 20.0;
        let last = rows[0].cells.last().expect("a cell").x;
        let (holds, warnings) = diagnostic::collect(|| gutter_holds("c", &rows, f64::INFINITY, last));
        assert!(holds && warnings.is_empty(), "the lane overhangs but the bucket is on the plot: {warnings:?}");
        let (holds, warnings) = diagnostic::collect(|| gutter_holds("c", &rows, f64::INFINITY, last - 1.0));
        assert!(!holds);
        assert!(format!("{warnings:?}").contains("past the plot's right edge"), "{warnings:?}");
    }

    /// A cell aligned on its column's start (an authored `labels.align: left`) centers half its width right of its
    /// bucket, so its center can sit past the plot while the bucket does not: the strip holds.
    #[test]
    fn a_left_aligned_last_column_on_the_plot_holds() {
        let fonts = test_fonts();
        let config = SupportTableConfig::new(vec![source_entry("units")]);
        let rows: Vec<serde_json::Map<String, Value>> = [("2024-01-01", 206.0), ("2024-02-01", 1_234.0)]
            .iter()
            .map(|(d, units)| serde_json::json!({"month": d, "units": units}).as_object().unwrap().clone())
            .collect();
        let domain: Vec<String> = rows.iter().map(|row| row["month"].as_str().unwrap().to_string()).collect();
        let plot_w = 100.0;
        let columns = [Column { x: 0.0, align: Align::Left }, Column { x: plot_w - 1.0, align: Align::Left }];
        let out = build_rows_composed( &config, &rows, "month", &domain, &columns, &fonts, &label_style(), None, &[], &[], None, true)
            .unwrap();
        assert!(out[0].cells[1].x > plot_w, "the last cell centers past the plot: {}", out[0].cells[1].x);
        let (holds, warnings) = diagnostic::collect(|| gutter_holds("c", &out, f64::INFINITY, plot_w));
        assert!(holds && warnings.is_empty(), "its bucket is on the plot: {warnings:?}");
    }

    /// Fourteen daily buckets at 14px, rows in `values` order; `None` is no row at all.
    fn skipped_strip(config: &SupportTableConfig, series: &[(&str, Vec<Option<f64>>)]) -> Vec<ComposedRow> {
        let domain: Vec<String> = (1..=14).map(|d| format!("2024-01-{d:02}")).collect();
        let positions: Vec<f64> = (0..14).map(|i| 14.0 * i as f64).collect();
        let rows: Vec<serde_json::Map<String, Value>> = series
            .iter()
            .flat_map(|(name, values)| {
                domain.iter().zip(values).filter_map(move |(day, v)| {
                    v.map(|v| serde_json::json!({"week": day, "category": name, "revenue": v}).as_object().unwrap().clone())
                })
            })
            .collect();
        let order: Vec<String> = series.iter().map(|(name, _)| name.to_string()).collect();
        let ink = vec!["#111111".to_string(); order.len()];
        let mut out = build_rows_composed( config, &rows, "week", &domain, &centered(&positions), &test_fonts(), &label_style(), Some("category"), &order, &ink, None, true)
        .unwrap();
        skip_strip("c", &mut out, None, 4.0);
        out
    }

    fn house(name: &str) -> ResolvedFormat {
        ResolvedFormat { raw: Some(name.into()), ..ResolvedFormat::from(predefined_number_spec(name).unwrap()) }
    }

    fn with_format(source: &str, spec: &str) -> SupportTableEntry {
        SupportTableEntry { format: Some(spec.into()), ..source_entry(source) }
    }

    /// Mixed precisions under one band are plain right-aligned text: no pad
    /// spaces, so `232`, `7,852` and `29.50` all end at the lane's right edge.
    #[test]
    fn rows_of_different_precision_end_at_one_edge_with_no_pad() {
        let config = SupportTableConfig::new(vec![with_format("a", ",d"), with_format("b", ",d"), with_format("c", ",.2f")]);
        let rows: Vec<serde_json::Map<String, Value>> = vec![
            serde_json::json!({"week": "2024-01-01", "a": 232.0, "b": 7852.0, "c": 29.5}).as_object().unwrap().clone(),
        ];
        let domain = vec!["2024-01-01".to_string()];
        let out = build_rows_composed( &config, &rows, "week", &domain, &centered(&[10.0]), &test_fonts(), &label_style(), None, &[], &[], None, false)
        .unwrap();
        let texts: Vec<&str> = out.iter().map(|row| row.cells[0].text.as_str()).collect();
        assert_eq!(texts, ["232", "7,852", "29.50"]);
        assert!(out.iter().all(|row| row.cells[0].x + row.dx == out[0].cells[0].x + out[0].dx));
    }

    /// A strip row of `widths.len()` cells, one per bucket `pitch` apart, whose
    /// aligned right edge sits on the bucket (`dx` 0, axis on the right).
    fn strip_row(pitch: f64, widths: &[f64]) -> ComposedRow {
        ComposedRow {
            label: "Revenue".into(),
            label_w: 40.0,
            cells: widths
                .iter()
                .enumerate()
                .map(|(i, &w)| ComposedCell { x: pitch * i as f64, text: "$280,000".into(), w, align_dx: 0.0, aria: String::new(), href: None })
                .collect(),
            dx: 0.0,
            label_color: None,
            stub_dx: 0.0,
            series: None,
            copy_dx: vec![0.0],
        }
    }

    /// The bucket indices a row still paints, read off the cells' x at `pitch`.
    fn kept_buckets(row: &ComposedRow, pitch: f64) -> Vec<usize> {
        row.cells.iter().map(|c| (c.x / pitch).round() as usize).collect()
    }

    fn skipped(rows: &mut Vec<ComposedRow>, labeled: Option<&[bool]>) -> Vec<Diagnostic> {
        diagnostic::collect(|| skip_strip("c", rows, labeled, 4.0)).1
    }

    #[test]
    fn a_strip_that_fits_keeps_every_cell_and_stays_quiet() {
        let mut rows = vec![strip_row(43.0, &[30.0; 26])];
        let warnings = skipped(&mut rows, None);
        assert_eq!(rows[0].cells.len(), 26);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn an_overflowing_strip_keeps_every_labeled_cell_and_warns() {
        let mut rows = vec![strip_row(14.0, &[50.0; 26])];
        let warnings = skipped(&mut rows, None);
        assert_eq!(rows[0].cells.len(), 26, "a strip never thins past the axis labels");
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    #[test]
    fn every_row_keeps_the_same_buckets_whatever_its_own_width() {
        let labeled: Vec<bool> = (0..26).map(|i| i % 4 == 2).collect();
        let mut rows = vec![strip_row(14.0, &[50.0; 26]), strip_row(14.0, &[6.0; 26])];
        skipped(&mut rows, Some(&labeled));
        assert_eq!(kept_buckets(&rows[1], 14.0), kept_buckets(&rows[0], 14.0));
        assert_eq!(rows[1].cells.len(), 7, "the narrow row keeps the wide one's buckets");
    }

    #[test]
    fn the_first_bucket_survives_even_when_the_axis_does_not_label_it() {
        let labeled: Vec<bool> = (0..26).map(|i| i % 4 == 2).collect();
        let mut rows = vec![strip_row(20.0, &[30.0; 26])];
        let warnings = skipped(&mut rows, Some(&labeled));
        let kept = kept_buckets(&rows[0], 20.0);
        assert_eq!(kept, vec![0, 2, 6, 10, 14, 18, 22]);
        assert!(kept[1..].iter().all(|&i| labeled[i]), "past the first, only labeled buckets: {kept:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_strip_that_fits_still_keeps_only_the_first_bucket_and_the_labeled_ones() {
        let labeled: Vec<bool> = (0..26).map(|i| i % 4 == 2).collect();
        let mut rows = vec![strip_row(43.0, &[30.0; 26])];
        let warnings = skipped(&mut rows, Some(&labeled));
        assert_eq!(kept_buckets(&rows[0], 43.0), vec![0, 2, 6, 10, 14, 18, 22]);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn crowded_labeled_buckets_all_keep_their_cells_and_warn() {
        let labeled: Vec<bool> = (0..26).map(|i| i % 2 == 0).collect();
        let mut rows = vec![strip_row(10.0, &[30.0; 26])];
        let warnings = skipped(&mut rows, Some(&labeled));
        assert_eq!(kept_buckets(&rows[0], 10.0), (0..26).step_by(2).collect::<Vec<_>>());
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    #[test]
    fn a_wide_anchor_alone_never_forces_a_skip() {
        // `$280k` over a row of `283`: the anchor clears its right neighbor.
        let mut widths = vec![22.0; 26];
        widths[0] = 57.0;
        let mut rows = vec![strip_row(43.0, &widths)];
        let warnings = skipped(&mut rows, None);
        assert_eq!(rows[0].cells.len(), 26);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_strip_that_overflows_warns() {
        let mut rows = vec![strip_row(10.0, &[200.0; 3])];
        let warnings = skipped(&mut rows, None);
        assert_eq!(kept_buckets(&rows[0], 10.0), vec![0, 1, 2]);
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    #[test]
    fn a_wide_cell_reaches_back_over_its_left_neighbor() {
        let mut rows = vec![strip_row(30.0, &[10.0, 10.0, 50.0, 10.0])];
        let warnings = skipped(&mut rows, None);
        // Right-aligned at x: the wide third cell reaches back over the second.
        assert_eq!(kept_buckets(&rows[0], 30.0), vec![0, 1, 2, 3]);
        assert!(warnings.iter().any(|d| d.code == "WARN-SUPPORT-TABLE-CELL-OVERFLOW"), "{warnings:?}");
    }

    /// Rules between every adjacent visual row, `n_series - 1` inside the
    /// per_series block plus one trailing rule to the next entry — the same
    /// every-adjacent-pair cadence source/aggregate rows already take
    /// (support_table_attachment.py:1950-1975), free once per_series rows
    /// are ordinary rows in the same list.
    #[test]
    fn per_series_block_gets_a_rule_between_every_adjacent_row_plus_trailing() {
        let config = SupportTableConfig::new(vec![
                SupportTableEntry {
                    source: None,
                    aggregate: None,
                    format: Some(",d".into()),
                    label: None,
                    per_series: Some("revenue".into()),
                    by_measure: false,
                    percent: false,
                    ink: None,
                },
                SupportTableEntry {
                    source: Some("revenue".into()),
                    aggregate: Some("sum".into()),
                    format: Some(",d".into()),
                    label: Some("Total".into()),
                    per_series: None,
                    by_measure: false,
                    percent: false,
                    ink: None,
                },
            ]);
        let mut rows = per_series_rows();
        rows.push(
            serde_json::json!({"week": "2024-01-01", "category": "C", "revenue": 5.0})
                .as_object()
                .unwrap()
                .clone(),
        );
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let series_order = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let series_ink = vec!["#111".to_string(), "#222".to_string(), "#333".to_string()];
        let s = style(8.0, 4.0, 2.0, 0.0, 1.0);
        let out = build_rows_composed(
            &config,
            &rows,
            "week",
            &domain,
            &centered(&[10.0, 20.0]),
            &test_fonts(),
            &s,
            Some("category"),
            &series_order,
            &series_ink, None, false)
        .unwrap();
        assert_eq!(out.len(), 4, "3 series rows + 1 aggregate row");
        let svg = print::print(&composed_rows_nodes(&out, &s, 6.0, 100.0, 0.0, 0.0, false, 0.0, &|_, node| node).unwrap());
        assert_eq!(
            svg.matches("<line").count(),
            3,
            "n_series-1 (2) within-block rules + 1 trailing rule to the aggregate row"
        );
    }

    #[test]
    fn build_rows_composed_refuses_a_per_series_entry_with_no_color_field() {
        let config = per_series_config(None);
        let rows = per_series_rows();
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let err = build_rows_composed(
            &config,
            &rows,
            "week",
            &domain,
            &centered(&[10.0, 20.0]),
            &test_fonts(),
            &label_style(),
            None,
            &[],
            &[], None, false)
        .unwrap_err();
        assert!(err.contains("color"), "names the missing input: {err}");
    }

    #[test]
    fn build_rows_composed_refuses_a_per_series_entry_with_empty_series_order() {
        let config = per_series_config(None);
        let rows = per_series_rows();
        let domain = vec!["2024-01-01".to_string(), "2024-01-08".to_string()];
        let err = build_rows_composed(
            &config,
            &rows,
            "week",
            &domain,
            &centered(&[10.0, 20.0]),
            &test_fonts(),
            &label_style(),
            Some("category"),
            &[],
            &[], None, false)
        .unwrap_err();
        assert!(err.contains("series_order"), "names the missing input: {err}");
    }

    fn house_entry(name: &str, spec: &str) -> SupportTableEntry {
        SupportTableEntry {
            source: Some("share".into()),
            aggregate: None,
            format: Some(ResolvedFormat { raw: Some(name.into()), ..ResolvedFormat::from(spec) }),
            label: Some("Share".into()),
            per_series: None,
            by_measure: false,
            percent: false,
            ink: None,
        }
    }

    fn share_rows(values: &[f64]) -> (Vec<serde_json::Map<String, Value>>, Vec<String>) {
        let domain: Vec<String> = (0..values.len()).map(|i| format!("Q{i}")).collect();
        let rows = domain
            .iter()
            .zip(values)
            .map(|(q, v)| serde_json::json!({"q": q, "share": v}).as_object().unwrap().clone())
            .collect();
        (rows, domain)
    }

    fn build_share_row(entry: SupportTableEntry, values: &[f64]) -> Vec<ComposedRow> {
        let (rows, domain) = share_rows(values);
        let xs: Vec<f64> = (0..values.len()).map(|i| 100.0 * i as f64).collect();
        build_rows_composed(
            &SupportTableConfig::new(vec![entry]),
            &rows,
            "q",
            &domain,
            &centered(&xs),
            &test_fonts(),
            &label_style(),
            None,
            &[],
            &[], None, false)
        .unwrap()
    }

    /// A source row's cells hang nothing and stay on their bands: the unit is in the row
    /// label (`_hung_anchor_layers` only ever moves a `per_series:` row's anchor).
    #[test]
    fn a_source_rows_cells_carry_no_unit_and_hang_nothing() {
        let cases: [(&str, &[f64], &[&str], &str); 4] = [
            ("percent_whole", &[0.03, 0.05, 0.07], &["3", "5", "7"], "%"),
            ("currency_whole", &[3.0, 5.0, 7.0], &["3", "5", "7"], "$"),
            ("currency", &[1_100_000.0, 2_200_000.0, 3_300_000.0], &["1.1", "2.2", "3.3"], "$M"),
            ("number", &[3.0, 5.0, 7.0], &["3", "5", "7"], ""),
        ];
        for (name, values, texts, unit) in cases {
            let spec = predefined_number_spec(name).unwrap();
            let out = build_share_row(house_entry(name, spec), values);
            let cells = &out[0].cells;
            assert_eq!(cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), texts, "{name}");
            assert!(cells.iter().enumerate().all(|(i, c)| c.x == 100.0 * i as f64), "{name}: {cells:?}");
            let expected = if unit.is_empty() { "Share".to_string() } else { format!("Share, {unit}") };
            assert_eq!(out[0].label, expected, "{name}");
        }
    }
}
