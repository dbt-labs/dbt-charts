//! Attached `chart.support_table` on a horizontal bar: a block of value
//! columns beside the plot, one cell per category band, a header row above.
//!
//! `attach_support_table_columns` and its helpers: the transpose of the row strip in
//! `support_table_strip.rs`. Where the strip paints one row per entry at a
//! pixel-literal y over the category x band, the block paints one column per
//! entry at a pixel-literal x over the category y band. Entry resolution
//! (values, bare numerals, `per_series` expansion, cell formatting) is
//! the strip's own `entry_lines`/`build_cells`; only the geometry lives here.
//!
//! Everything about a column's width is baked into the spec by the raw
//! measurer, so it is measured RAW (`FontBook::measure`); the shaped
//! width only feeds the view bounds Vega's autosize reads
//! (`docs/laws-shared.md#font-measurement-policy`).

use bind::context::Context;
use std::collections::HashMap;
use serde_json::Value;

use display_text::slug_to_display;
use diagnostic::Diagnostic;
use crate::plot::support_table::{
    build_cells, divider_line, StripFonts, label_font_resolved, link_cells, row_height, CellAria, ComposedCell, SupportTableStyle,
    UNDEFINED_HREF,
};
use bind::support_table::{entry_lines, validate_against_data, CellValue, EntryLines, StripEntry, SupportTableConfig};
use measure::Typeface;
use scene::{Attrs, Node, Role};
use crate::text_ink;
use crate::vega_bounds::Bounds;

/// Which side of the plot the block sits on
/// (`resolve_support_table_position`, baked onto the
/// resolved chart's `effective_support_table_style.position`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn parse(position: &str) -> Result<Side, String> {
        match position {
            "left" => Ok(Side::Left),
            "right" => Ok(Side::Right),
            other => Err(format!(
                "support_table: position {other:?} on a vertical category axis — the \
                 resolver bakes only \"left\"/\"right\" there"
            )),
        }
    }
}

/// One visual column. A `per_series:` entry expands into one column per
/// series; the columns of one entry share `width`.
#[derive(Debug, Clone)]
pub struct Column {
    pub header: String,
    /// Shaped header width — the ink Vega's view bounds read.
    pub header_w: f64,
    /// The footprint reserved for the column.
    pub width: f64,
    /// A `per_series:` column's series ink; every other column paints the
    /// style's own cell ink.
    pub ink: Option<String>,
    /// The ink the header paints when it names its series; else the style's label ink.
    pub header_ink: Option<String>,
    /// The series a `per_series:` column prints; `None` on every other column.
    pub series: Option<String>,
    /// One cell per category, `x` the band center along the category axis.
    /// A grouped bar's single per_series column holds one cell per
    /// (series, category), series-major, `x` the sub-band center.
    pub cells: Vec<ComposedCell>,
    /// That column's series, ink and category index for each of `cells`;
    /// empty elsewhere. A missing (category, series) pair has no cell.
    pub cell_series: Vec<(String, Option<String>, usize)>,
    /// How many times each cell paints: once per measure on a wide chart.
    pub copies: usize,
    /// A funnel's ribbon rows: the change from one stage to the next, `x` the
    /// midpoint between the two stages' band centers. Empty elsewhere.
    pub ribbon_cells: Vec<ComposedCell>,
}

#[derive(Debug, Clone)]
pub struct ColumnBlock {
    pub columns: Vec<Column>,
    pub side: Side,
    /// Standoff between the block and the plot edge
    /// ([`plot_gutter`]).
    pub gutter: f64,
    pub font_size: f64,
    /// `style.fonts.numeral`: the family the cells paint and measure in.
    pub numeral_family: String,
    /// The numeral slot's features, painted on every cell and measured with.
    pub numeral_features: Vec<String>,
    pub cell_ink: String,
    pub label_ink: String,
    /// The ink a ribbon row paints in: the style's secondary text color.
    pub ribbon_ink: String,
}

/// The column's own trailing padding plus the
/// axis's label padding — a solid field of digits runs the full plot height, so
/// it earns the same standoff a neighboring axis label gets.
pub fn plot_gutter(style: &SupportTableStyle, axis_label_padding: f64) -> f64 {
    style.row.padding.horizontal + axis_label_padding
}

/// `WARN-PLOT-WIDTH-BELOW-MINIMUM`, when the column block claims more than
/// `share_warn_ratio` of the card it shares with the plot, before any axis or
/// legend chrome is subtracted. `plot_width` is the slot width the plot is
/// laid out in.
pub fn warn_block_share(chart_id: &str, block_width: f64, plot_width: f64, share_warn_ratio: f64) -> Option<Diagnostic> {
    let card_width = plot_width + block_width;
    (block_width > 0.0 && plot_width > 0.0 && block_width > share_warn_ratio * card_width).then(|| {
        Diagnostic::new(
            &diagnostic::codes::WARN_PLOT_WIDTH_BELOW_MINIMUM,
            [
                ("block_width", serde_json::json!(block_width)),
                ("card_width", serde_json::json!(card_width)),
                ("chart_id", serde_json::json!(chart_id)),
                ("plot_width", serde_json::json!(plot_width)),
            ],
        )
    })
}

