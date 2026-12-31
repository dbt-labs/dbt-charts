//! A board's own title and text, measured and drawn through `mdsvg` with the theme's markdown style
//! (`markdown_style.rs`): `title_renderer`/`title_blocks`/`render_title` and `render_prose_svg` for
//! a text flowed across its card grid (`flow`, `measure_offset`, `column_divider`;
//! the measure and flow are [`super::prose_flow`], the board's plan [`super::prose_plan`]) with
//! `column_packer`'s `choose_grid`, `grid_span` and `span_boxes`.
//!
//! A board's title and text arrive filled (the engine fills every drawn board's words first, and the
//! filled words are literal). The title's and the text's letter cases
//! apply to their words as `title_blocks`, `prose_blocks` and `style_prose_headings` apply them.
//!
//! [`title`] is a board's title through `mdsvg`, its heading and any blocks below it, filled with the theme's title ink, with its
//! measured height, the text's line box, its first baseline and its one-line width. [`text`] is a text
//! at the columns its plan gives it, aligned in its spans. [`content_box`] is `compute_board_content_box`,
//! with the band's height, the inline band's in place of the title's and the controls'.

use board_model::ids::BoardId;
use bind::links::LinkContext;
use board_model::board::{BoardBody, HtmlPolicy};
use board_model::primitives::DividerStyle;
use board_model::style::board::TextAlign;
use board_model::style::font::LetterCase;
use board_model::style::style::Style;
use d3rs::invariant::broken;
use d3rs::py_float::py_fsum;
use diagnostic::{diag, Diagnostic};
use mdsvg::renderer::{BlockMetrics, SVGRenderer};
use measure::shaped::FontBook;
pub use mdparse::anchor::HeadingIds;
use mdparse::types::{is_board_path, is_folder_path, is_project_image, AnyBlock, Card, Document, Heading, SpanType};
use regex::Regex;
use scene::{Attrs, Chars, Child, Element, Escape, Node, Role};
use std::sync::LazyLock;

use crate::board::prose_flow::{columns_of, is_wide, measured, Columns, Stretch, Text};
use crate::board::prose_plan::Plan;
use crate::board::width::IntrinsicWidth;
use crate::geom::px;

use crate::markdown_style::{
    case_blocks, case_words, char_ratio, compact_style, mdsvg_error, readable_measure, rewrite_images,
    title_overrides, Overrides, Picture,
};

/// `column_packer.MIN_CHARS`: a span narrower than this is not a readable column.
const MIN_CHARS: f64 = 45.0;

/// A root title as drawn: its `<svg>`, the height it reserves and the text's own span inside it.
#[derive(Debug, Clone)]
pub struct TitleBlock {
    pub svg: Node,
    /// The markdown rules `svg` prints.
    pub rules: Vec<String>,
    pub height: f64,
    /// `title_line_box`: `(top, height)` of the heading's text inside its block.
    pub line_box: (f64, f64),
    /// `title_baseline_offset`: how far below the block's top its first baseline sits.
    pub baseline: f64,
    /// How far below the block's top the middle of its first line sits.
    pub first_line_middle: f64,
    /// `title_max_content_width`: the width the title needs to draw on one line.
    pub one_line_width: f64,
    /// What resolving its images reported, to the render's report (`rewrite_board_markdown_images`' `error_collector`).
    pub diagnostics: Vec<Diagnostic>,
}

/// A text band as drawn: the nodes that sit inside its authoring block and the height they reserve.
#[derive(Debug, Clone)]
pub struct TextBlock {
    pub nodes: Vec<Node>,
    pub height: f64,
    /// What resolving its images reported (see [`TitleBlock::diagnostics`]).
    pub diagnostics: Vec<Diagnostic>,
}

/// Where a board's text sits: the width it wraps in and the plan of the run of prose it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    /// `prose_width`: the content width less the card padding on both sides.
    pub width: f64,
    pub plan: Plan,
}

/// A drawn text and what it is painted in: kept for the one an author is editing.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The board or tab pane whose text it is.
    pub board: BoardId,
    /// The words drawn, its templates filled.
    pub words: String,
    pub style: Style,
    pub slot: Slot,
    pub trusted_raw: bool,
}

/// `prose_slot_widths`: the width a board's text wraps in, the content width less the card padding on
/// both sides.
pub fn slot_width(content_width: f64, card_padding: f64) -> f64 {
    (content_width - 2.0 * card_padding).max(1.0)
}

/// The width a board's stacked title wraps in (`title_text_width or layout_content_width`): the content
/// width less the card padding on both sides, or the whole content width once the padding leaves none.
pub fn title_width(content_width: f64, card_padding: f64) -> f64 {
    let inner = (content_width - 2.0 * card_padding).max(0.0);
    if inner > 0.0 { inner } else { content_width }
}

