//! The root's variables band: where each control sits and the markup that draws it. Production's laws,
//! cited per item: `render/variables_layout.py` (`lay_out_variables`, `_input_width`, `ornament_width`,
//! `ornament_gap`, `_wrap_segments`, `_flow`), `render/variables_strip.py` (`render_variables_strip_svg`, `_draw_control`,
//! `_draw_buttons`, `_segment_path`,
//! `_draw_field`, `_draw_reset`, the glyphs) and `render/sizing.py` (`standalone_variables_band`).
//! What each control is and says is `bind::variables`'.
//!
//! A strip text is measured against Inter Variable whatever the board's font (`_text_width` reads
//! `get_font_measurer()` with no family), while a baseline centers on the font it is painted in
//! (`centered_baseline_offset`).
//!
//! [`standalone`] is the band's width and packing edge; [`band`] places the controls by
//! `lay_out_variables`'s rows and draws them as `variables_strip.py` does; [`inline`] is the band beside
//! the title under `style.variables.position: title-inline`: `resolve_title_variables_inline_widths`'
//! column split, `should_use_title_inline_band`'s fit (at most two rows, none wider than the column;
//! else `None` and the strip stacks under the title via [`standalone`]) and
//! `compute_title_variables_inline_baseline_layout`'s shared baseline.

use bind::variables::{Bounds, Control, Controls, Ornament, Sizing, Widget};
use board_model::facet::FontWeightValue;
use board_model::style::style::Style;
use board_model::style::variables::{ButtonsOverflow, VariablesPosition, VariablesStyle};
use d3rs::py_float::{float_repr, format_g};
use diagnostic::{diag, Diagnostic};
use display_text::language::tr;
use measure::shaped::{Font, FontBook};
use scene::{Attrs, Chars, Child, Element, Escape, Node};

/// `WRAP_EPSILON`: a row that overflows by sub-pixel slop keeps its control.
const WRAP_EPSILON: f64 = 0.5;

/// `MIN_CONTROLS_FOR_RESET`: a lone filter is reset by clearing it.
const MIN_CONTROLS_FOR_RESET: usize = 2;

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

/// `standalone_variables_band`: the width and packing edge of a band on its own line. An untitled
/// board under `title-inline` keeps the edge its controls have beside a title; a titled one ran out
/// of room beside it (`inline`), so its strip flows from the leading edge under the title.
pub fn standalone(
    titled: bool,
    content_width: f64,
    card_padding: f64,
    style: &Style,
) -> (f64, Align) {
    if !titled && style.variables.position == VariablesPosition::TitleInline {
        ((content_width - 2.0 * card_padding).max(0.0), Align::End)
    } else {
        ((content_width - card_padding).max(0.0), Align::Start)
    }
}

/// `_MIN_TITLE_INLINE_TITLE_COLUMN_PX`: the title column never collapses below this.
const MIN_TITLE_COLUMN: f64 = 48.0;

/// `_TITLE_INLINE_TITLE_MAX_INNER_RATIO`: the title never takes more of the band than this.
const TITLE_MAX_INNER_RATIO: f64 = 0.8;

/// `_TITLE_INLINE_VARIABLE_MAX_ROWS`: the most rows the controls take beside a title.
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
    /// How far the title moves down so its first baseline is the controls' label baseline.
    pub title_dy: f64,
    /// The strip's offset from the title column's left edge.
    pub strip_dx: f64,
    pub strip_dy: f64,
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
    /// `title_max_content_width`.
    pub one_line_width: f64,
}

