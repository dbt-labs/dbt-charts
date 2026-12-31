//! The root's variables band: where each control sits and the markup that draws it. Its items:
//! `lay_out`, `input_width`, `ornament_width`, `ornament_gap`, `wrap_segments`,
//! `draw_control`, `draw_buttons`, `segment_path`,
//! `draw_field`, the glyphs and [`standalone`].
//! What each control is and says is `bind::variables`'.
//!
//! The strip is a grid of equal columns (`lay_out`) with each label above its field, or in a column
//! beside them under `style.variables.label_placement: beside`.
//!
//! A strip text is measured shaped, in the slot's painted family and weight, and a baseline centers
//! on the font it is painted in (`centered_baseline_offset`).
//!
//! [`standalone`] is the band's width and packing edge, [`intrinsic`] the width it asks of a hugged board; [`band`]
//! places the controls in the grid and draws them as `render_variables_strip_svg` does; [`inline`] is the band beside
//! the title under `style.variables.position: inline`: `resolve_title_variables_inline_widths`' column split,
//! `should_use_title_inline_band`'s fit (at most two rows, none wider than the column; else `None` and
//! the strip stacks under the title via [`standalone`]) and
//! `compute_title_variables_inline_baseline_layout`'s shared baseline, the title's on the first row of
//! fields.

use crate::board::width::IntrinsicWidth;
use bind::variables::{Bounds, Control, Controls, Ornament, Sizing, Widget};
use board_model::facet::FontWeightValue;
use board_model::style::font::FontStyle;
use board_model::style::style::Style;
use board_model::style::variables::{ButtonsOverflow, LabelPlacement, VariablesPosition, VariablesStyle};
use d3rs::py_float::format_g;
use pyrepr::float_repr;
use diagnostic::{diag, Diagnostic};
use display_text::language::tr;
use measure::shaped::FontBook;
use scene::{Attrs, Chars, Child, Element, Escape, Node, Shape};

/// The weight a set control's value is drawn at in the folded bar's menu and readout.
const SET_WEIGHT: &str = "500";

/// `WRAP_EPSILON`: a row that overflows by sub-pixel slop keeps its control.
const WRAP_EPSILON: f64 = 0.5;

/// `MIN_CONTROLS_FOR_RESET`: a lone filter is reset by clearing it.
const MIN_CONTROLS_FOR_RESET: usize = 2;

pub mod folded;

/// The edge a strip packs against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
}

impl Align {
    fn name(self) -> &'static str {
        match self {
            Align::Start => "start",
            Align::End => "end",
        }
    }
}

/// `standalone_variables_band`: the width and packing edge of a band on its own line, the strip or
/// (`float`) the float chip, which packs to the trailing edge. An untitled
/// board under `inline` keeps the edge its controls have beside a title; a titled one ran out
/// of room beside it (`inline`), so its strip flows from the leading edge under the title.
pub fn standalone(
    titled: bool,
    content_width: f64,
    card_padding: f64,
    style: &Style,
    float: bool,
) -> (f64, Align) {
    let align = if float || (!titled && style.variables.position == VariablesPosition::Inline) { Align::End } else { Align::Start };
    ((content_width - strip_inset(align, card_padding)).max(0.0), align)
}

/// What a band on its own line leaves of its board's content width.
fn strip_inset(align: Align, card_padding: f64) -> f64 {
    match align {
        Align::End => 2.0 * card_padding,
        Align::Start => card_padding,
    }
}

/// The content width a board's filters ask of it, in the form they draw: a live strip every control on one
/// row and at least its widest drawn whole, an export its read-out naming every filter, a float chip nothing.
pub fn intrinsic(controls: &Controls, titled: bool, card_padding: f64, style: &Style, book: &FontBook) -> Result<IntrinsicWidth, Diagnostic> {
    // A float chip takes no room in the board.
    if controls.list.is_empty() || style.variables.position == VariablesPosition::Float {
        return Ok(IntrinsicWidth::NONE);
    }
    let (_, align) = standalone(titled, 0.0, card_padding, style, false);
    // An export draws one line of read-out, which folds what does not fit into "+N".
    if !controls.live {
        let read_out = folded::export_width(controls, style, book)?;
        return Ok(IntrinsicWidth { min: None, preferred: Some(read_out) }.inset(strip_inset(align, card_padding)));
    }
    let extent = |layout: Layout| layout.boxes.iter().map(|b| b.x + b.width).fold(0.0, f64::max);
    // The strip holds back the caret's slot and "Reset all" at its trailing edge.
    let held = -grid_room(controls, 0.0, style, book)?;
    let one_row = extent(lay_out(&controls.list, f64::INFINITY, style, book)?) + held;
    let mut widest = 0.0_f64;
    for control in &controls.list {
        widest = widest.max(extent(lay_out(std::slice::from_ref(control), f64::INFINITY, style, book)?) + held);
    }
    Ok(IntrinsicWidth { min: Some(widest), preferred: Some(one_row) }.inset(strip_inset(align, card_padding)))
}

/// The title column never collapses below this.
const MIN_TITLE_COLUMN: f64 = 48.0;

/// The title never takes more of the band than this.
const TITLE_MAX_INNER_RATIO: f64 = 0.8;

/// The most rows the controls take beside a title.
const INLINE_MAX_ROWS: u32 = 2;

/// `resolve_title_variables_inline_widths`: `(title_w, vars_w)` of an `inner` wide band whose title
/// asks `one_line_width` (`title_max_content_width`) for one line.
fn inline_widths(inner: f64, one_line_width: f64, vars: &VariablesStyle) -> (f64, f64) {
    // A little breathing room, so the measured width does not wrap on sub-pixel jitter.
    let natural = if one_line_width > 0.0 {
        one_line_width + 8.0
    } else {
        MIN_TITLE_COLUMN
    };
    let title = natural
        .min(inner * TITLE_MAX_INNER_RATIO)
        .max(MIN_TITLE_COLUMN);
    let title = if vars.title_inline_title_max_width > 0.0 {
        title.min(vars.title_inline_title_max_width)
    } else {
        title
    };
    (title, (inner - title - vars.gap).max(1.0))
}

/// A title and its controls on one band: where each column sits and the strip.
pub struct Inline {
    /// The title column's width.
    pub title_width: f64,
    /// How far the title moves down so its first baseline is the baseline of the controls' first row of fields.
    pub title_dy: f64,
    /// The strip's offset from the title column's left edge.
    pub strip_dx: f64,
    pub strip_dy: f64,
    /// The strip column's width: what a folded bar on the same line takes too.
    pub strip_width: f64,
    pub strip: Node,
    /// What drawing the strip reports (`band`).
    pub warnings: Vec<Diagnostic>,
    /// The band's height, with the theme's bottom pad.
    pub height: f64,
}

