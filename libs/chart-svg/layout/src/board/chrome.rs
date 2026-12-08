//! The chrome of tabs and details boards: the tab strip and the details summary bar, as typed laws
//! over the total [`Style`].
//!

use board_model::style::layout::{TabPosition, TabShape};
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use crate::board::card::dashed;
use crate::dash::rect_perimeter;
use crate::geom::px;
use crate::board::tree::Kind;
use scene::{Attrs, Node, PathData, Role, Run, Shape};

/// One tab of the strip: where it sits and the lines it draws.
#[derive(Debug, Clone, PartialEq)]
pub struct TabCell {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The label as drawn: the title in the tab case, cut with "…" to fit `max_width` on one line in a
    /// top bar and in a left rail.
    pub lines: Vec<String>,
    /// The label before it was cut, when it was; the cell's tooltip.
    pub full: Option<String>,
}

/// The tab strip of one tabs layout.
#[derive(Debug, Clone, PartialEq)]
pub struct TabStrip {
    /// `frame.card_padding`: the strip sits this far below its slot's top, like card ink.
    pub inset: f64,
    pub position: TabPosition,
    pub cells: Vec<TabCell>,
}

impl TabStrip {
    /// `tab_content_offset`, `tab_rail_extent`: where the pane starts (below the inset bar, or
    /// right of the rail and a card-padding gutter) and the height a left rail needs.
    pub fn kind(&self, style: &Style) -> Kind {
        match self.position {
            TabPosition::Top => Kind::Tabs { pane_offset: 0.0, pane_top: self.inset + style.layout.tabs.bar_height, rail: 0.0 },
            TabPosition::Left => Kind::Tabs {
                pane_offset: self.cells.first().map_or(0.0, |cell| cell.width) + self.inset,
                pane_top: 0.0,
                rail: self.inset + self.cells.iter().map(|cell| cell.height).sum::<f64>(),
            },
        }
    }
}

/// `tab_label_measurer`: a label's advance at the active weight, so a tab does not resize when
/// the selection moves. A weight that is no keyword or number is measured on the family's own instance
/// (`font_measure.py::get_weighted_font_measurer`).
fn measure(book: &FontBook, style: &Style, text: &str) -> Result<f64, Diagnostic> {
    let tabs = &style.layout.tabs;
    let Some(weight) = measure::fonts::css_weight_axis(&tabs.active_weight).map_err(diag::err_internal)? else {
        let file = book.file(measure::font_files::font_file(tabs.font.family.as_str())).map_err(diag::err_internal)?;
        return Ok(file.measurer(0, None).measure(text, tabs.font.size));
    };
    let font = Font {
        family: tabs.font.family.as_str(),
        size: tabs.font.size,
        weight: Some(weight),
        italic: false,
        features: &[],
    };
    book.weighted_advance(text, &font)
        .map_err(diag::err_internal)
}

/// The strip of tabs titled `titles`: `tab_labels` (the tab case applied), `tab_cell_width` (label plus
/// padding, whole pixels, within `min_width` and `max_width`) and a one-line `fit_lines` for each. A left rail gives
/// every cell the widest width; a label is one line, cut with an ellipsis, in a rail and in a bar.
pub fn tab_strip(
    style: &Style,
    titles: &[&str],
    book: &FontBook,
) -> Result<TabStrip, Diagnostic> {
    let tabs = &style.layout.tabs;
    let position = tabs.position;
    let room = tabs.max_width - 2.0 * tabs.padding_x;
    let width_of = |text: &str| measure(book, style, text);
    let labels = titles
        .iter()
        .map(|title| display_text::case::apply_case(title, tabs.font.case.as_str()).map_err(diag::err_internal))
        .collect::<Result<Vec<_>, _>>()?;
    let cell_width = |label: &str| -> Result<f64, Diagnostic> {
        Ok((width_of(label)? + 2.0 * tabs.padding_x).ceil().max(tabs.min_width).min(tabs.max_width))
    };
    let mut cells = Vec::new();
    let mut x = 0.0;
    let mut y = 0.0;
    let rail_width = match position {
        TabPosition::Left => labels.iter().map(|label| cell_width(label)).collect::<Result<Vec<_>, _>>()?.into_iter().fold(0.0_f64, f64::max),
        TabPosition::Top => 0.0,
    };
    for label in labels {
        let shown = measure::fit::fit_lines(&label, room, &width_of, Some(1))?.lines.into_iter().next().unwrap_or_else(|| label.clone());
        let full = (shown != label).then_some(label.clone());
        match position {
            TabPosition::Top => {
                let width = cell_width(&label)?;
                cells.push(TabCell { x, y: 0.0, width, height: tabs.bar_height, full, lines: vec![shown] });
                x += width;
            }
            TabPosition::Left => {
                cells.push(TabCell { x: 0.0, y, width: rail_width, height: tabs.bar_height, full, lines: vec![shown] });
                y += tabs.bar_height;
            }
        }
    }
    Ok(TabStrip { inset: style.frame.card_padding, position, cells })
}