/// `should_use_title_inline_band` and `_render_title_variables_inline_band` for the root: the band
/// of a title and its controls when `position: title-inline` and the controls fit the column beside
/// the title in two rows, none wider than it; `None` when they do not, and the controls stack under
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
    if vars.position != VariablesPosition::TitleInline {
        return Ok(None);
    }
    let inner = inner.max(1.0);
    let (title_width, strip_width) = inline_widths(inner, title.one_line_width, vars);
    let layout = lay_out(&controls.list, strip_width, style, book)?;
    let placed = layout
        .boxes
        .iter()
        .map(|b| b.x + b.width)
        .chain(layout.reset.iter().map(|r| r.x + r.width));
    // Rows alone is no fit test: the first control of a row is placed whatever its width.
    if layout.rows > INLINE_MAX_ROWS || placed.fold(0.0, f64::max) > strip_width + WRAP_EPSILON {
        return Ok(None);
    }
    let (strip, strip_height, warnings) = band(controls, strip_width, Align::End, path, style, book)?;
    // `compute_title_variables_inline_baseline_layout`: both columns shift so the deeper baseline is
    // the shared one, and neither rises above the band's top.
    let strip_baseline = strip_height / 2.0
        + book
            .centered_baseline_offset(vars.font.family.as_str(), vars.font.size)
            .map_err(diag::err_internal)?;
    let target = title.baseline.max(strip_baseline);
    let (title_dy, strip_dy) = (target - title.baseline, target - strip_baseline);
    Ok(Some(Inline {
        title_width,
        title_dy,
        strip_dx: card_padding + title_width + vars.gap,
        strip_dy,
        strip,
        warnings,
        height: (title_dy + title.height).max(strip_dy + strip_height)
            + vars.title_inline_band_bottom_pad,
    }))
}

