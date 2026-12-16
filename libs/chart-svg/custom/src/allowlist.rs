//! The SVG allowlist: a template's output is checked against it and refused whole on the first
//! violation; nothing is stripped. What ships is the checked tree serialized again, never the
//! template's own string: XML and HTML disagree about comments, processing instructions and
//! attribute-name case, so a string that passes an XML check can still carry live markup to a
//! browser.

use crate::svg::attr_name;
use std::sync::OnceLock;

use regex::Regex;
use scene::{Attrs, Chars, Child, Element, Escape, Node, Shape};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// Marks a null the template printed. Text keeps the Python-style `None`; an
/// attribute carrying the mark is refused, because a geometry or width the
/// renderer cannot read is dropped silently.
pub const NULL_MARK: char = '\u{E000}';

/// Elements nested deeper than this fail the chart: the serializer recurses
/// once per level, and a template can nest without bound.
const MAX_DEPTH: usize = 64;

/// Attributes a browser reads as a color (the hover runtime pastes `fill` and
/// `stroke` into its tooltip markup), so their values are held to a color
/// grammar: a name, hex, a color function, `none`, `currentColor`, `url(#id)`.
const PAINT_ATTRIBUTES: &[&str] = &[
    "fill",
    "stroke",
    "stop-color",
    "flood-color",
    "lighting-color",
    "color",
];

/// Elements a template may emit. `a` carries only an `http`, `https`,
/// `mailto` or board-path href (`checked_attribute`); `script`,
/// `foreignObject`, `style`, `image` and the animation elements are out.
const ALLOWED_ELEMENTS: &[&str] = &[
    "a",
    "g",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "path",
    "text",
    "tspan",
    "textPath",
    "defs",
    "linearGradient",
    "radialGradient",
    "stop",
    "pattern",
    "clipPath",
    "mask",
    "marker",
    "symbol",
    "use",
    "title",
    "desc",
];

fn markup_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?P<comment><!--)|(?P<pi><\?)|(?P<cdata><!\[CDATA\[)|<!\s*(?P<declaration>DOCTYPE|ENTITY)")
            .expect("static regex")
    })
}

fn url_call_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)url\(").expect("static regex"))
}

fn local_url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r##"(?i)url\(\s*(?:#[^)'"\s]+|'#[^)'"\s]+'|"#[^)'"\s]+")\s*\)"##)
            .expect("static regex")
    })
}

/// CSS functions besides `url()` that fetch: `image-set()` and its prefixed
/// form, `cross-fade()`, `image()`, `element()`, `src()`.
fn css_fetch_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(-webkit-image-set|image-set|cross-fade|image|element|src)\s*\(")
            .expect("static regex")
    })
}

/// A color as CSS writes one: a keyword, `#hex`, a color function, or
/// `url(#id)` (checked separately). No quotes, angle brackets, `&` or `;`.
fn paint_value_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_#.,%()/\s+-]*$").expect("static regex"))
}

fn javascript_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)j\s*a\s*v\s*a\s*s\s*c\s*r\s*i\s*p\s*t\s*:").expect("static regex")
    })
}

/// `content` as its checked tree, or the first violation.
/// `content` is what goes inside the root `<svg>`: any number of siblings.
pub fn checked_svg_content(content: &str) -> Result<Vec<Child>, String> {
    if let Some(markup) = markup_re().captures(content) {
        if let Some(declaration) = markup.name("declaration") {
            return Err(format!(
                "<!{} is not allowed",
                declaration.as_str().to_uppercase()
            ));
        }
        let kind = if markup.name("comment").is_some() {
            "a comment"
        } else if markup.name("pi").is_some() {
            "a processing instruction"
        } else {
            "a CDATA section"
        };
        return Err(format!("{kind} ({:?}) is not allowed", &markup[0]));
    }
    if let Some(depth) = nesting_past(content, MAX_DEPTH) {
        return Err(format!(
            "elements nested {depth} deep; the limit is {MAX_DEPTH} levels"
        ));
    }
    let wrapped = format!("<root xmlns=\"{SVG_NS}\" xmlns:xlink=\"{XLINK_NS}\">{content}</root>");
    let doc = roxmltree::Document::parse(&wrapped)
        .map_err(|e| format!("output is not well-formed XML: {e}"))?;
    serialize_children(doc.root_element(), 0)
}

