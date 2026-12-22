//! A callout card: an optional title and a message, each markdown, on a bordered rectangle. `plan`
//! decides what a width decides (the blocks and the card's least height), `draw` places the nodes in
//! a slot of a given height.
//!
//! The rules are the callout card's (`callout_md_renderer`, `markdown_block`,
//! `compose`, `draw`), named at each constant; the markdown renders through `mdsvg`, and the card's `<svg class="dbt-chart-callout">` is part of the DOM contract and is emitted
//! here. The resolved style is the caller's ([`CalloutStyle`]) until the spine's total style. A text
//! taller than its line cap is clipped to it and warns.
//!
//! [`CalloutStyle::of`] derives the style from the chart's total `CalloutChartStyle` on the board's total
//! `Style`: a `by_tone` color takes the tone's palette role, and stacks carry the emoji family. The card
//! rectangle is [`failed`](super::failed)'s.
//!
//! A callout whose own style marks it `warning`, `negative` or `info` (bind's [`CalloutSign`]) draws a sign in its first text's ink before
//! that text, which wraps in what the sign leaves: the cut marker's warning triangle, an "i" in a circle, or a filled "no entry" octagon with a bar cut out. A warning also
//! draws a band of the pattern ladder's diagonal hatch inside its left border, a negative callout the same band around all four sides. A theme's tone draws neither.

use bind::bound::{Callout, CalloutSign};
use board_model::palette;
use board_model::style::callout::CalloutChartStyle;
use board_model::style::style::Style;
use crate::family::{Constraints, Family, Layout};
use crate::geom::{Insets, Rect};
use diagnostic::{diag, Diagnostic};
use crate::legacy;
use mdsvg::renderer::SVGRenderer;
use mdsvg::style::Style as MdsvgStyle;
use measure::shaped::FontBook;
use scene::{Attrs, Extent, Node, PathData, Role, Shape};

use super::failed::{card_rect, code_family, Border, Face, Padding, Weight, LINE_HEIGHT_RATIO, MAX_MESSAGE_LINES, MIN_HEIGHT, MIN_WIDTH};

/// callout.rs:49. A title is cut to this many lines.
const MAX_TITLE_LINES: usize = 3;
/// callout.rs:`compose`. The least width the text may wrap in.
const MIN_CONTENT_WIDTH: f64 = 40.0;
/// The warning triangle's height and baseline in its text's line, as shares of the text's size.
const CAP_HEIGHT: f64 = 0.72;
const CAP_BASELINE: f64 = 0.9;
/// The gap after a toned callout's sign, as a share of its first text's size.
const SIGN_GAP: f64 = 0.4;
/// The width of a band of hatch inside a border.
const BAND_W: f64 = 6.0;
/// The pattern ladder rung a band draws: the `one-ink` ladder's first step of four, its diagonal hatch.
const BAND_LADDER: (&str, &str) = ("one-ink", "4");

/// A title or message: its face and where it sits from its anchor.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub face: Face,
    pub y_offset: f64,
}

/// The resolved callout style (`ResolvedCalloutStyle`), less what the slot reads (`preferred_width`)
/// and what paints nothing (`tone`: its colors are resolved in [`CalloutStyle::of`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CalloutStyle {
    /// Paints nothing: it keys the clip ids' hash.
    pub tone: String,
    pub background: String,
    pub border: Border,
    pub padding: Padding,
    pub section_gap: f64,
    pub bold_font_weight: String,
    pub code_family: String,
    pub title: Element,
    pub message: Element,
}

/// `colors.BY_TONE`: a color the cascade left for the tone's palette role to fill.
const BY_TONE: &str = "by_tone";