struct Placed {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    label_width: f64,
    label: String,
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

struct Reset {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

struct Layout {
    boxes: Vec<Placed>,
    reset: Option<Reset>,
    rows: u32,
    height: f64,
}

fn text_width(book: &FontBook, text: &str, size: f64) -> Result<f64, Diagnostic> {
    if text.is_empty() {
        return Ok(0.0);
    }
    let font = Font {
        family: "Inter Variable",
        size,
        weight: Some(400.0),
        italic: false,
    };
    book.raw_advance(text, &font).map_err(diag::err_internal)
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

/// `_input_width`: measured when content-driven, the theme's as a floor otherwise.
fn input_width(
    control: &Control,
    style: &Style,
    font_size: f64,
    book: &FontBook,
) -> Result<f64, Diagnostic> {
    let input = &style.variables.input;
    let (widths, padding) = (&input.widths, &input.padding);
    let sizing = control.widget.sizing();
    let value = text_width(book, &control.value, font_size)?;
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

/// `lay_out_variables`: each control in document order into rows no wider than `width`, and the reset
/// item after the last when there are two or more; a wrapped strip balanced by `_balanced_limit`. A
/// button row is one item spanning as many rows as its buttons wrap onto.
fn lay_out(
    controls: &[Control],
    width: f64,
    style: &Style,
    book: &FontBook,
) -> Result<Layout, Diagnostic> {
    let vars = &style.variables;
    let (gap, row_height, font_size) = (vars.gap, vars.container_height, vars.font.size);
    let available = width.max(1.0);
    let padding = vars.input.padding.left + vars.input.padding.right;
    let mut measured = Vec::with_capacity(controls.len());
    let mut widths = Vec::with_capacity(controls.len() + 1);
    let mut spans = Vec::with_capacity(controls.len() + 1);
    for control in controls {
        let label = label_text(&control.label)?;
        let field_label_width = text_width(book, &label, font_size)?;
        let labeled = control.widget != Widget::Daterange;
        let (mut label_width, lead) = if labeled { (field_label_width, field_label_width + vars.control_gap) } else { (0.0, 0.0) };
        let value_width = text_width(book, &control.value, font_size)?.max(font_size) + padding;
        let segment_widths = control
            .segments
            .iter()
            .map(|segment| Ok(text_width(book, &segment.label, font_size)? + padding))
            .collect::<Result<Vec<f64>, Diagnostic>>()?;
        let mut segment_rows = Vec::new();
        let mut overflowed = false;
        let mut buttons_width = 0.0;
        if !segment_widths.is_empty() {
            let single_row = lead + segment_widths.iter().sum::<f64>().max(value_width);
            buttons_width = single_row;
            if single_row <= available + WRAP_EPSILON {
                segment_rows = vec![segment_widths];
            } else if vars.overflow == ButtonsOverflow::Wrap {
                segment_rows = wrap_segments(&segment_widths, (available - lead).max(1.0));
            } else {
                overflowed = true;
            }
        }
        let (control_width, rows) = if segment_rows.is_empty() {
            // The field form always carries its label.
            label_width = field_label_width;
            let field = label_width
                + vars.control_gap
                + input_width(control, style, font_size, book)?
                + ornament_gap(control.widget, font_size)
                + ornament_width(control.widget, font_size);
            (field, 1)
        } else {
            let widest = segment_rows.iter().map(|row| row.iter().sum::<f64>()).fold(0.0, f64::max);
            (lead + widest.max(value_width), segment_rows.len() as u32)
        };
        widths.push(control_width);
        spans.push(rows);
        measured.push(Placed {
            x: 0.0,
            y: 0.0,
            width: control_width,
            height: f64::from(rows) * row_height + f64::from(rows - 1) * gap,
            label_width,
            label,
            labeled: segment_rows.is_empty() || labeled,
            segment_rows,
            overflowed,
            buttons_width,
            value_width,
        });
    }
    if controls.len() >= MIN_CONTROLS_FOR_RESET {
        widths.push(text_width(book, &word("controls.reset")?, font_size)? + padding);
        spans.push(1);
    }
    let places = flow(&widths, &spans, gap, balanced_limit(&widths, &spans, gap, available));
    let y = |row: u32| f64::from(row) * (row_height + gap);
    let boxes = measured
        .into_iter()
        .zip(&places)
        .map(|(placed, &(x, row))| Placed { x, y: y(row), ..placed })
        .collect();
    let (last_x, last_row) = places.last().copied().unwrap_or((0.0, 0));
    let reset = (widths.len() > controls.len()).then(|| Reset {
        x: last_x,
        y: y(last_row),
        width: widths.last().copied().unwrap_or_default(),
        height: row_height,
    });
    let rows = last_row + spans.last().copied().unwrap_or(1);
    Ok(Layout {
        boxes,
        reset,
        rows,
        height: f64::from(rows) * row_height + f64::from(rows - 1) * gap,
    })
}

/// `variables_layout.py::_wrap_segments`: segment widths flowed into rows no wider than `room`, one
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

/// `variables_layout.py::_flow`: each item's `(x, row)`, rows no wider than `limit`. The first item
/// of a row is placed wherever it lands: an overrun is visible, a dropped filter is not. An item
/// spanning several rows (wrapped buttons) owns them: whatever follows starts below it.
fn flow(widths: &[f64], spans: &[u32], gap: f64, limit: f64) -> Vec<(f64, u32)> {
    let mut places = Vec::with_capacity(widths.len());
    let (mut x, mut row) = (0.0_f64, 0_u32);
    for (&w, &span) in widths.iter().zip(spans) {
        if !places.is_empty() && x + w > limit + WRAP_EPSILON {
            row += 1;
            x = 0.0;
        }
        places.push((x, row));
        x += w + gap;
        if span > 1 {
            row += span - 1;
            x = limit + gap;
        }
    }
    places
}

/// `variables_layout.py::_balanced_limit`: the narrowest run width that packs into as many rows as
/// `available` does.
fn balanced_limit(widths: &[f64], spans: &[u32], gap: f64, available: f64) -> f64 {
    let rows_at = |limit: f64| flow(widths, spans, gap, limit).last().map_or(0, |last| last.1) + spans.last().copied().unwrap_or(0);
    let rows = rows_at(available);
    if rows == 1 {
        return available;
    }
    let mut runs = Vec::new();
    for start in 0..widths.len() {
        let mut x = 0.0_f64;
        for &w in widths.iter().skip(start) {
            if x + w > available + WRAP_EPSILON {
                break;
            }
            runs.push(x + w);
            x += w + gap;
        }
    }
    runs.sort_by(f64::total_cmp);
    runs.into_iter()
        .find(|&limit| rows_at(limit) == rows)
        .unwrap_or(available)
}

fn word(id: &str) -> Result<String, Diagnostic> {
    tr(id, None, &[]).map_err(diag::err_internal)
}

/// `_row_offsets`: how far each row shifts to pack against the end edge, keyed by row `y`; never negative.
fn row_offset(layout: &Layout, y: f64, width: f64, align: Align) -> f64 {
    if align == Align::Start {
        return 0.0;
    }
    let mut ends = layout
        .boxes
        .iter()
        .map(|b| (b.y, b.x + b.width))
        .chain(layout.reset.iter().map(|r| (r.y, r.x + r.width)));
    // The last box of a row decides, as production's dict overwrites.
    let end = ends
        .rfind(|(row, _)| *row == y)
        .map_or(0.0, |(_, end)| end);
    (width - end).max(0.0)
}

/// `svg_utils.px`: a coordinate snapped to a whole pixel, ties to even.
fn px(v: f64) -> String {
    format!("{}", v.round_ties_even() as i64)
}

/// `_number_attr`: an authored bound exactly, never `:g`'s six digits.
fn number_attr(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        float_repr(v)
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

    /// `_drawn_value`: a `summary` field's text cut, with an ellipsis, to the slot inside its padding.
    fn drawn_value(&self, control: &Control) -> Result<String, Diagnostic> {
        if control.widget.sizing() != Sizing::Summary {
            return Ok(control.value.clone());
        }
        let input = &self.vars().input;
        let slot = input.widths.text - input.padding.left - input.padding.right;
        measure::fonts::truncate_by(&control.value, slot, true, |text| text_width(self.book, text, self.font_size))
    }

    /// `centered_baseline_offset` of a font stack, the stack as the cascade holds it.
    fn centered(&self, family: &str) -> Result<f64, Diagnostic> {
        self.book
            .centered_baseline_offset(family, self.font_size)
            .map_err(diag::err_internal)
    }
}

/// The band: the `<g data-dbt-variables>` group and its height. `controls` is not empty.
pub fn band(
    controls: &Controls,
    width: f64,
    align: Align,
    path: &str,
    style: &Style,
    book: &FontBook,
) -> Result<(Node, f64, Vec<Diagnostic>), Diagnostic> {
    let vars = &style.variables;
    let layout = lay_out(&controls.list, width, style, book)?;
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
            row_offset(&layout, placed.y, width, align),
            align,
            path,
        )?);
    }
    if let Some(reset) = &layout.reset {
        drawn.push(draw_reset(
            &ink,
            reset,
            row_offset(&layout, reset.y, width, align),
            controls.reset_enabled,
        )?);
    }
    // The anchor sits outside the control group, transparent: only fields carry a background.
    let anchor = el(
        "rect",
        Attrs::new()
            .set("data-dbt-variables-box", "true")
            .set("data-dbt-align", align.name())
            .set("class", "dbt-pointer-inert")
            .set("x", "0")
            .set("y", "0")
            .set("width", px(width))
            .set("height", px(layout.height))
            .set("fill", "none"),
        vec![],
    );
    let group = el(
        "g",
        Attrs::new().set("data-dbt-variables-static", "true"),
        drawn,
    );
    let attrs = Attrs::new().set("data-dbt-variables", "true").set_if(controls.language.is_some(), "data-dbt-language", controls.language.clone().unwrap_or_default()).set_if(controls.dropped.is_some(), "data-dbt-dropped", controls.dropped.clone().unwrap_or_default()).set(
        "style",
        format!(
            "--dbt-variable-field-border: {}",
            vars.border.color.as_str()
        ),
    );
    Ok((
        Node::element(el("g", attrs, vec![anchor, group])),
        layout.height,
        warnings,
    ))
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
    let lead = if placed.labeled { placed.label_width + vars.control_gap } else { 0.0 };
    let field_x = x + lead;
    let field_width = (placed.width - lead).max(0.0);
    let field_height = vars.input.height;
    // A wrapped button row is taller than one row; its label and at-rest value belong to the first.
    let field_y = placed.y + (vars.container_height - field_height) / 2.0;
    let baseline =
        placed.y + vars.container_height / 2.0 + ink.centered(vars.label.font.family.as_str())?;
    // `_draw_control`: a control authored in another file has no path, so neither it nor its label is a handle.
    let authored = !path.is_empty() && !control.imported;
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
    let mut parts = if placed.labeled { vec![label] } else { Vec::new() };
    parts.extend(draw_field(
        ink,
        control,
        placed,
        (field_x, field_y, field_width, field_height),
        align,
    )?);

