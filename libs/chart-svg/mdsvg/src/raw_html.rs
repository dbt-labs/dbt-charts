//! `renderer.py::_sanitize_html` and `_XhtmlSerializer`: a raw HTML block under `allow_raw_html=True`, cleaned
//! by the same ammonia that nh3 binds (pinned to the version the Python lockfile's nh3 was built with, so the
//! allowlist walk is the same parser) and re-written as the well-formed XHTML a `<foreignObject>` holds.

use std::collections::{HashMap, HashSet};

use scene::{Attrs, Chars, Child, Element, Escape};

/// `_SAFE_LINK_SCHEMES`.
const SAFE_LINK_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// `_HTML_ALLOWED_TAGS`.
const ALLOWED_TAGS: [&str; 63] = [
    "div", "span", "section", "article", "aside", "header", "footer", "main", "nav", "details", "summary", "h1", "h2", "h3", "h4", "h5", "h6", "p",
    "a", "strong", "b", "em", "i", "u", "s", "del", "ins", "mark", "small", "sub", "sup", "abbr", "cite", "code", "kbd", "samp", "var", "time", "q",
    "br", "wbr", "ul", "ol", "li", "dl", "dt", "dd", "table", "caption", "thead", "tbody", "tfoot", "tr", "th", "td", "colgroup", "col", "img",
    "figure", "figcaption", "pre", "blockquote", "hr",
];

/// `_HTML_ALLOWED_ATTRIBUTES`; `"*"` is every tag's.
const ALLOWED_ATTRIBUTES: [(&str, &[&str]); 11] = [
    ("*", &["class", "id", "style", "title", "lang", "dir"]),
    ("a", &["href", "target"]),
    ("img", &["src", "alt", "width", "height", "loading"]),
    ("th", &["scope", "colspan", "rowspan"]),
    ("td", &["colspan", "rowspan"]),
    ("col", &["span"]),
    ("colgroup", &["span"]),
    ("time", &["datetime"]),
    ("abbr", &["title"]),
    ("blockquote", &["cite"]),
    ("q", &["cite"]),
];

/// `_XHTML_VOID_ELEMENTS`.
const VOID_ELEMENTS: [&str; 5] = ["br", "wbr", "hr", "img", "col"];

/// The markup `_sanitize_html` returns for `raw`, as the children of the `<div>` that wraps it, and the number of
/// lines it spans (`sanitized.count("\n") + 1`).
pub fn sanitize(raw: &str) -> Result<(Vec<Child>, usize), String> {
    let mut attributes: HashMap<&str, HashSet<&str>> = ALLOWED_ATTRIBUTES.iter().map(|(tag, names)| (*tag, names.iter().copied().collect())).collect();
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .tags(ALLOWED_TAGS.iter().copied().collect())
        .generic_attributes(attributes.remove("*").unwrap_or_default())
        .tag_attributes(attributes)
        .url_schemes(SAFE_LINK_SCHEMES.iter().copied().collect())
        .link_rel(Some("noopener noreferrer"));
    serialize(&cleaner.clean(raw).to_string())
}

/// `_XhtmlSerializer` over ammonia's output: that serializer writes only `name="value"` attributes and escapes only
/// `&`, `<`, `>`, `"` and U+00A0 (as `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&nbsp;`), so anything else is a parser this does not model.
fn serialize(html: &str) -> Result<(Vec<Child>, usize), String> {
    let mut open: Vec<Element> = Vec::new();
    let mut top: Vec<Child> = Vec::new();
    let mut lines = 1;
    let mut rest = html;
    while !rest.is_empty() {
        let (child, tail) = match rest.strip_prefix('<') {
            Some(tag) => {
                let (inside, tail) = tag.split_once('>').ok_or("mdsvg-rs: ammonia wrote an unterminated tag")?;
                if let Some(name) = inside.strip_prefix('/') {
                    let element = open.pop().ok_or("mdsvg-rs: ammonia closed a tag it did not open")?;
                    if element.tag != name {
                        return Err(format!("mdsvg-rs: ammonia closed <{name}> over <{}>", element.tag));
                    }
                    (Some(finished(element)), tail)
                } else {
                    let element = start_tag(inside)?;
                    if VOID_ELEMENTS.contains(&element.tag.as_str()) {
                        (Some(Child::Element(element)), tail)
                    } else {
                        open.push(element);
                        (None, tail)
                    }
                }
            }
            None => {
                let (text, tail) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
                lines += text.matches("\n").count();
                (Some(Child::Text(Chars::new(unescape(text)?, Escape::Attr))), tail)
            }
        };
        if let Some(child) = child {
            match open.last_mut() {
                Some(parent) => parent.children.push(child),
                None => top.push(child),
            }
        }
        rest = tail;
    }
    if !open.is_empty() {
        return Err("mdsvg-rs: ammonia left a tag open".into());
    }
    Ok((top, lines))
}

/// A closed element; one with no children still prints an end tag, as the serializer writes it.
fn finished(mut element: Element) -> Child {
    if element.children.is_empty() {
        element.children.push(Child::Text(Chars::new("", Escape::Attr)));
    }
    Child::Element(element)
}

fn start_tag(inside: &str) -> Result<Element, String> {
    let (name, mut rest) = inside.split_once(' ').unwrap_or((inside, ""));
    let mut attrs = Attrs::new();
    while !rest.is_empty() {
        let (key, tail) = rest.split_once("=\"").ok_or_else(|| format!("mdsvg-rs: ammonia wrote an attribute that is not name=\"value\" in <{inside}>"))?;
        let (value, tail) = tail.split_once('"').ok_or("mdsvg-rs: ammonia wrote an unterminated attribute value")?;
        attrs = attrs.set(key.to_string(), unescape(value)?);
        rest = tail.strip_prefix(' ').unwrap_or(tail);
    }
    Ok(Element { tag: name.to_string(), attrs, children: Vec::new() })
}

/// `HTMLParser(convert_charrefs=True)`'s decoding of the references ammonia writes.
fn unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let (name, tail) = after.split_once(';').ok_or("mdsvg-rs: ammonia wrote a bare ampersand")?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "nbsp" => '\u{a0}',
            other => return Err(format!("mdsvg-rs: ammonia wrote the reference &{other}; that this does not decode")),
        });
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}
