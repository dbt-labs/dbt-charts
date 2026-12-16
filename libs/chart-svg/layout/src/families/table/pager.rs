//! The pager of a table that scrolls or pages its rows, as a static export draws it (no page runtime binds it) and as a
//! table under the page runtime does (`interactive_controls`). A scrolling table's page is a viewport of rows: one pager group
//! per page, the one the body is scrolled to shown by `table_scroll.js` or the runtime; a paged table's pager is `controls`
//! itself, drawn once per page, or, pooled, once per page in a group of its own beside a compact one the runtime relabels.
//! The laws are `emit_scroll_pagers`, `render_pagination_controls`,
//! `range_label_attrs` and `paginator_window`.

use board_model::style::table::PaginatorStyle;
use column_types::{Truncation, TruncationReason};
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use scene::{Attrs, Node, Role};

use super::num_full;
use super::width::PAGINATOR_AUX_SLOT_RATIO;

/// table.rs:`POOL_PAGER_MAX_PAGES`: past this many pages only the compact pager is drawn, which a per-page pager
/// (about a hundred elements each) would swamp.
pub(super) const POOL_PAGER_MAX_PAGES: usize = 50;
/// table.rs:`PAGINATOR_SIBLING_COUNT` and `PAGINATOR_BOUNDARY_COUNT`: the window's MUI-style sizing.
const SIBLING_COUNT: i64 = 1;
const BOUNDARY_COUNT: i64 = 1;
const PREV_CHEVRON: &str = "\u{2039}";
const NEXT_CHEVRON: &str = "\u{203a}";
const ELLIPSIS: &str = "\u{2026}";

/// A result cut by a limit, and whether the note naming the limit fits beside the page sequence of every pager.
#[derive(Clone, Copy)]
pub(super) struct PagerCut {
    reason: TruncationReason,
    pub note_fits: bool,
}

/// layout.rs:`page_range_text`: the pager's range text. A result cut by a limit reads its total with a trailing `+`, and
/// carries the note naming the limit when `with_note`. Every pager label and the templates the runtimes fill come
/// through here, so the static label, the scroll template and the pool word agree.
pub(super) fn range_text(first: &str, last: &str, total: &str, cut: Option<PagerCut>, with_note: bool) -> Result<String, Diagnostic> {
    let Some(PagerCut { reason, .. }) = cut else {
        return Ok(display_text::language::tr("controls.page_range", None, &[("first", first), ("last", last), ("total", total)])?);
    };
    let total = format!("{total}+");
    let range = display_text::language::tr("controls.page_range", None, &[("first", first), ("last", last), ("total", &total)])?;
    if !with_note {
        return Ok(range);
    }
    Ok(format!("{range} \u{b7} {}", crate::board::cut_marker::reason_text(reason)?))
}

/// The pager paints `font-variant-numeric: tabular-nums`, which is `tnum`: it measures with it.
fn tabular() -> [String; 1] {
    ["tnum".to_string()]
}

/// The widths of a pager sequence's slots (measure/pager.rs:`page_slot`): `item_width` holds a two-digit label and each further
/// digit widens the slot; a chevron or an ellipsis takes the aux slot.
fn slot_widths(theme: &PaginatorStyle, family: &str, size: f64, book: &FontBook, roles: &[(&str, &str)]) -> Result<Vec<f64>, Diagnostic> {
    let family = measure::stand_in_family(family);
    let advance = |text: &str| book.raw_advance(text, &Font { family, size, weight: Some(400.0), italic: false, features: &tabular() }).map_err(diag::err_internal);
    let aux_slot = theme.item_width * PAGINATOR_AUX_SLOT_RATIO;
    roles
        .iter()
        .map(|(role, glyph)| match *role {
            "page" => Ok(theme.item_width + (advance(glyph)? - advance("00")?).max(0.0)),
            _ => Ok(aux_slot),
        })
        .collect()
}