impl CalloutStyle {
    /// The style a callout draws with: `chart`, its effective total style, on the board scope's total
    /// `style` (`build_resolved_callout_chart`). Each color left as `by_tone` takes its tone's
    /// `{tone}.{role}` palette color (bg, border, solid, text); any other is the author's, which the
    /// style cascade has already resolved (`palette::hook::resolve`: a palette token or a bare theme
    /// role becomes its color, a hex or CSS name stays). A word naming no color, or a token, that the cascade left is a bug in
    /// the style the caller passed (a chart's own tokens are resolved in `CompiledBoard.placed`). Every font
    /// stack carries the board's emoji family.
    pub fn of(chart: &CalloutChartStyle, style: &Style) -> Result<Self, Diagnostic> {
        let tone = chart.tone.as_str();
        let color = |value: &str, role: &str| {
            if value == BY_TONE {
                let token = format!("{tone}.{role}");
                return palette::color(&token).map_err(|e| diag::err_internal(format!("the callout's `{token}` color does not resolve: {e}")));
            }
            if dbt_charts_color::is_color_token(value) || dbt_charts_color::is_unknown_color_name(value) {
                return Err(diag::err_internal(format!("the callout color {value} is a token or word the cascade left unresolved")));
            }
            Ok(value.to_string())
        };
        let element = |element: &board_model::style::callout::CalloutElementStyle, role: &str| {
            let font = &element.font;
            let ink = color(font.color.as_str(), role)?;
            Ok::<_, Diagnostic>(Element { face: Face::of(font.family.as_str(), &font.features, font.size, &font.weight, &ink), y_offset: element.y_offset })
        };
        let border = &chart.border;
        let pad = &chart.padding;
        Ok(Self {
            tone: tone.to_string(),
            background: color(chart.background.as_str(), "bg")?,
            border: Border {
                width: border.width,
                color: color(border.color.as_str(), "border")?,
                radius: border.radius,
                dash_array: border.dash_array.clone(),
                line_cap: border.line_cap.as_ref().map(|cap| cap.as_str().to_string()),
                dash_offset: border.dash_offset,
            },
            padding: Padding { top: pad.top, right: pad.right, bottom: pad.bottom, left: pad.left },
            section_gap: chart.section_gap,
            bold_font_weight: Weight::of(&style.text.bold.weight.0).attr(),
            code_family: code_family(style)?,
            title: element(&chart.title, "solid")?,
            message: element(&chart.message, "text")?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CalloutCard<'a> {
    pub callout: &'a Callout,
    pub style: &'a CalloutStyle,
    /// The chart's public id, which a truncation warning names.
    pub id: &'a str,
    /// Each project image its text writes, by that reference, as the `data:` URI its host read.
    pub images: &'a std::collections::BTreeMap<String, String>,
    /// The markdown rules already written into the `<svg>` this card draws in; a card with no
    /// enclosing scope of its own prints every rule it needs.
    pub scope: Option<&'a std::cell::RefCell<mdsvg::StyleScope>>,
}

/// A title or message laid out: the nodes it draws at its own origin, the `<style>` its markdown
/// needs, and the height it asks for.
#[derive(Debug, Clone)]
struct Block {
    nodes: Vec<Node>,
    styles: Vec<Node>,
    height: f64,
}

/// What a width decides, shared by the least height and the drawing.
#[derive(Debug, Clone)]
pub struct Plan {
    width: f64,
    content_width: f64,
    /// Each block with the height it is drawn at: its own, or its line cap when taller.
    title: Option<(Block, f64)>,
    message: (Block, f64),
    /// The size of the sign the first text follows and the room it takes, where the author marked the callout's tone.
    sign: Option<(f64, f64)>,
    /// The card's least height: its content and padding, at least the minimum card height.
    pub natural_height: f64,
    /// The texts its clip ids are hashed over: the title and message after their project
    /// images resolve.
    title_text: Option<String>,
    message_text: String,
    /// A `WARN-CALLOUT-TEXT-TRUNCATED` per text cut to its line cap, the title's first.
    pub diagnostics: Vec<Diagnostic>,
}

/// callout.rs:`callout_md_renderer`. Bold paints from the same variable file at `bold_font_weight`.
fn markdown_renderer<'a>(book: &'a FontBook, style: &CalloutStyle, element: &Element, link_color: &str) -> Result<SVGRenderer<'a>, Diagnostic> {
    let face = &element.face;
    let weight = face.weight.attr();
    // `None if str(coerced_fw).lower() in {"400", "normal"} else coerced_fw`
    let font_weight = if matches!(weight.to_lowercase().as_str(), "400" | "normal") { None } else { Some(weight) };
    let md_style = MdsvgStyle {
        font_family: face.family.clone(),
        base_font_size: face.size,
        font_weight,
        bold_font_weight: style.bold_font_weight.clone(),
        line_height: LINE_HEIGHT_RATIO,
        text_color: face.color.clone(),
        heading_color: Some(face.color.clone()),
        link_color: link_color.to_string(),
        link_underline: true,
        code_font_family: style.code_family.clone(),
        code_color: face.color.clone(),
        blockquote_color: face.color.clone(),
        code_background: "rgba(0,0,0,0.07)".to_string(),
        paragraph_spacing: face.size * 0.5,
        list_item_spacing: 2.0,
        ..Default::default()
    };
    Ok(SVGRenderer::new(md_style, book)
        .map_err(crate::markdown_style::mdsvg_error)?
        .with_dash_fit(|dashes, length| crate::dash::fit_pattern(dashes, length, false)))
}

/// callout.rs:`markdown_block`, over text whose project images `resolved_text` already rewrote.
fn markdown_block(renderer: &SVGRenderer, text: &str, content_width: f64, scope: &mut mdsvg::StyleScope) -> Result<Block, Diagnostic> {
    let rendered = renderer.render_content(&mdparse::parse(text), content_width, 0.0).map_err(crate::markdown_style::mdsvg_error)?;
    Ok(Block {
        nodes: mdsvg::indented_nodes(&rendered.elements),
        styles: mdsvg::indented_nodes(scope.style(&rendered.rules).as_slice()),
        height: rendered.height,
    })
}

/// `text` with each project image's destination
/// replaced by the `data:` URI its host supplies. The engine hashes, warns and parses this text.
/// The host reads every project image before it draws
/// (`project_images` raises `ERR-IMAGE-REF-UNRESOLVED` for one it cannot), so one missing here is the
/// host's broken contract. A rewrite that reshapes the markdown is `ERR-IMAGE-REF-UNRESOLVED`,
/// naming the first image, else the text's first 40 characters.
fn resolved_text(text: &str, images: &std::collections::BTreeMap<String, String>, id: &str) -> Result<String, Diagnostic> {
    mdparse::parser::rewrite_text_images(text, |url| {
        if !mdparse::types::is_local_image(url) {
            return Ok(url.to_string());
        }
        images.get(url).cloned().ok_or_else(|| diag::err_internal(format!("the callout image {url} reaches layout with no `data:` URI: the host's `project_images` raises ERR-IMAGE-REF-UNRESOLVED for an image it cannot read")))
    })
    .map_err(|err| match err {
        mdparse::parser::TextImageError::Resolve(refusal) => refusal,
        mdparse::parser::TextImageError::Reshaped(image) => diag::err_image_ref_unresolved(shortened_ref(image), "the image syntax could not be rewritten without changing other markdown")
            .with_sink_param("chart_id", id.into()),
    })
}

/// `file_refs.check_images_written_out`: ERR-IMAGE-REF-UNRESOLVED if `rendered`, the template filling of the markdown `authored`,
/// names a project image that `authored` does not write out (a path holding a template names no file until rendered).
fn check_images_written_out(authored: &str, rendered: &str) -> Result<(), Diagnostic> {
    const TEMPLATED_IMAGE: &str = "a project image path must be written out, not built by a template; to switch images, put {% if %} around whole images";
    if rendered == authored {
        return Ok(());
    }
    let parsed = mdparse::parse(authored);
    let written: Vec<&str> = mdparse::types::image_urls(&parsed).into_iter().filter(|url| mdparse::types::is_local_image(url) && !url.contains("{{") && !url.contains("{%")).collect();
    let filled = mdparse::parse(rendered);
    match mdparse::types::image_urls(&filled).into_iter().find(|url| mdparse::types::is_local_image(url) && !written.contains(url)) {
        Some(url) => Err(diag::err_image_ref_unresolved(url, TEMPLATED_IMAGE)),
        None => Ok(()),
    }
}

/// `image_assets._unresolved`: a `data:` ref is named by its header and size, never echoed whole.
fn shortened_ref(reference: String) -> String {
    if !reference.to_lowercase().starts_with("data:") {
        return reference;
    }
    let header = reference.split(',').next().unwrap_or_default();
    let kilobytes = (reference.chars().count() as f64 / 1024.0).round_ties_even().max(1.0);
    format!("{header},… ({kilobytes} KB)")
}

/// callout.rs:`compose`: `block` held to `lines` of `face`, with the warning a cut text earns.
fn capped(block: Block, face: &Face, lines: usize, id: &str, field: &str, text: &str, diagnostics: &mut Vec<Diagnostic>) -> (Block, f64) {
    let cap = lines as f64 * face.size * LINE_HEIGHT_RATIO;
    if block.height > cap {
        diagnostics.push(diag::warn_callout_text_truncated(id, field, text));
    }
    let height = block.height.min(cap);
    (block, height)
}

/// callout.rs:`insets_of`. The chrome between the card's edges and its `data_box`.
fn insets_of(data_box: &Rect, width: f64, bottom: f64) -> Insets {
    Insets { top: data_box.y, right: width - data_box.x - data_box.width, bottom, left: data_box.x }
}

/// The card at `width` (floored at the minimum card width): both texts laid out in the content
/// width. `book` holds the served faces.
pub fn plan(card: &CalloutCard, book: &FontBook, width: f64) -> Result<Plan, Diagnostic> {
    let style = card.style;
    let pad = &style.padding;
    let w = width.max(MIN_WIDTH);
    let content_width = (w - pad.left - pad.right).max(MIN_CONTENT_WIDTH);
    // The link color is the title's ink in both blocks.
    let link = &style.title.face.color;
    let mut diagnostics = Vec::new();
    // The message, then the title, are checked before either is drawn.
    check_images_written_out(&card.callout.authored.message, &card.callout.message)?;
    if let (Some(authored), Some(title)) = (&card.callout.authored.title, &card.callout.title) {
        check_images_written_out(authored, title)?;
    }
    // A marked callout's sign sits before its first text, the title or else the message, which wraps in what is left.
    let first = if card.callout.title.is_some() { &style.title } else { &style.message };
    let sign = card.callout.sign.map(|_| (first.face.size, first.face.size * (1.0 + SIGN_GAP)));
    let indent = sign.map_or(0.0, |(_, room)| room);
    let own = std::cell::RefCell::new(mdsvg::StyleScope::default());
    let scope = card.scope.unwrap_or(&own);
    let title_text = card.callout.title.as_deref().map(|text| resolved_text(text, card.images, card.id)).transpose()?;
    let title = match &title_text {
        Some(text) => {
            let renderer = markdown_renderer(book, style, &style.title, link)?;
            let block = markdown_block(&renderer, text, (content_width - indent).max(MIN_CONTENT_WIDTH), &mut scope.borrow_mut())?;
            Some(capped(block, &style.title.face, MAX_TITLE_LINES, card.id, "title", card.callout.title.as_deref().unwrap_or(text), &mut diagnostics))
        }
        None => None,
    };
    let message_text = resolved_text(&card.callout.message, card.images, card.id)?;
    let renderer = markdown_renderer(book, style, &style.message, link)?;
    let message_width = if title.is_some() { content_width } else { (content_width - indent).max(MIN_CONTENT_WIDTH) };
    let block = markdown_block(&renderer, &message_text, message_width, &mut scope.borrow_mut())?;
    let message = capped(block, &style.message.face, MAX_MESSAGE_LINES, card.id, "message", &card.callout.message, &mut diagnostics);
    let natural_height = content_height(pad, title.as_ref().map(|(_, height)| *height), style.section_gap, message.1).max(MIN_HEIGHT);
    Ok(Plan { width: w, content_width, title, message, sign, natural_height, title_text, message_text, diagnostics })
}

/// callout.rs:`compose`'s `natural_height` before its floor: the padding, the drawn title and its
/// gap, and the drawn message, summed left to right.
fn content_height(pad: &Padding, title: Option<f64>, section_gap: f64, message: f64) -> f64 {
    let (title_height, title_gap) = title.map_or((0.0, 0.0), |height| (height, section_gap));
    pad.top + pad.bottom + title_height + title_gap + message
}

/// callout.rs:541 (`callout_hash`): the clip ids' hash, an md5 over the callout's inputs.
fn clip_hash(card: &CalloutCard, plan: &Plan) -> String {
    let width = plan.width;
    let style = card.style;
    let number = legacy::hashed_number;
    legacy::callout_hash(&[
        plan.title_text.as_deref().unwrap_or(""),
        plan.message_text.as_str(),
        style.tone.as_str(),
        &number(width),
        &number(style.padding.left),
        &number(style.padding.right),
        &number(style.padding.top),
        &number(style.padding.bottom),
        &number(style.section_gap),
        style.title.face.family.as_str(),
        &number(style.title.face.size),
        &style.title.face.weight.hashed(),
        style.message.face.family.as_str(),
        &number(style.message.face.size),
        &style.message.face.weight.hashed(),
        style.title.face.color.as_str(),
        style.message.face.color.as_str(),
    ])
}

/// callout.rs:`block_nodes`: a block's group, its translation, its clip (`id` and size) when
/// the block is cut to its cap, with the block's `markdown` as plain words in a hover `<title>`, and
/// its authored-kind mark.
fn block_nodes(mut content: Vec<Node>, (x, y): (f64, f64), clip: Option<(String, f64, f64)>, markdown: &str, kind: Option<&str>) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut attrs = Attrs::new();
    if let Some((id, width, height)) = clip {
        let rect = Node::rect(Role::Chrome, (0.0, 0.0, width, height), Attrs::new());
        let clip_path = Node::new(Role::Chrome, Attrs::new().quick("id", &id), Shape::ClipPath(vec![rect]));
        nodes.push(Node::new(Role::Chrome, Attrs::new(), Shape::Defs(vec![clip_path])));
        attrs = attrs.quick("clip-path", format!("url(#{id})"));
        let words = mdparse::types::plain_text(&mdparse::parse(markdown));
        let hover = scene::Element { tag: "title".to_string(), attrs: Attrs::new(), children: vec![scene::Child::Text(scene::Chars::new(&words, scene::Escape::Attr))] };
        content.insert(0, Node::element(hover));
    }
    if let Some(kind) = kind {
        attrs = attrs.quick("data-authored-kind", kind);
    }
    nodes.push(Node::group(Role::Chrome, attrs, content).translate(x, y));
    nodes
}

