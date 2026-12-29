//! The theme's markdown style and the faces board prose and titles draw in: the port of
//! Python's markdown style (`compact_style_kwargs`, `title_renderer`,
//! `prose_measure`, `max_chars_to_px`, `readable_measure`) and `board_title_spec`.
//!
//! Compile-time sizing measures prose and titles with this style and render paints with it, so both
//! ask here. [`compact_style`], the root title's size and weight, [`char_ratio`] and
//! [`readable_measure`] carry the markdown style laws. A word the theme sets that mdsvg paints differently (a code or
//! blockquote font beyond its family and color, an upper or lower case) is refused by name.

use board_model::style::board::TextAlign;
use board_model::style::font::LetterCase;
use board_model::style::style::Style;
use diagnostic::{diag, refuse, Diagnostic};
use mdsvg::style::{Style as MdsvgStyle, TextAlign as MdAlign};
use mdparse::types::{AnyBlock, Card, Heading, OrderedList, Paragraph, Span, SpanType, UnorderedList};
use measure::fonts::css_weight_axis;
use measure::shaped::{Font, FontBook};
use model_core::Engine;

use crate::families::failed::{code_family, code_features, Weight};

/// One sentence of ordinary English prose that calibrates a face's character width.
const PROSE_SAMPLE: &str = "North America's primary issue is insufficient MQL supply, not a regional Stage 0 target miss or a broad loss of selling capacity.";

/// `MAX_CHARS`: the readable line length when the theme sets none.
const MAX_CHARS: u32 = 75;

/// `heading_margin_scale`: the line a heading's margins are measured in. A heading inside prose is
/// spaced by the prose's own lines; a section title labels a card of any kind, so its spacing is the
/// board chrome's and does not move when the prose is resized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarginScale {
    Prose,
    Chrome,
}

/// What a caller overrides of `get_compact_style`.
#[derive(Debug, Clone)]
pub struct Overrides {
    pub font_family: Option<String>,
    pub h1_size: Option<f64>,
    pub heading_weight: Option<String>,
    pub margin_scale: MarginScale,
}

impl Overrides {
    /// Body prose: the theme's own sizes, family and heading weight.
    pub const PROSE: Overrides = Overrides {
        font_family: None,
        h1_size: None,
        heading_weight: None,
        margin_scale: MarginScale::Prose,
    };
}

fn align(style: &Style) -> MdAlign {
    match style.text.align {
        TextAlign::Left => MdAlign::Left,
        TextAlign::Center => MdAlign::Center,
        TextAlign::Right => MdAlign::Right,
    }
}

pub(crate) fn heading_ramp<'a>(style: &'a Style, name: &str) -> Result<&'a [f64], Diagnostic> {
    style
        .fonts
        .get(name)
        .and_then(|font| font.sizes.as_deref())
        .ok_or_else(|| {
            diag::err_internal(format!(
                "style.fonts.{name}.sizes is unset in the board's style"
            ))
        })
}

/// `case_blocks`: `case` applied to the words of every run of spans (a paragraph,
/// heading, list item or table cell, at any depth), each run cased as one string
/// (`apply_case_to_runs`) however inline formatting splits it. Code spans and images keep their text:
/// code is literal, and an image's URL is data.
pub fn case_blocks(blocks: &mut [AnyBlock], case: &LetterCase) -> Result<(), Diagnostic> {
    if *case == LetterCase::None {
        return Ok(());
    }
    for block in blocks {
        match block {
            AnyBlock::Paragraph(Paragraph { spans }) | AnyBlock::Heading(Heading { spans, .. }) => case_words(spans, case)?,
            AnyBlock::Blockquote(quote) => case_blocks(&mut quote.blocks, case)?,
            AnyBlock::UnorderedList(UnorderedList { items }) | AnyBlock::OrderedList(OrderedList { items, .. }) => {
                for item in items {
                    case_words(&mut item.spans, case)?;
                    case_blocks(&mut item.children, case)?;
                }
            }
            AnyBlock::Table(table) => {
                for row in std::iter::once(&mut table.header).chain(&mut table.rows) {
                    for cell in &mut row.cells {
                        case_words(&mut cell.spans, case)?;
                    }
                }
            }
            AnyBlock::CodeBlock(_) | AnyBlock::HorizontalRule(_) | AnyBlock::ImageBlock(_) | AnyBlock::RawHtmlBlock(_) => {}
        }
    }
    Ok(())
}