/// A board's text with the style and fonts it is measured in.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub style: &'a Style,
    pub text: &'a str,
    pub book: &'a FontBook,
    pub pictures: Pictures<'a>,
    /// Whether the board draws its raw HTML blocks (`trusts_raw_html`).
    pub trusted_raw: bool,
}

/// `board.html_policy == "trusted_raw"`, which every board's text renderer is built from (`boards.py`'s `allow_raw_html`).
pub fn trusts_raw_html(body: &BoardBody) -> bool {
    body.html_policy == HtmlPolicy::TrustedRaw
}

/// Whether `text` writes Jinja, which layout reads only once it is filled.
pub fn has_template_syntax(text: &str) -> bool {
    ["{{", "{%", "{#"].iter().any(|syntax| text.contains(syntax))
}

/// The project images a board's text writes, as the host read them (`RunResult::images`, `RunResult::image_failures`):
/// `image_assets.resolve_image_ref` reads files, which the engine does not.
#[derive(Debug, Clone, Copy)]
pub struct Pictures<'a> {
    pub uris: &'a std::collections::BTreeMap<String, String>,
    pub failures: &'a std::collections::BTreeMap<String, String>,
    /// The filled words of each title or text whose template builds a project image path, to the first
    /// such path ([`templated_image`]): that title or text draws as the image's error alone.
    pub templated: &'a std::collections::BTreeMap<String, String>,
    /// Where the host serves boards, which a [`Card`] links to.
    pub links: Option<&'a LinkContext>,
    /// Whether the words are a template's own, read for sizing before its data arrives: an image path in them may be cut
    /// short, so one the host did not read is passed over.
    pub unfilled: bool,
}

/// Why a project image a template builds is not embedded.
const TEMPLATED_IMAGE: &str = "a project image path must be written out, not built by a template; to switch images, put {% if %} around whole images";

/// `image_assets._unresolved`: the error for an image that cannot be embedded; a `data:` reference is named by its header and
/// size, since echoing the payload turns a one-line error into pages of base64.
fn unresolved(url: &str, reason: &str) -> Diagnostic {
    let named = if url.to_lowercase().starts_with("data:") {
        let header = url.split_once(',').map_or(url, |(header, _)| header);
        format!("{header},\u{2026} ({} KB)", (url.chars().count() as f64 / 1024.0).round_ties_even().max(1.0))
    } else {
        url.to_string()
    };
    diag::err_image_ref_unresolved(named, reason)
}

/// Why a folder path draws no card.
const FOLDER_IMAGE: &str = "the path names a folder, and only a board has a card; write one board's path for each card";

/// The card an image destination stands for: a board path, or the full URL of a board this host serves, in any of its
/// projects. Its title is the alt text, else the board's own when the host's
/// picture carries it, else the board path's last segment read as words.
fn card(pictures: &Pictures, url: &str, alt: &str) -> Result<Option<Picture>, Diagnostic> {
    let (href, slug) = if is_board_path(url) {
        (pictures.links.map_or_else(|| url.to_string(), |links| links.resolve(url)), url)
    } else {
        match pictures.links.and_then(|links| links.hosted_slug(url)).filter(|slug| is_board_path(slug)) {
            Some(slug) => (url.to_string(), slug),
            None => return Ok(None),
        }
    };
    let untitled = alt.trim().is_empty();
    let title = if untitled { slug_words(slug)? } else { alt.to_string() };
    let thumbnail = pictures.links.and_then(|links| links.thumbnail(&href));
    Ok(Some(Picture::Card { card: Card { href, thumbnail, untitled }, title }))
}

/// `/ops/q1-hiring_plan.yml?team=x` as `Q1 hiring plan`.
fn slug_words(slug: &str) -> Result<String, Diagnostic> {
    let path = slug.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    display_text::slug_to_text(mdparse::types::board_stem(name).unwrap_or(name)).map_err(diag::err_internal)
}

/// `image_assets.resolve_image_ref` for one image destination: a board is its [`card`]; a remote one passes untouched
/// (nothing here fetches); an authored `data:` one must hold a measurable payload; a project one is the `data:` URI its host
/// read, or the reason it could not. The error is reported in `diagnostics` and degraded to the text that stands where the
/// image was (`rewrite_board_markdown_images`'s `report`).
fn resolve_image(pictures: &Pictures, url: &str, alt: &str, diagnostics: &mut Vec<Diagnostic>) -> Result<Picture, Diagnostic> {
    if let Some(card) = card(pictures, url, alt)? {
        return Ok(card);
    }
    let reason = if mdparse::types::is_local_image(url) {
        match (pictures.uris.get(url), pictures.failures.get(url)) {
            (Some(uri), _) => return Ok(Picture::Url(uri.clone())),
            _ if pictures.unfilled => return Ok(Picture::Url(url.to_string())),
            _ if is_folder_path(url) => FOLDER_IMAGE.to_string(),
            (None, Some(reason)) => reason.clone(),
            (None, None) => return Err(diag::err_internal(format!("the host neither read nor reported unreadable the board text image {url:?}"))),
        }
    } else if mdsvg::images::is_data_uri(url) {
        match mdsvg::images::data_uri_image_size(url) {
            Ok(_) => return Ok(Picture::Url(url.to_string())),
            Err(gap) if gap.starts_with("mdsvg-rs: ") => return Err(mdsvg_error(gap)),
            Err(message) => format!("malformed image data: {message}"),
        }
    } else {
        return Ok(Picture::Url(url.to_string()));
    };
    let error = unresolved(url, &reason);
    let message = error.message().map_err(|e| diag::err_internal(format!("{e:?}")))?;
    diagnostics.push(error);
    Ok(Picture::Text(display_text::language::tr("placard.image_error", None, &[("message", &message)]).map_err(diag::err_internal)?))
}

