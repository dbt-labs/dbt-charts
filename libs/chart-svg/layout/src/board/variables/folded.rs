//! The two folded forms of the filters, which look nothing alike.
//!
//! * **The float chip**: `position: float`. A small Filters button at the content right edge of its board (or
//!   nested section), detached from the board, with a menu of every filter that opens on hover or click (or starts open, when
//!   `collapsed: false`). It is the only form a float board has: it never unfolds into a strip, and it takes
//!   no height. A live page gets [`overlay`], data the runtime builds the chip from at the UI's own size; an
//!   export gets [`chip`], the board's own drawing of the chip with a read-out of the set filters.
//! * **The folded bar** ([`bar`]): the form an `inline` or `block` strip folds to. A
//!   read-only read-out of the set filters, and a caret at the strip's right end that unfolds the
//!   strip again. It has no button, no menu, no hover and no popover.
//!
//! A live float board's Filters button and "Reset all", the menu's outline, and both strip forms' caret, are the
//! runtime's HTML and SVG: an export carries only the read-out.
//!
//! # Live page and export
//!
//! One render serves two hosts, told apart by `Controls::live` (`RenderEnv::interactive_controls`: the page ships the
//! variables runtime, as `dct serve`, Cloud and the Playground do). A static export (`dct render`, a downloaded
//! svg, png or pdf, a static HTML file) ships no runtime, so no field can be overlaid and no strip can fold:
//!
//! * **Live:** an `inline` or `block` board draws the open grid (labels above the fields unless
//!   `label_placement: beside`) and the folded bar, one the start form and one the hidden alt, with the caret slot and
//!   every hook of the contract below. A float board draws no chip: it carries the menu's data.
//! * **Export:** an `inline` or `block` board draws ONE line of read-out of every visible filter, set or
//!   not ("Status: All  Region: EMEA"), the drawing the folded bar's read-out uses ([`export_bar`]), with "+N" for what does
//!   not fit. It has no caret slot, grid, alt form or fold attribute, and it ignores `label_placement` and `collapsed`: a
//!   reader of a static page has no value to pick, so two lines (a label over its field) would only be height. Under
//!   `inline` the line sits on the title's line when every filter fits beside the title, else on a line of its own
//!   under it. A float export draws the chip's read-out of the set filters.
//!
//! The downloads Cloud offers are fetches of the board in another format, never the page's own drawing saved, so they
//! are exports: there is no second render path.
//!
//! # Runtime contract
//!
//! The rest of this section describes a live page.
//!
//! ## Float
//!
//! A float board draws one `<g data-dbt-variables data-dbt-position="float">` that draws nothing and takes no
//! height: the runtime builds the chip from it as HTML in a lane fixed at the content right edge of the board's
//! own section, its middle on the middle of the title's first line, sticking below the top of the visible area
//! (the window or scrolling container, below the host's chrome) while the section scrolls past and leaving with
//! it, so the chip is the UI's size at any board scale and each nested board keeps its own. Chips that would
//! overlap stack down, the outer board's above a nested one's. It carries no `data-dbt-fold-*` attribute and
//! has no alt form: nothing folds or unfolds. A board with no solid canvas to fill the menu with (a gradient,
//! pattern or `url()` background) cannot draw it and is an error.
//!
//! * Hooks the runtime reads: `data-dbt-float-anchor` (the content-wide box whose right edge and middle the chip
//!   takes), `data-dbt-float-start` (`open` or `closed`: the menu's state when the page loads,
//!   from `collapsed`), `data-dbt-strip-key`, `data-dbt-set-count`, `data-dbt-reset-all-text`,
//!   `data-dbt-section-name` (the Filters button's words), and the hidden menu `data-dbt-panel` with its
//!   `data-dbt-panel-*` geometry and `data-dbt-cell` cells. The menu's controls carry no Cloud authoring
//!   handles (`data-authored-path`).
//! * The runtime adds the lane (Reset all, then the Filters button); the button opens the menu on hover after
//!   a beat or on a click (a click keeps it open; touch is click-only), and the menu starts open as if
//!   click-kept when `data-dbt-float-start` says so, unless the reader closed it in this tab.
//! * An export draws the chip itself (see [`chip`]): the one-row read-out of the set filters at the board's top
//!   right, with `data-dbt-variables-box`, `data-dbt-strip-values` and the menu, no runtime to read them.
//!
//! ## Everything else
//!
//! Every board with a visible filter and no `float` position has two forms of them, the open strip and the
//! folded bar, and a reader can switch between them whatever `style.variables.collapsed` started them in.
//! A board with no visible filter carries none of what follows.
//!
//! * **The start form** is the visible `<g data-dbt-variables>` of each board (the root's, and a nested
//!   board's in its own `<svg>`), laid out as-is. It carries:
//!   * `data-dbt-fold-start="open|folded"`: which form it is. Folded is the bar
//!     (`data-dbt-folded="true"`); open is the ordinary strip (`data-dbt-variables-static`).
//!   * `data-dbt-fold-open-height` and `data-dbt-fold-folded-height`: what the open and the folded
//!     form each add to the board's layout above its charts, in pixels, measured against a board
//!     with no filters (title, text and gaps included). Only the difference is meant: `open - folded`
//!     is how far the charts move down when unfolding.
//!   * `data-dbt-fold-text` ("Fold filters") and `data-dbt-unfold-text` ("Unfold filters"): the caret's
//!     labels, in the board's language.
//! * **"Reset all"** (a strip of two or more filters): the same text action as the float chip's lane, added by
//!   the runtime as a `.dbt-filter-reset-all` button at the caret's row, its right edge at `data-dbt-reset-all-x`
//!   (anchor rect, the strip's units), just left of the caret. The open strip's group carries its words
//!   (`data-dbt-reset-all-text`) and `data-dbt-reset-all-set` when any filter, or chart view, differs from its
//!   default. The runtime shows it only while the open form is shown and that mark is there; a click returns
//!   every filter to its default. The grid's room keeps its width whether or not it shows, so it moves no field.
//!   The folded bar has none.
//! * **The toggle's slot:** both forms keep a box free at their right end for the runtime's one fold toggle
//!   (chevron-up on the open strip, chevron-down on the folded bar): the open strip's grid lays out
//!   in the strip's width less that box, the variables gap and "Reset all"'s room, and the bar's read-out ends before it.
//!   The anchor rect (`data-dbt-variables-box`, the strip's own coordinates, full width) carries
//!   `data-dbt-fold-slot-x`, `data-dbt-fold-slot-y`, `data-dbt-fold-slot-width` and `data-dbt-fold-slot-size`: the
//!   box is at `x`, `y`, `width` wide and `size` high (a control row, ending at the strip's right edge). Its `x`,
//!   `y`, `width` and `size` are the same in both forms, so the toggle never moves.
//!   * It is a labeled, borderless toggle: `data-dbt-fold-slot-text` holds its words, "Filters" and, when any
//!     filter is set, " · N" for how many. It is as tall as the label line.
//!   * Under `inline` it is centered on the first row of fields in the open strip, below its label line, and on
//!     the read-out in the bar: the row the title rides, so it keeps its place beside the title either way.
//!   * Under `block` it is at `y` 0 with the labels above the fields: a heading row ("Region: Team: ... Reset all,
//!     Filters · 2") whose center the bar's read-out shares, so the bar is that row high. With `label_placement:
//!     beside` there is no label line, so the toggle keeps the same height and is centered on the strip's first
//!     row, the bar's one row.
//!   * An `inline` strip whose fields do not fit the title's line is drawn as `block` entirely (`compose`).
//! * **The folded bar** is one row: `data-dbt-strip-values` (the read-out, set filters only, read-only; a
//!   `block` bar reads from the left edge, an `inline` bar packs against the caret), with
//!   `<g data-dbt-strip-more>` holding "+N" for what does not fit, and `data-dbt-strip-key` (the key the
//!   reader's choice is kept under). It has no panel, no "Reset all", no control a reader can bind.
//! * **The alt form** is `<g data-dbt-fold-alt="open|folded" display="none">`, a sibling of the start
//!   form, wrapping the other form's complete `<g data-dbt-variables>` at its own place in the board's
//!   frame (the wrapper carries the `translate`). Its value says which form it holds. A swap shows the
//!   alt (drop `display`) and hides the form that was visible (set `display="none"` on it, or on a
//!   wrapper the runtime makes), and the roles flip. The controls inside a hidden form are inert copies
//!   of the visible form's: bind controls only in the form being shown.
//!   * Where the alt sits: a `block` strip folds to the bar on its own row under the title and
//!     text; `inline` folds to the bar on the title's line, in the same column the open controls
//!     use, the title unmoved (when the controls did not fit beside the title the strip is its own row,
//!     and folds to the bar on its own row). An `inline` board written `collapsed: true` starts as
//!     the bar, and its alt is `data-dbt-fold-alt="open"`: the open controls in the same column.
//! * **`data-dbt-below-variables`** groups hold everything a board lays out under its filters: its
//!   charts and rows (the root's includes the layout's background rectangle), and, when the title
//!   and the controls share a band (`inline`), the board's own text, which follows the band.
//!   Under every other position the text sits above the strip, in neither form's way, and stays out.
//!   A swap translates every one of a board's groups down by `open - folded` when unfolding (up when
//!   folding) alike, and grows or shrinks the `<svg>`'s `viewBox` and `height` by the same; the
//!   rects it draws outside these groups (the page's and a nested card's `data-dbt-flow-bg`) grow
//!   with it, the layout's own rectangle rides in its group. A nested board's swap also moves what
//!   sits below its card in the parent's layout. The layout's group is present, possibly empty,
//!   wherever the fold attributes are. The root's footer and timestamp are outside them: on a live
//!   page they are in the `data-dbt-flow-follow` group, which rides the bottom edge as the height
//!   changes. A float board has no such group.

