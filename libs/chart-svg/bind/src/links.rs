//! Where the host serves boards, so an authored board path becomes the URL its host answers
//! (`board_links.resolve_href`).

use board_model::board::{items, Board, BoardBody, LayoutItem};
use board_model::ids::ItemId;
use board_model::variable::InputType;
use board_model::chart::ChartLink;
use board_model::primitives::{LinkOpen, LinkSpec};
use diagnostic::{diag, Diagnostic};
use model_core::{Engine, Tri};
use serde::Deserialize;

use crate::bound::Href;
use crate::run::RunResult;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LinkContext {
    pub root: String,
    pub current_board_slug: String,
    pub origin: String,
}

const PASSTHROUGH_PREFIXES: &[&str] =
    &["http://", "https://", "mailto:", "#", "?", "command:", "cursor://", "vscode://", "file://"];
const BOARD_SUFFIXES: &[&str] = &[".yml", ".yaml", ".md", ".markdown"];

/// The scheme a browser navigates `href` with, `None` when relative. WHATWG parsing strips leading
/// C0 controls and spaces (U+0000-U+0020) and removes tab, LF and CR anywhere before the scheme is
/// read, and folds case (the scheme is `[a-z][a-z0-9+.\-]*(?=:)`).
pub fn link_scheme(href: &str) -> Option<String> {
    let normalized: String = href
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect::<String>()
        .to_lowercase();
    let mut chars = normalized.char_indices();
    if !chars.next().is_some_and(|(_, c)| c.is_ascii_lowercase()) {
        return None;
    }
    let end = chars
        .find(|&(_, c)| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '.' | '-')))
        .map_or(normalized.len(), |(i, _)| i);
    normalized[end..].starts_with(':').then(|| normalized[..end].to_string())
}

/// `svg_utils.checked_href`: `href` unchanged when it has no scheme or an
/// `http`, `https` or `mailto` one, else `ERR-LINK-SCHEME-UNSAFE-AT-RENDER` naming
/// the href and its scheme. Every href sink re-validates here, whatever compile-time validation saw.
pub fn checked_href(href: &str) -> Result<&str, Diagnostic> {
    match link_scheme(href) {
        Some(scheme) if !matches!(scheme.as_str(), "http" | "https" | "mailto") => Err(diag::err_link_scheme_unsafe_at_render(href, scheme)),
        _ => Ok(href),
    }
}

/// Python's `posixpath.normpath` for a relative path.
fn normpath(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() { ".".to_string() } else { parts.join("/") }
}

impl LinkContext {
    /// The shape `board_links.LinkContext` enforces: a root that starts with `/` and does not end
    /// with one (or is empty), an origin with no trailing `/`.
    pub fn check(&self) -> Result<(), String> {
        if !(self.root.is_empty() || self.root.starts_with('/') && !self.root.ends_with('/')) {
            return Err(format!("root {:?} must be empty or start with `/` and not end with one", self.root));
        }
        if self.origin.ends_with('/') {
            return Err(format!("origin {:?} must not end with `/`", self.origin));
        }
        Ok(())
    }