/// layout.rs:`pager_cut`: whether the cut note fits beside the page sequence of every pager: the widest range text the table
/// shows, its last page against the full total, measured against the widest sequence, one decision for every label and
/// template. `windowed` says the pagers draw their page numbers (a compact pager alone draws none).
pub(super) fn cut_of(truncation: Option<Truncation>, theme: &PaginatorStyle, body_family: &str, book: &FontBook, (table_width, padding): (f64, f64), (total_pages, page_rows, total_rows): (usize, usize, usize), windowed: bool) -> Result<Option<PagerCut>, Diagnostic> {
    let Some(Truncation { reason }) = truncation else { return Ok(None) };
    let size = font_size(theme)? as f64;
    let sequence = |window: &[Option<i64>]| {
        let mut roles = vec![("prev", PREV_CHEVRON.to_string())];
        roles.extend(window.iter().map(|item| match item {
            None => ("ellipsis", ELLIPSIS.to_string()),
            Some(page) => ("page", page.to_string()),
        }));
        roles.push(("next", NEXT_CHEVRON.to_string()));
        let roles: Vec<(&str, &str)> = roles.iter().map(|(role, glyph)| (*role, glyph.as_str())).collect();
        slot_widths(theme, body_family, size, book, &roles).map(|widths| widths.iter().sum::<f64>())
    };
    let mut widest_sequence = sequence(&[])?;
    for page in (1..=total_pages).filter(|_| windowed) {
        widest_sequence = widest_sequence.max(sequence(&window(page as i64, total_pages as i64))?);
    }
    let first = ((total_pages - 1) * page_rows + 1).min(total_rows).to_string();
    let widest = PagerCut { reason, note_fits: true };
    let text = range_text(&first, &total_rows.to_string(), &total_rows.to_string(), Some(widest), true)?;
    let width = book.raw_advance(&text, &Font { family: measure::stand_in_family(body_family), size, weight: Some(400.0), italic: false, features: &tabular() }).map_err(diag::err_internal)?;
    Ok(Some(PagerCut { reason, note_fits: padding + width <= table_width - widest_sequence }))
}

/// The viewport of rows a pager pages through. `ends` are the rows' bottoms from the first row's top.
pub(super) struct Viewport<'a> {
    pub id: &'a str,
    /// The table's width, which the controls anchor their right edge to.
    pub width: f64,
    /// `int(outer_padding)`, where the row-range label starts.
    pub padding: f64,
    /// The pager's top.
    pub y: f64,
    pub height: f64,
    pub page_rows: usize,
    pub ends: &'a [f64],
    pub cut: Option<PagerCut>,
}

/// layout.rs:`emit_scroll_pagers`: one group naming the viewport, holding a pager per page, and the compact pager that
/// stands in past `POOL_PAGER_MAX_PAGES` and, under the page runtime (`runtime`), where a filter changes the page count.
pub(super) fn scroll_pagers(theme: &PaginatorStyle, body_family: &str, book: &FontBook, view: &Viewport, runtime: bool) -> Result<Node, Diagnostic> {
    let total = view.ends.len();
    let pages = total.div_ceil(view.page_rows);
    let per_page = pages <= POOL_PAGER_MAX_PAGES;
    let template = range_text("{first}", "{last}", "{total}", view.cut, view.cut.is_some_and(|cut| cut.note_fits))?;
    let ends: Vec<String> = view.ends.iter().map(|end| num_full(*end)).collect();
    let page_var = format!("{}_page", view.id);
    let pager = |id: String, page: usize, hidden: bool, compact: bool| -> Result<Node, Diagnostic> {
        let first = (page - 1) * view.page_rows;
        let range = (first + 1, (first + view.page_rows).min(total), total);
        let shown = if compact { 2 } else { pages as i64 };
        let controls = controls(theme, body_family, book, (page as i64, shown, shown), &page_var, (view.width, view.y, view.padding), range, compact, false, view.cut)?;
        Ok(Node::group(Role::Chrome, Attrs::new().quick("data-dbt-scroll-pager", id).set_if(hidden, "display", "none"), controls))
    };
    let mut children = Vec::new();
    for page in (1..=pages).filter(|_| per_page) {
        children.push(pager(page.to_string(), page, page != 1, false)?);
    }
    if runtime || !per_page {
        children.push(pager("compact".to_string(), 1, per_page, true)?);
    }
    let attrs = Attrs::new()
        .quick("data-dbt-scroll-range", total.to_string())
        .quick("data-dbt-scroll-for", view.id)
        .quick("data-template", template)
        .quick("data-row-ends", ends.join(","))
        .quick("data-viewport", num_full(view.height))
        .quick("data-page-rows", view.page_rows.to_string());
    Ok(Node::group(Role::Chrome, attrs, children))
}