/// What `inline` reads of a drawn title.
pub struct Headline {
    /// The reserved height, at least the theme's minimum.
    pub height: f64,
    /// `title_baseline_offset`.
    pub baseline: f64,
    /// How far below the title's top the middle of its first line sits.
    pub first_line_middle: f64,
    /// `title_max_content_width`.
    pub one_line_width: f64,
}

/// The root's `inline` band: the band of a title and its controls when `position: inline` and the
/// controls fit the column beside the title in two rows, none wider than it; `None` when they do not, and the controls stack under
/// the title (`standalone`). `inner` is the content width less the card padding on both sides.
pub fn inline(
    controls: &Controls,
    title: &Headline,
    inner: f64,
    card_padding: f64,
    path: &str,
    style: &Style,
    book: &FontBook,
) -> Result<Option<Inline>, Diagnostic> {
    let vars = &style.variables;
    if vars.position != VariablesPosition::Inline {
        return Ok(None);
    }
    let inner = inner.max(1.0);
    let (title_width, strip_width) = inline_widths(inner, title.one_line_width, vars);
    // The title's line is the first row of fields, below any label line above them.
    let (strip, strip_height, warnings, strip_baseline) = if controls.live {
        let layout = lay_out(&controls.list, grid_room(controls, strip_width, style, book)?, style, book)?;
        if layout.rows > INLINE_MAX_ROWS || !layout.fits {
            return Ok(None);
        }
        let (strip, height, warnings) = band(controls, strip_width, Align::End, path, style, book)?;
        (strip, height, warnings, layout.band + row_baseline(vars.container_height, style, book)?)
    } else {
        // An export's one line of read-out shares the title's line only when every filter fits beside it.
        let (strip, height, whole) = folded::export_bar(controls, strip_width, Align::End, style, book)?;
        if !whole {
            return Ok(None);
        }
        (strip, height, Vec::new(), row_baseline(height, style, book)?)
    };
    // `compute_title_variables_inline_baseline_layout`: both columns shift so the deeper baseline is
    // the shared one, and neither rises above the band's top.
    let target = title.baseline.max(strip_baseline);
    let (title_dy, strip_dy) = (target - title.baseline, target - strip_baseline);
    Ok(Some(Inline {
        title_width,
        title_dy,
        strip_dx: card_padding + title_width + vars.gap,
        strip_dy,
        strip_width,
        strip,
        warnings,
        height: (title_dy + title.height).max(strip_dy + strip_height)
            + vars.title_inline_band_bottom_pad,
    }))
}

/// Where the text of a strip `height` tall sits: its middle, centered on the controls' font.
pub fn row_baseline(height: f64, style: &Style, book: &FontBook) -> Result<f64, Diagnostic> {
    let vars = &style.variables;
    Ok(height / 2.0
        + book
            .centered_baseline_offset(vars.font.family.as_str(), vars.font.size)
            .map_err(diag::err_internal)?)
}

/// The folded bar on the title's line: where `Inline`'s strip would sit, for the same title column.
pub struct BesideTitle {
    pub strip: Node,
    /// The strip's offset down from the band's top: its first row on the baseline the title already has.
    pub strip_dy: f64,
    /// The band's height with this strip in place of the open one, the title unmoved.
    pub height: f64,
}

/// The folded form of an [`Inline`] band: the folded bar in the strip column, its row centered on the
/// title's baseline as drawn (`open.title_dy`), so folding never moves the title.
pub fn inline_folded(
    open: &Inline,
    title: &Headline,
    controls: &Controls,
    path: &str,
    style: &Style,
    book: &FontBook,
) -> Result<BesideTitle, Diagnostic> {
    let vars = &style.variables;
    let (strip, strip_height) = folded::bar(controls, open.strip_width, Align::End, path, style, book)?;
    let strip_baseline = row_baseline(strip_height, style, book)?;
    let strip_dy = (title.baseline + open.title_dy - strip_baseline).max(0.0);
    Ok(BesideTitle {
        strip,
        strip_dy,
        height: (open.title_dy + title.height).max(strip_dy + strip_height)
            + vars.title_inline_band_bottom_pad,
    })
}

/// `node`, a drawn element, with `extra` attributes after its own.
pub fn marked(node: Node, extra: Attrs) -> Result<Node, Diagnostic> {
    let Shape::Element(mut element) = node.shape else {
        return Err(diag::err_internal("a variables group is an element"));
    };
    element.attrs = element.attrs.extend(extra);
    Ok(Node::element(element))
}

struct Placed {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    label_width: f64,
    label: String,
    /// The label line above the field; zero when the label sits left of it.
    band: f64,
    /// Whether the control draws its label: a daterange's preset buttons say what they span.
    labeled: bool,
    /// A button row's segment widths, a row each; empty for a control drawn as a field.
    segment_rows: Vec<Vec<f64>>,
    /// A button row too wide for its band that falls back to its field (`overflow: menu`).
    overflowed: bool,
    /// What the button row wanted on one line, label included.
    buttons_width: f64,
    /// The width of the value shown at rest in a button row's place.
    value_width: f64,
}

struct Layout {
    boxes: Vec<Placed>,
    rows: u32,
    height: f64,
    /// The label line above the first row of fields; zero when labels sit beside them.
    band: f64,
    /// Whether every control's own form fits `width`; a grid never draws wider, it squeezes.
    fits: bool,
}

/// `text` in `slot`'s painted family and weight at `size`.
fn text_width(book: &FontBook, text: &str, size: f64, slot: &FontStyle) -> Result<f64, Diagnostic> {
    face_width(book, text, size, slot, &slot.weight)
}

/// `text` in `slot`'s family at `weight`, for a text its control paints at another weight than the slot's.
fn weighted_width(book: &FontBook, text: &str, size: f64, slot: &FontStyle, weight: f64) -> Result<f64, Diagnostic> {
    face_width(book, text, size, slot, &FontWeightValue::Number(weight))
}

fn face_width(book: &FontBook, text: &str, size: f64, slot: &FontStyle, weight: &FontWeightValue) -> Result<f64, Diagnostic> {
    if text.is_empty() {
        return Ok(0.0);
    }
    let features: Vec<String> = slot.features.iter().map(|tag| tag.as_ref().to_string()).collect();
    let font = crate::title::painted_font(slot.family.as_str(), &features, size, weight, false)?;
    book.run(text, &font).map(|run| run.advance).map_err(diag::err_internal)
}

