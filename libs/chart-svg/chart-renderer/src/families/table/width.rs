//! A table's natural width: what a board with no authored width hugs.
//!
//! Board sizing asks for it (`layout_sizing.py::_make_chart_width_measurer`), so
//! the board hugs the width the table's columns need instead of the 800px theme
//! estimate. The laws under it are the engine's (`layout::families::table::width`);
//! what stays here reads this renderer's payload into them.
//!
//! The measure is a function of the table's resolved chart and its rows —
//! the formatted cell text and the table theme, both already in the payload —
//! so it takes exactly that and nothing else: no slot width, no board.

use diagnostic::Diagnostic;
use serde::Deserialize;
use serde_json::Value;

use super::bind::bind_chart;
use super::layout::column_inputs;
use super::layout::parse_column_width;
use super::svg_font_family;
use super::Chart;
use super::ColumnInputs;
use super::MeasureFonts;
use super::WidthHint;
use super::PAGINATION_GROW_CAP;
use crate::layout::IntrinsicWidth;
use layout::families::table::width::{hug, paginator_band_width, NaturalColumn, Pin};
use measure::FontBook;
use measure::Measure;

/// What the measure reads: the table's resolved chart, its rows, and the
/// fonts to measure in.
#[derive(Deserialize)]
#[serde(remote = "Self")]
pub struct MeasurePayload {
    pub resolved: Value,
    pub rows: crate::SharedRows,
    /// The declared type of each column of `rows`.
    pub schema: column_types::ColumnTypes,
    pub fonts_dir: Option<String>,
    /// `style.fonts.numeral`: the family the digits paint in, so the family they measure in.
    pub numeral_family: String,
    /// The board's number locale: the formatted cell text is what is measured.
    pub format_locale: ::bind::formats::locale::NumberLocale,
    /// The board's time locale: a date cell's month and day names.
    pub time_locale: d3rs::time_format::Locale,
    /// The board's time zone: an aware date cell prints its wall clock there.
    #[serde(default = "::bind::time_zone::utc", deserialize_with = "::bind::time_zone::deserialize")]
    pub time_zone: jiff::tz::TimeZone,
    /// The board's language: a column header derived from its name speaks it.
    #[serde(default)]
    pub language: display_text::language::Language,
    /// The board's `style.formats` alias table.
    #[serde(default)]
    pub formats: Option<serde_json::Map<String, Value>>,
    /// The board's plain-digit siblings of the adaptive formats.
    #[serde(default)]
    pub sub_unit_specs: Option<std::collections::BTreeMap<String, String>>,
    /// The `str()` text of each tagged cell in `rows`; filled when parsed.
    #[serde(skip)]
    pub cell_text: std::sync::Arc<::column_types::CellText>,
}

impl<'de> Deserialize<'de> for MeasurePayload {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut payload = MeasurePayload::deserialize(deserializer)?;
        payload.cell_text = std::sync::Arc::new(
            ::bind::rows::decode_cells(&mut payload.rows, &payload.schema).map_err(serde::de::Error::custom)?.text,
        );
        Ok(payload)
    }
}

/// A column's `width:`/`max_width:` as `natural_content_width` reads them.
pub(super) fn natural_column(col: &super::ColMeta, inputs: &ColumnInputs) -> Result<NaturalColumn, String> {
    let width = col.cfg.width.as_ref();
    let pin = match parse_column_width(width, 1.0)? {
        Some(fraction) if is_percent(width) => Some(Pin::Percent(fraction)),
        Some(px) => Some(Pin::Px(px)),
        None => None,
    };
    let max_width = if is_percent(col.cfg.max_width.as_ref()) {
        None
    } else {
        parse_column_width(col.cfg.max_width.as_ref(), 0.0)?
    };
    let name = col.name.as_str();
    Ok(NaturalColumn {
        pin,
        max_width,
        spark: col.cfg.spark.is_some(),
        demand: inputs.demands[name],
        header_demand: inputs.header_demands[name],
        word_floor: inputs.word_floors[name],
    })
}

fn is_percent(hint: Option<&WidthHint>) -> bool {
    matches!(hint, Some(WidthHint::Text(s)) if s.trim().ends_with('%'))
}

/// `measure_table_natural_width`: the width the table needs
/// to show every column — columns and outer padding, before any card padding —
/// or `None` with nothing to hug. A paginated table is at least as wide as its
/// pager band, so the "a–b / N" label is never dropped.
///
pub fn measure_natural_width(
    payload: &MeasurePayload,
    fonts: &FontBook,
) -> Result<Option<f64>, String> {
    Ok(measure_in_scope(payload, fonts)?.map(|width| width.preferred))
}