/// Build the block: one [`Column`] per visual column, widths per
/// the entry column widths. `centers[i]` is category `domain[i]`'s band center
/// along the category axis. `series_order` carries the same meaning as
/// `build_rows_composed`'s; `series_ink` is `None` when the style authors one
/// uniform cell ink. Every cell ends at its column's right edge. `sub_offsets` is set for a
/// grouped bar: its `per_series` entry paints ONE column, a cell per series
/// on that series' sub-band, `sub_offsets[i]` past the category's band center.
/// `ribbon_rows` adds a funnel's rows between consecutive stages to every plain
/// column: the change from the stage above.
pub fn build_block(context: &Context,
    config: &SupportTableConfig,
    rows: &[serde_json::Map<String, Value>],
    cat_field: &str,
    domain: &[String],
    centers: &[f64],
    fonts: &impl StripFonts,
    style: &SupportTableStyle,
    numeral: Typeface,
    side: Side,
    axis_label_padding: f64,
    color_field: Option<&str>,
    series_order: &[String],
    series_ink: Option<&[String]>,
    sub_offsets: Option<&[f64]>,
    links: Option<&HashMap<(String, String), String>>,
    ribbon_rows: bool,
) -> Result<ColumnBlock, Diagnostic> {
    let rows = config.source_rows(rows);
    validate_against_data(config, rows, cat_field, domain, false)?;
    let entries = config
        .entries
        .iter()
        .map(|entry| Ok(StripEntry { entry: entry.clone(), lines: entry_lines(context, entry, rows, cat_field, domain, color_field, series_order, ribbon_rows)? }))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    block_of(context, &entries, config.cell_copies(), domain, centers, fonts, style, numeral, side, axis_label_padding, series_order, series_ink, sub_offsets, links)
}

/// [`build_block`] over entries already resolved against the rows: a bound chart's strip.
pub fn block_of(context: &Context,
    entries: &[StripEntry],
    cell_copies: usize,
    domain: &[String],
    centers: &[f64],
    fonts: &impl StripFonts,
    style: &SupportTableStyle,
    numeral: Typeface,
    side: Side,
    axis_label_padding: f64,
    series_order: &[String],
    series_ink: Option<&[String]>,
    sub_offsets: Option<&[f64]>,
    links: Option<&HashMap<(String, String), String>>,
) -> Result<ColumnBlock, Diagnostic> {
    if domain.len() != centers.len() {
        return Err("support_table: domain/centers length mismatch".into());
    }
    let font_size = style.font.size.ok_or("support_table: font.size absent (theme required)")?;
    let cell_ink =
        style.font.color.clone().ok_or("support_table: font.color absent (theme required)")?;
    let label_ink = style
        .label
        .font
        .color
        .clone()
        .ok_or("support_table: label.font.color absent (theme required)")?;
    let (label_face, label_size) = label_font_resolved(style);
    let header_measure = Typeface { family: label_face.family, features: label_face.features };
    let pad = 2.0 * style.row.padding.horizontal;

    let mut columns: Vec<Column> = Vec::new();
    for StripEntry { entry, lines: resolved } in entries {
        if entry.per_series.is_some() && series_ink.is_some_and(|ink| ink.len() != series_order.len()) {
            return Err("support_table: internal error — series_ink/series_order length mismatch".into());
        }
        let label_of = |entry_label: &Option<String>, source: &Option<String>| -> Result<String, String> {
            match entry_label {
                Some(l) => Ok(l.clone()),
                None => slug_to_display(
                    source.as_deref().expect("entry_values already required a source"),
                    "none",
                ),
            }
        };
        let single_column = entry.per_series.is_some() && sub_offsets.is_some();
        let headers: Vec<String> = if single_column {
            vec![match &entry.label {
                Some(l) => l.clone(),
                None => slug_to_display(entry.per_series.as_deref().expect("single_column implies per_series"), "none")?,
            }]
        } else if entry.per_series.is_some() {
            series_order.to_vec()
        } else {
            vec![label_of(&entry.label, &entry.source)?]
        };
        let headers: Vec<String> = headers.iter().map(|header| resolved.labeled(header)).collect();
        let EntryLines { spec, lines, numerals, nums, ribbons } = resolved;
        let spec = spec.as_deref();

        // The widest digits any of the entry's columns could paint.
        let mut digits_w = 0.0_f64;
        match (&numerals, spec) {
            (Some(n), Some(_)) => {
                // Each line is one set, as `build_cells` paints it, and a funnel's ribbon changes are another.
                for line in lines.iter().chain(std::iter::once(ribbons)) {
                    let row: Vec<f64> = line.iter().filter_map(|v| match v {
                        Some(CellValue::Num(num)) if num.is_finite() => Some(*num),
                        _ => None,
                    }).collect();
                    let n = n.for_row(&row);
                    for &v in &row {
                        digits_w = digits_w.max(fonts.measure(&n.cell_text(context, v)?, numeral, font_size)?);
                    }
                }
            }
            _ => {
                // The cell width is measured on `str(float)` though the cell paints the bare JSON
                // number.
                for &v in nums.iter().filter(|v| v.is_finite()) {
                    digits_w = digits_w.max(fonts.measure(&pyrepr::float_repr(v), numeral, font_size)?);
                }
            }
        }
        let mut header_w = 0.0_f64;
        for h in &headers {
            header_w = header_w.max(fonts.measure(h, header_measure, label_size)?);
        }
        let width = digits_w.max(header_w) + pad;

        if let (true, Some(offsets)) = (single_column, sub_offsets) {
            let mut cells = Vec::new();
            let mut cell_series = Vec::new();
            for (si, series) in series_order.iter().enumerate() {
                let series_centers: Vec<f64> = centers.iter().map(|c| c + offsets[si]).collect();
                let (series_cells, _bare_w) =
                    build_cells(context, &lines[si], &series_centers, numerals, spec, fonts, numeral, font_size)?;
                for (ci, mut cell) in series_cells.into_iter().enumerate() {
                    if lines[si][ci].is_none() {
                        continue;
                    }
                    link_cells(std::slice::from_mut(&mut cell), entry, &domain[ci..=ci], links);
                    cell_series.push((series.clone(), series_ink.map(|ink| ink[si].clone()), ci));
                    cells.push(cell);
                }
            }
            let width = width.max(if numerals.is_some() { align_decimals(context, &mut cells, fonts, numeral, font_size)? + pad } else { 0.0 });
            let header = headers.into_iter().next().expect("single_column has one header");
            columns.push(Column {
                header_w: fonts.measure_shaped(&header, label_face, label_size)?,
                header,
                width,
                ink: None,
                header_ink: entry.ink.clone(),
                series: None,
                cells,
                cell_series,
                copies: 1,
                ribbon_cells: Vec::new(),
            });
            continue;
        }
        for (i, header) in headers.into_iter().enumerate() {
            // The ribbon values trail the stages so the first stage stays the row's anchor.
            let ribbon_centers: Vec<f64> = if ribbons.is_empty() { Vec::new() } else { centers.windows(2).map(|pair| (pair[0] + pair[1]) / 2.0).collect() };
            let (mut cells, _bare_w) = build_cells(context, &lines[i], centers, numerals, spec, fonts, numeral, font_size)?;
            let (changes, _bare_w) = build_cells(context, ribbons, &ribbon_centers, numerals, spec, fonts, numeral, font_size)?;
            let ribbon_cells: Vec<ComposedCell> = changes.into_iter().zip(ribbons).filter(|(_, change)| change.is_some()).map(|(cell, _)| cell).collect();
            if entry.change_of_previous {
                cells.clear();
            }
            link_cells(&mut cells, entry, domain, links);
            let width = width.max(if numerals.is_some() { align_decimals(context, &mut cells, fonts, numeral, font_size)? + pad } else { 0.0 });
            let header_shaped = fonts.measure_shaped(&header, label_face, label_size)?;
            columns.push(Column {
                header,
                header_w: header_shaped,
                width,
                ink: series_ink.filter(|_| entry.per_series.is_some()).map(|ink| ink[i].clone()),
                header_ink: entry.ink.clone(),
                series: entry.per_series.as_ref().map(|_| series_order[i].clone()),
                cells,
                cell_series: Vec::new(),
                copies: if entry.per_series.is_some() { 1 } else { cell_copies },
                ribbon_cells,
            });
        }
    }
    Ok(ColumnBlock {
        columns,
        side,
        gutter: plot_gutter(style, axis_label_padding),
        font_size,
        numeral_family: numeral.family.to_string(),
        numeral_features: numeral.features.to_vec(),
        cell_ink,
        label_ink,
        ribbon_ink: style.ribbon_color.clone(),
    })
}