use super::{
    anchor, control_group, draw_field, el, fold_room, label_line, label_text, ornament_gap, ornament_width, px, text_el,
    text_width, weighted_width, word, Align, Ink, Placed, SET_WEIGHT,
};
use bind::variables::{Control, Controls};
use board_model::style::style::Style;
use board_model::style::variables::{LabelPlacement, VariablesPosition};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Chars, Child, Element, Escape, Node};

/// How much shorter the float chip is than a field, so it reads as a tab and not a second control.
const CHIP_TRIM: f64 = 4.0;

/// The menu's column of fields, in pixels, whatever the board's width.
const COLUMN_WIDTH: f64 = 230.0;

/// Up to this many filters the menu has two columns; past it, three.
const TWO_COLUMN_MAX: usize = 10;

/// The Filters button's chrome around its icon and words: border, padding, icon and the gap after it.
const BUTTON_CHROME: f64 = 2.0 + 24.0 + 14.0 + 6.0;

/// The gap between "Reset all" and the button.
const LANE_GAP: f64 = 12.0;

/// Lucide `x`'s half extent, in em.
const CROSS_HALF: f64 = 0.3;

/// The reset cross's hit square.
pub(super) const CROSS_HIT: f64 = 18.0;
/// Between the reset cross's hit box and the ornament right of it.
pub(super) const CROSS_GAP: f64 = 4.0;

