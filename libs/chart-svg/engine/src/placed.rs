//! The cell a chart rendered alone held on its board before `chart_focus` narrowed it (`Structure::focused_from`), worded
//! for the text document: the tabs it sits under, then its innermost `cols` or `grid` cell, else its `rows` slot
//! (`50% of row, left of text "Why this matters"`). Widths follow the board's sizing ([`layout::board::width`]): a `cols`
//! row keeps explicit widths and splits the rest ([`layout::board::width::cols_widths`]); a `rows` item takes its own
//! width, else the row.

use board_model::board::layout::{GridItemAuthored, LayoutAuthored, LayoutItemAuthored};
use board_model::board::value::Length;
use model_core::Tri;

/// A neighbor's text is quoted up to this many characters.
const EXCERPT_CHARS: usize = 40;

/// The width a share is computed against; any width does, a share is a ratio.
const NOMINAL: f64 = 1000.0;

/// What the wording reads off a chart by its key: its display name and its own `width:` in px.
pub struct Charts<'a> {
    pub name: &'a dyn Fn(&str) -> String,
    pub width: &'a dyn Fn(&str) -> Option<f64>,
}

/// One step from a layout down to the chart: the item a `rows`, `cols` or `grid` layout holds it in, or the tab it is under.
enum Via<'a> {
    Rows(&'a [LayoutItemAuthored], usize),
    Cols(&'a [LayoutItemAuthored], usize),
    Grid(Option<u32>, &'a GridItemAuthored),
    Tab(&'a str),
}

/// The cell `chart` holds in `layout`; `None` for a chart the layout does not place.
pub fn cell(layout: &LayoutAuthored, chart: &str, charts: &Charts) -> Option<String> {
    let path = path(layout, chart)?;
    let shared = path.iter().rev().find_map(|via| match via {
        Via::Cols(items, at) => Some(cols_cell(items, *at, charts)),
        Via::Grid(columns, item) => Some(grid_cell(*columns, item)),
        _ => None,
    });
    let place = shared.or_else(|| {
        path.iter().rev().find_map(|via| match via {
            Via::Rows(items, at) => Some(rows_cell(items, *at, charts)),
            _ => None,
        })
    })?;
    let tabs = path.iter().filter_map(|via| match via {
        Via::Tab(label) => Some(format!("tab \"{label}\"")),
        _ => None,
    });
    Some(tabs.chain([place]).collect::<Vec<_>>().join(", "))
}

/// The steps from `layout` down to `chart`'s item.
fn path<'a>(layout: &'a LayoutAuthored, chart: &str) -> Option<Vec<Via<'a>>> {
    let within = |item: &'a LayoutItemAuthored| -> Option<Vec<Via<'a>>> {
        match item {
            LayoutItemAuthored::Chart(id) if id.as_str() == chart => Some(Vec::new()),
            LayoutItemAuthored::Board(board) => path(board.body.layout.as_ref()?, chart),
            _ => None,
        }
    };
    let (step, rest) = match layout {
        LayoutAuthored::Rows(items) => items.iter().enumerate().find_map(|(at, item)| Some((Via::Rows(items, at), within(item)?)))?,
        LayoutAuthored::Cols(items) => items.iter().enumerate().find_map(|(at, item)| Some((Via::Cols(items, at), within(item)?)))?,
        LayoutAuthored::Grid(grid) => grid.items.iter().flatten().find_map(|cell| Some((Via::Grid(grid.columns, cell), within(cell.item.as_ref()?)?)))?,
        LayoutAuthored::Tabs(tabs) => tabs.iter().find_map(|(label, pane)| Some((Via::Tab(label), path(pane.body.layout.as_ref()?, chart)?)))?,
    };
    Some(std::iter::once(step).chain(rest).collect())
}

fn value<T: Copy>(tri: &Tri<T>) -> Option<T> {
    match tri {
        Tri::Value(value) => Some(*value),
        _ => None,
    }
}

/// An item's authored width as written: a nested board's `width`, a chart's own `width:` in px.
fn width_of(item: &LayoutItemAuthored, charts: &Charts) -> Option<String> {
    match item {
        LayoutItemAuthored::Board(board) => value(&board.width).map(spelled),
        LayoutItemAuthored::Chart(id) => (charts.width)(id.as_str()).map(|px| format!("{px}px")),
        LayoutItemAuthored::InlineChart(_) => None,
    }
}

fn spelled(width: Length) -> String {
    match width {
        Length::Px(px) => format!("{}px", px.get()),
        Length::Percent(percent) => format!("{percent}%"),
    }
}

/// A `rows` item: its own width (capped at the row) else the full row, and which row it is.
fn rows_cell(items: &[LayoutItemAuthored], at: usize, charts: &Charts) -> String {
    let wide = width_of(&items[at], charts).map_or("full width".to_string(), |width| format!("{width} of row"));
    if items.len() == 1 {
        wide
    } else {
        format!("{wide}, row {} of {}", at + 1, items.len())
    }
}

/// A `grid` item: the columns and rows it spans, where it authors its place.
fn grid_cell(columns: Option<u32>, item: &GridItemAuthored) -> String {
    let across = |start: Option<i64>, span: usize, unit: &str| match start {
        Some(start) if span > 1 => format!("{unit}s {}–{}", start + 1, start + span as i64),
        Some(start) => format!("{unit} {}", start + 1),
        None => format!("{span} {unit}{}", if span > 1 { "s" } else { "" }),
    };
    let col_span = layout::board::assemble::grid_span(value(&item.col_span), value(&item.width));
    let row_span = layout::board::assemble::grid_span(value(&item.row_span), value(&item.height));
    let mut said = format!("grid cell, {}", across(value(&item.col), col_span, "column"));
    if let Some(columns) = columns {
        said.push_str(&format!(" of {columns}"));
    }
    if value(&item.row).is_some() || row_span > 1 {
        said.push_str(&format!(", {}", across(value(&item.row), row_span, "row")));
    }
    said
}

/// A `cols` item: its share of the row, and its neighbors. A chart in `cols` takes no width of its own; a nested board's
/// px width is resolved only against a row the text document does not have, so an auto item beside one is the row after it.
fn cols_cell(items: &[LayoutItemAuthored], at: usize, charts: &Charts) -> String {
    let width = |item: &LayoutItemAuthored| match item {
        LayoutItemAuthored::Board(board) => value(&board.width),
        _ => None,
    };
    let widths: Vec<Option<Length>> = items.iter().map(width).collect();
    let share = match widths[at] {
        Some(width) => format!("{} of row", spelled(width)),
        None if widths.iter().flatten().any(|w| matches!(w, Length::Px(_))) => {
            let autos = widths.iter().filter(|w| w.is_none()).count();
            let taken: Vec<String> = widths.iter().flatten().map(|w| spelled(*w)).collect();
            let part = if autos > 1 { format!("1/{autos} of ") } else { String::new() };
            format!("{part}the row after {}", taken.join(" and "))
        }
        None => {
            let specified: Vec<Option<f64>> = widths
                .iter()
                .map(|width| match width {
                    Some(Length::Percent(p)) => Some(p / 100.0 * NOMINAL),
                    _ => None,
                })
                .collect();
            let shares = layout::board::width::cols_widths(&specified, NOMINAL);
            let total: f64 = shares.iter().sum();
            format!("{}% of row", (100.0 * shares[at] / total).round())
        }
    };
    let others: Vec<(usize, String)> = items.iter().enumerate().filter(|(i, _)| *i != at).map(|(i, item)| (i, describe(item, charts))).collect();
    match others.as_slice() {
        [] => share,
        [(other, what)] => format!("{share}, {} of {what}", if at < *other { "left" } else { "right" }),
        _ => {
            let beside: Vec<String> = others.iter().map(|(i, what)| format!("{} {what}", i + 1)).collect();
            format!("{share}, {} of {}, beside {}", at + 1, items.len(), beside.join(", "))
        }
    }
}

fn describe(item: &LayoutItemAuthored, charts: &Charts) -> String {
    match item {
        LayoutItemAuthored::Chart(id) => format!("chart \"{}\"", (charts.name)(id.as_str())),
        LayoutItemAuthored::InlineChart(_) => "chart".to_string(),
        LayoutItemAuthored::Board(board) => {
            if let Tri::Value(title) = board.body.title.as_ref() {
                return format!("board \"{}\"", title.as_str());
            }
            let text = match board.body.text.as_ref() {
                Tri::Value(text) => Some(text.as_str()),
                _ => None,
            };
            let first = text.and_then(|text| text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string));
            match first {
                Some(line) => {
                    let line = line.trim_start_matches('#').trim();
                    let excerpt: String = if line.chars().count() > EXCERPT_CHARS { line.chars().take(EXCERPT_CHARS - 1).chain(['…']).collect() } else { line.to_string() };
                    format!("text \"{excerpt}\"")
                }
                None => "group".to_string(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cell `focus` held in `layout` (board YAML), its charts `a`, `b`, `c` and a 400px-wide `wide`.
    fn placed(layout: &str, focus: &str) -> Option<String> {
        let chart = |name: &str, extra: &str| format!("  {name}:\n    type: bar\n    query: q\n    x: n\n    y: m\n{extra}");
        let charts: String = ["a", "b", "c"].iter().map(|n| chart(n, "")).chain([chart("wide", "    width: 400\n")]).collect();
        let board = format!("source: db\nqueries:\n  q:\n    sql: select n, m from t\ncharts:\n{charts}chart_focus: {focus}\n{layout}\n");
        let path = project::ProjectPath::try_from("board.yml").unwrap();
        let mut files = normalize::MemoryFiles::default();
        files.insert(path.clone(), board);
        let compiled = normalize::compile(&files, &path, &normalize::fixtures::host_inputs()).unwrap_or_else(|e| panic!("{e:?}"));
        let (before, key) = compiled.structure.focused_from.as_ref().unwrap();
        let name = |key: &str| key.to_uppercase();
        let width = |key: &str| (key == "wide").then_some(400.0);
        cell(before, key, &Charts { name: &name, width: &width })
    }

    #[test]
    fn a_rows_item_reads_full_width_or_its_own_width_and_which_row() {
        assert_eq!(placed("rows: [a]", "a").unwrap(), "full width");
        assert_eq!(placed("rows: [a, b, c]", "b").unwrap(), "full width, row 2 of 3");
        assert_eq!(placed("rows: [a, wide]", "wide").unwrap(), "400px of row, row 2 of 2");
    }

    #[test]
    fn a_cols_item_reads_its_share_and_its_neighbors() {
        assert_eq!(placed("cols: [a, b]", "a").unwrap(), "50% of row, left of chart \"B\"");
        assert_eq!(placed("cols: [a, {width: 25%, rows: [b]}, c]", "c").unwrap(), "38% of row, 3 of 3, beside 1 chart \"A\", 2 group");
    }

    #[test]
    fn an_auto_item_beside_a_px_board_reads_as_the_row_after_it() {
        assert_eq!(placed("cols: [{width: 200px, rows: [b]}, a]", "a").unwrap(), "the row after 200px, right of group");
        assert_eq!(placed("cols: [{width: 200px, rows: [b]}, a, c]", "a").unwrap(), "1/2 of the row after 200px, 2 of 3, beside 1 group, 3 chart \"C\"");
    }

    #[test]
    fn a_nested_board_reads_by_its_title_else_its_text_cut_at_forty_characters() {
        assert_eq!(placed("cols: [a, {title: Context, rows: [b]}]", "a").unwrap(), "50% of row, left of board \"Context\"");
        let long = "cols: [a, {text: \"## Why this quarter's launch numbers matter so much\", rows: [b]}]";
        assert_eq!(placed(long, "a").unwrap(), "50% of row, left of text \"Why this quarter's launch numbers matte…\"");
    }

    #[test]
    fn a_grid_item_reads_its_columns_and_rows() {
        let grid = "grid: {columns: 12, items: [{item: a, col: 0, row: 1, col_span: 6}, {item: b, width: 3}]}";
        assert_eq!(placed(grid, "a").unwrap(), "grid cell, columns 1–6 of 12, row 2");
        assert_eq!(placed(grid, "b").unwrap(), "grid cell, 3 columns of 12");
    }

    #[test]
    fn a_chart_under_tabs_reads_its_tab_then_its_cell() {
        assert_eq!(placed("tabs: {Overview: {rows: [a]}, Detail: {cols: [b, c]}}", "c").unwrap(), "tab \"Detail\", 50% of row, right of chart \"B\"");
    }

    #[test]
    fn a_chart_the_layout_does_not_place_has_no_cell() {
        assert_eq!(placed("rows: [a]", "c"), None);
    }
}