/// How far a pill sits inside its cell, so neighboring cells' pills never touch.
const PILL_INSET: f64 = 4.0;

/// `svg_utils.selection_boxes` with no padding: both rects span the cell snapped to whole pixels.
fn box_rect(class: &str, (x, y, w, h): (f64, f64, f64, f64)) -> Node {
    Node::rect(
        Role::Chrome,
        (x, y, w, h),
        Attrs::new().set("class", class).set("fill", "transparent"),
    )
}

/// `render_tabs_layout`'s bar: a group holding the outline of the active tab joined to the baseline (a
/// top bar) or to the rule along the rail's right edge (a left rail), then a cell per tab (inactive ones
/// link to `hrefs[i]`, a tab with an `authored` path carries it, an empty one none), the group placed `inset` below the
/// slot. `width` and `height` are the layout's. A `pane_fill` that paints (neither empty nor `transparent`)
/// is the open pane's background, drawn under the outline as the same walk met at the bar's (or rail's) outer
/// edge: its only area is the tab, and it touches the pane. The selected label is then the pane's title, in
/// `pane_ink` where that reads on `fill_canvas`, the fill over what is behind it (`ink_on_fill`; `None` when that
/// is no opaque color), and the fill names the ink the label takes on the bare bar, which the page shows while a
/// clicked tab loads. That is the `folder` shape; `underline` and `pill` skip the pane fill and the
/// outline: the selected tab is a rect (a stretch of rule, or a rounded box) in the bar ink, and its label is inked
/// to read on that (the bar ink itself on an underline, white or black on a pill). The one element the page
/// script moves to a clicked tab carries `data-dbt-tab-mark`, valued by shape.
pub fn draw_tab_strip(
    book: &FontBook,
    style: &Style,
    strip: &TabStrip,
    (pane_fill, pane_ink, fill_canvas): (&str, &str, Option<&str>),
    active: usize,
    hrefs: &[String],
    authored: &[String],
    width: f64,
    height: f64,
) -> Result<Node, Diagnostic> {
    let tabs = &style.layout.tabs;
    let left = strip.position == TabPosition::Left;
    let family = &tabs.font.family;
    let ink = |color: &board_model::facet::Color| color.as_str().to_string();
    let (bar_ink, inactive_ink) = (
        ink(&style.title.font.color),
        ink(&style.variables.font.color),
    );
    let painted = !pane_fill.is_empty() && pane_fill != "transparent";
    let active_ink = match (tabs.shape, fill_canvas) {
        (TabShape::Underline, _) => bar_ink.clone(),
        (TabShape::Pill, _) => dbt_charts_color::ink_on_fill("#ffffff", &bar_ink).map_err(diag::err_internal)?,
        (TabShape::Folder, Some(canvas)) if painted => {
            dbt_charts_color::ink_on_fill(pane_ink, canvas).map_err(diag::err_internal)?
        }
        (TabShape::Folder, _) => bar_ink.clone(),
    };
    let stroke = tabs.border.width;
    let cell = &strip.cells[active];
    let end = strip.cells.last().map_or(0.0, |c| if left { c.y + c.height } else { c.x + c.width });
    let outline = |joint: f64| if left {
        let (rule_x, outer_x) = (joint, stroke / 2.0);
        let (top, bottom) = (cell.y + stroke / 2.0, cell.y + cell.height - stroke / 2.0);
        let radius = tabs.border.radius.min((bottom - top) / 2.0).min(rule_x - outer_x);
        PathData::new()
            .move_to(rule_x, 0.0)
            .line_to(rule_x, top)
            .line_to(outer_x + radius, top)
            .arc_to(radius, false, outer_x, top + radius)
            .line_to(outer_x, bottom - radius)
            .arc_to(radius, false, outer_x + radius, bottom)
            .line_to(rule_x, bottom)
            .line_to(rule_x, (height - strip.inset).max(end))
    } else {
        let (top, left, right) = (
            stroke / 2.0,
            cell.x + stroke / 2.0,
            cell.x + cell.width - stroke / 2.0,
        );
        let radius = tabs.border.radius.min((right - left) / 2.0).min(joint - top);
        PathData::new()
            .move_to(0.0, joint)
            .line_to(left, joint)
            .line_to(left, top + radius)
            .arc_to(radius, true, left + radius, top)
            .line_to(right - radius, top)
            .arc_to(radius, true, right, top + radius)
            .line_to(right, joint)
            .line_to(width.max(end), joint)
    };
    let (edge, rule_joint) = if left { (cell.width, cell.width - stroke / 2.0) } else { (tabs.bar_height, tabs.bar_height - stroke / 2.0) };
    // The page script moves the element carrying `data-dbt-tab-mark` to a clicked tab; its value names the shape.
    let mark = tabs.shape.as_str();
    let rule = |path: PathData, marked: bool| {
        let line = Attrs::new()
            .set("fill", "none")
            .set("stroke", tabs.border.color.as_str())
            .num("stroke-width", stroke)
            .set("stroke-linejoin", "round");
        let line = dashed(line, &tabs.border, None);
        Node::path(Role::Chrome, path, if marked { line.set("data-dbt-tab-mark", mark) } else { line })
    };
    let mut parts = Vec::new();
    match tabs.shape {
        TabShape::Folder => {
            if painted {
                parts.push(Node::path(
                    Role::Chrome,
                    outline(edge),
                    Attrs::new().set("fill", pane_fill).set("data-bar-ink", bar_ink.as_str()),
                ));
            }
            parts.push(rule(outline(rule_joint), true));
        }
        TabShape::Underline => {
            // The bar's rule along the pane's edge, and over it the selected tab's stretch in the bar ink.
            let extent = if left { (height - strip.inset).max(end) } else { width.max(end) };
            parts.push(rule(
                if left {
                    PathData::new().move_to(rule_joint, 0.0).line_to(rule_joint, extent)
                } else {
                    PathData::new().move_to(0.0, rule_joint).line_to(extent, rule_joint)
                },
                false,
            ));
            let thickness = (2.0 * stroke).max(2.0);
            let (x, y, w, h) = if left {
                (cell.width - thickness, cell.y, thickness, cell.height)
            } else {
                (cell.x, tabs.bar_height - thickness, cell.width, thickness)
            };
            parts.push(Node::new(
                Role::Chrome,
                Attrs::new().set("fill", bar_ink.as_str()).set("data-dbt-tab-mark", mark),
                Shape::Rect { x, y, w, h, rx: 0.0 },
            ));
        }
        TabShape::Pill => {
            let (w, h) = (cell.width - 2.0 * PILL_INSET, cell.height - 2.0 * PILL_INSET);
            parts.push(Node::new(
                Role::Chrome,
                Attrs::new().set("fill", bar_ink.as_str()).set("data-dbt-tab-mark", mark),
                Shape::Rect { x: cell.x + PILL_INSET, y: cell.y + PILL_INSET, w, h, rx: h / 2.0 },
            ));
        }
    }
    let line_step = tabs.font.size * tabs.font.line_height;
    for (i, cell) in strip.cells.iter().enumerate() {
        let is_active = i == active;
        let weight = if is_active {
            &tabs.active_weight
        } else {
            &tabs.inactive_weight
        };
        // A rail's labels share its left edge; a top tab centers its own.
        let (text_x, anchor) = if left { (tabs.padding_x, "start") } else { (cell.width / 2.0, "middle") };
        // The lines sit centered on the cell's middle, one line step apart.
        let baselines: Vec<f64> = (0..cell.lines.len())
            .map(|n| cell.height / 2.0 + tabs.title_baseline_offset + (n as f64 - (cell.lines.len() as f64 - 1.0) / 2.0) * line_step)
            .collect();
        let runs = match cell.lines.as_slice() {
            [line] => vec![Run::Chars(scene::Chars::new(line.as_str(), scene::Escape::Attr))],
            lines => lines
                .iter()
                .zip(&baselines)
                .map(|(line, y)| Run::Tspan {
                    x: Some(text_x),
                    y: Some(*y),
                    dx: None,
                    dy: None,
                    attrs: Attrs::new(),
                    runs: vec![Run::Chars(scene::Chars::new(line.as_str(), scene::Escape::Attr))],
                })
                .collect(),
        };
        let text_attrs = Attrs::new()
            .set("text-anchor", anchor)
            .set("font-family", family.as_str())
            .num("font-size", tabs.font.size)
            .set(
                "fill",
                if is_active {
                    active_ink.as_str()
                } else {
                    inactive_ink.as_str()
                },
            )
            .set("font-weight", weight.as_str());
        let text = crate::text::node(book, Role::Label, (text_x, baselines[0]), text_attrs, runs)
            .map_err(diag::err_internal)?;
        // A cut label's words ride in a `<title>` ahead of the boxes.
        let tooltip = cell.full.iter().map(|full| {
            let title = scene::Element {
                tag: "title".to_string(),
                attrs: Attrs::new(),
                children: vec![scene::Child::Text(scene::Chars::new(
                    full.as_str(),
                    scene::Escape::Attr,
                ))],
            };
            Node::element(title)
        });
        let children: Vec<Node> = tooltip
            .chain([
                box_rect("dbt-box-outer", (0.0, 0.0, px(cell.width), px(cell.height))),
                box_rect("dbt-box-inner", (0.0, 0.0, px(cell.width), px(cell.height))),
                text,
            ])
            .collect();
        let tab_attrs = |attrs: Attrs| {
            attrs
                .set("role", "tab")
                .set("aria-selected", is_active.to_string())
                .extend(if authored[i].is_empty() { Attrs::new() } else { authored_attrs(&authored[i]) })
        };
        let tab = if is_active {
            Node::group(Role::Chrome, tab_attrs(Attrs::new()), children)
        } else {
            Node::new(
                Role::Chrome,
                tab_attrs(Attrs::new().set("href", hrefs[i].as_str())),
                Shape::Link(children),
            )
        };
        parts.push(tab.translate(cell.x, cell.y));
    }
    let list = Attrs::new().set("role", "tablist");
    Ok(Node::group(
        Role::Chrome,
        Attrs::new(),
        vec![Node::group(
            Role::Chrome,
            if left { list.set("aria-orientation", "vertical") } else { list },
            parts,
        )],
    )
    .translate(0.0, strip.inset))
}