/// The card as nodes: its root `<svg class="dbt-chart-callout">`, drawn in a slot `height` tall
/// (the plan's natural height or more: the contract refuses less).
pub fn draw(card: &CalloutCard, plan: Plan, height: f64) -> Vec<Node> {
    let style = card.style;
    let pad = &style.padding;
    let h = height;
    let hash = clip_hash(card, &plan);
    let content_width = plan.content_width;
    let clip = |prefix: &str, block: &Block, width: f64, drawn: f64| (block.height > drawn).then(|| (format!("{prefix}-clip-{hash}"), width, drawn));
    let mut children = vec![card_rect(&style.background, &style.border, plan.width, 0.0, h)];
    let band = match card.callout.sign {
        Some(CalloutSign::Warning) => Some(("warning", false)),
        Some(CalloutSign::Negative) => Some(("negative", true)),
        Some(CalloutSign::Info) | None => None,
    };
    if let Some((tone, all_sides)) = band {
        children.extend(hatch_band(style, plan.width, h, &hash, tone, all_sides));
    }
    let mut body = Vec::new();
    let mut current_y = pad.top;
    let indent = plan.sign.map_or(0.0, |(_, room)| room);
    // The first text wrapped in what its sign leaves, as `plan` laid it out.
    let beside_sign = (content_width - indent).max(MIN_CONTENT_WIDTH);
    let mut sign = card.callout.sign.zip(plan.sign);
    if let (Some((title, drawn)), Some(text)) = (plan.title, plan.title_text.as_deref()) {
        let clipped = clip("title", &title, beside_sign, drawn);
        children.extend(title.styles);
        let y = current_y + style.title.y_offset;
        body.extend(sign.take().map(|(kind, (size, _))| sign_node(kind, size, &style.title.face.color, (pad.left, y))));
        body.extend(block_nodes(title.nodes, (pad.left + indent, y), clipped, text, Some("title")));
        current_y += drawn + style.section_gap;
    }
    let (message, drawn) = plan.message;
    let (shift, width) = if sign.is_some() { (indent, beside_sign) } else { (0.0, content_width) };
    let clipped = clip("msg", &message, width, drawn);
    children.extend(message.styles);
    let y = current_y + style.message.y_offset;
    body.extend(sign.take().map(|(kind, (size, _))| sign_node(kind, size, &style.message.face.color, (pad.left, y))));
    body.extend(block_nodes(message.nodes, (pad.left + shift, y), clipped, &plan.message_text, None));
    children.extend(body);
    let extent = Extent { width: plan.width, height: h };
    vec![Node::new(Role::Chrome, Attrs::new().quick("class", "dbt-chart-callout"), Shape::Svg { extent, children })]
}