    let name = control.name.as_str();
    let attrs = Attrs::new()
        .set("data-dbt-variable", name)
        .set_if(authored, "data-authored-path", format!("{path}.{name}"))
        .set_if(authored, "data-authored-kind", "variable")
        .set("data-dbt-input", control.widget.name())
        .set_if(!placed.segment_rows.is_empty(), "data-dbt-form", "buttons")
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
    if !control.option_counts.is_empty() {
        let pairs = control.option_counts.iter().map(|(n, text)| format!("[{n}, {}]", d3rs::py_str::json_string(text))).collect::<Vec<_>>().join(", ");
        attrs = attrs.set("data-dbt-option-counts", format!("[{pairs}]"));
    }
    attrs = attrs
        .set("data-dbt-x", px(x))
        .set("data-dbt-y", px(placed.y))
        .set("data-dbt-width", px(placed.width))
        .set("data-dbt-height", px(placed.height));
    Ok(el("g", attrs, parts))
}

/// `_draw_reset`: hidden at rest, drawn so a static export keeps the gap a live board fills; dimmed
/// in the placeholder ink while every filter it would reset is at its default.
fn draw_reset(ink: &Ink, reset: &Reset, dx: f64, enabled: bool) -> Result<Element, Diagnostic> {
    let vars = ink.vars();
    let x = reset.x + dx;
    let color = if enabled {
        &vars.value.font.color
    } else {
        &vars.placeholder.font.color
    };
    let field_y = reset.y + (reset.height - vars.input.height) / 2.0;
    let baseline = reset.y + reset.height / 2.0 + ink.centered(vars.value.font.family.as_str())?;
    let rect = el(
        "rect",
        Attrs::new()
            .set("x", px(x))
            .set("y", px(field_y))
            .set("width", px(reset.width))
            .set("height", px(vars.input.height))
            .set("rx", px(vars.input.border.radius))
            .set("fill", vars.input.background.as_str())
            .set("stroke", "none"),
        vec![],
    );
    let text = text_el(
        Attrs::new()
            .set("x", px(x + vars.input.padding.left))
            .set("y", px(baseline))
            .set("font-size", px(ink.font_size))
            .set("font-family", ink.value_family.as_str())
            .set("fill", color.as_str()),
        &word("controls.reset")?,
    );
    let attrs = Attrs::new()
        .set("data-dbt-reset", "true")
        .set_if(!enabled, "data-dbt-enabled", "false")
        .set("opacity", "0");
    let mut group = el("g", attrs, vec![rect]);
    group.children.push(Child::Element(text));
    Ok(group)
}

/// `_draw_field`: a button row, a checkbox and a slider are shapes, the rest are fields.
fn draw_field(
    ink: &Ink,
    control: &Control,
    placed: &Placed,
    (x, y, width, height): (f64, f64, f64, f64),
    align: Align,
) -> Result<Vec<Element>, Diagnostic> {
    if !placed.segment_rows.is_empty() {
        return draw_buttons(ink, control, placed, (x, y, width), align);
    }
    match control.widget.sizing() {
        Sizing::Checkbox => draw_checkbox(ink, control, x, y, height),
        Sizing::Slider => draw_slider(ink, control, x, y, width, height),
        _ => draw_text_field(ink, control, (x, y, width, height), true, None),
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
    parts.push(text_el(
        Attrs::new()
            .set("x", px(text_at.unwrap_or(x + vars.input.padding.left)))
            .set("y", px(baseline))
            .set("font-size", px(ink.font_size))
            .set("font-family", ink.value_family.as_str())
            .set("fill", color.as_str()),
        &ink.drawn_value(control)?,
    ));
    let mid = y + height / 2.0;
    match control.widget.ornament() {
        Ornament::Arrow if ornamented => parts.push(draw_arrow(ink, x + width, mid)),
        Ornament::Calendar if ornamented => parts.push(draw_calendar(ink, x + width, mid)),
        _ => {}
    }
    Ok(parts)
}

/// `_segment_path`: a segment's outline, rounded only on the corners the button row's border rounds.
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

/// `_draw_buttons`: the button row, and the selected value standing in for it at rest, both in the same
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
    let run_on = if align == Align::End || !placed.labeled { None } else { Some(label_end + text_width(ink.book, " ", ink.font_size)?) };
    let rest_x = if align == Align::End { x + width - placed.value_width } else { x };
    let at_rest = draw_text_field(ink, control, (rest_x, y, placed.value_width, field_height), false, run_on)?;
    let baseline_offset = ink.centered(vars.value.font.family.as_str())?;
    let mut drawn = Vec::new();
    let mut segments = control.segments.iter();
    for (index, widths) in placed.segment_rows.iter().enumerate() {
        let row_y = placed.y + index as f64 * pitch + pad_y;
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

/// `_value_text`: a value stated as text where every control's value sits.
fn value_text(
    ink: &Ink,
    control: &Control,
    x: f64,
    mid: f64,
    lead: Attrs,
) -> Result<Element, Diagnostic> {
    let vars = ink.vars();
    let baseline = mid + ink.centered(vars.value.font.family.as_str())?;
    Ok(text_el(
        lead.set("x", px(x))
            .set("y", px(baseline))
            .set("font-size", px(ink.font_size))
            .set("font-family", ink.value_family.as_str())
            .set("fill", vars.value.font.color.as_str()),
        &control.value,
    ))
}

/// `_draw_checkbox`: Yes or No as text at rest, and the box drawn hidden for the runtime.
fn draw_checkbox(
    ink: &Ink,
    control: &Control,
    x: f64,
    y: f64,
    height: f64,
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
    Ok(vec![value_text(ink, control, x, y + height / 2.0, Attrs::new().set("data-dbt-at-rest", "true"))?, el("g", hidden, glyph)])
}

/// `_draw_slider`: the value as text, then a hidden track with a thumb at it.
fn draw_slider(
    ink: &Ink,
    control: &Control,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<Vec<Element>, Diagnostic> {
    let vars = ink.vars();
    let Bounds::Slider { fraction, .. } = control.bounds else {
        return Err(diag::err_internal("a slider carries its bounds"));
    };
    let track = vars.input.widths.range;
    let track_x = x + width - track;
    let mid = y + height / 2.0;
    Ok(vec![
        value_text(ink, control, x, mid, Attrs::new().set("data-dbt-ornament", "slider-value"))?,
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

/// `_draw_arrow`: the chevron that marks a dropdown, in its reserved width, hidden at rest.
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

/// `_draw_calendar`: the glyph that marks a date picker, hidden at rest.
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