fn measure_in_scope(
    payload: &MeasurePayload,
    fonts: &FontBook,
) -> Result<Option<IntrinsicWidth>, String> {
    ::bind::formats::locale::with_number_locale(&payload.format_locale, || {
        ::bind::time_locale::with_time_locale(&payload.time_locale, || {
            ::bind::time_zone::with_time_zone(&payload.time_zone, || {
                display_text::language::with_language(payload.language, || {
                    natural_width_in_scope(payload, fonts)
                })
            })
        })
    })
}

fn natural_width_in_scope(
    payload: &MeasurePayload,
    fonts: &FontBook,
) -> Result<Option<IntrinsicWidth>, String> {
    payload.schema.check_rows(&payload.rows).map_err(|m| m.into_diagnostic().to_string())?;
    let chart = bind_chart(super::Source {
        resolved: &payload.resolved,
        rows: &payload.rows,
        types: &payload.schema,
        cell_text: &payload.cell_text,
        formats: payload.formats.as_ref(),
        sub_unit_specs: payload.sub_unit_specs.as_ref(),
    })
    .map_err(|d| d.to_string())?;
    natural_width(&chart, &payload.numeral_family, fonts).map_err(|d| d.to_string())
}

/// What a board can hug the table to: the narrowest it breaks no word at, and
/// the width at which every column shows (`None` with nothing to hug).
pub(super) fn natural_width(
    chart: &Chart,
    numeral_family: &str,
    fonts: &FontBook,
) -> Result<Option<IntrinsicWidth>, Diagnostic> {
    let _formats =
        super::BoardFormats::enter(chart.formats.as_ref(), chart.sub_unit_specs.as_ref());
    let th = &chart.resolved.style.table;
    let (rows, cols, cell_data) = (&chart.rows[..], &chart.cols, &chart.cell_data);
    // Integer sizes, SVG-safe families.
    let body_family = svg_font_family(
        th.font
            .family
            .as_deref()
            .ok_or("table payload: style.table.font.family missing")?,
    );
    let header_family = svg_font_family(
        th.header
            .font
            .family
            .as_deref()
            .ok_or("table payload: style.table.header.font.family missing")?,
    );
    let font_size = th
        .font
        .size
        .ok_or("table payload: style.table.font.size missing")?
        .trunc();
    let header_size = th.header.font.size.map_or(font_size, f64::trunc);
    let cell_pad = th.column_layout.cell_padding.trunc();
    let outer_padding = th.outer_padding.trunc();

    let inputs = column_inputs(
        cols,
        cell_data,
        rows,
        fonts,
        &MeasureFonts {
            body: measure::stand_in_family(&body_family),
            header: measure::stand_in_family(&header_family),
            numeral: numeral_family,
        },
        font_size,
        header_size,
        th.header.visible,
        cell_pad,
        th.spark.bar.width,
        &th.spark.value,
    )?;
    let natural: Vec<NaturalColumn> = cols
        .iter()
        .map(|c| natural_column(c, &inputs))
        .collect::<Result<_, _>>()?;
    let row_number_width = if th.row_numbers.visible {
        Measure { fonts }.row_number_column(
            &th.row_numbers.header,
            rows.len(),
            numeral_family,
            measure::stand_in_family(&header_family),
            font_size,
            th.column_layout.cell_padding,
        )?
    } else {
        0.0
    };
    let edges = 2.0 * outer_padding + th.row_scrollbar_band(rows.len());
    let row_number_width = row_number_width + super::bind::list_gutter(cols);

    // Only the page size can paginate an unbounded table; a slot short enough
    // to paginate is not known here.
    let page_rows = if th.pagination.enabled && !th.pagination.scrolls_rows(rows.len()) {
        th.pagination.page_rows
    } else {
        None
    };
    let band = match page_rows {
        Some(page_rows) if rows.len() > page_rows + PAGINATION_GROW_CAP => {
            // The size, else 11.
            let font_size = th.paginator.font.size.map_or(11, |s| s.trunc() as i64) as f64;
            let family = measure::stand_in_family(&body_family);
            Some(paginator_band_width(
                |text| fonts.measure(text, family, font_size),
                th.paginator.item_width,
                rows.len(),
                page_rows,
                th.outer_padding,
            )?)
        }
        _ => None,
    };
    let Some(hugged) = hug(
        &natural,
        th.column_layout.content_headroom,
        cell_pad,
        row_number_width + edges,
        band,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(IntrinsicWidth {
        min: hugged.min,
        preferred: hugged.preferred,
    }))
}
