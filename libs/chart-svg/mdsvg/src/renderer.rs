//! Layout of a parsed Markdown AST into `scene` nodes: every painted thing is an
//! `Element` of raw attribute values and text, and `print` is the one place
//! that escapes and serializes. `render_content` is the single layout pass;
//! the extent it reserves is `RenderResult::height`.
//!
//! Headings, paragraphs, fenced code blocks (plain and highlighted),
//! blockquotes, ordered/unordered lists, tables, and horizontal rules. Every
//! run is measured in the face the style paints it in (`text_font`,
//! `code_font`), shaped by `measure::shaped`; a table cell lays out through the
//! one line layout prose reads.
//!
//! `measure_blocks`/`render_block_window` are the public contract a column
//! packer needs (this crate owns line breaking; a caller decides where the
//! breaks go); a table/hr counts as ONE unsplittable block there, same as a
//! heading or a code block. Pygments-driven code highlighting (gated on
//! `style.code_highlight`) is ported for YAML only: a fence naming
//! any other language Pygments resolves refuses by name while it is on, and
//! an alias Pygments does not know takes the plain branch. A raw HTML block
//! paints as the escaped text of its source (`allow_raw_html=False`, the constructor default and the only value the
//! `none` and `safe_subset` tiers reach); with `allow_raw_html=True`
//! (`trusted_raw`) it is the `foreignObject` of `raw_html::sanitize`. Block and inline
//! images paint at their authored, `data:`-decoded (`images.rs`), or
//! fallback size; a file or remote size read is not ported and refuses by
//! name.

use std::cell::Cell;
use std::collections::HashMap;

use crate::card::{self, CARD_FOOTER_HEIGHT, CARD_FOOTER_PADDING_X, CARD_RADIUS};
use crate::css::css_font_family_stack;
use crate::highlight::{highlight_code, CodeSegment};
use crate::images::{data_uri_image_size, is_data_uri, ImageSize};
use mdparse::parser::{parse as parse_markdown, PY_INT_MAX_STR_DIGITS};
use crate::style::Style;
use mdparse::types::{is_gallery,
    AnyBlock, Blockquote, Card, CodeBlock, Document, Heading, ImageBlock, ListItem, OrderedList,
    Paragraph, RawHtmlBlock, Span, SpanType, Start, Table, TableCell, TableRow, UnorderedList,
};
use crate::utils::collapse_spaces;
use d3rs::invariant::{at, broken, Invariant};
use d3rs::py_float::{py_float_sum, py_fsum, py_sum, PyNum};
use d3rs::py_str::is_py_space;
use measure::fonts::{split_token_precise, wrap_measured_pieces, WrapPiece};
use measure::shaped::{Font, FontBook};
use scene::{AttrValue, Attrs, Chars, Child, Element, Escape, Extent, Node, Role, Shape};
use sha2::{Digest, Sha256};