/// What the filters that are set read as, a row of them in a [`readout`].
fn ink_of<'a>(style: &'a Style, book: &'a FontBook) -> Ink<'a> {
    let vars = &style.variables;
    Ink {
        style,
        book,
        font_size: vars.font.size,
        label_family: vars.label.font.family.as_str().to_string(),
        value_family: vars.value.font.family.as_str().to_string(),
    }
}

/// The controls the viewer set, a hint standing in for a value excepted.
fn set_controls(controls: &Controls) -> Vec<&Control> {
    controls.list.iter().filter(|c| c.overridden && !c.hint).collect()
}

/// `data-dbt-strip-key`: the strip's controls by name, the key a reader's choice is kept under.
fn strip_key(controls: &Controls, path: &str) -> String {
    let names = controls.list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(",");
    format!("{path}:{names}")
}

/// The fold toggle at a strip's right end: a labeled pill, a chevron and "Filters" with how many are set, drawn by
/// the runtime (`text` is its words). It is as tall as a label line and centered on the row it shares with the
/// folded bar's read-out, so it is the same pill, in the same place, open or folded.
pub(super) struct Toggle {
    pub width: f64,
    pub height: f64,
    /// Its top within that row: a `block` strip's heading row, an `inline` strip's first row of fields.
    pub y: f64,
    pub text: String,
}