/// `svg_utils.authored_attrs` for a tab: its pane's path, keyed by the label the tab shows.
fn authored_attrs(path: &str) -> Attrs {
    Attrs::new()
        .set("data-authored-path", path)
        .set("data-authored-kind", "tab")
}

/// `render_details_summary`'s height: `layout.details.summary_height`.
pub fn summary_height(style: &Style) -> f64 {
    style.layout.details.summary_height
}

/// `render_details_summary`: the bar's rect, the disclosure arrow and the label in one link to `href`.
/// The collapsed bar is filled with the table's row stripe, the expanded one with its header
/// background, and neither (`none`) when the theme sets none.
pub fn draw_details_bar(
    book: &FontBook,
    style: &Style,
    label: &str,
    expanded: bool,
    href: &str,
    width: f64,
) -> Result<Node, Diagnostic> {
    let details = &style.layout.details;
    let table = &style.charts.table;
    let fill = if expanded {
        table.header.background.as_ref()
    } else {
        table
            .row
            .stripe
            .as_ref()
            .and_then(|stripe| stripe.color.as_ref())
    };
    let ink = style.title.font.color.as_str();
    let (height, base) = (
        details.summary_height,
        details.summary_height / 2.0 + details.text_baseline_offset,
    );
    let rect = Node::new(
        Role::Chrome,
        dashed(
            Attrs::new()
                .set("fill", fill.map_or("none", |c| c.as_str()))
                .set("stroke", style.border.color.as_str())
                .num("stroke-width", details.border.width),
            &details.border,
            Some(rect_perimeter(width, height, details.border.radius)),
        )
        .set("class", "dbt-details-toggle"),
        Shape::Rect {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
            rx: details.border.radius,
        },
    );
    // The page's CSS paints both in the details font; its `500` weight is the label's alone.
    let family = details.font.family.as_str();
    let glyph = if expanded { "\u{25bc}" } else { "\u{25b6}" };
    let text_at = |at, size, weight, text: &str| {
        let runs = vec![Run::Chars(scene::Chars::new(text, scene::Escape::Attr))];
        crate::text::ink_in(book, at, &runs, (family, size, weight), "start").map(|bounds| (runs, bounds)).map_err(diag::err_internal)
    };
    let (arrow_runs, arrow_ink) = text_at((details.arrow.x, base), details.arrow.font.size, "normal", glyph)?;
    let arrow = Node::new(
        Role::Label,
        Attrs::new().num("font-size", details.arrow.font.size).set("fill", ink),
        Shape::Text { at: (details.arrow.x, base), bounds: arrow_ink, runs: arrow_runs },
    );
    let (label_runs, label_ink) = text_at((details.label_x, base), details.font.size, "500", label)?;
    let text = Node::new(
        Role::Label,
        Attrs::new().num("font-size", details.font.size).set("fill", ink).set("font-weight", "500"),
        Shape::Text { at: (details.label_x, base), bounds: label_ink, runs: label_runs },
    );
    Ok(Node::new(
        Role::Chrome,
        Attrs::new().set("href", href),
        Shape::Link(vec![rect, arrow, text]),
    ))
}

/// The border around an expanded section, as tall as its summary and content.
pub fn draw_details_border(style: &Style, width: f64, height: f64, live: bool) -> Node {
    let details = &style.layout.details;
    Node::new(
        Role::Chrome,
        dashed(
            Attrs::new()
                .set("fill", "none")
                .set("stroke", style.border.color.as_str())
                .num("stroke-width", details.border.width),
            &details.border,
            Some(rect_perimeter(width, height, details.border.radius)),
        )
        .set_if(live, "data-dbt-flow-bg", ""),
        Shape::Rect {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
            rx: details.border.radius,
        },
    )
}
