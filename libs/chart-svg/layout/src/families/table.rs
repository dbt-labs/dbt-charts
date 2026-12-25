//! A flat table of text columns: a header row over body rows, each cell one line of start-aligned
//! text in a column the table sizes itself. It lays out under the family contract (`Family::layout`): `plan` decides
//! what a width and the style decide (the columns' widths, every row's place, the table's height, the
//! [`TableDecisions`] a final pass freezes), `draw` places the nodes and the pagers.
//!
//! The rules are cited at each law. The
//! table's root `<svg>` is part of the DOM contract and is emitted here. A table that needs a law
//! this slice does not port is refused by name.
//!
//! `plan` is the columns' widths at a width (p95 demand and word
//! floor per column, compact columns at their natural width, text columns sharing the rest,
//! cluster-equalized and floored), the one-step fit cascade (padding to half, at least 6), every row's
//! place and the table's height; the widths are the shaped advances of
//! `measure::shaped::FontBook::run`. `draw` is the header, its divider, the stripes and the
//! cells with the table's root `<svg>`. Under `column_layout.overflow: scroll` (the default) a table whose columns
//! pass its slot allocates them the width they need (`scroll_plan`) and `draw` places its header and rows in clipped
//! scroll panes under a scrollbar (`scroll_panes`), with the runtime `table_scroll.js` embedded; `column_layout.freeze` pins its leading columns in panes of their own. Under `pagination.mode: scroll` (the default) a table with more rows than a page (`visible_rows`) draws
//! them all in a viewport of `page_rows` rows, or as many as its slot holds, with a y scrollbar and a row-range pager
//! (`pager`). Under `pagination.mode: pages` it draws each page (at most `STATIC_MULTI_PAGE_MAX_PAGES`) in a toggle
//! group with that page's pager, and `table_pagination.js` embedded, as a static export does (no page runtime
//! binds the controls). A host that ships the page runtime (`Table::page_runtime`) embeds no script: the table pools its
//! rows for the runtime (`Pool`), up to `ROW_POOL_CAP`, and past that draws the page it opens on. [`TableFaces::of`] reads the body and header faces off the chart's total `TableChartStyle`.

use bind::context::Context;
use std::borrow::Cow;
use bind::table::sanitize_color;
use bind::table_conditional::glyph_run as glyph_run_text;
use board_model::primitives::DividerStyle;
use board_model::style::style::Style;
use board_model::style::table::{RowNumberAlign, CellAlign, TableMaxLines, ColumnOverflow, PaginationConfig, PaginationMode, TableChartStyle};
use d3rs::py_float::py_float_sum;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use measure::SAMPLE_ROWS;
use pyrepr::py_str_repr;
use scene::{Attrs, Chars, Escape, Extent, Node, Role, Run};

use super::failed::Face;
use width::{grow_toward_header, hug, natural_auto_widths, paginator_band_width, Natural, NaturalColumn, Pin};
pub mod list;
mod pager;
mod spark;
pub mod width;
use crate::board::band::TitleShift;
use crate::family::TOLERANCE;
use crate::board::height::TABLE_PAGINATION_CONTROL_HEIGHT;
use crate::board::width::IntrinsicWidth;
use crate::contract;
use crate::pattern::library;
use bind::tooltip::escape_semicolons;
use crate::family::{Constraints, Family, Height, Layout};
use crate::title::{chart_title_spec, TitleMetrics, TITLE_ASCENT_RATIO};
use board_model::primitives::LineLimit;
use bind::bound::{
    CellLink, CellPaint, ColumnWidth, FacePins, NumberCell, RowRole, SortKind, Table, TableCell,
    TableColumn,
};
use board_model::facet::FontWeightValue;

/// table.rs:`SWATCH_SIZE`: the square a swatch cell paints; `SWATCH_CELL_DEMAND` adds 4px of breathing room.
const SWATCH_SIZE: f64 = 14.0;
const SWATCH_CELL_DEMAND: f64 = 18.0;
/// The inset a spark mark draws inside its cell (`render_spark_cell`'s padding), counted twice in a bar column's demand.
const SPARK_CELL_PADDING: f64 = 8.0;
/// common.rs:`SUFFIX_GAP`: the gap between a number and its magnitude word, and between a prefix and the number.
const SUFFIX_GAP: f64 = 3.0;
/// layout.rs:`SPARK_LANE_MIN_WIDTH` and `SPARK_LANE_AUTO_WIDTH`: the narrowest a `spark.value` column leaves its mark, and the mark
/// width its demand reckons with when the column authors none and its mark is no bar.
const SPARK_LANE_MIN_WIDTH: f64 = 16.0;
const SPARK_LANE_AUTO_WIDTH: f64 = 64.0;
/// The face the decimal pad's units compose from (`_measurer_for_composition`): the numeral family's own
/// vendored cut, which is Source Serif 4 for a serif numeral and Inter Variable otherwise.
fn pad_family(numeral: &str) -> &'static str {
    if numeral.contains("Source Serif") {
        "Source Serif 4"
    } else {
        "Inter Variable"
    }
}

/// table.rs:`PAGINATION_GROW_CAP`: rows past `page_rows` that still draw on one page.
const PAGINATION_GROW_CAP: usize = 2;
/// The most rows a table draws into the page: a live one pre-draws every row (about 4 KB each at a dozen columns) for the
/// page to sort and filter in place, and a scrolling one scrolls them. A longer table pages through its variable.
pub const ROW_POOL_CAP: usize = 3000;
/// table.rs:`STATIC_MULTI_PAGE_MAX_PAGES`: the most pages a static export pre-renders. The pager still counts every page
/// and disables the ones past the cap.
const STATIC_MULTI_PAGE_MAX_PAGES: usize = 20;

/// The plain-text rendering's line on how a static export paginated a table: its rows, the rows a page shows, the table's
/// pages and what the file carries of them, as the plain-text rendering prints it. `rendered_pages` is at most
/// `STATIC_MULTI_PAGE_MAX_PAGES`.
pub fn pagination_line(total_rows: usize, page_rows: usize, total_pages: usize) -> String {
    let rendered_pages = total_pages.min(STATIC_MULTI_PAGE_MAX_PAGES);
    let carried = if rendered_pages < total_pages { format!("the first {rendered_pages} pages") } else { format!("all {total_pages} pages") };
    let digits = total_rows.to_string();
    let grouped = digits.as_bytes().rchunks(3).rev().map(|group| std::str::from_utf8(group).unwrap_or_default()).collect::<Vec<_>>().join(",");
    format!("{grouped} rows, {page_rows} a page, {total_pages} pages; the static file carries {carried}")
}
/// A column whose demand is within this is compact: pinned at its natural width, where a wider one shares what is left.
const COMPACT_DEMAND_CEILING: f64 = 220.0;
/// layout.rs:`PROPORTIONAL_CAP`. Share of a budget one text column may take.
const PROPORTIONAL_CAP: f64 = 0.6;
/// layout.rs:`OVERFLOW_EPSILON`. Float noise in a sum of widths that mathematically fits.
const OVERFLOW_EPSILON: f64 = 1e-6;
/// layout.rs:`lay_out`'s `ALIGN_EPSILON`: left runs whose right edges differ by more never stack.
const ALIGN_EPSILON: f64 = 1e-6;

/// layout.rs:`overflows`. The breathing room the fit cascade leaves a short header.
const CASCADE_BREATHING: f64 = 4.0;
/// layout.rs:`lay_out`'s fit cascade: the type a table that still overflows steps down to, how much shorter its
/// rows get, and the shortest they go.
/// table.rs:`ANTI_DANGLE_MAX_OVERFLOW`, `ANTI_DANGLE_MAX_SQUEEZE` and `ANTI_DANGLE_MIN_ROW_H`: a table with `wrap: false` whose last one or two
/// rows would strand on a page of their own squeezes its rows by at most 15% (never under 20px) and shows them all on one.
const ANTI_DANGLE_MAX_OVERFLOW: usize = 2;
const ANTI_DANGLE_MAX_SQUEEZE: f64 = 0.15;
const ANTI_DANGLE_MIN_ROW_H: f64 = 20.0;
const STEPPED_FONT_SIZE: f64 = 11.0;
const STEPPED_ROW_SHRINK: f64 = 4.0;
const STEPPED_ROW_FLOOR: f64 = 16.0;
/// layout.rs:`SHORT_HEADER_CHARS`. A header of at most this many characters stays on one line: it drives the fit
/// cascade, and a scrolling table never wraps it.
const SHORT_HEADER_CHARS: usize = 12;

/// layout.rs:`HEADER_LINE_LIMIT`: header lines past which a table in a chart cell warns.
const HEADER_LINE_LIMIT: usize = 2;

/// layout.rs:`TALL_CELL_MIN_LINES`: fewest lines a wrapped cell takes before it can warn as a tower.
const TALL_CELL_MIN_LINES: usize = 4;
/// layout.rs:`TUKEY_FENCE`: how far past a column's interquartile range a cell may run before it is an outlier.
const TUKEY_FENCE: f64 = 1.5;

/// layout.rs:`nearest_rank`: the nearest-rank `percent`th percentile of `sorted`; an empty column is one line.
fn nearest_rank(sorted: &[usize], percent: f64) -> usize {
    let rank = (percent / 100.0 * sorted.len() as f64).ceil() as usize;
    rank.checked_sub(1).and_then(|at| sorted.get(at)).copied().unwrap_or(1)
}

/// layout.rs:`column_max_lines`: the lines a text column's cells may draw under `setting`, `None` for no limit.
/// `natural` is every body row's line count wrapped without a limit; the square cap is the bound
/// WARN-TABLE-CONTENT-TALLER-THAN-WIDE checks.
fn column_max_lines(setting: TableMaxLines, natural: &[usize], content: f64, line_height: f64) -> Option<usize> {
    let square = ((content / line_height).floor() as usize).max(1);
    let mut sorted = natural.to_vec();
    sorted.sort_unstable();
    match setting {
        TableMaxLines::Limit(limit) => limit.max_lines(),
        TableMaxLines::Square => Some(square),
        TableMaxLines::Percentile(percent) => Some(nearest_rank(&sorted, f64::from(percent)).min(square)),
        TableMaxLines::TrimOutliers => {
            let (q1, q3) = (nearest_rank(&sorted, 25.0), nearest_rank(&sorted, 75.0));
            let fence = (q3 as f64 + TUKEY_FENCE * (q3 - q1) as f64).floor() as usize;
            Some(fence.min(square))
        }
    }
}

/// The two text faces a table paints: its cells' and its header's.
#[derive(Debug, Clone, PartialEq)]
pub struct TableFaces {
    pub body: Face,
    pub header: Face,
    /// The numeral face (`style.fonts.numeral`) a number paints in, at the body's size, weight and ink.
    pub numeral: Face,
    /// The board's font color (`board_style.font_color`): a linked cell's text and a row band's tint.
    pub link_ink: String,
    pub title: Option<TableTitle>,
    pub subtitle: Option<TableSubtitle>,
    /// The "No results" headline of a table over no rows: `style.empty_state`'s size and ink in the body's family.
    pub empty: Face,
    /// The filters line under that headline: the chart title's subtitle face.
    pub filters: Face,
}

/// A table's title as it draws: the authored text cased by the title font, its face, slant and overflow.
#[derive(Debug, Clone, PartialEq)]
pub struct TableTitle {
    /// The cased title, which the band wraps and measures.
    pub text: String,
    /// The title as authored: it rides along as `<title>` when the drawn lines differ from `text`.
    pub authored: String,
    pub face: Face,
    pub slant: String,
    pub max_lines: LineLimit,
}

/// A table's subtitle as it draws: in its own letter case and the table's own font family at the subtitle's size and ink.
#[derive(Debug, Clone, PartialEq)]
pub struct TableSubtitle {
    /// The subtitle in its letter case, which the band wraps and measures and which rides along as `<title>` when the drawn
    /// lines differ from it.
    pub text: String,
    pub face: Face,
    pub slant: String,
    pub max_lines: LineLimit,
}

impl TableFaces {
    /// The faces `style` paints in. The body's ink is
    /// the table's font color, or the column defaults' (bind.rs:`bind_drawn`); the header's weight is the header font's.
    ///
    /// `title` and `subtitle` are the authored texts and `width` the chart's outer width, which picks the title's
    /// tier (`title_band`'s `style.title_font`, `chart_title_spec`).
    pub fn of(style: &TableChartStyle, placed: &Style, title: Option<&str>, subtitle: Option<&str>, width: f64, pins: &FacePins) -> Result<Self, Diagnostic> {
        // bind.rs:`bind_drawn`: the font's own color passes as written, and an
        // empty ink as `fill=""`, which is no color.
        // bind.rs:`bind_drawn`: `column_defaults.font.color` replaces the font's, and a header with no color of its own
        // takes it (bind refuses every color that names a query column, which is per-row paint rather than an ink).
        let default_ink = style.column_defaults.font.as_ref().and_then(|font| font.color.as_ref()).filter(|_| !pins.column_ink)
            .map(|color| sanitize_color(Some(color.as_str()))).transpose()?.flatten();
        let body_ink = default_ink.unwrap_or_else(|| style.font.color.as_str().to_string());
        let header = &style.header.font;
        // bind.rs:`look`: `font_compact.weight` replaces the header's when the body starts at 11px or less.
        let header_weight = match style.header.font_compact.as_ref().and_then(|compact| compact.weight.as_ref()) {
            Some(weight) if style.font.size.trunc() <= 11.0 => weight,
            _ => &header.weight,
        };
        let header_ink = sanitize_color(Some(header.color.as_str()))?.unwrap_or_else(|| body_ink.clone());
        let title = title.filter(|text| !text.is_empty()).map(|text| table_title(text, placed, width)).transpose()?;
        let subtitle = subtitle.filter(|text| !text.is_empty()).map(|text| table_subtitle(text, style, placed)).transpose()?;
        let numeral = placed.fonts.get("numeral");
        let numeral_family = numeral.and_then(|font| font.family.as_ref()).ok_or_else(|| diag::err_internal("style.fonts.numeral.family is unset after the theme cascade"))?;
        let numeral_features = numeral.and_then(|font| font.features.as_ref()).ok_or_else(|| diag::err_internal("style.fonts.numeral.features is unset after the theme cascade"))?;
        let (empty, filters) = (&style.empty_state.font, &placed.charts.title.base.subtitle.font);
        Ok(Self {
            empty: Face::of(style.font.family.as_str(), &style.font.features, empty.size, &empty.weight, empty.color.as_str()),
            filters: Face::of(filters.family.as_str(), &filters.features, filters.size, &filters.weight, filters.color.as_str()),
            link_ink: placed.font.color.as_str().to_string(),
            numeral: Face::of(numeral_family.as_str(), numeral_features, style.font.size, &style.font.weight, &body_ink),
            body: pinned_face(
                pins.body_family.as_deref(), (style.font.family.as_str(), &style.font.features),
                ( style.font.size, &style.font.weight, &body_ink)),
            header: pinned_face(
                pins.header_family.as_deref(), (header.family.as_str(), &header.features),
                ( header.size, header_weight, &header_ink)),
            title,
            subtitle,
        })
    }
}

/// A face in its `pinned` stack as it paints, else in the style's `family`.
fn pinned_face(pinned: Option<&str>, (family, features): (&str, &[impl AsRef<str>]), (size, weight, ink): (f64, &FontWeightValue, &str)) -> Face {
    Face::of(pinned.unwrap_or(family), features, size, weight, ink)
}

fn table_title(text: &str, placed: &Style, width: f64) -> Result<TableTitle, Diagnostic> {
    let font = &placed.charts.title.font;
    let (size, weight, family) = chart_title_spec(placed, &placed.charts.title, width)?;
    let cased = display_text::case::apply_case(text, font.case.as_str()).map_err(diag::err_internal)?;
    Ok(TableTitle { text: cased, authored: text.to_string(), face: Face::of(&family, &font.features, size, &weight, font.color.as_str()), slant: font.style.as_str().to_string(), max_lines: placed.charts.title.base.max_lines })
}

/// layout.rs:`title_band`'s subtitle: `charts.title.subtitle`'s size, weight, ink and slant in the table's own
/// font family (`style.table.font.family`), in its own letter case.
fn table_subtitle(text: &str, style: &TableChartStyle, placed: &Style) -> Result<TableSubtitle, Diagnostic> {
    let subtitle = &placed.charts.title.base.subtitle;
    let font = &subtitle.font;
    let cased = display_text::case::apply_case(text, font.case.as_str()).map_err(diag::err_internal)?;
    Ok(TableSubtitle { text: cased, face: Face::of(style.font.family.as_str(), &style.font.features, font.size, &font.weight, font.color.as_str()), slant: font.style.as_str().to_string(), max_lines: subtitle.max_lines })
}

#[derive(Debug, Clone, Copy)]
pub struct TableCard<'a> {
    pub context: &'a Context,
    pub table: &'a Table,
    pub style: &'a TableChartStyle,
    pub faces: &'a TableFaces,
    /// The chart cell the table is drawn in; a table that is not one (a pie's attached table) cannot scroll.
    pub cell: Option<Cell<'a>>,
}

/// The chart cell a table scrolls in: its chart's id, which names the scroll panes and the clip, and the padding the
/// cell's card and the chart take (left, right, top, bottom), which the clip reaches back out over
/// (`svg_utils.card_box`).
#[derive(Debug, Clone, Copy)]
pub struct Cell<'a> {
    pub id: &'a str,
    /// Which placement of the chart in the board this is, 0 for the first: a later one scopes its clip apart.
    pub placement: usize,
    pub padding: (f64, f64, f64, f64),
}

/// A table that scrolls: the cell it scrolls in, how far its columns pass the slot (`max_x`, 0 when they fit), how far its
/// rows pass the viewport (`max_y`) and, when its rows outnumber a page, their viewport.
#[derive(Debug, Clone, PartialEq)]
struct Scroll {
    max_x: f64,
    max_y: f64,
    id: String,
    padding: (f64, f64, f64, f64),
    rows: Option<RowScroll>,
    /// A pooled page the sort or the pager can make taller than the body scrolls on y: the runtime sets its range per page.
    page_overflow: bool,
    /// A pooled page's rows bottom: the x scrollbar ends there, and the runtime moves it with the page.
    follows: Option<f64>,
    /// The leading columns `column_layout.freeze` pins while the rest scroll sideways; only a table that scrolls on x has any.
    frozen: Option<Frozen>,
}

/// The pinned columns: how many, and where the last one ends (layout.rs:`lay_out`'s `frozen_cols` and `frozen_w`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frozen {
    columns: usize,
    right: f64,
}

/// The viewport of a body that scrolls its rows (layout.rs:`lay_out`'s `n_shown` and `scroll_half`): `shown` rows and half
/// of the next, which says there is more and lets the top of the viewport rest on a row at every offset.
#[derive(Debug, Clone, PartialEq)]
struct RowScroll {
    shown: usize,
    /// The rows' height the viewport shows, and how far the rows scroll past it.
    viewport: f64,
    max_y: f64,
}

/// A body that pages its rows (layout.rs:`lay_out`'s `static_multi_page`): every page is drawn into a toggle group of its
/// own, the first shown, and `table_pagination.js` flips them. Under the page runtime (`live`, rows past the row pool's cap)
/// the one page the table opens on is drawn, and its pager commits the page variable.
#[derive(Debug, Clone, PartialEq)]
struct Paged {
    id: String,
    per_page: usize,
    /// The 1-based page the table opens on.
    open: usize,
    live: bool,
}

/// The rows a table under the page runtime pools (layout.rs:`pool_page_rows`): every row drawn once in query order, which
/// the runtime sorts, filters and pages in the page.
#[derive(Debug, Clone, PartialEq)]
struct Pool {
    id: String,
    /// The 1-based page the table opens on.
    open: usize,
    /// The rows a page holds.
    page_rows: usize,
    /// The open page's rows bottom, and the tallest page's when a sort can gather taller rows than it holds.
    rows_end: f64,
    rows_end_max: Option<f64>,
    /// The room under the open page's rows inside the canvas, which a row that opens its lists uses before the host grows the
    /// board; only a table with a list to open publishes it.
    slack: Option<f64>,
    /// The rows a page holds, which the pagers count by, and whether the rows outnumber one: only then does the pool draw pagers.
    per_page: usize,
    paginated: bool,
}

/// The trailing summary rows a scrolling body hangs under its viewport, `y` below the rows' top.
#[derive(Debug, Clone, PartialEq)]
struct Pinned {
    rows: usize,
    y: f64,
}

/// What a width decides, shared by the least height and the drawing.
#[derive(Debug, Clone, PartialEq)]
struct Plan {
    width: f64,
    /// `int(outer_padding)`: the inset every column, rule and title starts at, on each side, and the title's drop.
    outer: f64,
    /// Where each column starts and how wide it is.
    columns: Vec<(f64, f64)>,
    /// The row-number column's width, which leads the columns; 0 without row numbers.
    numbers: f64,
    /// The cells' padding, truncated as the theme's is (bind.rs:`bind_drawn`), after the fit cascade.
    pad: f64,
    /// The body and header type and the row height after the fit cascade, which steps them down to 11px and 4px
    /// shorter when the cells still overflow at the stepped padding.
    font_size: f64,
    header_size: f64,
    /// The (stepped) row height before any row grows to its tallest wrapped cell: what a spark mark is sized by.
    row_height: f64,
    /// Each row's height: the (stepped) row height, grown to the tallest wrapped cell.
    row_heights: Vec<f64>,
    /// Each header's lines, empty with the header hidden.
    header_lines: Vec<Lines>,
    /// The line a wrapped header advances by.
    header_line_height: f64,
    /// The line a wrapped cell advances by.
    line_height: f64,
    /// Each column's wrapped cells, one entry per row: `None` for a cell on one line.
    cell_lines: Vec<Vec<Option<Vec<String>>>>,
    /// How far each row grows to open its lists, and whether they draw shut.
    lists: list::Lists,
    /// Each column's cells painted through `cut_cell`, one entry per row: every text cell of a `wrap: false` table, and a wrapping one that still overruns.
    cuts: Vec<Vec<bool>>,
    /// Each column's wrapped cells a line limit the author set cut, which count into WARN-TABLE-TEXT-TRUNCATED.
    warned_cuts: Vec<Vec<bool>>,
    content_width: f64,
    /// Set when the columns pass the slot (`column_layout.overflow: scroll`) or the rows outnumber a page: the table scrolls
    /// in its cell. `None` when both fit.
    scroll: Option<Scroll>,
    /// Set when the rows outnumber a page and `pagination.mode` is `pages`.
    paged: Option<Paged>,
    /// Set when the host ships the page runtime and the rows fit its pool.
    pool: Option<Pool>,
    /// The page runtime is on: the table embeds no script, and the host binds its controls.
    runtime: bool,
    /// The rows `page_rows` asked a page or viewport to show when the slot holds fewer (`drawn`, `requested`), which the table warns about.
    squeezed: Option<(usize, usize)>,
    /// Where the scroll panes end: a scrolling body's viewport, else the canvas's rows and the gap its
    /// pages hold (layout.rs:`lay_out`'s `body_bottom`).
    body_bottom: f64,
    /// The summary rows a scrolling body hangs under its viewport.
    pinned: Option<Pinned>,
    /// `int(row_height * 0.4)`: the gap opened before a summary or total row that follows a value row.
    summary_gap: f64,
    /// The data rows before each row, and in all (layout.rs:`lay_out`'s `data_rank`): a summary row takes no number in a pager.
    ranks: Vec<usize>,
    /// The width the columns share: the table's, less the band a body that scrolls its rows reserves for its scrollbar.
    view_width: f64,
    /// The band under the rows the x scrollbar takes, so the bar never covers a row; 0 when the columns fit.
    bar_band: f64,
    /// The title band's height above the header; 0 with no title.
    title_height: f64,
    /// Whether the table has a title, which a `cols` row aligns by.
    titled: bool,
    /// The title's baseline, drawn when the table has a title.
    title_baseline: f64,
    /// The subtitle's baseline, drawn when the table has a subtitle.
    subtitle_baseline: f64,
    /// The lines the title and the subtitle draw in, empty without one.
    title_lines: Lines,
    subtitle_lines: Lines,
    /// layout.rs:`lay_out`'s WARN-TABLE-CONTENT-TALLER-THAN-WIDE and WARN-TABLE-HEADER-EXTRA-WRAP, which a table in a chart cell raises
    /// while it wraps its cells and its headers.
    taller_warnings: Vec<Diagnostic>,
    /// layout.rs:`lay_out`'s WARN-TABLE-COLUMNS-OVERFLOW: the table's columns sum past its width.
    overflow_warning: Option<Diagnostic>,
    /// The columns pass the table's width, so the table clips itself to its card: unclipped, they would paint over what sits
    /// beside it.
    clip: bool,
    /// layout.rs:`lay_out`'s WARN-TABLE-NUMERIC-ALIGN-LEFT and WARN-TABLE-ALIGN-NO-VISIBLE-EFFECT, one per left-aligned number column.
    align_warnings: Vec<Diagnostic>,
    header_warnings: Vec<Diagnostic>,
    header_height: f64,
    /// The header band rows above the leaf header (`Table::header_spans`), each `header_height` tall; 0 under a hidden header.
    band_rows: usize,
    /// Where the leaf header starts: under the title band and the header bands.
    leaf_top: f64,
    header_baseline: f64,
    header_rule_y: f64,
    /// The span of the rule under each column (`header_rule_span`), for a header divider that is not continuous.
    header_rules: Vec<(f64, f64)>,
    rows_top: f64,
    /// Each number column's lane (`None` for any other column).
    lanes: Vec<Option<Lane>>,
    /// The units a trimmed number's pad is composed from; `None` when no cell is padded.
    pad_units: Option<(String, String)>,
    /// The "No results" body of a table over no rows, which has no columns, header or rows to place.
    empty: Option<EmptyBody>,
    /// Where the pager sits: right under the open page's rows.
    pager_y: f64,
    /// The least height the table draws at: its title band and header, the one-page floor and the pager's band.
    min_height: f64,
    /// The table's height: the `<svg>`'s.
    height: f64,
}

/// Where a zero-row table's text sits (`layout.rs:lay_out_empty`): the headline's baseline, and under it the filters
/// line cut to the table's width.
#[derive(Debug, Clone, PartialEq)]
struct EmptyBody {
    headline_y: f64,
    filters: Option<String>,
}

/// layout.rs:`EMPTY_LINE_GAP`: between the headline and the filters line under it.
const EMPTY_LINE_GAP: f64 = 6.0;

/// table.rs:`HEADER_RULE_GAP`: how far a header rule under one column keeps from the column's edges.
const HEADER_RULE_GAP: f64 = 4.0;

/// layout.rs:`header_rule_span`: the rule under one column. A column with a lane centers on the column at the wider of its label
/// and its lane; any other starts at the padding and spans the wider of its label and the content. It is kept `HEADER_RULE_GAP`
/// off both edges and drawn only when something is left.
fn header_rule_span(x: f64, width: f64, pad: f64, label_w: f64, lane: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (x1, x2) = match lane {
        Some((left, right)) => {
            let rule_w = label_w.max(right - left);
            let center = x + width / 2.0;
            (center - rule_w / 2.0, center + rule_w / 2.0)
        }
        None => (x + pad, x + pad + label_w.max(width - 2.0 * pad)),
    };
    let (x1, x2) = (x1.max(x + HEADER_RULE_GAP), x2.min(x + width - HEADER_RULE_GAP));
    (x2 > x1).then_some((x1, x2))
}

/// What a column's cells take in each lane (layout.rs:`measure_numeric_lane`), the widest of each. A column with no number or date
/// measures none.
struct LaneWidths {
    digits: f64,
    prefix: f64,
    glyph: f64,
    suffix: f64,
    /// The space between a glyph and a prefix when a cell shows both.
    gap: f64,
    magnitude: bool,
    /// Each left-run row's digits as (start past the padding, width), which the alignment warnings compare.
    runs: Vec<(f64, f64)>,
    /// A summary row's digits width where it is detached from the lane: more than one digit longer than the body's widest.
    /// Its digits still end at the lane's number edge, but its prefix hugs them and its width is its own.
    detached: Vec<Option<f64>>,
}

impl LaneWidths {
    /// layout.rs:`NumericLane::value_w`: the value text's width, glyph, prefix, digits and suffix with their gaps.
    fn value_width(&self) -> f64 {
        self.width_around(self.digits)
    }

    /// The lane's value width when its digits are `digits` wide.
    fn width_around(&self, digits: f64) -> f64 {
        let reserved = self.prefix + self.gap + self.glyph;
        reserved + if reserved > 0.0 { SUFFIX_GAP } else { 0.0 } + digits + if self.magnitude { SUFFIX_GAP } else { 0.0 } + self.suffix
    }

    /// The narrowest a number column's content can be: the lane, and each detached summary's own width.
    fn floor_width(&self) -> f64 {
        self.detached.iter().flatten().fold(self.value_width(), |floor, &own| floor.max(self.width_around(own)))
    }
}