/// `file_refs.check_images_written_out`: the first project image the `rendered` words write that the `authored`
/// words did not write out (a path a template builds), or none.
pub fn templated_image(authored: &str, rendered: &str) -> Option<String> {
    if authored == rendered {
        return None;
    }
    let authored_blocks = mdparse::parse(authored);
    let written: std::collections::BTreeSet<&str> = mdparse::types::image_urls(&authored_blocks)
        .into_iter()
        .filter(|url| is_project_image(url) && !url.contains("{{") && !url.contains("{%"))
        .collect();
    let rendered_blocks = mdparse::parse(rendered);
    mdparse::types::image_urls(&rendered_blocks).into_iter().find(|url| is_project_image(url) && !written.contains(url)).map(str::to_string)
}

/// `rewrite_board_markdown_images`' degradation of words whose template builds a project image path: the whole
/// title or text is the image's error, reported.
fn degraded(pictures: &Pictures, words: &str) -> Result<Option<(Document, Diagnostic)>, Diagnostic> {
    let Some(url) = pictures.templated.get(words) else { return Ok(None) };
    let error = unresolved(url, TEMPLATED_IMAGE);
    let message = error.message().map_err(|e| diag::err_internal(format!("{e:?}")))?;
    let placard = display_text::language::tr("placard.image_error", None, &[("message", &message)]).map_err(diag::err_internal)?;
    Ok(Some((mdparse::parse(&placard), error)))
}

fn renderer<'a>(
    book: &'a FontBook,
    style: &Style,
    overrides: &Overrides,
) -> Result<SVGRenderer<'a>, Diagnostic> {
    let md_style = compact_style(style, overrides)?;
    Ok(SVGRenderer::new(md_style, book).map_err(mdsvg_error)?.with_dash_fit(|dashes, length| crate::dash::fit_pattern(dashes, length, false)))
}

/// The title as drawn (`title_blocks`: `# title` parsed, `case_blocks` over every
/// block), and its heading, the first block (`title_line_box`): a title whose text runs past one
/// line draws its later blocks below the heading as the markdown parses them. A title whose first
/// line parses to no heading (`# ` of an empty title is the paragraph `#`; `"\nOne"`) has none.
fn title_blocks(title: &str, case: &LetterCase, pictures: &Pictures) -> Result<(Document, Option<Heading>, Vec<Diagnostic>), Diagnostic> {
    if let Some((blocks, error)) = degraded(pictures, title)? {
        let heading = match blocks.first() {
            Some(AnyBlock::Heading(heading)) => Some(heading.clone()),
            _ => None,
        };
        return Ok((blocks, heading, vec![error]));
    }
    let mut blocks = mdparse::parse(&format!("# {title}"));
    case_blocks(&mut blocks, case)?;
    let mut diagnostics = Vec::new();
    rewrite_images(&mut blocks, &mut |url, alt| resolve_image(pictures, url, alt, &mut diagnostics))?;
    let heading = match blocks.first() {
        Some(AnyBlock::Heading(heading)) => Some(heading.clone()),
        _ => None,
    };
    Ok((blocks, heading, diagnostics))
}