    /// External URLs, `mailto:`, fragments and query-only links pass through; a board path maps
    /// to `{origin}{root}/{slug}` (a root-relative one from the author namespace, a relative one
    /// against the linking board's directory), authored `.yml`/`.md` sugar dropped.
    pub fn resolve(&self, href: &str) -> String {
        if PASSTHROUGH_PREFIXES.iter().any(|p| href.starts_with(p)) {
            return href.to_string();
        }
        let (rest, fragment) = href.split_once('#').unwrap_or((href, ""));
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut resolved = if let Some(root_relative) = path.strip_prefix('/') {
            root_relative.trim_start_matches('/').to_string()
        } else {
            let board_dir = self.current_board_slug.rsplit_once('/').map_or("", |(dir, _)| dir);
            let joined = if board_dir.is_empty() { normpath(path) } else { normpath(&format!("{board_dir}/{path}")) };
            if joined.starts_with("..") { joined.trim_start_matches(['.', '/']).to_string() } else { joined }
        };
        if let Some(stem) = BOARD_SUFFIXES.iter().find_map(|suffix| resolved.strip_suffix(suffix)) {
            resolved = stem.to_string();
        }
        let slug = resolved.trim_end_matches('/');
        let mut url = if !slug.is_empty() {
            format!("{}/{slug}", self.root)
        } else if !self.root.is_empty() {
            format!("{}/", self.root)
        } else {
            "/".to_string()
        };
        if !query.is_empty() {
            url = format!("{url}?{query}");
        }
        if !self.origin.is_empty() {
            url = format!("{}{url}", self.origin);
        }
        if fragment.is_empty() { url } else { format!("{url}#{fragment}") }
    }
}

/// `board_links.rewrite_board_links`: every markdown `[text](href)` (never an image) goes through
/// [`LinkContext::resolve`], and, when the host serves under a root, so does each root-relative
/// `<a href="/…">`. No context leaves the text as written.
pub fn rewrite_board_links(markdown: &str, context: Option<&LinkContext>) -> String {
    use std::sync::LazyLock;
    static MARKDOWN_LINK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\[([^\]]*)\]\(([^)]+)\)").expect("a constant pattern"));
    static RAW_ANCHOR: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)(<a\s[^>]*href=")(/[^"]*)""#).expect("a constant pattern"));
    let Some(context) = context else { return markdown.to_string() };
    let mut rewritten = String::with_capacity(markdown.len());
    let mut copied = 0;
    let mut from = 0;
    // Python's `(?<!!)` lookbehind: a match after `!` is an image, and the scan resumes one character on.
    while let Some(found) = MARKDOWN_LINK.captures_at(markdown, from) {
        let whole = found.get(0).expect("group 0");
        if markdown[..whole.start()].ends_with('!') {
            from = whole.start() + markdown[whole.start()..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        rewritten.push_str(&markdown[copied..whole.start()]);
        rewritten.push_str(&format!("[{}]({})", &found[1], context.resolve(&found[2])));
        copied = whole.end();
        from = whole.end();
    }
    rewritten.push_str(&markdown[copied..]);
    if context.root.is_empty() {
        return rewritten;
    }
    RAW_ANCHOR.replace_all(&rewritten, |anchor: &regex::Captures| format!("{}{}\"", &anchor[1], context.resolve(&anchor[2]))).into_owned()
}

/// The link the host resolved for the chart `public_id` at run time (`RunResult::automatic_links`),
/// as its template; `None` when it has none.
pub fn automatic<'a>(run: &'a RunResult, public_id: &str) -> Option<&'a str> {
    run.automatic_links.get(public_id).map(String::as_str)
}

/// A chart's `link`: its template and how it opens, the href left to the family to expand
/// (a KPI's is its href as authored, a table's or pie's carries the row's placeholders). A chart that
/// authors no `link:` takes the host's `automatic` one (`automatic`), so every family reads the pair the
/// same way; `link: false` (`ChartLink::Off`) turns both off.
pub fn chart_link<'a>(link: Option<&'a ChartLink>, automatic: Option<&'a str>, board: &Board) -> Result<Option<(&'a str, LinkOpen)>, Diagnostic> {
    match link {
        None => Ok(automatic.map(|template| (template, link_open(None, template, board)))),
        Some(ChartLink::Off) => Ok(None),
        Some(ChartLink::On(spec)) => spec_link(spec, board).map(Some),
    }
}