/// layout.rs:`measure_numeric_lane`. A date wider than `date_cap` is cut at paint time, so its lane is no wider than that. The
/// body rows set the digits' width; a summary row widens it when it has at most one more digit than the body's widest, and
/// otherwise detaches (`LaneWidths::detached`). The rule counts digits, as the authored "one digit longer" reads, so a separator or a narrow figure never tips it.
fn measure_lane(column: &TableColumn, roles: &[RowRole], measure: &Measurer, font_size: f64, date_cap: f64) -> Result<LaneWidths, Diagnostic> {
    let advance = |cell: &TableCell, text: &str| measure.cell_advance(column, cell, text, font_size).map_err(diag::err_internal);
    let left_run = column.is_left_run();
    let (mut digits, mut prefix, mut glyph, mut suffix) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut numbers: Vec<(usize, usize, f64)> = Vec::new();
    for (row, (cell, paint)) in column.cells.iter().zip(&column.paint).enumerate() {
        let glyph_width = |cell: &TableCell| paint.glyph.as_deref().map_or(Ok(0.0), |text| advance(cell, text));
        match cell {
            TableCell::Number(number) => {
                // An ASCII hyphen is stripped, though no formatter emits one: the minus sign stays measured.
                let text = measure.digits(number);
                let unsigned = text.trim_start_matches('-');
                let measured = advance(cell, unsigned)?;
                numbers.push((row, unsigned.chars().filter(char::is_ascii_digit).count(), measured));
                glyph = glyph.max(glyph_width(cell)?);
                prefix = prefix.max(number.prefix.as_deref().map_or(Ok(0.0), |text| advance(cell, text))?);
                suffix = suffix.max(number.suffix.as_deref().map_or(Ok(0.0), |text| advance(cell, text))?);
                if left_run {
                    let lead = match (paint.glyph.as_deref(), number.prefix.as_deref()) {
                        (Some(glyph), Some(prefix)) => Some(format!("{glyph} {prefix}")),
                        (Some(glyph), None) => Some(glyph.to_string()),
                        (None, prefix) => prefix.map(str::to_string),
                    };
                    let lead = lead.map_or(Ok(0.0), |lead| advance(cell, &lead).map(|width| width + SUFFIX_GAP))?;
                    runs.push((lead + advance(cell, &text[..text.len() - unsigned.len()])?, measured));
                }
            }
            TableCell::Date(text) => {
                digits = digits.max(advance(cell, text)?);
                glyph = glyph.max(glyph_width(cell)?);
            }
            TableCell::Text(_) | TableCell::Null | TableCell::Tabular(_) | TableCell::TabularNull | TableCell::List(_) => {}
        }
    }
    let body_count = numbers.iter().filter(|&&(row, ..)| !roles[row].is_summary()).map(|&(_, count, _)| count).max();
    let mut detached = vec![None; column.cells.len()];
    for &(row, count, measured) in &numbers {
        if !left_run && roles[row].is_summary() && body_count.is_some_and(|body| count > body + 1) {
            detached[row] = Some(measured);
        } else {
            digits = digits.max(measured);
        }
    }
    if column.is_date_lane() {
        digits = digits.min(date_cap);
    }
    let magnitude = column.cells.iter().find_map(|cell| match cell {
        TableCell::Number(number) => number.suffix.as_ref().map(|_| number.magnitude_suffix),
        _ => None,
    });
    let gap = if glyph > 0.0 && prefix > 0.0 { measure.book.run(" ", &Font { family: &measure.numeral, size: font_size, weight: measure.body_weight, italic: false, features: &measure.numeral_features }).map(|run| run.advance).map_err(diag::err_internal)? } else { 0.0 };
    Ok(LaneWidths { digits, prefix, glyph, suffix, gap, magnitude: magnitude.unwrap_or(false), runs, detached })
}

/// Where a number column's three lanes sit: the x each is anchored at and the digits' width.
#[derive(Debug, Clone, PartialEq)]
struct Lane {
    /// Where a glyph's tspan ends: left of the prefix lane and the gap between them.
    glyph_x: f64,
    prefix_x: f64,
    number_x: f64,
    number_width: f64,
    suffix_x: f64,
    /// `align: left` on a number column: each cell is one start-anchored run at the padding, beside no lane.
    left_run: bool,
    /// The column's padded left edge, where a left run starts.
    left_x: f64,
    /// Each row's digits width where a summary cell detaches its prefix from the lane (`LaneWidths::detached`).
    detached: Vec<Option<f64>>,
    /// The lane's whole span, prefix's left edge to suffix's right edge, which a header rule under the column is as wide as; none
    /// for a column that measured no digits (`lane_extents`).
    extent: Option<(f64, f64)>,
    /// A `spark.value` column's mark lane as (x, width): the mark draws there, beside this value lane.
    mark: Option<(f64, f64)>,
}

/// layout.rs:`numeric_lane_positions`: the number lane's right edge puts its widest cell's center on the
/// content's midpoint, the prefix sits `SUFFIX_GAP` left of the digits when any row shows one, and a
/// magnitude word `SUFFIX_GAP` right (a unit touches). A band that pokes past one side of the content while
/// the other has room shifts by the smaller of the overflow and that room. `reach` is the widest digits a prefix hangs left of: the
/// body's, or a detached summary's own.
fn lane_positions(x: f64, width: f64, pad: f64, (digits, prefix, suffix): (f64, f64, f64), reach: f64, magnitude: bool) -> (f64, f64, f64) {
    let (left, right) = (x + pad, x + width - pad);
    let number_x = (left + right) / 2.0 + digits / 2.0;
    let suffix_x = number_x + if magnitude { SUFFIX_GAP } else { 0.0 };
    let prefix_x = number_x - digits - if prefix > 0.0 { SUFFIX_GAP } else { 0.0 };
    let overflow_left = left - (number_x - reach - if prefix > 0.0 { SUFFIX_GAP } else { 0.0 } - prefix);
    let overflow_right = (suffix_x + suffix) - right;
    let shift = if overflow_left > 0.0 && overflow_right < 0.0 {
        overflow_left.min(-overflow_right)
    } else if overflow_right > 0.0 && overflow_left < 0.0 {
        -overflow_right.min(-overflow_left)
    } else {
        0.0
    };
    (prefix_x + shift, number_x + shift, suffix_x + shift)
}

impl Plan {
    /// A titled table's (ascent, tail) in its `cols` row's title band (layout.rs:`title_geometry`): the
    /// baseline below the table's top, and the body's top below the baseline. A table with only a subtitle has
    /// none: it takes no shift and adds nothing to the row (title_shift.rs:`chart_title_metrics`).
    fn title_metrics(&self) -> Option<(f64, f64)> {
        self.titled.then_some((self.outer + self.title_baseline, self.title_height - self.title_baseline))
    }

    /// layout.rs:`lay_out`'s warnings, in the order it raises them: the cells that wrap taller than their column is wide, a title
    /// or subtitle the overflow mode cut (WARN-CHART-TITLE-TRUNCATED, which names the title as cased), the headers that need
    /// more than two lines, the WARN-TABLE-SCROLL-ROWS-CAPPED cap, and WARN-TABLE-PAGE-SQUEEZED when the slot holds fewer rows
    /// than `page_rows` asked a viewport or a page to show.
    fn warnings(&self, card: &TableCard) -> Vec<Diagnostic> {
        let n_rows = card.table.rows();
        let faces = card.faces;
        let cut = |chart: &str, field: &str, text: Option<&str>, lines: &Lines| text.filter(|_| lines.cut).map(|text| diag::warn_chart_title_truncated(chart, field, text));
        let truncated = card.cell.into_iter().flat_map(|cell| [cut(cell.id, "title", faces.title.as_ref().map(|title| title.text.as_str()), &self.title_lines), cut(cell.id, "subtitle", faces.subtitle.as_ref().map(|subtitle| subtitle.text.as_str()), &self.subtitle_lines)]).flatten();
        let capped = card.cell.filter(|_| scroll_capped(&card.style.pagination, n_rows)).map(|cell| diag::warn_table_scroll_rows_capped(cell.id, n_rows, ROW_POOL_CAP));
        let squeezed = card.cell.zip(self.squeezed).map(|(cell, (drawn, requested))| diag::warn_table_page_squeezed(cell.id, drawn, requested, n_rows));
        // Every static multi-page render tells the plain-text rendering how it paginated. The pager shows the true page count, so the
        // file needs no cap note and there is nothing to warn of.
        if let Some(paged) = self.paged.as_ref().filter(|paged| !paged.live) {
            diagnostic::text_line(paged.id.as_str(), pagination_line(n_rows, paged.per_page, n_rows.div_ceil(paged.per_page)));
        }
        self.overflow_warning.iter().cloned().chain(self.taller_warnings.iter().cloned()).chain(self.align_warnings.iter().cloned()).chain(truncated).chain(self.header_warnings.iter().cloned()).chain(capped).chain(squeezed).collect()
    }
}

/// What the natural pass decides, frozen for the final one: the columns' widths and which rows a page or viewport holds.
/// A final pass under a `Fill` height takes them as they are; it never decides the rows again over its own slot. The
/// header's lines follow from the widths.
#[derive(Debug, Clone, PartialEq)]
pub struct TableDecisions {
    /// The rows shown at once: a page's, or a scrolling body's viewport. A table over no rows shows none.
    pub shown: usize,
    /// The rows `page_rows` asked a page or viewport to show when the slot held fewer.
    pub squeezed: Option<usize>,
    /// The body scrolls its rows in a viewport instead of paging them.
    pub scrolls_rows: bool,
    /// The page runtime pools every row, drawn once.
    pub pooled: bool,
    /// The slot sizes the table: its height is the `Fill` height, whatever its rows add up to.
    pub pinned: bool,
    /// The rows' height a live page may take of the slot.
    pub cap: Option<f64>,
    /// The row height a table with `wrap: false` squeezed to, to show its last rows on its one page.
    pub row_height: Option<f64>,
    /// Each column's width as first allocated, before the fit cascade: the row-number column's narrowing re-allocates them.
    pub widths: Vec<f64>,
    /// The table draws in scroll panes: its columns pass its width or its rows outnumber a page.
    pub scrolls: bool,
}

impl TableDecisions {
    /// A table over no rows: no columns, page or viewport.
    fn empty() -> Self {
        TableDecisions { shown: 0, squeezed: None, scrolls_rows: false, pooled: false, pinned: false, cap: None, row_height: None, widths: Vec::new(), scrolls: false }
    }

    /// The visible-rows resolution these decisions froze.
    fn visible(&self) -> Visible {
        let body = if self.scrolls_rows { Body::Scroll { shown: self.shown, squeezed: self.squeezed } } else { Body::Pages { per_page: self.shown, squeezed: self.squeezed } };
        Visible { pinned: self.pinned, cap: self.cap, row_height: self.row_height, body }
    }
}

impl Family for TableCard<'_> {
    type Decisions = TableDecisions;

    /// The table at the constraints' width. The natural pass sizes its page or viewport at `page_rows`; with no frozen
    /// decisions a `Fill` height sizes them to the slot it leaves the rows (`visible_rows`), and with them the final pass
    /// keeps the natural pass's page and rows, whatever the slot: a pinned table is then its `Fill` height, any other its
    /// content (no padding). With pagination on, a `Fill` below `min_height` is drawn pinned to the slot, as an authored
    /// `height:` is. The `band` is the `cols` row's title shift; the `align` is honored in none of its
    /// fields. The pagers are built here, once, and not in the measuring plan.
    fn layout(&self, c: &Constraints<TableDecisions>, book: &FontBook) -> Result<Layout<TableDecisions>, Diagnostic> {
        let context = self.context;
        c.align.refuse_unhonored("a table")?;
        let slot = match c.height {
            Height::Natural => None,
            Height::Fill(height) => Some(height),
        };
        let (planned, decisions) = plan(self, book, c.width, slot, c.band.unwrap_or_default(), c.frozen.as_ref())?;
        // A table over no rows draws its "No results" body at its own height, whatever the slot: the board refuses a slot
        // shorter than it. A slot below `min_height` is not refused either: an authored
        // `height:` pins the table and clips its one-row page, which the board's cell holds the table to. Decisions frozen at a taller
        // natural pass cannot squeeze into a slot below the height they draw at.
        if let (Some(slot), Some(_), None) = (slot, &c.frozen, &planned.empty) {
            if planned.height > slot + TOLERANCE {
                let id = self.cell.map_or("a table", |cell| cell.id);
                return Err(diag::err_internal(format!("the table {id} is asked to fill {slot} but its frozen page and rows draw {} tall", planned.height)));
            }
        }
        let mut diagnostics = if c.frozen.is_some() { Vec::new() } else { planned.warnings(self) };
        let title = planned.title_metrics().map(|(ascent, tail)| TitleMetrics { ascent, tail });
        let (nodes, cuts) = draw(context, self, book, &planned)?;
        // layout.rs:`lay_out`: the cuts of a chart with an id, one warning naming every column cut.
        if let (Some(cell), false) = (self.cell, c.frozen.is_some()) {
            diagnostics.extend(truncation_warning(cell.id, &cuts));
        }
        Layout::card(nodes, planned.min_height, title, decisions, diagnostics)
    }
}

/// bind.rs:`svg_font_family`'s quote-stripping half: an SVG `font-family` attribute takes a quote
/// as a literal character, so the stack is painted without them, and Source Serif gains its bundled
/// web alias.
/// The family a numeral paints in: a Source Serif one gains the bundled-web alias.
pub fn numeral_paint_family(numeral_family: &str) -> String {
    if numeral_family.contains("Source Serif") {
        paint_family(numeral_family)
    } else {
        numeral_family.to_string()
    }
}

fn paint_family(family: &str) -> String {
    let normalized = family.replace(['\'', '"'], "");
    if normalized.contains("Source Serif 4") && !normalized.contains("Source Serif 4 Web") {
        return normalized.replace("Source Serif 4", "'Source Serif 4 Web', 'Source Serif 4'");
    }
    normalized
}

struct Measurer<'a> {
    body_weight: Option<f32>,
    book: &'a FontBook,
    /// The family stack each face paints in.
    body: String,
    header: String,
    /// The body and header slots' features, which their text measures with as it paints.
    body_features: Vec<String>,
    header_features: Vec<String>,
    /// The weight the header paints in, on its face's axis.
    header_weight: Option<f32>,
    /// The numeral stack as it is measured: its first entry's own face (layout.rs:`tab_measure_family`), not Inter's stand-in.
    numeral: String,
    /// The numeral slot's features, which its digits measure with as they paint.
    numeral_features: Vec<String>,
    /// The decimal reservation's digit and mark units, composed from the numeral face when a number cell is padded.
    pad_units: Option<(String, String)>,
}

impl<'a> Measurer<'a> {
    fn of(card: &TableCard, book: &'a FontBook) -> Result<Self, Diagnostic> {
        let faces = card.faces;
        let padded = card.table.columns.iter().flat_map(|column| &column.cells).any(|cell| matches!(cell, TableCell::Number(number) if number.pad.missing > 0));
        let pad_units = if padded {
            let family = pad_family(&faces.numeral.family);
            Some(measure::reservation::compose_decimal_units(&book.stack_measurer(family),
                    family, &faces.numeral.features).map_err(diag::err_internal)?)
        } else {
            None
        };
        let header_weight = faces.header.font_in(&faces.header.family, faces.header.size, false)?.weight;
        let body_weight = faces.body.font_in(&faces.body.family, faces.body.size, false)?.weight;
        Ok(Self { header_weight, body_weight, book, body: paint_family(&faces.body.family).to_string(), header: paint_family(&faces.header.family).to_string(), body_features: faces.body.features.clone(), header_features: faces.header.features.clone(), numeral: faces.numeral.family.clone(), numeral_features: faces.numeral.features.clone(), pad_units })
    }
}

impl Measurer<'_> {
    /// `text` shaped in the body face, or in the header face as `header`'s label. The body measures at the weight it is painted
    /// in. A header measures at 400, but a described column's at its own weight: its info mark follows the drawn text.
    fn advance(&self, text: &str, header: Option<&TableColumn>, size: f64) -> Result<f64, String> {
        let (family, features) = if header.is_some() { (&self.header, &self.header_features) } else { (&self.body, &self.body_features) };
        let weight = match header {
            None => self.body_weight,
            Some(column) if column.description.is_some() => self.header_weight,
            Some(_) => Some(400.0),
        };
        // A list cell's values are lines joined by `LINE_SEP`: the cell is as wide as its widest.
        text.split(measure::LINE_SEP).try_fold(0.0_f64, |widest, line| Ok(widest.max(self.book.run(line, &Font { family, size, weight, italic: false, features }).map(|run| run.advance)?)))
    }

    /// `text` wrapped to `width` in the body or header face, held to `max_lines`.
    fn fit(&self, text: &str, width: f64, header: Option<&TableColumn>, size: f64, max_lines: Option<usize>) -> Result<measure::fit::FittedText, Diagnostic> {
        measure::fit::fit_lines(text, width, &|piece| self.advance(piece, header, size), max_lines).map_err(diag::err_internal)
    }

    fn width(&self, text: &str, header: Option<&TableColumn>, size: f64) -> Result<f64, Diagnostic> {
        self.advance(text, header, size).map_err(diag::err_internal)
    }

    /// A number's digits with its pad (`Cell.text`): the string the number lane paints and measures.
    fn digits(&self, number: &NumberCell) -> String {
        padded_digits(number, self.pad_units.as_ref())
    }

    /// The string a cell's width demand reads (`measured_cell_text`): a number's with its pad. The fit
    /// cascade reads the cell without it (`unpadded_cell_text`, [`TableCell::text`]).
    fn demand_text<'c>(&self, cell: &'c TableCell) -> std::borrow::Cow<'c, str> {
        match cell {
            TableCell::Number(number) => number.measured_around(&self.digits(number)).into(),
            _ => cell.text(),
        }
    }

    /// A cell's advance in the face it paints in (layout.rs:`cell_measure_family`): a number column's
    /// numbers and nulls in the numeral face, a date or a formatted column's text in the numeral face, any other cell in
    /// the body face.
    fn cell_advance(&self, column: &TableColumn, cell: &TableCell, text: &str, size: f64) -> Result<f64, String> {
        if column.is_number_lane() || matches!(cell, TableCell::Date(_) | TableCell::Tabular(_) | TableCell::TabularNull) {
            return self.book.run(text, &Font { family: &self.numeral, size, weight: self.body_weight, italic: false, features: &self.numeral_features }).map(|run| run.advance);
        }
        self.advance(text, None, size)
    }
}

/// layout.rs:`count_cut`: one cut cell counted against column `name`, keeping columns in first-cut order: the warning
/// lists them in the order its sink recorded them.
pub fn count_cut(truncations: &std::cell::RefCell<Vec<(String, usize)>>, name: &str) {
    let mut counted = truncations.borrow_mut();
    match counted.iter_mut().find(|(column, _)| column == name) {
        Some((_, count)) => *count += 1,
        None => counted.push((name.to_string(), 1)),
    }
}

/// layout.rs:`cut_cell`: `text` cut with an ellipsis to `content` (the column's content area less the glyph run), whitespace normalization
/// alone counting as a cut (`display_value != pre_trunc`); a cut counts against `counted`'s column, when there is one.
fn cut_cell(text: &str, content: f64, font_size: f64, measure: &Measurer, counted: Option<(&std::cell::RefCell<Vec<(String, usize)>>, &str)>) -> Result<String, Diagnostic> {
    let normalized = d3rs::py_str::normalize_whitespace(text.trim_matches(d3rs::py_str::is_py_space));
    let cut = measure::fit::truncate(&normalized, content, |piece| measure.width(piece, None, font_size))?;
    if let (true, Some((truncations, name))) = (cut != text, counted) {
        count_cut(truncations, name);
    }
    Ok(cut)
}

/// layout.rs:`lay_out`'s WARN-TABLE-TEXT-TRUNCATED: one warning naming every column cut, in first-cut order, with the cuts' total.
pub fn truncation_warning(chart_id: &str, truncations: &[(String, usize)]) -> Option<Diagnostic> {
    if truncations.is_empty() {
        return None;
    }
    let fields: Vec<&str> = truncations.iter().map(|(name, _)| name.as_str()).collect();
    let columns: Vec<serde_json::Value> = truncations.iter().map(|(name, count)| serde_json::json!([name, count])).collect();
    Some(diag::warn_table_text_truncated(chart_id, fields.join(", "), truncations.iter().map(|(_, count)| count).sum::<usize>()).with_sink_param("columns", serde_json::Value::Array(columns)))
}

/// A number's digits followed by its decimal reservation (`decimal_pad_for`'s pad).
fn padded_digits(number: &NumberCell, units: Option<&(String, String)>) -> String {
    match units {
        Some((digit, mark)) => format!("{}{}", number.number, d3rs::numeral_pad::decimal_reservation_pad(number.pad.missing, number.pad.dot_kept, digit, mark)),
        None => number.number.clone(),
    }
}

/// One column's inputs to the allocator.
#[derive(Clone)]
struct Column {
    /// The source column's name, which orders what is summed.
    name: String,
    /// The p95 of the cells' widths plus both paddings (`measure::column_demand_of`).
    demand: f64,
    /// The header label's one-line width.
    header_demand: f64,
    /// The widest unbreakable token of the header and the cells, plus both paddings.
    word_floor: f64,
    /// [`Self::word_floor`] without the header's word: what the cells alone cannot break below.
    cell_floor: f64,
    /// The header's widest word when it sets the floor, which WARN-TABLE-COLUMNS-OVERFLOW names.
    header_word: Option<String>,
    /// `max_width:`, the hard bound a text column's share and word floor never pass. A percent one is unknown until the
    /// columns are allocated, so hugging reads none (width.rs:`natural_column`) and [`column_widths`] resolves it.
    max_width: Option<f64>,
    max_share: Option<Pin>,
    /// A spark column owns its width whatever its text demands (layout.rs:`is_compact_column`).
    spark: bool,
    /// A text column of a table that wraps: it keeps its word floor when the columns are squeezed (layout.rs:`calculate_column_layout_port`'s `wrapping`).
    wrapping: bool,
    /// A `spark.value` column's narrowest width: its value lane plus `spark.width`, or the minimum mark lane (layout.rs:`spark_floors`).
    spark_floor: Option<f64>,
    /// A number lane's width with both paddings, which the column never narrows past; 0 for any other column. It binds only
    /// on a column allocated less, so a table whose lanes all fit draws its natural widths.
    lane_floor: f64,
}

/// A px `max_width`.
fn fixed_cap(column: &TableColumn) -> Option<f64> {
    column.max_width.and_then(|width| match width {
        ColumnWidth::Pixels(px) => Some(px),
        ColumnWidth::Percent(_) => None,
    })
}

/// A percent `max_width`, as the share of a budget it caps at.
fn share_cap(column: &TableColumn) -> Option<Pin> {
    column.max_width.filter(|width| matches!(width, ColumnWidth::Percent(_))).map(Pin::of)
}

/// The body and header type a table is measured and allocated at (the theme's, or the fit cascade's 11px).
#[derive(Debug, Clone, Copy)]
struct Type {
    font: f64,
    header: f64,
}

impl TableCard<'_> {
    /// How far column `col`'s text in `row` sits in from its start: its `row_level` steps, in the first column alone.
    fn indent(&self, col: usize, row: usize) -> f64 {
        match self.table.row_levels.get(row) {
            Some(&level) if col == 0 => f64::from(level) * self.style.row.level.indent,
            _ => 0.0,
        }
    }
}

impl Type {
    fn of(card: &TableCard) -> Self {
        Self { font: card.faces.body.size, header: card.faces.header.size }
    }
}

fn column_inputs(card: &TableCard, measure: &Measurer, pad: f64, size: Type) -> Result<Vec<Column>, Diagnostic> {
    let (font_size, header_size) = (size.font, size.header);
    card.table
        .columns
        .iter()
        .enumerate()
        .map(|(col, column)| {
            // layout.rs:`column_inputs`: a swatch cell holds a color, not text: the painted square sets the width.
            if column.swatch {
                return Ok(Column { name: column.key.clone(), demand: SWATCH_CELL_DEMAND + 2.0 * pad, header_demand: SWATCH_CELL_DEMAND, word_floor: SWATCH_CELL_DEMAND + 2.0 * pad, cell_floor: SWATCH_CELL_DEMAND + 2.0 * pad, header_word: None, max_width: fixed_cap(column), max_share: share_cap(column), spark: false, wrapping: false, spark_floor: None, lane_floor: 0.0 });
            }
            let cell_demand = measure::column_demand_of(column.cells.iter().zip(&column.paint).enumerate().map(|(row, (cell, paint))| Ok(card.indent(col, row) + measure.cell_advance(column, cell, &glyphed(paint, measure.demand_text(cell)), font_size)?)), pad).map_err(diag::err_internal)?;
            // layout.rs:`spark_bar_demand`: a horizontal bar asks for its own width (`spark.width`, else the theme's bar width) plus the
            // inset it draws inside, whatever its text demands.
            let cell_demand = match &column.spark {
                Some(spark) if spark.bar => cell_demand.max(spark.width.unwrap_or(card.style.spark.bar.width) + 2.0 * SPARK_CELL_PADDING),
                _ => cell_demand,
            };
            // layout.rs:`column_inputs`: a hidden header paints no label, so it demands no width and sets no floor.
            let header_visible = card.style.header.visible;
            let (header_token, header_word) = if header_visible { measure::widest_word_with(&column.header, |t| measure.advance(t, Some(column), header_size)).map_err(diag::err_internal)? } else { (0.0, "") };
            let mut token = 0.0_f64;
            for (row, cell) in column.cells.iter().enumerate().take(SAMPLE_ROWS) {
                token = token.max(card.indent(col, row) + measure::widest_word_with(&measure.demand_text(cell), |t| measure.cell_advance(column, cell, t, font_size)).map_err(diag::err_internal)?.0);
            }
            // layout.rs:`column_inputs`: in a column that can paint a glyph, each cell's glyph run and its own widest word, which
            // cannot break away from it, both in the body face, compete too.
            if column.glyphs {
                for (cell, paint) in column.cells.iter().zip(&column.paint).take(SAMPLE_ROWS) {
                    let glyph_width = measure.width(&glyph_run_text(paint.glyph.as_deref()), None, font_size)?;
                    token = token.max(glyph_width + measure::widest_word_with(&measure.demand_text(cell), |t| measure.advance(t, None, font_size)).map_err(diag::err_internal)?.0);
                }
            }
            // The header's word is the floor's when it is at least as wide as every cell's.
            let cell_token = token;
            let sort_slot = if sortable(poolable(card), card, column) { SORT_MARK_SLOT * header_size / 13.0 } else { 0.0 };
            let info_slot = description_slot(column, header_size);
            // Described headers keep a whole-pixel text budget beside both controls.
            let header_floor = if column.description.is_some() { header_token.ceil() + info_slot + sort_slot } else { header_token };
            let token = token.max(if header_visible { header_floor } else { 0.0 });
            let header_word = (header_token > 0.0 && header_token >= cell_token).then(|| header_word.to_string());
            let mut input = Column { name: column.key.clone(), demand: cell_demand, header_demand: if header_visible { let label = measure.width(&column.header, Some(column), header_size)?; (if column.description.is_some() { label.ceil() } else { label }) + info_slot + sort_slot } else { 0.0 }, word_floor: token + 2.0 * pad, cell_floor: cell_token + 2.0 * pad, header_word, max_width: fixed_cap(column), max_share: share_cap(column), spark: column.spark.is_some(), wrapping: card.style.max_lines.wraps() && !column.list && !column.has_lane(), spark_floor: None, lane_floor: 0.0 };
            // layout.rs:`column_inputs`: a `spark.value` column asks for its value lane and its mark's width, and never narrows past
            // the lane and the mark's authored width (else the minimum).
            if let Some((spark, lane)) = column.spark.as_ref().and_then(|spark| spark.value_lane.map(|lane| (spark, lane))) {
                let value_lane = measure_lane(column, &card.table.row_roles, measure, font_size, f64::INFINITY)?.floor_width() + lane.gap + 2.0 * pad;
                input.demand = value_lane + spark.width.unwrap_or(if spark.bar { card.style.spark.bar.width } else { SPARK_LANE_AUTO_WIDTH });
                input.word_floor = input.word_floor.max(value_lane + SPARK_LANE_MIN_WIDTH);
                input.cell_floor = input.cell_floor.max(value_lane + SPARK_LANE_MIN_WIDTH);
                input.spark_floor = Some(value_lane + spark.width.unwrap_or(SPARK_LANE_MIN_WIDTH));
            }
            // A number lane never paints into its column's padding: a squeeze holds the lane and each detached summary's own width.
            if column.is_number_lane() && !column.is_left_run() && column.spark.is_none() {
                input.lane_floor = measure_lane(column, &card.table.row_roles, measure, font_size, f64::INFINITY)?.floor_width() + 2.0 * pad;
            }
            Ok(input)
        })
        .collect()
}

fn description_slot(column: &bind::bound::TableColumn, header_size: f64) -> f64 {
    if column.description.is_some() { header_size * 1.5 } else { 0.0 }
}

/// A pooled header the runtime can sort: a swatch has nothing to sort, a linked header or a spark is no sort control, and a
/// sort would tear a `row_level` table's children from their parents.
fn sortable(pooled: bool, card: &TableCard, column: &bind::bound::TableColumn) -> bool {
    pooled && card.table.row_levels.is_empty() && !column.swatch && column.header_link.is_none() && column.spark.is_none()
}

/// The page runtime pools a table's rows (layout.rs:`lay_out`): it ships, the rows fit the pool, and no summary row sits among the value rows.
fn poolable(card: &TableCard) -> bool {
    card.table.page_runtime && card.table.rows() <= ROW_POOL_CAP && summary_layout(&card.table.row_roles).0
}

/// The room, at a 13px header, the runtime's sort and filter mark takes after a sortable header's label.
const SORT_MARK_SLOT: f64 = 5.0;
/// The header info mark, in header font sizes: its box, its gap after the label, and how far its center sits above the baseline.
const INFO_MARK_SCALE: f64 = 0.87;
const INFO_MARK_GAP: f64 = 0.3;
const INFO_MARK_CENTER: f64 = 0.36;

/// The auto columns' [`Natural`] widths (`width::natural_auto_widths`), in order.
fn natural_widths(columns: &[Column], headroom: f64, pad: f64) -> Vec<Natural> {
    let inputs: Vec<NaturalColumn> = columns.iter().map(|c| NaturalColumn { pin: None, max_width: c.max_width, spark: c.spark, demand: c.demand, header_demand: c.header_demand, word_floor: c.word_floor }).collect();
    natural_auto_widths(&inputs, headroom, pad)
}