/// `controls`' fold toggle: the same in the open strip and the folded bar, so it never moves when toggled.
pub(super) fn toggle(controls: &Controls, style: &Style, book: &FontBook) -> Result<Toggle, Diagnostic> {
    let vars = &style.variables;
    let filters = word("controls.filters")?;
    let set = set_controls(controls).len();
    let text = if set == 0 { filters } else { format!("{filters} \u{b7} {set}") };
    // Whole pixels, so its box ends exactly at the strip's right edge in the drawing's whole-pixel attributes.
    let width = (BUTTON_CHROME + weighted_width(book, &text, vars.font.size, &vars.label.font, 400.0)?).ceil();
    let height = label_line(style);
    // Whole pixels: an odd label line in an even row sits half a pixel high, never blurred.
    let y = ((bar_row(style) - height) / 2.0).floor();
    Ok(Toggle { width, height, y, text })
}

/// The folded bar's row height. A `block` strip with its labels above has a heading row (the label line, where
/// the toggle and "Reset all" sit), and the bar is that row; otherwise one control row.
fn bar_row(style: &Style) -> f64 {
    let vars = &style.variables;
    match (vars.position, vars.label_placement) {
        (VariablesPosition::Block, LabelPlacement::Above) => label_line(style),
        _ => vars.container_height,
    }
}

/// The folded bar: one row holding the read-out of the set filters and the caret's slot at its right end.
/// `align` is the edge the read-out packs to, as the open strip's controls do. `controls` is not empty.
pub fn bar(
    controls: &Controls,
    width: f64,
    align: Align,
    path: &str,
    style: &Style,
    book: &FontBook,
) -> Result<(Node, f64), Diagnostic> {
    let vars = &style.variables;
    let ink = ink_of(style, book);
    let room = (width - fold_room(controls, style, book)?).max(1.0);
    let at = match align {
        Align::Start => 0.0,
        Align::End => room,
    };
    let height = bar_row(style);
    let (values, _) = readout(&ink, &set_controls(controls), room, at, align, height / 2.0)?;
    let toggle = toggle(controls, style, book)?;
    let anchor = anchor(width, height, align, Some((&toggle, toggle.y)), None);
    let attrs = Attrs::new()
        .set("data-dbt-variables", "true")
        .set("data-dbt-folded", "true")
        .set("data-dbt-strip-key", strip_key(controls, path))
        .set_if(
            controls.language.is_some(),
            "data-dbt-language",
            controls.language.clone().unwrap_or_default(),
        )
        .set("style", format!("--dbt-variable-field-border: {}", vars.border.color.as_str()));
    Ok((Node::element(el("g", attrs, vec![anchor, values])), height))
}

/// The export's filters: one row reading out every visible filter, "Label: value", with no caret slot, grid or
/// menu. A static page has no fields to pick a value with, so the filters are only read. `align` is the edge the
/// read-out packs to; the flag says every filter fit whole (none folded into a "+N"). `controls` is not empty.
pub fn export_bar(
    controls: &Controls,
    width: f64,
    align: Align,
    style: &Style,
    book: &FontBook,
) -> Result<(Node, f64, bool), Diagnostic> {
    let vars = &style.variables;
    let ink = ink_of(style, book);
    let at = match align {
        Align::Start => 0.0,
        Align::End => width,
    };
    let every: Vec<&Control> = controls.list.iter().collect();
    let (values, named) = readout(&ink, &every, width.max(1.0), at, align, bar_row(style) / 2.0)?;
    let attrs = Attrs::new()
        .set("data-dbt-variables", "true")
        .set("style", format!("--dbt-variable-field-border: {}", vars.border.color.as_str()));
    Ok((
        Node::element(el("g", attrs, vec![values])),
        bar_row(style),
        named == every.len(),
    ))
}