fn ornament_width(widget: Widget, font_size: f64) -> f64 {
    match widget.ornament() {
        Ornament::Arrow => font_size,
        Ornament::Calendar => font_size * 0.85,
        Ornament::None => 0.0,
    }
}

/// `ornament_gap`: half an em between a value and its glyph.
fn ornament_gap(widget: Widget, font_size: f64) -> f64 {
    if ornament_width(widget, font_size) > 0.0 {
        font_size * 0.5
    } else {
        0.0
    }
}

/// Measured when content-driven, the theme's as a floor otherwise.
fn input_width(
    control: &Control,
    style: &Style,
    font_size: f64,
    book: &FontBook,
) -> Result<f64, Diagnostic> {
    let input = &style.variables.input;
    let (widths, padding) = (&input.widths, &input.padding);
    let sizing = control.widget.sizing();
    let value = text_width(book, &control.value, font_size, &style.variables.value.font)?;
    if sizing == Sizing::Checkbox {
        return Ok(widths.checkbox.max(value));
    }
    let boxed = value.max(font_size) + padding.left + padding.right;
    Ok(match sizing {
        Sizing::Slider => widths.range + style.variables.control_gap + value.max(widths.slider_value_min),
        Sizing::Content => boxed,
        Sizing::Daterange => widths.daterange.max(boxed),
        Sizing::Number => widths.number.max(boxed),
        Sizing::Summary => widths.text,
        Sizing::Text | Sizing::Checkbox => widths.text.max(boxed),
    })
}

fn label_text(label: &str) -> Result<String, Diagnostic> {
    tr("controls.field_label", None, &[("label", label)]).map_err(diag::err_internal)
}

/// A label line above a field, in font sizes.
const LABEL_LINE_HEIGHT: f64 = 1.2;

/// The share of a strip's controls one column holds at natural width; the rest span extra columns.
const GRID_COLUMN_QUANTILE: f64 = 0.75;

/// The height of the label line above a row of fields: the band a label sits in under `label_placement: above`.
fn label_line(style: &Style) -> f64 {
    let vars = &style.variables;
    (vars.font.size * LABEL_LINE_HEIGHT + vars.control_gap / 2.0).round_ties_even()
}

/// Controls in equal columns in document order, each label above its field (`label_placement: above`) or
/// aligned in a column beside it (`label_placement: beside`). One column width serves every cell, sized to hold most
/// controls; a few wide ones span extra columns. A grid that wraps stretches its columns to `width`,
/// one that fits a row keeps them at natural width. A button row spans as many columns as it needs, or wraps
/// onto further rows under `overflow: wrap`, and a grid row is as tall as its tallest cell.
fn lay_out(
    controls: &[Control],
    width: f64,
    style: &Style,
    book: &FontBook,
) -> Result<Layout, Diagnostic> {
    let vars = &style.variables;
    let (gap, row_height, control_gap, size) =
        (vars.gap, vars.container_height, vars.control_gap, vars.font.size);
    let available = width.max(1.0);
    let padding = vars.input.padding.left + vars.input.padding.right;
    let top = vars.label_placement == LabelPlacement::Above;
    let band = if top { label_line(style) } else { 0.0 };
    let cell_height = band + row_height;

    let mut texts = Vec::with_capacity(controls.len());
    let (mut labels, mut fields, mut values, mut segments) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for control in controls {
        let text = label_text(&control.label)?;
        labels.push(text_width(book, &text, size, &style.variables.label.font)?);
        texts.push(text);
        fields.push(
            input_width(control, style, size, book)?
                + ornament_gap(control.widget, size)
                + ornament_width(control.widget, size)
                + cross_room(control),
        );
        values.push(text_width(book, &control.value, size, &style.variables.value.font)?.max(size) + padding);
        segments.push(
            control
                .segments
                .iter()
                .map(|segment| Ok(text_width(book, &segment.label, size, &style.variables.value.font)? + padding))
                .collect::<Result<Vec<f64>, Diagnostic>>()?,
        );
    }
    let label_column = labels.iter().copied().fold(0.0, f64::max);
    let lead = if top { 0.0 } else { label_column + control_gap };
    // A daterange's preset buttons say what they span, so they draw no label.
    let segments_labeled = |i: usize| controls[i].widget != Widget::Daterange;
    // What a control's field form needs, and what its button row needs on one line.
    let plain: Vec<f64> = (0..controls.len())
        .map(|i| if top { labels[i].max(fields[i]) } else { lead + fields[i] })
        .collect();
    let needed: Vec<f64> = (0..controls.len())
        .map(|i| {
            if segments[i].is_empty() {
                plain[i]
            } else {
                (if segments_labeled(i) { lead } else { 0.0 }) + segments[i].iter().sum::<f64>().max(values[i])
            }
        })
        .collect();

    let mut ranked = needed.clone();
    ranked.sort_by(f64::total_cmp);
    let mut natural = ranked[(GRID_COLUMN_QUANTILE * (ranked.len() - 1) as f64) as usize];
    if !top {
        natural = natural.max(lead + values.iter().copied().fold(0.0, f64::max));
    }
    let wrap = vars.overflow == ButtonsOverflow::Wrap;
    let spans_at = |column: f64, columns: usize| -> Vec<usize> {
        needed
            .iter()
            .zip(&segments)
            .map(|(want, buttons)| {
                let span = (((want + gap - WRAP_EPSILON) / (column + gap)).ceil() as i64).max(1) as usize;
                // A button row too wide for the strip folds to one field under `menu`; a plain field takes the strip.
                if span <= columns { span } else if wrap || buttons.is_empty() { columns } else { 1 }
            })
            .collect()
    };
    let mut column = natural.min(available);
    let columns = (((available + gap + WRAP_EPSILON) / (column + gap)).floor() as usize).max(1);
    let mut spans = spans_at(column, columns);
    if spans.iter().sum::<usize>() > columns {
        column = (available - (columns - 1) as f64 * gap) / columns as f64;
        spans = spans_at(column, columns);
    }

    let (mut col, mut row) = (0_usize, 0_usize);
    let mut boxes = Vec::with_capacity(controls.len());
    let mut grid_rows = Vec::with_capacity(controls.len());
    for (index, (text, span)) in texts.into_iter().zip(spans).enumerate() {
        if col > 0 && col + span > columns {
            row += 1;
            col = 0;
        }
        let box_width = column * span as f64 + gap * (span - 1) as f64;
        let seg = &segments[index];
        let (mut segment_rows, mut overflowed, mut labeled) = (Vec::new(), false, true);
        let mut label_width = if top { labels[index] } else { label_column };
        if !seg.is_empty() {
            labeled = segments_labeled(index);
            if needed[index] <= box_width + WRAP_EPSILON {
                segment_rows = vec![seg.clone()];
            } else if wrap {
                segment_rows = wrap_segments(seg, (box_width - if labeled { lead } else { 0.0 }).max(1.0));
            } else {
                overflowed = true;
                labeled = true;
            }
            if !labeled {
                label_width = 0.0;
            }
        }
        let lines = segment_rows.len().max(1) as f64;
        boxes.push(Placed {
            x: col as f64 * (column + gap),
            y: 0.0,
            width: box_width,
            height: band + lines * row_height + (lines - 1.0) * gap,
            label_width,
            label: text,
            band,
            labeled,
            segment_rows,
            overflowed,
            buttons_width: if seg.is_empty() { 0.0 } else { needed[index] },
            value_width: values[index],
        });
        grid_rows.push(row);
        col += span;
    }
    let rows = row + 1;
    // A wrapped button row makes its grid row taller; rows stack by their tallest cell.
    let mut heights = vec![cell_height; rows];
    for (placed, &at) in boxes.iter().zip(&grid_rows) {
        heights[at] = heights[at].max(placed.height);
    }
    let tops: Vec<f64> = (0..rows).map(|r| heights[..r].iter().sum::<f64>() + r as f64 * gap).collect();
    let boxes = boxes.into_iter().zip(&grid_rows).map(|(placed, &at)| Placed { y: tops[at], ..placed }).collect();
    Ok(Layout {
        boxes,
        rows: rows as u32,
        height: tops[rows - 1] + heights[rows - 1],
        band,
        fits: plain.iter().all(|want| *want <= available + WRAP_EPSILON),
    })
}