/// A board's title or text as sizing reads it. One that reads query data is not resolved before the
/// render (`text_needs_render_data`), so sizing reads its template's literal words instead
/// (`template_literal_text`); a title that does asks for the readable line length whatever its words.
#[derive(Clone, Copy)]
pub enum Reading<'a> {
    Words(&'a str),
    Template(&'a str),
}

/// `WidthMeasurer.board_own_width` for the root's title and text: each needs
/// its widest unbreakable word and asks for its one-line width up to the readable line length
/// (`prose_measure`), inside the card padding on both sides. The title is measured in the title
/// renderer (`title_min_content_width`, `title_max_content_width`) and the text in the body's
/// (`prose_content_widths`), both over the blocks the paint pass draws. A title that reads query data
/// asks for the readable line length as both; a text that does keeps its literal words' floor.
pub fn own_width(style: &Style, title: Option<Reading<'_>>, kind: TitleKind, text: Option<Reading<'_>>, book: &FontBook, pictures: Pictures<'_>, trusted_raw: bool) -> Result<IntrinsicWidth, Diagnostic> {
    let body = compact_style(style, &Overrides::PROSE)?;
    let measure = readable_measure(char_ratio(book, &body)? * body.base_font_size, style.text.column.max_chars);
    let inset = 2.0 * style.frame.card_padding;
    let ask = |renderer: &SVGRenderer, blocks: &Document, reads_data: bool| -> Result<IntrinsicWidth, Diagnostic> {
        let floor = renderer.min_content_width(blocks).map_err(mdsvg_error)?;
        let one_line = if reads_data { measure } else { renderer.max_content_width(blocks).map_err(mdsvg_error)?.min(measure) };
        Ok(IntrinsicWidth { min: Some(floor), preferred: Some(one_line) }.inset(inset))
    };
    let mut width = IntrinsicWidth::NONE;
    match title {
        Some(Reading::Words(title)) => {
            let (blocks, _, renderer, _) = title_setup(style, title, book, kind, pictures)?;
            width = width.combine_max(ask(&renderer, &blocks, false)?);
        }
        Some(Reading::Template(_)) => width = width.combine_max(IntrinsicWidth { min: Some(measure), preferred: Some(measure) }.inset(inset)),
        None => {}
    }
    if let Some(Reading::Words(source) | Reading::Template(source)) = text {
        let reads_data = matches!(text, Some(Reading::Template(_)));
        let text = text_setup(style, source, book, Pictures { unfilled: reads_data, ..pictures }, trusted_raw)?;
        width = width.combine_max(ask(&text.renderer, &text.blocks, reads_data)?);
    }
    Ok(width)
}

/// What sizing, planning and painting a board's title all read it through (`title_blocks` and
/// `title_renderer`): its heading, and the renderer of the root title's typography.
fn title_setup<'a>(style: &Style, title: &str, book: &'a FontBook, kind: TitleKind, pictures: Pictures<'_>) -> Result<(Document, Option<Heading>, SVGRenderer<'a>, Vec<Diagnostic>), Diagnostic> {
    let overrides = title_overrides(style, kind.level, kind.root)?;
    let (blocks, heading, diagnostics) = title_blocks(title, &style.title.font.case, &pictures)?;
    let renderer = renderer(book, style, &overrides)?;
    Ok((blocks, heading, renderer, diagnostics))
}

/// What sizing, planning and painting a board's text all read it through (`prose_blocks`, the body
/// renderer and `text_setup`): the blocks with their small headings bolded, the body's renderer
/// and the card padding, character width and column limits the flow measures with.
pub fn text_setup<'a>(style: &Style, source: &str, book: &'a FontBook, pictures: Pictures<'_>, trusted_raw: bool) -> Result<Text<'a>, Diagnostic> {
    let md_style = compact_style(style, &Overrides::PROSE)?;
    let (mut blocks, mut diagnostics) = match degraded(&pictures, source)? {
        Some((blocks, error)) => (blocks, vec![error]),
        None => (mdparse::parse(source), Vec::new()),
    };
    rewrite_images(&mut blocks, &mut |url, alt| resolve_image(&pictures, url, alt, &mut diagnostics))?;
    case_blocks(&mut blocks, &style.text.font.case)?;
    style_prose_headings(&mut blocks, &style.title.font.case, |level| md_style.get_heading_size(level), md_style.base_font_size)?;
    let char_px = char_ratio(book, &md_style)? * md_style.base_font_size;
    let renderer = renderer(book, style, &Overrides::PROSE)?.with_allow_raw_html(trusted_raw);
    let column = &style.text.column;
    Ok(Text { blocks, renderer, pad: style.frame.card_padding, char_px, max_chars: column.max_chars, max_number: column.max_number, diagnostics })
}

/// The board's text when it has any: the authored `if board.text:` decides, which the
/// model settles (`drop_empty_prose` drops `text: ""`), so a text present here draws even when its
/// template filled to nothing.
pub fn board_text(body: &BoardBody) -> Option<&str> {
    body.text.as_ref().map(|text| text.as_str())
}

/// Which board's title: its semantic heading level (an authored `style.title.level`, else the count
/// of titled boards from the root down to it) and whether the root's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleKind {
    pub level: u32,
    pub root: bool,
}

impl TitleKind {
    /// A root title at level 1: an untitled ancestry and no authored level.
    pub const ROOT: Self = Self { level: 1, root: true };
}