/// What a board with no authored width hugs the table to: the width its columns need
/// and the narrowest that breaks no word, both with the scrollbar's band, the preferred one no narrower than the pager
/// of a table that pages. A table past its page size that scrolls draws no pager band. `width::hug` is the law; this
/// reads the bound table and its style for it, in the measure `plan` allocates with.
pub fn intrinsic(card: &TableCard, book: &FontBook) -> Result<IntrinsicWidth, Diagnostic> {
    let style = card.style;
    // layout.rs:`intrinsic`: a table over no rows has nothing to hug, so it fills the width it is given.
    if card.table.empty.is_some() {
        return Ok(IntrinsicWidth::NONE);
    }
    let n_rows = card.table.rows();
    let pad = style.column_layout.cell_padding.trunc();
    let measure = Measurer::of(card, book)?;
    let inputs = column_inputs(card, &measure, pad, Type::of(card))?;
    let natural: Vec<NaturalColumn> = inputs.iter().zip(&card.table.columns).map(|(c, column)| NaturalColumn { pin: column.width.map(Pin::of), max_width: c.max_width, spark: c.spark, demand: c.demand, header_demand: c.header_demand, word_floor: c.word_floor }).collect();
    // Only the page size can paginate an unbounded table; a slot short enough to paginate is not known here.
    let pagination = &style.pagination;
    let page_rows = if pagination.enabled && !scrolls_rows(pagination, n_rows) { pagination.page_rows.map(|rows| rows as usize) } else { None };
    let band = match page_rows {
        Some(page_rows) if n_rows > page_rows + PAGINATION_GROW_CAP => {
            let family = measure.body.as_str();
            let size = pager::font_size(&style.paginator)? as f64;
            let advance = |text: &str| book.run(text, &Font { family, size, weight: Some(400.0), italic: false, features: &[] }).map(|run| run.advance);
            Some(paginator_band_width(advance, style.paginator.item_width, n_rows, page_rows, style.outer_padding).map_err(diag::err_internal)?)
        }
        _ => None,
    };
    // `%` pins totaling 100%, or px pins summing to 0, leave nothing to hug: the configured width stands.
    let edges = row_number_width(card, &measure, card.faces.body.size)? + 2.0 * style.outer_padding.trunc() + row_scrollbar_band(style, n_rows);
    let hugged = hug(&natural, style.column_layout.content_headroom.get(), pad, edges, band).map_err(diag::err_internal)?;
    Ok(IntrinsicWidth { min: hugged.as_ref().map(|h| h.min), preferred: hugged.map(|h| h.preferred) })
}

/// The width of the row-number column at body type `font` (layout.rs:`row_number_width`, width.rs:`natural_width`): the digits of the
/// row count or the header, in the numeral and header faces, 0 without row numbers, and the gutter of any list column.
fn row_number_width(card: &TableCard, measure: &Measurer, font: f64) -> Result<f64, Diagnostic> {
    let gutter = list_gutter(card.table);
    let numbers = &card.style.row_numbers;
    if !numbers.visible {
        return Ok(gutter);
    }
    let advance = |text: &str, face: measure::Typeface, size: f64| measure.book.run(text, &Font { family: face.family, size, weight: measure.body_weight, italic: false, features: face.features }).map(|run| run.advance);
    let numeral = measure::Typeface { family: &measure.numeral, features: &measure.numeral_features };
    let header = measure::Typeface { family: &measure.header, features: &measure.header_features };
    Ok(gutter + measure::row_number_column_by(advance, &numbers.header, card.table.rows(), (numeral, header), font, card.style.column_layout.cell_padding).map_err(diag::err_internal)?)
}

/// The gutter the table's list columns keep left of its first column.
fn list_gutter(table: &Table) -> f64 {
    list::gutter(table.columns.iter().any(|column| column.list))
}

/// layout.rs:`proportional_allocate`. Proportional shares with an iterative 60%-of-budget cap;
/// the capped excess redistributes among the uncapped.
fn proportional_allocate(demands: &[f64], budget: f64) -> Vec<f64> {
    if demands.len() <= 1 {
        return vec![budget; demands.len()];
    }
    let cap = budget * PROPORTIONAL_CAP;
    let mut fixed: Vec<Option<f64>> = vec![None; demands.len()];
    let mut remaining = budget;
    loop {
        let active: Vec<usize> = (0..demands.len()).filter(|&i| fixed[i].is_none()).collect();
        if active.is_empty() {
            break;
        }
        let total = py_float_sum(&active.iter().map(|&i| demands[i]).collect::<Vec<_>>());
        if total <= 0.0 {
            for &i in &active {
                fixed[i] = Some(remaining / active.len() as f64);
            }
            break;
        }
        let over: Vec<usize> = active.iter().copied().filter(|&i| (demands[i] / total) * remaining > cap).collect();
        if over.is_empty() {
            for &i in &active {
                fixed[i] = Some((demands[i] / total) * remaining);
            }
            break;
        }
        for &i in &over {
            fixed[i] = Some(cap);
        }
        remaining -= py_float_sum(&vec![cap; over.len()]);
    }
    fixed.into_iter().map(|w| w.expect("every column is fixed")).collect()
}

/// layout.rs:`cluster_and_equalize_widths`. A sorted walk clusters widths whose min/new ratio
/// stays at or above `threshold`, snaps each cluster to its max, then rescales once back to budget.
fn cluster_and_equalize(widths: &[f64], budget: f64, threshold: f64) -> Vec<f64> {
    if widths.len() <= 1 {
        return widths.to_vec();
    }
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by(|&a, &b| widths[a].partial_cmp(&widths[b]).expect("a width is a number"));
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    let mut cluster: Vec<usize> = Vec::new();
    let mut cluster_min = widths[order[0]];
    for &i in &order {
        if !cluster.is_empty() && cluster_min / (widths[i] + 1e-9) < threshold {
            clusters.push(std::mem::take(&mut cluster));
            cluster_min = widths[i];
        }
        cluster.push(i);
    }
    clusters.push(cluster);
    let mut snapped = vec![0.0; widths.len()];
    for cluster in &clusters {
        let max = cluster.iter().map(|&i| widths[i]).fold(0.0_f64, f64::max);
        for &i in cluster {
            snapped[i] = max;
        }
    }
    let total = py_float_sum(&snapped);
    if total > 0.0 {
        let scale = budget / total;
        snapped.iter_mut().for_each(|w| *w *= scale);
    }
    snapped
}

/// layout.rs:`allocate_text_columns`. Proportional shares, a share past its `max_width` pinned there with the excess
/// redistributed among the rest, the uncapped cluster-equalized, each raised to its word floor last (a floor
/// never passes the cap).
fn allocate_text(demands: &[f64], floors: &[f64], caps: &[Option<f64>], budget: f64, threshold: f64) -> Vec<f64> {
    let floor_of = |i: usize| caps[i].map_or(floors[i], |cap| floors[i].min(cap));
    if demands.len() == 1 {
        return vec![caps[0].map_or(budget, |cap| budget.min(cap)).max(floor_of(0))];
    }
    let mut to_allocate: Vec<(usize, f64)> = proportional_allocate(demands, budget).into_iter().enumerate().collect();
    let mut widths: Vec<f64> = vec![0.0; demands.len()];
    loop {
        let mut free: Vec<(usize, f64)> = Vec::new();
        let mut leftover = 0.0_f64;
        for &(i, w) in &to_allocate {
            match caps[i] {
                Some(cap) if w > cap => {
                    widths[i] = cap;
                    leftover += w - cap;
                }
                _ => free.push((i, w)),
            }
        }
        if leftover == 0.0 || free.is_empty() {
            free.iter().for_each(|&(i, w)| widths[i] = w);
            break;
        }
        let total_free = py_float_sum(&free.iter().map(|&(_, w)| w).collect::<Vec<_>>());
        if total_free > 0.0 {
            let new_total = total_free + leftover;
            free.iter_mut().for_each(|(_, w)| *w = *w / total_free * new_total);
        }
        to_allocate = free;
    }
    let uncapped: Vec<usize> = (0..demands.len()).filter(|&i| caps[i].is_none()).collect();
    if uncapped.len() > 1 {
        let shares: Vec<f64> = uncapped.iter().map(|&i| widths[i]).collect();
        let equalized = cluster_and_equalize(&shares, py_float_sum(&shares), threshold);
        uncapped.iter().zip(equalized).for_each(|(&i, w)| widths[i] = w);
    }
    for (i, w) in widths.iter_mut().enumerate() {
        let floor = floor_of(i);
        if floor > 0.0 && *w < floor {
            *w = floor;
        }
    }
    widths
}

/// The theme's column laws a width is allocated under: `content_headroom`, the cell padding and
/// `width_similarity_threshold`.
#[derive(Clone, Copy)]
struct Widths {
    headroom: f64,
    pad: f64,
    threshold: f64,
}

/// layout.rs:`calculate_column_layout_port` for the auto columns (the pins are out) in what `table_width` leaves
/// after `pinned`: with room for every column's natural width each compact column takes it and the text columns
/// share the rest; without, the demands stand, the compact columns take a headroom the budget allows and the
/// text columns share what is left.
fn allocate(columns: &[Column], law: Widths, (table_width, pinned): (f64, f64)) -> Vec<f64> {
    let budget = (table_width - pinned).max(0.0);
    if columns.len() == 1 {
        return vec![budget];
    }
    let natural = natural_widths(columns, law.headroom, law.pad);
    let room = has_room(table_width, pinned, py_float_sum(&natural.iter().map(|n| n.width).collect::<Vec<_>>()));
    let demand = |i: usize| if room { natural[i].width } else { natural[i].base };
    let compact: Vec<usize> = (0..columns.len()).filter(|&i| !natural[i].text).collect();
    let text: Vec<usize> = (0..columns.len()).filter(|&i| natural[i].text).collect();
    let raw_compact_total = py_float_sum(&compact.iter().map(|&i| demand(i)).collect::<Vec<_>>());
    let factor = if room || text.is_empty() || raw_compact_total <= 0.0 { 1.0 } else { (1.0 + law.headroom).min((budget / raw_compact_total).max(1.0)) };
    let mut compact_widths: Vec<f64> = compact.iter().map(|&i| demand(i) * factor).collect();
    let compact_total = py_float_sum(&compact_widths);
    let text_budget = (budget - compact_total).max(0.0);
    let mut widths = vec![0.0; columns.len()];
    let grown = |compact_widths: &mut [f64], surplus: f64| {
        let names: Vec<&str> = compact.iter().map(|&i| columns[i].name.as_str()).collect();
        let targets: Vec<f64> = compact.iter().map(|&i| columns[i].header_demand).collect();
        grow_toward_header(compact_widths, &names, &targets, surplus);
    };
    if text.is_empty() {
        if compact_total >= budget {
            let held: Vec<Option<f64>> = compact.iter().zip(&compact_widths).map(|(&i, &width)| columns[i].wrapping.then(|| held_floor(columns[i].word_floor, columns[i].max_width).min(width))).collect();
            let names: Vec<&str> = compact.iter().map(|&i| columns[i].name.as_str()).collect();
            compact_widths = width::scale_holding_floors(&compact_widths, &held, &names, budget);
        } else {
            grown(&mut compact_widths, budget - compact_total);
        }
    } else {
        let demands: Vec<f64> = text.iter().map(|&i| demand(i)).collect();
        let floors: Vec<f64> = text.iter().map(|&i| columns[i].word_floor).collect();
        let caps: Vec<Option<f64>> = text.iter().map(|&i| columns[i].max_width).collect();
        let allocated = allocate_text(&demands, &floors, &caps, text_budget, law.threshold);
        let remainder = budget - compact_total - py_float_sum(&allocated);
        if remainder > 0.1 && !compact.is_empty() {
            grown(&mut compact_widths, remainder);
        }
        for (&i, w) in text.iter().zip(allocated) {
            widths[i] = w;
        }
    }
    for (&i, w) in compact.iter().zip(compact_widths) {
        widths[i] = w;
    }
    widths
}

/// Every column's width in `table_width`: a pinned column as pinned (a percent pin its share of `table_width`), the rest
/// allocated what the pins leave (a single one takes it all).
fn column_widths(pins: &[Option<Pin>], inputs: &[Column], law: Widths, table_width: f64) -> Vec<f64> {
    let widths = column_widths_pinned(pins, inputs, law, table_width);
    // layout.rs:`allocate`: a `spark.value` column never narrows past its floor, nor a number column past its lane while the
    // lanes fit the budget; the pin takes its width out of the other auto columns, so a table whose lanes all fit keeps its
    // widths, and one too narrow for them squeezes as before, for the fit cascade to step its type down.
    let pinned = py_float_sum(&resolved(pins, table_width).into_iter().flatten().collect::<Vec<_>>());
    let lanes_fit = py_float_sum(&(0..inputs.len()).filter(|&i| pins[i].is_none()).map(|i| inputs[i].lane_floor).collect::<Vec<_>>()) <= table_width - pinned;
    let floor = |i: usize| inputs[i].spark_floor.or((lanes_fit && inputs[i].lane_floor > 0.0).then_some(inputs[i].lane_floor));
    let short: Vec<usize> = (0..inputs.len()).filter(|&i| pins[i].is_none() && floor(i).is_some_and(|floor| widths[i] < floor)).collect();
    if short.is_empty() {
        return widths;
    }
    let held: Vec<Option<Pin>> = pins.iter().enumerate().map(|(i, pin)| if short.contains(&i) { floor(i).map(Pin::Px) } else { *pin }).collect();
    column_widths(&held, inputs, law, table_width)
}

fn column_widths_pinned(pins: &[Option<Pin>], inputs: &[Column], law: Widths, table_width: f64) -> Vec<f64> {
    let pixels = resolved(pins, table_width);
    let auto_inputs: Vec<Column> = inputs.iter().zip(&pixels).filter(|(_, pin)| pin.is_none()).map(|(column, _)| Column { max_width: capped(column, table_width), ..column.clone() }).collect();
    let pinned = py_float_sum(&pixels.iter().flatten().copied().collect::<Vec<_>>());
    let mut auto_widths = if auto_inputs.is_empty() { Vec::new() } else { allocate(&auto_inputs, law, (table_width, pinned)) }.into_iter();
    pixels.iter().map(|pin| pin.unwrap_or_else(|| auto_widths.next().expect("an allocated width per auto column"))).collect()
}

/// layout.rs:`allocate`: a percent `max_width` caps at its share of the budget the columns are allocated in.
fn capped(column: &Column, budget: f64) -> Option<f64> {
    column.max_share.map_or(column.max_width, |share| Some(share.resolve(budget)))
}

/// A word floor never passes its column's cap.
fn held_floor(floor: f64, cap: Option<f64>) -> f64 {
    cap.map_or(floor, |cap| floor.min(cap))
}

/// layout.rs:`yield_pins_to_floors`. The `authored` pins give width back when what they and the `pins` held for other reasons
/// leave the auto columns is short of those columns' widest words: each shrinks toward its own widest word (never below it,
/// never wider than written), in proportion to the width it holds above that word, until the words fit. Pins already at their
/// words leave the shortfall to the allocator.
fn yield_pins(pins: &[Option<Pin>], authored: &[Option<Pin>], inputs: &[Column], budget: f64) -> Vec<Option<Pin>> {
    let pixels = resolved(pins, budget);
    let held: f64 = (0..inputs.len()).filter(|&i| pixels[i].is_none()).map(|i| held_floor(inputs[i].word_floor, capped(&inputs[i], budget))).sum();
    let room = budget - py_float_sum(&pixels.iter().flatten().copied().collect::<Vec<_>>());
    let slack: Vec<f64> = (0..inputs.len()).map(|i| if authored[i].is_some() { pixels[i].map_or(0.0, |width| (width - inputs[i].word_floor.min(width)).max(0.0)) } else { 0.0 }).collect();
    let total_slack = py_float_sum(&slack);
    let shortfall = held - room;
    if shortfall <= 0.0 || total_slack <= 0.0 || pixels.iter().all(Option::is_some) {
        return pins.to_vec();
    }
    let given = shortfall.min(total_slack);
    (0..inputs.len()).map(|i| if slack[i] > 0.0 { pixels[i].map(|width| Pin::Px(width - given * slack[i] / total_slack)) } else { pins[i] }).collect()
}

/// The pins as pixels of `budget`.
fn resolved(pins: &[Option<Pin>], budget: f64) -> Vec<Option<f64>> {
    pins.iter().map(|pin| pin.map(|pin| pin.resolve(budget))).collect()
}

/// layout.rs:`header_max_lines`: the column's own limit, else the table's.
fn header_limit(style: &TableChartStyle, column: &TableColumn) -> LineLimit {
    column.header_max_lines.unwrap_or(style.header.max_lines)
}

/// layout.rs:`two_line_width`. The narrowest content width that holds `header` on two lines, as `fit_lines` sums
/// a line: its words' widths plus a space between each. Infinite for a one-word header, which has no second line.
/// `wrapped_headers` truncates the content area, so a fraction would wrap the header onto a third line.
fn two_line_width(column: &TableColumn, measure: &Measurer, size: f64) -> Result<f64, Diagnostic> {
    let space = measure.width(" ", Some(column), size)?;
    let words: Vec<f64> = column.header.split_whitespace().map(|word| measure.width(word, Some(column), size)).collect::<Result<_, _>>()?;
    let line = |words: &[f64]| words.iter().sum::<f64>() + space * (words.len() - 1) as f64;
    Ok((1..words.len()).map(|split| line(&words[..split]).max(line(&words[split..]))).fold(f64::INFINITY, f64::min).ceil())
}

/// What `scroll_plan` decides: the budget the columns are allocated in and each column's pin, the compact ones at
/// their natural width.
struct ScrollWidths {
    budget: f64,
    pins: Vec<Option<Pin>>,
}

/// layout.rs:`scroll_plan` (`width::scroll_plan` is the law): the budget a table that needs more than its slot is allocated
/// in and its compact columns' pins. `pins` are the authored `width:`s, a percent one a share of the budget the columns
/// are allocated in, so it grows with it; the result adds each compact column's natural width to them, `None` when the
/// table fits or pins no compact column.
fn scroll_plan(card: &TableCard, measure: &Measurer, inputs: &[Column], pins: &[Option<Pin>], law: Widths, (slot, header_size): (f64, f64)) -> Result<Option<ScrollWidths>, Diagnostic> {
    let style = card.style;
    // A table that scrolls is squeezed: its number lanes hold their floors.
    let mut columns: Vec<NaturalColumn> = inputs.iter().zip(pins).map(|(c, &pin)| NaturalColumn { pin, max_width: c.max_width, spark: c.spark, demand: c.demand, header_demand: c.header_demand, word_floor: c.word_floor.max(c.lane_floor) }).collect();
    let wrap_headers = |columns: &mut [NaturalColumn]| -> Result<(), Diagnostic> {
        if !style.header.visible {
            return Ok(());
        }
        for (column, bound) in columns.iter_mut().zip(&card.table.columns).filter(|(column, _)| column.pin.is_none()) {
            let header = &bound.header;
            if header.chars().count() > SHORT_HEADER_CHARS && !header_limit(style, bound).is_one_line() {
                column.header_demand = column.header_demand.min(two_line_width(bound, measure, header_size.trunc())? + description_slot(bound, header_size));
            }
        }
        Ok(())
    };
    let names: Vec<&str> = card.table.columns.iter().map(|column| column.key.as_str()).collect();
    Ok(width::scroll_plan(&mut columns, slot, law.headroom, law.pad, style.max_lines.wraps(), &names, wrap_headers)?.map(|plan| {
        let mut scroll_pins = pins.to_vec();
        for (i, width) in plan.compact {
            scroll_pins[i] = Some(Pin::Px(width));
        }
        ScrollWidths { budget: plan.budget, pins: scroll_pins }
    }))
}

/// layout.rs:`calculate_column_layout_port`'s `has_room`: what the pins leave of the budget, never negative, covers
/// every auto column's natural width. It is compared as the remainder the pins leave, not as a sum against the width,
/// which differs by one float rounding step at the boundary.
fn has_room(table_width: f64, pinned: f64, natural_total: f64) -> bool {
    (table_width - pinned).max(0.0) >= natural_total
}

/// Where each column starts, given the widths.
fn plan_columns(widths: &[f64], outer: f64) -> Vec<(f64, f64)> {
    let mut x = outer;
    widths
        .iter()
        .map(|&w| {
            let placed = (x, w);
            x += w;
            placed
        })
        .collect()
}

/// A title's or subtitle's lines as drawn, and whether the overflow mode's line cap cut them.
#[derive(Debug, Clone, Default, PartialEq)]
struct Lines {
    lines: Vec<String>,
    cut: bool,
}

/// The title band above the header: the baseline a `cols` row aligns by, the subtitle's, the band's height, and the
/// lines each text is drawn in.
struct TitleBand {
    baseline: f64,
    subtitle_baseline: f64,
    height: f64,
    title: Lines,
    subtitle: Lines,
}

/// A text in the title band: its font size and the lines it is drawn in.
#[derive(Debug, Clone, Copy)]
pub struct BandText {
    pub size: f64,
    pub lines: usize,
}

/// Where a title band's baselines sit and how tall it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandGeometry {
    pub title_baseline: f64,
    pub subtitle_baseline: f64,
    pub height: f64,
}

/// `compute_table_title_block_layout` (layout.rs:`title_band`): the title's first baseline is `title_ascent` of its size
/// (`title_size`, which a table with no title still has) and each further line is `int(size) + 2` below, its area runs a half
/// em under the last baseline plus 8, floored. A subtitle leads when there is no title (its baseline is `title_ascent` of its own
/// size); under a title it sits `title_subtitle_gap` plus its own ascent below the title's descent,
/// each further line `size + 2` below. Its area runs a half em under its last baseline
/// plus 8; the band is that area, floored, when it leads, else the tallest of the title's area, `title_row.height` and the
/// subtitle's, each floored. A `cols` row's shift moves the title and its subtitle down `title_dy`, the subtitle's rounded afresh
/// from the moved title baseline, and grows the band by `body_dy`.
pub fn band_geometry(title_size: f64, title: Option<usize>, subtitle: Option<BandText>, title_subtitle_gap: f64, title_row_height: f64, shift: TitleShift) -> BandGeometry {
    let ascent = |size: f64| (size * TITLE_ASCENT_RATIO).round_ties_even();
    let first = ascent(title_size);
    let last = first + title.map_or(0, |lines| lines.max(1) - 1) as f64 * crate::text::line_height(title_size.trunc());
    let title_area = if title.is_some() { (last + title_size * 0.5 + 8.0).floor() } else { 0.0 };
    let Some(subtitle) = subtitle else { return BandGeometry { title_baseline: first + shift.title_dy, subtitle_baseline: 0.0, height: title_area + shift.body_dy } };
    let below = |title_baseline: f64| (title_baseline + title_size * 0.2 + title_subtitle_gap + subtitle.size * TITLE_ASCENT_RATIO).round_ties_even();
    let leads = title.is_none();
    let subtitle_first = if leads { ascent(subtitle.size) } else { below(last) };
    let subtitle_area = (subtitle_first + (subtitle.lines.max(1) - 1) as f64 * crate::text::line_height(subtitle.size) + subtitle.size * 0.5 + 8.0).floor();
    let area = if leads { subtitle_area } else { title_area.max(title_row_height.floor()).max(subtitle_area) };
    let subtitle_baseline = if leads { subtitle_first + shift.title_dy } else { below(last + shift.title_dy) };
    BandGeometry { title_baseline: first + shift.title_dy, subtitle_baseline, height: area + shift.body_dy }
}

/// layout.rs:`title_band`: each text wrapped by its overflow mode to `int(width - 2 * outer_padding)` (`compute_title_limit`)
/// in the face it is measured in, then laid out by [`band_geometry`]. Zero without either.
fn title_band(card: &TableCard, book: &FontBook, width: f64, shift: TitleShift) -> Result<TitleBand, Diagnostic> {
    band_of(card.faces, card.style, book, width, shift)
}

/// [`title_band`] over the faces and style alone, which a table that failed to bind still has.
fn band_of(faces: &TableFaces, style: &TableChartStyle, book: &FontBook, width: f64, shift: TitleShift) -> Result<TitleBand, Diagnostic> {
    if faces.title.is_none() && faces.subtitle.is_none() {
        return Ok(TitleBand { baseline: 0.0, subtitle_baseline: 0.0, height: 0.0, title: Lines::default(), subtitle: Lines::default() });
    }
    // layout.rs:`wrap_title`: the lines drawn: the text cut in shaped advances at the title's whole-pixel size; falling back to the text when it has no words
    // (`splitlines() or [text]`).
    let limit = (width - 2.0 * style.outer_padding.trunc()).trunc();
    let wrap = |text: &str, face: &Face, (size, slant): (f64, &str), max_lines: LineLimit| -> Result<Lines, Diagnostic> {
        if limit <= 0.0 || text.is_empty() {
            return Ok(Lines { lines: vec![text.to_string()], cut: false });
        }
        let family = paint_family(&face.family);
        let font = face.font_in(&family, size, slant == "italic")?;
        let fitted = measure::fit::fit_lines(text, limit, &|piece| book.run(piece, &font).map(|run| run.advance), max_lines.max_lines()).map_err(diag::err_internal)?;
        Ok(Lines { lines: if fitted.lines.is_empty() { vec![text.to_string()] } else { fitted.lines }, cut: fitted.cut })
    };
    let title = faces.title.as_ref().map(|title| wrap(&title.text, &title.face, (title.face.size.trunc(), &title.slant), title.max_lines)).transpose()?;
    let subtitle = faces.subtitle.as_ref().map(|subtitle| wrap(&subtitle.text, &subtitle.face, (subtitle.face.size, &subtitle.slant), subtitle.max_lines)).transpose()?;
    let geometry = band_geometry(
        faces.title.as_ref().map_or(0.0, |title| title.face.size),
        title.as_ref().map(|title| title.lines.len()),
        faces.subtitle.as_ref().zip(subtitle.as_ref()).map(|(face, subtitle)| BandText { size: face.face.size, lines: subtitle.lines.len() }),
        style.title_subtitle_gap,
        style.title_row.height,
        shift,
    );
    Ok(TitleBand { baseline: geometry.title_baseline, subtitle_baseline: geometry.subtitle_baseline, height: geometry.height, title: title.unwrap_or_default(), subtitle: subtitle.unwrap_or_default() })
}

/// layout.rs:`lay_out_empty`: the headline's baseline is where the body's text block starts; the filters line sits
/// `EMPTY_LINE_GAP` plus its own size under it. None for a table that has rows.
fn empty_nodes(book: &FontBook, plan: &Plan, faces: &TableFaces) -> Result<Vec<Node>, Diagnostic> {
    let Some(empty) = &plan.empty else {
        return Ok(Vec::new());
    };
    let center = plan.width / 2.0;
    let text = |face: &Face, y: f64, text: &str| -> Result<Node, Diagnostic> {
        let attrs = Attrs::new()
            .quick("font-size", face.size.to_string())
            .quick("fill", face.color.as_str())
            .quick("text-anchor", "middle")
            .quick("font-family", paint_family(&face.family))
            .font_features(&face.features);
        crate::text::plain(book, Role::Label, (center, y), attrs, text).map_err(diag::err_internal)
    };
    let mut nodes = vec![text(
        &faces.empty,
        empty.headline_y,
        display_text::language::tr("chart.no_results", None, &[])?.as_str(),
    )?];
    if let Some(filters) = &empty.filters {
        nodes.push(text(
            &faces.filters,
            empty.headline_y + EMPTY_LINE_GAP + faces.filters.size,
            filters,
        )?);
    }
    Ok(nodes)
}

/// The filters line of a table over no rows, cut to the width the table's body has.
fn cut_filters(
    card: &TableCard,
    line: &str,
    book: &FontBook,
    width: f64,
    outer: f64,
) -> Result<String, Diagnostic> {
    let faces = card.faces;
    let family = paint_family(&faces.filters.family);
    let measured = Font {
        family: &family,
        size: faces.filters.size,
        weight: Some(400.0),
        italic: false,
        features: &[],
    };
    measure::fit::truncate(line, width - 2.0 * outer, |text| {
        book.run(text, &measured).map(|run| run.advance)
            .map_err(diag::err_internal)
    })
}

/// The title band of a table that failed to bind: the first baseline's
/// distance below the table's top and the height from that baseline down to the header, subtitle included. `None` without a title.
pub fn failed_title_metrics(faces: &TableFaces, style: &TableChartStyle, book: &FontBook, width: f64) -> Result<Option<TitleMetrics>, Diagnostic> {
    if faces.title.is_none() {
        return Ok(None);
    }
    let band = band_of(faces, style, book, width, TitleShift::default())?;
    Ok(Some(TitleMetrics { ascent: style.outer_padding.trunc() + band.baseline, tail: band.height - band.baseline }))
}

/// layout.rs:`lay_out_empty`: a table over no rows is its title band, its header band and gap when the header
/// shows, and a body of one headline with the filters line under it centered between them and the bottom
/// padding. The canvas grows by the line and its gap.
fn plan_empty(card: &TableCard, filters: Option<&str>, book: &FontBook, width: f64, shift: TitleShift) -> Result<Plan, Diagnostic> {
    let (style, faces) = (card.style, card.faces);
    let TitleBand { baseline: title_baseline, subtitle_baseline, height: title_height, title: title_lines, subtitle: subtitle_lines } = title_band(card, book, width, shift)?;
    let outer = style.outer_padding.trunc();
    let (header_height, header_gap) = if style.header.visible { (style.header.height.trunc(), (style.row.height * 0.25).trunc()) } else { (0.0, 0.0) };
    let filters = filters
        .map(|line| cut_filters(card,line, book, width, outer))
        .transpose()?;
    let line_height = filters.as_ref().map_or(0.0, |_| faces.filters.size + EMPTY_LINE_GAP);
    let height = title_height + header_height + header_gap + outer + style.bottom_padding.trunc() + line_height;
    Ok(Plan {
        width,
        outer,
        columns: Vec::new(),
        numbers: 0.0,
        pad: 0.0,
        font_size: faces.empty.size,
        header_size: faces.header.size,
        row_height: style.row.height,
        row_heights: Vec::new(),
        header_lines: Vec::new(),
        header_line_height: 0.0,
        line_height: 0.0,
        cell_lines: Vec::new(),
        lists: list::Lists::new(&[], 0.0, false),
        cuts: Vec::new(),
        warned_cuts: Vec::new(),
        content_width: width,
        scroll: None,
        paged: None,
        pool: None,
        runtime: false,
        squeezed: None,
        body_bottom: 0.0,
        pinned: None,
        summary_gap: 0.0,
        ranks: Vec::new(),
        view_width: width,
        bar_band: 0.0,
        title_height,
        titled: card.faces.title.is_some(),
        title_baseline,
        subtitle_baseline,
        title_lines,
        subtitle_lines,
        taller_warnings: Vec::new(),
        overflow_warning: None,
        clip: false,
        align_warnings: Vec::new(),
        header_warnings: Vec::new(),
        header_height,
        band_rows: 0,
        leaf_top: title_height,
        header_baseline: 0.0,
        header_rule_y: 0.0,
        header_rules: Vec::new(),
        rows_top: title_height + header_height + header_gap,
        lanes: Vec::new(),
        pad_units: None,
        empty: Some(EmptyBody { headline_y: (height - line_height) / 2.0, filters }),
        pager_y: 0.0,
        min_height: height,
        height,
    })
}

/// table.rs:`PaginationCfg::scrolls_rows`: whether rows past a page scroll instead of paging. A table longer than
/// `ROW_POOL_CAP` pages, so every row stays reachable.
fn scrolls_rows(pagination: &PaginationConfig, n_rows: usize) -> bool {
    pagination.enabled && pagination.mode == PaginationMode::Scroll && n_rows <= ROW_POOL_CAP
}