/// Segment widths flowed into rows no wider than `room`, one
/// to a row at least.
fn wrap_segments(widths: &[f64], room: f64) -> Vec<Vec<f64>> {
    let mut rows: Vec<Vec<f64>> = vec![Vec::new()];
    let mut used = 0.0;
    for &width in widths {
        if rows.last().is_some_and(|row| !row.is_empty()) && used + width > room + WRAP_EPSILON {
            rows.push(Vec::new());
            used = 0.0;
        }
        if let Some(row) = rows.last_mut() {
            row.push(width);
        }
        used += width;
    }
    rows
}

fn word(id: &str) -> Result<String, Diagnostic> {
    tr(id, None, &[]).map_err(diag::err_internal)
}

/// How far the grid shifts to pack against the end edge of `width`: the whole grid by one amount, so its
/// columns stay aligned; never negative.
fn grid_offset(layout: &Layout, width: f64, align: Align) -> f64 {
    if align == Align::Start {
        return 0.0;
    }
    let ends = layout.boxes.iter().map(|b| b.x + b.width);
    (width - ends.fold(0.0, f64::max)).max(0.0)
}

/// `svg_utils.px`: a coordinate snapped to a whole pixel, ties to even.
fn px(v: f64) -> String {
    format!("{}", v.round_ties_even() as i64)
}

/// An authored bound exactly, never `:g`'s six digits.
fn number_attr(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        float_repr(v)
    }
}

/// The weight a field's value paints at: a set filter's is heavier than the theme's.
fn value_weight(ink: &Ink, bold: bool) -> String {
    if bold {
        SET_WEIGHT.to_string()
    } else {
        weight_css(&ink.vars().value.font.weight)
    }
}

fn weight_css(weight: &FontWeightValue) -> String {
    match weight {
        FontWeightValue::Number(n) => number_attr(*n),
        FontWeightValue::Name(name) => name.clone(),
    }
}

fn el(tag: &str, attrs: Attrs, children: Vec<Element>) -> Element {
    Element {
        tag: tag.to_string(),
        attrs,
        children: children.into_iter().map(Child::Element).collect(),
    }
}

fn text_el(attrs: Attrs, content: &str) -> Element {
    Element {
        tag: "text".to_string(),
        attrs,
        children: vec![Child::Text(Chars::new(content, Escape::Attr))],
    }
}

/// What the painter reads off the style once.
struct Ink<'a> {
    style: &'a Style,
    book: &'a FontBook,
    font_size: f64,
    label_family: String,
    value_family: String,
}

impl Ink<'_> {
    fn vars(&self) -> &VariablesStyle {
        &self.style.variables
    }

    /// A `summary` field's text cut, with an ellipsis, to the slot inside its padding.
    fn drawn_value(&self, control: &Control) -> Result<String, Diagnostic> {
        if control.widget.sizing() != Sizing::Summary {
            return Ok(control.value.clone());
        }
        let input = &self.vars().input;
        let slot = input.widths.text - input.padding.left - input.padding.right;
        measure::fit::truncate(&control.value, slot, |text| text_width(self.book, text, self.font_size, &self.vars().value.font))
    }

    /// `centered_baseline_offset` of a font stack, the stack as the cascade holds it.
    fn centered(&self, family: &str) -> Result<f64, Diagnostic> {
        self.book
            .centered_baseline_offset(family, self.font_size)
            .map_err(diag::err_internal)
    }
}

/// What a strip keeps free at its right end for the runtime's fold toggle, in the open form and the folded
/// one: the toggle's width and the gap that separates it from the controls.
fn fold_room(controls: &Controls, style: &Style, book: &FontBook) -> Result<f64, Diagnostic> {
    Ok(folded::toggle(controls, style, book)?.width + style.variables.gap)
}

/// "Reset all" on the open grid: its words and the room it holds back left of the caret, itself and the gap
/// before it. A lone filter has none, it is reset by clearing it.
fn reset_all(controls: &Controls, style: &Style, book: &FontBook) -> Result<Option<(String, f64)>, Diagnostic> {
    if controls.list.len() < MIN_CONTROLS_FOR_RESET {
        return Ok(None);
    }
    let vars = &style.variables;
    let words = word("controls.reset_all")?;
    let room = text_width(book, &words, vars.font.size, &vars.label.font)? + vars.gap;
    Ok(Some((words, room)))
}

/// What the grid lays out in: the strip's `width` less the caret's slot and the room "Reset all" keeps,
/// whether or not it shows, so it never moves a field.
fn grid_room(controls: &Controls, width: f64, style: &Style, book: &FontBook) -> Result<f64, Diagnostic> {
    let reset = reset_all(controls, style, book)?.map_or(0.0, |(_, room)| room);
    Ok(width - fold_room(controls, style, book)? - reset)
}