/// A `link` value as authored, a bare URL or a `{url, open}` block: its template and how it opens.
pub fn spec_link<'a>(spec: &'a LinkSpec, board: &Board) -> Result<(&'a str, LinkOpen), Diagnostic> {
    let (template, own) = match spec {
        LinkSpec::Url(url) => (url.as_str(), None),
        LinkSpec::Block(block) => {
            let Some(url) = block.url.as_deref() else {
                return Err(diag::err_internal("a `link` block reaches bind with no `url`"));
            };
            (url, match block.open { Tri::Value(open) => Some(open), Tri::Unset | Tri::Null => None })
        }
    };
    Ok((template, link_open(own, template, board)))
}

/// The `open` a chart's own `link:` block authors, if any: the board's default and a query-only template's page are not it.
pub fn authored_open(link: Option<&ChartLink>) -> Option<LinkOpen> {
    match link {
        Some(ChartLink::On(LinkSpec::Block(block))) => match block.open {
            Tri::Value(open) => Some(open),
            Tri::Unset | Tri::Null => None,
        },
        _ => None,
    }
}

/// `split_link`: the link's own `open`, else a query-only `?var=` template updates the board in
/// place as a page, else the board's `links.open` (a page when the board sets none). It reads the
/// authored template, never an expanded href.
pub fn link_open(own: Option<LinkOpen>, template: &str, board: &Board) -> LinkOpen {
    match own {
        Some(open) => open,
        None if template.starts_with('?') => LinkOpen::Page,
        None => board.links.as_ref().map_or(LinkOpen::Page, |links| links.open),
    }
}

/// An expanded href as the host serves it: resolved in the host's link context when it has one,
/// drawn as authored when it has none (a render with no public URL), its scheme checked.
pub fn resolve(raw: &str, run: &RunResult) -> Result<Href, Diagnostic> {
    match &run.env.link_context {
        Some(context) => Href::new(&context.resolve(raw)),
        None => Href::new(raw),
    }
}