/// Aligns a column's numeric cells on the decimal mark: a cell with fewer fractional digits than the column's deepest
/// trails invisible digit and mark widths (`decimal_reservation_pad`), never a printed zero. Returns the widest cell.
fn align_decimals(context: &Context, cells: &mut [ComposedCell], fonts: &impl StripFonts, face: Typeface, size: f64) -> Result<f64, String> {
    let mark = context.number_locale.locale.decimal.as_str();
    let fraction = |text: &str| text.split_once(mark).map(|(_, digits)| digits.chars().count());
    let numeric: Vec<usize> = (0..cells.len()).filter(|&i| cells[i].text.chars().any(char::is_numeric)).collect();
    let deepest = numeric.iter().filter_map(|&i| fraction(&cells[i].text)).max().unwrap_or(0);
    if deepest > 0 {
        let (digit, dot) = fonts.decimal_units(face)?;
        for &i in &numeric {
            let own = fraction(&cells[i].text);
            let missing = deepest - own.unwrap_or(0) + usize::from(own.is_none());
            if missing > 0 {
                cells[i].text.push_str(&d3rs::numeral_pad::decimal_reservation_pad(missing, own.is_some(), &digit, &dot));
                cells[i].w = fonts.measure_shaped(&cells[i].text, face, size)?;
            }
        }
    }
    numeric.iter().map(|&i| fonts.measure(&cells[i].text, face, size)).try_fold(0.0_f64, |widest, w| Ok(widest.max(w?)))
}

impl ColumnBlock {
    pub fn describe(&mut self, aria: &CellAria) {
        for col in &mut self.columns {
            for (i, cell) in col.cells.iter_mut().enumerate() {
                let (series, x_index) = match col.cell_series.get(i) {
                    Some((s, _, ci)) => (Some(s.as_str()), *ci),
                    None => (col.series.as_deref(), i),
                };
                cell.aria = aria.label(x_index, series);
            }
        }
    }

    /// Move every cell to its band center at a plot `y_scale` times the height
    /// the block was built against.
    pub fn rescale(&mut self, y_scale: f64) {
        for cell in self.columns.iter_mut().flat_map(|c| c.cells.iter_mut().chain(c.ribbon_cells.iter_mut())) {
            cell.x *= y_scale;
        }
    }

    /// Footprint beside the plot: every column plus the standoff.
    pub fn footprint(&self) -> f64 {
        self.columns.iter().map(|c| c.width).sum::<f64>() + self.gutter
    }

    /// Each column's RIGHT edge — where its header and cells
    /// right-align — in plot coordinates, columns in authored order left to
    /// right on both sides. Left: the block spans `[-footprint, -gutter]`.
    /// Right: it starts `gutter` past the plot's right edge.
    pub fn right_edges(&self, plot_w: f64) -> Vec<f64> {
        let mut cursor = match self.side {
            Side::Left => -self.footprint(),
            Side::Right => plot_w + self.gutter,
        };
        self.columns
            .iter()
            .map(|c| {
                cursor += c.width;
                cursor
            })
            .collect()
    }