/// The band: the `<g data-dbt-variables>` group and its height. The strip lays its controls out in
/// [`grid_room`], and the anchor publishes the caret's square (`data-dbt-fold-slot-x`, `-y`, `-size`, in
/// the strip's coordinates) and where "Reset all" ends beside it (`data-dbt-reset-all-x`); the group
/// carries its words and, when a filter differs from its default, `data-dbt-reset-all-set`. `controls` is
/// not empty.
pub fn band(
    controls: &Controls,
    width: f64,
    align: Align,
    path: &str,
    style: &Style,
    book: &FontBook,
) -> Result<(Node, f64, Vec<Diagnostic>), Diagnostic> {
    let vars = &style.variables;
    let room = grid_room(controls, width, style, book)?;
    let layout = lay_out(&controls.list, room, style, book)?;
    // `render_variables_strip_svg`: a button row that does not fit draws as its field and warns.
    let warnings = controls
        .list
        .iter()
        .zip(&layout.boxes)
        .filter(|(_, placed)| placed.overflowed)
        .map(|(control, placed)| {
            let warning = diag::warn_variable_buttons_overflow(control.name.as_str(), placed.buttons_width, width);
            if path.is_empty() { warning } else { warning.at_path(diagnostic::ModelPath(format!("{path}.{}", control.name).split('.').map(String::from).collect())) }
        })
        .collect();
    let ink = Ink {
        style,
        book,
        font_size: vars.font.size,
        label_family: vars.label.font.family.as_str().to_string(),
        value_family: vars.value.font.family.as_str().to_string(),
    };
    let mut drawn = Vec::new();
    for (control, placed) in controls.list.iter().zip(&layout.boxes) {
        drawn.push(draw_control(
            &ink,
            control,
            placed,
            grid_offset(&layout, room, align),
            align,
            path,
        )?);
    }
    // The anchor sits outside the control group, transparent: only fields carry a background.
    // The caret sits level with the first row of fields, below any label line above them.
    let reset = reset_all(controls, style, book)?;
    let toggle = folded::toggle(controls, style, book)?;
    let reset_x = reset.as_ref().map(|_| width - toggle.width - vars.gap);
    // An `inline` strip's toggle sits on the first row of fields, below the labels; a `block` strip's on its heading row.
    let slot_y = toggle.y + if vars.position == VariablesPosition::Inline { layout.band } else { 0.0 };
    let anchor = anchor(width, layout.height, align, Some((&toggle, slot_y)), reset_x);
    let group = el(
        "g",
        Attrs::new().set("data-dbt-variables-static", "true"),
        drawn,
    );
    let attrs = Attrs::new().set("data-dbt-variables", "true").set_if(controls.language.is_some(), "data-dbt-language", controls.language.clone().unwrap_or_default());
    let attrs = match reset {
        Some((words, _)) => attrs.set("data-dbt-reset-all-text", words).set_if(controls.reset_enabled, "data-dbt-reset-all-set", "true"),
        None => attrs,
    };
    let attrs = attrs.set(
        "style",
        format!(
            "--dbt-variable-field-border: {}; --dbt-panel-ink: {}",
            vars.border.color.as_str(),
            vars.label.font.color.as_str()
        ),
    );
    Ok((
        Node::element(el("g", attrs, vec![anchor, group])),
        layout.height,
        warnings,
    ))
}

/// The strip's anchor rect: the box the runtime places by, `data-dbt-align` the edge the strip packs to. A
/// `slot` is the fold toggle's box at the right end, and the `y` it starts at;
/// `reset_x` is the right edge of the "Reset all" text beside it.
fn anchor(width: f64, height: f64, align: Align, slot: Option<(&folded::Toggle, f64)>, reset_x: Option<f64>) -> Element {
    let attrs = Attrs::new()
        .set("data-dbt-variables-box", "true")
        .set("data-dbt-align", align.name())
        .set("class", "dbt-pointer-inert")
        .set("x", "0")
        .set("y", "0")
        .set("width", px(width))
        .set("height", px(height))
        .set("fill", "none");
    let attrs = match slot {
        Some((toggle, y)) => attrs
            .set("data-dbt-fold-slot-x", px(width - toggle.width))
            .set("data-dbt-fold-slot-y", px(y))
            .set("data-dbt-fold-slot-width", px(toggle.width))
            .set("data-dbt-fold-slot-size", px(toggle.height))
            .set("data-dbt-fold-slot-text", toggle.text.as_str()),
        None => attrs,
    };
    let attrs = match reset_x {
        Some(x) => attrs.set("data-dbt-reset-all-x", px(x)),
        None => attrs,
    };
    el("rect", attrs, vec![])
}

fn draw_control(
    ink: &Ink,
    control: &Control,
    placed: &Placed,
    dx: f64,
    align: Align,
    path: &str,
) -> Result<Element, Diagnostic> {
    let vars = ink.vars();
    let x = placed.x + dx;
    let band = placed.band;
    let lead = if placed.labeled && band == 0.0 { placed.label_width + vars.control_gap } else { 0.0 };
    let field_x = x + lead;
    let field_width = (placed.width - lead).max(0.0);
    let (row_height, field_height) = (vars.container_height, vars.input.height);
    // A wrapped button row is taller than one row; its label and at-rest value belong to the first.
    let field_y = placed.y + band + (row_height - field_height) / 2.0;
    let centered = ink.centered(vars.label.font.family.as_str())?;
    let baseline = if band > 0.0 { placed.y + band / 2.0 + centered } else { placed.y + row_height / 2.0 + centered };
    // A control declared elsewhere has no path here, so neither it nor its label is a handle.
    let authored = !path.is_empty() && !control.elsewhere;
    let label = text_el(
        Attrs::new()
            .set_if(authored, "data-authored-kind", "label")
            .set("x", px(x))
            .set("y", px(baseline))
            .set("font-size", px(ink.font_size))
            .set("font-weight", weight_css(&vars.label.font.weight))
            .set("font-family", ink.label_family.as_str())
            .set("fill", vars.label.font.color.as_str()),
        &placed.label,
    );
    let set = control.overridden && !control.hint;
    let buttons = !placed.segment_rows.is_empty();
    let mut parts = if placed.labeled { vec![label] } else { Vec::new() };
    parts.extend(draw_field(
        ink,
        control,
        placed,
        (field_x, field_y, field_width, field_height),
        align,
        set,
    )?);
    if set && !buttons && resets_in_field(control) {
        parts.push(folded::cross(ink, control, (field_x, field_y, field_width, field_height))?);
    }
    let mut group = control_group(
        control,
        ink.vars().value.font.color.as_str(),
        buttons,
        authored.then_some(path),
        (x, placed.y + band, placed.width, placed.height - band),
        parts,
    );
    if set {
        group.attrs = group.attrs.set("data-dbt-set", "true");
    }
    Ok(group)
}