/// Python's `urllib.parse.quote_plus` with the default (empty) `safe` set: the RFC 3986 unreserved
/// bytes pass, a space becomes `+`, every other byte percent-encodes.
pub fn quote_plus(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(char::from(byte)),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(root: &str, slug: &str, origin: &str) -> LinkContext {
        LinkContext { root: root.into(), current_board_slug: slug.into(), origin: origin.into() }
    }

    /// Expected values are `board_links.rewrite_board_links`' own output.
    #[test]
    fn board_links_in_text_are_rewritten_as_recorded() {
        let text = "see [orders](/sales/orders) and [rel](../ops/x.yml?a=1#f) ![img](/pic.png) [ext](https://e.com) [q](?v=1) [h](#top)";
        let anchors = r#"<a class="x" href="/sales/orders">o</a> <A href="/b">x</A> <a href="https://e.com">e</a>"#;
        let table = [
            (at("/b", "sales/overview", ""), text, "see [orders](/b/sales/orders) and [rel](/b/ops/x?a=1#f) ![img](/pic.png) [ext](https://e.com) [q](?v=1) [h](#top)"),
            (at("/b", "sales/overview", ""), anchors, r#"<a class="x" href="/b/sales/orders">o</a> <A href="/b/b">x</A> <a href="https://e.com">e</a>"#),
            (at("", "sales/overview", ""), anchors, anchors),
            (at("/b", "sales/overview", ""), "![a [b](c)", "![a [b](/b/sales/c)"),
            (at("/b", "sales/overview", ""), "[]( /sp ) [t](/a/) [u](/)", "[](/b/sales/ /sp ) [t](/b/a) [u](/b/)"),
            (at("/org/p/d", "a/b/c", "https://x.io"), "[o](/sales/orders)", "[o](https://x.io/org/p/d/sales/orders)"),
        ];
        for (context, input, want) in table {
            assert_eq!(rewrite_board_links(input, Some(&context)), want, "{input}");
        }
        assert_eq!(rewrite_board_links(text, None), text);
    }

    #[test]
    fn quote_plus_encodes_as_python_does() {
        assert_eq!(quote_plus("a b&c=d/é~_.-"), "a+b%26c%3Dd%2F%C3%A9~_.-");
    }

    #[test]
    fn external_and_query_only_links_pass_through() {
        let ctx = at("/b", "sales/overview", "");
        for href in ["https://x.com/a", "mailto:a@b.c", "#top", "?q=1"] {
            assert_eq!(ctx.resolve(href), href);
        }
    }

    #[test]
    fn a_relative_path_resolves_against_the_linking_boards_directory() {
        let ctx = at("", "zendesk/tickets/list", "");
        assert_eq!(ctx.resolve("../orders/detail.md"), "/zendesk/orders/detail");
        assert_eq!(ctx.resolve("../../../../x"), "/x");
    }

    #[test]
    fn a_context_with_a_malformed_root_or_origin_is_rejected() {
        assert!(at("/b", "a", "https://h.io").check().is_ok());
        assert!(at("b", "a", "").check().is_err());
        assert!(at("/b/", "a", "").check().is_err());
        assert!(at("", "a", "https://h.io/").check().is_err());
    }

    #[test]
    fn a_board_path_lands_under_the_root_and_the_origin() {
        assert_eq!(at("/b", "sales/overview", "").resolve("/ops/health.yml"), "/b/ops/health");
        assert_eq!(at("/b", "sales/overview", "https://h.io").resolve("detail?id=3#x"), "https://h.io/b/sales/detail?id=3#x");
        assert_eq!(at("", "a", "").resolve("/"), "/");
    }
}

/// The channels a mark's link placeholder reads before the row's own columns, and the one shape
/// (`?name={{ channel }}`) that sets a board variable.
pub const MARK_CHANNELS: &[&str] = &["x", "y", "color", "theta"];

/// A link template's law: each `{{ name }}` placeholder becomes `value(name)` percent-encoded;
/// a `{{` that opens no placeholder stays literal and is retried one
/// character later, so `{{ {{ x }}` still fills its inner placeholder. `value` decides what a name
/// reads: a channel, else the row's column of that name.
pub fn expand_channels<E>(template: &str, mut value: impl FnMut(&str) -> Result<String, E>) -> Result<String, E> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        match placeholder_at(&rest[open..]) {
            Some((name, len)) => {
                out.push_str(&rest[..open]);
                out.push_str(&vega_encode_field(&value(name)?));
                rest = &rest[open + len..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// `\{\{\s*(\w+)\s*\}\}` anchored at the start of `s`, `\w` and `\s` per Python's `re`: the name
/// and the match's byte length.
pub fn placeholder_at(s: &str) -> Option<(&str, usize)> {
    let inner = s.strip_prefix("{{")?.trim_start_matches(d3rs::py_str::is_py_space);
    let end = inner.find(|c: char| !d3rs::py_str::is_py_word(c)).unwrap_or(inner.len());
    let tail = inner[end..].trim_start_matches(d3rs::py_str::is_py_space).strip_prefix("}}")?;
    (end > 0).then(|| (&inner[..end], s.len() - tail.len()))
}

/// The row's `column` as a link prints it; a column the row lacks is refused, never left as text.
pub fn row_column(row: &serde_json::Map<String, serde_json::Value>, column: &str) -> Result<String, Diagnostic> {
    match row_cell(row, column)? {
        Some(value) => js_string(Some(value)),
        None => Err(diag::err_link_placeholder_unknown(column)),
    }
}

/// The row's cell of the column a placeholder names, in the spelling the row has it (`match_column`).
pub fn row_cell<'a>(row: &'a serde_json::Map<String, serde_json::Value>, column: &str) -> Result<Option<&'a serde_json::Value>, Diagnostic> {
    let columns: Vec<&str> = row.keys().map(String::as_str).collect();
    Ok(crate::column_refs::match_column(column, &columns, &format!("link placeholder {}", diagnostic::py_str_repr(column)))?.and_then(|spelled| row.get(spelled)))
}

/// The refusal for a placeholder naming neither a channel the chart encodes nor a column of its row.
pub fn unknown_placeholder(name: &str) -> String {
    format!("link placeholder '{{{{ {name} }}}}' names no channel the chart encodes and no column of its query")
}

/// The replace chain (`click_interactivity`): the ASCII delimiters that corrupt
/// a `?col=value` query string, `%` first so no later `%XX` is escaped again. Non-ASCII passes
/// through; a browser encodes it on navigation.
pub fn vega_encode_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            ' ' => out.push_str("%20"),
            '&' => out.push_str("%26"),
            '=' => out.push_str("%3D"),
            '+' => out.push_str("%2B"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            '/' => out.push_str("%2F"),
            other => out.push(other),
        }
    }
    out
}