/// The float chip's `<g data-dbt-variables>`. `label` is the button's words, the Filters
/// word for the board and the section's title for a nested one. `canvas` is the opaque color the chip
/// paints on: the menu and button fill with it so what is under the chip never shows through. `reserve` is
/// the room to keep free at its left for the title: the chip takes no band, so its read-out is one row.
/// `controls` is not empty.
pub fn chip(
    controls: &Controls,
    width: f64,
    label: &str,
    path: &str,
    canvas: &str,
    style: &Style,
    book: &FontBook,
    reserve: f64,
) -> Result<Node, Diagnostic> {
    let vars = &style.variables;
    let ink = ink_of(style, book);
    let set = set_controls(controls);
    let reset_all = word("controls.reset_all")?;
    let button =
        BUTTON_CHROME + weighted_width(ink.book, &format!("{label} \u{b7} {}", set.len()), ink.font_size, &vars.label.font, 400.0)?;
    let reset = if set.is_empty() { 0.0 } else { text_width(ink.book, &reset_all, ink.font_size, &vars.label.font)? + LANE_GAP };
    let limit = (width - reserve - button - reset - lane_gap(&ink)).max(1.0);
    let (values, _) = readout(&ink, &set, limit, width, Align::End, vars.container_height / 2.0)?;
    let height = vars.container_height;
    let attrs = float_attrs(controls, label, path, set.len(), reset_all)
        .set("data-dbt-row-height", px(vars.container_height))
        .set("data-dbt-lane-gap", px(lane_gap(&ink)));
    let panel = panel(&ink, controls, canvas)?;
    Ok(float_group(attrs, controls, style, canvas, vec![anchor(width, height, Align::End, None, None), values, panel]))
}

/// A live float board's `<g data-dbt-variables>`: the hidden menu and the words and counts the runtime builds its
/// chip from, and nothing drawn. The runtime puts the chip at the anchor at the UI's own size, so no drawing
/// in the board (which scales with it) could stand for it. `open` is whether the menu starts open.
pub fn overlay(
    controls: &Controls,
    width: f64,
    label: &str,
    path: &str,
    canvas: &str,
    open: bool,
    style: &Style,
    book: &FontBook,
) -> Result<Node, Diagnostic> {
    let ink = ink_of(style, book);
    let attrs = float_attrs(controls, label, path, set_controls(controls).len(), word("controls.reset_all")?)
        .set("data-dbt-float-start", if open { "open" } else { "closed" });
    let panel = panel(&ink, controls, canvas)?;
    Ok(float_group(attrs, controls, style, canvas, vec![float_anchor(width, style.variables.container_height), panel]))
}

/// Where the runtime puts the chip: its right edge on the box's, its middle on the box's (the title's first line).
fn float_anchor(width: f64, height: f64) -> Element {
    el(
        "rect",
        Attrs::new()
            .set("data-dbt-float-anchor", "true")
            .set("class", "dbt-pointer-inert")
            .set("x", "0")
            .set("y", "0")
            .set("width", px(width))
            .set("height", px(height))
            .set("fill", "none"),
        vec![],
    )
}

/// What both forms of a float board's group say: which filters, the chip's words and how many are set.
fn float_attrs(controls: &Controls, label: &str, path: &str, set: usize, reset_all: String) -> Attrs {
    Attrs::new()
        .set("data-dbt-variables", "true")
        .set("data-dbt-position", "float")
        .set("data-dbt-strip-key", strip_key(controls, path))
        .set("data-dbt-section-name", label)
        .set("data-dbt-set-count", set.to_string())
        .set("data-dbt-reset-all-text", reset_all)
}