/// One markdown element. Attribute values and text stay raw: `print` escapes them.
fn el(tag: &str, attrs: Vec<(&'static str, AttrValue)>, children: Vec<Child>) -> Element {
    Element {
        tag: tag.to_string(),
        attrs: attrs.into_iter().fold(Attrs::new(), |attrs, (name, value)| match value {
            AttrValue::Geom(v) => attrs.geom(name, v),
            AttrValue::Text(text) => attrs.set(name, text),
            other => broken(&format!("mdsvg writes text and coordinates only, got {other:?}")),
        }),
        children,
    }
}

/// A coordinate or length attribute; `print` writes it rounded to a hundredth.
fn g(v: f64) -> AttrValue {
    AttrValue::Geom(v)
}

/// An authored text attribute.
fn t(text: impl Into<String>) -> AttrValue {
    AttrValue::Text(text.into())
}

/// Authored text: markdown's own, printed as mdsvg's markup prints it (quotes and whitespace
/// as character references).
fn quoted(text: impl Into<String>) -> Child {
    Child::Text(Chars::new(text, Escape::Mdsvg))
}

/// Whitespace between elements, printed as written.
fn ws(text: &str) -> Child {
    Child::Text(Chars::new(text, Escape::Attr))
}

/// A `<text>`-like element holding `runs`. Empty runs still print `<text ...></text>`, not a
/// self-closing tag.
fn text_el(attrs: Vec<(&'static str, AttrValue)>, mut runs: Vec<Child>) -> Element {
    if runs.is_empty() {
        runs.push(quoted(""));
    }
    el("text", attrs, runs)
}

fn table_gridline(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    stroke: &[(&'static str, AttrValue)],
) -> Element {
    let mut attrs = vec![
        ("x1", g(x1)),
        ("y1", g(y1)),
        ("x2", g(x2)),
        ("y2", g(y2)),
    ];
    attrs.extend(stroke.iter().cloned());
    el("line", attrs, vec![])
}

/// `elements` each on its own line, indented two spaces: how markdown markup has always laid out.
fn lines<T>(elements: &[Element], whitespace: fn(String) -> T, element: fn(Element) -> T) -> Vec<T> {
    let mut out = Vec::with_capacity(elements.len() * 2);
    for (i, e) in elements.iter().enumerate() {
        out.push(whitespace(if i == 0 { "  " } else { "\n  " }.to_string()));
        out.push(element(e.clone()));
    }
    out
}

/// [`lines`] as children of an enclosing element.
pub fn indented(elements: &[Element]) -> Vec<Child> {
    lines(elements, |s| ws(&s), Child::Element)
}

/// [`lines`] at the top level of a scene.
pub fn indented_nodes(elements: &[Element]) -> Vec<Node> {
    lines(elements, |s| Node::chars(Chars::new(s, Escape::Attr)), Node::element)
}

/// First 8 hex chars of the SHA-256 digest of `input`. Mirrors Python's
/// `hashlib.sha256(input.encode(), usedforsecurity=False).hexdigest()[:8]`.
fn sha256_hex8(input: &str) -> String {
    Sha256::digest(input.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

// Fixed order: also the order the rules are hashed and rendered in, so
// changing it would churn every class prefix for no visual reason.
const STYLE_RULE_NAMES: [&str; 6] = ["text", "mono", "heading", "code", "link", "blockquote"];

/// A table row with more cells than the header gives columns: the parser
/// pads and truncates every row to the header's width, so only a hand-built
/// `Table` reaches it, in `table_column_extents`.
const TABLE_ROW_TOO_WIDE: &str = "mdsvg-rs: a table row has more cells than its header";

fn style_rule_body<'a>(bodies: &'a HashMap<&'static str, String>, name: &str) -> &'a String {
    bodies
        .get(name)
        .held("style_rule_bodies has a body for every STYLE_RULE_NAMES entry")
}

/// A rule's `font-feature-settings` declaration, led by the space that separates it from the one before; empty for no tags.
fn features_decl(features: &[String]) -> String {
    scene::font_feature_settings(features).map_or_else(String::new, |decl| format!(" {decl};"))
}

/// CSS declarations for each `.md-*` rule, keyed by its bare name, in
/// `STYLE_RULE_NAMES` order. Shared by `style_rules` (which renders
/// them) and `compute_class_prefix` (which hashes them), so the two can
/// never drift out of sync. Mirrors `_style_rule_bodies`.
fn style_rule_bodies(style: &Style) -> HashMap<&'static str, String> {
    let text_weight = match &style.font_weight {
        Some(w) => format!(" font-weight: {};", w),
        None => String::new(),
    };
    let (code_family, code_features) = style.code_face();
    let mut code_extra = features_decl(code_features);
    if !style.code_font_weight.is_empty() {
        code_extra += &format!(" font-weight: {};", style.code_font_weight);
    }
    if !style.code_font_style.is_empty() {
        code_extra += &format!(" font-style: {};", style.code_font_style);
    }
    if style.code_font_size != 0.0 {
        code_extra += &format!(" font-size: {}px;", print::geometry(style.code_font_size));
    }
    if !style.code_font_decoration.is_empty() {
        code_extra += &format!(" text-decoration: {};", style.code_font_decoration);
    }

    let (heading_family, heading_features) = style.heading_face();

    let (bq_family, bq_features) = style.blockquote_face();
    let mut bq_extra = format!(" font-family: {};{}", css_font_family_stack(bq_family), features_decl(bq_features));
    if !style.blockquote_font_weight.is_empty() {
        bq_extra += &format!(" font-weight: {};", style.blockquote_font_weight);
    }
    if !style.blockquote_font_style.is_empty() {
        bq_extra += &format!(" font-style: {};", style.blockquote_font_style);
    }
    if style.blockquote_font_size != 0.0 {
        bq_extra += &format!(" font-size: {}px;", print::geometry(style.blockquote_font_size));
    }
    if !style.blockquote_font_decoration.is_empty() {
        bq_extra += &format!(" text-decoration: {};", style.blockquote_font_decoration);
    }

    HashMap::from([
        (
            "text",
            format!(
                "font-family: {}; fill: {};{}{}",
                css_font_family_stack(&style.font_family),
                style.text_color,
                text_weight,
                features_decl(&style.font_features)
            ),
        ),
        (
            "mono",
            format!(
                "font-family: {};{}",
                css_font_family_stack(&style.mono_font_family),
                features_decl(&style.mono_font_features)
            ),
        ),
        (
            "heading",
            format!(
                "font-family: {}; fill: {}; font-weight: {};{}",
                css_font_family_stack(heading_family),
                style.get_heading_color(),
                style.heading_font_weight,
                features_decl(heading_features)
            ),
        ),
        (
            "code",
            format!(
                "font-family: {}; fill: {};{code_extra}",
                css_font_family_stack(code_family),
                style.code_color
            ),
        ),
        ("link", format!("fill: {};", style.link_color)),
        (
            "blockquote",
            format!("fill: {};{}", style.blockquote_color, bq_extra),
        ),
    ])
}

/// Deterministic scope for a renderer's `.md-*` classes. Mirrors
/// `_compute_class_prefix`: inline SVG has no style scope in an HTML page,
/// so two boards sharing a page would have the *last* `.md-heading` rule
/// win for both without this. Hashing the rule bodies means identical
/// styles correctly share a scope while distinct styles never collide. The
/// hash input is the rules as printed (escaped), as Python hashes them.
fn compute_class_prefix(style: &Style) -> String {
    let bodies = style_rule_bodies(style);
    let css = STYLE_RULE_NAMES
        .iter()
        .map(|name| print::xml_escape_attr(style_rule_body(&bodies, name)))
        .collect::<Vec<_>>()
        .join("\u{0}");
    sha256_hex8(&css)
}

// Vertical chip geometry constants, derived from the measured fonts.
/// The served monospace face a code stack falls back on.
const MONO_FACE: &str = "'Source Code Pro'";

const CHIP_CAP_HEIGHT_RATIO: f64 = 0.72;
const CHIP_DESCENDER_RATIO: f64 = 0.20;

fn apply_case(text: &str, case: &str) -> String {
    match case {
        "upper" => text.to_uppercase(),
        "lower" => text.to_lowercase(),
        _ => text.to_string(),
    }
}

/// Items in `block` when it is a list.
fn list_item_count(block: &AnyBlock) -> Option<usize> {
    match block {
        AnyBlock::UnorderedList(list) => Some(list.items.len()),
        AnyBlock::OrderedList(list) => Some(list.items.len()),
        _ => None,
    }
}

/// The `count` items of list `block` from `start`,
/// numbered as they are in `block`.
fn list_window(block: &AnyBlock, start: usize, count: usize) -> Result<AnyBlock, String> {
    let window = |items: &[ListItem]| items.iter().skip(start).take(count).cloned().collect();
    Ok(match block {
        AnyBlock::UnorderedList(list) => {
            AnyBlock::UnorderedList(UnorderedList { items: window(&list.items) })
        }
        AnyBlock::OrderedList(list) => AnyBlock::OrderedList(OrderedList {
            items: window(&list.items),
            start: Start::Number(list_number(&list.start, start)?),
        }),
        _ => broken("list_window is asked only of a list"),
    })
}

/// The number the item `offset` places after the list's first one carries,
/// as `ol.start + idx` prints it (an unbounded int).
fn list_number(start: &Start, offset: usize) -> Result<String, String> {
    let refusal = |digits: &dyn std::fmt::Display| {
        format!("mdsvg-rs: ordered list number {digits} is too large to count and is not supported")
    };
    let first = match start {
        Start::Number(first) => first,
        Start::TooLarge(digits) => return Err(refusal(digits)),
    };
    let mut digits: Vec<u8> = first.bytes().rev().map(|b| b - b'0').collect();
    let mut carry = offset;
    for digit in digits.iter_mut() {
        if carry == 0 {
            break;
        }
        carry += usize::from(*digit);
        *digit = (carry % 10) as u8;
        carry /= 10;
    }
    while carry > 0 {
        digits.push((carry % 10) as u8);
        carry /= 10;
    }
    let sum: String = digits.iter().rev().map(|d| char::from(b'0' + d)).collect();
    if sum.len() > PY_INT_MAX_STR_DIGITS {
        return Err(refusal(&format!("{first} + {offset}")));
    }
    Ok(sum)
}

fn round_half(size: f64) -> f64 {
    // Python's `round()` is round-half-to-even (banker's rounding), unlike
    // `f64::round`'s round-half-away-from-zero — `round_ties_even` is the
    // one that agrees with it on the .25/.75 ties this snaps to.
    (size * 2.0).round_ties_even() / 2.0
}

/// The font a run of text paints in. A bold run takes `bold_font_weight`; any other takes its block's
/// weight (a heading's, `normal` included; a body block's `normal` defers to the body rule), else the body rule's. Every run of a heading paints in the heading family.
fn text_font<'s>(style: &'s Style, size: f64, block_weight: Option<&str>, is_bold: bool, is_italic: bool, is_heading: bool) -> Font<'s> {
    let (family, features) = if is_heading { style.heading_face() } else { (style.font_family.as_str(), style.font_features.as_slice()) };
    let weight = if is_bold {
        Some(style.bold_font_weight.as_str())
    } else {
        block_weight.filter(|weight| is_heading || *weight != "normal").or(style.font_weight.as_deref())
    };
    Font { family, size, weight: numeric_weight(weight).map(|w| w as f32), italic: is_italic, features }
}

fn numeric_weight(value: Option<&str>) -> Option<f64> {
    let value = value?;
    match value.trim_matches(is_py_space).to_lowercase().as_str() {
        "normal" => Some(400.0),
        "bold" => Some(700.0),
        // `float()` strips the Unicode `White_Space` set, not `\x1c`-`\x1f`.
        _ => value.trim().parse::<f64>().ok(),
    }
}

/// Wrap one code line's `(text, color)` segments into visual lines of at most
/// `max_chars` characters, cutting at fixed character intervals. A token is
/// split only when a cut boundary happens to land inside it.
fn wrap_colored_line(segments: &[CodeSegment], max_chars: i64) -> Vec<Vec<CodeSegment>> {
    let mut visual_lines: Vec<Vec<CodeSegment>> = Vec::new();
    let mut current: Vec<CodeSegment> = Vec::new();
    let mut current_len: i64 = 0;
    for (text, color) in segments {
        let mut remaining = text.as_str();
        while !remaining.is_empty() {
            let mut chunk_len = max_chars - current_len;
            if chunk_len <= 0 {
                visual_lines.push(std::mem::take(&mut current));
                current_len = 0;
                chunk_len = max_chars;
            }
            let chunk: String = remaining.chars().take(chunk_len.max(0) as usize).collect();
            remaining = &remaining[chunk.len()..];
            current_len += chunk.chars().count() as i64;
            current.push((chunk, color.clone()));
        }
    }
    visual_lines.push(current);
    visual_lines
}

/// Truncate a line's `(text, color)` segments to at most `max_len`
/// characters, dropping trailing segments/characters beyond the limit.
fn truncate_segments(segments: &[CodeSegment], max_len: i64) -> Vec<CodeSegment> {
    let mut out: Vec<CodeSegment> = Vec::new();
    let mut remaining = max_len;
    for (text, color) in segments {
        if remaining <= 0 {
            break;
        }
        let chunk: String = text.chars().take(remaining.max(0) as usize).collect();
        remaining -= chunk.chars().count() as i64;
        if !chunk.is_empty() {
            out.push((chunk, color.clone()));
        }
    }
    out
}

/// Measured layout for one rendered table
/// row — `cell_lines[cell]` is that cell's laid-out lines.
struct TableRowLayout {
    cell_lines: Vec<Vec<Line>>,
    row_height: f64,
}

/// A render's nodes: the `<style>` its classes need and the painted elements in document order,
/// laid out for `height` at `width`.
#[derive(Debug, Clone)]
pub struct RenderResult {
    pub elements: Vec<Element>,
    /// One CSS rule line per class, scoped `.md-<hash>-<name>`: the hash is a function of the
    /// renderer's style, so two renders of one style print the same lines.
    pub rules: Vec<String>,
    pub width: f64,
    pub height: f64,
    pub max_content_width: f64,
}

/// The rule lines already written into one `<svg>`: a rule is printed once per scope.
#[derive(Debug, Clone, Default)]
pub struct StyleScope(std::collections::HashSet<String>);

impl StyleScope {
    /// Record `rules` as written into this scope by something other than [`StyleScope::style`].
    pub fn note(&mut self, rules: &[String]) {
        self.0.extend(rules.iter().cloned());
    }

    /// The `<style>` of the rules of `rules` this scope has not yet seen, `None` when it has seen
    /// them all. Every rule it returns is now seen.
    pub fn style(&mut self, rules: &[String]) -> Option<Element> {
        let fresh: Vec<String> = rules.iter().filter(|rule| self.0.insert((*rule).clone())).cloned().collect();
        (!fresh.is_empty()).then(|| style_element(&fresh))
    }
}

/// A `<style>` element holding `rules`, one per line.
fn style_element(rules: &[String]) -> Element {
    let mut children = vec![ws("\n")];
    for rule in rules {
        children.push(quoted(rule.clone()));
        children.push(ws("\n"));
    }
    // The last newline already closes the final rule; the tag sits two spaces in.
    children.pop();
    children.push(ws("\n  "));
    el("style", vec![], children)
}

impl RenderResult {
    /// The `<style>` of every rule of this render.
    pub fn style(&self) -> Element {
        style_element(&self.rules)
    }

    /// The `<style>` and the elements as children of an enclosing element, one per line.
    pub fn content(&self) -> Vec<Child> {
        let mut out = indented(&[self.style()]);
        out.push(ws("\n"));
        out.extend(indented(&self.elements));
        out
    }

    /// The standalone `<svg>`; its extent is the size the layout reserved.
    pub fn svg(&self) -> Node {
        let mut lines = vec![self.style()];
        lines.extend(self.elements.iter().cloned());
        let newline = || Node::chars(Chars::new("\n", Escape::Attr));
        let mut children = vec![newline()];
        children.extend(indented_nodes(&lines));
        children.push(newline());
        // The markdown root's size is written to 0.01, unlike a chart's root, which prints in full.
        let on_grid = |v: f64| print::geometry(v).parse::<f64>().held("geometry prints a number");
        let extent = Extent { width: on_grid(self.width), height: on_grid(self.height) };
        Node::new(Role::Chrome, Attrs::new(), Shape::Svg { extent, children })
    }
}

/// Line-level measurement of one markdown block at a given width — enough
/// for a caller to decide where to break a document across boxes of
/// limited height (columns, pages, slides) without mdsvg knowing what a
/// box is. `line_advances` is one height per line, from the same line layout
/// render draws; a list reports one height per item, and a slice of it draws
/// those heights plus `item_gap` between each two. An unsplittable block
/// reports a single advance, its whole height, so a packer can treat every
/// block the same way.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockMetrics {
    pub line_advances: Vec<f64>,
    pub space_before: f64,
    pub splittable: bool,
    pub keep_with_next: bool,
    /// Whitespace the block draws above its own content (headings) —
    /// reported separately so a caller placing this block at the top of a
    /// box can collapse it.
    pub leading_margin: f64,
    /// How far a heading rises when it opens a column of body text: its
    /// `leading_margin`, plus the whole body lines that put its first baseline
    /// below a paragraph's, so the two share a first baseline and everything
    /// under the heading stays on the body-line grid.
    pub column_lift: f64,
    /// Each advance is one list item, not one line: an item stays whole and
    /// any two may part, so the rules a caller applies between lines, widows,
    /// orphans and a lone line under a heading among them, do not apply
    /// between these.
    pub whole_items: bool,
    /// Space drawn between two items of a window, and in no advance. Reported
    /// apart for the same reason as `leading_margin`: an item opening a box
    /// sits at its top.
    pub item_gap: f64,
}

#[derive(Debug, Clone)]
struct RenderContext {
    x: f64,
    y: f64,
    width: f64,
    indent: f64,
}

impl RenderContext {
    fn with_offset(&self, dy: f64) -> RenderContext {
        RenderContext {
            x: self.x,
            y: self.y + dy,
            width: self.width,
            indent: self.indent,
        }
    }

    fn with_indent(&self, additional_indent: f64) -> RenderContext {
        RenderContext {
            x: self.x + additional_indent,
            y: self.y,
            width: self.width - additional_indent,
            indent: self.indent + additional_indent,
        }
    }
}

/// The width of a [`Card`]'s picture where the author sets none: two fit side by side in a page of prose.
const CARD_WIDTH: f64 = 224.0;
/// A card's picture is this many times wider than tall; a taller board shows its top.
const CARD_ASPECT_RATIO: f64 = 1.6;
/// Right of a card that shares a line of text, before the space that follows it, so a run of cards wraps as a gallery.
const CARD_GUTTER: f64 = 12.0;
/// Below such a card, before the line's own descent.
const CARD_ROW_GUTTER: f64 = 12.0;
/// Between the columns and between the rows of a gallery, as between a folder page's cards.
const GALLERY_COLUMN_GAP: f64 = 20.0;
const GALLERY_ROW_GAP: f64 = 24.0;

/// A [`Card`] laid out: its picture's box, and its title cut to the one line of its footer.
#[derive(Debug, Clone)]
pub struct CardBox {
    card: Card,
    width: f64,
    picture_height: f64,
    title: String,
    /// The part of `title` the footer has room for.
    shown: String,
}

impl CardBox {
    fn height(&self) -> f64 {
        self.picture_height + CARD_FOOTER_HEIGHT
    }
}

/// An inline image's resolved on-page box.
#[derive(Debug, Clone)]
pub struct InlineImage {
    pub url: String,
    pub alt: String,
    pub width: f64,
    pub height: f64,
    /// A `data:` image's decoded width stays an integer until scaling makes it a float, and
    /// CPython's `sum()` adds an int without compensation.
    pub width_is_int: bool,
    /// Set for a card, whose box is `width` by `height` with its gutter.
    pub card: Option<CardBox>,
}

impl InlineImage {
    fn width_addend(&self) -> PyNum {
        if self.width_is_int {
            PyNum::Int(self.width)
        } else {
            PyNum::Float(self.width)
        }
    }
}

/// A run of text with consistent styling, or one inline image.
#[derive(Debug, Clone)]
pub struct TextRun {
    pub text: String,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_code: bool,
    /// A code run painted on a background chip; tables paint code without one.
    pub chip: bool,
    pub is_link: bool,
    pub is_strike: bool,
    pub url: Option<String>,
    pub image: Option<InlineImage>,
}

/// One wrapped line, its baseline `ascent` below its
/// top and its `height`.
#[derive(Debug, Clone)]
struct Line {
    runs: Vec<TextRun>,
    ascent: f64,
    height: f64,
}

/// The run a space between two runs paints
/// in; it is measured as this run.
fn separator_run(previous: &TextRun, run: &TextRun, separator: &str) -> TextRun {
    if previous.same_style(run) {
        return run.with_text(separator);
    }
    TextRun {
        is_bold: previous.is_bold && run.is_bold,
        is_italic: previous.is_italic && run.is_italic,
        ..TextRun::plain(separator)
    }
}

impl TextRun {
    fn plain(text: impl Into<String>) -> Self {
        TextRun {
            text: text.into(),
            is_bold: false,
            is_italic: false,
            is_code: false,
            chip: false,
            is_link: false,
            is_strike: false,
            url: None,
            image: None,
        }
    }

    /// An image run never merges with anything, another image included: each
    /// is its own `<image>`.
    pub fn same_style(&self, other: &TextRun) -> bool {
        self.image.is_none()
            && other.image.is_none()
            && self.is_bold == other.is_bold
            && self.is_italic == other.is_italic
            && self.is_code == other.is_code
            && self.is_link == other.is_link
            && self.is_strike == other.is_strike
            && self.url == other.url
    }

    pub fn with_text(&self, text: impl Into<String>) -> TextRun {
        TextRun {
            text: text.into(),
            ..self.clone()
        }
    }

    pub fn append(&self, text: &str) -> TextRun {
        self.with_text(format!("{}{}", self.text, text))
    }
}

pub struct SVGRenderer<'a> {
    pub style: Style,
    class_prefix: String,
    book: &'a FontBook,
    /// The code rule's stack, ending in the served monospace face: the stack's `monospace` keyword
    /// paints in a monospace face, and a stack naming no served one would measure as Inter.
    code_family: String,
    mono_char_width: Cell<Option<f64>>,
    /// The body face's ascent and descent in ems: where a line's baseline sits in its box.
    ascent_em: f64,
    descent_em: f64,
    max_content_width: Cell<f64>,
    /// Whether an image block asks its source for an intrinsic size (default false). Off, an image is sized by its authored
    /// `{width= height=}` or the style alone. On is not ported and refuses.
    fetch_image_sizes: bool,
    /// Whether a raw HTML block (default false) is sanitized into a `foreignObject`
    /// (`board.html_policy == "trusted_raw"`) rather than painted as the text of its source.
    allow_raw_html: bool,
    /// The host's law for stretching a divider's dash pattern to the
    /// rule's length. Unset, the authored pattern is drawn as is.
    dash_fit: Option<fn(&str, f64) -> String>,
}

impl<'a> SVGRenderer<'a> {
    /// Every run is measured in the face `style` paints it
    /// with, shaped by `book`.
    pub fn new(style: Style, book: &'a FontBook) -> Result<Self, String> {
        // The `ValueError` of `Style.__post_init__` is reported as
        // `ERR-STYLE-CSS-VALUE-INVALID` (`diagnostic/codes/compile.yaml`, template
        // `Invalid style value for markdown text: {detail}.`), so a style that
        // fails validation is refused here with the same code.
        style.validate_css().map_err(|detail| {
            format!("ERR-STYLE-CSS-VALUE-INVALID: Invalid style value for markdown text: {detail}.")
        })?;
        let class_prefix = compute_class_prefix(&style);
        let body = book.run("", &text_font(&style, 1.0, None, false, false, false))?;
        let code_family = format!("{}, {MONO_FACE}", style.code_face().0);

        Ok(SVGRenderer {
            style,
            class_prefix,
            book,
            code_family,
            mono_char_width: Cell::new(None),
            ascent_em: body.ascent,
            descent_em: body.descent,
            max_content_width: Cell::new(0.0),
            fetch_image_sizes: false,
            allow_raw_html: false,
            dash_fit: None,
        })
    }

    /// Mirrors the constructor's `dash_fitter=` keyword.
    pub fn with_dash_fit(mut self, fit: fn(&str, f64) -> String) -> Self {
        self.dash_fit = Some(fit);
        self
    }

    /// Mirrors the constructor's `fetch_image_sizes=` keyword.
    pub fn with_fetch_image_sizes(mut self, fetch_image_sizes: bool) -> Self {
        self.fetch_image_sizes = fetch_image_sizes;
        self
    }

    /// Mirrors the constructor's `allow_raw_html=` keyword.
    pub fn with_allow_raw_html(mut self, allow_raw_html: bool) -> Self {
        self.allow_raw_html = allow_raw_html;
        self
    }

    /// Load precise monospace measurement on first actual code use.
    fn ensure_mono_char_width(&self) -> Result<f64, String> {
        if let Some(w) = self.mono_char_width.get() {
            return Ok(w);
        }
        let width = self.book.run("M", &self.code_font(1.0))?.advance;
        self.mono_char_width.set(Some(width));
        Ok(width)
    }

    /// The font an inline code run or code block paints in: the code rule's.
    fn code_font(&self, size: f64) -> Font<'_> {
        let style = &self.style;
        let weight = if style.code_font_weight.is_empty() { "400" } else { style.code_font_weight.as_str() };
        Font {
            family: &self.code_family,
            size,
            weight: numeric_weight(Some(weight)).map(|w| w as f32),
            italic: style.code_font_style == "italic",
            features: style.code_face().1,
        }
    }

    /// Measure text width in the font it paints in: `text_font` for a run of text, `code_font` for
    /// a code run.
    #[allow(clippy::too_many_arguments)]
    fn measure_text(
        &self,
        text: &str,
        font_size: f64,
        is_bold: bool,
        is_italic: bool,
        is_mono: bool,
        font_weight: Option<&str>,
        is_heading: bool,
    ) -> Result<f64, String> {
        let font = if is_mono {
            self.code_font(self.inline_code_size(font_size))
        } else {
            text_font(&self.style, font_size, font_weight, is_bold, is_italic, is_heading)
        };
        Ok(self.book.run(text, &font)?.advance)
    }

    fn render_blocks_to_elements(
        &self,
        blocks: &Document,
        width: f64,
        padding: f64,
    ) -> Result<(Vec<Element>, f64), String> {
        self.max_content_width.set(0.0);
        let content_width = width - (padding * 2.0);

        let mut svg_elements: Vec<Element> = Vec::new();
        let mut current_y = padding;
        let mut prev_block: Option<&AnyBlock> = None;

        for block in blocks {
            if let Some(prev) = prev_block {
                current_y += self.inter_block_gap(prev, block);
            }
            let lift = if prev_block.is_none() {
                self.heading_margins(block).0
            } else {
                0.0
            };
            let ctx = RenderContext {
                x: padding,
                y: padding,
                width: content_width,
                indent: 0.0,
            };
            let (elements, height) =
                self.render_block(block, &ctx.with_offset(current_y - ctx.y - lift))?;
            svg_elements.extend(elements);
            current_y += height - lift;
            prev_block = Some(block);
        }

        let total_height = current_y + padding;
        Ok((svg_elements, total_height))
    }

    /// The narrowest width at which `blocks`
    /// lay out with no line wrapped (CSS max-content) — every paragraph,
    /// heading, list item and table cell on one line, plus the indents and
    /// padding the renderer puts around them. A block image asks for its set
    /// width or `style.image_width`; with neither it fills the container, so
    /// like rules and raw HTML it asks for none. Rounded up to 0.01px.
    pub fn max_content_width(&self, blocks: &[AnyBlock]) -> Result<f64, String> {
        Ok((self.blocks_max_content(blocks)? * 100.0).ceil() / 100.0)
    }

    fn blocks_max_content(&self, blocks: &[AnyBlock]) -> Result<f64, String> {
        blocks
            .iter()
            .try_fold(0.0_f64, |widest, block| Ok(widest.max(self.block_max_content(block)?)))
    }

    /// Width of `runs` on one line, the
    /// pieces wrapping would lay out. Runs are built for no available width,
    /// so an inline image keeps its natural size rather than shrinking to fit.
    fn one_line_width(
        &self,
        runs: &[TextRun],
        font_size: f64,
        font_weight: Option<&str>,
        is_heading: bool,
    ) -> Result<f64, String> {
        let pieces = self.run_pieces(runs, f64::INFINITY, font_size, font_weight, is_heading)?;
        let widths = pieces.iter().map(|piece| match piece.meta.and_then(|i| at(runs, i).image.as_ref()) {
            Some(image) => image.width_addend(),
            None => PyNum::Float(piece.width),
        });
        let separators: Vec<f64> = pieces.iter().skip(1).map(|p| p.separator_width).collect();
        Ok(py_sum(widths) + py_float_sum(&separators))
    }

    /// Each column's narrowest and
    /// widest width, padding included, rounded up to 0.01px.
    fn table_column_extents(&self, table: &Table) -> Result<(Vec<f64>, Vec<f64>), String> {
        let padding = 2.0 * self.style.table_cell_padding;
        let size = self.style.base_font_size;
        let mut mins = vec![0.0_f64; table.header.cells.len()];
        let mut maxs = mins.clone();
        let rows = std::iter::once((&table.header, true))
            .chain(table.rows.iter().map(|row| (row, false)));
        for (row, is_header) in rows {
            for (col, cell) in row.cells.iter().enumerate() {
                let widest_token = self.widest_token(&self.table_cell_runs(cell, is_header, if is_header { 0.0 } else { size })?, size, None, false)?;
                let one_line = self.one_line_width(&self.table_cell_runs(cell, is_header, 0.0)?, size, None, false)?;
                let (Some(min), Some(max)) = (mins.get_mut(col), maxs.get_mut(col)) else {
                    return Err(TABLE_ROW_TOO_WIDE.into());
                };
                *min = min.max(widest_token + padding);
                *max = max.max(one_line + padding);
            }
        }
        let round_up = |w: &f64| (w * 100.0).ceil() / 100.0;
        Ok((mins.iter().map(round_up).collect(), maxs.iter().map(round_up).collect()))
    }

    /// The narrowest whole-pixel width at which no word of
    /// `blocks` is split mid-glyph, the widest unbreakable token of any block in the font it paints
    /// in. A table's floor is each column at its widest cell word plus padding; a rule, an image,
    /// a code block and raw HTML wrap nothing and have none.
    pub fn min_content_width(&self, blocks: &[AnyBlock]) -> Result<f64, String> {
        let mut floor = 0.0_f64;
        for block in blocks {
            floor = floor.max(self.block_min_width(block)?);
        }
        Ok(floor.ceil())
    }

    /// The widest whitespace-delimited token of any run, in the run's
    /// own face, with an inline-code chip's padding on both sides.
    fn widest_token(&self, runs: &[TextRun], font_size: f64, font_weight: Option<&str>, is_heading: bool) -> Result<f64, String> {
        let mut widest = 0.0_f64;
        for run in runs {
            // `str.split()`: the words between whitespace runs, never a run itself.
            for token in split_whitespace_tokens(&run.text).into_iter().filter(|token| !token.chars().all(is_py_space)) {
                let width = self.measure_text(token, font_size, run.is_bold, run.is_italic, run.is_code, font_weight, is_heading)?;
                widest = widest.max(width + 2.0 * self.chip_inset(run));
            }
        }
        Ok(widest)
    }

    /// The runs' inline images are sized for the font size.
    fn block_min_width(&self, block: &AnyBlock) -> Result<f64, String> {
        let size = self.style.base_font_size;
        match block {
            AnyBlock::Paragraph(p) => self.widest_token(&self.build_text_runs(&p.spans, size)?, size, None, false),
            AnyBlock::Heading(h) => {
                let heading_size = self.style.get_heading_size(h.level);
                let runs = self.build_text_runs(&h.spans, heading_size)?;
                self.widest_token(&runs, heading_size, Some(&self.style.heading_font_weight), true)
            }
            AnyBlock::UnorderedList(l) => self.list_min_width(&l.items),
            AnyBlock::OrderedList(l) => self.list_min_width(&l.items),
            AnyBlock::Blockquote(bq) => {
                let mut widest = 0.0_f64;
                for inner in &bq.blocks {
                    widest = widest.max(self.block_min_width(inner)?);
                }
                Ok(self.style.blockquote_padding + widest)
            }
            AnyBlock::Table(t) => Ok(py_float_sum(&self.table_column_extents(t)?.0)),
            _ => Ok(0.0),
        }
    }

    fn list_min_width(&self, items: &[ListItem]) -> Result<f64, String> {
        let size = self.style.base_font_size;
        let mut widest = 0.0_f64;
        for item in items {
            let mut inner = self.widest_token(&self.build_text_runs(&item.spans, size)?, size, None, false)?;
            for child in &item.children {
                inner = inner.max(self.block_min_width(child)?);
            }
            widest = widest.max(self.style.list_indent + inner);
        }
        Ok(widest)
    }

    /// Content-sized columns, wrapping
    /// only when `available` forces it.
    fn table_column_widths(&self, table: &Table, available: f64) -> Result<Vec<f64>, String> {
        let (mins, maxs) = self.table_column_extents(table)?;
        if py_float_sum(&maxs) <= available {
            return Ok(maxs);
        }
        if py_float_sum(&mins) > available {
            return Ok(vec![available / mins.len() as f64; mins.len()]);
        }
        let flex: Vec<f64> = mins.iter().zip(&maxs).map(|(lo, hi)| hi - lo).collect();
        let slack = (available - py_float_sum(&mins)) / py_float_sum(&flex);
        Ok(mins.iter().zip(&flex).map(|(lo, extra)| lo + extra * slack).collect())
    }

    fn table_max_content(&self, table: &Table) -> Result<f64, String> {
        Ok(py_float_sum(&self.table_column_extents(table)?.1))
    }

    fn block_max_content(&self, block: &AnyBlock) -> Result<f64, String> {
        let style = &self.style;
        match block {
            AnyBlock::Paragraph(p) => self.one_line_width(
                &self.build_text_runs(&p.spans, 0.0)?,
                style.base_font_size,
                Some("normal"),
                false,
            ),
            AnyBlock::Heading(h) => self.one_line_width(
                &self.build_text_runs(&h.spans, 0.0)?,
                style.get_heading_size(h.level),
                Some(&style.heading_font_weight),
                true,
            ),
            AnyBlock::UnorderedList(l) => self.list_max_content(&l.items),
            AnyBlock::OrderedList(l) => self.list_max_content(&l.items),
            AnyBlock::Blockquote(bq) => {
                let mut widest = 0.0_f64;
                for inner in &bq.blocks {
                    let width = match inner {
                        AnyBlock::Paragraph(p) => {
                            let (spans, size) = self.blockquote_text(p);
                            self.one_line_width(
                                &self.build_text_runs(&spans, 0.0)?,
                                size,
                                Some("normal"),
                                false,
                            )?
                        }
                        other => self.block_max_content(other)?,
                    };
                    widest = widest.max(width);
                }
                Ok(style.blockquote_padding + widest)
            }
            AnyBlock::Table(t) => self.table_max_content(t),
            AnyBlock::CodeBlock(code) => {
                let char_width = self.block_code_size() * self.ensure_mono_char_width()?;
                // `str.splitlines()` boundaries; only the longest line's length matters.
                let longest = code
                    .code
                    .split(['\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}'])
                    .map(|line| line.chars().count())
                    .max()
                    .unwrap_or(0);
                Ok(longest as f64 * char_width + 2.0 * self.code_block_padding().0)
            }
            AnyBlock::ImageBlock(ImageBlock { card: Some(card), alt, width, height, .. }) => Ok(self.card_box(card, alt, *width, *height, 0.0)?.width),
            AnyBlock::ImageBlock(img) => Ok(img.width.or(style.image_width).unwrap_or(0.0)),
            AnyBlock::HorizontalRule(_) | AnyBlock::RawHtmlBlock(_) => Ok(0.0),
        }
    }

    fn list_max_content(&self, items: &[ListItem]) -> Result<f64, String> {
        let mut widest = 0.0_f64;
        for item in items {
            let own = self.one_line_width(
                &self.build_text_runs(&item.spans, 0.0)?,
                self.style.base_font_size,
                Some("normal"),
                false,
            )?;
            widest = widest.max(own.max(self.blocks_max_content(&item.children)?));
        }
        Ok(self.style.list_indent + widest)
    }

    /// Lay `blocks` out once: the nodes and the extent they reserve. A caller
    /// that only wants the height reads `height`; there is no second pass.
    pub fn render_content(
        &self,
        blocks: &Document,
        width: f64,
        padding: f64,
    ) -> Result<RenderResult, String> {
        let (svg_elements, total_height) =
            self.render_blocks_to_elements(blocks, width, padding)?;
        Ok(RenderResult {
            elements: svg_elements,
            rules: self.style_rules(),
            width,
            height: total_height,
            max_content_width: self.max_content_width.get(),
        })
    }

    /// The scoped class name for bare rule `name` (e.g. "heading"). Mirrors
    /// `_scoped_class`.
    fn scoped_class(&self, name: &str) -> String {
        format!("md-{}-{}", self.class_prefix, name)
    }

    /// Measure each block's lines at `width`. The measure half of a
    /// measure-then-place pair — a caller that needs to fill fixed-height
    /// boxes measures once here, decides its own breaks, then draws runs of
    /// lines with `render_block_window`.
    pub fn measure_blocks(
        &self,
        blocks: &Document,
        width: f64,
    ) -> Result<Vec<BlockMetrics>, String> {
        let ctx = RenderContext {
            x: 0.0,
            y: 0.0,
            width,
            indent: 0.0,
        };
        let mut metrics = Vec::with_capacity(blocks.len());
        let mut prev: Option<&AnyBlock> = None;

        for block in blocks {
            let gap = prev.map_or(0.0, |p| self.inter_block_gap(p, block));
            if let AnyBlock::Paragraph(p) = block {
                let lines = self.text_lines(
                    &p.spans,
                    width,
                    self.style.base_font_size,
                    "normal",
                    self.style.line_height,
                    false,
                )?;
                metrics.push(BlockMetrics {
                    // An empty paragraph still occupies one blank line.
                    line_advances: if lines.is_empty() {
                        vec![self.style.base_font_size * self.style.line_height]
                    } else {
                        lines.iter().map(|line| line.height).collect()
                    },
                    space_before: gap,
                    splittable: true,
                    keep_with_next: false,
                    leading_margin: 0.0,
                    column_lift: 0.0,
                    whole_items: false,
                    item_gap: 0.0,
                });
            } else if let Some(items) = list_item_count(block).filter(|&n| n > 0) {
                let line_advances = (0..items)
                    .map(|i| Ok(self.render_block(&list_window(block, i, 1)?, &ctx)?.1))
                    .collect::<Result<Vec<_>, String>>()?;
                metrics.push(BlockMetrics {
                    line_advances,
                    space_before: gap,
                    splittable: true,
                    keep_with_next: false,
                    leading_margin: 0.0,
                    column_lift: 0.0,
                    whole_items: true,
                    item_gap: self.style.list_item_spacing,
                });
            } else {
                let (_, height) = self.render_block(block, &ctx)?;
                metrics.push(BlockMetrics {
                    line_advances: vec![height],
                    space_before: gap,
                    splittable: false,
                    keep_with_next: matches!(block, AnyBlock::Heading(_)),
                    leading_margin: self.heading_margins(block).0,
                    column_lift: self.column_lift(block, width)?,
                    whole_items: false,
                    item_gap: 0.0,
                });
            }
            prev = Some(block);
        }

        Ok(metrics)
    }

    /// How far a column block lifts its content.
    fn column_lift(&self, block: &AnyBlock, width: f64) -> Result<f64, String> {
        let margin = self.heading_margins(block).0;
        let AnyBlock::Heading(heading) = block else {
            return Ok(margin);
        };
        let line = self.style.base_font_size * self.style.line_height;
        let drop = self.first_baseline(&vec![block.clone()], width)?
            - self.first_baseline(&vec![AnyBlock::Paragraph(Paragraph { spans: heading.spans.clone() })], width)?;
        Ok(margin + (drop / line).round_ties_even() * line)
    }

    /// Render `count` lines of `block`, beginning at line `start` (`count:
    /// None` means "to the end"). The placement half of the pair — the
    /// window is drawn at the top of its own coordinate box, so a
    /// continuation does not inherit the offset of the lines preceding it.
    /// A list's window counts items, and an ordered list keeps its numbering.
    /// An unsplittable block ignores the window and renders whole — asking
    /// for a slice of something indivisible is a caller error the caller
    /// can already avoid by reading `BlockMetrics::splittable`.
    pub fn render_block_window(
        &self,
        block: &AnyBlock,
        width: f64,
        start: usize,
        count: Option<usize>,
    ) -> Result<RenderResult, String> {
        let ctx = RenderContext {
            x: 0.0,
            y: 0.0,
            width,
            indent: 0.0,
        };
        let (elements, height) = if let AnyBlock::Paragraph(p) = block {
            self.render_text_block(
                &p.spans,
                &ctx,
                self.style.base_font_size,
                &self.scoped_class("text"),
                "normal",
                None,
                Some((start, count)),
                false,
            )?
        } else if let (Some(_), Some(count)) = (list_item_count(block), count) {
            self.render_block(&list_window(block, start, count)?, &ctx)?
        } else {
            self.render_block(block, &ctx)?
        };

        Ok(RenderResult {
            elements,
            rules: self.style_rules(),
            width,
            height,
            max_content_width: self.max_content_width.get(),
        })
    }

    fn style_rules(&self) -> Vec<String> {
        let bodies = style_rule_bodies(&self.style);
        STYLE_RULE_NAMES
            .iter()
            .map(|name| format!("    .{} {{ {} }}", self.scoped_class(name), style_rule_body(&bodies, name)))
            .collect()
    }

    /// Painted size of an inline-code run sitting in text of `host_font_size`.
    fn chip_inset(&self, run: &TextRun) -> f64 {
        if run.chip && !run.text.is_empty() {
            self.style.inline_code_padding
        } else {
            0.0
        }
    }

    fn inline_code_size(&self, host_font_size: f64) -> f64 {
        if self.style.code_font_size != 0.0 {
            return self.style.code_font_size;
        }
        round_half(host_font_size * self.style.code_font_scale)
    }

    /// Painted size of a fenced code block. Scales off `base_font_size`
    /// rather than any host: a block sits inside nothing, so tying it to a
    /// surrounding size would make it jump around.
    fn block_code_size(&self) -> f64 {
        if self.style.code_font_size != 0.0 {
            return self.style.code_font_size;
        }
        round_half(self.style.base_font_size * self.style.code_font_scale)
    }

    /// SVG presentation attrs for a fenced code `<text>`, honoring the full
    /// code font overlay. `font_size` is already resolved by
    /// `block_code_size`; re-resolving the override here would be a second
    /// copy of that decision.
    fn code_text_attrs(&self, font_size: f64) -> Vec<(&'static str, AttrValue)> {
        let s = &self.style;
        let (family, features) = s.code_face();
        let weight = if s.code_font_weight.is_empty() {
            "400"
        } else {
            &s.code_font_weight
        };
        // An attribute value, not a CSS declaration: Python
        // does not route the family through
        // `css_font_family_stack`.
        let mut attrs = vec![
            ("font-family", t(family.to_string())),
            ("font-size", g(font_size)),
            ("font-weight", t(weight.to_string())),
        ];
        if let Some(settings) = scene::font_feature_settings(features) {
            attrs.push(("style", t(settings)));
        }
        if !s.code_font_style.is_empty() {
            attrs.push(("font-style", t(s.code_font_style.clone())));
        }
        if !s.code_font_decoration.is_empty() {
            attrs.push(("text-decoration", t(s.code_font_decoration.clone())));
        }
        attrs
    }

    /// Widest line's raw text width (no padding) — the real painted extent,
    /// which 'show' overflow mode lets exceed the box.
    fn code_content_width(&self, lines: &[String], char_width: f64) -> f64 {
        lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * char_width
    }

    fn code_block_width(&self, content_width: f64, padding: f64, max_width: f64) -> f64 {
        max_width.min(content_width + (padding * 2.0))
    }

    fn code_block_padding(&self) -> (f64, f64) {
        let padding_x = self.style.code_block_padding;
        // WHY: code blocks need enough side padding for the border but less
        // vertical padding so tight prose rhythm does not clip surrounding lines.
        let padding_y = padding_x * (2.0 / 3.0);
        (padding_x, padding_y)
    }

    /// Split a code block into one `(text, color)` segment list per source
    /// line. Python colors the lines with Pygments when `style.code_highlight`
    /// is on and the fence names a language Pygments resolves; an unknown
    /// alias falls through to the plain block.
    /// The glyph's own leading, rounded up to
    /// whole body lines.
    fn code_line_height(&self, font_size: f64) -> f64 {
        let body_line = self.style.base_font_size * self.style.line_height;
        (font_size * 1.4 / body_line).ceil() * body_line
    }

    fn logical_code_lines(&self, code: &CodeBlock) -> Result<Vec<Vec<CodeSegment>>, String> {
        if self.style.code_highlight {
            if let Some(language) = code.language.as_deref().filter(|l| !l.is_empty()) {
                if let Some(lines) = highlight_code(&code.code, language, &self.style.code_theme)? {
                    return Ok(lines);
                }
            }
        }
        Ok(code
            .code
            .split('\n')
            .map(|line| {
                if line.is_empty() {
                    Vec::new()
                } else {
                    vec![(line.to_string(), String::new())]
                }
            })
            .collect())
    }

    /// Render one code-block source line as a single `<text>`. `None` for a
    /// blank line — the caller still advances y but emits no element.
    fn render_code_line_element(
        &self,
        segments: &[CodeSegment],
        x: f64,
        y: f64,
        code_attrs: &[(&'static str, AttrValue)],
        default_fill: &str,
        clip_path: Option<&str>,
    ) -> Option<Element> {
        let text: String = segments.iter().map(|(t, _)| t.as_str()).collect();
        if text.is_empty() {
            return None;
        }

        let mut attrs = vec![("x", g(x)), ("y", g(y))];
        attrs.extend(code_attrs.iter().cloned());
        attrs.push(("xml:space", t("preserve".to_string())));
        let colored = segments.iter().any(|(_, color)| !color.is_empty());
        if !colored {
            attrs.push(("fill", t(default_fill.to_string())));
        }
        if let Some(clip_path) = clip_path {
            attrs.push(("clip-path", t(clip_path.to_string())));
        }
        if !colored {
            let shown = apply_case(&text, &self.style.code_font_case);
            return Some(el("text", attrs, vec![quoted(shown)]));
        }

        let tspans = segments
            .iter()
            .filter(|(seg_text, _)| !seg_text.is_empty())
            .map(|(seg_text, color)| {
                let fill = if color.is_empty() {
                    default_fill
                } else {
                    color
                };
                let shown = apply_case(seg_text, &self.style.code_font_case);
                Child::Element(el(
                    "tspan",
                    vec![("fill", t(fill.to_string()))],
                    vec![quoted(shown)],
                ))
            })
            .collect();
        Some(el("text", attrs, tspans))
    }

    fn code_inline_style_parts(&self, host_font_size: f64) -> Vec<String> {
        let s = &self.style;
        let (family, features) = s.code_face();
        let mut parts = vec![
            format!("font-family: {}", css_font_family_stack(family)),
            format!("fill: {}", s.code_color),
            format!(
                "font-size: {}px",
                print::geometry(self.inline_code_size(host_font_size))
            ),
        ];
        parts.extend(scene::font_feature_settings(features));
        if !s.code_font_weight.is_empty() {
            parts.push(format!("font-weight: {}", s.code_font_weight));
        }
        if !s.code_font_style.is_empty() {
            parts.push(format!("font-style: {}", s.code_font_style));
        }
        if !s.code_font_decoration.is_empty() {
            parts.push(format!("text-decoration: {}", s.code_font_decoration));
        }
        parts
    }

    fn link_text_decoration_style(&self) -> Vec<&'static str> {
        if !self.style.link_underline {
            return Vec::new();
        }
        vec![
            "text-decoration: underline",
            "text-decoration-style: solid",
            "text-decoration-thickness: 1px",
            "text-underline-offset: 1px",
        ]
    }

    /// Returns `(margin_top, margin_bottom)` if block is a Heading, else
    /// `(0, 0)`.
    fn heading_margins(&self, block: &AnyBlock) -> (f64, f64) {
        match block {
            AnyBlock::Heading(h) => self.heading_margins_at(h.level),
            _ => (0.0, 0.0),
        }
    }

    fn heading_margins_at(&self, level: u8) -> (f64, f64) {
        let font_size = self.style.get_heading_size(level);
        let top_px = match self.style.minor_heading_margin_top_px {
            Some(minor) if level >= 3 => Some(minor),
            _ => self.style.heading_margin_top_px,
        };
        let margin_top = top_px.unwrap_or(font_size * self.style.heading_margin_top);
        let bottom_px = match self.style.major_heading_margin_bottom_px {
            Some(major) if level <= 2 => Some(major),
            _ => self.style.heading_margin_bottom_px,
        };
        let margin_bottom = bottom_px.unwrap_or(font_size * self.style.heading_margin_bottom);
        (margin_top, margin_bottom)
    }

    /// A heading's laid-out lines, the shift
    /// that moves them down inside their block, and the block's text extent.
    /// With `heading_grid_px` the block is a whole number of gridlines and the
    /// last baseline sits where body text's baseline sits in the last of them.
    fn heading_lines(&self, heading: &Heading, width: f64) -> Result<(Vec<Line>, f64, f64), String> {
        let style = &self.style;
        let multiplier = style.heading_line_height.unwrap_or(style.line_height);
        let lines = self.text_lines(
            &heading.spans,
            width,
            style.get_heading_size(heading.level),
            &style.heading_font_weight,
            multiplier,
            true,
        )?;
        let text_height: f64 = lines.iter().map(|line| line.height).sum();
        let (grid, last) = match (style.heading_grid_px, lines.last()) {
            (Some(grid), Some(last)) => (grid, last),
            _ => return Ok((lines, 0.0, text_height)),
        };
        let box_height = ((text_height / grid - 0.1 - 1e-9).ceil().max(1.0)) * grid;
        let natural_last_baseline = text_height - last.height + last.ascent;
        let body_baseline = self.baseline_offset(style.base_font_size, style.line_height);
        let shift = box_height - grid + body_baseline - natural_last_baseline;
        Ok((lines, shift, box_height))
    }

    /// How far below a document's top edge its
    /// first baseline sits, the number the first line was drawn with at
    /// `width`. A heading opening the document collapses its top margin, and
    /// an inline image taller than the text pushes the baseline down with it;
    /// a title band aligning controls to that line needs this exact number.
    /// The first block must be a heading or a paragraph.
    pub fn first_baseline(&self, blocks: &Document, width: f64) -> Result<f64, String> {
        let (spans, font_size, font_weight, multiplier, is_heading) = match blocks.first() {
            Some(AnyBlock::Heading(heading)) => {
                let (lines, shift, _) = self.heading_lines(heading, width)?;
                // An empty heading paints no text; its line box still has a baseline.
                return Ok(lines.first().map_or_else(
                    || {
                        self.baseline_offset(
                            self.style.get_heading_size(heading.level),
                            self.style.heading_line_height.unwrap_or(self.style.line_height),
                        )
                    },
                    |line| line.ascent + shift,
                ));
            }
            Some(AnyBlock::Paragraph(paragraph)) => (
                &paragraph.spans,
                self.style.base_font_size,
                "normal",
                self.style.line_height,
                false,
            ),
            Some(other) => {
                let block_type = match other {
                    AnyBlock::CodeBlock(_) => "CODE_BLOCK",
                    AnyBlock::Blockquote(_) => "BLOCKQUOTE",
                    AnyBlock::UnorderedList(_) => "UNORDERED_LIST",
                    AnyBlock::OrderedList(_) => "ORDERED_LIST",
                    AnyBlock::HorizontalRule(_) => "HORIZONTAL_RULE",
                    AnyBlock::Table(_) => "TABLE",
                    AnyBlock::ImageBlock(_) => "IMAGE",
                    AnyBlock::RawHtmlBlock(_) => "HTML_BLOCK",
                    AnyBlock::Paragraph(_) | AnyBlock::Heading(_) => broken("an earlier arm handles a heading or paragraph"),
                };
                return Err(format!(
                    "first_baseline needs a heading or paragraph, got BlockType.{block_type}"
                ));
            }
            None => return Err("mdsvg-rs: first_baseline of an empty document not supported".into()),
        };
        let lines = self.text_lines(spans, width, font_size, font_weight, multiplier, is_heading)?;
        // An empty heading paints no text; its line box still has a baseline.
        Ok(lines
            .first()
            .map_or(self.baseline_offset(font_size, multiplier), |line| line.ascent))
    }

    /// The `(top, height)` of a heading's text
    /// inside its block at `width`, from the block's top edge with the top
    /// margin collapsed.
    /// How far below the heading's top the middle of its first line's box sits at `width`.
    pub fn heading_first_line_middle(&self, heading: &Heading, width: f64) -> Result<f64, String> {
        let (lines, shift, _) = self.heading_lines(heading, width)?;
        let size = self.style.get_heading_size(heading.level);
        let fallback = size * self.style.heading_line_height.unwrap_or(self.style.line_height);
        Ok(shift + lines.first().map_or(fallback, |line| line.height) / 2.0)
    }

    pub fn heading_text_box(&self, heading: &Heading, width: f64) -> Result<(f64, f64), String> {
        let (lines, shift, _) = self.heading_lines(heading, width)?;
        Ok((shift, lines.iter().map(|line| line.height).sum()))
    }

    fn inter_block_gap(&self, prev: &AnyBlock, curr: &AnyBlock) -> f64 {
        let prev_is_h = matches!(prev, AnyBlock::Heading(_));
        let curr_is_h = matches!(curr, AnyBlock::Heading(_));
        if prev_is_h && curr_is_h {
            let (_, prev_bottom) = self.heading_margins(prev);
            return -prev_bottom;
        }
        if prev_is_h || curr_is_h {
            return 0.0;
        }
        self.style.paragraph_spacing
    }

    fn render_block(
        &self,
        block: &AnyBlock,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        match block {
            AnyBlock::Paragraph(p) => self.render_paragraph(p, ctx),
            AnyBlock::Heading(h) => self.render_heading(h, ctx),
            AnyBlock::CodeBlock(c) => self.render_code_block(c, ctx),
            AnyBlock::Blockquote(b) => self.render_blockquote(b, ctx),
            AnyBlock::UnorderedList(ul) => self.render_unordered_list(ul, ctx),
            AnyBlock::OrderedList(ol) => self.render_ordered_list(ol, ctx),
            AnyBlock::HorizontalRule(_) => self.render_horizontal_rule(ctx),
            AnyBlock::Table(t) => self.render_table(t, ctx),
            AnyBlock::ImageBlock(i) => self.render_image_block(i, ctx),
            AnyBlock::RawHtmlBlock(raw) => self.render_raw_html_block(raw, ctx),
        }
    }

    /// The size of an image: none when the aspect ratio
    /// is enforced; a `data:` URI decoded from its own payload either way
    /// (`images.rs`); any other source only when sizes are fetched, which is
    /// not ported and refuses by name.
    fn get_image_size(&self, url: &str) -> Result<Option<ImageSize>, String> {
        if self.style.image_enforce_aspect_ratio {
            return Ok(None);
        }
        if is_data_uri(url) {
            return data_uri_image_size(url);
        }
        if self.fetch_image_sizes {
            return Err("mdsvg-rs: image size fetch not supported".into());
        }
        Ok(None)
    }

    /// `image_fallback_aspect_ratio`, refused where it would divide by zero or
    /// paint a negative box.
    fn fallback_aspect_ratio(&self) -> Result<f64, String> {
        let ratio = self.style.image_fallback_aspect_ratio;
        if ratio <= 0.0 {
            return Err("mdsvg-rs: image non-positive fallback aspect ratio not supported".into());
        }
        Ok(ratio)
    }

    /// An image block's box. Width is the authored
    /// `{width=}` else `style.image_width`, each capped to the column, else the
    /// column; height is the authored `{height=}` (never capped), else the
    /// decoded aspect ratio when a width was authored, else
    /// `style.image_height`, else the decoded aspect ratio, else width over
    /// `image_fallback_aspect_ratio`. The size is read first, so a corrupt
    /// `data:` payload raises even when both dimensions are authored.
    fn render_image_block(
        &self,
        img: &ImageBlock,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        if let Some(card) = &img.card {
            let laid = self.card_box(card, &img.alt, img.width, img.height, ctx.width)?;
            return Ok((vec![self.paint_card(ctx.x, ctx.y, &laid)?], laid.height()));
        }
        let actual_size = self.get_image_size(&img.url)?;
        let img_width = match (img.width, self.style.image_width) {
            (Some(w), _) | (None, Some(w)) => ctx.width.min(w),
            (None, None) => ctx.width,
        };
        let img_height = match (img.height, actual_size, self.style.image_height) {
            (Some(h), _, _) => h,
            (None, Some(size), _) if img.width.is_some() => img_width / size.aspect_ratio(),
            (None, _, Some(h)) => h,
            (None, Some(size), None) => img_width / size.aspect_ratio(),
            (None, None, None) => img_width / self.fallback_aspect_ratio()?,
        };
        Ok((
            self.image_elements(ctx.x, ctx.y, img_width, img_height, &img.url, &img.alt),
            img_height,
        ))
    }

    /// A card in `available` width (0 for no limit): the authored picture box, else [`CARD_WIDTH`] at
    /// [`CARD_ASPECT_RATIO`], never wider than `available`.
    fn card_box(&self, card: &Card, title: &str, width: Option<f64>, height: Option<f64>, available: f64) -> Result<CardBox, String> {
        let asked = width.or(height.map(|height| height * CARD_ASPECT_RATIO)).unwrap_or(CARD_WIDTH);
        let width = if available > 0.0 { asked.min(available) } else { asked };
        Ok(CardBox {
            card: card.clone(),
            width,
            picture_height: height.unwrap_or(width / CARD_ASPECT_RATIO),
            title: title.to_string(),
            shown: card::cut_title(self.book, title, width)?,
        })
    }

    /// One `<a>` around the card a folder page draws: a shadowed rounded frame, the board's picture filling its top and a footer
    /// with the title. The static picture stays beneath the board's own, so a thumbnail that does not load (an export, a board
    /// the viewer may not open) leaves it showing.
    fn paint_card(&self, x: f64, y: f64, laid: &CardBox) -> Result<Element, String> {
        let (width, height, total) = (laid.width, laid.picture_height, laid.height());
        let rect = |x: f64, y: f64, width: f64, height: f64, paint: Vec<(&'static str, AttrValue)>| {
            el("rect", [vec![("x", g(x)), ("y", g(y)), ("width", g(width)), ("height", g(height))], paint].concat(), vec![])
        };
        let ink = &self.style.table_border_color;
        let mut picture = vec![rect(x, y, width, height, vec![("fill", t(self.style.code_background.clone()))])];
        let bar = width / 16.0;
        for (index, share) in [0.25, 0.4, 0.3, 0.5, 0.35].iter().enumerate() {
            let bar_height = height * share;
            picture.push(rect(x + width / 2.0 + (index as f64 * 2.0 - 4.5) * bar, y + height * 0.75 - bar_height, bar, bar_height, vec![("fill", t(ink.clone()))]));
        }
        // For a card with no title written, a picture that brings the board's own and covers the file name drawn here.
        let titled = self.style.card_image_colors.as_ref().filter(|_| laid.card.untitled && laid.card.thumbnail.is_some());
        if let Some(thumbnail) = &laid.card.thumbnail {
            let (url, tall) = match titled {
                Some((ink, paper)) => (thumbnail.titled(width, height, ink, paper), total),
                None => (thumbnail.picture(), height),
            };
            picture.push(el(
                "image",
                vec![("x", g(x)), ("y", g(y)), ("width", g(width)), ("height", g(tall)), ("href", t(collapse_spaces(&url))), ("preserveAspectRatio", t("xMinYMin slice")), ("data-literal-src", t(collapse_spaces(&thumbnail.literal()))), ("data-literal-height", g(height))],
                vec![],
            ));
        }
        picture.push(rect(x, y + height - 1.0, width, 1.0, vec![("fill", t(ink.clone())), ("fill-opacity", t("0.5"))]));
        // The id is the geometry itself: two cards sharing an id share a shape.
        let clip = format!("md-card-{}", [x, y, width, total].map(print::geometry).join("-"));
        let shape = rect(x, y, width, total, vec![("rx", g(CARD_RADIUS))]);
        let mut elements = vec![
            el("clipPath", vec![("id", t(clip.clone()))], vec![Child::Element(shape)]),
            rect(x, y, width, total, vec![("rx", g(CARD_RADIUS)), ("fill", t(self.style.card_background.clone())), ("style", t("filter: drop-shadow(0px 1px 1.5px rgba(0, 0, 0, 0.1))")), ("data-card-frame", t(""))]),
            text_el(
                vec![
                    ("x", g(x + CARD_FOOTER_PADDING_X)),
                    ("y", g(y + height + card::title_baseline(self.book)?)),
                    ("font-family", t(card::TITLE_FAMILY)),
                    ("font-size", g(card::TITLE_SIZE)),
                    ("font-weight", t(card::TITLE_WEIGHT.to_string())),
                    ("letter-spacing", t(format!("{}em", card::TITLE_TRACKING))),
                    ("fill", t(self.style.card_ink.clone())),
                ],
                vec![quoted(&laid.shown)],
            ),
            el("g", vec![("clip-path", t(format!("url(#{clip})")))], picture.into_iter().map(Child::Element).collect()),
            rect(x + 0.5, y + 0.5, width - 1.0, total - 1.0, vec![("rx", g(CARD_RADIUS - 0.5)), ("fill", t("none")), ("stroke", t(ink.clone()))]),
        ];
        if laid.shown != laid.title && titled.is_none() {
            elements.insert(0, el("title", vec![], vec![quoted(&laid.title)]));
        }
        Ok(el("a", vec![("href", t(collapse_spaces(&safe_href(&laid.card.href)))), ("data-embed-card", t(""))], elements.into_iter().map(Child::Element).collect()))
    }

    /// One `<image>`, plus a `<title>` for a
    /// non-empty alt — block or inline alike. The URL passes to `href`
    /// unmapped (no `image_url_mapper`).
    fn image_elements(
        &self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        url: &str,
        alt: &str,
    ) -> Vec<Element> {
        let mut elements = vec![el(
            "image",
            vec![
                ("x", g(x)),
                ("y", g(y)),
                ("width", g(width)),
                ("height", g(height)),
                ("href", t(collapse_spaces(url))),
                (
                    "preserveAspectRatio",
                    t(self.style.image_preserve_aspect_ratio.clone()),
                ),
            ],
            vec![],
        )];
        if !alt.is_empty() {
            elements.push(el(
                "title",
                vec![],
                vec![quoted(collapse_spaces(alt))],
            ));
        }
        elements
    }

    /// A hidden rule keeps the space
    /// it occupies; a dashed one is a stroked `<line>` centered on the same
    /// band the solid `<rect>` fills.
    fn render_horizontal_rule(&self, ctx: &RenderContext) -> Result<(Vec<Element>, f64), String> {
        let height = self.style.hr_height;
        let margin = self.style.paragraph_spacing;
        let y_pos = ctx.y + margin;
        let space = margin + height + margin;
        if !self.style.hr_visible {
            return Ok((vec![], space));
        }
        let element = if self.style.hr_dasharray.is_empty() {
            el(
                "rect",
                vec![
                    ("x", g(ctx.x)),
                    ("y", g(y_pos)),
                    ("width", g(ctx.width)),
                    ("height", g(height)),
                    ("fill", t(self.style.hr_color.clone())),
                ],
                vec![],
            )
        } else {
            let mid = y_pos + height / 2.0;
            let dashes = self.dash_fit.map_or_else(|| self.style.hr_dasharray.clone(), |fit| fit(&self.style.hr_dasharray, ctx.width));
            el(
                "line",
                vec![
                    ("x1", g(ctx.x)),
                    ("y1", g(mid)),
                    ("x2", g(ctx.x + ctx.width)),
                    ("y2", g(mid)),
                    ("stroke", t(self.style.hr_color.clone())),
                    ("stroke-width", g(height)),
                    ("stroke-dasharray", t(dashes)),
                ],
                vec![],
            )
        };
        Ok((vec![element], space))
    }

    /// Content-sized columns, a header
    /// background, an outer border, and column/row separator lines.
    fn render_table(
        &self,
        table: &Table,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let mut elements: Vec<Element> = Vec::new();

        let padding = self.style.table_cell_padding;
        let font_size = self.style.base_font_size;

        let col_widths = self.table_column_widths(table, ctx.width)?;
        let table_width = py_float_sum(&col_widths);

        let header_layout =
            self.measure_table_row_layout(&table.header, &col_widths, padding, font_size, true)?;
        let body_layouts: Vec<TableRowLayout> = table
            .rows
            .iter()
            .map(|row| self.measure_table_row_layout(row, &col_widths, padding, font_size, false))
            .collect::<Result<Vec<_>, String>>()?;

        let mut current_y = ctx.y;

        // Header background.
        elements.push(el(
            "rect",
            vec![
                ("x", g(ctx.x)),
                ("y", g(current_y)),
                ("width", g(table_width)),
                ("height", g(header_layout.row_height)),
                ("fill", t(self.style.table_header_background.clone())),
            ],
            vec![],
        ));

        self.render_table_row(
            &mut elements,
            &table.header,
            &header_layout.cell_lines,
            ctx.x,
            current_y,
            &col_widths,
            padding,
            font_size,
            true,
        )?;
        current_y += header_layout.row_height;

        for (row, row_layout) in table.rows.iter().zip(&body_layouts) {
            self.render_table_row(
                &mut elements,
                row,
                &row_layout.cell_lines,
                ctx.x,
                current_y,
                &col_widths,
                padding,
                font_size,
                false,
            )?;
            current_y += row_layout.row_height;
        }

        let total_height = current_y - ctx.y;
        if !self.style.table_border_visible {
            return Ok((elements, total_height));
        }
        let stroke = self.table_border_stroke();

        // Table border.
        let mut border = vec![
            ("x", g(ctx.x)),
            ("y", g(ctx.y)),
            ("width", g(table_width)),
            ("height", g(total_height)),
            ("fill", t("none".to_string())),
        ];
        border.extend(stroke.iter().cloned());
        elements.push(el("rect", border, vec![]));

        // Column separators.
        let mut col_x = ctx.x;
        for col_width in col_widths.iter().take(col_widths.len().saturating_sub(1)) {
            col_x += col_width;
            elements.push(table_gridline(col_x, ctx.y, col_x, current_y, &stroke));
        }

        // Row separators.
        let mut row_y = ctx.y;
        let mut row_heights = vec![header_layout.row_height];
        row_heights.extend(body_layouts.iter().map(|l| l.row_height));
        for row_height in row_heights {
            row_y += row_height;
            if row_y < current_y {
                elements.push(table_gridline(
                    ctx.x,
                    row_y,
                    ctx.x + table_width,
                    row_y,
                    &stroke,
                ));
            }
        }

        Ok((elements, total_height))
    }

    /// The stroke attributes every table
    /// gridline shares. A width of 1 and a solid line add no attribute.
    fn table_border_stroke(&self) -> Vec<(&'static str, AttrValue)> {
        let mut stroke = vec![("stroke", t(self.style.table_border_color.clone()))];
        if self.style.table_border_width != 1.0 {
            stroke.push(("stroke-width", g(self.style.table_border_width)));
        }
        if !self.style.table_border_dasharray.is_empty() {
            stroke.push((
                "stroke-dasharray",
                t(self.style.table_border_dasharray.clone()),
            ));
        }
        stroke
    }

    /// Forces bold widths for header cells; an inline image is sized for
    /// `max_width`.
    fn table_cell_runs(&self, cell: &TableCell, is_header: bool, max_width: f64) -> Result<Vec<TextRun>, String> {
        Ok(self
            .build_text_runs(&cell.spans, max_width)?
            .into_iter()
            .map(|run| TextRun {
                chip: false,
                is_bold: run.is_bold || is_header,
                ..run
            })
            .collect())
    }

    /// Wraps each cell and
    /// returns its rendered line layout.
    fn measure_table_row_layout(
        &self,
        row: &TableRow,
        col_widths: &[f64],
        padding: f64,
        font_size: f64,
        is_header: bool,
    ) -> Result<TableRowLayout, String> {
        let line_height = font_size * self.style.line_height;
        // A cell's text sits one font size below its line's top, not on the half-leading baseline
        // prose uses. An empty cell still paints one (empty) line, so every cell holds at least one.
        let mut cell_lines: Vec<Vec<Line>> = Vec::new();
        for (cell, col_width) in row.cells.iter().zip(col_widths) {
            let max_width = (col_width - (padding * 2.0)).max(1.0);
            let runs = self.table_cell_runs(cell, is_header, max_width)?;
            let mut lines = self.layout_lines(&runs, max_width, font_size, font_size, line_height, None, false)?;
            if lines.is_empty() {
                lines.push(Line { runs: Vec::new(), ascent: font_size, height: line_height });
            }
            cell_lines.push(lines);
        }
        let content_height = cell_lines
            .iter()
            .map(|lines| py_fsum(&lines.iter().map(|line| line.height).collect::<Vec<_>>()))
            .reduce(f64::max)
            .unwrap_or(line_height);
        Ok(TableRowLayout { cell_lines, row_height: content_height + (padding * 2.0) })
    }

    /// One table row.
    #[allow(clippy::too_many_arguments)]
    fn render_table_row(
        &self,
        elements: &mut Vec<Element>,
        row: &TableRow,
        cell_lines: &[Vec<Line>],
        start_x: f64,
        y: f64,
        col_widths: &[f64],
        padding: f64,
        font_size: f64,
        is_header: bool,
    ) -> Result<(), String> {
        let weight = if is_header { self.style.bold_font_weight.as_str() } else { "normal" };
        let text_attrs = vec![
            ("class", t(self.scoped_class("text"))),
            ("font-size", g(font_size)),
            ("font-weight", t(weight.to_string())),
        ];
        let mut x = start_x;
        for (idx, cell) in row.cells.iter().enumerate() {
            // `table_column_extents` refused a row wider than the header, and
            // `measure_table_row_layout` lays out every cell of a row that was not.
            let lines = at(cell_lines, idx);
            let col_width = *at(col_widths, idx);
            let (anchor_x, anchor) = match cell.align.as_deref() {
                Some("center") => (x + col_width / 2.0, "middle"),
                Some("right") => (x + col_width - padding, "end"),
                _ => (x + padding, "start"),
            };
            // Measured at no particular weight, the same as the cell was wrapped.
            self.emit_lines(elements, lines, anchor_x, anchor, y + padding, font_size, None, false, &text_attrs)?;
            x += col_width;
        }
        Ok(())
    }

    fn render_paragraph(
        &self,
        para: &Paragraph,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        self.render_text_block(
            &para.spans,
            ctx,
            self.style.base_font_size,
            &self.scoped_class("text"),
            "normal",
            None,
            None,
            false,
        )
    }

    /// Without `allow_raw_html` the
    /// block's source is one plain `Span`, so it is never parsed for markdown
    /// and reaches the SVG through the same escaping as any paragraph text;
    /// with it, the sanitized block is a `foreignObject` as tall as its lines.
    fn render_raw_html_block(
        &self,
        raw: &RawHtmlBlock,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        if self.allow_raw_html {
            let (mut children, line_count) = crate::raw_html::sanitize(&raw.html)?;
            if children.is_empty() {
                children.push(quoted(""));
            }
            let height = line_count as f64 * self.style.base_font_size * self.style.line_height + 16.0;
            let style = format!(
                "font-family: {}; font-size: {}px; color: {};",
                css_font_family_stack(&self.style.font_family),
                print::geometry(self.style.base_font_size),
                self.style.text_color
            );
            let wrapper = el("div", vec![("xmlns", t("http://www.w3.org/1999/xhtml")), ("style", t(style))], children);
            let fo = el("foreignObject", vec![("x", g(ctx.x)), ("y", g(ctx.y)), ("width", g(ctx.width)), ("height", g(height))], vec![Child::Element(wrapper)]);
            return Ok((vec![fo], height));
        }
        self.render_paragraph(
            &Paragraph {
                spans: vec![Span::text(raw.html.as_str())],
            },
            ctx,
        )
    }

    fn render_heading(
        &self,
        heading: &Heading,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let font_size = self.style.get_heading_size(heading.level);
        let (margin_top, margin_bottom) = self.heading_margins_at(heading.level);

        let font_weight = &self.style.heading_font_weight;
        let (lines, shift, box_height) = self.heading_lines(heading, ctx.width)?;
        let (mut elements, _) = self.paint_text_lines(
            &lines,
            &ctx.with_offset(margin_top + shift),
            font_size,
            &self.scoped_class("heading"),
            font_weight,
            true,
        )?;
        // The first line's text is where a `#fragment` link lands. Not an `id`: the SVG is inlined in
        // pages whose own elements have ids, and a heading's words must not take one of them.
        if let (Some(id), Some(first)) = (&heading.id, elements.iter_mut().find(|element| element.tag == "text")) {
            first.attrs = std::mem::take(&mut first.attrs).set("data-anchor", id.as_str());
        }

        Ok((elements, margin_top + box_height + margin_bottom))
    }

    /// Render a code block with background.
    fn render_code_block(
        &self,
        code: &CodeBlock,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        use crate::style::CodeBlockOverflow::*;
        match self.style.code_block_overflow {
            Wrap => self.render_code_block_wrapped(code, ctx),
            Show => self.render_code_block_simple(code, ctx, "show"),
            Hide => self.render_code_block_simple(code, ctx, "hide"),
            Ellipsis => self.render_code_block_simple(code, ctx, "ellipsis"),
        }
    }

    /// The fenced-code-block background rect, with optional border stroke.
    fn render_code_block_background(
        &self,
        ctx: &RenderContext,
        block_width: f64,
        total_height: f64,
    ) -> Element {
        let mut attrs = vec![
            ("x", g(ctx.x)),
            ("y", g(ctx.y)),
            ("width", g(block_width)),
            ("height", g(total_height)),
            ("fill", t(self.style.code_background.clone())),
            ("rx", g(self.style.code_block_border_radius)),
        ];
        let border_color = &self.style.code_block_border_color;
        if !border_color.is_empty() {
            attrs.push(("stroke", t(border_color.clone())));
            attrs.push(("stroke-width", g(self.style.code_block_border_width)));
        }
        el("rect", attrs, vec![])
    }

    /// Render code block with show/hide/ellipsis overflow.
    fn render_code_block_simple(
        &self,
        code: &CodeBlock,
        ctx: &RenderContext,
        overflow: &str,
    ) -> Result<(Vec<Element>, f64), String> {
        let mut elements: Vec<Element> = Vec::new();

        let (padding_x, padding_y) = self.code_block_padding();
        let font_size = self.block_code_size();
        let line_height = self.code_line_height(font_size);
        let char_width = font_size * self.ensure_mono_char_width()?;
        let max_chars = ((ctx.width - padding_x * 2.0) / char_width) as i64;

        let mut lines = self.logical_code_lines(code)?;

        if overflow == "ellipsis" {
            lines = lines
                .into_iter()
                .map(|segments| {
                    let line_len: i64 =
                        segments.iter().map(|(t, _)| t.chars().count() as i64).sum();
                    if line_len > max_chars && max_chars > 3 {
                        let mut truncated = truncate_segments(&segments, max_chars - 3);
                        truncated.push(("...".to_string(), String::new()));
                        truncated
                    } else {
                        segments
                    }
                })
                .collect();
        }

        let plain_lines: Vec<String> = lines
            .iter()
            .map(|segments| segments.iter().map(|(t, _)| t.as_str()).collect())
            .collect();

        let text_height = lines.len() as f64 * line_height;
        let total_height = text_height + (padding_y * 2.0);
        let content_width = self.code_content_width(&plain_lines, char_width);
        self.max_content_width.set(
            self.max_content_width
                .get()
                .max(ctx.x + padding_x + content_width),
        );
        let block_width = self.code_block_width(content_width, padding_x, ctx.width);

        let mut clip_id: Option<String> = None;
        if overflow == "hide" {
            // Content + geometry, not a pointer address — the address is
            // nondeterministic between runs and can collide when two renders
            // share one document (address reuse). Geometry disambiguates two
            // identical code blocks rendered at different positions in the
            // same document.
            let clip_hash = sha256_hex8(
                &[
                    code.code.as_str(),
                    code.language.as_deref().unwrap_or(""),
                    &print::geometry(ctx.x),
                    &print::geometry(ctx.y),
                    &print::geometry(block_width),
                    &print::geometry(total_height),
                ]
                .join("\u{0}"),
            );
            let id = format!("code-clip-{clip_hash}");
            let clip_rect = el(
                "rect",
                vec![
                    ("x", g(ctx.x)),
                    ("y", g(ctx.y)),
                    ("width", g(block_width)),
                    ("height", g(total_height)),
                ],
                vec![],
            );
            let clip_path = el(
                "clipPath",
                vec![("id", t(id.clone()))],
                vec![Child::Element(clip_rect)],
            );
            elements.push(el("defs", vec![], vec![Child::Element(clip_path)]));
            clip_id = Some(id);
        }

        elements.push(self.render_code_block_background(ctx, block_width, total_height));

        let clip_path = clip_id.as_ref().map(|id| format!("url(#{id})"));
        let code_fill = if self.style.code_color.is_empty() {
            &self.style.text_color
        } else {
            &self.style.code_color
        };
        let code_attrs = self.code_text_attrs(font_size);
        let mut y_offset = ctx.y + padding_y + font_size;
        for segments in &lines {
            if let Some(rendered) = self.render_code_line_element(
                segments,
                ctx.x + padding_x,
                y_offset,
                &code_attrs,
                code_fill,
                clip_path.as_deref(),
            ) {
                elements.push(rendered);
            }
            y_offset += line_height;
        }

        Ok((elements, total_height))
    }

    /// Render code block with wrapped lines.
    fn render_code_block_wrapped(
        &self,
        code: &CodeBlock,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let mut elements: Vec<Element> = Vec::new();

        let (padding_x, padding_y) = self.code_block_padding();
        let font_size = self.block_code_size();
        let line_height = self.code_line_height(font_size);
        let char_width = font_size * self.ensure_mono_char_width()?;
        let max_chars = (10i64).max(((ctx.width - padding_x * 2.0) / char_width) as i64);

        let mut wrapped_lines: Vec<Vec<CodeSegment>> = Vec::new();
        for segments in self.logical_code_lines(code)? {
            wrapped_lines.extend(wrap_colored_line(&segments, max_chars));
        }

        let plain_lines: Vec<String> = wrapped_lines
            .iter()
            .map(|segments| segments.iter().map(|(t, _)| t.as_str()).collect())
            .collect();

        let text_height = wrapped_lines.len() as f64 * line_height;
        let total_height = text_height + (padding_y * 2.0);
        let content_width = self.code_content_width(&plain_lines, char_width);
        self.max_content_width.set(
            self.max_content_width
                .get()
                .max(ctx.x + padding_x + content_width),
        );
        let block_width = self.code_block_width(content_width, padding_x, ctx.width);

        elements.push(self.render_code_block_background(ctx, block_width, total_height));

        let code_fill = if self.style.code_color.is_empty() {
            &self.style.text_color
        } else {
            &self.style.code_color
        };
        let code_attrs = self.code_text_attrs(font_size);
        let mut y_offset = ctx.y + padding_y + font_size;
        for segments in &wrapped_lines {
            if let Some(rendered) = self.render_code_line_element(
                segments,
                ctx.x + padding_x,
                y_offset,
                &code_attrs,
                code_fill,
                None,
            ) {
                elements.push(rendered);
            }
            y_offset += line_height;
        }

        Ok((elements, total_height))
    }

    /// Render a blockquote paragraph using the md-blockquote CSS class.
    /// Case transform is applied here so `blockquote_font_case` is honored.
    fn render_blockquote_paragraph(
        &self,
        para: &Paragraph,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let (spans, bq_font_size) = self.blockquote_text(para);
        self.render_text_block(
            &spans,
            ctx,
            bq_font_size,
            &self.scoped_class("blockquote"),
            "normal",
            None,
            None,
            false,
        )
    }

    /// A blockquote paragraph's spans, case
    /// transform applied, and the size it paints at.
    fn blockquote_text(&self, para: &Paragraph) -> (Vec<Span>, f64) {
        let bq_case = &self.style.blockquote_font_case;
        let italic = self.style.blockquote_font_style == "italic";
        let spans = para
            .spans
            .iter()
            .map(|s| Span {
                text: if bq_case.is_empty() {
                    s.text.clone()
                } else {
                    apply_case(&s.text, bq_case)
                },
                italic: s.italic || italic,
                ..s.clone()
            })
            .collect();
        let size = if self.style.blockquote_font_size != 0.0 {
            self.style.blockquote_font_size
        } else {
            self.style.base_font_size
        };
        (spans, size)
    }

    /// Render a blockquote with left border.
    fn render_blockquote(
        &self,
        bq: &Blockquote,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let mut elements: Vec<Element> = Vec::new();

        let indent = self.style.blockquote_padding;
        let inner_ctx = ctx.with_indent(indent);

        let mut current_y = 0.0;
        let mut inner_elements: Vec<Element> = Vec::new();
        let mut prev_block: Option<&AnyBlock> = None;

        for block in &bq.blocks {
            if let Some(prev) = prev_block {
                current_y += self.inter_block_gap(prev, block);
            }
            // A blockquote is a box like any other, so the block that opens
            // it collapses its leading margin the same way — see
            // render_blocks_to_elements, which states the rule.
            let lift = if prev_block.is_none() {
                self.heading_margins(block).0
            } else {
                0.0
            };
            let (block_elements, height) = if let AnyBlock::Paragraph(p) = block {
                self.render_blockquote_paragraph(p, &inner_ctx.with_offset(current_y - lift))?
            } else {
                self.render_block(block, &inner_ctx.with_offset(current_y - lift))?
            };
            inner_elements.extend(block_elements);
            current_y += height - lift;
            prev_block = Some(block);
        }

        let total_height = current_y;

        let bg_color = &self.style.blockquote_background;
        if !bg_color.is_empty() {
            let rx = self.style.blockquote_border_radius;
            let mut attrs = vec![
                ("x", g(ctx.x)),
                ("y", g(ctx.y)),
                ("width", g(ctx.width)),
                ("height", g(total_height)),
                ("fill", t(bg_color.clone())),
            ];
            if rx != 0.0 {
                attrs.push(("rx", g(rx)));
            }
            elements.push(el("rect", attrs, vec![]));
        }

        elements.push(el(
            "rect",
            vec![
                ("x", g(ctx.x)),
                ("y", g(ctx.y)),
                ("width", g(self.style.blockquote_border_width)),
                ("height", g(total_height)),
                ("fill", t(self.style.blockquote_border_color.clone())),
            ],
            vec![],
        ));

        elements.extend(inner_elements);

        Ok((elements, total_height))
    }

    /// Render nested child blocks (sub-lists, etc.) below an item's own text.
    ///
    /// Returns `(elements, total_height)` where `total_height` includes
    /// `item_height` plus any children. A childless item returns `([], 0.0)`
    /// so flat lists are byte-identical to the pre-children implementation.
    fn render_item_children(
        &self,
        item_ctx: &RenderContext,
        item_height: f64,
        children: &[AnyBlock],
    ) -> Result<(Vec<Element>, f64), String> {
        if children.is_empty() {
            return Ok((Vec::new(), 0.0));
        }
        let mut child_elements: Vec<Element> = Vec::new();
        let mut child_y = item_height;
        for child_block in children {
            let (c_elements, c_height) =
                self.render_block(child_block, &item_ctx.with_offset(child_y))?;
            child_elements.extend(c_elements);
            child_y += c_height;
        }
        Ok((child_elements, child_y - item_height))
    }

    /// A list item's lines, and how far its first
    /// baseline sits below a plain text line's — an inline image makes that
    /// line taller, and the item's marker moves down with the words it labels.
    fn item_lines(&self, item: &ListItem, width: f64) -> Result<(Vec<Line>, f64), String> {
        let font_size = self.style.base_font_size;
        let lines = self.text_lines(&item.spans, width, font_size, "normal", self.style.line_height, false)?;
        let drop = match lines.first() {
            Some(first) => first.ascent - self.baseline_offset(font_size, self.style.line_height),
            None => 0.0,
        };
        Ok((lines, drop))
    }

    /// Half the body font's own bullet (U+2022) ink width at the body size.
    fn bullet_radius(&self) -> Result<f64, String> {
        let body = text_font(&self.style, self.style.base_font_size, None, false, false, false);
        Ok(self.book.ink_width('\u{2022}', &body)? / 2.0)
    }

    /// A task item's marker: an empty box, or a checked one, in the bullet's ink. Its right edge is
    /// where the bullet's would be, and it is four bullet radii on a side.
    fn task_box(&self, right: f64, center_y: f64, bullet_radius: f64, checked: bool) -> Vec<Element> {
        let side = 4.0 * bullet_radius;
        let (left, top) = (right - side, center_y - side / 2.0);
        let ink = || t(self.style.text_color.clone());
        // The 1px stroke is centered on the edge, so the rect sits half a stroke inside the box.
        let mut parts = vec![el(
            "rect",
            vec![
                ("x", g(left + 0.5)),
                ("y", g(top + 0.5)),
                ("width", g(side - 1.0)),
                ("height", g(side - 1.0)),
                ("fill", t("none")),
                ("stroke", ink()),
                ("stroke-width", t("1")),
            ],
            vec![],
        )];
        if checked {
            let at = |fx: f64, fy: f64| format!("{} {}", print::geometry(left + fx * side), print::geometry(top + fy * side));
            parts.push(el(
                "path",
                vec![
                    ("d", t(format!("M{} L{} L{}", at(0.22, 0.52), at(0.42, 0.72), at(0.78, 0.28)))),
                    ("fill", t("none")),
                    ("stroke", ink()),
                    ("stroke-width", t("1")),
                ],
                vec![],
            ));
        }
        parts
    }

    /// Render an unordered list.
    fn render_unordered_list(
        &self,
        ul: &UnorderedList,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let mut elements: Vec<Element> = Vec::new();
        let mut current_y = 0.0;

        let bullet_indent = self.style.list_indent;
        let bullet_radius = self.bullet_radius()?;

        for item in &ul.items {
            // WHY: journalism-style prose lists read quieter with a small
            // marker and a tight, stable gap from marker edge to text.
            let bullet_gap: f64 = 6.5;
            let bullet_x = ctx.x + bullet_indent - bullet_gap - bullet_radius;
            let item_ctx = ctx.with_indent(bullet_indent).with_offset(current_y);
            let (lines, drop) = self.item_lines(item, item_ctx.width)?;
            // Half a line box down is also the center of the line's text: the
            // half-leading above the ascent and below the descent are equal,
            // so the two midpoints coincide.
            let bullet_y = ctx.y
                + current_y
                + (self.style.base_font_size * self.style.line_height / 2.0)
                + drop;

            match item.task {
                None => elements.push(el(
                    "circle",
                    vec![
                        ("cx", g(bullet_x)),
                        ("cy", g(bullet_y)),
                        ("r", g(bullet_radius)),
                        ("fill", t(self.style.text_color.clone())),
                    ],
                    vec![],
                )),
                Some(checked) => elements.extend(self.task_box(
                    bullet_x + bullet_radius,
                    bullet_y,
                    bullet_radius,
                    checked,
                )),
            }

            let (item_elements, item_height) = self.paint_text_lines(
                &lines,
                &item_ctx,
                self.style.base_font_size,
                &self.scoped_class("text"),
                "normal",
                false,
            )?;
            elements.extend(item_elements);

            let (child_elements, child_height) =
                self.render_item_children(&item_ctx, item_height, &item.children)?;
            elements.extend(child_elements);

            current_y += item_height + child_height + self.style.list_item_spacing;
        }

        if !ul.items.is_empty() {
            current_y -= self.style.list_item_spacing;
        }

        Ok((elements, current_y))
    }

    /// Render an ordered list.
    fn render_ordered_list(
        &self,
        ol: &OrderedList,
        ctx: &RenderContext,
    ) -> Result<(Vec<Element>, f64), String> {
        let mut elements: Vec<Element> = Vec::new();
        let mut current_y = 0.0;

        let bullet_indent = self.style.list_indent;

        for (idx, item) in ol.items.iter().enumerate() {
            let number = list_number(&ol.start, idx)?;

            let number_text = format!("{number}.");
            let number_x = ctx.x + bullet_indent - 8.0;
            let item_ctx = ctx.with_indent(bullet_indent).with_offset(current_y);
            let (lines, drop) = self.item_lines(item, item_ctx.width)?;
            // The same expression render_text_block uses for the item's own
            // first baseline, so a marker and the words it labels sit on one
            // line by construction rather than by two formulas agreeing.
            let number_y = ctx.y
                + current_y
                + self.baseline_offset(self.style.base_font_size, self.style.line_height)
                + drop;

            let number_class = self.scoped_class("text");
            elements.push(text_el(
                vec![
                    ("x", g(number_x)),
                    ("y", g(number_y)),
                    ("class", t(number_class)),
                    ("font-size", g(self.style.base_font_size)),
                    ("text-anchor", t("end".to_string())),
                ],
                vec![quoted(number_text)],
            ));

            let (item_elements, item_height) = self.paint_text_lines(
                &lines,
                &item_ctx,
                self.style.base_font_size,
                &self.scoped_class("text"),
                "normal",
                false,
            )?;
            elements.extend(item_elements);

            let (child_elements, child_height) =
                self.render_item_children(&item_ctx, item_height, &item.children)?;
            elements.extend(child_elements);

            current_y += item_height + child_height + self.style.list_item_spacing;
        }

        if !ol.items.is_empty() {
            current_y -= self.style.list_item_spacing;
        }

        Ok((elements, current_y))
    }

    /// How far below a line box's top edge that line's baseline sits.
    fn baseline_offset(&self, font_size: f64, line_height_multiplier: f64) -> f64 {
        let ascent = self.ascent_em * font_size;
        let descent = self.descent_em * font_size;
        let half_leading = (font_size * line_height_multiplier - ascent - descent) / 2.0;
        half_leading + ascent
    }

    /// `line_window` restricts output to `(start, count)` of the wrapped
    /// lines, drawn at the top of the box rather than at their original
    /// offsets — `count: None` means "to the end". Wrapping itself is
    /// unaffected: the same break positions are chosen either way, so a
    /// windowed render is a slice of the whole, never a reflow.
    #[allow(clippy::too_many_arguments)]
    fn render_text_block(
        &self,
        spans: &[Span],
        ctx: &RenderContext,
        font_size: f64,
        css_class: &str,
        font_weight: &str,
        line_height_multiplier: Option<f64>,
        line_window: Option<(usize, Option<usize>)>,
        is_heading: bool,
    ) -> Result<(Vec<Element>, f64), String> {
        if spans.is_empty() {
            return Ok((Vec::new(), 0.0));
        }
        let multiplier = line_height_multiplier.unwrap_or(self.style.line_height);
        let mut lines =
            self.text_lines(spans, ctx.width, font_size, font_weight, multiplier, is_heading)?;
        if let Some((start, count)) = line_window {
            lines = lines
                .iter()
                .skip(start)
                .take(count.unwrap_or(usize::MAX))
                .cloned()
                .collect();
        }
        self.paint_text_lines(&lines, ctx, font_size, css_class, font_weight, is_heading)
    }

    /// Prose lines — paragraphs, headings, list
    /// items — at `width`, each inline image sized for it.
    fn text_lines(
        &self,
        spans: &[Span],
        width: f64,
        font_size: f64,
        font_weight: &str,
        line_height_multiplier: f64,
        is_heading: bool,
    ) -> Result<Vec<Line>, String> {
        let runs = self.build_text_runs(spans, width)?;
        let text_ascent = self.baseline_offset(font_size, line_height_multiplier);
        self.layout_lines(&runs, width, font_size, text_ascent, font_size * line_height_multiplier, Some(font_weight), is_heading)
    }

    /// The one line layout prose and table cells read: `runs` wrapped at
    /// `max_width`, each line `line_height` tall with its baseline `text_ascent` below its top, unless
    /// an inline image on it is taller than `text_ascent`: the image's bottom sits on the baseline, so
    /// the box grows upward by the difference.
    #[allow(clippy::too_many_arguments)]
    fn layout_lines(
        &self,
        runs: &[TextRun],
        max_width: f64,
        font_size: f64,
        text_ascent: f64,
        line_height: f64,
        font_weight: Option<&str>,
        is_heading: bool,
    ) -> Result<Vec<Line>, String> {
        let wrapped = self.wrap_runs(runs, max_width, font_size, font_weight, is_heading)?;
        Ok(wrapped
            .into_iter()
            .map(|runs| {
                let ascent = runs
                    .iter()
                    .filter_map(|run| run.image.as_ref().map(|image| image.height))
                    .fold(text_ascent, f64::max);
                Line {
                    runs,
                    ascent,
                    height: line_height + (ascent - text_ascent),
                }
            })
            .collect())
    }

    /// Paint `lines` downward from the block's top at its text alignment; return
    /// the height taken.
    fn paint_text_lines(
        &self,
        lines: &[Line],
        ctx: &RenderContext,
        font_size: f64,
        css_class: &str,
        font_weight: &str,
        is_heading: bool,
    ) -> Result<(Vec<Element>, f64), String> {
        let anchor = self.style.get_text_anchor();
        let anchor_x = match self.style.text_align {
            crate::style::TextAlign::Center => ctx.x + ctx.width / 2.0,
            crate::style::TextAlign::Right => ctx.x + ctx.width,
            crate::style::TextAlign::Left => ctx.x,
        };
        let text_attrs = vec![
            ("font-size", g(font_size)),
            ("class", t(css_class.to_string())),
        ];
        let mut elements: Vec<Element> = Vec::new();
        let height = self.emit_lines(&mut elements, lines, anchor_x, anchor, ctx.y, font_size, Some(font_weight), is_heading, &text_attrs)?;
        Ok((elements, height))
    }

    /// Paint `lines` downward from `top`; return the height they took.
    #[allow(clippy::too_many_arguments)]
    fn emit_lines(
        &self,
        elements: &mut Vec<Element>,
        lines: &[Line],
        anchor_x: f64,
        anchor: &str,
        top: f64,
        font_size: f64,
        font_weight: Option<&str>,
        is_heading: bool,
        text_attrs: &[(&'static str, AttrValue)],
    ) -> Result<f64, String> {
        let mut line_top = top;
        for line in lines {
            self.emit_line(elements, &line.runs, anchor_x, anchor, line_top + line.ascent, font_size, font_weight, is_heading, text_attrs)?;
            line_top += line.height;
        }
        Ok(py_fsum(&lines.iter().map(|line| line.height).collect::<Vec<_>>()))
    }

    /// One line's code chips, then its text on
    /// `baseline` at `anchor_x`. SVG has no `<image>` inside `<text>`, so a
    /// line holding an image walks left to right, emitting one start-anchored
    /// `<text>` per stretch of text runs and an `<image>` per image run,
    /// bottom-aligned to the baseline.
    #[allow(clippy::too_many_arguments)]
    fn emit_line(
        &self,
        elements: &mut Vec<Element>,
        runs: &[TextRun],
        anchor_x: f64,
        anchor: &str,
        baseline: f64,
        font_size: f64,
        font_weight: Option<&str>,
        is_heading: bool,
        text_attrs: &[(&'static str, AttrValue)],
    ) -> Result<(), String> {
        let mut widths: Vec<f64> = Vec::with_capacity(runs.len());
        for run in runs {
            widths.push(match &run.image {
                Some(image) => image.width,
                None if run.text.is_empty() => 0.0,
                None => {
                    let display_text = if run.is_code && !self.style.code_font_case.is_empty() {
                        apply_case(&run.text, &self.style.code_font_case)
                    } else {
                        run.text.clone()
                    };
                    self.measure_text(
                        &display_text,
                        font_size,
                        run.is_bold,
                        run.is_italic,
                        run.is_code,
                        font_weight,
                        is_heading,
                    )? + 2.0 * self.chip_inset(run)
                }
            });
        }
        let line_width = py_sum(runs.iter().zip(&widths).map(|(run, &width)| match &run.image {
            Some(image) => image.width_addend(),
            None => PyNum::Float(width),
        }));
        let left = match anchor {
            "middle" => anchor_x - line_width / 2.0,
            "end" => anchor_x - line_width,
            _ => anchor_x,
        };
        self.max_content_width
            .set(self.max_content_width.get().max(left + line_width));

        self.emit_code_chips(elements, runs, &widths, left, baseline, font_size);

        if runs.iter().all(|run| run.image.is_none()) {
            // A trailing chip's right padding has no text after it to carry a
            // `dx`, so an end or middle anchor is pulled in by it instead.
            let trailing = runs
                .iter()
                .rev()
                .find(|run| !run.text.is_empty())
                .map_or(0.0, |run| self.chip_inset(run));
            let text_x = match anchor {
                "end" => anchor_x - trailing,
                "middle" => anchor_x - trailing / 2.0,
                _ => anchor_x,
            };
            elements.push(self.line_text(
                text_x,
                baseline,
                text_attrs,
                anchor,
                runs,
                font_size,
                font_weight,
            ));
            return Ok(());
        }

        let mut segment: Vec<TextRun> = Vec::new();
        let mut segment_x = left;
        let mut run_x = left;
        let flush = |segment: &mut Vec<TextRun>, segment_x: f64, elements: &mut Vec<Element>| {
            if !segment.is_empty() {
                elements.push(self.line_text(
                    segment_x,
                    baseline,
                    text_attrs,
                    "start",
                    segment,
                    font_size,
                    font_weight,
                ));
                segment.clear();
            }
        };
        for (run, width) in runs.iter().zip(&widths) {
            if let Some(image) = &run.image {
                flush(&mut segment, segment_x, elements);
                if let Some(card) = &image.card {
                    elements.push(self.paint_card(run_x, baseline - image.height, card)?);
                    run_x += width;
                    continue;
                }
                elements.extend(self.image_elements(
                    run_x,
                    baseline - image.height,
                    image.width,
                    image.height,
                    &image.url,
                    &image.alt,
                ));
            } else if segment.is_empty() {
                let (stripped, x) = self.strip_segment_leading_space(
                    run,
                    run_x,
                    font_size,
                    font_weight,
                    is_heading,
                )?;
                segment_x = x;
                segment.push(stripped);
            } else {
                segment.push(run.clone());
            }
            run_x += width;
        }
        flush(&mut segment, segment_x, elements);
        Ok(())
    }

    /// One `<text>` of `runs` at (`x`, `baseline`), after the block's shared attributes.
    #[allow(clippy::too_many_arguments)]
    fn line_text(
        &self,
        x: f64,
        baseline: f64,
        text_attrs: &[(&'static str, AttrValue)],
        anchor: &str,
        runs: &[TextRun],
        font_size: f64,
        font_weight: Option<&str>,
    ) -> Element {
        let mut attrs = vec![("x", g(x)), ("y", g(baseline))];
        attrs.extend(text_attrs.iter().cloned());
        attrs.push(("text-anchor", t(anchor.to_string())));
        text_el(attrs, self.tspan_content(runs, font_size, font_weight))
    }

    /// Background boxes behind a line's chip
    /// runs, before its text. The chip spans cap height above the baseline to
    /// the descender below, plus padding.
    fn emit_code_chips(
        &self,
        elements: &mut Vec<Element>,
        runs: &[TextRun],
        widths: &[f64],
        left: f64,
        baseline: f64,
        font_size: f64,
    ) {
        let chip_padding = self.style.inline_code_padding;
        let chip_radius = self.style.inline_code_border_radius;
        let code_font_size = self.inline_code_size(font_size);
        let chip_height =
            (CHIP_CAP_HEIGHT_RATIO + CHIP_DESCENDER_RATIO) * code_font_size + 2.0 * chip_padding;
        let mut run_x = left;
        for (run, rw) in runs.iter().zip(widths) {
            if run.chip && !run.text.is_empty() {
                let mut attrs = vec![
                    ("x", g(run_x)),
                    (
                        "y",
                        g(baseline - CHIP_CAP_HEIGHT_RATIO * code_font_size - chip_padding),
                    ),
                    ("width", g(*rw)),
                    ("height", g(chip_height)),
                    ("fill", t(self.style.code_background.clone())),
                ];
                if chip_radius != 0.0 {
                    attrs.push(("rx", g(chip_radius)));
                }
                elements.push(el("rect", attrs, vec![]));
            }
            run_x += rw;
        }
    }

    /// A text segment opening
    /// after an inline image (or opening its line) can carry the wrap's
    /// separator as a leading space. SVG collapses a `<text>`'s leading
    /// whitespace on screen but layout measured it, so it is stripped and
    /// the segment starts one space-width later.
    fn strip_segment_leading_space(
        &self,
        run: &TextRun,
        segment_x: f64,
        font_size: f64,
        font_weight: Option<&str>,
        is_heading: bool,
    ) -> Result<(TextRun, f64), String> {
        let stripped = run.text.trim_start_matches(' ');
        if stripped.len() == run.text.len() {
            return Ok((run.clone(), segment_x));
        }
        let leading_ws = &run.text[..run.text.len() - stripped.len()];
        let ws_width = self.measure_text(
            leading_ws,
            font_size,
            run.is_bold,
            run.is_italic,
            run.is_code,
            font_weight,
            is_heading,
        )?;
        Ok((run.with_text(stripped), segment_x + ws_width))
    }

    /// A stretch of text runs as
    /// `<tspan>`/`<a>` inner nodes. A chip's padding is reserved in the line
    /// by a `dx` on its text and on the text after it.
    fn tspan_content(&self, runs: &[TextRun], font_size: f64, font_weight: Option<&str>) -> Vec<Child> {
        let mut tspan_parts: Vec<Child> = Vec::new();
        let mut shift = 0.0;
        for run in runs {
            if run.text.is_empty() {
                continue;
            }
            let inset = self.chip_inset(run);
            shift += inset;
            let dx = shift;
            shift = inset;
            // Case transform runs on raw text, before escaping, so entities survive.
            let raw_text = if run.is_code && !self.style.code_font_case.is_empty() {
                apply_case(&run.text, &self.style.code_font_case)
            } else {
                run.text.clone()
            };
            let text = quoted(collapse_spaces(&raw_text));

            let mut style_parts: Vec<String> = Vec::new();
            if run.is_bold {
                style_parts.push(format!("font-weight: {}", self.style.bold_font_weight));
            } else if let Some(weight) = font_weight.filter(|weight| *weight != "normal") {
                style_parts.push(format!("font-weight: {weight}"));
            }
            if run.is_italic {
                style_parts.push("font-style: italic".to_string());
            }
            if run.is_code {
                style_parts.extend(self.code_inline_style_parts(font_size));
            }
            let underlined = run.is_link && self.style.link_underline;
            if run.is_link {
                style_parts.push(format!("fill: {}", self.style.link_color));
                // A struck link keeps its underline: the shorthand carries both lines.
                style_parts.extend(self.link_text_decoration_style().into_iter().map(|part| match part {
                    "text-decoration: underline" if run.is_strike => "text-decoration: underline line-through".to_string(),
                    part => part.to_string(),
                }));
            }
            if run.is_strike && !underlined {
                style_parts.push("text-decoration: line-through".to_string());
            }

            let mut style_attr: Vec<(&'static str, AttrValue)> = Vec::new();
            if dx != 0.0 {
                style_attr.push(("dx", g(dx)));
            }
            if !style_parts.is_empty() {
                style_attr.push(("style", t(style_parts.join("; "))));
            }

            match &run.url {
                Some(url) if run.is_link => {
                    let tspan = el("tspan", style_attr, vec![text]);
                    tspan_parts.push(Child::Element(el(
                        "a",
                        vec![("href", t(collapse_spaces(&safe_href(url))))],
                        vec![Child::Element(tspan)],
                    )));
                }
                _ if !style_attr.is_empty() => {
                    tspan_parts.push(Child::Element(el("tspan", style_attr, vec![text])));
                }
                _ => tspan_parts.push(text),
            }
        }
        tspan_parts
    }

    /// Spans to runs, each inline image sized
    /// for `max_width`.
    fn build_text_runs(&self, spans: &[Span], max_width: f64) -> Result<Vec<TextRun>, String> {
        let sized = |span: &Span| span.width.is_some() || span.height.is_some();
        let unsized_gallery = is_gallery(spans) && !spans.iter().any(sized);
        let fills_rows = max_width > 0.0 && unsized_gallery;
        let mut gallery = if fills_rows { self.gallery_images(spans, max_width)?.into_iter() } else { Vec::new().into_iter() };
        spans
            .iter()
            // A gallery's cards carry their own gaps, so the spaces typed between them are dropped.
            .filter(|span| !fills_rows || span.card.is_some())
            .map(|span| {
                let image = if let Some(card) = span.card.as_ref().and_then(|_| gallery.next()) {
                    Some(card)
                } else if span.span_type == SpanType::Image {
                    let mut image = self.inline_image(span, max_width)?;
                    // Measured on one line, a gallery asks for the gaps its columns take.
                    if unsized_gallery {
                        image.width += GALLERY_COLUMN_GAP - CARD_GUTTER;
                    }
                    Some(image)
                } else {
                    None
                };
                Ok(TextRun {
                    text: span.text.clone(),
                    is_bold: span.bold
                        || matches!(span.span_type, SpanType::Bold | SpanType::BoldItalic),
                    is_italic: span.italic
                        || matches!(span.span_type, SpanType::Italic | SpanType::BoldItalic),
                    is_code: span.span_type == SpanType::Code || span.code,
                    chip: span.span_type == SpanType::Code || span.code,
                    is_link: span.span_type == SpanType::Link,
                    is_strike: span.strike,
                    url: if span.span_type == SpanType::Link {
                        span.url.clone()
                    } else {
                        None
                    },
                    image,
                })
            })
            .collect()
    }

    /// A gallery's cards in equal columns that fill `max_width`, as many as fit [`CARD_WIDTH`]. A card carries the gap to
    /// the next column and to the next row; the last of a row or column carries none.
    fn gallery_images(&self, spans: &[Span], max_width: f64) -> Result<Vec<InlineImage>, String> {
        let cards: Vec<(&Span, &Card)> = spans.iter().filter_map(|span| Some((span, span.card.as_ref()?))).collect();
        let columns = ((max_width + GALLERY_COLUMN_GAP) / (CARD_WIDTH + GALLERY_COLUMN_GAP)).floor().max(1.0);
        // A hair under its share, so rounding never wraps the last card of a row.
        let width = ((max_width - (columns - 1.0) * GALLERY_COLUMN_GAP) / columns - 0.01).min(max_width);
        let columns = columns as usize;
        let last_row = (cards.len() - 1) / columns;
        cards
            .into_iter()
            .enumerate()
            .map(|(index, (span, card))| {
                let laid = self.card_box(card, &span.text, Some(width), None, max_width)?;
                Ok(InlineImage {
                    url: span.url.clone().held("Span::new requires an image url"),
                    alt: span.text.clone(),
                    width: laid.width + if index % columns == columns - 1 { 0.0 } else { GALLERY_COLUMN_GAP },
                    height: laid.height() + if index / columns == last_row { 0.0 } else { GALLERY_ROW_GAP },
                    width_is_int: false,
                    card: Some(laid),
                })
            })
            .collect()
    }

    /// The on-page box of an inline
    /// image. Width is the authored `{width=}`, else the authored `{height=}`
    /// times the decoded (else fallback) aspect ratio, else the decoded width,
    /// else `style.image_width`, else `available_width` — an inline image
    /// keeps its natural size rather than stretching to the column. Height is
    /// the authored `{height=}`, else width over the decoded aspect ratio, else
    /// `style.image_height`, else width over the fallback ratio. A box wider
    /// than a positive `available_width` scales down to it, aspect preserved.
    fn inline_image(&self, span: &Span, available_width: f64) -> Result<InlineImage, String> {
        let url = span.url.as_deref().held("Span::new requires an image url");
        if let Some(card) = &span.card {
            let laid = self.card_box(card, &span.text, span.width, span.height, available_width)?;
            let width = laid.width + CARD_GUTTER;
            return Ok(InlineImage {
                url: url.to_string(),
                alt: span.text.clone(),
                width: if available_width > 0.0 { width.min(available_width) } else { width },
                height: laid.height() + CARD_ROW_GUTTER,
                width_is_int: false,
                card: Some(laid),
            });
        }
        let actual_size = self.get_image_size(url)?;
        let mut width_is_int = false;
        let mut img_width = match (span.width, span.height, actual_size, self.style.image_width) {
            (Some(width), ..) => width,
            (None, Some(height), Some(size), _) => height * size.aspect_ratio(),
            (None, Some(height), None, _) => height * self.fallback_aspect_ratio()?,
            (None, None, Some(size), _) => {
                width_is_int = true;
                size.width
            }
            (None, None, None, Some(width)) => width,
            (None, None, None, None) => available_width,
        };
        let mut img_height = match (span.height, actual_size, self.style.image_height) {
            (Some(height), ..) => height,
            (None, Some(size), _) => img_width / size.aspect_ratio(),
            (None, None, Some(height)) => height,
            (None, None, None) => img_width / self.fallback_aspect_ratio()?,
        };
        if img_width > available_width && available_width > 0.0 {
            let scale = available_width / img_width;
            img_width *= scale;
            img_height *= scale;
            width_is_int = false;
        }
        Ok(InlineImage {
            url: url.to_string(),
            alt: span.text.clone(),
            width: img_width,
            height: img_height,
            width_is_int,
            card: None,
        })
    }

    /// Break runs into measured pieces, each
    /// carrying the separator before it. Shared by wrapping and
    /// `max_content_width`, so the width a line is asked for is the width it
    /// is laid out at.
    fn run_pieces(
        &self,
        runs: &[TextRun],
        max_width: f64,
        font_size: f64,
        font_weight: Option<&str>,
        is_heading: bool,
    ) -> Result<Vec<WrapPiece<usize>>, String> {
        // `meta` carries the originating run's index.
        let mut pieces: Vec<WrapPiece<usize>> = Vec::new();
        let mut separator = String::new();
        let separator_width = |pieces: &[WrapPiece<usize>], separator: &str, run: &TextRun| {
            let Some(previous) = pieces.last() else {
                return Ok(0.0);
            };
            if separator.is_empty() {
                return Ok(0.0);
            }
            let painted = separator_run(at(runs, previous.meta.held("a wrap piece from run_pieces carries its run index")), run, separator);
            self.measure_text(
                &painted.text,
                font_size,
                painted.is_bold,
                painted.is_italic,
                painted.is_code,
                font_weight,
                is_heading,
            )
        };

        for (run_index, run) in runs.iter().enumerate() {
            let measure = |text: &str| -> Result<f64, String> {
                self.measure_text(
                    text,
                    font_size,
                    run.is_bold,
                    run.is_italic,
                    run.is_code,
                    font_weight,
                    is_heading,
                )
            };

            // An inline image is one unbreakable box in the line, like a long word.
            if let Some(image) = &run.image {
                let separator_width = separator_width(&pieces, &separator, run)?;
                // Two cards break between them with no space typed.
                let after_card = image.card.is_some()
                    && pieces.last().and_then(|piece| piece.meta).is_some_and(|before| at(runs, before).image.as_ref().is_some_and(|image| image.card.is_some()));
                pieces.push(WrapPiece {
                    text: run.text.clone(),
                    width: image.width,
                    separator: separator.clone(),
                    separator_width,
                    meta: Some(run_index),
                    glued: separator.is_empty() && !pieces.is_empty() && !after_card,
                });
                separator.clear();
                continue;
            }

            let inset = self.chip_inset(run);
            if run.is_code
                && !run.text.chars().all(is_py_space)
                && measure(&run.text)? + 2.0 * inset <= max_width
            {
                let width = measure(&run.text)? + 2.0 * inset;
                let separator_width = separator_width(&pieces, &separator, run)?;
                pieces.push(WrapPiece {
                    text: run.text.clone(),
                    width,
                    separator: separator.clone(),
                    separator_width,
                    meta: Some(run_index),
                    // A piece with no separator abuts the previous one.
                    glued: separator.is_empty() && !pieces.is_empty(),
                });
                separator.clear();
                continue;
            }

            // Each piece of a split chip reserves its own padding: whichever
            // pieces share a line, that line's chip never overflows it.
            for token in split_whitespace_tokens(&run.text) {
                if token.chars().all(is_py_space) {
                    separator = " ".to_string();
                    continue;
                }
                let separator_width = separator_width(&pieces, &separator, run)?;
                // A measurement failure (no mono font configured for an
                // `is_code` run) is text-independent — it fails identically
                // for the whole token and every substring of it — so
                // checking it once here, rather than swallowing it to 0.0
                // inside the closure `split_token_precise` calls
                // per-substring, surfaces the same `Err` `?` would.
                measure(token)?;
                let measure_ref =
                    |t: &str| measure(t).held("checked above: measure(token) already succeeded");
                for (chunk_index, chunk) in split_token_precise(token, max_width - 2.0 * inset, &measure_ref)
                    .iter()
                    .enumerate()
                {
                    pieces.push(WrapPiece {
                        text: chunk.clone(),
                        width: measure(chunk)? + 2.0 * inset,
                        separator: if chunk_index == 0 {
                            separator.clone()
                        } else {
                            String::new()
                        },
                        separator_width: if chunk_index == 0 {
                            separator_width
                        } else {
                            0.0
                        },
                        meta: Some(run_index),
                        // 3052: only the first chunk can abut.
                        glued: chunk_index == 0 && separator.is_empty() && !pieces.is_empty(),
                    });
                    separator.clear();
                }
            }
        }
        Ok(pieces)
    }

    fn wrap_runs(
        &self,
        runs: &[TextRun],
        max_width: f64,
        font_size: f64,
        font_weight: Option<&str>,
        is_heading: bool,
    ) -> Result<Vec<Vec<TextRun>>, String> {
        if runs.is_empty() {
            return Ok(Vec::new());
        }

        let pieces = self.run_pieces(runs, max_width, font_size, font_weight, is_heading)?;
        // A card alone on the last row of a gallery is no runt: moving another down to it would leave the gap in an earlier row.
        let ends_in_card = pieces.last().is_some_and(|piece| {
            at(runs, piece.meta.held("a wrap piece from run_pieces carries its run index")).image.as_ref().is_some_and(|image| image.card.is_some())
        });
        let wrapped = wrap_measured_pieces(&pieces, max_width, self.style.avoid_runts && !ends_in_card);

        let mut lines: Vec<Vec<TextRun>> = Vec::new();
        for line in wrapped {
            let mut line_runs: Vec<TextRun> = Vec::new();
            for (index, piece) in line.iter().enumerate() {
                let run = at(runs, piece.meta.held("a wrap piece from run_pieces carries its run index"));
                let text = if index > 0 && !piece.separator.is_empty() {
                    let previous_run = at(runs, at(&line, index - 1).meta.held("a wrap piece from run_pieces carries its run index"));
                    if previous_run.same_style(run) {
                        format!("{}{}", piece.separator, piece.text)
                    } else {
                        let separator_run = separator_run(previous_run, run, &piece.separator);
                        if let Some(last) = line_runs.last_mut() {
                            if last.same_style(&separator_run) {
                                *last = last.append(&piece.separator);
                            } else {
                                line_runs.push(separator_run);
                            }
                        } else {
                            line_runs.push(separator_run);
                        }
                        piece.text.clone()
                    }
                } else {
                    piece.text.clone()
                };
                if let Some(last) = line_runs.last_mut() {
                    if last.same_style(run) {
                        *last = last.append(&text);
                        continue;
                    }
                }
                line_runs.push(run.with_text(text));
            }
            if !line_runs.is_empty() {
                lines.push(line_runs);
            }
        }
        Ok(lines)
    }
}

/// Splits on runs of whitespace, keeping the whitespace runs as their own
/// tokens — mirrors Python's `re.findall(r"\S+|\s+", text)`.
fn split_whitespace_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut in_space = None;
    for (i, ch) in text.char_indices() {
        let is_space = is_py_space(ch);
        match in_space {
            None => in_space = Some(is_space),
            Some(prev) if prev != is_space => {
                tokens.push(&text[start..i]);
                start = i;
                in_space = Some(is_space);
            }
            _ => {}
        }
    }
    if start < bytes.len() {
        tokens.push(&text[start..]);
    }
    tokens
}

fn safe_href(url: &str) -> String {
    if url.starts_with('/')
        || url.starts_with('#')
        || url.starts_with('.')
        || url.starts_with('?')
        || !url.contains(':')
    {
        return url.to_string();
    }
    let scheme = url.split(':').next().held("split yields at least one piece").to_lowercase();
    if matches!(scheme.as_str(), "http" | "https" | "mailto") {
        url.to_string()
    } else {
        "#".to_string()
    }
}

/// Render Markdown text to nodes: the main convenience entry point. The
/// result's `height` is the extent; there is no separate measuring pass.
pub fn render(
    markdown: &str,
    width: f64,
    padding: f64,
    style: Style,
    book: &FontBook,
) -> Result<RenderResult, String> {
    let blocks = parse_markdown(markdown);
    let renderer = SVGRenderer::new(style, book)?;
    renderer.render_content(&blocks, width, padding)
}

#[cfg(test)]
mod tests {
    include!("renderer_tests.rs");
}