/// JS `'' + datum[field]`: a missing key is `undefined`, a number prints as JS `String(number)`.
pub fn js_string(value: Option<&serde_json::Value>) -> Result<String, Diagnostic> {
    use serde_json::Value;
    match value {
        None => Ok("undefined".into()),
        Some(Value::Null) => Ok("null".into()),
        Some(Value::Bool(b)) => Ok(b.to_string()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Number(n)) => Ok(d3rs::js_math::js_number_string(n.as_f64().ok_or_else(|| diag::err_internal(format!("link value {n}: not an f64")))?)),
        Some(other) => Err(diag::err_internal(format!("link value {other}: not a scalar"))),
    }
}

/// `timeFormat("%Y-%m-%d")` of a date cell, as a link prints a date column: a labeled bucket (`2024-Q1`) reads as its
/// start date, and a cell that is no date prints NaN in every field.
pub fn date_text(cell: Option<&serde_json::Value>) -> String {
    let (year, month, day) = match cell.and_then(crate::temporal::date_cell_day) {
        Some(day) => {
            let (year, month, day) = d3rs::calendar::civil_from_days(day.floor() as i64);
            (year, u32::from(month), u32::from(day))
        }
        None => match cell.and_then(serde_json::Value::as_str).and_then(crate::temporal::parse_bucket_string) {
            Some(date) => date,
            None => return "0NaN-NaN-NaN".to_string(),
        },
    };
    format!("{year:04}-{month:02}-{day:02}")
}

/// The variable a link of exactly `?name={{ channel }}` writes from the mark a reader
/// clicks, with its channel. Any other shape sets no one variable.
pub fn setter(template: &str) -> Option<(&str, &'static str)> {
    let (name, rest) = template.strip_prefix('?')?.split_once('=')?;
    let channel = rest.strip_prefix("{{")?.strip_suffix("}}")?.trim();
    let channel = MARK_CHANNELS.iter().copied().find(|c| *c == channel)?;
    (!name.is_empty() && !name.contains(['=', '&', '#', '{', '}'])).then_some((name, channel))
}

/// The select, radio or multiselect variable `name` that `body` or a board nested in it, in any tab, declares: the
/// variables whose options a linked legend lists whole.
pub fn choice_variable<'a>(body: &'a BoardBody, name: &str) -> Option<&'a board_model::variable::Variable> {
    body.variables
        .get(name)
        .filter(|variable| matches!(variable.input, Engine::Value(InputType::Select | InputType::Radio | InputType::Multiselect)))
        .or_else(|| {
            items(body, &ItemId::root()).find_map(|placement| match placement.item {
                LayoutItem::Board(nested) => choice_variable(&nested.body, name),
                _ => None,
            })
        })
}