fn float_group(attrs: Attrs, controls: &Controls, style: &Style, canvas: &str, children: Vec<Element>) -> Node {
    let vars = &style.variables;
    let attrs = attrs
        .set_if(
            controls.language.is_some(),
            "data-dbt-language",
            controls.language.clone().unwrap_or_default(),
        )
        .set(
            "style",
            format!(
                "--dbt-variable-field-border: {}; --dbt-panel-ink: {}; --dbt-panel-bg: {}",
                vars.border.color.as_str(),
                vars.label.font.color.as_str(),
                canvas
            ),
        );
    Node::element(el("g", attrs, children))
}

/// The room between the chip's read-out and what the runtime puts left of the button.
fn lane_gap(ink: &Ink) -> f64 {
    3.0 * ink.vars().gap
}

/// One entry of the read-out: a set filter's muted name and inked value, or the "+N" that stands for the
/// filters there was no room for (no variable, no name).
struct Entry {
    variable: Option<String>,
    name: String,
    value: String,
    name_width: f64,
    width: f64,
}

fn entries(ink: &Ink, set: &[&Control]) -> Result<Vec<Entry>, Diagnostic> {
    let vars = ink.vars();
    let mut items = Vec::with_capacity(set.len() + 1);
    for control in set {
        let name = label_text(&control.label)?;
        let name_width = text_width(ink.book, &name, ink.font_size, &vars.label.font)? + vars.control_gap;
        let value_width = weighted_width(ink.book, &control.readout, ink.font_size, &vars.value.font, 500.0)?;
        items.push(Entry {
            variable: Some(control.name.clone()),
            name,
            value: control.readout.clone(),
            name_width,
            width: name_width + value_width,
        });
    }
    Ok(items)
}

/// How wide [`export_bar`]'s row is when it names every filter.
pub fn export_width(controls: &Controls, style: &Style, book: &FontBook) -> Result<f64, Diagnostic> {
    let ink = ink_of(style, book);
    let every: Vec<&Control> = controls.list.iter().collect();
    let items = entries(&ink, &every)?;
    Ok(items.iter().map(|e| e.width).sum::<f64>() + 2.0 * style.variables.gap * items.len().saturating_sub(1) as f64)
}

/// The set filters as one row of text no wider than `limit`: the filters that fit whole, then "+N" for the
/// rest, down to "+N" alone, centered on `mid` (its y). `at` is the row's left edge under `Align::Start`, its right edge under
/// `Align::End`. Returns the row's group and how many filters it names.
fn readout(ink: &Ink, set: &[&Control], limit: f64, at: f64, align: Align, mid: f64) -> Result<(Element, usize), Diagnostic> {
    let vars = ink.vars();
    let size = ink.font_size;
    let item_gap = 2.0 * vars.gap;
    let mut items = entries(ink, set)?;
    // The most filters that fit whole beside a "+N" for the others, down to "+N" alone.
    let total = items.len();
    let mut kept = total;
    while kept > 0 {
        let shown: f64 = items[..kept].iter().map(|e| e.width).sum::<f64>() + item_gap * (kept - 1) as f64;
        let more = if kept < total {
            item_gap + weighted_width(ink.book, &format!("+{}", total - kept), size, &vars.value.font, 500.0)?
        } else {
            0.0
        };
        if shown + more <= limit {
            break;
        }
        kept -= 1;
    }
    if kept < total {
        let value = format!("+{}", total - kept);
        let width = weighted_width(ink.book, &value, size, &vars.value.font, 500.0)?;
        items.truncate(kept);
        items.push(Entry { variable: None, name: String::new(), value, name_width: 0.0, width });
    }
    let row_width: f64 = items.iter().map(|e| e.width).sum::<f64>() + item_gap * items.len().saturating_sub(1) as f64;
    let mut x = match align {
        Align::Start => at,
        Align::End => at - row_width,
    };
    let mut drawn = Vec::new();
    for item in &items {
        let baseline = |family: &str| -> Result<f64, Diagnostic> {
            Ok(mid + ink.book.centered_baseline_offset(family, size).map_err(diag::err_internal)?)
        };
        let mut parts = Vec::new();
        if item.variable.is_some() {
            parts.push(text_el(
                Attrs::new()
                    .set("x", px(x))
                    .set("y", px(baseline(&ink.label_family)?))
                    .set("font-size", px(size))
                    .set("font-weight", super::weight_css(&vars.placeholder.font.weight))
                    .set("font-family", ink.label_family.as_str())
                    .set("fill", vars.placeholder.font.color.as_str()),
                &item.name,
            ));
        }
        parts.push(text_el(
            Attrs::new()
                .set("x", px(x + item.name_width))
                .set("y", px(baseline(&ink.value_family)?))
                .set("font-size", px(size))
                .set("font-weight", SET_WEIGHT)
                .set("font-family", ink.value_family.as_str())
                .set("fill", vars.value.font.color.as_str()),
            &item.value,
        ));
        let attrs = match &item.variable {
            Some(name) => Attrs::new()
                .set("data-dbt-strip-value", "true")
                .set("data-dbt-variable-name", name.as_str()),
            None => Attrs::new().set("data-dbt-strip-more", "true"),
        };
        drawn.push(el("g", attrs, parts));
        x += item.width + item_gap;
    }
    let named = items.iter().filter(|item| item.variable.is_some()).count();
    let group = el(
        "g",
        Attrs::new().set("data-dbt-strip-values", "true").set("class", "dbt-pointer-inert"),
        drawn,
    );
    Ok((group, named))
}