/// The first nesting depth past `limit` that a scan of the tags finds, before
/// the parser ever sees the text. roxmltree recurses per level, so a deep
/// enough document overflows the stack of the process that parses it: this
/// scan is the law, not a fast path. Every tag that is not a closing or
/// self-closing one counts as a level, whatever its name starts with, and a
/// tag ends at the first `>` outside a quoted attribute value. Comments,
/// CDATA, processing instructions and declarations are refused before it
/// runs, so no other `<` or `>` can hide a tag.
fn nesting_past(content: &str, limit: usize) -> Option<usize> {
    let mut depth: usize = 0;
    let mut rest = content;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let mut quote = None;
        let Some(end) = rest.find(|c: char| match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                false
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                false
            }
            None => c == '>',
        }) else {
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if tag.starts_with('/') {
            depth = depth.saturating_sub(1);
        } else if !tag.ends_with('/') {
            depth += 1;
            if depth > limit {
                return Some(depth);
            }
        }
    }
    None
}

fn serialize_children(parent: roxmltree::Node<'_, '_>, depth: usize) -> Result<Vec<Child>, String> {
    let mut children = Vec::new();
    for child in parent.children() {
        if child.is_element() {
            children.push(Child::Element(serialize(child, depth + 1)?));
        } else if child.is_text() {
            let text = child.text().unwrap_or("").replace(NULL_MARK, "");
            children.push(Child::Text(Chars::new(&text, Escape::Attr)));
        } else {
            return Err("a comment or processing instruction is not allowed".to_string());
        }
    }
    Ok(children)
}

fn serialize(element: roxmltree::Node<'_, '_>, depth: usize) -> Result<Element, String> {
    let name = element.tag_name().name();
    if element.tag_name().namespace() != Some(SVG_NS) || !ALLOWED_ELEMENTS.contains(&name) {
        return Err(format!("<{name}> is not an allowed element"));
    }
    if depth > MAX_DEPTH {
        return Err(format!("<{name}> is nested deeper than {MAX_DEPTH} levels"));
    }
    let mut attrs = Attrs::new();
    let mut seen: Vec<&str> = Vec::new();
    for attribute in element.attributes() {
        let out_name = checked_attribute(
            name,
            attribute.namespace(),
            attribute.name(),
            attribute.value(),
        )?;
        let out_name = attr_name(out_name)?;
        if seen.contains(&out_name) {
            return Err(format!("attribute {out_name:?} appears twice on <{name}>"));
        }
        seen.push(out_name);
        attrs = attrs.set(out_name.to_string(), attribute.value());
    }
    Ok(Element {
        tag: name.to_string(),
        attrs,
        children: serialize_children(element, depth)?,
    })
}