/// A toned callout's sign in `ink` on its text's first line, `size` its text's size, its left at `at`: the warning triangle for a
/// warning, an "i" in a circle for info, a filled octagon with a bar cut out of it for negative.
fn sign_node(kind: CalloutSign, size: f64, ink: &str, at: (f64, f64)) -> Node {
    let top = (size * LINE_HEIGHT_RATIO - size) / 2.0;
    let (tone, mark) = match kind {
        CalloutSign::Warning => ("warning", vec![crate::board::cut_marker::warning_triangle((0.0, top + size * CAP_BASELINE), size * CAP_HEIGHT, Attrs::new().set("fill", ink))]),
        CalloutSign::Negative => ("negative", vec![negative_octagon((0.0, (top + size * CAP_BASELINE).round()), (size * CAP_HEIGHT).ceil(), Attrs::new().set("fill", ink))]),
        CalloutSign::Info => {
            let line = (size / 12.0).max(1.0);
            let stem = size * 0.14;
            let mid = size / 2.0 - stem / 2.0;
            let solid = |(x, y, w, h): (f64, f64, f64, f64)| Node::rect(Role::Chrome, (x, top + y, w, h), Attrs::new().set("fill", ink));
            let outline = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", line);
            ("info", vec![Node::circle(Role::Chrome, (size / 2.0, top + size / 2.0), (size - line) / 2.0, outline), solid((mid, size * 0.22, stem, stem)), solid((mid, size * 0.44, stem, size * 0.34))])
        }
    };
    Node::group(Role::Chrome, Attrs::new().set("data-dbt-callout-sign", tone), mark).translate(at.0, at.1)
}