/// What an image's destination resolves to: the URL to draw, the board it is a card of, or the text that stands where a
/// bad image was.
pub enum Picture {
    Url(String),
    Card { card: Card, title: String },
    Text(String),
}

type Resolve<'r> = &'r mut dyn FnMut(&str, &str) -> Result<Picture, Diagnostic>;

/// `image_assets.rewrite_markdown_images` over parsed blocks: each image span or standalone image block (at any depth) goes
/// through `resolve`, by its destination and alt. A [`Picture::Text`] replaces the image with plain text where it stood (an
/// image block becomes a paragraph of it), which is how a bad image degrades. An `Err` from `resolve` itself ends the rewrite.
pub fn rewrite_images(blocks: &mut [AnyBlock], resolve: Resolve<'_>) -> Result<(), Diagnostic> {
    fn spans(spans: &mut [Span], resolve: Resolve<'_>) -> Result<(), Diagnostic> {
        for span in spans {
            let Some(url) = span.url.as_deref().filter(|_| span.span_type == SpanType::Image) else { continue };
            match resolve(url, &span.text)? {
                Picture::Url(resolved) => span.url = Some(resolved),
                Picture::Card { card, title } => {
                    span.card = Some(card);
                    span.text = title;
                }
                Picture::Text(marker) => *span = Span::new(marker, SpanType::Text, None, None),
            }
        }
        Ok(())
    }
    for block in blocks {
        match block {
            AnyBlock::ImageBlock(image) => match resolve(&image.url, &image.alt)? {
                Picture::Url(resolved) => image.url = resolved,
                Picture::Card { card, title } => {
                    image.card = Some(card);
                    image.alt = title;
                }
                Picture::Text(marker) => *block = AnyBlock::Paragraph(Paragraph { spans: vec![Span::new(marker, SpanType::Text, None, None)] }),
            },
            AnyBlock::Paragraph(Paragraph { spans: run }) | AnyBlock::Heading(Heading { spans: run, .. }) => spans(run, resolve)?,
            AnyBlock::Blockquote(quote) => rewrite_images(&mut quote.blocks, resolve)?,
            AnyBlock::UnorderedList(UnorderedList { items }) | AnyBlock::OrderedList(OrderedList { items, .. }) => {
                for item in items {
                    spans(&mut item.spans, resolve)?;
                    rewrite_images(&mut item.children, resolve)?;
                }
            }
            AnyBlock::Table(table) => {
                for row in std::iter::once(&mut table.header).chain(&mut table.rows) {
                    for cell in &mut row.cells {
                        spans(&mut cell.spans, resolve)?;
                    }
                }
            }
            AnyBlock::CodeBlock(_) | AnyBlock::HorizontalRule(_) | AnyBlock::RawHtmlBlock(_) => {}
        }
    }
    Ok(())
}

/// One run of spans cased as one string, its code and image spans left as written.
pub fn case_words(spans: &mut [Span], case: &LetterCase) -> Result<(), Diagnostic> {
    if *case == LetterCase::None {
        return Ok(());
    }
    let mut words: Vec<&mut Span> = spans
        .iter_mut()
        .filter(|s| !s.code && !matches!(s.span_type, SpanType::Code | SpanType::Image))
        .collect();
    let texts: Vec<&str> = words.iter().map(|s| s.text.as_str()).collect();
    let cased = display_text::case::apply_case_to_runs(&texts, case.as_str()).map_err(diag::err_internal)?;
    for (span, text) in words.iter_mut().zip(cased) {
        span.text = text;
    }
    Ok(())
}

/// A box font's axes as mdsvg takes them: a field the theme leaves unset is the empty string (or 0
/// for the size), which mdsvg reads as the surrounding text's.
struct Axes {
    family: String,
    features: Vec<String>,
    weight: String,
    style: String,
    size: f64,
    decoration: String,
    case: String,
}