    /// The ink the block adds to Vega's autosize-pad view bounds, in plot
    /// coordinates: each header at `-row_height/2` and each cell on its band,
    /// right-aligned at its column's edge.
    ///
    /// `y_scale` is `plot_h / h` for the height the cells were centered
    /// against: a band center is linear in the plot height, so a fit that
    /// settles on another height moves every cell with it.
    pub fn ink(&self, b: &mut Bounds, style: &SupportTableStyle, plot_w: f64, y_scale: f64) {
        let font_size = self.font_size;
        let (_, label_size) = label_font_resolved(style);
        let header_y = -row_height(style) / 2.0;
        for (col, edge) in self.columns.iter().zip(self.right_edges(plot_w)) {
            b.union(&text_ink::text_ink(edge, header_y, col.header_w, label_size, "right", "middle"));
            for cell in col.cells.iter().chain(&col.ribbon_cells) {
                b.union(&text_ink::text_ink(edge, cell.x * y_scale, cell.w, font_size, "right", "middle"));
            }
        }
    }

    /// The block with the plot's top-left at `(origin_x, origin_y)`.
    pub fn nodes(
        &self,
        fonts: &impl crate::plot::rail::RailFonts,
        style: &SupportTableStyle,
        plot_w: f64,
        plot_h: f64,
        origin_x: f64,
        origin_y: f64,
        paint: &str,
        link: &dyn Fn(Option<&str>, Node) -> Node,
    ) -> Result<Vec<Node>, String> {
        // Headers and rules read no datum: on a linked chart each carries an undefined link.
        let undefined = Some(UNDEFINED_HREF);
        let font_size = self.font_size;
        let cell_ink = self.cell_ink.as_str();
        let cell_weight = style.font.weight_str();
        let (label_face, label_size) = label_font_resolved(style);
        let label_ink = self.label_ink.as_str();
        let label_weight = style.label.font.weight_str();
        let cell_shift = measure::baseline_shift("middle", font_size);
        let label_shift = measure::baseline_shift("middle", label_size);
        let header_y = origin_y - row_height(style) / 2.0 + label_shift;
        let last = self.columns.len() - 1;
        let mut out = Vec::new();
        for (i, (col, edge)) in self.columns.iter().zip(self.right_edges(plot_w)).enumerate() {
            let x = origin_x + edge;
            let header = crate::text::plain(fonts, Role::Label, (x, header_y), Attrs::new().set("text-anchor", "end").vega("font-family", label_face.family).font_features(label_face.features).num("font-size", label_size).quick_some("font-style", style.label.font.style.as_deref()).set("font-weight", label_weight.clone()).set("fill", col.header_ink.as_deref().unwrap_or(label_ink)), col.header.as_str())?;
            out.push(crate::contract::mark_group("text", "strip", vec![link(undefined, header)])?);
            let mut cells = Vec::new();
            for (k, cell) in col.cells.iter().enumerate() {
                let ink = col.cell_series.get(k).and_then(|(_, ink, _)| ink.as_deref()).or(col.ink.as_deref()).unwrap_or(cell_ink);
                let cell_x = origin_x + edge;
                let y = origin_y + cell.x + cell_shift;
                for _ in 0..col.copies {
                    let text = crate::text::plain(
                        fonts,
                        Role::Label,
                        (cell_x, y),
                        crate::contract::cell_label_attrs(&cell.aria)?
                            .set("text-anchor", "end")
                            .vega("font-family", paint).font_features(&self.numeral_features)
                            .num("font-size", font_size)
                            .quick_some("font-style", style.font.style.as_deref())
                            .set("font-weight", cell_weight.clone())
                            .set("fill", ink),
                        cell.text.as_str(),
                    )?;
                    cells.push(link(cell.href.as_deref(), text));
                }
            }
            for cell in &col.ribbon_cells {
                let y = origin_y + cell.x + cell_shift;
                for _ in 0..col.copies {
                    cells.push(link(
                        None,
                        crate::text::plain(
                            fonts,
                            Role::Label,
                            (origin_x + edge, y),
                            crate::contract::cell_label_attrs(&cell.aria)?
                                .set("text-anchor", "end")
                                .vega("font-family", paint).font_features(&self.numeral_features)
                                .num("font-size", font_size)
                                .quick_some("font-style", style.font.style.as_deref())
                                .set("font-weight", cell_weight.clone())
                                .set("fill", self.ribbon_ink.as_str()),
                            cell.text.as_str(),
                        )?,
                    ));
                }
            }
            out.push(crate::contract::mark_group("text", "strip", cells)?);
            if style.row.divider.visible && i < last {
                // Every column right-aligns AT its edge,
                // so the line clears the left column's glyphs by one padding
                // and still short of the next column's leftmost glyph.
                let rule_x = x + style.row.padding.horizontal;
                out.push(link(
                    undefined,
                    divider_line(rule_x, origin_y, rule_x, origin_y + plot_h, &style.row.divider),
                ));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use measure::FontBook;
    use measure::Typeface;

    const TAB_FONT: &str = "'Inter Variable', Inter, system-ui, sans-serif";
    static TAB_FEATURES: std::sync::LazyLock<[String; 1]> = std::sync::LazyLock::new(|| ["tnum".to_string()]);

    fn tab() -> Typeface<'static> {
        Typeface { family: TAB_FONT, features: &*TAB_FEATURES }
    }
    use bind::support_table::parse_config;

    fn test_fonts() -> FontBook {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let dir = format!("{manifest}/../../../src/dbt_charts/core/render/fonts");
        FontBook::load_dir(&dir).expect("test fonts load")
    }

    fn style() -> SupportTableStyle {
        serde_json::from_value(style_json()).unwrap()
    }

    fn style_json() -> Value {
        serde_json::json!({
            "font": {"family": "'Inter Variable', Inter, sans-serif", "size": 11.0,
                     "color": "#626366", "weight": "400"},
            "divider": {"gap": 4.0, "visible": false, "color": "#626366", "width": 1.0, "dasharray": null},
            "row": {"padding": {"vertical": 2.0, "horizontal": 6.0},
                    "divider": {"visible": false, "color": "#626366", "width": 1.0, "dasharray": null}},
            "label": {"font": {"family": "'Inter Variable', Inter, sans-serif", "size": 11.0,
                               "weight": "500", "color": "#626366"}},
            "padding_top": 8.0,
            "padding_bottom": 4.0,
            "label_max_lines": 2,
            "ribbon_color": "#999999",
            "position": "left",
        })
    }

    fn domain() -> Vec<String> {
        ["A", "B", "C"].iter().map(|s| s.to_string()).collect()
    }

    fn rows() -> Vec<serde_json::Map<String, Value>> {
        [("A", 5.0, 1200000.0), ("B", 60.0, 30.0), ("C", 7.0, 8.0)]
            .iter()
            .map(|(c, u, r)| {
                serde_json::from_value(serde_json::json!({"cat": c, "units": u, "revenue": r}))
                    .unwrap()
            })
            .collect()
    }

    fn block_of(context: &Context, entries: serde_json::Value) -> Result<ColumnBlock, Diagnostic> {
        block_over(context, &rows(), entries)
    }

    fn block_over(context: &Context,
        rows: &[serde_json::Map<String, Value>],
        entries: serde_json::Value,
    ) -> Result<ColumnBlock, Diagnostic> {
        let config = parse_config(&serde_json::json!({ "entries": entries }), "bar").unwrap();
        let dom = domain();
        let centers = [10.0, 30.0, 50.0];
        build_block(context,
            &config,
            rows,
            "cat",
            &dom,
            &centers,
            &test_fonts(),
            &style(),
            tab(),
            Side::Left,
            6.0,
            None,
            &[],
            None, None, None, false)
    }

    /// The column's own trailing padding plus the
    /// axis's label padding.
    #[test]
    fn gutter_is_row_padding_plus_axis_label_padding() {
        assert_eq!(plot_gutter(&style(), 6.0), 12.0);
        assert_eq!(plot_gutter(&style(), 9.5), 15.5);
    }

    /// Left block spans `[-(total + gutter), -gutter]` in
    /// authored order; right block starts `gutter` past the plot.
    #[test]
    fn right_edges_run_left_to_right_on_both_sides() {
        let col = |width: f64| Column { header: String::new(), header_w: 0.0, width, ink: None, header_ink: None, series: None, cells: vec![], cell_series: vec![], copies: 1, ribbon_cells: vec![] };
        let mut block = ColumnBlock {
            columns: vec![col(50.0), col(30.0)],
            side: Side::Left,
            gutter: 12.0,
            font_size: 11.0,
            numeral_family: String::new(),
            numeral_features: Vec::new(),
            cell_ink: String::new(),
            label_ink: String::new(),
            ribbon_ink: String::new(),
        };
        assert_eq!(block.footprint(), 92.0);
        assert_eq!(block.right_edges(400.0), vec![-42.0, -12.0]);
        block.side = Side::Right;
        assert_eq!(block.right_edges(400.0), vec![462.0, 492.0]);
    }

    /// max(widest cell, header) + 2 * padding.horizontal,
    /// cells measured with the tabular typeface, the header with the Inter stand-in.
    #[test]
    fn column_width_is_the_widest_cell_or_header_plus_two_paddings() {
    let context = &Context::default();
        let fonts = test_fonts();
        let block = block_of(context, serde_json::json!([{"source": "units", "format": ",d", "label": "U"}]))
            .unwrap();
        let cell_w = fonts.measure_featured("60", TAB_FONT, &*TAB_FEATURES, 11.0).unwrap();
        let header_w = fonts.measure("U", "Inter", 11.0).unwrap();
        assert!(cell_w > header_w);
        assert_eq!(block.columns[0].width, cell_w + 12.0);
    }

    /// A column that cannot share a tier prints full digits, and is as wide as its widest cell.
    #[test]
    fn a_column_is_as_wide_as_its_widest_full_digit_cell() {
    let context = &Context::default();
        let fonts = test_fonts();
        let rows: Vec<serde_json::Map<String, Value>> = [("A", 999.0), ("B", 1000.0), ("C", 5.0)]
            .iter()
            .map(|(c, u)| serde_json::from_value(serde_json::json!({"cat": c, "units": u})).unwrap())
            .collect();
        let block = block_over(context,
            &rows,
            serde_json::json!([{"source": "units", "format": {"spec": ".3~s", "raw": "number"}, "label": "U"}]),
        )
        .unwrap();
        let col = &block.columns[0];
        assert_eq!(col.cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["999", "1,000", "5"]);
        assert_eq!(col.width, fonts.measure_featured("1,000", TAB_FONT, &*TAB_FEATURES, 11.0).unwrap() + 12.0);
    }

    /// 26F: a header wider than every value sizes its own column.
    #[test]
    fn a_long_header_widens_its_column_past_the_values() {
    let context = &Context::default();
        let fonts = test_fonts();
        let label = "A Very Long Column Header Name";
        let block =
            block_of(context, serde_json::json!([{"source": "units", "format": ",d", "label": label}]))
                .unwrap();
        assert_eq!(block.columns[0].width, fonts.measure(label, "Inter", 11.0).unwrap() + 12.0);
    }

    /// A column's cells print digits alone and its header names the unit; the column is as wide as
    /// its widest cell or header.
    #[test]
    fn a_column_prints_bare_cells_under_a_header_that_names_the_unit() {
    let context = &Context::default();
        let fonts = test_fonts();
        let block =
            block_of(context, serde_json::json!([{"source": "revenue", "format": {"spec": "$,.0f", "raw": "currency_whole"}, "label": "R"}]))
                .unwrap();
        let widest = fonts.measure_featured("1,200,000", TAB_FONT, &*TAB_FEATURES, 11.0).unwrap();
        assert_eq!(block.columns[0].width, widest + 12.0);
        let texts: Vec<&str> = block.columns[0].cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["1,200,000", "30", "8"]);
        assert_eq!(block.columns[0].header, "R, $");
    }

    fn text_fill(svg: &str, text: &str) -> String {
        let end = svg.find(&format!(">{text}</text>")).unwrap_or_else(|| panic!("{text}: {svg}"));
        let tag = &svg[svg[..end].rfind("<text x=\"").unwrap()..end];
        let fill = &tag[tag.rfind("fill=\"").unwrap() + 6..];
        fill[..fill.find('"').unwrap()].to_string()
    }

    /// A column's baked `header_ink` paints that header; a column without one
    /// stays on the block's label ink.
    #[test]
    fn a_column_header_takes_its_baked_ink() {
    let context = &Context::default();
        let mut block = block_of(context,
            serde_json::json!([
                {"source": "units", "label": "U"},
                {"source": "revenue", "label": "V"},
            ]),
        )
        .unwrap();
        block.label_ink = "#111111".into();
        block.columns[0].header_ink = Some("#8a5a2b".into());

        let out = print::print(&block.nodes(crate::test_book(), &style(), 400.0, 300.0, 100.0, 50.0, &block.numeral_family, &|_, node| node).unwrap());
        assert_eq!(text_fill(&out, "U"), "#8a5a2b");
        assert_eq!(text_fill(&out, "V"), "#111111");
    }

    /// An unformatted entry paints the bare number but reserves the width of
    /// Python's `str(float)` (`320` paints, `320.0` is measured).
    #[test]
    fn an_unformatted_entry_reserves_python_float_repr_width() {
    let context = &Context::default();
        let fonts = test_fonts();
        let block = block_of(context, serde_json::json!([{"source": "units", "label": "U"}])).unwrap();
        assert_eq!(block.columns[0].width, fonts.measure_featured("60.0", TAB_FONT, &*TAB_FEATURES, 11.0).unwrap() + 12.0);
        assert_eq!(block.columns[0].cells[1].text, "60");
    }

    /// No `label:`: the header is the title-cased source name.
    #[test]
    fn the_default_header_is_the_title_cased_source() {
    let context = &Context::default();
        let block = block_of(context, serde_json::json!([{"source": "units", "format": ",d"}])).unwrap();
        assert_eq!(block.columns[0].header, "Units");
    }

    /// A per_series entry paints one column per series, all sharing a width
    /// sized to the widest series name or value; headers are the series names.
    #[test]
    fn per_series_columns_share_one_width_and_take_series_names() {
    let context = &Context::default();
        let fonts = test_fonts();
        let config = parse_config(&serde_json::json!({"entries": [{"per_series": "revenue", "format": ",d"}]}), "bar").unwrap();
        let rows: Vec<serde_json::Map<String, Value>> = [
            ("A", "Online", 9.0), ("A", "Retail Stores", 4.0),
            ("B", "Online", 3.0), ("B", "Retail Stores", 2.0),
        ]
        .iter()
        .map(|(c, s, v)| serde_json::from_value(serde_json::json!({"cat": c, "series": s, "revenue": v})).unwrap())
        .collect();
        let dom: Vec<String> = vec!["A".into(), "B".into()];
        let series: Vec<String> = vec!["Online".into(), "Retail Stores".into()];
        let ink: Vec<String> = vec!["#111111".into(), "#222222".into()];
        let block = build_block(context,
            &config, &rows, "cat", &dom, &[10.0, 30.0], &fonts, &style(), tab(), Side::Left, 6.0,
            Some("series"), &series, Some(&ink), None, None, false)
        .unwrap();
        assert_eq!(block.columns.len(), 2);
        assert_eq!(block.columns[0].header, "Online");
        assert_eq!(block.columns[1].header, "Retail Stores");
        let want = fonts.measure("Retail Stores", "Inter", 11.0).unwrap() + 12.0;
        assert_eq!(block.columns[0].width, want);
        assert_eq!(block.columns[1].width, want);
        assert_eq!(block.columns[1].ink.as_deref(), Some("#222222"));
    }

    /// A trim fixed-point spec paints each cell trimmed (`60`, not `60.00`): a
    /// column is plain right-aligned text with no decimal pad.
    #[test]
    fn a_trim_fixed_point_spec_paints_trimmed_cells_with_no_pad() {
    let context = &Context::default();
        let block = block_of(context, serde_json::json!([{"source": "units", "format": ",.2~f", "label": "U"}]))
            .unwrap();
        let texts: Vec<&str> = block.columns[0].cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["5", "60", "7"]);
    }