/// The negative sign, "no entry": a regular octagon `side` wide and tall standing on `baseline` from `x0`, with a bar cut out of its
/// middle (even-odd), so the ground shows through. The octagon's straight sides and the bar's edges sit on whole pixels: the bar is
/// 3/5 of the side wide and 1/5 tall, each nudged to the side's parity so it centers on a pixel edge.
fn negative_octagon((x0, baseline): (f64, f64), side: f64, attrs: Attrs) -> Node {
    let y0 = baseline - side;
    let cut = side / (2.0 + std::f64::consts::SQRT_2);
    let (x1, y1) = (x0 + side, baseline);
    let octagon = [(x0 + cut, y0), (x1 - cut, y0), (x1, y0 + cut), (x1, y1 - cut), (x1 - cut, y1), (x0 + cut, y1), (x0, y1 - cut), (x0, y0 + cut)];
    let centered = |share: f64| {
        let size = (side * share).round();
        if (side - size) % 2.0 == 0.0 { size } else { size + 1.0 }
    };
    let (w, h) = (centered(0.6), centered(0.2));
    let (bx, by) = (x0 + (side - w) / 2.0, y0 + (side - h) / 2.0);
    let outline = |path: PathData, points: &[(f64, f64)]| {
        let path = points.iter().enumerate().fold(path, |path, (i, &(x, y))| if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) });
        path.close()
    };
    let path = outline(outline(PathData::new(), &octagon), &[(bx, by), (bx + w, by), (bx + w, by + h), (bx, by + h)]);
    Node::path(Role::Chrome, path, attrs.set("fill-rule", "evenodd"))
}