impl Axes {
    /// The code family is the caller's (`code_family`), so its own axis is not read.
    fn of(
        font: &Option<model_core::Patch<board_model::style::font::FontStyle>>,
        scope: &str,
    ) -> Result<Self, Diagnostic> {
        let Some(font) = font else {
            return Ok(Axes {
                family: String::new(),
                features: Vec::new(),
                weight: String::new(),
                style: String::new(),
                size: 0.0,
                decoration: String::new(),
                case: String::new(),
            });
        };
        // mdsvg paints upper and lower only.
        let case = match font.case.as_ref() {
            None | Some(LetterCase::None) => String::new(),
            Some(LetterCase::Upper) => "upper".to_string(),
            Some(LetterCase::Lower) => "lower".to_string(),
            Some(case) => {
                return Err(diag::err_markdown_font_case_unsupported(scope, case.as_str()))
            }
        };
        Ok(Axes {
            features: font.features.iter().flatten().map(|tag| tag.as_ref().to_string()).collect(),
            family: font
                .family
                .as_ref()
                .map_or(String::new(), |family| family.as_str().to_string()),
            weight: font
                .weight
                .as_ref()
                .map_or(String::new(), |w| Weight::of(w).attr()),
            style: font
                .style
                .as_ref()
                .map_or(String::new(), |v| v.as_str().to_string()),
            size: font.size.unwrap_or(0.0),
            decoration: font
                .decoration
                .as_ref()
                .map_or(String::new(), |v| v.as_str().to_string()),
            case,
        })
    }
}