/// `render_title` for a board's title at `width`, with its measured height and line box.
pub fn title(
    style: &Style,
    title: &str,
    book: &FontBook,
    width: f64,
    kind: TitleKind,
    pictures: Pictures<'_>,
) -> Result<TitleBlock, Diagnostic> {
    let (blocks, heading, renderer, diagnostics) = title_setup(style, title, book, kind, pictures)?;
    let rendered = renderer
        .render_content(&blocks, width, 0.0)
        .map_err(mdsvg_error)?;
    // `title_line_box`: a title that opens with no heading traces its whole block.
    let (line_box, first_line_middle) = match &heading {
        Some(heading) => (
            renderer.heading_text_box(heading, width).map_err(mdsvg_error)?,
            renderer.heading_first_line_middle(heading, width).map_err(mdsvg_error)?,
        ),
        None => ((0.0, rendered.height), rendered.height / 2.0),
    };
    let baseline = renderer
        .first_baseline(&blocks, width)
        .map_err(mdsvg_error)?;
    let one_line_width = renderer
        .max_content_width(&blocks)
        .map_err(mdsvg_error)?;
    Ok(TitleBlock {
        svg: paint_fill_svg(rendered.svg(), style.title.font.color.as_str()),
        rules: rendered.rules,
        height: rendered.height,
        line_box,
        baseline,
        first_line_middle,
        one_line_width,
        diagnostics,
    })
}

/// An inline `fill` on every `<text>` that has no `style`, and the fill of every `style` that has one,
/// since a class rule beats a presentation attribute.
fn paint_fill_svg(mut node: Node, color: &str) -> Node {
    if let scene::Shape::Svg { children, .. } = &mut node.shape {
        for child in children.iter_mut() {
            if let scene::Shape::Element(element) = &mut child.shape {
                paint_fill(element, color);
            }
        }
    }
    node
}

/// The greedy `([^"]*\bfill\s*:\s*)[^;"]*` of the second pass: the last `fill:` in a style,
/// never `fill-opacity`.
static LAST_FILL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)^(.*\bfill\s*:\s*)[^;"]*(.*)$"#).expect("the fill pattern compiles")
});

fn paint_fill(element: &mut Element, color: &str) {
    let attrs = std::mem::take(&mut element.attrs);
    element.attrs = if element.tag == "text" && attrs.get("style").is_none() {
        Attrs::new()
            .set("style", format!("fill: {color}"))
            .extend(attrs)
    } else {
        attrs.map_values(&["style"], |style| {
            LAST_FILL
                .replace(style, |m: &regex::Captures| {
                    format!("{}{color}{}", &m[1], &m[2])
                })
                .into_owned()
        })
    };
    for child in &mut element.children {
        if let Child::Element(inner) = child {
            paint_fill(inner, color);
        }
    }
}

/// `style_prose_headings`: a top-level heading takes the title's letter case, and one drawn at body
/// size takes the bold weight (text to bold, italic to bold italic).
fn style_prose_headings(blocks: &mut Document, case: &LetterCase, sizes: impl Fn(u8) -> f64, body: f64) -> Result<(), Diagnostic> {
    for block in blocks {
        if let AnyBlock::Heading(heading) = block {
            case_words(&mut heading.spans, case)?;
            if sizes(heading.level) <= body {
                for span in &mut heading.spans {
                    span.span_type = match span.span_type {
                        SpanType::Text => SpanType::Bold,
                        SpanType::Italic => SpanType::BoldItalic,
                        other => other,
                    };
                }
            }
        }
    }
    Ok(())
}

/// `choose_grid`: 3 (thirds), 2 (halves) or 1 whole-board span.
pub(crate) fn choose_grid(board_width: f64, gap: f64, pad: f64, char_px: f64) -> usize {
    let readable =
        |grid: usize| (grid_span(board_width, grid, gap) - 2.0 * pad) / char_px >= MIN_CHARS;
    if !readable(2) {
        1
    } else if readable(3) {
        3
    } else {
        2
    }
}

pub(crate) fn grid_span(board_width: f64, grid: usize, gap: f64) -> f64 {
    (board_width - (grid - 1) as f64 * gap) / grid as f64
}

/// Python's `a // b` on floats (`math.floor` of the true quotient, as `float.__floordiv__` computes it
/// from `fmod`). A zero divisor is Python's
/// `ZeroDivisionError`, which `span_boxes`'s `span + gap` (a positive board width over a non-negative gap) never is.
fn py_floor_div(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        broken("float floor division by zero (a ZeroDivisionError in Python), which a positive board width and a non-negative gap rule out");
    }
    let rem = a % b;
    let mut div = (a - rem) / b;
    if rem != 0.0 && ((b < 0.0) != (rem < 0.0)) {
        div -= 1.0;
    }
    let floor = div.floor();
    if div - floor > 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// `span_boxes`: the `(x, width)` boxes a container offers prose.
pub(crate) fn span_boxes(container: f64, board_width: f64, grid: usize, gap: f64) -> Vec<(f64, f64)> {
    let span = grid_span(board_width, grid, gap);
    let slack = (gap / 2.0).max(1.0);
    let count = py_floor_div(container + gap + slack, span + gap)
        .min(grid as f64)
        .max(1.0) as usize;
    if count == 1 {
        return vec![(0.0, container.min(span))];
    }
    (0..count)
        .map(|i| {
            (
                i as f64 * (span + gap),
                span.min(container - i as f64 * (span + gap)),
            )
        })
        .collect()
}