    /// An SI row is one set: its cells share the deepest cell's places where they are digits of the raw value (`15.0`
    /// for 15,000 in K, whose hundreds digit is real), and its header names the tier. A tierless row prints `15` and
    /// `5` beside `3.5`, each reserving the decimal it lacks, so the column aligns on the mark.
    #[test]
    fn an_si_row_shares_its_deepest_cells_places() {
    let context = &Context::default();
        let block = |values: [f64; 3]| {
            let rows: Vec<serde_json::Map<String, Value>> = ["A", "B", "C"]
                .iter()
                .zip(values)
                .map(|(c, r)| serde_json::from_value(serde_json::json!({"cat": c, "revenue": r})).unwrap())
                .collect();
            block_over(context, &rows, serde_json::json!([{"source": "revenue", "format": {"spec": ".3~s", "raw": "number"}, "label": "R"}])).unwrap()
        };
        let texts = |block: &ColumnBlock| -> Vec<String> { block.columns[0].cells.iter().map(|c| c.text.trim_end_matches(['\u{2007}', '\u{2008}', '\u{200b}']).to_string()).collect() };
        let thousands = block([15000.0, 5000.0, 3500.0]);
        assert_eq!(texts(&thousands), ["15.0", "5.0", "3.5"]);
        assert_eq!(thousands.columns[0].header, "R, K");
        let units = block([15.0, 5.0, 3.5]);
        assert_eq!(texts(&units), ["15", "5", "3.5"]);
        assert!(units.columns[0].cells[0].text.len() > "15".len(), "a whole cell reserves the decimal it lacks");
    }