/// `compact_style_kwargs`: the mdsvg style the resolved theme draws markdown with.
pub fn compact_style(style: &Style, overrides: &Overrides) -> Result<MdsvgStyle, Diagnostic> {
    let text = &style.text;
    let (body_size, body_line) = (text.font.size, text.font.line_height);
    // A heading margin of 1.5 is a line and a half of the body text the heading belongs to, or of the
    // board chrome's for a section title.
    let chrome = overrides.margin_scale == MarginScale::Chrome;
    let margin_unit = if chrome { style.font.size * style.font.line_height } else { body_size * body_line };
    let heading_sizes = heading_ramp(style, "heading")?;
    if heading_sizes.len() != 6 {
        return Err(diag::err_internal(format!(
            "style.fonts.heading.sizes must have 6 entries (H1-H6); got {}",
            heading_sizes.len()
        )));
    }
    // Prose headings read H1 from the H ramp, H2 and H3 from the section ramp, and H4-H6 are body
    // size; none is smaller than the body it heads.
    let section = heading_ramp(style, "section")?;
    let [s2, s3, ..] = section else {
        return Err(diag::err_internal(
            "style.fonts.section.sizes must have at least 2 entries",
        ));
    };
    let sizes = [
        heading_sizes[0].max(body_size),
        s2.max(body_size),
        s3.max(body_size),
        body_size,
        body_size,
        body_size,
    ];
    let paragraph = &text.paragraph;
    let paragraph_gap = body_size * body_line * paragraph.margin_top.max(paragraph.margin_bottom);
    let heading_weight = overrides
        .heading_weight
        .clone()
        .unwrap_or_else(|| Weight::of(&style.title.font.weight).attr());
    let body_weight = Weight::of(&text.font.weight).attr();
    let font_weight =
        (!matches!(body_weight.to_lowercase().as_str(), "400" | "normal")).then_some(body_weight);
    let code = &style.text.code.boxed;
    let quote = &style.text.blockquote.boxed;
    let ink = |font: &Option<model_core::Patch<board_model::style::font::FontStyle>>| {
        font.as_ref().and_then(|f| f.color.as_ref()).map_or_else(
            || style.font.color.as_str().to_string(),
            |c| c.as_str().to_string(),
        )
    };
    let code_axes = Axes::of(&code.font, "code")?;
    let quote_axes = Axes::of(&quote.font, "blockquote")?;
    let divider = &text.divider;
    let table_header = style
        .charts
        .table
        .header
        .background
        .as_ref()
        .unwrap_or(&style.background);
    let (card_ink, card_background) = card_colors(text.font.color.as_str(), style.background.as_str()).map_err(diag::err_internal)?;
    Ok(MdsvgStyle {
        font_family: overrides
            .font_family
            .clone()
            .unwrap_or_else(|| text.font.family.as_str().to_string()),
        font_features: tags(&text.font.features),
        mono_font_features: tags(&text.font.features),
        heading_font_family: style.title.font.family.as_str().to_string(),
        heading_font_features: tags(&style.title.font.features),
        base_font_size: body_size,
        font_weight,
        line_height: body_line,
        heading_margin_top_px: Some(margin_unit * text.heading.margin_top),
        // A section title is followed by the paragraph gap; the authored heading bottom margin belongs
        // to headings inside prose.
        heading_margin_bottom_px: Some(margin_unit * if chrome { paragraph.margin_top.max(paragraph.margin_bottom) } else { text.heading.margin_bottom }),
        minor_heading_margin_top_px: (!chrome).then_some(paragraph_gap),
        major_heading_margin_bottom_px: (!chrome).then_some(paragraph_gap),
        heading_grid_px: (!chrome).then_some(body_size * body_line),
        paragraph_spacing: paragraph_gap,
        text_color: text.font.color.as_str().to_string(),
        heading_color: Some(style.title.font.color.as_str().to_string()),
        link_color: style.accent.as_str().to_string(),
        code_color: ink(&code.font),
        code_background: code.background.as_str().to_string(),
        code_block_border_color: code.border.color.as_str().to_string(),
        code_block_border_width: code.border.width,
        code_block_border_radius: code.border.radius,
        code_highlight: style.text.code.highlight,
        code_theme: style.text.code.theme.as_str().to_string(),
        code_font_family: code_family(style)?,
        code_font_features: code_features(style)?,
        code_font_weight: code_axes.weight,
        code_font_style: code_axes.style,
        code_font_size: code_axes.size,
        code_font_decoration: code_axes.decoration,
        code_font_case: code_axes.case,
        blockquote_font_family: quote_axes.family,
        blockquote_font_features: quote_axes.features,
        blockquote_font_weight: quote_axes.weight,
        blockquote_font_style: quote_axes.style,
        blockquote_font_size: quote_axes.size,
        blockquote_font_decoration: quote_axes.decoration,
        blockquote_font_case: quote_axes.case,
        blockquote_color: ink(&quote.font),
        blockquote_border_color: quote.border.color.as_str().to_string(),
        blockquote_border_width: quote.border.width,
        blockquote_border_radius: quote.border.radius,
        blockquote_background: quote.background.as_str().to_string(),
        // Half a body line on every side: a one-line row pitches one whole line.
        table_cell_padding: body_size * body_line / 2.0,
        table_border_color: divider.color.as_str().to_string(),
        table_border_width: divider.width,
        table_border_dasharray: divider
            .dasharray
            .as_ref()
            .map_or(String::new(), |d| d.as_str().to_string()),
        table_border_visible: divider.visible,
        table_header_background: table_header.as_str().to_string(),
        card_image_colors: opaque_hex(&card_ink, &card_background),
        card_ink,
        card_background,
        hr_color: divider.color.as_str().to_string(),
        hr_height: divider.width,
        hr_dasharray: divider
            .dasharray
            .as_ref()
            .map_or(String::new(), |d| d.as_str().to_string()),
        hr_visible: divider.visible,
        text_align: align(style),
        image_preserve_aspect_ratio: "xMidYMin meet".to_string(),
        h1_size: Some(overrides.h1_size.unwrap_or(sizes[0])),
        h2_size: Some(sizes[1]),
        h3_size: Some(sizes[2]),
        h4_size: Some(sizes[3]),
        h5_size: Some(sizes[4]),
        h6_size: Some(sizes[5]),
        heading_font_weight: heading_weight,
        heading_line_height: Some(style.title.font.line_height),
        bold_font_weight: Weight::of(&text.bold.weight.0).attr(),
        avoid_runts: true,
        ..MdsvgStyle::default()
    })
}

/// `board_title_spec` and `title_renderer`: a board title's size by its semantic `level` (the count of
/// titled boards from the root down to it, or its authored `style.title.level`) and its weight, in the
/// title family. Level 1 and an authored level read the heading ramp; a deeper title reads the
/// section ramp, H2 first. The root's title is spaced on the body's line grid, a nested one in the
/// chrome's.
pub fn title_overrides(style: &Style, level: u32, root: bool) -> Result<Overrides, Diagnostic> {
    let authored = authored_title_level(style).is_some();
    let size = if level >= 2 && !authored {
        let sections = heading_ramp(style, "section")?;
        let at = (level as usize).min(sections.len() + 1).saturating_sub(2);
        *sections.get(at).ok_or_else(|| diag::err_internal("style.fonts.section.sizes is empty"))?
    } else {
        let sizes = heading_ramp(style, "heading")?;
        *sizes.get((level as usize).clamp(1, sizes.len().max(1)) - 1).ok_or_else(|| diag::err_internal("style.fonts.heading.sizes is empty"))?
    };
    Ok(Overrides {
        // `int(size)`
        h1_size: Some(size.trunc()),
        heading_weight: Some(Weight::of(&style.title.font.weight).attr()),
        // A title is always a heading: it draws in the title family, never the body's.
        font_family: Some(style.title.font.family.as_str().to_string()),
        margin_scale: if root { MarginScale::Prose } else { MarginScale::Chrome },
    })
}