/// `translate_group`: no wrapper for a translate that does nothing.
fn translate_group(x: f64, y: f64, nodes: Vec<Node>) -> Vec<Node> {
    if x == 0.0 && y == 0.0 {
        return nodes;
    }
    vec![Node::group(Role::Chrome, Attrs::new(), nodes).translate(x, y)]
}

/// The left offset of the measure block within its card. Alignment belongs to the
/// span the reader sees, not to a width the renderer chose.
fn measure_offset(align: TextAlign, available: f64, used: f64) -> f64 {
    let slack = (available - used).max(0.0);
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => slack / 2.0,
        TextAlign::Right => slack,
    }
}

/// A vertical line between prose columns, its `x` snapped to the pixel.
fn column_divider(x: f64, height: f64, divider: &DividerStyle) -> Node {
    let attrs = Attrs::new()
        .num("x1", px(x))
        .num("y1", 0.0)
        .num("x2", px(x))
        .num("y2", height)
        .set("stroke", divider.color.as_str())
        .num("stroke-width", divider.width)
        .set_if(divider.dasharray.is_some(), "stroke-dasharray", divider.dasharray.as_ref().map_or(String::new(), |d| crate::dash::fit_pattern(d.as_str(), height, false)));
    Node::element(Element { tag: "line".into(), attrs, children: Vec::new() })
}

/// How one text block is measured and flowed, with the columns it settled on.
struct Flow {
    boxes: Vec<(f64, f64)>,
    measure: f64,
    table_box: (f64, f64),
    table_measure: Option<f64>,
    metrics: Vec<BlockMetrics>,
    stretches: Vec<Stretch>,
    n_cols: usize,
    /// The width of a heading: the columns it titles, or the one measure.
    spanning_measure: f64,
}

impl Flow {
    /// `paints_whole`: one column at one width draws in one piece, without ever flowing.
    fn paints_whole(&self) -> bool {
        self.n_cols <= 1 && self.table_measure.is_none_or(|t| t == self.measure)
    }
}

/// The columns `slot` earns the text, then where a lone column widens past its span.
fn flow(text: &Text, slot: Slot) -> Result<Flow, Diagnostic> {
    let (width, pad, plan) = (slot.width, text.pad, slot.plan);
    let Columns { mut boxes, mut measure, mut table_box, mut table_measure, mut metrics, mut stretches } = columns_of(text, width, plan.grid)?;
    let mut wanted = measure;
    if !text.blocks.is_empty() && text.blocks.iter().all(|b| matches!(b, AnyBlock::HorizontalRule(_))) {
        // A rule has no text to keep readable, so it crosses the whole card, whose edges are span edges
        // too; only an authored max_chars caps it.
        wanted = if text.max_chars.is_some() { text.measure(width) } else { width };
    } else if !plan.snap && stretches.iter().all(|s| s.n_cols() == 1) {
        // Columns are for text long enough to earn them. On a board where no block goes multi-column, a
        // lone column wraps at least as wide as sizing asked for, so a line that fits stays one line;
        // once it outgrows its span it sits in the whole card. Where some block does, the lone ones keep
        // to their span so every edge on the board is a span edge.
        wanted = text.renderer.max_content_width(&text.blocks).map_err(mdsvg_error)?.min(text.measure(width));
        if boxes.len() == 1 {
            // A card's lone span is a snapped-board measure; here the text aligns in the whole card the
            // author sees.
            boxes = vec![(0.0, width + 2.0 * pad)];
            table_box = boxes[0];
        }
    }
    if wanted > measure {
        measure = wanted;
        boxes = vec![(0.0, width + 2.0 * pad)];
        table_box = boxes[0];
        table_measure = table_measure.map(|t| t.max(measure));
        // Without a table of another width the block paints in one piece and never reads its metrics.
        if table_measure.is_some_and(|t| t != measure) {
            (metrics, stretches) = measured(text, measure, table_measure, 1)?;
        }
    }
    // A heading wraps at the columns it titles, so it is measured there too.
    let n_cols = stretches.iter().map(Stretch::n_cols).max().unwrap_or(1);
    let mut spanning_measure = measure;
    if n_cols > 1 {
        let (last_x, last_width) = boxes[n_cols - 1];
        spanning_measure = last_x + last_width - boxes[0].0 - 2.0 * pad;
        let at_span = text.metrics(&text.blocks, spanning_measure)?;
        for stretch in stretches.iter().filter(|s| s.spanning) {
            for i in stretch.first..stretch.stop {
                if matches!(text.blocks[i], AnyBlock::Heading(_)) {
                    metrics[i] = at_span[i].clone();
                }
            }
        }
    }
    Ok(Flow { boxes, measure, table_box, table_measure, metrics, stretches, n_cols, spanning_measure })
}

/// `render_block_window`'s elements as nodes; the rules are taken off the first window rendered,
/// mdsvg's public surface being the contract.
struct Windows<'a> {
    renderer: &'a SVGRenderer<'a>,
    rules: Option<Vec<String>>,
}