    /// Cells that print different units (`1.2M`, `30`) share no decimal
    /// position, so nothing pads.
    #[test]
    fn an_si_row_printing_different_units_pads_nothing() {
    let context = &Context::default();
        let block = block_of(context, serde_json::json!([{"source": "revenue", "format": {"spec": ".3~s", "raw": "number"}, "label": "R"}]))
            .unwrap();
        assert_eq!(block.columns[0].cells[1].text, "30");
    }

    /// A bare text source paints its strings verbatim and reserves no cell
    /// width (the header still does), whatever the text reads like.
    #[test]
    fn a_text_cell_paints_verbatim_and_reserves_no_width() {
    let context = &Context::default();
        let config = parse_config(&serde_json::json!({"entries": [{"source": "note"}]}), "bar").unwrap();
        let block = |notes: [&str; 2]| {
            let rows: Vec<serde_json::Map<String, Value>> = [("A", notes[0]), ("B", notes[1])]
                .iter()
                .map(|(c, n)| serde_json::from_value(serde_json::json!({"cat": c, "note": n})).unwrap())
                .collect();
            let dom: Vec<String> = vec!["A".into(), "B".into()];
            build_block(context,
                &config, &rows, "cat", &dom, &[10.0, 30.0], &test_fonts(), &style(), tab(), Side::Left, 6.0, None, &[], None, None, None, false)
            .unwrap()
        };
        let text = block(["n/a", "ok"]);
        assert_eq!(text.columns[0].cells[0].text, "n/a");
        assert_eq!(text.columns[0].cells[1].text, "ok");
        let parsed = block([" 1e20 ", "ok"]);
        assert_eq!(parsed.columns[0].width, text.columns[0].width, "numeric-looking text reserves no width");
    }