/// The integer `style.title.level` a board authors over its counted level (`'auto'` counts).
pub fn authored_title_level(style: &Style) -> Option<u32> {
    match style.title.base.level {
        Engine::Value(level) => Some(level),
        Engine::Rule(_) => None,
    }
}

/// The mean width of real prose in the body face, as a fraction of its size.
pub fn char_ratio(book: &FontBook, style: &MdsvgStyle) -> Result<f64, Diagnostic> {
    let weight = css_weight_axis(style.font_weight.as_deref().unwrap_or("400")).map_err(diag::err_internal)?;
    let font = Font { family: &style.font_family, size: 1.0, weight, italic: false, features: &style.font_features };
    let advance = book.run(PROSE_SAMPLE, &font).map_err(diag::err_internal)?.advance;
    Ok(advance / PROSE_SAMPLE.chars().count() as f64)
}

/// `readable_measure`: `max_chars` (or the default) characters of `char_px` each.
pub fn readable_measure(char_px: f64, max_chars: Option<u32>) -> f64 {
    f64::from(max_chars.unwrap_or(MAX_CHARS)) * char_px
}

/// An mdsvg error as a diagnostic: a gap mdsvg names (`mdsvg-rs: ... not supported`, markdown
/// drawn by a law not ported) is a refusal by name; anything else is a broken invariant.
pub fn mdsvg_error(error: String) -> Diagnostic {
    match error.strip_prefix("mdsvg-rs: ") {
        Some(gap) if gap.contains("not supported") => Diagnostic::refused(refuse!("{gap}")),
        _ => diag::err_internal(error),
    }
}

/// A slot's OpenType tags as mdsvg's style carries them.
fn tags(features: &[board_model::facet::FontFeature]) -> Vec<String> {
    features.iter().map(|tag| tag.as_ref().to_string()).collect()
}

/// A card's title ink and footer fill on a board of `background`. A see-through footer casts no shadow, so there the fill is
/// `background` over white, and the ink moves as far as it must to read on it. A color only a browser can read, such as
/// `var()`, stays as it is; under such an ink a see-through fill is plain white.
pub fn card_colors(ink: &str, background: &str) -> Result<(String, String), String> {
    let as_authored = (ink.to_string(), background.to_string());
    let Ok(fill) = dbt_charts_color::parse_css_color(background) else { return Ok(as_authored) };
    if fill.3 >= 1.0 {
        return Ok(as_authored);
    }
    let Some((shown_ink, paper)) = opaque_hex(ink, background) else { return Ok((ink.to_string(), "#ffffff".to_string())) };
    let (shown_ink, paper) = (format!("#{shown_ink}"), format!("#{paper}"));
    let readable = dbt_charts_color::readable_ink_on_fill(&shown_ink, &paper, dbt_charts_color::label_ink_min_contrast())?;
    Ok((if readable == shown_ink { ink.to_string() } else { readable }, paper))
}

/// `ink` and `paper` as six hex digits each, a see-through one blended onto what is behind it. None for a color only a
/// browser can read, such as `var()`.
pub fn opaque_hex(ink: &str, paper: &str) -> Option<(String, String)> {
    let over = |value: &str, under| Some(dbt_charts_color::composite_over(dbt_charts_color::parse_css_color(value).ok()?, under));
    let paper = over(paper, (1.0, 1.0, 1.0, 1.0))?;
    let ink = over(ink, paper)?;
    let hex = |(r, g, b, _): (f64, f64, f64, f64)| dbt_charts_color::rgb01_to_hex(r, g, b).trim_start_matches('#').to_lowercase();
    Some((hex(ink), hex(paper)))
}