/// A pooled table's pagers: each page's, and the compact one.
pub(super) struct PoolView<'a> {
    pub id: &'a str,
    pub width: f64,
    pub padding: f64,
    pub y: f64,
    pub per_page: usize,
    /// The data rows before each row, and in all as the last entry: a summary row takes no number.
    pub ranks: &'a [usize],
    /// The 1-based page the table opens on, which the compact pager names current.
    pub open: usize,
    pub cut: Option<PagerCut>,
}

/// layout.rs:`lay_out`'s pool branch: a pager per page (none past `POOL_PAGER_MAX_PAGES`, where only the compact one is drawn)
/// and the compact one, which shows from the start, the runtime relabeling it once a filter changes the page count.
pub(super) fn pool_pagers(theme: &PaginatorStyle, body_family: &str, book: &FontBook, view: &PoolView) -> Result<(Vec<Vec<Node>>, Vec<Node>), Diagnostic> {
    let total_rows = view.ranks.len() - 1;
    let data_rows = view.ranks[total_rows];
    let pages = total_rows.div_ceil(view.per_page);
    let page_var = format!("{}_page", view.id);
    let pagers = (1..=pages)
        .filter(|_| pages <= POOL_PAGER_MAX_PAGES)
        .map(|page| {
            let first = (page - 1) * view.per_page;
            controls(theme, body_family, book, (page as i64, pages as i64, pages as i64), &page_var, (view.width, view.y, view.padding), (view.ranks[first] + 1, view.ranks[(first + view.per_page).min(total_rows)], data_rows), false, false, view.cut)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let compact = controls(theme, body_family, book, (view.open as i64, 2, 2), &page_var, (view.width, view.y, view.padding), (1, view.ranks[view.per_page.min(total_rows)], data_rows), true, false, view.cut)?;
    Ok((pagers, compact))
}

/// layout.rs:`paginator_window`: the numeric pages around `page` with an ellipsis for each gap, `None`.
pub(super) fn window(page: i64, total: i64) -> Vec<Option<i64>> {
    let mut must_show: Vec<i64> = (1..=BOUNDARY_COUNT.min(total)).collect();
    must_show.extend((total - BOUNDARY_COUNT + 1).max(1)..=total);
    must_show.extend((page - SIBLING_COUNT).max(1)..=(page + SIBLING_COUNT).min(total));
    must_show.sort_unstable();
    must_show.dedup();
    let mut items = Vec::new();
    let mut prev = 0;
    for p in must_show {
        if p > prev + 1 {
            items.push(None);
        }
        items.push(Some(p));
        prev = p;
    }
    items
}

/// layout.rs:`PaginatorTheme.font.size_or(11.0)` as an integer: the label's and the glyphs' size.
pub(super) fn font_size(theme: &PaginatorStyle) -> Result<i64, Diagnostic> {
    let size = theme.font.as_ref().and_then(|font| font.size).ok_or_else(|| diag::err_internal("style.charts.table.paginator.font.size is unset after the theme cascade"))?;
    Ok(size as i64)
}

/// A pager item: its role in the control, the glyph it draws and the page it targets (`0` is disabled).
struct Item {
    role: &'static str,
    glyph: String,
    target: String,
}

/// layout.rs:`render_pagination_controls` for a static export: the muted row-range label, then right-anchored chevrons
/// and windowed page numbers, each clickable one with a hit rect `table_scroll.js` or `table_pagination.js` reads. The
/// window counts `total_pages` and only the pages up to `last_enabled` are clickable (a capped export draws fewer pages
/// than it counts). `compact` names its neighbors relatively and draws no page numbers: the host runtime knows the
/// filtered page count, this render does not. `interactive` (a live host) has each clickable item commit the variable it
/// names (`data-dbt-page-var`), where an export names only the target its inline script toggles.
pub(super) fn controls(theme: &PaginatorStyle, body_family: &str, book: &FontBook, (page, total_pages, last_enabled): (i64, i64, i64), page_var: &str, (width, y, padding): (f64, f64, f64), (row_start, row_end, total_rows): (usize, usize, usize), compact: bool, interactive: bool, cut: Option<PagerCut>) -> Result<Vec<Node>, Diagnostic> {
    let (prev_target, next_target) = if compact {
        ("prev".to_string(), "next".to_string())
    } else {
        ((if page > 1 { page - 1 } else { 0 }).to_string(), (if page < last_enabled { page + 1 } else { 0 }).to_string())
    };
    let mut sequence = vec![Item { role: "prev", glyph: PREV_CHEVRON.to_string(), target: prev_target }];
    let items = if compact { Vec::new() } else { window(page, total_pages) };
    for item in items {
        sequence.push(match item {
            None => Item { role: "ellipsis", glyph: ELLIPSIS.to_string(), target: "0".to_string() },
            Some(p) => Item { role: "page", glyph: p.to_string(), target: (if p <= last_enabled { p } else { 0 }).to_string() },
        });
    }
    sequence.push(Item { role: "next", glyph: NEXT_CHEVRON.to_string(), target: next_target });

    let size = font_size(theme)? as f64;
    let text_y = y + 18.0;
    // The hit rect hugs the glyph tightly so the cursor matches the visible character: adjacent rects never touch.
    let (rect_w, rect_h, rect_y) = (size + 6.0, (size * 1.8).max(18.0), y + 4.0);
    let family = measure::stand_in_family(body_family);
    let advance = |text: &str| book.raw_advance(text, &Font { family, size, weight: Some(400.0), italic: false, features: &tabular() }).map_err(diag::err_internal);
    let roles: Vec<(&str, &str)> = sequence.iter().map(|item| (item.role, item.glyph.as_str())).collect();
    let slot_widths = slot_widths(theme, body_family, size, book, &roles)?;
    let sequence_left = width - slot_widths.iter().sum::<f64>();
    let mut centers = Vec::with_capacity(sequence.len());
    let mut slot_left = sequence_left;
    for slot_width in &slot_widths {
        centers.push(slot_left + slot_width / 2.0);
        slot_left += slot_width;
    }
    // An ellipsis sits midway between its neighbors' ink edges, so the gap on each side is equal whatever the digit counts.
    for i in 0..sequence.len() {
        if sequence[i].role == "ellipsis" {
            let prev_edge = centers[i - 1] + advance(&sequence[i - 1].glyph)? / 2.0;
            let next_edge = centers[i + 1] - advance(&sequence[i + 1].glyph)? / 2.0;
            centers[i] = (prev_edge + next_edge) / 2.0;
        }
    }

    let mut nodes = Vec::new();
    // A page holding only total rows reads as its last data row. The label is dropped, never shrunk, if it would
    // collide with the right-anchored sequence.
    let (first, last, total) = (row_start.min(row_end).to_string(), row_end.to_string(), total_rows.to_string());
    // The range and the note, else the range alone, else nothing.
    for with_note in [cut.is_some_and(|cut| cut.note_fits), false] {
        let label = range_text(&first, &last, &total, cut, with_note)?;
        if padding + advance(&label)? <= sequence_left {
            let attrs = Attrs::new()
                .quick("class", "dbt-paginator-label")
                .quick("font-size", (size as i64).to_string())
                .quick("fill", theme.color_inactive.as_str())
                .quick("font-family", body_family)
                .quick("font-weight", theme.weight_inactive.to_string())
                .quick("style", "font-variant-numeric: tabular-nums;")
                .set_if(compact, "data-dbt-pager-label", "");
            nodes.push(Node::text(Role::Label, (padding, text_y), attrs, label.as_str(), crate::text::line_ink((padding, text_y), advance(&label)?, size, "start")));
            break;
        }
    }

    let mut glyphs = Vec::new();
    for (item, &center) in sequence.iter().zip(&centers) {
        let active = item.role == "page" && item.target == page.to_string();
        let disabled_chevron = matches!(item.role, "prev" | "next") && item.target == "0";
        let disabled_page = item.role == "page" && item.target == "0";
        // A chevron that cannot page keeps its slot, so the pager never shifts, but draws nothing.
        let chevron_disabled = "transparent";
        let (color, weight, clickable) = if active {
            (theme.color_active.as_str(), theme.weight_active, false)
        } else if disabled_chevron {
            (chevron_disabled, theme.weight_chevron, false)
        } else if disabled_page {
            (theme.color_disabled.as_str(), theme.weight_inactive, false)
        } else if matches!(item.role, "prev" | "next") {
            (theme.color_active.as_str(), theme.weight_chevron, true)
        } else if item.role == "ellipsis" {
            (theme.color_inactive.as_str(), theme.weight_inactive, false)
        } else {
            (theme.color_inactive.as_str(), theme.weight_inactive, true)
        };
        if clickable {
            let attrs = Attrs::new().quick("class", "dbt-page-target").quick("fill", "transparent").quick_some("data-dbt-page-var", interactive.then_some(page_var)).quick("data-dbt-page-target", item.target.as_str());
            glyphs.push(Node::rect(Role::Chrome, (center - rect_w / 2.0, rect_y, rect_w, rect_h), attrs));
        }
        let attrs = Attrs::new()
            .quick("font-size", size.to_string())
            .quick("fill", color)
            .quick("text-anchor", "middle")
            .quick("font-family", body_family)
            .quick("font-weight", weight.to_string())
            .quick("class", "dbt-paginator-glyph")
            .quick("style", "font-variant-numeric: tabular-nums;")
            .quick("data-paginator-role", item.role)
            .set_if(compact, "data-dbt-fill-enabled", theme.color_active.as_str())
            .set_if(compact, "data-dbt-fill-disabled", if matches!(item.role, "prev" | "next") { chevron_disabled } else { theme.color_disabled.as_str() })
            .quick_some("data-pagination-current", active.then_some(page_var));
        glyphs.push(Node::text(Role::Label, (center, text_y), attrs, item.glyph.as_str(), crate::text::line_ink((center, text_y), advance(&item.glyph)?, size, "middle")));
    }
    nodes.push(Node::group(Role::Chrome, Attrs::new().quick("class", "dbt-paginator").quick("data-paginator", page_var), glyphs));
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_result_reads_its_total_with_a_plus_and_the_note_only_where_it_fits() {
        let cut = |note_fits| Some(PagerCut { reason: TruncationReason::MaxRows, note_fits });
        assert_eq!(range_text("1", "2", "5", None, false).unwrap(), "1\u{2013}2 / 5");
        assert_eq!(range_text("1", "2", "5", cut(true), false).unwrap(), "1\u{2013}2 / 5+");
        assert_eq!(range_text("1", "2", "5", cut(true), true).unwrap(), "1\u{2013}2 / 5+ \u{b7} truncated by row limit");
    }

    #[test]
    fn the_window_keeps_the_ends_and_the_neighbors_of_the_page_and_marks_each_gap() {
        assert_eq!(window(1, 3), [Some(1), Some(2), Some(3)]);
        assert_eq!(window(1, 6), [Some(1), Some(2), None, Some(6)]);
        assert_eq!(window(5, 6), [Some(1), None, Some(4), Some(5), Some(6)]);
        assert_eq!(window(3, 8), [Some(1), Some(2), Some(3), Some(4), None, Some(8)]);
    }
}