    /// The strip's data guards run on the block too: a bare `source` over a
    /// repeated category is ambiguous (`validate_support_table_against_data`).
    #[test]
    fn a_source_over_a_repeated_category_refuses() {
    let context = &Context::default();
        let config = parse_config(&serde_json::json!({"entries": [{"source": "units", "format": ",d"}]}), "bar").unwrap();
        let mut rows = rows();
        rows.push(rows[0].clone());
        let err = build_block(context,
            &config, &rows, "cat", &domain(), &[10.0, 30.0, 50.0], &test_fonts(), &style(),
            tab(),
            Side::Left, 6.0, None, &[], None, None, None, false)
        .unwrap_err();
        assert!(err.contains("ambiguous"), "{err}");
    }

    /// The resolver bakes only `left`/`right` on a vertical category axis.
    #[test]
    fn a_strip_position_on_a_vertical_axis_refuses() {
        assert_eq!(Side::parse("right"), Ok(Side::Right));
        assert!(Side::parse("top").unwrap_err().contains("\"top\""));
    }

    fn divider_style(visible: bool, width: f64, color: &str, dasharray: Option<&str>) -> SupportTableStyle {
        let mut value = style_json();
        value["row"]["divider"] =
            serde_json::json!({"visible": visible, "width": width, "color": color, "dasharray": dasharray});
        serde_json::from_value(value).unwrap()
    }

    fn rendered(context: &Context, style: &SupportTableStyle) -> String {
        let block = block_of(context,
            serde_json::json!([
                {"source": "units", "format": ",d", "label": "U"},
                {"source": "revenue", "format": ",d", "label": "R"}
            ]),
        )
        .unwrap();
        print::print(&block.nodes(crate::test_book(), style, 400.0, 300.0, 100.0, 50.0, &block.numeral_family, &|_, node| node).unwrap())
    }

    /// Every column right-aligns AT its edge, so the
    /// rule between two columns sits one row padding past the left column's
    /// edge and spans the plot's full height.
    #[test]
    fn a_rule_sits_one_padding_past_the_left_columns_edge() {
    let context = &Context::default();
        let out = rendered(context, &divider_style(true, 1.0, "#8A8C8F", None));
        let block = block_of(context,
            serde_json::json!([
                {"source": "units", "format": ",d", "label": "U"},
                {"source": "revenue", "format": ",d", "label": "R"}
            ]),
        )
        .unwrap();
        let x = 100.0 + block.right_edges(400.0)[0] + 6.0;
        let want = format!(
            "<line x1=\"{x}\" y1=\"50\" x2=\"{x}\" y2=\"350\" \
             stroke=\"#8A8C8F\" stroke-width=\"1\"/>",
            x = print::geometry(x)
        );
        assert!(out.contains(&want), "{want}\n{out}");
        assert_eq!(out.matches("<line").count(), 1, "none after the last column");
    }