impl Windows<'_> {
    fn of(&mut self, block: &AnyBlock, width: f64, start: usize, count: Option<usize>) -> Result<Vec<Node>, Diagnostic> {
        let rendered = self.renderer.render_block_window(block, width, start, count).map_err(mdsvg_error)?;
        let _ = self.rules.get_or_insert(rendered.rules);
        Ok(mdsvg::indented_nodes(&rendered.elements))
    }
}

/// A flowing stretch's columns, and the height of the tallest.
fn flowed(text: &Text, flow: &Flow, stretch: &Stretch, insets: &[f64], plan: Plan, divider: &DividerStyle, windows: &mut Windows) -> Result<(Vec<Node>, f64), Diagnostic> {
    let mut columns: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); stretch.n_cols()];
    for (unit, &column) in stretch.units.iter().zip(&stretch.assignment) {
        let current = &mut columns[column];
        match current.last_mut() {
            Some(last) if last.0 == unit.block_id => last.2 = unit.line_index,
            _ => current.push((unit.block_id, unit.line_index, unit.line_index)),
        }
    }
    let mut parts = Vec::new();
    let mut tallest = f64::NEG_INFINITY;
    for (ci, column) in columns.iter().enumerate() {
        let mut y = 0.0;
        let mut elements = Vec::new();
        for (position, &(block_index, first, last)) in column.iter().enumerate() {
            let m = &flow.metrics[block_index];
            // A block opening a column sits at the top: both the gap that would separate it from
            // preceding text and the whitespace it draws above itself collapse, and a heading rises to
            // the first baseline the other columns open on.
            let opens_column = position == 0;
            if !opens_column {
                y += m.space_before;
            }
            let lift = if opens_column { m.column_lift } else { 0.0 };
            let window = windows.of(&text.blocks[block_index], flow.measure, first, Some(last - first + 1))?;
            elements.extend(translate_group(0.0, px(y - lift), window));
            y += py_fsum(&m.line_advances[first..=last]) + m.item_gap * (last - first) as f64 - lift;
        }
        tallest = tallest.max(y);
        parts.extend(translate_group(px(insets[ci]), 0.0, elements));
    }
    if divider.visible {
        for &(x, box_width) in &flow.boxes[..stretch.n_cols() - 1] {
            // Midway through the card gap between this span's box and the next; boxes are
            // container-relative and the slot starts `pad` inside it.
            parts.push(column_divider(x + box_width + plan.grid.gap / 2.0 - text.pad, tallest, divider));
        }
    }
    Ok((parts, tallest))
}

/// `render_prose_svg`: the text flowed across the spans its plan gives it, aligned in each. Its
/// headings take their ids from `ids`, the ones the whole drawn board shares.
#[allow(clippy::too_many_arguments)]
pub fn text(style: &Style, source: &str, book: &FontBook, slot: Slot, pictures: Pictures<'_>, trusted_raw: bool, scope: &mut mdsvg::StyleScope, ids: &mut HeadingIds) -> Result<TextBlock, Diagnostic> {
    let mut text = text_setup(style, source, book, pictures, trusted_raw)?;
    ids.assign(&mut text.blocks);
    let flow = flow(&text, slot)?;
    let (pad, align) = (text.pad, style.text.align);
    let insets: Vec<f64> = flow.boxes.iter().map(|&(x, width)| x + measure_offset(align, width - 2.0 * pad, flow.measure)).collect();
    if flow.paints_whole() {
        let rendered = text.renderer.render_content(&text.blocks, flow.measure, 0.0).map_err(mdsvg_error)?;
        let content = [
            mdsvg::indented_nodes(scope.style(&rendered.rules).as_slice()),
            vec![Node::chars(Chars::new("\n", Escape::Attr))],
            mdsvg::indented_nodes(&rendered.elements),
        ]
        .concat();
        return Ok(TextBlock { nodes: translate_group(px(insets[0]), 0.0, content), height: rendered.height, diagnostics: text.diagnostics });
    }
    let mut windows = Windows { renderer: &text.renderer, rules: None };
    let table_x = flow.table_measure.map_or(0.0, |measure| flow.table_box.0 + measure_offset(align, flow.table_box.1 - 2.0 * pad, measure));
    let heading_x = flow.boxes[0].0 + measure_offset(align, (flow.boxes[0].1 - 2.0 * pad).max(flow.spanning_measure), flow.spanning_measure);
    let mut y = 0.0;
    let mut painted = Vec::new();
    for stretch in &flow.stretches {
        if !stretch.spanning {
            y += flow.metrics[stretch.first].space_before;
            let (columns, height) = flowed(&text, &flow, stretch, &insets, slot.plan, &style.text.column.divider, &mut windows)?;
            painted.extend(translate_group(0.0, px(y), columns));
            y += height;
            continue;
        }
        for index in stretch.first..stretch.stop {
            let (block, m) = (&text.blocks[index], &flow.metrics[index]);
            y += m.space_before;
            let lift = if index == 0 { m.leading_margin } else { 0.0 };
            let (x, block_width) = match (block, flow.table_measure) {
                (block, Some(measure)) if is_wide(block) => (table_x, measure),
                (block, None) if is_wide(block) => return Err(diag::err_internal("a wide block spans only past the measure, so it has one")),
                _ => (heading_x, flow.spanning_measure),
            };
            let window = windows.of(block, block_width, 0, None)?;
            painted.extend(translate_group(px(x), px(y - lift), window));
            y += py_fsum(&m.line_advances) - lift;
        }
    }
    let rules = windows.rules.ok_or_else(|| diag::err_internal("a flowed text paints a window"))?;
    let nodes = [mdsvg::indented_nodes(scope.style(&rules).as_slice()), painted].concat();
    Ok(TextBlock { nodes, height: y, diagnostics: text.diagnostics })
}