/// How a link's `{{ x }}` prints the x column: a date column links its `%Y-%m-%d`, whatever scale draws it
/// (`temporal` for a time scale, a labeled bucket, or a standard date text).
pub fn x_link_text(temporal: bool, dataset: &column_types::Dataset, x_field: &str) -> Result<LinkText, Diagnostic> {
    let texts: Vec<String> = dataset.rows.iter().map(|row| crate::rows::row_str(row, x_field)).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let dated = temporal || crate::temporal::has_labeled_bucket(&dataset.rows, x_field) || crate::temporal::x_is_standard_date(&dataset.schema, x_field, &texts).map_err(diag::err_internal)?;
    Ok(if dated { LinkText::Date } else { LinkText::Raw })
}

/// How a link channel prints its column: `'' + datum[field]`, or `timeFormat(datum[field], '%Y-%m-%d')` for a
/// date field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkText {
    Raw,
    Date,
    /// A date already held as a day number.
    Days,
}

/// The column a link channel reads and how it prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkField<'a> {
    pub name: &'a str,
    pub text: LinkText,
}

impl<'a> LinkField<'a> {
    pub fn raw(name: &'a str) -> Self {
        Self { name, text: LinkText::Raw }
    }
}

/// The columns a mark's link channels read (`click_interactivity`); a channel the
/// chart does not encode is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinkFields<'a> {
    pub x: Option<LinkField<'a>>,
    pub y: Option<LinkField<'a>>,
    pub color: Option<LinkField<'a>>,
    pub theta: Option<LinkField<'a>>,
}