    /// The divider's own width and color, its pattern as the
    /// comma-joined `strokeDash` Vega writes.
    #[test]
    fn a_dashed_divider_paints_its_own_width_color_and_dash() {
    let context = &Context::default();
        let out = rendered(context, &divider_style(true, 2.0, "#cc7700", Some("6 3")));
        assert!(out.contains("stroke=\"#cc7700\" stroke-width=\"2\" stroke-dasharray=\""), "{out}");
        let dashed = crate::dash_probe::dashed_strokes(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{out}</svg>"));
        assert!(!dashed.is_empty(), "{out}");
        for rule in &dashed {
            rule.assert_fits();
        }
    }

    /// `visible: false` switches the line off whatever width or color it carries.
    #[test]
    fn a_hidden_divider_paints_nothing() {
    let context = &Context::default();
        assert!(!rendered(context, &divider_style(false, 3.0, "#8A8C8F", Some("6 3"))).contains("<line"));
    }

    /// The theme cascade always bakes the cell font's size and ink and the
    /// header's ink; a missing size raises rather than being guessed.
    #[test]
    fn a_style_missing_its_font_size_or_ink_refuses_by_name() {
    let context = &Context::default();
        let config = parse_config(&serde_json::json!({"entries": [{"source": "units", "format": ",d"}]}), "bar").unwrap();
        for (path, needle) in [
            (["font", "size"], "font.size"),
            (["font", "color"], "font.color"),
        ] {
            let mut value = style_json();
            value[path[0]].as_object_mut().unwrap().remove(path[1]);
            let style: SupportTableStyle = serde_json::from_value(value).unwrap();
            let err = build_block(context,
                &config, &rows(), "cat", &domain(), &[10.0, 30.0, 50.0], &test_fonts(), &style,
                tab(),
                Side::Left, 6.0, None, &[], None, None, None, false)
            .unwrap_err();
            assert!(err.contains(needle), "{err}");
        }
        let mut value = style_json();
        value["label"]["font"].as_object_mut().unwrap().remove("color");
        let style: SupportTableStyle = serde_json::from_value(value).unwrap();
        let err = build_block(context,
            &config, &rows(), "cat", &domain(), &[10.0, 30.0, 50.0], &test_fonts(), &style,
            tab(),
            Side::Left, 6.0, None, &[], None, None, None, false)
        .unwrap_err();
        assert!(err.contains("label.font.color"), "{err}");
    }

    fn funnel_block(context: &Context, entries: serde_json::Value, ribbon_rows: bool) -> Result<ColumnBlock, Diagnostic> {
        let config = parse_config(&serde_json::json!({ "entries": entries }), "bar").unwrap();
        let rows: Vec<serde_json::Map<String, Value>> = [("A", 200.0), ("B", 100.0), ("C", 50.0)]
            .iter()
            .map(|(c, n)| serde_json::from_value(serde_json::json!({"cat": c, "n": n})).unwrap())
            .collect();
        build_block(context,
            &config, &rows, "cat", &domain(), &[10.0, 30.0, 50.0], &test_fonts(), &style(), tab(),
            Side::Left, 6.0, None, &[], None, None, None, ribbon_rows,
        )
    }

    fn texts(cells: &[ComposedCell]) -> Vec<&str> {
        cells.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn a_funnel_column_adds_the_change_between_stages_midway_between_their_rows() {
    let context = &Context::default();
        let block = funnel_block(context, serde_json::json!([{"source": "n", "format": ",d"}]), true).unwrap();
        let column = &block.columns[0];
        assert_eq!(texts(&column.cells), ["200", "100", "50"]);
        assert_eq!(texts(&column.ribbon_cells), ["\u{2212}100", "\u{2212}50"]);
        assert_eq!(column.ribbon_cells.iter().map(|c| c.x).collect::<Vec<_>>(), [20.0, 40.0]);
    }

    #[test]
    fn a_percent_column_is_a_share_of_the_first_stage_and_its_ribbon_rows_the_points_between_shares() {
    let context = &Context::default();
        let block = funnel_block(context, serde_json::json!([{"percent": "n", "format": ".0%"}]), true).unwrap();
        let column = &block.columns[0];
        assert!(column.header.ends_with('%'), "{}", column.header);
        assert_eq!(texts(&column.cells), ["100", "50", "25"]);
        assert_eq!(texts(&column.ribbon_cells), ["\u{2212}50", "\u{2212}25"]);
    }

    #[test]
    fn a_change_of_previous_column_prints_the_step_rate_on_ribbon_rows_and_nothing_on_stage_rows() {
    let context = &Context::default();
        let block = funnel_block(context, serde_json::json!([{"change_of_previous": "n", "format": ".0%"}]), true).unwrap();
        let column = &block.columns[0];
        assert!(column.header.ends_with('%'), "{}", column.header);
        assert!(column.cells.is_empty(), "{:?}", texts(&column.cells));
        assert_eq!(texts(&column.ribbon_cells), ["\u{2212}50", "\u{2212}50"]);
    }

    #[test]
    fn an_aggregate_column_has_no_ribbon_rows() {
    let context = &Context::default();
        let block = funnel_block(context, serde_json::json!([{"aggregate": "sum", "source": "n", "format": ",d"}]), true).unwrap();
        assert!(block.columns[0].ribbon_cells.is_empty());
    }

    #[test]
    fn a_percent_column_over_a_zero_first_stage_refuses() {
    let context = &Context::default();
        let config = parse_config(&serde_json::json!({"entries": [{"percent": "n", "format": ".0%"}]}), "bar").unwrap();
        let rows: Vec<serde_json::Map<String, Value>> = [("A", 0.0), ("B", 1.0), ("C", 2.0)]
            .iter()
            .map(|(c, n)| serde_json::from_value(serde_json::json!({"cat": c, "n": n})).unwrap())
            .collect();
        let err = build_block(context,
            &config, &rows, "cat", &domain(), &[10.0, 30.0, 50.0], &test_fonts(), &style(), tab(),
            Side::Left, 6.0, None, &[], None, None, None, true,
        )
        .unwrap_err();
        assert!(err.contains("first stage"), "{err}");
    }

    #[test]
    fn an_integer_format_carries_no_pad() {
    let context = &Context::default();
        block_of(context, serde_json::json!([{"source": "units", "format": ",d", "label": "U"}])).unwrap();
    }
}