/// A toned callout's band of the pattern ladder's diagonal hatch, inside the card's border, in the border's ink on the card's
/// ground, clipped to the card's inside: along the left edge, or, `all_sides`, one frame around all four, a single shape so the
/// stripes run straight through the corners.
fn hatch_band(style: &CalloutStyle, w: f64, h: f64, hash: &str, tone: &str, all_sides: bool) -> Vec<Node> {
    let (ladder, count) = BAND_LADDER;
    let step = &crate::pattern::library::shipped().ladders[ladder][count][0];
    let (ink, ground) = (style.border.color.as_str(), style.background.as_str());
    let (marks, under) = if step.step.inverse { (ground, ink) } else { (ink, ground) };
    let (tile_id, clip_id) = (format!("callout-hatch-{hash}"), format!("callout-band-clip-{hash}"));
    let tile = crate::pattern::tile_node(&tile_id, &tile_id, &step.step.tile, marks, under);
    let inner = style.border.width / 2.0;
    let rx = (style.border.radius - inner).max(0.0);
    let clip = Node::new(Role::Chrome, Attrs::new().quick("id", &clip_id), Shape::ClipPath(vec![Node::new(Role::Chrome, Attrs::new(), Shape::Rect { x: inner, y: inner, w: w - 2.0 * inner, h: h - 2.0 * inner, rx })]));
    let band = (inner, inner, BAND_W, h - 2.0 * inner);
    let attrs = Attrs::new().set("fill", format!("url(#{tile_id})")).set("clip-path", format!("url(#{clip_id})")).set("data-dbt-callout-band", tone);
    let band = if all_sides {
        let rect = |path: PathData, (x, y, w, h): (f64, f64, f64, f64)| path.move_to(x, y).line_to(x + w, y).line_to(x + w, y + h).line_to(x, y + h).close();
        let (outer, hole) = ((inner, inner, w - 2.0 * inner, h - 2.0 * inner), (inner + BAND_W, inner + BAND_W, w - 2.0 * (inner + BAND_W), h - 2.0 * (inner + BAND_W)));
        Node::path(Role::Chrome, rect(rect(PathData::new(), outer), hole), attrs.set("fill-rule", "evenodd"))
    } else {
        Node::rect(Role::Chrome, band, attrs)
    };
    vec![Node::new(Role::Chrome, Attrs::new(), Shape::Defs(vec![tile, clip])), band]
}