/// The menu, hidden: every control in a cell of its own, two columns of `COLUMN_WIDTH` (three past ten
/// filters) at the geometry the runtime reflows from when the room is narrower.
fn panel(ink: &Ink, controls: &Controls, canvas: &str) -> Result<Element, Diagnostic> {
    let (vars, style) = (ink.vars(), ink.style);
    let count = controls.list.len();
    let columns = if count > TWO_COLUMN_MAX { 3 } else { 2 }.min(count);
    let pad = style.frame.card_padding;
    let label_height = ink.font_size + 6.0;
    let cell_height = label_height + vars.input.height;
    let (gap_x, gap_y) = (2.0 * vars.gap, 1.5 * vars.gap);
    let tab = vars.input.height - CHIP_TRIM;
    let mut cells = Vec::with_capacity(count);
    for (i, control) in controls.list.iter().enumerate() {
        let (col, row) = (i % columns, i / columns);
        let group = cell(ink, control, label_height, cell_height)?;
        cells.push(el(
            "g",
            Attrs::new().set("data-dbt-cell", i.to_string()).set(
                "transform",
                format!(
                    "translate({} {})",
                    px(col as f64 * (COLUMN_WIDTH + gap_x)),
                    px(row as f64 * (cell_height + gap_y))
                ),
            ),
            vec![group],
        ));
    }
    let outline = el(
        "path",
        Attrs::new()
            .set("data-dbt-panel-outline", "true")
            .set("fill", canvas)
            .set("stroke", vars.border.color.as_str())
            .set("stroke-width", "1"),
        vec![],
    );
    let content = el(
        "g",
        Attrs::new().set("data-dbt-panel-content", "true").set(
            "transform",
            format!("translate({} {})", px(pad), px(tab + pad)),
        ),
        cells,
    );
    Ok(el(
        "g",
        Attrs::new()
            .set("data-dbt-panel", "true")
            .set("visibility", "hidden")
            .set("data-dbt-panel-pad", px(pad))
            .set("data-dbt-panel-cell-width", px(COLUMN_WIDTH))
            .set("data-dbt-panel-cell-height", px(cell_height))
            .set("data-dbt-panel-gap-x", px(gap_x))
            .set("data-dbt-panel-gap-y", px(gap_y))
            .set("data-dbt-panel-columns", columns.to_string())
            .set("data-dbt-panel-tab-height", px(tab))
            .set("data-dbt-panel-radius", px(style.charts.border.radius)),
        vec![outline, content],
    ))
}