/// The attribute's output name, or the violation that refuses it.
fn checked_attribute<'a>(
    element: &str,
    namespace: Option<&str>,
    local: &'a str,
    value: &str,
) -> Result<&'a str, String> {
    let site = format!("{local:?} on <{element}>");
    // HTML lowercases attribute names, so every name check is case-blind.
    let lowered = local.to_lowercase();
    match namespace {
        None | Some("") => {}
        Some(XLINK_NS) if lowered == "href" => {}
        Some(_) => return Err(format!("namespaced attribute {site} is not allowed")),
    }
    if value.contains(NULL_MARK) {
        return Err(format!("a null was interpolated into {site}"));
    }
    if lowered.starts_with("on") {
        return Err(format!("event attribute {site} is not allowed"));
    }
    // The board's own markup is what the host runtimes read: a role, an
    // aria-label the hover runtime parses, a `data-dbt-*` hook, a `role-*` or
    // `dbt-*` class. A template may not speak as the board.
    if lowered == "role" || lowered.starts_with("aria-") || lowered.starts_with("data-") {
        return Err(format!(
            "attribute {site} is reserved for the board's own markup"
        ));
    }
    if lowered == "class"
        && value
            .split_whitespace()
            .any(|token| token.starts_with("role-") || token.starts_with("dbt-"))
    {
        return Err(format!(
            "class {value:?} on <{element}> uses a prefix reserved for the board's own markup (role-, dbt-)"
        ));
    }
    if lowered == "id" && value.starts_with("dbt-") {
        return Err(format!(
            "id {value:?} on <{element}> uses a prefix reserved for the board's own markup (dbt-)"
        ));
    }
    if lowered == "href" {
        if element == "a" {
            bind::links::checked_href(value).map_err(|_| {
                format!(
                    "href {value:?} on <a> must be a board path or an http, https or mailto URL"
                )
            })?;
        } else if !value.starts_with('#') {
            return Err(format!(
                "href {value:?} on <{element}> must be a #id reference"
            ));
        }
    }
    if javascript_re().is_match(value) {
        return Err(format!("javascript: in {site} is not allowed"));
    }
    if value.contains('\\') {
        return Err(format!("a backslash (CSS escape) in {site} is not allowed"));
    }
    if let Some(fetch) = css_fetch_re().captures(value) {
        return Err(format!("{}() in {site} is not allowed", &fetch[1]));
    }
    if url_call_re().find_iter(value).count() != local_url_re().find_iter(value).count() {
        return Err(format!("url() in {site} must be url(#id)"));
    }
    if PAINT_ATTRIBUTES.contains(&lowered.as_str()) && !paint_value_re().is_match(value) {
        return Err(format!(
            "paint attribute {site} must be a color, none, currentColor or url(#id), got {value:?}"
        ));
    }
    Ok(if lowered == "href" { "href" } else { local })
}

/// A later placement of the chart renames every id its template defines, and every `#id` the
/// template references (`href`, `url(#id)` and its quoted forms), so the two placements' defs
/// stay apart in the one document `url(#id)` resolves against. The first placement keeps its ids.
pub fn scope_template_ids(children: Vec<Node>, suffix: &str) -> Vec<Node> {
    if suffix.is_empty() {
        return children;
    }
    fn scope_attrs(attrs: &Attrs, suffix: &str) -> Attrs {
        static URL: OnceLock<Regex> = OnceLock::new();
        let url = URL.get_or_init(|| {
            Regex::new(r##"(?i)url\(\s*(['"]?)#([^)'"\s]+)(['"]?)\s*\)"##).expect("static regex")
        });
        attrs.iter().fold(Attrs::new(), |scoped, (name, value, _)| {
            let text = value.as_text().expect("a template attribute is text");
            let text = match name {
                "id" => format!("{text}{suffix}"),
                "href" if text.starts_with('#') => format!("{text}{suffix}"),
                // A pattern `pattern_for` handed out is the engine's, unique per placement already.
                _ => url
                    .replace_all(text, |c: &regex::Captures| match c[2].starts_with("dbt-pat-") {
                        true => c[0].to_string(),
                        false => format!("url({}#{}{suffix}{})", &c[1], &c[2], &c[3]),
                    })
                    .into_owned(),
            };
            scoped.set(name.to_string(), text)
        })
    }
    fn scope_element(element: Element, suffix: &str) -> Element {
        Element {
            tag: element.tag,
            attrs: scope_attrs(&element.attrs, suffix),
            children: element
                .children
                .into_iter()
                .map(|child| match child {
                    Child::Element(inner) => Child::Element(scope_element(inner, suffix)),
                    text => text,
                })
                .collect(),
        }
    }
    children
        .into_iter()
        .map(|node| match node.shape {
            Shape::Element(element) => Node::element(scope_element(element, suffix)),
            _ => node,
        })
        .collect()
}