impl Family for CalloutCard<'_> {
    type Decisions = Plan;

    fn layout(&self, c: &Constraints<Plan>, book: &FontBook) -> Result<Layout<Plan>, Diagnostic> {
        c.refuse_unhonored("a callout")?;
        let (plan, diagnostics) = c.decided(|| {
            let mut plan = plan(self, book, c.width)?;
            let diagnostics = std::mem::take(&mut plan.diagnostics);
            Ok((plan, diagnostics))
        })?;
        let height = c.height.resolve(self.id, plan.natural_height, plan.natural_height)?;
        let pad = &self.style.padding;
        let data_box = Rect { x: pad.left, y: pad.top, width: plan.content_width, height: height - pad.top - pad.bottom };
        let insets = insets_of(&data_box, plan.width, pad.bottom);
        let nodes = draw(self, plan.clone(), height);
        Ok(Layout { nodes, data_box, insets, min_height: plan.natural_height, title: None, decisions: plan, diagnostics })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Python: `f"{ref.partition(',')[0]},… ({max(1, round(len(ref) / 1024))} KB)"`; `round` ties to even.
    #[test]
    fn a_data_ref_is_named_by_its_header_and_size() {
        assert_eq!(shortened_ref("/img/logo.png".into()), "/img/logo.png");
        assert_eq!(shortened_ref("DATA:image/png;base64,AAAA".into()), "DATA:image/png;base64,… (1 KB)");
        let at = |len: usize| shortened_ref(format!("data:image/png,{}", "A".repeat(len - 15)));
        assert_eq!(at(1536), "data:image/png,… (2 KB)");
        assert_eq!(at(2560), "data:image/png,… (2 KB)");
        assert_eq!(at(3072), "data:image/png,… (3 KB)");
    }

    #[test]
    fn the_content_height_sums_left_to_right() {
        let (top, bottom, title, gap, message) = (12.047730434552244, 27.538651292631567, 48.25813012527192, 16.00904702991617, 96.55198851922388);
        // `compose` sums these left to right; these
        // values tell that order from a title grouped with its gap.
        assert_ne!(top + bottom + title + gap + message, top + bottom + (title + gap) + message);
        let pad = Padding { top, bottom, left: 0.0, right: 0.0 };
        assert_eq!(content_height(&pad, Some(title), gap, message), top + bottom + title + gap + message);
        assert_eq!(content_height(&pad, None, gap, message), top + bottom + 0.0 + 0.0 + message);
    }
}