/// layout.rs:`lay_out`'s WARN-TABLE-SCROLL-ROWS-CAPPED condition: a `mode: scroll` table that `scrolls_rows` capped.
fn scroll_capped(pagination: &PaginationConfig, n_rows: usize) -> bool {
    pagination.enabled && pagination.mode == PaginationMode::Scroll && !scrolls_rows(pagination, n_rows)
}

/// table.rs:`row_scrollbar_band`: the band a table that scrolls its rows (more than `page_rows`) reserves at its right
/// edge for the scrollbar, so the bar never sits against the last column's text. It is reserved from `page_rows + 1`
/// rows, though the grow-by-2 short-circuit draws up to `page_rows + 2` unscrolled.
fn row_scrollbar_band(style: &TableChartStyle, n_rows: usize) -> f64 {
    let pagination = &style.pagination;
    if scrolls_rows(pagination, n_rows) && pagination.page_rows.is_none_or(|page| n_rows > page as usize) {
        style.scrollbar.size + 2.0 * style.scrollbar.inset
    } else {
        0.0
    }
}

/// layout.rs:`largest_safe_page_rows`: the largest page size whose every contiguous window of `row_heights` fits
/// `available`. Checking only the leading rows would let a short first page pick a size that overflows a later, taller one.
/// A live scroll viewport (`first_page_only`) shows the first window alone: the rest scroll through it.
fn largest_safe_page_rows(row_heights: &[f64], available: f64, max_page_rows: usize, first_page_only: bool) -> usize {
    let n = row_heights.len();
    let fits = |size: usize, start: usize| row_heights[start..n.min(start + size)].iter().sum::<f64>() <= available;
    (1..=max_page_rows.min(n)).rev().find(|&size| if first_page_only { fits(size, 0) } else { (0..n).step_by(size).all(|start| fits(size, start)) }).unwrap_or(1)
}

/// How a table whose rows may outnumber a page lays its body out.
enum Body {
    /// Every row at its height.
    Whole,
    /// A viewport of `shown` rows over all of them; `squeezed` is the rows `page_rows` asked when the slot holds fewer.
    Scroll { shown: usize, squeezed: Option<usize> },
    /// `per_page` rows to a page; `squeezed` as for a scroll.
    Pages { per_page: usize, squeezed: Option<usize> },
}

/// How many rows a page holds (layout.rs:`lay_out`'s `safe_page_rows`): with `wrap` on, the most whose every page of the grown row
/// heights fits; with it off, the rows are one height and a page is `int(avail / row_h)` of them.
#[derive(Clone, Copy)]
enum PageLaw {
    Heights,
    Uniform(f64),
}

/// What the visible-rows resolution decides.
struct Visible {
    /// The slot sizes the table: its height is the slot's, whatever its rows add up to.
    pinned: bool,
    /// The rows' height a page may take of the slot (`rows_cap`): a live page taller than it scrolls inside.
    cap: Option<f64>,
    /// The row height a table with `wrap: false` squeezes to (layout.rs:`lay_out`'s `squeezed`) to show its last rows on its one page.
    row_height: Option<f64>,
    body: Body,
}

/// What summary and total rows take of the slot a body is sized in (layout.rs:`lay_out`'s `pinned_n`, `pinned_h` and `pool_gap`).
#[derive(Clone, Copy)]
struct SummaryBand {
    pinned: PinnedSummary,
    /// The gap a pooled page may hold, held back from the rows a page can take.
    pool_gap: f64,
}

/// layout.rs:`lay_out`'s visible-rows resolution. With a slot (`available` is what it leaves the rows) and pagination on, the
/// grow-by-2 short-circuit draws every row at its height when they all fit within `page_rows + PAGINATION_GROW_CAP`;
/// otherwise the slot sizes the table. A scrolling body's viewport is the rows that fit the slot under the pager's band and
/// the pinned summary rows, the half of the next included; a paged body's page is the most rows whose every page fits the
/// slot under that band, or, under the page runtime (`runtime`, whose host pages at the authored size on every page, so
/// pages never skip or repeat rows), `page_rows`, a page taller than the slot scrolling. With no slot the viewport or the
/// page is `page_rows` rows. A scrolling table past `ROW_POOL_CAP` pages (`scrolls_rows`).
fn visible_rows(pagination: &PaginationConfig, row_heights: &[f64], available: Option<f64>, runtime: bool, band: SummaryBand, law: PageLaw) -> Visible {
    let n_rows = row_heights.len();
    let page_rows = pagination.page_rows.map_or(n_rows.max(1), |rows| rows as usize);
    let whole = Visible { pinned: false, cap: None, row_height: None, body: Body::Whole };
    if !pagination.enabled {
        return whole;
    }
    let scrolls = scrolls_rows(pagination, n_rows);
    let n_data = n_rows - band.pinned.rows;
    let grows = n_rows <= page_rows + PAGINATION_GROW_CAP;
    if grows && available.is_none_or(|available| row_heights.iter().sum::<f64>() <= available) {
        return whole;
    }
    let Some(available) = available else {
        let body = if scrolls { Body::Scroll { shown: page_rows.min(n_data), squeezed: None } } else { Body::Pages { per_page: page_rows, squeezed: None } };
        return Visible { pinned: false, cap: None, row_height: None, body };
    };
    if !scrolls && runtime && pagination.page_rows.is_some() {
        let per_page = page_rows.min(n_rows).max(1);
        let cap = available - if n_rows.div_ceil(per_page) > 1 { TABLE_PAGINATION_CONTROL_HEIGHT } else { 0.0 };
        return Visible { pinned: true, cap: Some(cap), row_height: None, body: Body::Pages { per_page, squeezed: None } };
    }
    let safe = |available: f64, first_page_only: bool| match law {
        PageLaw::Heights => largest_safe_page_rows(row_heights, available - band.pool_gap, page_rows, first_page_only),
        PageLaw::Uniform(row_height) => ((((available - band.pool_gap) / row_height) as i64).max(1) as usize).min(page_rows),
    };
    let probe = safe(available, scrolls && runtime);
    if n_rows <= probe {
        return Visible { pinned: true, cap: None, row_height: None, body: Body::Whole };
    }
    // layout.rs:`lay_out`'s anti-dangle squeeze: a page that would strand one or two rows squeezes the rows instead, when they
    // lose at most 15% of their height and still fit the slot.
    if let (false, PageLaw::Uniform(row_height)) = (scrolls, law) {
        let squeezed = (available / n_rows as f64).floor().max(ANTI_DANGLE_MIN_ROW_H);
        if n_rows - probe <= ANTI_DANGLE_MAX_OVERFLOW && squeezed / row_height >= 1.0 - ANTI_DANGLE_MAX_SQUEEZE && squeezed * n_rows as f64 <= available {
            return Visible { pinned: true, cap: None, row_height: Some(squeezed), body: Body::Whole };
        }
    }
    let requested = page_rows.min(if scrolls { n_data } else { n_rows });
    let squeezed = |drawn: usize| (pagination.page_rows.is_some() && drawn < requested).then_some(requested);
    // Controls render, so the rows are chosen from what the slot leaves under their band.
    let rows_available = available - TABLE_PAGINATION_CONTROL_HEIGHT;
    if !scrolls {
        let per_page = safe(rows_available, false);
        return Visible { pinned: true, cap: None, row_height: None, body: Body::Pages { per_page, squeezed: squeezed(per_page) } };
    }
    let shown = squeeze_viewport(&row_heights[..n_data], requested, rows_available - band.pinned.height);
    Visible { pinned: true, cap: None, row_height: None, body: Body::Scroll { shown, squeezed: squeezed(shown) } }
}

/// layout.rs:`paint_data_rows`' gap accumulator over `rows`: the gap opened before each row by the value-to-summary
/// transitions above it on its page. A page opens none for the row that starts it, and a pool (`per_page`) starts each of
/// its pages afresh.
pub fn gaps_over(roles: &[RowRole], rows: std::ops::Range<usize>, unit: f64, per_page: Option<usize>) -> Vec<f64> {
    let start = rows.start;
    let mut opened = 0.0;
    rows.map(|row| {
        let local = row - start;
        let starts_page = local == 0 || per_page.is_some_and(|per_page| local.is_multiple_of(per_page));
        if starts_page {
            opened = 0.0;
        } else if roles[row].is_summary() && !roles[row - 1].is_summary() {
            opened += unit;
        }
        opened
    })
    .collect()
}

/// layout.rs:`lay_out`'s `data_rank`: the data rows before each row, and the data rows in all as the last entry.
pub fn data_ranks(roles: &[RowRole]) -> Vec<usize> {
    std::iter::once(0).chain(roles.iter().scan(0, |data, role| {
        *data += usize::from(!role.is_summary());
        Some(*data)
    })).collect()
}

/// layout.rs:`lay_out`'s `summary_runs` and `has_summary_transition`: whether every summary row leads or trails the value
/// rows (the page runtime keeps each run first or last, and a subtotal between value rows is the query's placement, so it is
/// not pooled), and whether a value row precedes a summary row (so a gap opens).
pub fn summary_layout(roles: &[RowRole]) -> (bool, bool) {
    let value = |role: &RowRole| !role.is_summary();
    let values = roles.iter().position(value).zip(roles.iter().rposition(value));
    let runs = values.is_none_or(|(first, last)| roles[first..=last].iter().all(value));
    (runs, roles.windows(2).any(|pair| value(&pair[0]) && !value(&pair[1])))
}

/// The trailing summary rows a scrolling body pins under its viewport, and the height they take with the gap before them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinnedSummary {
    pub rows: usize,
    pub gap: f64,
    pub height: f64,
}

/// layout.rs:`lay_out`'s `pinned_n`, `pinned_gap` and `pinned_h`: a scrolling body pins its trailing summary rows, never
/// scrolled and never counted in the range, but always keeps one row to scroll. The gap before them is at least the x
/// scrollbar's band (`bar_band`).
pub fn pinned_summary(roles: &[RowRole], row_heights: &[f64], unit: f64, bar_band: f64) -> PinnedSummary {
    let n_rows = roles.len();
    let rows = roles.iter().rev().take_while(|role| role.is_summary()).count().min(n_rows.saturating_sub(1));
    let gap = if rows > 0 { unit.max(bar_band) } else { 0.0 };
    let height = if rows > 0 { gap + row_heights[n_rows - rows..].iter().sum::<f64>() } else { 0.0 };
    PinnedSummary { rows, gap, height }
}

/// layout.rs:`lay_out`'s `pool_gap`: a pooled page may hold the summary gap, so the rows it can take are chosen without it.
pub fn pool_gap(poolable: bool, roles: &[RowRole], unit: f64) -> f64 {
    if poolable && summary_layout(roles).1 { unit } else { 0.0 }
}

/// Which pages share the canvas whose gap `canvas_gap` sizes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CanvasPages {
    /// A pooled table with several pages: a sort pins summary rows last, so one page can hold the gap.
    Pooled,
    /// A static export draws every page on one canvas.
    Static,
    /// The one page the render draws.
    Open,
}

/// layout.rs:`lay_out`'s `canvas_gap`: the gap the canvas holds under its rows, whichever page needs the most; `last_gap` is
/// the open page's own, `n_shown` the rows a page holds.
pub fn canvas_gap(roles: &[RowRole], unit: f64, n_shown: usize, last_gap: f64, pages: CanvasPages) -> f64 {
    match pages {
        CanvasPages::Pooled => if summary_layout(roles).1 { unit } else { 0.0 },
        CanvasPages::Static => {
            let n_rows = roles.len();
            (0..n_rows.div_ceil(n_shown.max(1))).filter_map(|page| gaps_over(roles, page * n_shown..((page + 1) * n_shown).min(n_rows), unit, None).last().copied()).fold(0.0, f64::max)
        }
        CanvasPages::Open => last_gap,
    }
}

/// layout.rs:`lay_out`'s `body_rows_h` and `pool_rows_end`: the open page's rows height, capped by what a live page may take
/// of the slot under its gap, and the rows' bottom the pager, a pool's x scrollbar and its frozen edge hang from.
pub fn body_rows(rows_top: f64, shown_h: f64, cap: Option<f64>, last_gap: f64) -> (f64, f64) {
    let body_h = cap.map_or(shown_h, |cap| shown_h.min((cap - last_gap).max(0.0)));
    (body_h, rows_top + body_h + last_gap)
}

/// layout.rs:`lay_out`'s squeeze of a scrolling body's viewport: the rows (down to one) whose height, with half of the next,
/// fits `rows_available`. `data_heights` are the data rows' only.
pub fn squeeze_viewport(data_heights: &[f64], requested: usize, rows_available: f64) -> usize {
    let mut shown = requested;
    while shown > 1 && data_heights[..shown].iter().sum::<f64>() + data_heights.get(shown).map_or(0.0, |height| height / 2.0) > rows_available {
        shown -= 1;
    }
    shown
}

/// A scrolling body's viewport of `shown` data rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollView {
    /// Half of the next row, which says there is more and lets the top of the viewport rest on a row at every offset.
    pub half: f64,
    /// The viewport's height: its rows, the half row and the gap its rows hold.
    pub viewport: f64,
    /// How far the data rows (their gaps included) scroll past the viewport.
    pub max_y: f64,
}

/// layout.rs:`lay_out`'s `scroll_half`, `viewport_h` and `max_y`, in this operation order (a fractional row height
/// prints through `num_full`, so a reordered sum can change the last bit). `roles` and `data_heights` are the data rows' only;
/// `pinned_h` is the pinned summary rows' height and `rows_top` where the rows start, which the viewport's bottom is read off.
pub fn scroll_view(roles: &[RowRole], data_heights: &[f64], unit: f64, shown: usize, (pinned_h, rows_top): (f64, f64)) -> ScrollView {
    let gaps = gaps_over(roles, 0..data_heights.len(), unit, None);
    let half = data_heights.get(shown).map_or(0.0, |height| height / 2.0);
    let shown_rows_h = data_heights[..shown].iter().sum::<f64>() + (half + pinned_h);
    let viewport = shown_rows_h - pinned_h + gaps[shown - 1];
    let body_bottom = rows_top + viewport;
    let content = data_heights.iter().sum::<f64>() + (gaps[gaps.len() - 1] - gaps[0]) + half;
    ScrollView { half, viewport, max_y: (content - (body_bottom - rows_top)).max(0.0) }
}

/// layout.rs:`lay_out`'s `ends`: the bottoms of a scrolling body's data rows (its summary rows take no number), the gaps above
/// each included, from the first row's top. `roles` and `row_heights` run over the `drawn` rows.
pub fn scroll_row_ends(roles: &[RowRole], row_heights: &[f64], unit: f64) -> Vec<f64> {
    let gaps = gaps_over(roles, 0..roles.len(), unit, None);
    let mut bottom = 0.0;
    (0..roles.len())
        .filter_map(|row| {
            bottom += row_heights[row];
            (!roles[row].is_summary()).then_some(bottom + gaps[row])
        })
        .collect()
}

/// layout.rs:`emit_scroll_pagers`'s page size: the data rows a viewport of `shown` rows holds. A viewport of summary rows
/// alone has no page to count, which fails the chart.
pub fn viewport_page_rows(ranks: &[usize], shown: usize) -> Result<usize, Diagnostic> {
    match ranks[shown] - ranks[0] {
        0 => Err(diag::err_chart_slot_too_small("the table's scrolling viewport shows no data row, only summary rows")),
        rows => Ok(rows),
    }
}

/// layout.rs:`max_page_sum`: the tallest page's rows. Every page paints onto one canvas, so the canvas is sized for it.
fn max_page_sum(row_heights: &[f64], per_page: usize) -> f64 {
    row_heights.chunks(per_page).map(|page| page.iter().sum::<f64>()).fold(0.0, f64::max)
}

/// The theme's column laws at the cell padding the widths are allocated at.
fn widths_law(style: &TableChartStyle, pad: f64) -> Widths {
    Widths { headroom: style.column_layout.content_headroom.get(), pad, threshold: style.column_layout.width_similarity_threshold.get() }
}

/// The authored `width:` of each column.
fn authored_pins(card: &TableCard) -> Vec<Option<Pin>> {
    card.table.columns.iter().map(|column| column.width.map(Pin::of)).collect()
}

/// The columns' widths in `table_width` (layout.rs:`calculate_column_layout_port`): a `width:` pins its column (a percent
/// one to that share of `table_width`) and the rest share what the pins leave (a single one takes it all). Under
/// `overflow: scroll` a table that needs more than its slot is allocated in the budget `scroll_plan` grows it to; under
/// `overflow: fit` the pins and word floors can still sum past it.
fn decide_widths(card: &TableCard, measure: &Measurer, pad: f64, size: Type, table_width: f64) -> Result<Vec<f64>, Diagnostic> {
    let inputs = column_inputs(card, measure, pad, size)?;
    let law = widths_law(card.style, pad);
    let pins = authored_pins(card);
    let mut widths = column_widths(&yield_pins(&pins, &pins, &inputs, table_width), &inputs, law, table_width);
    if card.style.column_layout.overflow == ColumnOverflow::Scroll {
        if let Some(scrolled) = scroll_plan(card, measure, &inputs, &pins, law, (table_width, size.header))? {
            widths = column_widths(&yield_pins(&scrolled.pins, &pins, &inputs, scrolled.budget), &inputs, law, scrolled.budget);
        }
    }
    Ok(widths)
}

/// The headers, quoted, of the columns that end past `table_width`: the ones a table wider than its slot cuts or leaves out
/// until it is scrolled. A grouped column's header follows its groups', which alone tell two pivot leaves of one name apart.
fn past_slot(card: &TableCard, widths: &[f64], numbers: f64, table_width: f64) -> String {
    let placed = plan_columns(widths, numbers);
    let named = |col: usize| {
        let groups = card.table.header_spans.iter().flatten().filter(|span| (span.first..span.first + span.columns).contains(&col));
        groups.map(|span| span.label.as_str()).chain([card.table.columns[col].header.as_str()]).collect::<Vec<_>>().join(" / ")
    };
    let past = placed.iter().enumerate().filter(|(_, (x, w))| x + w > table_width + OVERFLOW_EPSILON);
    past.map(|(col, _)| py_str_repr(&named(col))).collect::<Vec<_>>().join(", ")
}

/// Why an `overflow: fit` table's columns sum past `table_width`, WARN-TABLE-COLUMNS-OVERFLOW's `cause`. A word floor is the
/// cause only when the columns fit with every floor lifted; of the columns a floor holds up, the one with the widest word is
/// named (the last of equals, as `max_by` keeps it), with the header's word when the header set it.
fn fit_cause(card: &TableCard, measure: &Measurer, (pad, size): (f64, Type), (table_width, numbers): (f64, f64), widths: &[f64]) -> Result<serde_json::Value, Diagnostic> {
    let inputs = column_inputs(card, measure, pad, size)?;
    let unfloored_inputs: Vec<Column> = inputs.iter().map(|column| Column { word_floor: 0.0, ..column.clone() }).collect();
    let unfloored = column_widths(&authored_pins(card), &unfloored_inputs, widths_law(card.style, pad), table_width - numbers);
    let fits_unfloored = numbers + unfloored.iter().sum::<f64>() <= table_width + OVERFLOW_EPSILON;
    let culprit = (0..inputs.len())
        .filter(|&i| widths[i] - unfloored[i] > OVERFLOW_EPSILON)
        .max_by(|&a, &b| inputs[a].word_floor.total_cmp(&inputs[b].word_floor))
        .filter(|_| fits_unfloored);
    Ok(culprit.map_or(serde_json::Value::Null, |i| serde_json::json!({ "column": inputs[i].name, "word_width": inputs[i].word_floor - 2.0 * pad, "header_word": inputs[i].header_word })))
}