/// The room a field keeps for the reset cross it draws once set, so it is as wide set as unset.
fn cross_room(control: &Control) -> f64 {
    if resets_in_field(control) { folded::CROSS_HIT + folded::CROSS_GAP } else { 0.0 }
}

/// Whether a set control draws the reset cross inside its field: a field with a chevron or ornament has room left of it.
/// A checkbox or slider has no such field, and a button row shows its choice by the pressed button.
fn resets_in_field(control: &Control) -> bool {
    !matches!(control.widget.sizing(), Sizing::Checkbox | Sizing::Slider)
}

/// The `<g data-dbt-variable>` a control is published as: its facts as the runtime reads them, its parts inside.
/// `authored` is the strip's path when the control is a handle; `buttons` is whether it draws as a button row; `value_ink`
/// is the ink a text or number field's lifted input types in.
fn control_group(
    control: &Control,
    value_ink: &str,
    buttons: bool,
    authored: Option<&str>,
    (x, y, width, height): (f64, f64, f64, f64),
    parts: Vec<Element>,
) -> Element {
    let name = control.name.as_str();
    let attrs = Attrs::new()
        .set("data-dbt-variable", name)
        .set_if(authored.is_some(), "data-authored-path", format!("{}.{name}", authored.unwrap_or_default()))
        .set_if(authored.is_some(), "data-authored-kind", "variable")
        .set("data-dbt-input", control.widget.name())
        .set_if(buttons, "data-dbt-form", "buttons")
        .set_if(
            control.widget == Widget::Checkbox,
            "data-dbt-checked",
            if control.checked { "true" } else { "false" },
        )
        .set_if(!control.enabled, "data-dbt-enabled", "false")
        .set_if(!control.enabled, "opacity", "0.55");
    let attrs = attrs.set("data-dbt-value", control.committed.as_str());
    let mut attrs = match control.bounds {
        Bounds::None => attrs,
        Bounds::Slider { min, max, step, .. } => attrs
            .set("data-dbt-min", number_attr(min))
            .set("data-dbt-max", number_attr(max))
            .set("data-dbt-step", number_attr(step)),
        Bounds::Authored { min, max, step } => [("min", min), ("max", max), ("step", step)]
            .into_iter()
            .filter_map(|(bound, value)| value.map(|v| (bound, v)))
            .fold(attrs, |attrs, (bound, v)| {
                attrs.set(format!("data-dbt-{bound}"), number_attr(v))
            }),
    };
    if let Some(hint) = &control.placeholder {
        attrs = attrs.set("data-dbt-placeholder", hint.as_str());
    }
    // The ink the lifted native input types in: an emptied field draws its hint in the
    // placeholder's, so the drawing alone does not say it.
    if matches!(control.widget.sizing(), Sizing::Text | Sizing::Number) {
        attrs = attrs.set("data-dbt-ink", value_ink);
    }
    if let Some(unset) = &control.unset {
        attrs = attrs.set(
            "data-dbt-can-unset",
            if unset.can { "true" } else { "false" },
        );
        if unset.can {
            attrs = attrs.set("data-dbt-unset-label", unset.label.as_str());
        }
    }
    if let Some(calendar) = &control.calendar {
        attrs = attrs.set("data-dbt-time-locale", calendar.time_locale.as_str());
        if let Some(presets) = &calendar.presets {
            attrs = attrs.set("data-dbt-presets", presets.as_str());
        }
        if let Some(off_menu) = &calendar.off_menu {
            attrs = attrs.set("data-dbt-preset-off-menu", off_menu.as_str());
        }
    }
    if !control.options.is_empty() {
        let list = control.options.iter().map(|option| d3rs::py_str::json_string(option)).collect::<Vec<_>>().join(", ");
        attrs = attrs.set("data-dbt-options", format!("[{list}]"));
    }
    if !control.option_labels.is_empty() {
        let list = control.option_labels.iter().map(|label| d3rs::py_str::json_string(label)).collect::<Vec<_>>().join(", ");
        attrs = attrs.set("data-dbt-option-labels", format!("[{list}]"));
    }
    if !control.option_counts.is_empty() {
        let pairs = control.option_counts.iter().map(|(n, text)| format!("[{n}, {}]", d3rs::py_str::json_string(text))).collect::<Vec<_>>().join(", ");
        attrs = attrs.set("data-dbt-option-counts", format!("[{pairs}]"));
    }
    if !control.unlisted.is_empty() {
        let pairs = control.unlisted.iter().map(|(value, text)| format!("[{}, {}]", d3rs::py_str::json_string(value), d3rs::py_str::json_string(text))).collect::<Vec<_>>().join(", ");
        attrs = attrs.set("data-dbt-unlisted", format!("[{pairs}]"));
    }
    attrs = attrs
        .set("data-dbt-x", px(x))
        .set("data-dbt-y", px(y))
        .set("data-dbt-width", px(width))
        .set("data-dbt-height", px(height));
    el("g", attrs, parts)
}

/// A button row, a checkbox and a slider are shapes, the rest are fields.
fn draw_field(
    ink: &Ink,
    control: &Control,
    placed: &Placed,
    (x, y, width, height): (f64, f64, f64, f64),
    align: Align,
    bold: bool,
) -> Result<Vec<Element>, Diagnostic> {
    if !placed.segment_rows.is_empty() {
        return draw_buttons(ink, control, placed, (x, y, width), align);
    }
    match control.widget.sizing() {
        Sizing::Checkbox => draw_checkbox(ink, control, x, y, height, bold),
        Sizing::Slider => draw_slider(ink, control, x, y, width, height, bold),
        _ => draw_text_field(ink, control, (x, y, width, height), true, None, bold),
    }
}