/// One control in the menu: its label over its field, the field a field whatever form it has at rest.
fn cell(
    ink: &Ink,
    control: &Control,
    label_height: f64,
    cell_height: f64,
) -> Result<Element, Diagnostic> {
    let vars = ink.vars();
    let set = control.overridden && !control.hint;
    let label = text_el(
        Attrs::new()
            .set("x", "0")
            .set("y", px(ink.font_size))
            .set("font-size", px(ink.font_size))
            .set("font-weight", super::weight_css(&vars.label.font.weight))
            .set("font-family", ink.label_family.as_str())
            .set("fill", vars.label.font.color.as_str()),
        &control.label,
    );
    let placed = Placed {
        x: 0.0,
        y: 0.0,
        width: COLUMN_WIDTH,
        height: cell_height,
        label_width: 0.0,
        label: control.label.clone(),
        band: 0.0,
        labeled: true,
        segment_rows: Vec::new(),
        overflowed: false,
        buttons_width: 0.0,
        value_width: 0.0,
    };
    let mut parts = vec![label];
    parts.extend(draw_field(
        ink,
        control,
        &placed,
        (0.0, label_height, COLUMN_WIDTH, vars.input.height),
        Align::Start,
        set,
    )?);
    if set && super::resets_in_field(control) {
        parts.push(cross(ink, control, (0.0, label_height, COLUMN_WIDTH, vars.input.height))?);
    }
    let mut group = control_group(
        control,
        vars.value.font.color.as_str(),
        false,
        None,
        (0.0, 0.0, COLUMN_WIDTH, cell_height),
        parts,
    );
    if set {
        group.attrs = group.attrs.set("data-dbt-set", "true");
    }
    Ok(group)
}

/// The set field's reset: a plain cross inside the field at `(x, y, width, height)`, just left of its chevron.
pub(super) fn cross(ink: &Ink, control: &Control, (x, y, width, height): (f64, f64, f64, f64)) -> Result<Element, Diagnostic> {
    let vars = ink.vars();
    let said = bind_word(&control.label)?;
    let right = x + width
        - vars.input.padding.right
        - ornament_width(control.widget, ink.font_size)
        - ornament_gap(control.widget, ink.font_size)
        - CROSS_GAP;
    let (cx, cy) = (
        right - CROSS_HIT / 2.0,
        y + height / 2.0,
    );
    let r = ink.font_size * CROSS_HALF;
    let d = format!(
        "M{} {} L{} {} M{} {} L{} {}",
        px(cx - r),
        px(cy - r),
        px(cx + r),
        px(cy + r),
        px(cx - r),
        px(cy + r),
        px(cx + r),
        px(cy - r)
    );
    let title = Element {
        tag: "title".to_string(),
        attrs: Attrs::new(),
        children: vec![Child::Text(Chars::new(&said, Escape::Attr))],
    };
    let hit = el(
        "rect",
        Attrs::new()
            .set("x", px(cx - CROSS_HIT / 2.0))
            .set("y", px(cy - CROSS_HIT / 2.0))
            .set("width", px(CROSS_HIT))
            .set("height", px(CROSS_HIT))
            .set("fill", "transparent"),
        vec![],
    );
    let mark = el(
        "path",
        Attrs::new()
            .set("d", d)
            .set("fill", "none")
            .set("stroke", vars.label.font.color.as_str())
            .set("stroke-width", "1.5")
            .set("stroke-linecap", "round"),
        vec![],
    );
    let mut group = el(
        "g",
        Attrs::new()
            .set("data-dbt-variable-reset", control.name.as_str())
            .set("role", "button")
            .set("aria-label", said),
        vec![hit, mark],
    );
    group.children.insert(0, Child::Element(title));
    Ok(group)
}

/// "Reset {label}".
fn bind_word(label: &str) -> Result<String, Diagnostic> {
    display_text::language::tr("controls.reset_field", None, &[("label", label)])
        .map_err(diag::err_internal)
}