/// `prose_first_baseline`: how far below a text block's top edge its first baseline sits, when the text
/// opens with a heading; `None` when it opens with anything else. A heading that opens a text card is
/// that card's title, which a `cols` row puts on the baseline its neighbors' titles share. Asked of the
/// flow that draws it, at the measure it is drawn at, since the baseline depends on how the heading wraps.
pub fn first_baseline(style: &Style, source: &str, book: &FontBook, slot: Slot, pictures: Pictures<'_>, trusted_raw: bool) -> Result<Option<f64>, Diagnostic> {
    let text = text_setup(style, source, book, pictures, trusted_raw)?;
    if !matches!(text.blocks.first(), Some(AnyBlock::Heading(_))) {
        return Ok(None);
    }
    let flow = flow(&text, slot)?;
    if flow.paints_whole() || flow.stretches[0].spanning {
        return text.renderer.first_baseline(&text.blocks, flow.spanning_measure).map(Some).map_err(mdsvg_error);
    }
    let m = &flow.metrics[0];
    let baseline = text.renderer.first_baseline(&text.blocks, flow.measure).map_err(mdsvg_error)?;
    Ok(Some(baseline - (m.column_lift - m.leading_margin)))
}

/// What stacking a board's title and text above its layout adds: `BoardContentBox`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContentBox {
    /// The inset from the block's top edge to the first element.
    pub content_top: f64,
    pub non_layout_height: f64,
    pub gap_before_layout: f64,
}

/// `compute_board_content_box` for a title or the band that holds it with its controls
/// (`inline_band_height`, in place of both the title's and the variables'), a text and a variables
/// band: the title flows straight into the text (the heading's own bottom margin is the rhythm), any
/// other block sits one `gap` below whatever is above it, and so does the layout. `card_padding`
/// insets the first element, as a chart's ink is inset in its own card.
/// `opens_with_text` (a text row leads the layout): the layout starts `card_padding` above where a gap
/// would put it, so a title directly over it reads as its own heading flowing into the text.
pub fn content_box(
    title_height: f64,
    inline_band_height: f64,
    text_height: f64,
    variables_height: f64,
    gap: f64,
    variables_gap: f64,
    has_layout_items: bool,
    opens_with_text: bool,
    card_padding: f64,
) -> ContentBox {
    let (mut height, mut has_prev, mut prev_is_title) = (0.0, false, false);
    if inline_band_height > 0.0 {
        (height, has_prev) = (inline_band_height, true);
    } else if title_height > 0.0 {
        (height, has_prev, prev_is_title) = (title_height, true, true);
    }
    if text_height > 0.0 {
        if has_prev && !prev_is_title {
            height += gap;
        }
        height += text_height;
        (has_prev, prev_is_title) = (true, false);
    }
    if variables_height > 0.0 {
        if has_prev {
            height += variables_gap;
        }
        height += variables_height;
        (has_prev, prev_is_title) = (true, false);
    }
    let content_top = if has_prev { card_padding } else { 0.0 };
    ContentBox {
        content_top,
        non_layout_height: height + content_top,
        gap_before_layout: if prev_is_title && opens_with_text {
            -card_padding
        } else if has_layout_items && has_prev {
            gap
        } else {
            0.0
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_between_one_and_two_spans_offers_one_span() {
        let span = grid_span(1128.0, 3, 20.0);
        for fraction in [0.35, 0.4, 0.45] {
            assert_eq!(span_boxes(1128.0 * fraction, 1128.0, 3, 20.0), vec![(0.0, span)]);
        }
        assert_eq!(span_boxes(1128.0 * 0.25, 1128.0, 3, 20.0), vec![(0.0, 1128.0 * 0.25)]);
    }

    /// `column_packer.span_boxes(10.0, 0.0, 3, 0.0)` raises `ZeroDivisionError`, where a NaN
    /// column count would otherwise be drawn.
    #[test]
    #[should_panic(expected = "ZeroDivisionError")]
    fn a_zero_span_over_a_zero_gap_is_a_zero_division() {
        span_boxes(10.0, 0.0, 3, 0.0);
    }
}