/// A rounded field showing the committed value (or, muted, the hint standing in for one), plus its
/// type ornament when `ornamented`. With `text_at` the value is drawn alone, at that x, on no field.
fn draw_text_field(
    ink: &Ink,
    control: &Control,
    (x, y, width, height): (f64, f64, f64, f64),
    ornamented: bool,
    text_at: Option<f64>,
    bold: bool,
) -> Result<Vec<Element>, Diagnostic> {
    let vars = ink.vars();
    let baseline = y + height / 2.0 + ink.centered(vars.value.font.family.as_str())?;
    let color = if control.hint {
        &vars.placeholder.font.color
    } else {
        &vars.value.font.color
    };
    let mut parts = Vec::new();
    if text_at.is_none() {
        parts.push(el(
            "rect",
            Attrs::new()
                .set("data-dbt-field", "input")
                .set("x", px(x))
                .set("y", px(y))
                .set("width", px(width))
                .set("height", px(height))
                .set("rx", px(vars.input.border.radius))
                .set("fill", vars.input.background.as_str())
                .set("stroke", "none"),
            vec![],
        ));
    }
    let shown = ink.drawn_value(control)?;
    let mut value = text_el(
        Attrs::new()
            .set("x", px(text_at.unwrap_or(x + vars.input.padding.left)))
            .set("y", px(baseline))
            .set("font-size", px(ink.font_size))
            .set_if(value_weight(ink, bold) != "400", "font-weight", value_weight(ink, bold))
            .set("font-family", ink.value_family.as_str())
            .set("fill", color.as_str()),
        &shown,
    );
    if shown != control.value {
        let hover = Element { tag: "title".to_string(), attrs: Attrs::new(), children: vec![Child::Text(Chars::new(&control.value, Escape::Attr))] };
        value.children.insert(0, Child::Element(hover));
    }
    parts.push(value);
    let mid = y + height / 2.0;
    match control.widget.ornament() {
        Ornament::Arrow if ornamented => parts.push(draw_arrow(ink, x + width, mid)),
        Ornament::Calendar if ornamented => parts.push(draw_calendar(ink, x + width, mid)),
        _ => {}
    }
    Ok(parts)
}

/// A segment's outline, rounded only on the corners the button row's border rounds.
fn segment_path((x, y, width, height): (f64, f64, f64, f64), radius: f64, first: bool, last: bool) -> String {
    let (rl, rr) = (if first { radius } else { 0.0 }, if last { radius } else { 0.0 });
    let corner = |x: f64, y: f64, r: f64| if r > 0.0 { format!("A{} {} 0 0 1 {} {}", px(r), px(r), px(x), px(y)) } else { String::new() };
    format!(
        "M{} {} L{} {} {} L{} {} {} L{} {} {} L{} {} {} Z",
        px(x + rl),
        px(y),
        px(x + width - rr),
        px(y),
        corner(x + width, y + rr, rr),
        px(x + width),
        px(y + height - rr),
        corner(x + width - rr, y + height, rr),
        px(x + rl),
        px(y + height),
        corner(x, y + height - rl, rl),
        px(x),
        px(y + rl),
        corner(x + rl, y, rl),
    )
}

/// The button row, and the selected value standing in for it at rest, both in the same
/// box: the row is hidden and the value shown until a host's stylesheet swaps them. A row packed against
/// the end edge shows its value against that edge too.
fn draw_buttons(
    ink: &Ink,
    control: &Control,
    placed: &Placed,
    (x, y, width): (f64, f64, f64),
    align: Align,
) -> Result<Vec<Element>, Diagnostic> {
    let vars = ink.vars();
    let input = &vars.input;
    let field_height = input.height;
    let radius = input.border.radius;
    let pad_y = (vars.container_height - field_height) / 2.0;
    let pitch = vars.container_height + vars.gap;
    let selected_weight = weight_css(&input.selected_weight);
    let resting_weight = weight_css(&vars.value.font.weight);
    let label_end = x - vars.control_gap;
    let run_on = if align == Align::End || !placed.labeled || placed.band > 0.0 { None } else { Some(label_end + text_width(ink.book, " ", ink.font_size, &ink.vars().label.font)?) };
    let rest_x = if align == Align::End { x + width - placed.value_width } else { x };
    let at_rest = draw_text_field(ink, control, (rest_x, y, placed.value_width, field_height), false, run_on, false)?;
    let baseline_offset = ink.centered(vars.value.font.family.as_str())?;
    let mut drawn = Vec::new();
    let mut segments = control.segments.iter();
    for (index, widths) in placed.segment_rows.iter().enumerate() {
        let row_y = placed.y + placed.band + index as f64 * pitch + pad_y;
        drawn.push(el(
            "rect",
            Attrs::new()
                .set("data-dbt-field", "buttons")
                .set("x", px(x))
                .set("y", px(row_y))
                .set("width", px(widths.iter().sum::<f64>()))
                .set("height", px(field_height))
                .set("rx", px(radius))
                .set("fill", input.background.as_str())
                .set("stroke", "none"),
            vec![],
        ));
        let baseline = row_y + field_height / 2.0 + baseline_offset;
        let mut left = x;
        for (position, &segment_width) in widths.iter().enumerate() {
            let segment = segments.next().ok_or_else(|| diag::err_internal("a button row has fewer segments than widths"))?;
            let (first, last) = (position == 0, position + 1 == widths.len());
            let (weight, ink_color) = if segment.selected {
                (selected_weight.as_str(), input.selected_color.as_str())
            } else {
                (resting_weight.as_str(), vars.label.font.color.as_str())
            };
            let mut children = vec![el(
                "rect",
                Attrs::new()
                    .set("x", px(left))
                    .set("y", px(row_y))
                    .set("width", px(segment_width))
                    .set("height", px(field_height))
                    .set("fill", "transparent"),
                vec![],
            )];
            if segment.selected {
                let fill = input.selected_background.as_ref().map_or(vars.label.font.color.as_str(), |color| color.as_str());
                children.push(el(
                    "path",
                    Attrs::new()
                        .set("d", segment_path((left, row_y, segment_width, field_height), radius, first, last))
                        .set("fill", fill)
                        .set_if(input.selected_background.is_none(), "fill-opacity", format_g(input.selected_tint.get())),
                    vec![],
                ));
            }
            if !first {
                children.push(el(
                    "line",
                    Attrs::new()
                        .set("data-dbt-field", "divider")
                        .set("x1", px(left))
                        .set("y1", px(row_y))
                        .set("x2", px(left))
                        .set("y2", px(row_y + field_height))
                        .set("stroke", "none"),
                    vec![],
                ));
            }
            children.push(el(
                "rect",
                Attrs::new()
                    .set("data-dbt-segment-ring", "true")
                    .set("x", px(left + 2.0))
                    .set("y", px(row_y + 2.0))
                    .set("width", px(segment_width - 4.0))
                    .set("height", px(field_height - 4.0))
                    .set("rx", px((radius - 2.0).max(0.0)))
                    .set("fill", "none")
                    .set("stroke", "none"),
                vec![],
            ));
            children.push(text_el(
                Attrs::new()
                    .set("x", px(left + segment_width / 2.0))
                    .set("y", px(baseline))
                    .set("text-anchor", "middle")
                    .set("font-size", px(ink.font_size))
                    .set("font-weight", weight)
                    .set("font-family", ink.value_family.as_str())
                    .set("fill", ink_color),
                &segment.label,
            ));
            let mut link = Attrs::new().set("data-dbt-segment", segment.value.as_str());
            if let Some(href) = &segment.href {
                link = link.set("href", href.as_str());
            }
            let link = link
                .set_if(segment.selected && input.selected_background.is_some(), "data-dbt-inverse", "true")
                .set("role", "radio")
                .set("aria-checked", if segment.selected { "true" } else { "false" });
            drawn.push(el("a", link, children));
            left += segment_width;
        }
    }
    Ok(vec![
        el("g", Attrs::new().set("data-dbt-buttons-value", "true").set("class", "dbt-pointer-inert"), at_rest),
        el("g", Attrs::new().set("data-dbt-buttons", "true").set("opacity", "0"), drawn),
    ])
}