/// The table at `width`: its columns sized, its rows and header placed, and every leaf this slice
/// does not draw refused. `book` measures shaped in each face's painted family. `slot` is the height the table's cell leaves it, which sizes a table whose rows outnumber a page.
/// `decided` is a natural pass's decisions: the columns' widths and the page and row decisions are taken from it, never
/// decided again over `slot`.
fn plan(card: &TableCard, book: &FontBook, width: f64, slot: Option<f64>, shift: TitleShift, decided: Option<&TableDecisions>) -> Result<(Plan, TableDecisions), Diagnostic> {
    let style = card.style;
    let n_rows = card.table.rows();
    let pad = style.column_layout.cell_padding.trunc();
    // layout.rs:`lay_out`: the columns share the width less `int(outer_padding)` on each side and the scrollbar's band.
    let outer = style.outer_padding.trunc();
    let row_bar = row_scrollbar_band(style, n_rows);
    let table_width = width - 2.0 * outer - row_bar;
    if let Some(empty) = card.table.empty
        .as_ref()
        .filter(|_| card.table.columns.is_empty()) {
        return Ok((plan_empty(card, empty.filters.as_deref(), book, width, shift)?, TableDecisions::empty()));
    }
    // layout.rs:`lay_out`: a freeze past the drawn columns, or one without sideways scrolling to pin them in, is the chart's
    // error. The engine names it by its public id.
    let freeze = style.column_layout.freeze as usize;
    let shown = card.table.columns.len();
    let reason = if freeze > shown {
        Some(format!("is {freeze} but the table shows {shown} column(s); lower it to at most {shown}, or show more columns."))
    } else if freeze > 0 && style.column_layout.overflow != ColumnOverflow::Scroll {
        Some("pins columns while the table scrolls sideways, so it needs column_layout.overflow: scroll; remove overflow: fit or the freeze.".to_string())
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(diag::err_table_freeze_invalid(card.cell.map_or("", |cell| cell.id), reason));
    }
    // layout.rs:`lay_out`: a slot with no width to share is refused.
    if table_width <= 0.0 {
        return Err(diag::err_chart_slot_too_small(format!("the table's available width ({table_width:.1}px) is too small to allocate columns")));
    }
    let faces = card.faces;
    let measure = Measurer::of(card, book)?;
    let initial = Type::of(card);
    let numbers_at = |font: f64| row_number_width(card, &measure, font.trunc());
    let mut numbers = numbers_at(initial.font)?;
    // layout.rs:`lay_out`: the row-number column takes its width off the top, and the data columns allocate into what is left.
    let allocated = match decided {
        Some(decided) => decided.widths.clone(),
        None => decide_widths(card, &measure, pad, initial, table_width - numbers)?,
    };
    let (mut font_size, mut header_size, mut row_height) = (faces.body.size, faces.header.size, style.row.height);
    // The fit cascade (layout.rs:`overflows`): a short header or a number wider than its column's content area
    // steps the cell padding down to half, at least 6; one still too wide steps the type down to 11px, the
    // row 4px shorter (at least 16), and the header to 11px whether or not it inherits the body's size. The
    // columns keep the widths allocated at the theme's type.
    let overflows = |pad: f64, font_size: f64, header_size: f64| -> Result<bool, Diagnostic> {
        for (column, &w) in card.table.columns.iter().zip(&allocated) {
            if column.swatch {
                continue;
            }
            let content = w - 2.0 * pad - CASCADE_BREATHING;
            if style.header.visible && card.table.columns.len() > 1 && column.header.chars().count() <= SHORT_HEADER_CHARS && measure.width(&column.header, None, header_size)? > content {
                return Ok(true);
            }
            // A number or a date never wraps, so one wider than its column steps the cascade too, and a text cell does with `wrap: false`.
            if column.has_lane() || !style.max_lines.wraps() {
                for (cell, paint) in column.cells.iter().zip(&column.paint).take(SAMPLE_ROWS) {
                    if measure.cell_advance(column, cell, &glyphed(paint, cell.text()), font_size).map_err(diag::err_internal)? > content {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    };
    let initial_pad = pad;
    let mut pad = pad;
    if overflows(pad, font_size, header_size)? {
        pad = (pad / 2.0).floor().max(6.0);
        if overflows(pad, font_size, header_size)? {
            font_size = STEPPED_FONT_SIZE;
            row_height = (row_height - STEPPED_ROW_SHRINK).max(STEPPED_ROW_FLOOR);
            header_size = STEPPED_FONT_SIZE;
        }
    }
    // layout.rs:`lay_out`: a cascade that stepped the type down narrows the row-number column with it, and the data columns are
    // allocated again into the new budget at the stepped type and padding.
    let stepped = Type { font: font_size, header: header_size };
    let (widths, (alloc_pad, alloc_type)) = if style.row_numbers.visible && font_size < initial.font {
        numbers = numbers_at(font_size)?;
        (decide_widths(card, &measure, pad, stepped, table_width - numbers)?, (pad, stepped))
    } else {
        (allocated.clone(), (initial_pad, initial))
    };
    let content_width = numbers + py_float_sum(&widths);
    // layout.rs:`lay_out`: columns past the slot scroll under `overflow: scroll`; under `overflow: fit` they overflow it, clipped
    // to the card. Either way one warning names the columns past the slot.
    let content_overflows = content_width > table_width + OVERFLOW_EPSILON;
    let overflows_width = content_overflows && style.column_layout.overflow == ColumnOverflow::Scroll;
    // Every table the board or a pie draws is laid out in a chart cell, which its scroll panes and clip are named by.
    if card.cell.is_none() && content_overflows {
        return Err(diag::err_internal("a table laid out outside a chart cell needs more than its width"));
    }
    let overflow_warning = match card.cell {
        Some(cell) if content_overflows => {
            let cause = if overflows_width { serde_json::Value::Null } else { fit_cause(card, &measure, (alloc_pad, alloc_type), (table_width, numbers), &widths)? };
            Some(diag::warn_table_columns_overflow(cell.id, numbers + widths.iter().sum::<f64>() + 2.0 * outer + row_bar, width, past_slot(card, &widths, numbers, table_width)).with_sink_param("cause", cause))
        }
        _ => None,
    };
    // layout.rs:`wrapped_headers` and the wrap pass: a header or cell wider than the column's content
    // area takes another line, and the row grows.
    let wrap = |header: Option<&TableColumn>, text: &str, width: f64, size: f64| measure.fit(text, width, header, size, None).map(|fitted| fitted.lines);
    let chart_id = card.cell.map(|cell| cell.id);
    let mut header_lines: Vec<Lines> = Vec::new();
    let mut header_warnings = Vec::new();
    if style.header.visible {
        for (column, &w) in card.table.columns.iter().zip(&widths) {
            let sort_slot = if column.description.is_some() && sortable(poolable(card), card, column) { SORT_MARK_SLOT * header_size / 13.0 } else { 0.0 };
            let room = w - 2.0 * pad - description_slot(column, header_size) - sort_slot;
            let content = (if column.description.is_some() { room } else { room.trunc() }).max(1.0);
            // A column hugged to its header is that header plus both paddings, so the header fits the untruncated room.
            if measure.width(&column.header, Some(column), header_size.trunc())? <= room + OVERFLOW_EPSILON {
                header_lines.push(Lines { lines: vec![column.header.clone()], cut: false });
                continue;
            }
            // layout.rs:`wrapped_headers`: the lines the header needs uncapped, then the lines its overflow mode draws
            // (`prepare_title_lines`). A header past two lines raises WARN-TABLE-HEADER-EXTRA-WRAP in a chart cell.
            let needed = wrap(Some(column), &column.header, content, header_size.trunc())?;
            let fitted = measure.fit(&column.header, content, Some(column), header_size.trunc(), header_limit(style, column).max_lines())?;
            let (lines, cut) = (fitted.lines, fitted.cut);
            if let (Some(id), true) = (chart_id, needed.len() > HEADER_LINE_LIMIT) {
                header_warnings.push(diag::warn_table_header_extra_wrap(id, column.key.as_str(), column.header.as_str(), needed.len(), w, card.table.columns.len(), table_width));
            }
            header_lines.push(Lines { lines: if lines.is_empty() { vec![column.header.clone()] } else { lines }, cut });
        }
    }
    // layout.rs:`lay_out`'s text wrapping: a text cell wider than the column's content area word-wraps
    // (`fit_lines`) and its row grows to the tallest wrapped cell. A number, a date or a swatch never wraps.
    let line_height = font_size + style.text_baseline_offset;
    let mut row_heights = vec![row_height; n_rows];
    let mut cell_lines: Vec<Vec<Option<Vec<String>>>> = Vec::new();
    let mut cuts: Vec<Vec<bool>> = Vec::new();
    let mut taller_warnings = Vec::new();
    let mut warned_cuts: Vec<Vec<bool>> = Vec::new();
    let word_inputs = column_inputs(card, &measure, alloc_pad, alloc_type)?;
    for (col, ((column, &w), input)) in card.table.columns.iter().zip(&widths).zip(&word_inputs).enumerate() {
        let content = w - 2.0 * pad;
        // layout.rs:`lay_out`: an auto column under `fit` squeezed under its widest word would break words mid-glyph, so its cells
        // stay on one line and paint cuts them with an ellipsis. A `width` the author wrote below the word keeps wrapping.
        let squeezed = style.column_layout.overflow == ColumnOverflow::Fit && column.width.is_none() && content < held_floor(input.cell_floor, capped(input, table_width)) - 2.0 * alloc_pad;
        let mut lines_of = vec![None; n_rows];
        let mut cut_at_paint = vec![false; n_rows];
        let mut natural = vec![1_usize; n_rows];
        let mut available_of = vec![0.0_f64; n_rows];
        let mut warned = vec![false; n_rows];
        let (mut tall_cells, mut tallest) = (0_usize, 0_usize);
        // A number, a date, a list or a swatch never wraps, and a spark draws no text; a date column's null does paint a dash.
        let paints_text = |cell: &TableCell| !column.swatch && column.spark.is_none() && !matches!(cell, TableCell::List(_)) && (!column.has_lane() || *cell == TableCell::Null);
        for (row, cell) in column.cells.iter().enumerate().filter(|(_, cell)| paints_text(cell)) {
            let text = cell.text();
            // The glyph shares the first line, so the text alone wraps and cuts against the width it leaves.
            let glyph_width = column.paint[row].glyph.as_deref().map_or(Ok(0.0), |glyph| measure.cell_advance(column, cell, &glyph_run_text(Some(glyph)), font_size)).map_err(diag::err_internal)?;
            let available = content - glyph_width - card.indent(col, row);
            // layout.rs:`paint_data_rows`: with `wrap: false` every text cell is cut at paint, a wrapping one only when its single
            // line still overruns; a numeral-face cell is cut at paint and never wraps.
            let overruns = !text.is_empty() && measure.cell_advance(column, cell, &text, font_size).map_err(diag::err_internal)? > available;
            if style.max_lines.wraps() && overruns && content > 0.0 && !squeezed && !matches!(cell, TableCell::Tabular(_)) {
                let lines = wrap(None, &text, available, font_size)?;
                natural[row] = lines.len();
                if lines.len() > 1 {
                    lines_of[row] = Some(lines);
                    available_of[row] = available;
                    continue;
                }
            }
            cut_at_paint[row] = overruns || !style.max_lines.wraps();
        }
        // layout.rs caps a cell by `style.max_lines`: a cell past the limit is refit to the cap, its last line cut at an
        // ellipsis and its whole text a tooltip; an authored line count counts each cut into WARN-TABLE-TEXT-TRUNCATED.
        let limit = column_max_lines(style.max_lines, &natural, content, line_height);
        for row in 0..n_rows {
            let Some(lines) = lines_of[row].take() else { continue };
            let lines = match limit.filter(|&limit| lines.len() > limit) {
                Some(limit) => {
                    let fitted = measure.fit(&column.cells[row].text(), available_of[row], None, font_size, Some(limit))?;
                    cut_at_paint[row] = true;
                    if matches!(style.max_lines, TableMaxLines::Limit(LineLimit::Lines(_))) {
                        warned[row] = true;
                    }
                    fitted.lines
                }
                None => lines,
            };
            if lines.len() >= TALL_CELL_MIN_LINES && lines.len() as f64 * line_height > content {
                tall_cells += 1;
                tallest = tallest.max(lines.len());
            }
            row_heights[row] = row_heights[row].max((lines.len() as f64 * line_height - style.text_baseline_offset + 2.0 * pad).round_ties_even());
            lines_of[row] = Some(lines);
        }
        cell_lines.push(lines_of);
        cuts.push(cut_at_paint);
        warned_cuts.push(warned);
        if let (Some(id), true) = (chart_id, tall_cells > 0) {
            taller_warnings.push(diag::warn_table_content_taller_than_wide(id, column.key.as_str(), tallest, tall_cells, w));
        }
    }
    // layout.rs:`lay_out`'s lane pass: a number column's prefix, digits and suffix share one rhythm, each
    // lane as wide as its widest cell (a null sits outside the lane and widens none). A date column's lane is
    // its dates alone (`numeric_lane_positions` with no affix). A glyph sits left of the prefix lane, which reserves
    // glyph, a space when both show, and prefix.
    let mut align_warnings = Vec::new();
    let lanes = card
        .table
        .columns
        .iter()
        .zip(&plan_columns(&widths, outer + numbers))
        .map(|(column, &(x, w))| {
            if !column.has_lane() {
                return Ok(None);
            }
            let left_run = column.is_left_run();
            let measured = measure_lane(column, &card.table.row_roles, &measure, font_size, w - 2.0 * pad)?;
            let LaneWidths { digits, prefix, glyph, suffix, gap, magnitude, ref runs, ref detached } = measured;
            // layout.rs:`lay_out`'s lane pass: a `spark.value` column splits into the value's lane, on its side of the mark, and the
            // mark's lane; the mark is refused less than `SPARK_LANE_MIN_WIDTH` or its authored width.
            let mut mark_lane = None;
            let (x, w) = match column.spark.as_ref().and_then(|spark| spark.value_lane.map(|lane| (spark, lane))) {
                Some((spark, lane)) => {
                    let free = w - 2.0 * pad - measured.floor_width() - lane.gap;
                    if free < SPARK_LANE_MIN_WIDTH || spark.width.is_some_and(|width| width > free) {
                        return Err(diag::err_chart_slot_too_small(format!("table column '{}' leaves {free:.0}px for its spark lane beside the value; the lane needs {:.0}px (widen the column or drop spark.value)", column.key, spark.width.unwrap_or(SPARK_LANE_MIN_WIDTH))));
                    }
                    let lane_w = measured.floor_width() + 2.0 * pad;
                    let mark_x = if lane.right { x + pad } else { x + lane_w - pad + lane.gap };
                    mark_lane = Some((mark_x, spark.width.unwrap_or(free)));
                    (if lane.right { x + w - lane_w } else { x }, lane_w)
                }
                None => (x, w),
            };
            let reserved = prefix + gap + glyph;
            let (prefix_x, number_x, suffix_x) = lane_positions(x, w, pad, (digits, reserved, suffix), crate::text_ink::digit_lane(detached.iter().flatten().copied().chain([digits])), magnitude);
            if let (Some(id), true) = (chart_id, left_run) {
                // layout.rs:`lay_out`: runs of differing widths never stack; equal ones that already start at the lane's own left edge
                // change nothing.
                let edges: Vec<f64> = runs.iter().map(|&(start, width)| x + pad + start + width).collect();
                let spread = edges.iter().copied().fold(f64::MIN, f64::max) - edges.iter().copied().fold(f64::MAX, f64::min);
                if spread > ALIGN_EPSILON {
                    align_warnings.push(diag::warn_table_numeric_align_left(id, column.key.as_str()));
                } else if !runs.is_empty() && runs.iter().all(|&(start, width)| (x + pad + start - (number_x - width)).abs() < ALIGN_EPSILON) {
                    align_warnings.push(diag::warn_table_align_no_visible_effect(id, column.key.as_str()));
                }
            }
            Ok(Some(Lane {
                glyph_x: prefix_x - if prefix > 0.0 { prefix + gap } else { 0.0 },
                prefix_x,
                number_x,
                number_width: digits,
                suffix_x,
                left_run,
                left_x: x + pad,
                detached: detached.clone(),
                extent: (digits > 0.0 && !left_run && mark_lane.is_none()).then_some((prefix_x - reserved, suffix_x + suffix)),
                mark: mark_lane,
            }))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let TitleBand { baseline: title_baseline, subtitle_baseline, height: title_height, title: title_lines, subtitle: subtitle_lines } = title_band(card, book, width, shift)?;
    let header_line_height = header_size.trunc() + style.text_baseline_offset;
    let header_floor = 2.0 * outer + header_lines.iter().map(|header| header.lines.len()).max().unwrap_or(1) as f64 * header_line_height;
    let header_height = if style.header.visible { style.header.height.trunc().max(header_floor).trunc() } else { 0.0 };
    let mut header_gap = if style.header.visible { (row_height * 0.25).floor() } else { 0.0 };
    // layout.rs:`lay_out`'s `n_group_levels`: each band row is as tall as the leaf header, and a hidden header draws none.
    let band_rows = if style.header.visible { card.table.header_spans.len() } else { 0 };
    let leaf_top = title_height + band_rows as f64 * header_height;
    let mut rows_top = leaf_top + header_height + header_gap;
    let columns = plan_columns(&widths, outer + numbers);
    // layout.rs:`lay_out`'s `hbar_band`: a table that scrolls sideways reserves a band under its rows for the scrollbar.
    let bar_band = if overflows_width { style.scrollbar.size + 2.0 * style.scrollbar.inset } else { 0.0 };
    let available = slot.map(|slot| slot - title_height - (header_height * band_rows as f64 + header_height) - header_gap - outer - style.bottom_padding - bar_band);
    let runtime = card.table.page_runtime;
    let roles = &card.table.row_roles;
    // layout.rs:`lay_out`'s `summary_gap_at`: `int(row_h * 0.4)` of breathing room opens before each summary or total row that
    // follows a value row, so the rule above it does not crowd the last one; every later row of its page sits that much lower.
    let mut gap_unit = (row_height * 0.4).trunc();
    // layout.rs:`lay_out`'s row pool is for a table whose summary rows all lead or trail its value rows.
    let poolable = poolable(card);
    // layout.rs:`lay_out`'s list pass: a list cell paints one value per line, wrap or not, and its row opens to the most any
    // of its lists holds. A table the page runtime pools draws them shut for the runtime to open; any other render opens them.
    let list_lines: Vec<usize> = (0..n_rows).map(|row| card.table.columns.iter().map(|column| if let TableCell::List(items) = &column.cells[row] { items.len() } else { 0 }).max().unwrap_or(0)).collect();
    let lists = list::Lists::new(&list_lines, line_height, poolable);
    lists.grow(&mut row_heights);
    let pinned_summary = pinned_summary(roles, &row_heights, gap_unit, bar_band);
    let band = SummaryBand { pinned: pinned_summary, pool_gap: pool_gap(poolable, roles, gap_unit) };
    let n_data = n_rows - pinned_summary.rows;
    let visible = match decided {
        // A zero-row body is its one "No results" row, whole.
        _ if n_rows == 0 => Visible {
            pinned: false,
            cap: None,
            row_height: None,
            body: Body::Whole,
        },
        Some(decided) if decided.shown == 0 => return Err(diag::err_internal("a table with rows is frozen as empty")),
        Some(decided) => decided.visible(),
        None => visible_rows(&style.pagination, &row_heights, available, runtime, band, if style.max_lines.wraps() || lists.grows_rows() { PageLaw::Heights } else { PageLaw::Uniform(row_height) }),
    };
    if let Some(squeezed) = visible.row_height {
        // The rows and everything placed from them are rebuilt at the squeezed height.
        row_height = squeezed;
        row_heights = vec![squeezed; n_rows];
        header_gap = if style.header.visible { (squeezed * 0.25).floor() } else { 0.0 };
        rows_top = leaf_top + header_height + header_gap;
        gap_unit = (squeezed * 0.4).trunc();
    }
    let (n_shown, scroll_shown, squeezed) = match visible.body {
        Body::Whole => (n_rows, None, None),
        Body::Scroll { shown, squeezed } => (shown, Some(shown), squeezed),
        Body::Pages { per_page, squeezed } => (per_page, None, squeezed),
    };
    let requested = squeezed;
    let squeezed = squeezed.map(|requested| (n_shown, requested));
    let scroll_y = scroll_shown.is_some();
    // A scrolling body is one page of rows scrolled through (`true_total_pages` stays 1).
    let pages = if scroll_y || n_rows == 0 { 1 } else { n_rows.div_ceil(n_shown) };
    let paginated = pages > 1;
    // layout.rs:`lay_out`'s `initial_page` opens a paged table on the page `{chart_id}_page` names, clamped to the last page
    // it draws: a static export's pre-rendered pages stop at `STATIC_MULTI_PAGE_MAX_PAGES`.
    let open = match (paginated, runtime) {
        (false, _) => 1,
        (true, true) => card.table.page.min(pages),
        (true, false) => card.table.page.min(pages.min(STATIC_MULTI_PAGE_MAX_PAGES)),
    };
    let open_rows = (open - 1) * n_shown..(open * n_shown).min(n_rows);
    // layout.rs:`lay_out`'s row pool: a table under the page runtime draws every row once and lets the runtime sort, filter and
    // page them, up to `ROW_POOL_CAP`; past it the open page is drawn and its pager commits the page variable.
    let pooled = decided.map_or(poolable, |decided| decided.pooled);
    // A scrolling body's viewport of its data rows, widened by the gaps they hold.
    let view = scroll_shown.map(|shown| scroll_view(&roles[..n_data], &row_heights[..n_data], gap_unit, shown, (pinned_summary.height, rows_top)));
    // The open page's rows: a scrolling body's viewport and its pinned rows, a live page capped by the slot, or the tallest
    // page every static page shares a canvas with.
    let shown_h = row_heights[open_rows.clone()].iter().sum::<f64>() + view.map_or(0.0, |view| view.half + pinned_summary.height);
    // The gap the open page holds, which sits between its rows and whatever follows them.
    let last_gap = gaps_over(roles, open_rows.clone(), gap_unit, None).last().copied().unwrap_or(0.0);
    let static_pages = paginated && !runtime;
    let canvas_pages = if pooled && paginated { CanvasPages::Pooled } else if static_pages { CanvasPages::Static } else { CanvasPages::Open };
    let canvas_gap = canvas_gap(roles, gap_unit, n_shown, last_gap, canvas_pages);
    let (body_h, rows_end) = body_rows(rows_top, shown_h, visible.cap, last_gap);
    // layout.rs:`lay_out`: a zero-row table holds one row of body for its "No results" label, and the filters line under it.
    let empty_body = match &card.table.empty {
        Some(empty) => Some(EmptyBody {
            headline_y: rows_top + row_height / 2.0,
            filters: empty
                .filters
                .as_deref()
                .map(|line| cut_filters(card, line, book, width, outer))
                .transpose()?,
        }),
        None => None,
    };
    let canvas_rows_h = if let Some(empty) = &empty_body {
        row_height
            + empty
                .filters
                .as_ref()
                .map_or(0.0, |_| card.faces.filters.size + EMPTY_LINE_GAP)
    } else if static_pages { max_page_sum(&row_heights, n_shown) } else { body_h };
    let rows_h = canvas_rows_h + canvas_gap;
    let rows_scroll = scroll_shown.zip(view).map(|(shown, view)| RowScroll { shown, viewport: view.viewport, max_y: view.max_y });
    let live_overflow_y = runtime && !pooled && body_h < shown_h;
    // A sort or the pager can gather taller rows onto a pooled page than the open one: that page scrolls inside the body the
    // open page sizes.
    let page_overflow = pooled && !scroll_y && {
        let mut tallest = row_heights.clone();
        tallest.sort_by(|a, b| b.total_cmp(a));
        tallest[..n_shown].iter().sum::<f64>() > canvas_rows_h
    };
    // layout.rs:`lay_out`'s canvas: a pinned table is its slot, any other its content, the pager's band added when it scrolls or pages its rows.
    let height = match slot {
        Some(slot) if visible.pinned => slot,
        _ => rows_top + rows_h + style.bottom_padding + bar_band + if scroll_y || paginated { TABLE_PAGINATION_CONTROL_HEIGHT } else { 0.0 },
    };
    // The pager sits right under the open page's rows.
    let pager_y = rows_end + style.bottom_padding + bar_band;
    // The scroll panes end under the viewport, or under the canvas's rows.
    let body_bottom = rows_top + rows_scroll.as_ref().map_or(rows_h, |rows| rows.viewport);
    let pinned = (pinned_summary.rows > 0 && scroll_y).then(|| Pinned { rows: pinned_summary.rows, y: rows_scroll.as_ref().map_or(0.0, |rows| rows.viewport) + pinned_summary.gap });
    let paged = if paginated && !pooled {
        let cell = card.cell.ok_or_else(|| diag::err_internal("rows paged outside a chart cell"))?;
        Some(Paged { id: cell.id.to_string(), per_page: n_shown, open, live: runtime })
    } else {
        None
    };
    let pool = pooled
        .then(|| -> Result<Pool, Diagnostic> {
            let cell = card.cell.ok_or_else(|| diag::err_internal("rows pooled outside a chart cell"))?;
            let slack = lists.publishes_slack(scroll_y).then(|| list::rows_slack(height, rows_end, style.bottom_padding, bar_band, if paginated { TABLE_PAGINATION_CONTROL_HEIGHT } else { 0.0 }));
            Ok(Pool { id: cell.id.to_string(), open, per_page: n_shown, paginated, page_rows: if scroll_y { n_data } else { n_shown }, rows_end, rows_end_max: page_overflow.then_some(rows_end), slack })
        })
        .transpose()?;
    // layout.rs:`lay_out`: the pinned columns' width; past half the slot too little is left to scroll past them, which is
    // the chart's error. The engine names it by its public id.
    let frozen = match style.column_layout.freeze as usize {
        columns if overflows_width && columns > 0 => {
            let right = numbers + widths[..columns].iter().sum::<f64>();
            if right > table_width * FREEZE_MAX_SHARE {
                let reason = format!("pins {right:.0}px of columns, more than {:.0}% of the table's {table_width:.0}px; freeze fewer columns or give the table more width.", FREEZE_MAX_SHARE * 100.0);
                return Err(diag::err_table_freeze_invalid(card.cell.map_or("", |cell| cell.id), reason));
            }
            Some(Frozen { columns, right })
        }
        _ => None,
    };
    // layout.rs:`lay_out`, after the freeze check: the per-column header rule loop walks the synthetic row-number column too, which is refused.
    if style.header.divider.divider.visible && !style.header.divider.continuous && style.row_numbers.visible {
        return Err(Diagnostic::refused("table: style.header.divider.continuous: false with style.row_numbers.visible: true is not supported".to_string()));
    }
    // The least height: with pagination on, the rows shrink to a page of the tallest row (a viewport of one row and half the
    // next, when the body scrolls) under the pager's band, never below the whole table when that is shorter.
    let whole_h = rows_top + row_heights.iter().sum::<f64>() + gaps_over(roles, 0..n_rows, gap_unit, None).last().copied().unwrap_or(0.0) + style.bottom_padding + bar_band;
    let min_height = if n_rows == 0 {
        height
    } else if style.pagination.enabled {
        let floor = if scrolls_rows(&style.pagination, n_rows) { scroll_view(&roles[..n_data], &row_heights[..n_data], gap_unit, 1, (0.0, rows_top)).viewport + pinned_summary.height } else { row_heights.iter().copied().fold(0.0, f64::max) };
        whole_h.min(rows_top + floor + style.bottom_padding + bar_band + if n_rows > 1 { TABLE_PAGINATION_CONTROL_HEIGHT } else { 0.0 })
    } else {
        whole_h
    };
    let scrolls = overflows_width || scroll_y || page_overflow || live_overflow_y;
    let scroll = match (scrolls, card.cell) {
        (false, _) => None,
        (true, None) => return Err(diag::err_internal("rows scrolled outside a chart cell")),
        (true, Some(cell)) => {
            let max_y = match &rows_scroll {
                Some(rows) => rows.max_y,
                None if live_overflow_y => (shown_h - body_h).max(0.0),
                None => 0.0,
            };
            Some(Scroll { max_x: if overflows_width { content_width - table_width } else { 0.0 }, max_y, id: cell.id.to_string(), padding: cell.padding, rows: rows_scroll, page_overflow, follows: (pooled && !scroll_y).then_some(rows_end), frozen })
        }
    };
    // layout.rs:`lay_out`: a header divider that is not continuous draws one rule under each column, as wide as its widest header line
    // or, for a lane, its widest content, kept clear of the column's edges (`header_rule_span`).
    let mut header_rules = Vec::new();
    if style.header.visible && style.header.divider.divider.visible && !style.header.divider.continuous {
        for (((&(x, w), lines), lane), column) in columns.iter().zip(&header_lines).zip(&lanes).zip(&card.table.columns) {
            let widest = lines.lines.iter().reduce(|widest, line| if line.chars().count() > widest.chars().count() { line } else { widest }).expect("a header has at least one line");
            let label_w = measure.width(widest, Some(column), header_size.trunc())?;
            header_rules.extend(header_rule_span(x, w, pad, label_w, lane.as_ref().and_then(|lane| lane.extent)));
        }
    }
    let decisions = TableDecisions {
        shown: n_shown,
        squeezed: requested,
        scrolls_rows: scroll_y,
        pooled,
        pinned: visible.pinned,
        cap: visible.cap,
        row_height: visible.row_height,
        widths: allocated,
        scrolls: scroll.is_some(),
    };
    let plan = Plan {
        width,
        outer,
        columns,
        numbers,
        pad,
        font_size,
        header_size,
        height,
        row_height,
        row_heights,
        header_lines,
        header_line_height,
        line_height,
        cell_lines,
        lists,
        cuts,
        warned_cuts,
        content_width,
        scroll,
        paged,
        pool,
        runtime,
        squeezed,
        body_bottom,
        pinned,
        summary_gap: gap_unit,
        ranks: data_ranks(roles),
        view_width: table_width,
        bar_band,
        title_height,
        titled: card.faces.title.is_some(),
        title_baseline,
        subtitle_baseline,
        title_lines,
        subtitle_lines,
        taller_warnings,
        overflow_warning,
        clip: content_overflows,
        align_warnings,
        header_warnings,
        header_height,
        band_rows,
        leaf_top,
        header_baseline: leaf_top + header_height - style.text_baseline_offset,
        header_rule_y: (leaf_top + header_height - style.header.divider.divider.width).trunc(),
        header_rules,
        rows_top,
        lanes,
        pad_units: measure.pad_units,
        empty: empty_body,
        pager_y,
        min_height,
    };
    Ok((plan, decisions))
}

/// layout.rs:`emit_divider_segment`. A solid line is a `<rect>` of whole-pixel coverage.
fn divider(x1: f64, x2: f64, y: f64, thickness: f64, rule: &DividerStyle, class: Option<&str>) -> Result<Node, Diagnostic> {
    // A divider's color paints as written; only the ones it would reject are refused.
    let color = rule.color.as_str();
    sanitize_color(Some(color))?;
    // layout.rs:`emit_divider_segment`: a solid divider is a rect, whose whole-pixel y and height cover exact pixels at any scale;
    // a dashed one is a line stroked down the same band's middle.
    let Some(dasharray) = &rule.dasharray else {
        return Ok(Node::rect(Role::Grid, (x1, y, x2 - x1, thickness), Attrs::new().quick("fill", color).quick_some("class", class).quick("shape-rendering", "crispEdges")));
    };
    let mid = y + thickness / 2.0;
    let attrs = Attrs::new().quick("stroke", color).num("stroke-width", thickness).quick("stroke-dasharray", dasharray.normalized()).quick_some("class", class);
    Ok(Node::line(Role::Grid, (x1, mid), (x2, mid), crate::dash::fit_attrs(attrs, x2 - x1, false)))
}

/// What a header band row paints with: the header's fill (`None` for no fill), its ink, painted family, weight and size.
pub struct BandFace<'a> {
    pub fill: Option<&'a str>,
    pub ink: &'a str,
    pub family: &'a str,
    pub features: &'a [String],
    pub weight: &'a str,
    pub size: f64,
}

/// layout.rs:`lay_out`'s pivot group header, which draws the bands of a table's `header_spans`: one row `row_height` tall per
/// level, outermost first from `top` (level k at `top + row_height * k`), each `width` wide from `x` and filled as the leaf
/// header is. For each `(label, first, count)` span a label is centered over columns `first..first + count` (`columns` are
/// `(x, width)`) at `label_offset` below the row's middle, with a one-pixel rule along its bottom edge inset by `pad`. The rule
/// is a fixed line: it follows neither the header divider's `visible` nor its width, and is
/// the header's ink. A span no wider than `pad` draws no rule.
pub fn header_bands<'a, L: IntoIterator<Item = (&'a str, usize, usize)>>(book: &FontBook, face: &BandFace, (x, top, width, row_height): (f64, f64, f64, f64), pad: f64, label_offset: f64, columns: &[(f64, f64)], levels: impl IntoIterator<Item = L>) -> Result<Vec<Node>, Diagnostic> {
    let mut nodes = Vec::new();
    for (level, spans) in levels.into_iter().enumerate() {
        let y = top + row_height * level as f64;
        nodes.extend(face.fill.map(|fill| Node::rect(Role::Chrome, (x, y, width, row_height), Attrs::new().quick("fill", fill))));
        let label_y = y + row_height / 2.0 + label_offset;
        for (label, first, count) in spans {
            let left = columns[first].0;
            let (last_x, last_width) = columns[first + count - 1];
            let right = last_x + last_width;
            if right > left + pad {
                let rule = Attrs::new().quick("fill", face.ink).quick("shape-rendering", "crispEdges");
                nodes.push(Node::rect(Role::Grid, (left + pad, y + row_height - 1.0, right - left - 2.0 * pad, 1.0), rule));
            }
            let attrs = Attrs::new()
                .quick("data-dct-role", "table-header")
                .quick("font-size", face.size.to_string())
                .quick("font-weight", face.weight)
                .quick("fill", face.ink)
                .quick("text-anchor", "middle")
                .quick("font-family", face.family)
                .font_features(face.features);
            let at = ((left + right) / 2.0, label_y);
            nodes.push(crate::text::node(book, Role::Label, at, attrs, vec![Run::Chars(Chars::new(label, Escape::Quick))]).map_err(diag::err_internal)?);
        }
    }
    Ok(nodes)
}

/// What a pooled cell carries for the page runtime: which of its number's anchor variants it paints, and the raw value and
/// day the runtime sorts and filters it by.
struct PoolCell<'a> {
    variant: usize,
    sort: Option<&'a str>,
    day: Option<&'a str>,
}

/// layout.rs:`AFFIX_CLASS`: the class on a pooled affix tspan that only some anchor variants paint. Its `data-dbt-affix` is the
/// bitmask of `NumberCell::by_anchor` slots that do; the host stylesheet hides it and shows the ones the runtime marks.
const AFFIX_CLASS: &str = "dbt-table-affix";

/// layout.rs:`affix_lane`: the tspans one affix lane draws. A pooled anchored cell lists each distinct text with the variants
/// that paint it (`None` when both do, so it is plain); any other cell draws what it painted.
fn affix_lane<'a>(by_anchor: Option<&'a [(Option<String>, Option<String>); 2]>, lane: fn(&(Option<String>, Option<String>)) -> Option<&str>, painted: Option<&'a str>) -> Vec<(&'a str, Option<u8>)> {
    let Some(variants) = by_anchor else {
        return painted.into_iter().map(|text| (text, None)).collect();
    };
    let mut texts: Vec<(&str, u8)> = Vec::new();
    for (slot, variant) in variants.iter().enumerate() {
        let Some(text) = lane(variant) else { continue };
        match texts.iter_mut().find(|(seen, _)| *seen == text) {
            Some((_, mask)) => *mask |= 1 << slot,
            None => texts.push((text, 1 << slot)),
        }
    }
    texts.into_iter().map(|(text, mask)| (text, (mask != 0b11).then_some(mask))).collect()
}

/// layout.rs:`paint_data_rows`' lane branch: one `<text>` in the numeral face whose prefix, digits and
/// suffix are tspans each anchored at its lane; a null is the dash centered on the digits' lane, and a date
/// one run end-anchored at the lane's number edge.
fn lane_cell(book: &FontBook, cell: &TableCell, lane: &Lane, pad_units: Option<&(String, String)>, (y, col, font_size): (f64, usize, f64), faces: &TableFaces, (ink, weight, class): (&str, Option<&str>, Option<&str>), pooled: Option<&PoolCell>, paint: &CellPaint, cut: &dyn Fn(&str) -> Result<String, Diagnostic>) -> Result<Node, Diagnostic> {
    let tspan = |x: f64, anchor: &str, text: &str, gate: Option<(u8, usize)>| {
        // layout.rs:`affix_tspan`
        let attrs = Attrs::new()
            .quick("text-anchor", anchor)
            .set_if(gate.is_some(), "class", AFFIX_CLASS)
            .quick_some("data-dbt-affix", gate.map(|(mask, _)| mask.to_string()))
            .set_if(gate.is_some_and(|(mask, variant)| mask >> variant & 1 == 0), "visibility", "hidden");
        Run::Tspan { x: Some(x), y: None, dx: None, dy: None, attrs, runs: vec![Run::Chars(Chars::new(text, Escape::Quick))] }
    };
    let (sort, day) = pooled.map_or((None, None), |pooled| (pooled.sort, pooled.day));
    let attrs = Attrs::new()
        .quick("data-dct-role", "table-cell")
        .quick_some("class", class)
        .quick("font-size", font_size.to_string())
        .quick("fill", ink)
        .quick("font-family", faces.numeral.family.as_str())
        .font_features(&faces.numeral.features)
        .quick_some("font-weight", weight)
        .quick_some("font-style", paint.slant.as_deref())
        .quick_some("text-decoration", paint.decoration.as_deref())
        .quick("data-col", col.to_string());
    // layout.rs:`paint_data_rows`: a glyph is the row's own, end-anchored at the glyph lane; a left run flows it in front of the
    // prefix instead, with a space when a prefix follows.
    let glyph = paint.glyph.as_deref();
    let glyph_tspan = |prefixed: bool| -> Option<Run> {
        let glyph = glyph?;
        let (x, attrs, text) = if lane.left_run {
            (None, Attrs::new(), if prefixed { format!("{glyph} ") } else { glyph.to_string() })
        } else {
            (Some(lane.glyph_x), Attrs::new().quick("text-anchor", "end"), glyph.to_string())
        };
        Some(Run::Tspan { x, y: None, dx: None, dy: None, attrs: glyph_attrs(attrs, paint.glyph_color.as_deref()), runs: vec![Run::Chars(Chars::new(&text, Escape::Quick))] })
    };
    let flow = |dx: Option<f64>, text: &str| Run::Tspan { x: None, y: None, dx, dy: None, attrs: Attrs::new(), runs: vec![Run::Chars(Chars::new(text, Escape::Quick))] };
    // The text sits where its first tspan does, or, for a left run, at the padding.
    let first_x = |led_x: f64| if lane.left_run { lane.left_x } else if glyph.is_some() { lane.glyph_x } else { led_x };
    let attrs = attrs.quick_some("text-anchor", lane.left_run.then_some("start"));
    let (x, attrs, runs) = match cell {
        TableCell::Number(number) if lane.left_run => {
            let prefix = number.prefix.as_deref();
            let runs: Vec<Run> = glyph_tspan(prefix.is_some())
                .into_iter()
                .chain(prefix.map(|prefix| flow(None, prefix)))
                .chain([flow((glyph.is_some() || prefix.is_some()).then_some(SUFFIX_GAP), &padded_digits(number, pad_units))])
                .chain(number.suffix.as_deref().map(|suffix| flow(number.magnitude_suffix.then_some(SUFFIX_GAP), suffix)))
                .collect();
            (lane.left_x, attrs.quick("data-value", number.value.as_str()).quick_some("data-dbt-sort", sort).quick_some("data-dbt-day", day), runs)
        }
        TableCell::Number(number) => {
            let by_anchor = number.by_anchor.as_deref().filter(|_| pooled.is_some());
            let variant = pooled.map_or(0, |pooled| pooled.variant);
            let prefixes = affix_lane(by_anchor, |variants| variants.0.as_deref(), number.prefix.as_deref());
            let suffixes = affix_lane(by_anchor, |variants| variants.1.as_deref(), number.suffix.as_deref());
            let x = first_x(if prefixes.is_empty() { lane.number_x } else { lane.prefix_x });
            let runs: Vec<Run> = glyph_tspan(false)
                .into_iter()
                .chain(prefixes.into_iter().map(|(prefix, mask)| tspan(lane.prefix_x, "end", prefix, mask.map(|mask| (mask, variant)))))
                .chain([tspan(lane.number_x, "end", &padded_digits(number, pad_units), None)])
                .chain(suffixes.into_iter().map(|(suffix, mask)| tspan(lane.suffix_x, "start", suffix, mask.map(|mask| (mask, variant)))))
                .collect();
            (x, attrs.quick("data-value", number.value.as_str()).quick_some("data-dbt-sort", sort).quick_some("data-dbt-day", day), runs)
        }
        TableCell::Null | TableCell::TabularNull => {
            let x = lane.number_x - lane.number_width / 2.0;
            let runs = glyph_tspan(false).into_iter().chain([tspan(x, "middle", d3rs::native::NULL_DISPLAY, None)]).collect();
            (first_x(x), attrs.quick_some("data-dbt-sort", sort).quick_some("data-dbt-day", day), runs)
        }
        TableCell::Date(text) => {
            // layout.rs:`paint_data_rows`: a date is a plain run end-anchored at the lane's number edge, a glyph and a space in front.
            let attrs = Attrs::new()
                .quick("data-dct-role", "table-cell")
                .quick_some("class", class)
                .quick("font-size", font_size.to_string())
                .quick("fill", ink)
                .quick("text-anchor", "end")
                .quick("font-family", faces.numeral.family.as_str())
                .font_features(&faces.numeral.features)
                .quick_some("font-weight", weight)
                .quick_some("font-style", paint.slant.as_deref())
                .quick_some("text-decoration", paint.decoration.as_deref())
                .quick("data-col", col.to_string())
                .quick_some("data-dbt-sort", sort)
                .quick_some("data-dbt-day", day);
            // A date wider than its column is cut like any numeral-face text, less its glyph run.
            let shown = cut(text)?;
            let attrs = attrs.quick_some("data-dbt-full", (shown != *text).then_some(text.as_str()));
            let runs = glyph_run(paint).into_iter().chain([Run::Chars(Chars::new(&shown, Escape::Quick))]).collect();
            return crate::text::node(book, Role::Label, (lane.number_x, y), attrs, runs).map_err(diag::err_internal);
        }
        // layout.rs:`paint_data_rows`: a sentinel beside the numbers of a lane takes the number branch, end-anchored at the lane's edge.
        TableCell::Tabular(text) => {
            let led = glyph.is_some().then_some(SUFFIX_GAP);
            let digits = if lane.left_run { flow(led, text) } else { tspan(lane.number_x, "end", text, None) };
            let runs = glyph_tspan(false).into_iter().chain([digits]).collect();
            (first_x(lane.number_x), attrs.quick_some("data-dbt-sort", sort).quick_some("data-dbt-day", day), runs)
        }
        // layout.rs:`paint_data_rows`: a text cell of a right-aligned date lane ends at the lane's number edge in the body face.
        TableCell::Text(text) if !lane.left_run => {
            let attrs = Attrs::new()
                .quick("data-dct-role", "table-cell")
                .quick_some("class", class)
                .quick("font-size", font_size.to_string())
                .quick("fill", ink)
                .quick("text-anchor", "end")
                .quick("font-family", paint_family(&faces.body.family))
                .font_features(&faces.body.features)
                .quick_some("font-weight", weight)
                .quick_some("font-style", paint.slant.as_deref())
                .quick_some("text-decoration", paint.decoration.as_deref())
                .quick("data-col", col.to_string())
                .quick_some("data-dbt-sort", sort)
                .quick_some("data-dbt-day", day);
            let shown = cut(text)?;
            let attrs = attrs.quick_some("data-dbt-full", (shown != *text).then_some(text.as_str()));
            let runs = glyph_run(paint).into_iter().chain([Run::Chars(Chars::new(&shown, Escape::Quick))]).collect();
            return crate::text::node(book, Role::Label, (lane.number_x, y), attrs, runs).map_err(diag::err_internal);
        }
        TableCell::Text(_) => return Err(diag::err_internal("a text cell in a number lane")),
        TableCell::List(_) => return Err(diag::err_internal("a list cell in a number lane")),
    };
    crate::text::node(book, Role::Label, (x, y), attrs, runs).map_err(diag::err_internal)
}

/// A tipped cell is a data mark of the chart hover runtime: its text carries the card's rows as its `aria-label`, in the chart
/// wire format (the cell's whole text under its column's header, then the column's `tooltip` rows), and sits in a `.role-mark`
/// group of its own. The cell keeps its own `data-dct-role`.
fn tip_attrs(header: &str, whole: &str, extra: &[String]) -> Result<(Attrs, Attrs), Diagnostic> {
    let escaped = |text: &str| escape_semicolons(text, "table cell tooltip");
    let label = std::iter::once(format!("{}: {}", escaped(header)?, escaped(whole)?)).chain(extra.iter().cloned()).collect::<Vec<_>>().join("; ");
    let label = contract::cell_label_attrs(&label).map_err(diag::err_internal)?.without(&["data-dct-role"]);
    Ok((label, contract::mark_group_attrs("text", "tip", false).map_err(diag::err_internal)?))
}

/// The board's font color as a linked cell and a row band paint it: one is required and a color that
/// is no hex is refused.
fn link_ink(color: &str) -> Result<String, Diagnostic> {
    sanitize_color(Some(color))?.ok_or_else(|| diag::err_internal("the board's root font color is empty after the theme cascade"))
}

/// The table as nodes: its root `<svg>`, drawn at the plan's size.
/// How far a textured cell's number ground reaches past its lane on each side, and in from the cell's top and bottom, in px.
const TEXTURE_GROUND_PAD: f64 = 4.0;
/// The library ramp a folded diverging scale draws in: hatch at its low end, dots at its high end, lightest at the middle.
const DIVERGING_RAMP: &str = "hatch-dots";

fn draw(context: &Context, card: &TableCard, book: &FontBook, plan: &Plan) -> Result<(Vec<Node>, Vec<(String, usize)>), Diagnostic> {
    let (style, faces) = (card.style, card.faces);
    let pad = plan.pad;
    // layout.rs:`lay_out`: the card rect only when the table authors a background, reaching back out over the cell's padding
    // (`svg_utils.card_box`) and rounded at the table's border radius; it paints ahead of everything the table draws.
    let background = style.background.as_ref().map(|color| color.as_str()).filter(|color| !color.is_empty() && !color.eq_ignore_ascii_case("transparent")).map(|fill| {
        let (left, right, top, bottom) = card.cell.map_or((0.0, 0.0, 0.0, 0.0), |cell| cell.padding);
        let attrs = Attrs::new().quick("fill", fill).set_if(plan.pool.is_some(), "data-dbt-flow-bg", "");
        Node::new(Role::Chrome, attrs, scene::Shape::Rect { x: -left, y: -top, w: plan.width + left + right, h: plan.height + top + bottom, rx: style.border.radius })
    });
    let mut nodes = Vec::new();
    // The diverging tiles defined so far, by id: each with its first cell.
    let mut textures: Vec<String> = Vec::new();
    let scope = card.cell.map_or_else(|| "table".to_string(), |cell| crate::knockout::placed_scope(cell.id, cell.placement));
    if let Some(title) = &faces.title {
        let attrs = Attrs::new()
            .quick("font-size", title.face.size.to_string())
            .quick("font-style", title.slant.as_str())
            .quick("font-weight", title.face.weight.attr())
            .quick("fill", title.face.color.as_str())
            .quick("font-family", title.face.family.as_str())
            .font_features(&title.face.features)
            .quick("class", "role-title-text")
            .quick("data-authored-kind", "title");
        // layout.rs:`emit_title_band`: the authored title rides along when the drawn lines differ from the cased one.
        let tooltip = (plan.title_lines.lines.join("\n") != title.text).then_some(title.authored.as_str());
        nodes.push(title_text(book, attrs, (plan.outer, plan.outer + plan.title_baseline), crate::text::line_height(title.face.size.trunc()), &plan.title_lines.lines, tooltip)?);
    }
    if let Some(subtitle) = &faces.subtitle {
        // layout.rs:`emit_title_band`: no `font-weight`, and the full text rides along when the drawn lines differ.
        let attrs = Attrs::new()
            .num("font-size", subtitle.face.size)
            .quick("font-style", subtitle.slant.as_str())
            .quick("fill", subtitle.face.color.as_str())
            .quick("font-family", paint_family(&subtitle.face.family))
            .font_features(&subtitle.face.features)
            .quick("class", "role-title-subtitle")
            .quick("data-authored-kind", "subtitle");
        let tooltip = (plan.subtitle_lines.lines.join(" ") != subtitle.text).then_some(subtitle.text.as_str());
        nodes.push(title_text(book, attrs, (plan.outer, plan.outer + plan.subtitle_baseline), crate::text::line_height(subtitle.face.size), &plan.subtitle_lines.lines, tooltip)?);
    }
    if plan.columns.is_empty() {
            nodes.extend(empty_nodes(book, plan, faces)?);
        nodes.splice(0..0, background);
        return Ok((vec![Node::new(Role::Chrome, Attrs::new(), scene::Shape::Svg { extent: Extent { width: plan.width, height: plan.height }, children: nodes })], Vec::new()));
    }
    let header_fill = style.header.background.as_ref().filter(|_| style.header.visible).map(|c| sanitize_color(Some(c.as_str()))).transpose()?.flatten().filter(|c| !c.eq_ignore_ascii_case("transparent"));
    let (body_family, header_family) = (paint_family(&faces.body.family), paint_family(&faces.header.family));
    // layout.rs:`cut_cell`: a numeral-face cell is cut to its column's content area by the body face's advance, and each cut counts
    // against its column for WARN-TABLE-TEXT-TRUNCATED, in first-cut order.
    let cutter = Measurer::of(card, book)?;
    let cuts: std::cell::RefCell<Vec<(String, usize)>> = std::cell::RefCell::new(Vec::new());
    // `width` is the content area less the glyph run, as `cut_cell` takes it.
    let cut_to = |key: &str, width: f64, text: &str| cut_cell(text, width, plan.font_size, &cutter, Some((&cuts, key)));
    // layout.rs:`TableBody::overruns`: a list's value is cut only when it is wider than the column's content area.
    let overruns = |text: &str, content: f64| book.run(text, &Font { family: &body_family, size: plan.font_size, weight: cutter.body_weight, italic: false, features: &[] }).map(|run| run.advance).map(|advance| advance > content).map_err(diag::err_internal);
    // layout.rs:`cut_cell`: the glyph run a cut leaves room for.
    let glyph_width = |paint: &CellPaint| paint.glyph.as_deref().map_or(Ok(0.0), |glyph| cutter.width(&glyph_run_text(Some(glyph)), None, plan.font_size));
    let (body_ink, header_ink) = (faces.body.color.as_str(), faces.header.color.as_str());
    let header_weight = faces.header.weight.attr();
    let mut header = Vec::new();
    if plan.band_rows > 0 {
        let label_offset = book.centered_baseline_offset(&header_family, plan.header_size.trunc()).map_err(diag::err_internal)?;
        let band_face = BandFace { fill: header_fill.as_deref(), ink: header_ink, family: &header_family, features: &faces.header.features, weight: &header_weight, size: plan.header_size };
        let levels = card.table.header_spans.iter().map(|level| level.iter().map(|span| (span.label.as_str(), span.first, span.columns)));
        header.extend(header_bands(book, &band_face, (plan.outer, plan.title_height, plan.view_width - 2.0 * plan.outer, plan.header_height), pad, label_offset, &plan.columns, levels)?);
    }
    if let Some(fill) = &header_fill {
        header.push(Node::rect(Role::Chrome, (plan.outer, plan.leaf_top, plan.content_width, plan.header_height), Attrs::new().quick("fill", fill)));
    }
    let header_rule = &style.header.divider.divider;
    if header_rule.visible && style.header.visible {
        let spans = if style.header.divider.continuous { vec![(plan.outer + pad, plan.outer + plan.content_width - pad)] } else { plan.header_rules.clone() };
        for (x1, x2) in spans {
            header.push(divider(x1, x2, plan.header_rule_y, header_rule.width, header_rule, None)?);
        }
    }
    // layout.rs:`lay_out`: the row-number header sits in the chrome, ahead of the column labels, so the corner pane repaints it.
    let numbers = &style.row_numbers;
    let number_edge = |plan: &Plan| row_number_edge(numbers.align == RowNumberAlign::Right, plan.outer, plan.numbers, list_gutter(card.table), pad);
    if numbers.visible && style.header.visible {
        let (x, anchor) = number_edge(plan);
        let attrs = row_number_attrs("table-header", plan.header_size, Some(header_weight.as_str()), header_ink, anchor, header_family.as_str()).font_features(&faces.header.features);
        header.push(crate::text::plain(book, Role::Label, (x, plan.header_baseline), attrs, numbers.header.as_str()).map_err(diag::err_internal)?);
    }
    // layout.rs:`lay_out`'s `emit_header_labels`: one node per column, so the pinned ones go to the corner pane.
    let mut labels = Vec::new();
    // The index in the drawn column list, the row-number column first.
    let first_col = usize::from(numbers.visible);
    for (col, ((column, &(x, w)), lines)) in card.table.columns.iter().zip(&plan.columns).zip(&plan.header_lines).enumerate() {
        // layout.rs:`lay_out`'s header labels: a right-aligned text column's header stays at the start.
        // A number or date column (but a left run) and an `align: center` column center their header on the cell midpoint.
        let label_width = w - description_slot(column, plan.header_size);
        let (tx, anchor) = if column.align == CellAlign::Center || (column.has_lane() && !column.is_left_run()) { (x + label_width / 2.0, "middle") } else { (x + pad, "start") };
        // layout.rs:`emit_header_labels`: a pooled header the runtime can sort is its whole cell: the group takes the click and
        // the menu's anchor, so its focus ring frames the cell rather than the label's glyphs. A swatch has nothing to sort, and a linked header is no sort control, nor is a spark.
        let sortable = sortable(plan.pool.is_some(), card, column);
        let attrs = Attrs::new()
            .quick("data-dct-role", "table-header")
            .set_if(plan.pool.is_some() && !sortable, "data-col", (col + first_col).to_string())
            .quick("font-size", plan.header_size.to_string())
            .quick("font-weight", header_weight.as_str())
            .quick("fill", header_ink)
            .quick("text-anchor", anchor)
            .quick("font-family", header_family.as_str())
            .font_features(&faces.header.features);
        // layout.rs:`emit_header_labels`: a wrapped header's last line sits on the baseline.
        let label = match lines.lines.as_slice() {
            [line] => crate::text::plain(book, Role::Label, (tx, plan.header_baseline), attrs, line.as_str()).map_err(diag::err_internal)?,
            _ => stacked_lines(book, attrs, (tx, plan.header_baseline - (lines.lines.len() - 1) as f64 * plan.header_line_height), plan.header_line_height, &lines.lines, &CellPaint::default())?,
        };
        // The info mark follows the label's last line; the runtime hangs the sort mark after it.
        let info_size = plan.header_size * INFO_MARK_SCALE;
        let info_x = match (&column.description, lines.lines.last()) {
            (Some(_), Some(last)) => {
                let text = cutter.width(last, Some(column), plan.header_size)?;
                (if anchor == "middle" { tx + text / 2.0 } else { tx + text }) + plan.header_size * INFO_MARK_GAP
            }
            _ => 0.0,
        };
        // layout.rs:`emit_header_labels`: a header the overflow mode cut carries its full text as `<title>`.
        let label = if lines.cut { titled(label, &column.header) } else { label };
        // layout.rs:`emit_header_labels`: a header link wraps the label in an anchor.
        let label = match &column.header_link {
            Some(link) => contract::link(Attrs::new().quick("href", link.href.as_str()), link.open, vec![label]),
            None => label,
        };
        let label = match &column.description {
            Some(description) => Node::group(Role::Chrome, Attrs::new()
                .quick("data-dbt-column-description", description.as_str())
                .quick("data-dbt-column-name", column.header.as_str())
                .quick("data-dbt-column-info-x", info_x.to_string())
                .quick("data-dbt-column-info-y", (plan.header_baseline - plan.header_size * INFO_MARK_CENTER - info_size / 2.0).to_string())
                .quick("data-dbt-column-info-size", info_size.to_string())
                .quick("font-size", plan.header_size.to_string())
                .quick("font-family", header_family.as_str())
                .quick("fill", header_ink), vec![label]),
            None => label,
        };
        if !sortable {
            labels.push(label);
            continue;
        }
        let kind = match column.sort.as_ref().ok_or_else(|| diag::err_internal("a pooled table column carries no sort facts"))?.kind {
            SortKind::Number => "number",
            SortKind::Date => "date",
            SortKind::Text => "text",
        };
        let attrs = Attrs::new().quick("data-col", (col + first_col).to_string()).quick("data-dbt-sortable", "true").quick("data-dbt-sort-type", kind);
        let hit = Node::rect(Role::Chrome, (x, plan.leaf_top, w, plan.header_height), Attrs::new().quick("fill", "transparent"));
        labels.push(Node::group(Role::Chrome, attrs, vec![hit, label]));
    }
    let frozen = plan.scroll.as_ref().and_then(|scroll| scroll.frozen);
    let pinned = frozen.map_or(0, |frozen| frozen.columns);
    let corner: Vec<Node> = header.iter().cloned().chain(labels.drain(..pinned)).collect();
    header.extend(labels);
    let stripe = style.row.stripe.as_ref().and_then(|s| s.color.as_ref()).map(|c| c.as_str());
    // The stripe's color is validated and paints as written (bind.rs:`bind_drawn`).
    stripe.map(|color| sanitize_color(Some(color))).transpose()?;
    let row_rule = &style.row.divider.divider;
    let n_rows = card.table.rows();
    let links = card.table.links.as_ref();
    // A linked table's dividers must not catch the pointer a row band is waiting for.
    let rule_class = links.is_some_and(|links| links.rows.is_some()).then_some("dbt-pointer-inert");
    // layout.rs:`paint_data_rows`: one page's rows, placed from the rows' top and striped by their place on the page. A pooled
    // table (`pool`: the rows a page holds) draws every row once, each carrying what the runtime needs to place it on any page:
    // its own stripe, rule, y and height, and the values it sorts by; the first page shows.
    let pool_open = plan.pool.as_ref().map_or(1, |pool| pool.open);
    // The scroll runtime windows a body that scrolls its rows by each row's place, pooled or not.
    let scrolls_rows = plan.scroll.as_ref().is_some_and(|scroll| scroll.max_y > 0.0);
    let mut paint_rows = |page: std::ops::Range<usize>, pool: Option<usize>, columns: usize| -> Result<Vec<Node>, Diagnostic> {
        // layout.rs:`render_data_rows`: a frozen pane repaints cells the full pass already counted as cut.
        let counted = (columns < card.table.columns.len()).then(|| cuts.borrow().clone());
        // The row each column's `$` and unit suffix anchor on in the opening page: its first number.
        let open = pool.map_or(page.clone(), |per_page| {
            let first = page.start + (pool_open - 1) * per_page;
            first..(first + per_page).min(page.end)
        });
        // A summary or total row prints every symbol itself (bind), so it is never the anchor.
        let roles = &card.table.row_roles;
        let anchors: Vec<Option<usize>> = card.table.columns.iter().map(|column| open.clone().find(|&row| !roles[row].is_summary() && matches!(column.cells[row], TableCell::Number(_)))).collect();
        // layout.rs:`render_data_rows`: a column's scale reads the rows this call paints, so a page has a domain of its own.
        let scaled = card.table.columns.iter().map(|column| column.scale.as_ref().map(|scale| scale.colors(page.clone(), roles))).collect::<Vec<_>>();
        let gaps = gaps_over(roles, page.clone(), plan.summary_gap, pool);
        let mut rows = Vec::new();
        let mut row_y = plan.rows_top;
        for row in page.clone() {
            let local = row - page.start;
            let row_height = plan.row_heights[row];
            // A pooled table's pages share one slot space: each starts afresh.
            let starts_page = local == 0 || pool.is_some_and(|per_page| local.is_multiple_of(per_page));
            row_y = if starts_page { plan.rows_top } else { row_y + plan.row_heights[row - 1] };
            let role = roles[row];
            let is_summary = role.is_summary();
            let next_is_summary = row + 1 < page.end && roles[row + 1].is_summary();
            let row_y = row_y + gaps[local];
            // layout.rs:`paint_data_rows`: the rule's height comes out of the row's own fill, and a page's last row has
            // none. A pooled row can land anywhere, so it always carries its rule; the runtime shows it only where one belongs.
            // A summary or total row has none, and neither has the row above one.
            let rule_hidden = row + 1 == page.end || next_is_summary || pool.is_some_and(|per_page| (local + 1).is_multiple_of(per_page));
            let rule_height = if row_rule.visible && !is_summary && (pool.is_some() || !rule_hidden) { row_rule.width.round_ties_even().max(1.0) } else { 0.0 };
            let mut cells = Vec::new();
            // A pooled row carries its own stripe, hidden on even slots, so the runtime restripes by slot parity wherever the row lands.
            let slot = pool.map_or(local, |per_page| local % per_page);
            if let (Some(fill), true) = (stripe, (slot % 2 == 1 || pool.is_some()) && !is_summary) {
                let attrs = Attrs::new().quick("fill", fill).set_if(pool.is_some(), "data-dbt-stripe", "").set_if(pool.is_some() && slot.is_multiple_of(2), "display", "none");
                cells.push(Node::rect(Role::Chrome, (plan.outer, row_y, plan.content_width, row_height - rule_height), attrs));
            }
            // layout.rs:`paint_data_rows`: a role's background fills the row; its divider is one line above a summary row and two,
            // a pixel apart, above a total row (a total that opens the page hangs them below it, under the header rule).
            let theme = match role {
                RowRole::Value => None,
                RowRole::Summary => Some(&style.row.roles.summary),
                RowRole::Total => Some(&style.row.roles.total),
            };
            if let Some(theme) = theme {
                if let Some(fill) = theme.background.as_ref().map(|c| sanitize_color(Some(c.as_str()))).transpose()?.flatten() {
                    cells.push(Node::rect(Role::Chrome, (plan.outer, row_y, plan.content_width, row_height - rule_height), Attrs::new().quick("fill", fill)));
                }
                let line = &theme.divider;
                if line.visible {
                    let thickness = line.width.trunc().max(1.0);
                    let edge = if role == RowRole::Total && local == 0 { row_y + row_height } else { row_y };
                    let ys = if role == RowRole::Total { vec![edge - thickness - 1.0 - thickness, edge - thickness] } else { vec![row_y - thickness] };
                    for y in ys {
                        cells.push(divider(plan.outer + pad, plan.outer + plan.content_width - pad, y, thickness, line, None)?);
                    }
                }
            }
            // layout.rs:`paint_data_rows`' `row_font_weight`: a summary or total row weighs what its role's font says, a total
            // falling back to the summary's, else 500; a cell's own weight (a rule's, the column's) comes first.
            let row_weight = is_summary.then(|| {
                let weight = |role: &board_model::style::table::TableRowRoleStyle| role.font.as_ref().and_then(|font| font.weight.as_ref()).map(bind::table::css_weight).filter(|css| bind::table::VALID_FONT_WEIGHTS.contains(&css.as_str()));
                let own = weight(theme.expect("a summary row has a role theme"));
                own.or_else(|| if role == RowRole::Total { weight(&style.row.roles.summary) } else { None }).unwrap_or_else(|| "500".to_string())
            });
            // layout.rs:`paint_data_rows`: the row's link is one transparent band over the whole row, drawn before its
            // cells, which then stay out of its pointer's way.
            let band = links.and_then(|links| links.rows.as_ref()).and_then(|rows| rows[row].as_ref());
            if let Some(band) = band {
                let ink = link_ink(&faces.link_ink)?;
                let rect = Node::rect(Role::Chrome, (plan.outer + plan.numbers, row_y, plan.content_width - plan.numbers, row_height), Attrs::new().quick("class", "dbt-table-row-link").quick("fill", "transparent").quick("style", format!("--dbt-link: {ink}")));
                let attrs = Attrs::new().quick("href", band.link.href.as_str()).quick("aria-label", band.label.as_str());
                cells.push(contract::link(attrs, band.link.open, vec![rect]));
            }
            let inert = band.map(|_| "dbt-pointer-inert");
            // layout.rs:`paint_data_rows`: a row's one-line cells sit where they do with its lists shut, whether they are open or not.
            let shut_height = plan.lists.shut_height(row, row_height);
            // layout.rs:`paint_data_rows`' `row_text_baseline`: body cells top-align, every cell's first line on the first baseline of
            // the row's tallest wrapped block, which stays centered in the row; a row with no wrapped block keeps its one-line baseline.
            let text_y = row_y
                + match plan.cell_lines.iter().filter_map(|cells| cells[row].as_ref().map(Vec::len)).max() {
                    Some(lines) => (shut_height - lines as f64 * plan.line_height) / 2.0 + plan.font_size,
                    None => shut_height / 2.0 + style.text_baseline_offset,
                };
            cells.extend(plan.lists.chevrons(row, (plan.outer, text_y), plan.font_size, body_ink));
            // layout.rs:`paint_data_rows`: the index counts data rows across pages; a summary or total row leaves it blank.
            if numbers.visible && !is_summary {
                let (x, anchor) = number_edge(plan);
                let attrs = row_number_attrs("table-cell", plan.font_size, Some(faces.body.weight.attr().as_str()).filter(|weight| *weight != "400"), numbers.font.color.as_str(), anchor, faces.numeral.family.as_str())
                    .font_features(&faces.numeral.features)
                    .quick("data-col", "0")
                    .set_if(pool.is_some(), "data-dbt-row-number", "");
                cells.push(crate::text::plain(book, Role::Label, (x, text_y), attrs, (plan.ranks[row] + 1).to_string().as_str()).map_err(diag::err_internal)?);
            }
            // layout.rs:`paint_data_rows`'s `only_leading`: the frozen pane repaints the row's stripe, band and rules
            // with the pinned columns' cells alone.
            for (col, (column, &(x, w))) in card.table.columns.iter().zip(&plan.columns).enumerate().take(columns) {
                // `paint_data_rows` raises a swatch or spark cell's error as it paints the cell: row by row, the first bad one.
                if let Some(Some(flaw)) = column.flaws.get(row) {
                    return Err(flaw.clone());
                }
                if column.swatch {
                    // layout.rs:`paint_data_rows`: the square sits 4px in from the column, centered on the row's first line (`first_line_mid`).
                    // A pattern key draws at its own size with square corners, centered where the square would be.
                    let fill = column.cells[row].text();
                    let (w, h, rx) = if library::is_key(&fill) { (library::KEY_W, library::KEY_H, 0.0) } else { (SWATCH_SIZE, SWATCH_SIZE, 3.0) };
                    let square = Node::new(Role::Mark { layer: 0, series: None, datum: Some(row) }, Attrs::new().quick("fill", fill), scene::Shape::Rect { x: 0.0, y: 0.0, w, h, rx });
                    cells.push(Node::group(Role::Chrome, Attrs::new().quick_some("class", inert), vec![square]).translate((x + 4.0 + (SWATCH_SIZE - w) / 2.0).round_ties_even(), text_y - style.text_baseline_offset - h / 2.0));
                    continue;
                }
                // layout.rs:`paint_data_rows`: a spark cell with a mark draws it ahead of the fill and the link, the mark centered on the
                // row's first line (`first_line_mid`) but sized by the nominal row height. A cell with no mark draws its text.
                let mark_lane = plan.lanes[col].as_ref().and_then(|lane| lane.mark);
                // A null leaves both lanes of a `spark.value` column blank; a summary row's cell keeps its value.
                if mark_lane.is_some() && column.cells[row] == TableCell::Null && !card.table.row_roles[row].is_summary() {
                    continue;
                }
                if let Some((spark, Some(mark))) = column.spark.as_ref().map(|spark| (spark, &spark.marks[row])) {
                    let cell_width = mark_lane.map_or(w, |(_, lane_w)| lane_w + 2.0 * SPARK_CELL_PADDING);
                    let size = spark::size(spark.width, spark.height, spark.column, &style.spark, cell_width, plan.row_height);
                    let shapes = spark::marks(mark, size, &style.spark, row)?;
                    if !shapes.is_empty() {
                        // The narrow `column` mark centers under its header on a lane column, else sits at the cell padding;
                        // every other mark fills the cell from 4px in. A `spark.value` column's mark fills its own lane.
                        let spark_x = match (mark_lane, spark.column, column.has_lane()) {
                            (Some((lane_x, lane_w)), true, _) => (lane_x + (lane_w - size.0) / 2.0).round_ties_even(),
                            (Some((lane_x, _)), false, _) => lane_x.round_ties_even(),
                            (None, true, true) => (x + (w - size.0) / 2.0).round_ties_even(),
                            (None, true, false) => (x + pad).round_ties_even(),
                            (None, false, _) => (x + 4.0).round_ties_even(),
                        };
                        cells.push(Node::group(Role::Chrome, Attrs::new().quick_some("class", inert), shapes).translate(spark_x, text_y - style.text_baseline_offset - size.1 / 2.0));
                    }
                    // The value's own lane still paints its text.
                    if mark_lane.is_none() {
                        continue;
                    }
                }
                // layout.rs:`paint_data_rows`: the fill rect is drawn before the text, over the row's stripe, and a swatch
                // column (above) never reaches it; the column's `font` color and weight replace the body's.
                let scaled_paint;
                let paint = match &scaled[col] {
                    Some(colors) => {
                        // A cell's palette error is raised where the cell paints, after the flaws of the cells before it.
                        scaled_paint = column.paint[row].scaled(colors[row - page.start].as_ref().map_err(Clone::clone)?);
                        &scaled_paint
                    }
                    None => &column.paint[row],
                };
                if let Some(fill) = &paint.background {
                    cells.push(Node::rect(Role::Chrome, (x, row_y, w, row_height - rule_height), Attrs::new().quick("fill", fill.as_str()).quick_some("class", inert)));
                    // A folded diverging scale's cell: its step of the diverging ramp drawn over the fill, its straight edges crisp, and
                    // the number on a ground of the fill across the column's lane. Over dots the ground takes the bar labels' knockout:
                    // the tile's phase frames it, and each dot it touches is covered whole.
                    if let Some((step, ink)) = &paint.texture {
                        let steps = 2 * bind::color_scale::DIVERGING_SIDE_STEPS;
                        let tile = &crate::pattern::library::shipped()
                            .ramps
                            .get(DIVERGING_RAMP)
                            .and_then(|ramp| ramp.get(&steps.to_string()))
                            .and_then(|ramp| ramp.get(*step))
                            .ok_or_else(|| diag::err_internal(format!("the pattern library has no {DIVERGING_RAMP} step {step} of {steps}")))?
                            .tile;
                        let height = row_height - rule_height;
                        let ground = plan.lanes[col].as_ref().and_then(|lane| lane.extent).map(|(x1, x2)| {
                            let (inset, room) = (TEXTURE_GROUND_PAD, TEXTURE_GROUND_PAD.min(height / 4.0));
                            scene::Bounds { x1: x1 - inset, y1: row_y + room, x2: x2 + inset, y2: row_y + height - room }
                        });
                        // A cell has no outline for a cover to stay inside: grown by the half seam `dot_covers` holds back.
                        let half = crate::pattern::STACK_EDGE_W / 2.0;
                        let mark = scene::Bounds { x1: x - half, y1: row_y - half, x2: x + w + half, y2: row_y + height + half };
                        let knockout = ground.as_ref().zip(crate::pattern::Lattice::of(tile)).map(|(ground, lattice)| lattice.seat((0.0, 0.0), ground, &mark, ground, None));
                        let base = format!("{scope}-{}-diverge-{step}", ink.trim_start_matches('#'));
                        let id = knockout.as_ref().map_or_else(|| base.clone(), |(shift, _)| crate::pattern::phased_id(&base, *shift));
                        if !textures.contains(&id) {
                            let node = crate::pattern::tile_node(&id, &id, tile, ink, "none");
                            let node = match &knockout {
                                Some((shift, _)) => crate::pattern::phased_node(&node, &id, *shift)?,
                                None => node,
                            };
                            cells.push(Node::new(Role::Chrome, Attrs::new(), scene::Shape::Defs(vec![node])));
                            textures.push(id.clone());
                        }
                        cells.push(Node::rect(Role::Chrome, (x, row_y, w, height), Attrs::new().quick("fill", format!("url(#{id})")).quick("shape-rendering", "crispEdges").quick("pointer-events", "none").quick_some("class", inert)));
                        if let Some(g) = &ground {
                            cells.push(Node::rect(Role::Chrome, (g.x1, g.y1, g.x2 - g.x1, g.y2 - g.y1), Attrs::new().quick("fill", fill.as_str()).quick("shape-rendering", "crispEdges").quick("pointer-events", "none").quick_some("class", inert)));
                        }
                        if let Some((_, dots)) = &knockout {
                            cells.extend(crate::plot::bar_labels::dot_covers(dots, &mark, fill));
                        }
                    }
                }
                // layout.rs:`paint_data_rows`: a cell's own link wraps its text in an anchor and a `color` group; the link
                // color replaces the body's unless the column authors an ink (one a row may leave empty), and a linked cell weighs 500 unless the column does.
                let cell_link: Option<&CellLink> = links.and_then(|links| links.cells[col][row].as_ref());
                let ink = match (&paint.ink, cell_link) {
                    (Some(ink), _) => Cow::Borrowed(ink.as_str()),
                    (None, Some(_)) if !paint.ink_authored => Cow::Owned(link_ink(&faces.link_ink)?),
                    (None, Some(_)) | (None, None) => Cow::Borrowed(body_ink),
                };
                let ink = &*ink;
                // The SVG default 400 is left unwritten.
                let body_weight = Some(faces.body.weight.attr()).filter(|weight| weight != "400");
                let row_weight = row_weight.as_deref();
                let weight = paint.weight.as_deref().or(row_weight).or(cell_link.map(|_| "500")).or(body_weight.as_deref());
                let class = if cell_link.is_some() { Some("dbt-table-link-text") } else { band.map(|_| "dbt-table-cell-inert") };
                let tip = column.tips.get(row).and_then(Option::as_ref).map(|extra| tip_attrs(&column.header, &column.cells[row].text(), extra)).transpose()?;
                let wrap = |text: Node| {
                    let text = match &tip {
                        Some((label, _)) => Node { attrs: text.attrs.without(&["data-dbt-full"]).extend(label.clone()), ..text },
                        None => text,
                    };
                    let text = match cell_link {
                        None => text,
                        Some(link) => {
                            let group = Node::group(Role::Chrome, Attrs::new().quick("class", "dbt-table-link").quick("style", format!("color: {ink}")), vec![text]);
                            contract::link(Attrs::new().quick("href", link.href.as_str()), link.open, vec![group])
                        }
                    };
                    match &tip {
                        Some((_, mark)) => Node::group(Role::Chrome, mark.clone(), vec![text]),
                        None => text,
                    }
                };
                // A null in a date column has no lane: it paints in the body face at the column's midpoint.
                // layout.rs:`render_data_rows`: `symbol_mode: anchors` anchors the symbols on each page's own first value, so the
                // page's first number paints the symbols the table's first one does.
                let cell = match &column.cells[row] {
                    TableCell::Number(number) if pool.is_none() && anchors[col] == Some(row) => std::borrow::Cow::Owned(TableCell::Number(number.anchored())),
                    cell => std::borrow::Cow::Borrowed(cell),
                };
                // layout.rs:`paint_data_rows`: a pooled cell carries the raw value and day the runtime sorts and filters by, and a
                // number which anchor variants paint its affixes.
                let pooled = pool.map(|_| -> Result<PoolCell, Diagnostic> {
                    let sort = column.sort.as_ref().ok_or_else(|| diag::err_internal("a pooled table column carries no sort facts"))?;
                    Ok(PoolCell { variant: usize::from(anchors[col] == Some(row)), sort: sort.keys[row].as_deref(), day: sort.days.get(row).and_then(Option::as_deref) })
                });
                let pooled = pooled.transpose()?;
                // layout.rs:`paint_data_rows`' `null_body_font`: a null of a number or date column that authors no format has no lane and paints
                // its dash in the body face with the cell's ink alone: no rule weight, slant or decoration, no link weight (a formatted
                // column's null is a `TabularNull`, which keeps the lane).
                let bare = CellPaint::default();
                let bare_null = *cell == TableCell::Null && plan.lanes[col].is_some();
                let (weight, paint) = if bare_null { (row_weight.or(body_weight.as_deref()), &bare) } else { (weight, paint) };
                // A date of a centered lane column takes the text branch, whose `center` arm comes before the lane's edge.
                let centered_date = matches!(*cell, TableCell::Date(_)) && column.align == CellAlign::Center;
                let lane = plan.lanes[col].as_ref().filter(|_| !bare_null && !centered_date);
                if let Some(lane) = lane {
                    // A detached summary's prefix, and its glyph with it, hugs the cell's own digits instead of the body's lane.
                    let detached_lane;
                    let lane = match lane.detached[row] {
                        Some(own) => {
                            let prefix_x = lane.number_x - own - SUFFIX_GAP;
                            detached_lane = Lane { prefix_x, glyph_x: lane.glyph_x - (lane.prefix_x - prefix_x), detached: Vec::new(), ..lane.clone() };
                            &detached_lane
                        }
                        None => lane,
                    };
                    let cut = |text: &str| cut_to(&column.key, w - 2.0 * pad - glyph_width(paint)?, text);
                    cells.push(wrap(lane_cell(book, &cell, lane, plan.pad_units.as_ref(), (text_y, col + first_col, plan.font_size), faces, (ink, weight, class), pooled.as_ref(), paint, &cut)?));
                    continue;
                }
                // layout.rs:`paint_data_rows`: a text cell has no lane, so `align` alone moves it.
                // A null paints its dash centered whatever the column's alignment (`NULL_DISPLAY`'s lane).
                let (tx, anchor) = match (&*cell, column.align) {
                    (TableCell::Null | TableCell::TabularNull, _) | (_, CellAlign::Center) => (x + w / 2.0, "middle"),
                    (_, CellAlign::Right) => (x + w - pad, "end"),
                    (_, CellAlign::Left) => (x + pad + card.indent(col, row), "start"),
                };
                // layout.rs:`paint_data_rows`: a list opens downward from the row's one-line baseline, each value cut to the column
                // like any one-line cell.
                if let TableCell::List(items) = &*cell {
                    let attrs = Attrs::new()
                        .quick_some("class", class)
                        .quick("font-size", plan.font_size.to_string())
                        .quick("fill", ink)
                        .quick("text-anchor", anchor)
                        .quick("font-family", body_family.as_str())
                        .font_features(&faces.body.features)
                        .quick_some("font-weight", weight)
                        .quick_some("font-style", paint.slant.as_deref())
                        .quick_some("text-decoration", paint.decoration.as_deref())
                        .quick("data-col", (col + first_col).to_string());
                    let lines = items.iter().map(|item| if overruns(item, w - 2.0 * pad)? { cut_to(&column.key, w - 2.0 * pad, item) } else { Ok(item.clone()) }).collect::<Result<Vec<String>, Diagnostic>>()?;
                    cells.push(wrap(list::text(book, attrs, (tx, text_y), plan.line_height, &lines, plan.lists.hides(row), pooled.as_ref().and_then(|pooled| pooled.sort)).map_err(diag::err_internal)?));
                    continue;
                }
                let numeral = matches!(*cell, TableCell::Tabular(_) | TableCell::TabularNull | TableCell::Date(_));
                let attrs = Attrs::new()
                    .quick("data-dct-role", "table-cell")
                    .quick_some("class", class)
                    .quick("font-size", plan.font_size.to_string())
                    .quick("fill", ink)
                    .quick("text-anchor", anchor)
                    .quick("font-family", if numeral { faces.numeral.family.as_str() } else { body_family.as_str() })
                    .font_features(if numeral { &faces.numeral.features } else { &faces.body.features })
                    .quick_some("font-weight", weight)
                    .quick_some("font-style", paint.slant.as_deref())
                    .quick_some("text-decoration", paint.decoration.as_deref())
                    .quick("data-col", (col + first_col).to_string())
                    .quick_some("data-dbt-sort", pooled.as_ref().and_then(|pooled| pooled.sort))
                    .quick_some("data-dbt-day", pooled.as_ref().and_then(|pooled| pooled.day));
                // layout.rs:`paint_data_rows`: a wrapped block is centered in its grown row, its first baseline
                // a font size under the block's top.
                let Some(lines) = &plan.cell_lines[col][row] else {
                    // layout.rs:`paint_data_rows`: a numeral-face cell is cut, less the glyph run, and the host reveals its whole text on hover.
                    let whole = cell.text();
                    let shown = if plan.cuts[col][row] || matches!(*cell, TableCell::Tabular(_) | TableCell::Date(_)) { cut_to(&column.key, w - 2.0 * pad - glyph_width(paint)? - card.indent(col, row), &whole)? } else { whole.to_string() };
                    let attrs = attrs.quick_some("data-dbt-full", (shown != *whole).then_some(&*whole));
                    let mut runs: Vec<Run> = glyph_run(paint).into_iter().collect();
                    runs.push(Run::Chars(Chars::new(shown.as_str(), Escape::Quick)));
                    cells.push(wrap(crate::text::node(book, Role::Label, (tx, text_y), attrs, runs).map_err(diag::err_internal)?));
                    continue;
                };
                // A wrapped cell the line limit cut carries its whole text, and counts when the author set the limit.
                let attrs = attrs.quick_some("data-dbt-full", plan.cuts[col][row].then(|| cell.text()));
                if plan.warned_cuts[col][row] {
                    count_cut(&cuts, &column.key);
                }
                cells.push(wrap(stacked_lines(book, attrs, (tx, text_y), plan.line_height, lines, paint)?));
            }
            if rule_height > 0.0 {
                let rule = divider(plan.outer + pad, plan.outer + plan.content_width - pad, row_y + row_height - rule_height, rule_height, row_rule, rule_class)?;
                if pool.is_some() {
                    cells.push(Node::group(Role::Chrome, Attrs::new().quick("data-dbt-row-rule", "").set_if(rule_hidden, "display", "none"), vec![rule]));
                } else {
                    cells.push(rule);
                }
            }
            let attrs = Attrs::new()
                .quick("class", "dbt-table-row")
                .quick("data-dbt-row", row.to_string())
                .set_if(pool.is_some_and(|per_page| local / per_page != pool_open - 1), "display", "none")
                .quick_some("data-dbt-row-role", is_summary.then(|| if role == RowRole::Total { "total" } else { "summary" }))
                .num_some("data-dbt-y", (pool.is_some() || scrolls_rows).then_some(row_y))
                .num_some("data-dbt-h", (pool.is_some() || scrolls_rows).then_some(row_height))
                .num_some("data-dbt-h-open", plan.lists.open_height(row, row_height));
            rows.push(Node::group(Role::Chrome, attrs, cells));
        }
        if let Some(counted) = counted {
            *cuts.borrow_mut() = counted;
        }
        Ok(rows)
    };
    // layout.rs:`lay_out`'s static multi-page loop: each page's rows and pager sit in one toggle group, or, when the table
    // scrolls, the rows in the pane and the pager in `tail`, in groups of their own that `table_pagination.js` flips together.
    // layout.rs:`lay_out`'s `frozen_tree`: the pinned columns' rows are painted a second time, into their own pane.
    let all_columns = card.table.columns.len();
    // layout.rs:`lay_out`'s `scroll_drawn`: a scrolling body draws its data rows and hangs the pinned summary rows under it.
    let drawn_rows = n_rows - plan.pinned.as_ref().map_or(0, |pinned| pinned.rows);
    let ranks = &plan.ranks;
    let cut = pager_cut(card, plan, book)?;
    let mut frozen_rows = frozen.map(|_| Vec::new());
    // Under the page runtime a pool draws every row once and a pager per page, and a live page draws the page it opens on.
    let (rows, tail) = match (&plan.pool, &plan.paged) {
        (Some(pool), _) => {
            let mut tail = Vec::new();
            // The pager of a page that is not the open one is hidden; the compact one shows until the runtime has filtered.
            let pager = |id: String, hidden: bool, nodes: &[Node]| Node::group(Role::Chrome, Attrs::new().quick("data-dbt-pager", id).set_if(hidden, "display", "none"), nodes.to_vec());
            let (pagers, compact) = if pool.paginated { pager::pool_pagers(&style.paginator, &body_family, book, &pager::PoolView { id: &pool.id, width: plan.width, padding: plan.outer, y: plan.pager_y, per_page: pool.per_page, ranks, open: pool.open, cut })? } else { (Vec::new(), Vec::new()) };
            for (index, nodes) in pagers.iter().enumerate() {
                tail.push(pager((index + 1).to_string(), index + 1 != pool.open, nodes));
            }
            if !compact.is_empty() {
                tail.push(pager("compact".to_string(), !pagers.is_empty(), &compact));
            }
            let rows = paint_rows(0..drawn_rows, Some(pool.page_rows), all_columns)?;
            if let Some(frozen) = frozen {
                frozen_rows = Some(paint_rows(0..drawn_rows, Some(pool.page_rows), frozen.columns)?);
            }
            (rows, tail)
        }
        (None, None) => {
            // layout.rs:`lay_out` paints the full pass first, so its bad cell is raised before the frozen pane's.
            let rows = paint_rows(0..drawn_rows, None, all_columns)?;
            if let Some(frozen) = frozen {
                frozen_rows = Some(paint_rows(0..drawn_rows, None, frozen.columns)?);
            }
            (rows, Vec::new())
        }
        (None, Some(paged)) if paged.live => {
            let open_rows = (paged.open - 1) * paged.per_page..(paged.open * paged.per_page).min(n_rows);
            // layout.rs:`lay_out`'s live branch: the page the render shows, its pager committing the variable it names.
            let pages = n_rows.div_ceil(paged.per_page) as i64;
            let pager = pager::controls(&style.paginator, &body_family, book, (paged.open as i64, pages, pages), &format!("{}_page", paged.id), (plan.width, plan.pager_y, plan.outer), (ranks[open_rows.start] + 1, ranks[open_rows.end], ranks[n_rows]), false, true, cut)?;
            let rows = paint_rows(open_rows.clone(), None, all_columns)?;
            if let Some(frozen) = frozen {
                frozen_rows = Some(paint_rows(open_rows, None, frozen.columns)?);
            }
            (rows, pager)
        }
        (None, Some(paged)) => {
            let group = |page: usize, content: Vec<Node>| {
                let shown = if page == paged.open { "display:" } else { "display:none" };
                Node::group(Role::Chrome, Attrs::new().quick("class", "dbt-table-page").quick("data-dbt-table-page", paged.id.as_str()).quick("data-page", page.to_string()).quick("style", shown), content)
            };
            let (mut rows, mut tail) = (Vec::new(), Vec::new());
            let pagers = page_pagers(card, book, &paged.id, paged.per_page, (&plan.row_heights, ranks), (plan.width, plan.rows_top, plan.bar_band, plan.outer), cut)?;
            for (index, pager) in pagers.iter().enumerate() {
                let range = index * paged.per_page..((index + 1) * paged.per_page).min(n_rows);
                let page = paint_rows(range.clone(), None, all_columns)?;
                if plan.scroll.is_some() {
                    if let (Some(frozen), Some(pinned_rows)) = (frozen, frozen_rows.as_mut()) {
                        pinned_rows.push(group(index + 1, paint_rows(range, None, frozen.columns)?));
                    }
                    rows.push(group(index + 1, page));
                    tail.push(group(index + 1, pager.clone()));
                } else {
                    tail.push(group(index + 1, page.into_iter().chain(pager.iter().cloned()).collect()));
                }
            }
            tail.push(script(table_pagination_script()));
            (rows, tail)
        }
    };
    let children = match &plan.scroll {
        Some(scroll) => {
            let scroll_pager = scroll.rows.as_ref().map(|rows| scroll_pager(card, book, plan, scroll, rows, plan.runtime, cut)).transpose()?;
            // layout.rs:`lay_out`'s `pinned_tree`: the summary rows hang under the viewport, outside the panes.
            let pinned_rows = plan
                .pinned
                .as_ref()
                .map(|pinned| Ok::<_, Diagnostic>(Node::group(Role::Chrome, Attrs::new().quick("data-dbt-pinned", scroll.id.as_str()), paint_rows(drawn_rows..n_rows, plan.pool.as_ref().map(|pool| pool.page_rows), all_columns)?).translate(0.0, pinned.y)))
                .transpose()?;
            // The frozen edge starts at the table's top: a filled or banded header's, else its labels' capitals.
            let edge_top = if header_fill.is_some() || plan.band_rows > 0 || !style.header.visible {
                plan.title_height
            } else {
                let lines = plan.header_lines.iter().map(|header| header.lines.len()).max().unwrap_or(1);
                let cap = book.cap_height_em(measure::stand_in_family(&header_family)).map_err(diag::err_internal)? * plan.header_size;
                (plan.header_baseline - (lines - 1) as f64 * plan.header_line_height - cap).floor()
            };
            let mut content: Vec<Node> = nodes.into_iter().chain(scroll_panes(card, plan, scroll, Panes { header, corner, rows, frozen: frozen_rows }, edge_top)).chain(pinned_rows).chain(scroll_pager).chain(tail).collect();
            // layout.rs:`lay_out`'s `embed_table_scroll_script`: a host that ships the page runtime binds the panes itself.
            if !plan.runtime {
                content.push(script(table_scroll_script()));
            }
            pool_root(context, card, book, plan, cut, content)?
        }
        None => pool_root(context, card, book, plan, cut, nodes.into_iter().chain(header).chain(rows).chain(tail).collect())?,
    };
    let children = background
        .into_iter()
        .chain(children)
        .chain(empty_nodes(book, plan, faces)?)
        .collect();
    // layout.rs:`lay_out`'s clip: only columns past the slot paint outside it.
    let children = match card.cell {
        Some(cell) if plan.clip => clipped(plan, &cell, children),
        _ => children,
    };
    Ok((vec![Node::new(Role::Chrome, Attrs::new(), scene::Shape::Svg { extent: Extent { width: plan.width, height: plan.height }, children })], cuts.into_inner()))
}

/// layout.rs:`pool_runtime_words`: the words `table_runtime.js` prints, by the last segment of their `controls.*` catalog id.
/// The page has no catalog, so a pool's root carries them in the board's language; the page range keeps its placeholders.
const POOL_RUNTIME_WORDS: [&str; 20] = [
    "sort_text_ascending",
    "sort_text_descending",
    "sort_number_ascending",
    "sort_number_descending",
    "sort_date_ascending",
    "sort_date_descending",
    "clear_sort",
    "search",
    "search_values",
    "select_all",
    "clear",
    "filter_by_range",
    "filter_by_values",
    "previous_month",
    "next_month",
    "calendar_header",
    "calendar_day",
    "page_range",
    "rows_shown",
    "clear_filters",
];

fn pool_runtime_words(cut: Option<pager::PagerCut>) -> Result<String, Diagnostic> {
    let mut words = serde_json::Map::new();
    for word in POOL_RUNTIME_WORDS {
        if word == "page_range" {
            let text = pager::range_text("{first}", "{last}", "{total}", cut, cut.is_some_and(|cut| cut.note_fits))?;
            words.insert(word.to_string(), serde_json::Value::String(text));
            continue;
        }
        let args: &[(&str, &str)] = match word {
            "calendar_header" => &[("month", "{month}"), ("year", "{year}")],
            "rows_shown" => &[("shown", "{shown}"), ("total", "{total}")],
            "calendar_day" => &[("weekday", "{weekday}"), ("day", "{day}"), ("month", "{month}"), ("year", "{year}")],
            _ => &[],
        };
        words.insert(word.to_string(), serde_json::Value::String(display_text::language::tr(&format!("controls.{word}"), None, args)?));
    }
    Ok(serde_json::Value::Object(words).to_string())
}

/// layout.rs:`calendar_time_locale`: the month and day names and first weekday a date column's calendar prints.
fn calendar_time_locale(context: &Context) -> Result<String, Diagnostic> {
    let locale = &context.time_locale;
    Ok(serde_json::json!({
        "months": locale.months,
        "days": locale.days,
        "shortDays": locale.short_days,
        "weekStart": context.week_start,
    })
    .to_string())
}

/// The room the runtime's filter note keeps clear of the text on its line.
const FILTER_NOTE_GAP: f64 = 12.0;
/// The `dx` the runtime opens between the note's count and its clear action.
const FILTER_NOTE_DX: f64 = 10.0;

/// The baseline of the first title or subtitle line (title lines first) that leaves room for the widest filter note, and
/// whether the note is the full form; with no such line, the baseline of the line with the most room, short.
fn filter_note_line(card: &TableCard, book: &FontBook, plan: &Plan) -> Result<(f64, bool), Diagnostic> {
    let faces = card.faces;
    let measure_in = |text: &str, face: &Face, (size, italic): (f64, bool)| {
        let family = paint_family(&face.family);
        book.run(text, &face.font_in(&family, size, italic)?).map(|run| run.advance).map_err(diag::err_internal)
    };
    // The note paints no `font-weight` or `font-style` (`pool_root`): it is measured upright at the default weight, not the subtitle's.
    let note_in = |text: &str| {
        let family = paint_family(&faces.filters.family);
        book.run(text, &Font { family: &family, size: faces.filters.size, weight: Some(400.0), italic: false, features: &faces.filters.features }).map(|run| run.advance).map_err(diag::err_internal)
    };
    let total = plan.ranks.last().expect("a pooled table has a rank per row and one past").to_string();
    let count = display_text::language::tr("controls.rows_shown", None, &[("shown", total.as_str()), ("total", total.as_str())])?;
    let clear = display_text::language::tr("controls.clear_filters", None, &[])?;
    let need = note_in(&count)? + note_in(&clear)? + FILTER_NOTE_DX + FILTER_NOTE_GAP;
    let limit = plan.width - 2.0 * plan.outer;
    let title = faces.title.as_ref().map(|title| (&plan.title_lines, &title.face, (title.face.size.trunc(), title.slant == "italic"), plan.title_baseline));
    let subtitle = faces.subtitle.as_ref().map(|subtitle| (&plan.subtitle_lines, &subtitle.face, (subtitle.face.size, subtitle.slant == "italic"), plan.subtitle_baseline));
    let mut roomiest = (f64::NEG_INFINITY, 0.0);
    for (lines, face, (size, italic), first) in title.into_iter().chain(subtitle) {
        for (i, line) in lines.lines.iter().enumerate() {
            let (room, baseline) = (limit - measure_in(line, face, (size, italic))?, plan.outer + first + i as f64 * (size + 2.0));
            if room >= need {
                return Ok((baseline, true));
            }
            if room > roomiest.0 {
                roomiest = (room, baseline);
            }
        }
    }
    Ok((roomiest.1, false))
}

/// layout.rs:`lay_out`'s pool root: the group naming the table, its open page and where its rows sit, which the page runtime
/// reads to sort, filter and page the rows it pools; a table with no pool is its content.
fn pool_root(context: &Context, card: &TableCard, book: &FontBook, plan: &Plan, cut: Option<pager::PagerCut>, mut content: Vec<Node>) -> Result<Vec<Node>, Diagnostic> {
    let Some(pool) = &plan.pool else { return Ok(content) };
    // The runtime fills this empty target with "n of N rows × Clear filters" while a filter is on: at the card's right content
    // edge, in the subtitle's face, on the first title or subtitle line with room for it. An untitled table has no title line to hold it.
    if card.faces.title.is_some() {
        let filters = &card.faces.filters;
        let (baseline, full) = filter_note_line(card, book, plan)?;
        let attrs = Attrs::new()
            .quick("data-dbt-filter-note", if full { "" } else { "short" })
            .quick("display", "none")
            .quick("text-anchor", "end")
            .quick("font-size", filters.size.to_string())
            .quick("fill", filters.color.as_str())
            .quick("font-family", paint_family(&filters.family))
            .font_features(&filters.features);
        content.push(crate::text::plain(book, Role::Label, (plan.width - plan.outer, baseline), attrs, "").map_err(diag::err_internal)?);
    }
    let days = card.table.columns.iter().any(|column| column.sort.as_ref().is_some_and(|sort| sort.kind == SortKind::Date));
    // The runtime keeps the header marks' ink above this edge: the rule's top, or the header cell's bottom when no rule is drawn.
    let header = &card.style.header;
    let header_rule = if header.visible && header.divider.divider.visible { plan.header_rule_y } else { plan.leaf_top + plan.header_height };
    let attrs = Attrs::new()
        .quick("data-dbt-table", pool.id.as_str())
        .quick("data-dbt-header-rule", header_rule.to_string())
        .quick("data-dbt-page-rows", pool.page_rows.to_string())
        .quick("data-dbt-page", pool.open.to_string())
        .quick("data-dbt-rows-y", plan.rows_top.to_string())
        .quick("data-dbt-rows-end", pool.rows_end.to_string())
        .quick_some("data-dbt-rows-slack", pool.slack.map(|slack| slack.to_string()))
        .quick_some("data-dbt-rows-end-max", pool.rows_end_max.map(|end| end.to_string()))
        .quick("data-dbt-summary-gap", plan.summary_gap.to_string())
        .quick("data-dbt-language", pool_runtime_words(cut)?)
        .quick_some("data-dbt-time-locale", days.then(|| calendar_time_locale(context)).transpose()?);
    Ok(vec![Node::group(Role::Chrome, attrs, content)])
}

/// layout.rs:`lay_out`'s overflow clip. Hosts inline a table into the board without its root `<svg>`'s viewport, so
/// a table whose columns pass its slot clips itself to its card box: unclipped, its columns paint over whatever sits
/// beside it in a `cols` row. The box reaches back out over the cell's padding (`svg_utils.card_box`).
fn clipped(plan: &Plan, cell: &Cell, content: Vec<Node>) -> Vec<Node> {
    let id = format!("table-clip-{}", crate::knockout::placed_scope(cell.id, cell.placement));
    let (left, right, top, bottom) = cell.padding;
    // A live table's card grows as its rows open; the clip grows with it.
    let rect = Node::rect(Role::Chrome, (-left, -top, plan.width + left + right, plan.height + top + bottom), Attrs::new().set_if(plan.pool.is_some(), "data-dbt-flow-bg", ""));
    let clip = Node::new(Role::Chrome, Attrs::new().quick("id", id.as_str()), scene::Shape::ClipPath(vec![rect]));
    vec![Node::new(Role::Chrome, Attrs::new(), scene::Shape::Defs(vec![clip])), Node::group(Role::Chrome, Attrs::new().quick("clip-path", format!("url(#{id})")), content)]
}

/// table.rs:`SCROLL_MIN_THUMB`: the shortest a scrollbar thumb is drawn, so a long table's thumb stays grabbable.
const SCROLL_MIN_THUMB: f64 = 24.0;
/// table.rs:`SCROLL_SHADOW`: the shadow under the header once rows scroll beneath it, and along the frozen edge.
const SCROLL_SHADOW: f64 = 6.0;
/// table.rs:`FREEZE_MAX_SHARE`: the widest share of its slot a table's frozen columns may take.
const FREEZE_MAX_SHARE: f64 = 0.5;
/// layout.rs:`EDGE_SHADE_OPACITY`: the opacity a shade starts at, under the header and beside the frozen edge, fading to none
/// over `SCROLL_SHADOW` pixels.
const EDGE_SHADE_OPACITY: f64 = 0.12;

/// The nodes `scroll_panes` splits into panes: the header past the pinned columns, the corner with theirs (and the
/// header's chrome), the rows, and the pinned columns' rows when `column_layout.freeze` pins any.
struct Panes {
    header: Vec<Node>,
    corner: Vec<Node>,
    rows: Vec<Node>,
    frozen: Option<Vec<Node>>,
}

/// layout.rs:`rules_only`: the structural rules among `nodes`, with the groups that hold them, so a copy painted over the
/// frozen edge pages and hides with the original.
fn rules_only(nodes: &[Node]) -> Vec<Node> {
    nodes
        .iter()
        .filter_map(|node| match &node.shape {
            scene::Shape::Group(children) | scene::Shape::Link(children) => {
                let kept = rules_only(children);
                (!kept.is_empty()).then(|| Node { shape: scene::Shape::Group(kept), ..node.clone() })
            }
            _ => matches!(node.role, Role::Grid).then(|| node.clone()),
        })
        .collect()
}

/// layout.rs:`mark_rules`: marks the rules among `nodes` so the scroll runtime can rebuild their copy over the frozen
/// edge after the table runtime sorts or filters rows.
fn mark_rules(nodes: Vec<Node>) -> Vec<Node> {
    nodes
        .into_iter()
        .map(|mut node| {
            node.shape = match node.shape {
                scene::Shape::Group(children) => scene::Shape::Group(mark_rules(children)),
                scene::Shape::Link(children) => scene::Shape::Link(mark_rules(children)),
                shape => shape,
            };
            if matches!(node.role, Role::Grid) {
                node.attrs = node.attrs.quick("data-dbt-rule", "");
            }
            node
        })
        .collect()
}

/// layout.rs:`emit_scroll_panes`: each pane clips one region and moves on the axes it scrolls:
///
/// ```text
/// corner (fixed)   | header (x)
/// frozen rows (y)  | rows (x, y)
/// ```
///
/// The header pane moves on x, the rows pane on x and y as the table needs, and `table_scroll.js` translates the
/// `data-dbt-scroll` groups. A transparent rect over the viewport takes the wheel and the drag. The scrollbars are drawn
/// in place, so a static export shows how much is out of view: the x bar in the band `Plan::bar_band` reserves under
/// the rows, the y bar in the band the rows' width gave up (`row_scrollbar_band`). The frozen edge is a hairline flush
/// with the pinned columns from `edge_top` down, with the rules that cross it painted again above it. A shade stepped a
/// pixel at a time fades from the header over the rows once rows scroll beneath it, and from the frozen edge over the
/// columns once columns do; where the two meet, each pixel takes the darker of the shades shown.
fn scroll_panes(card: &TableCard, plan: &Plan, scroll: &Scroll, panes: Panes, edge_top: f64) -> Vec<Node> {
    let (id, max_x) = (scroll.id.as_str(), scroll.max_x);
    let max_y = scroll.max_y;
    let (scroll_x, scroll_y) = (max_x > 0.0, max_y > 0.0 || scroll.page_overflow);
    let bar = &card.style.scrollbar;
    let (header_top, body_top, rows_top) = (plan.title_height, plan.leaf_top + plan.header_height, plan.rows_top);
    let body_bottom = plan.body_bottom;
    let rows_end = scroll.follows.unwrap_or(body_bottom);
    let (view_left, view_right) = (plan.outer, plan.outer + plan.view_width);
    let frozen_right = view_left + scroll.frozen.map_or(0.0, |frozen| frozen.right);
    let geometry = format!("{}-{}-{}-{}", num_full(view_left), num_full(header_top), num_full(view_right), num_full(body_bottom));
    let pane_id = |pane: &str| format!("table-scroll-{id}-{pane}-{geometry}");
    // An axis that does not scroll clips nothing on it.
    let (rows_left, rows_right) = if scroll_x { (frozen_right, view_right) } else { (0.0, plan.width) };
    let pinned = scroll.frozen.is_some();
    // The hairline's crisp pixel ends here and the shades start, each on whole pixels so no two of them share one. It
    // snaps right, over where the rows pane starts, so it never opens a gap beside the pinned columns.
    let edge = frozen_right.ceil();
    let clips = [
        ("rows", (rows_left, body_top, rows_right, body_bottom), true),
        ("frozen", (view_left, body_top, frozen_right, body_bottom), pinned),
        ("header", (frozen_right, header_top, view_right, body_top), scroll_x),
        ("corner", (view_left, header_top, frozen_right, body_top), pinned),
        // A pixel past the hairline and the shade each side, so a board drawn at a scale off the pixel grid still covers
        // them whole where the clip's edge blends.
        ("edge-head", (edge - 2.0, header_top, edge + SCROLL_SHADOW + 1.0, body_top), pinned),
        ("edge-body", (edge - 2.0, body_top, edge + SCROLL_SHADOW + 1.0, body_bottom), pinned),
    ]
    .into_iter()
    .filter(|clip| clip.2)
    .map(|(pane, (x1, y1, x2, y2), _)| {
        let rect = Node::rect(Role::Chrome, (x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0)), Attrs::new());
        Node::new(Role::Chrome, Attrs::new().quick("id", pane_id(pane)), scene::Shape::ClipPath(vec![rect]))
    });
    let pane = |name: &str, attrs: Attrs, content: Vec<Node>| {
        let inner = Node::group(Role::Chrome, attrs, content);
        Node::group(Role::Chrome, Attrs::new().quick("clip-path", format!("url(#{})", pane_id(name))), vec![inner])
    };
    let thumb = |axis: &str, (start, len, cross): (f64, f64, f64), (visible, max): (f64, f64)| {
        let thumb_len = (len * visible / (visible + max)).max(SCROLL_MIN_THUMB).min(len);
        let (x, y, w, h, thumb_w, thumb_h) = if axis == "x" { (start, cross, len, bar.size, thumb_len, bar.size) } else { (cross, start, bar.size, len, bar.size, thumb_len) };
        let track = bar.track_color.as_ref().map(|color| Node::new(Role::Chrome, Attrs::new().quick("fill", color.as_str()), scene::Shape::Rect { x, y, w, h, rx: bar.size / 2.0 }));
        let min_len = (scroll.page_overflow && axis == "y").then(|| num_full(SCROLL_MIN_THUMB));
        let attrs = Attrs::new().quick("class", "dbt-table-scroll-thumb").quick("data-dbt-scroll-thumb", axis).quick("data-track-start", num_full(start)).quick("data-track-len", num_full(len)).quick_some("data-min-len", min_len).quick("fill", bar.thumb_color.as_str());
        track.into_iter().chain([Node::new(Role::Chrome, attrs, scene::Shape::Rect { x, y, w: thumb_w, h: thumb_h, rx: bar.size / 2.0 })]).collect::<Vec<_>>()
    };
    let rows_h = body_bottom - rows_top;
    let hit = Node::rect(Role::Chrome, (view_left, header_top, view_right - view_left, body_bottom - header_top), Attrs::new().quick("class", "dbt-table-scroll-hit").quick("fill", "transparent"));
    let axes = match (scroll_x, scroll_y) {
        (true, true) => "xy",
        (true, false) => "x",
        _ => "y",
    };
    let attrs = Attrs::new()
        .quick("class", "dbt-table-scroll")
        .quick("data-dbt-table-scroll", id)
        .quick("data-max-x", num_full(max_x))
        .quick("data-max-y", num_full(max_y))
        .set_if(scroll.page_overflow, "data-dbt-page-overflow", "")
        .quick("data-rows-top", num_full(rows_top))
        .quick("data-rows-bottom", num_full(body_bottom));
    let mut children = vec![Node::new(Role::Chrome, Attrs::new(), scene::Shape::Defs(clips.collect())), hit];
    // The rules that cross the frozen edge, painted again above it.
    let rows_panes = if pinned { mark_rules(panes.rows) } else { panes.rows };
    let edge_rules = pinned.then(|| (rules_only(&panes.header), rules_only(&rows_panes)));
    // Header before rows, the document order an unscrolled table has.
    if scroll_x {
        children.push(pane("header", Attrs::new().quick("data-dbt-scroll", "x"), panes.header));
    } else {
        children.extend(panes.header);
    }
    if pinned {
        children.push(pane("corner", Attrs::new(), panes.corner));
    }
    children.push(pane("rows", Attrs::new().quick("data-dbt-scroll", axes).quick("data-dbt-rows", "true"), rows_panes));
    if let Some(frozen_rows) = panes.frozen {
        children.push(pane("frozen", Attrs::new().set_if(scroll_y, "data-dbt-scroll", "y").quick("data-dbt-rows-frozen", "true"), frozen_rows));
    }
    let shade_color = card.style.header.divider.divider.color.as_str();
    let steps = SCROLL_SHADOW as usize;
    let ramp = |step: usize| EDGE_SHADE_OPACITY * (steps - step) as f64 / steps as f64;
    let shade = |(x1, y1, x2, y2): (f64, f64, f64, f64), step: usize| {
        (x2 > x1 && y2 > y1).then(|| Node::rect(Role::Chrome, (x1, y1, x2 - x1, y2 - y1), Attrs::new().quick("fill", shade_color).num("fill-opacity", ramp(step)).quick("shape-rendering", "crispEdges")))
    };
    // `table_scroll.js` shows a shadow once its axis scrolls, and one naming a rest axis only while that one has not.
    let shadow = |axis: &str, rest: Option<&str>, nodes: Vec<Node>| Node::group(Role::Chrome, Attrs::new().quick("data-dbt-scroll-shadow", axis).quick_some("data-dbt-scroll-shadow-rest", rest).quick("opacity", "0").quick("pointer-events", "none"), nodes);
    // Where the frozen edge's shade shows it knocks the header's out: the header's shade skips the edge's columns, and fills
    // them alone while the columns rest.
    let header_shade = scroll_y && card.style.scroll_shadow.visible;
    let corner = pinned && header_shade;
    let edge_end = edge + SCROLL_SHADOW;
    if header_shade {
        let rows = (0..steps)
            .flat_map(|j| {
                let y = body_top + j as f64;
                let spans = if corner { vec![(view_left, edge), (edge_end, view_right)] } else { vec![(view_left, view_right)] };
                spans.into_iter().filter_map(move |(x1, x2)| shade((x1, y, x2, y + 1.0), j))
            })
            .collect();
        children.push(shadow("y", None, rows));
    }
    if let Some((head_rules, body_rules)) = edge_rules {
        let edge_color = bar.edge_color.as_str();
        let hairline = Attrs::new().quick("fill", edge_color).quick("shape-rendering", "crispEdges").quick("pointer-events", "none");
        children.push(Node::rect(Role::Chrome, (edge - 1.0, edge_top, 1.0, body_bottom - edge_top), hairline));
        let columns = (0..steps).filter_map(|i| shade((edge + i as f64, edge_top, edge + (i + 1) as f64, body_bottom), i)).collect();
        children.push(shadow("x", None, columns));
        if corner {
            let header_alone = (0..steps).filter_map(|j| shade((edge, body_top + j as f64, edge_end, body_top + (j + 1) as f64), j)).collect();
            children.push(shadow("y", Some("x"), header_alone));
        }
        // The black rules cross the edge unbroken: their copy over it moves with the pane it came from.
        children.push(pane("edge-head", Attrs::new().quick("data-dbt-scroll", "x"), head_rules));
        children.push(pane("edge-body", Attrs::new().quick("data-dbt-scroll", axes).quick("data-dbt-rules-edge", "true"), body_rules));
    }
    if scroll_x {
        // Under the rows, in the band the layout reserved for it, which a pooled page's bar follows as the runtime moves its bottom.
        let (start, end) = (frozen_right + bar.inset, view_right - bar.inset);
        let bar_nodes = thumb("x", (start, end - start, rows_end + bar.inset), (view_right - frozen_right, max_x));
        if scroll.follows.is_some() {
            children.push(Node::group(Role::Chrome, Attrs::new().quick("data-dbt-rows-follow", ""), bar_nodes));
        } else {
            children.extend(bar_nodes);
        }
    }
    if scroll_y {
        // Right of the rows, in the band the layout reserved for it; a pooled page that overflows has none, so its thumb overlays the rows.
        let cross = if scroll.rows.is_some() { view_right + bar.inset } else { view_right - bar.size - bar.inset };
        children.extend(thumb("y", (rows_top + bar.inset, rows_h - 2.0 * bar.inset, cross), (rows_h, max_y)));
    }
    vec![Node::group(Role::Chrome, attrs, children)]
}

/// Whether the pager of `card` at its natural height draws the cut note, which then says all the board's marker would.
pub fn cut_note_drawn(card: &TableCard, book: &FontBook, width: f64, shift: TitleShift) -> Result<bool, Diagnostic> {
    let (planned, _) = plan(card, book, width, None, shift, None)?;
    Ok(pager_cut(card, &planned, book)?.is_some_and(|cut| cut.note_fits))
}

/// layout.rs:`lay_out`'s `cut_note`: the cut note's verdict for the table's pagers, from the page count and size of whichever
/// pager the table draws (a pool's, a scrolling body's viewport pages, or a static or live multi-page table's); `None` where
/// the result was not cut or no pager is drawn.
fn pager_cut(card: &TableCard, plan: &Plan, book: &FontBook) -> Result<Option<pager::PagerCut>, Diagnostic> {
    let n_rows = plan.row_heights.len();
    // A scrolling body counts its viewport pages whether or not it also pools (layout.rs:`lay_out`'s `pager_pages`).
    let (pages, page_rows, windowed) = match (plan.scroll.as_ref().and_then(|scroll| scroll.rows.as_ref()), &plan.pool, &plan.paged) {
        (Some(rows), _, _) => {
            let drawn = n_rows - plan.pinned.as_ref().map_or(0, |pinned| pinned.rows);
            let data_rows = card.table.row_roles[..drawn].iter().filter(|role| !role.is_summary()).count();
            let page_rows = viewport_page_rows(&plan.ranks, rows.shown)?;
            let pages = data_rows.div_ceil(page_rows).max(1);
            (pages, page_rows, pages <= pager::POOL_PAGER_MAX_PAGES)
        }
        // A pool whose rows fit one page draws no pager, and its page size may be zero.
        (None, Some(pool), _) if pool.paginated => (n_rows.div_ceil(pool.per_page), pool.per_page, n_rows.div_ceil(pool.per_page) <= pager::POOL_PAGER_MAX_PAGES),
        (None, Some(_), _) => return Ok(None),
        (None, None, Some(paged)) => (n_rows.div_ceil(paged.per_page), paged.per_page, true),
        (None, None, None) => return Ok(None),
    };
    pager::cut_of(card.table.truncation, &card.style.paginator, &paint_family(&card.faces.body.family), book, (plan.width, plan.outer), (pages, page_rows, plan.ranks[n_rows]), windowed)
}

/// layout.rs:`lay_out`'s call to `emit_scroll_pagers`: the pager at `y` under the viewport. A page is a viewport of
/// rows, and `row_ends` are the data rows' bottoms (the gaps above them included) from the first row's top; a summary row
/// in the viewport takes no number. A viewport that shows none has no page to count.
fn scroll_pager(card: &TableCard, book: &FontBook, plan: &Plan, scroll: &Scroll, rows: &RowScroll, runtime: bool, cut: Option<pager::PagerCut>) -> Result<Node, Diagnostic> {
    let drawn = card.table.rows() - plan.pinned.as_ref().map_or(0, |pinned| pinned.rows);
    let ends = scroll_row_ends(&card.table.row_roles[..drawn], &plan.row_heights[..drawn], plan.summary_gap);
    let page_rows = viewport_page_rows(&plan.ranks, rows.shown)?;
    pager::scroll_pagers(&card.style.paginator, &paint_family(&card.faces.body.family), book, &pager::Viewport { id: &scroll.id, width: plan.width, padding: plan.outer, y: plan.pager_y, height: rows.viewport, page_rows, ends: &ends, cut }, runtime)
}

/// layout.rs:`lay_out`'s static multi-page loop: the pager of each page the export draws, `y` under that page's own rows so
/// it sits right below them when its group is shown. It counts every page and enables only the drawn ones.
fn page_pagers(card: &TableCard, book: &FontBook, id: &str, per_page: usize, (row_heights, ranks): (&[f64], &[usize]), (width, rows_top, bar_band, outer): (f64, f64, f64, f64), cut: Option<pager::PagerCut>) -> Result<Vec<Vec<Node>>, Diagnostic> {
    let n_rows = row_heights.len();
    let total = n_rows.div_ceil(per_page);
    let rendered = total.min(STATIC_MULTI_PAGE_MAX_PAGES);
    let (body_family, page_var) = (paint_family(&card.faces.body.family), format!("{id}_page"));
    (1..=rendered)
        .map(|page| {
            let (first, end) = ((page - 1) * per_page, (page * per_page).min(n_rows));
            let y = rows_top + row_heights[first..end].iter().sum::<f64>() + card.style.bottom_padding + bar_band;
            pager::controls(&card.style.paginator, &body_family, book, (page as i64, total as i64, rendered as i64), &page_var, (width, y, outer), (ranks[first] + 1, ranks[end], ranks[n_rows]), false, false, cut)
        })
        .collect()
}

/// layout.rs:`embed_table_scroll_script` and `embed_table_pagination_script`. The runtime a static export carries, which
/// no host binds: the scroll runtime last, so every node it binds as it mounts is already parsed. Both scripts are pinned
/// byte-equal to dbt-charts's copies by `tests/test_table_pagination_asset.py`; a host that ships the page runtime has none embedded.
fn script(source: String) -> Node {
    Node::new(Role::Chrome, Attrs::new().quick("type", "text/javascript"), scene::Shape::Script(source))
}

/// The scroll runtime's source with its fenced engineering notes removed (layout.rs:`embed_table_scroll_script`).
pub fn table_scroll_script() -> String {
    strip_js_comments(include_str!("../../assets/table_scroll.js"))
}

/// The page runtime's source with its fenced engineering notes removed (layout.rs:`embed_table_pagination_script`).
pub fn table_pagination_script() -> String {
    strip_js_comments(include_str!("../../assets/table_pagination.js"))
}

/// Remove every `/*{# ... #}*/`-fenced comment from JavaScript source, port of `comment_stripping.strip_js_comments`.
/// Replaces each fenced span with a single space so adjacent tokens never merge. A plain scan (find the literal
/// `/*{#` marker, then its matching `#}*/` close) is exactly as correct as a non-greedy regex here:
/// the 4-character marker is not something real code contains by coincidence, so no string or regex-literal
/// awareness is needed either way.
pub fn strip_js_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("/*{#") {
        out.push_str(&rest[..start]);
        let after_marker = &rest[start + 4..];
        match after_marker.find("#}*/") {
            Some(end) => {
                out.push(' ');
                rest = &after_marker[end + 4..];
            }
            None => {
                // An unterminated fence: a DOTALL regex would never match without a close either, so the
                // marker (and everything after) passes through untouched.
                out.push_str(&rest[start..]);
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A wrapped text block: one tspan per line at `at`'s x, each `step` under the last. A glyph leads the first line.
fn stacked_lines(book: &FontBook, attrs: Attrs, at: (f64, f64), step: f64, lines: &[String], paint: &CellPaint) -> Result<Node, Diagnostic> {
    let runs = lines.iter().enumerate().map(|(i, line)| {
        let lead = if i == 0 { glyph_run(paint) } else { None };
        let runs = lead.into_iter().chain([Run::Chars(Chars::new(line, Escape::Quick))]).collect();
        Run::Tspan { x: Some(at.0), y: Some(at.1 + i as f64 * step), dx: None, dy: None, attrs: Attrs::new(), runs }
    }).collect();
    crate::text::node(book, Role::Label, at, attrs, runs).map_err(diag::err_internal)
}

/// The text a text cell lays out: its glyph and a space before the value.
fn glyphed<'a>(paint: &CellPaint, text: std::borrow::Cow<'a, str>) -> std::borrow::Cow<'a, str> {
    match &paint.glyph {
        Some(glyph) => format!("{}{text}", glyph_run_text(Some(glyph))).into(),
        None => text,
    }
}

/// layout.rs:`lay_out`: where a row-number text (the `#` header or a row's rank) sits and anchors. Right-aligned it ends at the
/// column's inner edge; left-aligned it starts past the list gutter.
pub fn row_number_edge(right: bool, outer: f64, width: f64, gutter: f64, pad: f64) -> (f64, &'static str) {
    if right { (outer + width - pad, "end") } else { (outer + gutter + pad, "start") }
}

/// A row-number text's attributes, the header's with its `weight`; a cell adds its `data-col` after them.
pub fn row_number_attrs(role: &str, size: f64, weight: Option<&str>, fill: &str, anchor: &str, family: &str) -> Attrs {
    Attrs::new().quick("data-dct-role", role).quick("font-size", size.to_string()).quick_some("font-weight", weight).quick("fill", fill).quick("text-anchor", anchor).quick("font-family", family)
}

/// A glyph tspan's attributes: its own `fill` when it has one, and the mark the table runtime reads to leave the glyph
/// out of a cell's sort and filter text.
pub fn glyph_attrs(attrs: Attrs, fill: Option<&str>) -> Attrs {
    attrs.quick_some("fill", fill).quick("data-dbt-glyph", "")
}

/// layout.rs:`paint_data_rows`: the glyph's tspan.
fn glyph_run(paint: &CellPaint) -> Option<Run> {
    let glyph = paint.glyph.as_deref()?;
    Some(Run::Tspan { x: None, y: None, dx: None, dy: None, attrs: glyph_attrs(Attrs::new(), paint.glyph_color.as_deref()), runs: vec![Run::Chars(Chars::new(glyph_run_text(Some(glyph)), Escape::Quick))] })
}

/// `node`, a text, with `full` riding along as its `<title>`: the text a cut line stands for.
fn titled(mut node: Node, full: &str) -> Node {
    if let scene::Shape::Text { runs, .. } = &mut node.shape {
        runs.insert(0, Run::Title(Chars::new(full, Escape::Quick)));
    }
    node
}

/// layout.rs:`emit_title_band`: a title's or subtitle's lines stacked `step` apart from its first baseline, with the authored
/// text as `<title>` when the drawn lines differ from it.
fn title_text(book: &FontBook, attrs: Attrs, at: (f64, f64), step: f64, lines: &[String], tooltip: Option<&str>) -> Result<Node, Diagnostic> {
    let mut node = stacked_lines(book, attrs, at, step, lines, &CellPaint::default())?;
    node.role = Role::Title;
    Ok(match tooltip {
        Some(full) => titled(node, full),
        None => node,
    })
}

/// svg.rs:`num_full`: an integer bare, else Rust's shortest float, as a scroll pane's numbers are written
/// (never Python's repr, which turns small values to exponents).
fn num_full(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e12 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use board_model::primitives::LineLimit;

    #[test]
    fn scroll_numbers_print_in_shortest_form() {
        assert_eq!(num_full(372.0), "372");
        assert_eq!(num_full(0.00005), "0.00005");
        assert_eq!(num_full(0.06657894736842104), "0.06657894736842104");
    }

    #[test]
    fn strip_js_comments_removes_the_fenced_engineering_note() {
        let source = "before/*{# a note\nspanning lines #}*/after";
        assert_eq!(strip_js_comments(source), "before after");
    }

    #[test]
    fn strip_js_comments_leaves_plain_comments_untouched() {
        let source = "// a plain comment\nconst x = 1; /* also plain */";
        assert_eq!(strip_js_comments(source), source);
    }

    /// The `column_max_lines` cases: the caps are the renderer's.
    #[test]
    fn the_line_limit_is_the_renderers_law() {
        let cap = |setting, lines: &[usize], content| column_max_lines(setting, lines, content, 15.0);
        let lines = [1, 1, 1, 1, 1, 1, 1, 1, 12];
        assert_eq!(cap(TableMaxLines::TrimOutliers, &lines, 1500.0), Some(1));
        assert_eq!(cap(TableMaxLines::Percentile(75), &lines, 1500.0), Some(1));
        let even = [1, 2, 2, 3, 3, 4, 5, 6];
        assert_eq!(cap(TableMaxLines::TrimOutliers, &even, 1500.0), Some(7));
        assert_eq!(cap(TableMaxLines::Percentile(75), &even, 1500.0), Some(4));
        let spread = [8, 9, 10, 10, 11, 12, 40];
        assert_eq!(cap(TableMaxLines::TrimOutliers, &spread, 1500.0), Some(16));
        assert_eq!(cap(TableMaxLines::Percentile(75), &spread, 1500.0), Some(12));
        assert_eq!(cap(TableMaxLines::TrimOutliers, &spread, 45.0), Some(3));
        assert_eq!(cap(TableMaxLines::Percentile(100), &spread, 1500.0), Some(40));
        assert_eq!(cap(TableMaxLines::Percentile(1), &spread, 1500.0), Some(8));
        assert_eq!(cap(TableMaxLines::TrimOutliers, &[], 1500.0), Some(1));
        assert_eq!(cap(TableMaxLines::Limit(LineLimit::lines(2).unwrap()), &spread, 1500.0), Some(2));
        assert_eq!(cap(TableMaxLines::Limit(LineLimit::All), &spread, 1500.0), None);
        assert_eq!(cap(TableMaxLines::Square, &spread, 45.0), Some(3));
    }

    /// `has_room` compares what the pins leave with the natural widths. The width, one pin and a natural total one
    /// float step above what is left: summed, they land back on the width and would pass; compared, they do not fit.
    #[test]
    fn room_is_compared_as_a_remainder() {
        let (width, pinned, natural) = (91.3618075613993_f64, 29.0_f64, 62.36180756139931_f64);
        assert!(width >= pinned + natural, "the summed form agrees with the width here");
        assert!(!has_room(width, pinned, natural));
        assert!(has_room(width, pinned, 62.3618075613993));
    }

    /// layout.rs:`proportional_allocate`: a share past 60% of the budget is pinned there and the excess goes to the rest.
    #[test]
    fn a_share_past_sixty_percent_of_the_budget_is_capped_and_its_excess_redistributed() {
        assert_eq!(proportional_allocate(&[900.0, 100.0], 1000.0), [600.0, 400.0]);
        assert_eq!(proportional_allocate(&[900.0, 50.0, 50.0], 1000.0), [600.0, 200.0, 200.0]);
        assert_eq!(proportional_allocate(&[300.0, 100.0], 400.0), [240.0, 160.0]);
        assert_eq!(proportional_allocate(&[200.0, 100.0, 100.0], 400.0), [200.0, 100.0, 100.0]);
    }

    /// layout.rs:`proportional_allocate`: one demand takes the budget, and demands that are all zero split it evenly.
    #[test]
    fn a_lone_or_zero_demand_takes_the_budget_or_an_even_split() {
        assert_eq!(proportional_allocate(&[5.0], 90.0), [90.0]);
        assert_eq!(proportional_allocate(&[0.0, 0.0], 100.0), [50.0, 50.0]);
    }

    /// layout.rs:`cluster_and_equalize_widths`: widths whose min/max ratio stays at or above the threshold snap to their cluster's
    /// widest, then the lot rescales to the budget.
    #[test]
    fn similar_widths_snap_to_their_clusters_widest_and_rescale_to_the_budget() {
        let widths = cluster_and_equalize(&[100.0, 98.0, 50.0], 248.0, 0.9);
        for (width, expected) in widths.iter().zip([99.2, 99.2, 49.6]) {
            assert!((width - expected).abs() < 1e-9, "{widths:?}");
        }
        assert_eq!(cluster_and_equalize(&[70.0], 10.0, 0.9), [70.0]);
        let far = cluster_and_equalize(&[100.0, 10.0], 110.0, 0.9);
        assert!((far[0] - 100.0).abs() < 1e-9 && (far[1] - 10.0).abs() < 1e-9, "{far:?}");
    }

    /// layout.rs:`allocate_text_columns`: a share past its `max_width` stays at it and the excess goes to the uncapped, whose
    /// dissimilar shares keep their proportions.
    #[test]
    fn a_capped_text_column_gives_its_excess_to_the_uncapped_ones() {
        let widths = allocate_text(&[600.0, 300.0, 100.0], &[0.0; 3], &[Some(100.0), None, None], 1000.0, 0.9);
        for (width, expected) in widths.iter().zip([100.0, 675.0, 225.0]) {
            assert!((width - expected).abs() < 1e-9, "{widths:?}");
        }
    }

    /// layout.rs:`allocate_text_columns`: the word floor lifts a share last and never passes the column's cap; one column takes the
    /// budget within its cap and above its floor.
    #[test]
    fn a_word_floor_lifts_a_share_but_never_past_the_cap() {
        assert_eq!(allocate_text(&[200.0, 200.0], &[90.0, 0.0], &[Some(50.0), None], 400.0, 0.9), [50.0, 350.0]);
        assert_eq!(allocate_text(&[10.0, 400.0], &[80.0, 0.0], &[None, None], 100.0, 0.9)[0], 80.0);
        assert_eq!(allocate_text(&[10.0], &[30.0], &[None], 100.0, 0.9), [100.0]);
        assert_eq!(allocate_text(&[10.0], &[30.0], &[Some(40.0)], 100.0, 0.9), [40.0]);
    }

    fn assert_close(got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (got, want) in got.iter().zip(want) {
            assert!((got - want).abs() < 1e-9, "{got:?} vs {want:?}");
        }
    }

    /// layout.rs:`cluster_and_equalize_widths`: the walk splits when the cluster's minimum over the next width falls under the
    /// threshold, not on adjacent pairs, so 100..150 in steps of 10 at 0.8 is two clusters snapped to their widest and rescaled.
    #[test]
    fn a_cluster_is_cut_by_its_minimum_not_by_adjacent_pairs() {
        let got = cluster_and_equalize(&[100.0, 110.0, 120.0, 130.0, 140.0, 150.0], 750.0, 0.8);
        assert_close(&got, &[111.11111111111111, 111.11111111111111, 111.11111111111111, 138.88888888888889, 138.88888888888889, 138.88888888888889]);
        let snap = cluster_and_equalize(&[100.0, 104.0, 200.0], 404.0, 0.8);
        assert_close(&snap, &[102.98039215686275, 102.98039215686275, 198.03921568627453]);
        let unsorted = cluster_and_equalize(&[200.0, 100.0, 104.0], 404.0, 0.8);
        assert_close(&unsorted, &[198.03921568627453, 102.98039215686275, 102.98039215686275]);
    }

    /// layout.rs:`grow_toward_header_width`: a surplus covers each header's gap first, in proportion when it cannot cover them all,
    /// and spreads what is left over 0.1px in proportion to width.
    #[test]
    fn a_surplus_covers_header_gaps_then_spreads_the_residual() {
        let names = ["a", "b"];
        let mut covered = [50.0, 80.0];
        width::grow_toward_header(&mut covered, &names, &[70.0, 60.0], 30.0);
        assert_close(&covered, &[74.66666666666667, 85.33333333333333]);
        let mut short = [50.0, 80.0];
        width::grow_toward_header(&mut short, &names, &[70.0, 60.0], 10.0);
        assert_close(&short, &[60.0, 80.0]);
        let mut small = [50.0, 80.0];
        width::grow_toward_header(&mut small, &names, &[70.0, 60.0], 20.05);
        assert_close(&small, &[70.0, 80.0]);
    }

    /// layout.rs:`scale_to_budget_holding_floors`: a squeezed wrapping column keeps its word floor while the held floors fit and the
    /// rest share what is left; floors that cannot all fit leave every column on the common factor.
    #[test]
    fn a_squeezed_column_keeps_its_floor_only_while_the_floors_fit() {
        let names = ["a", "b", "c"];
        assert_close(&width::scale_holding_floors(&[100.0; 3], &[Some(80.0), None, None], &names, 200.0), &[80.0, 60.0, 60.0]);
        assert_close(&width::scale_holding_floors(&[100.0; 3], &[Some(150.0), Some(150.0), None], &names, 200.0), &[200.0 / 3.0; 3]);
        assert_close(&width::scale_holding_floors(&[100.0; 3], &[None; 3], &names, 150.0), &[50.0; 3]);
    }
}