fn civil(day: f64) -> String {
    let (year, month, day) = d3rs::calendar::civil_from_days(day.floor() as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Which link channels a chart encodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Encoded {
    pub x: bool,
    pub y: bool,
    pub color: bool,
    pub theta: bool,
}

impl LinkFields<'_> {
    pub fn encoded(&self) -> Encoded {
        Encoded { x: self.x.is_some(), y: self.y.is_some(), color: self.color.is_some(), theta: self.theta.is_some() }
    }
}

/// `ERR-LINK-CHANNEL-NOT-ENCODED` for the first placeholder of `template` naming a channel a cartesian chart does not
/// encode (`cartesian_errors::check`): the engine raises it before it draws anything, as the chart's error.
pub fn require_encoded(template: &str, encoded: Encoded, chart_id: &str) -> Result<(), Diagnostic> {
    let mut missing = None;
    let _ = expand_channels(template, |channel| {
        let is = match channel {
            "x" => encoded.x,
            "y" => encoded.y,
            "color" => encoded.color,
            "theta" => encoded.theta,
            _ => true,
        };
        if is {
            return Ok(String::new());
        }
        missing = Some(channel.to_string());
        Err(())
    });
    match missing {
        Some(channel) => Err(diag::err_link_channel_not_encoded(chart_id, channel.as_str())),
        None => Ok(()),
    }
}

/// `template` filled from `row` (`_build_href_calc_expr`): the one per-datum link law every family's marks
/// share, over a template [`require_encoded`] passed. A date x floored to its time bucket still links the date it
/// carried (`wide::RAW_X`).
pub fn row_link(template: &str, fields: &LinkFields<'_>, row: &serde_json::Map<String, serde_json::Value>) -> Result<String, Diagnostic> {
    expand_channels(template, |channel| {
        let field = match channel {
            "x" => fields.x,
            "y" => fields.y,
            "color" => fields.color,
            "theta" => fields.theta,
            column => return row_column(row, column),
        }
        .ok_or_else(|| diag::err_internal(format!("link channel '{channel}' reached `row_link` unencoded, which `require_encoded` refuses first")))?;
        let cell = if channel == "x" { row.get(crate::wide::RAW_X).or_else(|| row.get(field.name)) } else { row.get(field.name) };
        match field.text {
            LinkText::Raw => js_string(cell),
            LinkText::Days => cell.and_then(serde_json::Value::as_f64).map(civil).ok_or_else(|| diag::err_internal(format!("link value {cell:?}: not a day number"))),
            LinkText::Date => Ok(date_text(cell)),
        }
    })
}

#[cfg(test)]
mod channel_tests {
    use super::*;

    fn expand(template: &str) -> String {
        expand_channels(template, |channel| Ok::<_, Diagnostic>(format!("<{channel} & co>"))).unwrap()
    }

    #[test]
    fn a_failed_opener_is_retried_one_character_later() {
        assert_eq!(expand("/a/{{ {{ color }}"), "/a/{{ <color%20%26%20co>");
    }

    #[test]
    fn a_placeholder_naming_any_word_is_filled() {
        assert_eq!(expand("/a/{{ label }}?v={{theta}}"), "/a/<label%20%26%20co>?v=<theta%20%26%20co>");
    }

    #[test]
    fn a_span_naming_no_word_stays_literal() {
        for template in ["{{ a b }}", "{{ a-b }}", "{{ }}", "{{ x", "{ x }"] {
            assert_eq!(expand(template), template);
        }
    }

    /// The one per-datum link law (`DatumLink::href`): each channel prints its column raw, as a date, or from a day
    /// number; a date x floored to its bucket links the date it carried; a channel the mark does not encode refuses
    /// with the engine's words.
    #[test]
    fn a_rows_link_fills_each_channel_as_its_field_prints() {
        let row: serde_json::Map<String, serde_json::Value> = serde_json::from_value(serde_json::json!({
            "x": "2024-03-15", "y": 1.5, "c": "a b", "d": 19797.0, "q": "2024-Q2", "bad": "nope", crate::wide::RAW_X: "raw",
        }))
        .unwrap();
        let field = |name, text| Some(LinkField { name, text });
        let cases: Vec<(LinkFields, &str, &str)> = vec![
            (LinkFields { x: field("x", LinkText::Raw), ..Default::default() }, "/{{ x }}", "/raw"),
            (LinkFields { y: field("y", LinkText::Raw), color: field("c", LinkText::Raw), ..Default::default() }, "/{{y}}/{{ color }}", "/1.5/a%20b"),
            (LinkFields { y: field("x", LinkText::Date), ..Default::default() }, "/{{ y }}", "/2024-03-15"),
            (LinkFields { y: field("q", LinkText::Date), ..Default::default() }, "/{{ y }}", "/2024-04-01"),
            (LinkFields { y: field("bad", LinkText::Date), ..Default::default() }, "/{{ y }}", "/0NaN-NaN-NaN"),
            (LinkFields { y: field("d", LinkText::Days), ..Default::default() }, "/{{ y }}", "/2024-03-15"),
        ];
        for (fields, template, expected) in cases {
            assert_eq!(row_link(template, &fields, &row).unwrap(), expected, "{template}");
        }
        assert_eq!(row_link("/{{ nope }}", &LinkFields::default(), &row).unwrap_err().code, diagnostic::codes::ERR_LINK_PLACEHOLDER_UNKNOWN.id);
        let fields = LinkFields { x: field("x", LinkText::Raw), y: field("y", LinkText::Raw), ..Default::default() };
        assert!(require_encoded("/{{ x }}?v={{ y }}", fields.encoded(), "c").is_ok());
        let error = require_encoded("/{{ x }}/{{ color }}/{{ theta }}", fields.encoded(), "c").unwrap_err();
        assert_eq!((error.code, &error.params["channel"]), (diagnostic::codes::ERR_LINK_CHANNEL_NOT_ENCODED.id, &serde_json::json!("color")));
    }

    #[test]
    fn only_a_lone_query_placeholder_sets_a_variable() {
        assert_eq!(setter("?fruit={{ color }}"), Some(("fruit", "color")));
        assert_eq!(setter("?n={{theta}}"), Some(("n", "theta")));
        assert_eq!(setter("?fruit={{ color }}&b=1"), None);
        assert_eq!(setter("?fruit={{ label }}"), None);
        assert_eq!(setter("/f?fruit={{ color }}"), None);
        assert_eq!(setter("?={{ color }}"), None);
    }
}