/// A value stated as text where every control's value sits.
fn value_text(
    ink: &Ink,
    control: &Control,
    x: f64,
    mid: f64,
    lead: Attrs,
    bold: bool,
) -> Result<Element, Diagnostic> {
    let vars = ink.vars();
    let baseline = mid + ink.centered(vars.value.font.family.as_str())?;
    Ok(text_el(
        lead.set("x", px(x))
            .set("y", px(baseline))
            .set("font-size", px(ink.font_size))
            .set_if(value_weight(ink, bold) != "400", "font-weight", value_weight(ink, bold))
            .set("font-family", ink.value_family.as_str())
            .set("fill", vars.value.font.color.as_str()),
        &control.value,
    ))
}

/// Yes or No as text at rest, and the box drawn hidden for the runtime.
fn draw_checkbox(
    ink: &Ink,
    control: &Control,
    x: f64,
    y: f64,
    height: f64,
    bold: bool,
) -> Result<Vec<Element>, Diagnostic> {
    let vars = ink.vars();
    let size = vars.input.widths.checkbox;
    let top = y + (vars.input.height - size) / 2.0;
    let mut glyph = vec![el(
        "rect",
        Attrs::new()
            .set("data-dbt-field", "checkbox")
            .set("x", px(x))
            .set("y", px(top))
            .set("width", px(size))
            .set("height", px(size))
            .set("rx", px(vars.input.border.radius))
            .set("fill", vars.input.background.as_str())
            .set("stroke", "none"),
        vec![],
    )];
    if control.checked {
        let d = format!(
            "M{} {} L{} {} L{} {}",
            px(x + size * 0.25),
            px(top + size * 0.5),
            px(x + size * 0.45),
            px(top + size * 0.7),
            px(x + size * 0.75),
            px(top + size * 0.3)
        );
        glyph.push(el(
            "path",
            Attrs::new()
                .set("d", d)
                .set("fill", "none")
                .set("stroke", vars.value.font.color.as_str())
                .set("stroke-width", "1.5")
                .set("stroke-linecap", "round")
                .set("stroke-linejoin", "round"),
            vec![],
        ));
    }
    let hidden = Attrs::new().set("data-dbt-ornament", "checkbox").set("opacity", "0");
    Ok(vec![value_text(ink, control, x, y + height / 2.0, Attrs::new().set("data-dbt-at-rest", "true"), bold)?, el("g", hidden, glyph)])
}

/// The value as text, then a hidden track with a thumb at it.
fn draw_slider(
    ink: &Ink,
    control: &Control,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    bold: bool,
) -> Result<Vec<Element>, Diagnostic> {
    let vars = ink.vars();
    let Bounds::Slider { fraction, .. } = control.bounds else {
        return Err(diag::err_internal("a slider carries its bounds"));
    };
    let track = vars.input.widths.range;
    let track_x = x + width - track;
    let mid = y + height / 2.0;
    Ok(vec![
        value_text(ink, control, x, mid, Attrs::new().set("data-dbt-ornament", "slider-value"), bold)?,
        el(
            "rect",
            Attrs::new()
                .set("data-dbt-field", "slider")
                .set("data-dbt-ornament", "slider")
                .set("opacity", "0")
                .set("x", px(track_x))
                .set("y", px(mid - 2.0))
                .set("width", px(track))
                .set("height", "4")
                .set("rx", "2")
                .set("fill", vars.input.background.as_str())
                .set("stroke", "none"),
            vec![],
        ),
        el(
            "circle",
            Attrs::new()
                .set("data-dbt-ornament", "slider-thumb")
                .set("opacity", "0")
                .set("cx", px(track_x + track * fraction))
                .set("cy", px(mid))
                .set("r", "6")
                .set("fill", vars.value.font.color.as_str()),
            vec![],
        ),
    ])
}

/// The chevron that marks a dropdown, in its reserved width, hidden at rest.
fn draw_arrow(ink: &Ink, right: f64, mid: f64) -> Element {
    let vars = ink.vars();
    let size = ornament_width(Widget::Select, ink.font_size);
    let x = right - vars.input.padding.right - size;
    let drop = size * 0.32;
    let d = format!(
        "M{} {} L{} {} L{} {}",
        px(x),
        px(mid - drop / 2.0),
        px(x + size / 2.0),
        px(mid + drop / 2.0),
        px(x + size),
        px(mid - drop / 2.0)
    );
    el(
        "path",
        Attrs::new()
            .set("data-dbt-ornament", "arrow")
            .set("opacity", "0")
            .set("d", d)
            .set("fill", "none")
            .set("stroke", vars.placeholder.font.color.as_str())
            .set("stroke-width", "1.5")
            .set("stroke-linecap", "round")
            .set("stroke-linejoin", "round"),
        vec![],
    )
}

/// The glyph that marks a date picker, hidden at rest.
fn draw_calendar(ink: &Ink, right: f64, mid: f64) -> Element {
    let vars = ink.vars();
    let size = ornament_width(Widget::Date, ink.font_size);
    let x = right - vars.input.padding.right - size;
    let top = mid - size / 2.0;
    let frame = el(
        "rect",
        Attrs::new()
            .set("x", px(x))
            .set("y", px(top + size * 0.12))
            .set("width", px(size))
            .set("height", px(size * 0.88))
            .set("rx", px(size * 0.15)),
        vec![],
    );
    let line = el(
        "line",
        Attrs::new()
            .set("x1", px(x))
            .set("y1", px(top + size * 0.4))
            .set("x2", px(x + size))
            .set("y2", px(top + size * 0.4)),
        vec![],
    );
    el(
        "g",
        Attrs::new()
            .set("data-dbt-ornament", "calendar")
            .set("opacity", "0")
            .set("fill", "none")
            .set("stroke", vars.placeholder.font.color.as_str())
            .set("stroke-width", "1.25"),
        vec![frame, line],
    )
}
