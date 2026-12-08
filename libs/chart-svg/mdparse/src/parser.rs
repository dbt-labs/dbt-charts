//! Markdown parser that produces an AST.
//!
//! Transliterated from `libs/markdown-svg/src/mdsvg/parser.py`. Same regex
//! patterns, same method names and branch order, so the two can be read side
//! by side. Python's `str.strip()`/`.startswith()` etc. translate to Rust's
//! `str::trim`/`starts_with`; indices are byte offsets on ASCII/marker
//! characters only, so they carry the same meaning as Python's codepoint
//! offsets everywhere they are used (list-marker indentation, block-starter
//! prefixes).

use regex::Regex;
use std::sync::OnceLock;

use crate::types::{
    AnyBlock, Blockquote, CodeBlock, Document, Heading, HorizontalRule, ImageBlock, ListItem,
    OrderedList, Paragraph, RawHtmlBlock, Span, SpanType, Start, Table, TableCell, TableRow,
    UnorderedList,
};
use d3rs::invariant::{broken, Invariant};
use d3rs::py_str::is_py_space;
use d3rs::py_str::normalize_whitespace;

/// Split text into lines on `\n`, `\r\n`, or `\r`, without the line-ending characters.
fn split_lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|s| s.to_string())
        .collect()
}

const HTML_VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
    "source", "track", "wbr",
];

macro_rules! regex_field {
    ($name:ident, $pat:expr) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| Regex::new($pat).held("static pattern"))
        }
    };
}

// Regex patterns for block-level elements — same patterns as the Python
// class-level constants, same names lower_snake_cased for Rust fn form.
regex_field!(heading_pattern, r"^(#{1,6})\s+(.+)$");
regex_field!(fenced_code_start, r"^```(\w*)\s*$");
regex_field!(fenced_code_end, r"^```\s*$");
regex_field!(horizontal_rule, r"^(?:[-*_]){3,}\s*$");
regex_field!(unordered_list_item, r"^(\s*)([-*+])\s+(.+)$");
regex_field!(ordered_list_item, r"^(\s*)(\d+)\.\s+(.+)$");
regex_field!(blockquote_re, r"^>\s?(.*)$");
regex_field!(table_row, r"^\|(.+)\|$");
regex_field!(table_separator, r"^\|[\s\-:|]+\|$");
/// `parser.py::_IMAGE_SIZE_ATTRS`: `{width=X height=Y}` after an image, captured
/// only when the braces hold nothing but numeric sizes — any other braces are
/// the author's text.
macro_rules! image_size_attrs {
    () => {
        r"(?:\{\s*((?:(?i:width|height)\s*=\s*\d+(?:\.\d+)?\s*)+)\})"
    };
}
regex_field!(
    image_block_re,
    concat!(
        r#"^!\[([^\]]*)\]\(([^)\s]+)(?:\s+["']([^"']+)["'])?\)"#,
        image_size_attrs!(),
        r"?\s*$"
    )
);
regex_field!(fenced_html_start, r"^:::\s*html\s*$");
regex_field!(fenced_html_end, r"^:::\s*$");
regex_field!(html_block_start, r"^<([a-zA-Z][a-zA-Z0-9]*)\b");
regex_field!(image_attr, r"(\w+)\s*=\s*(\d+(?:\.\d+)?)");
regex_field!(decimal_digit, r"^\d$");

// Regex patterns for inline elements.
regex_field!(inline_code, r"`([^`]+)`");
regex_field!(strike_re, r"~~(.+?)~~");
regex_field!(task_marker, r"^\[([ xX])\]\s+(\S.*)$");
// CommonMark: an underscore inside a word (snake_case) is never emphasis.
// Python's `(?<!\w)` / `(?!\w)` lookarounds become a consumed non-word edge
// (or the text's ends); group 2 is the delimited run, so the match still
// starts and ends at the underscores (`emphasis_bounds`).
regex_field!(
    bold_italic_re,
    r"\*\*\*(.+?)\*\*\*|(?:^|\W)(___(.+?)___)(?:\W|$)"
);
regex_field!(bold_re, r"\*\*(.+?)\*\*|(?:^|\W)(__(.+?)__)(?:\W|$)");
regex_field!(italic_re, r"\*([^*]+)\*|(?:^|\W)(_([^_]+)_)(?:\W|$)");
regex_field!(
    link_re,
    r#"\[([^\]]+)\]\(([^)\s]+)(?:\s+["']([^"']+)["'])?\)"#
);
regex_field!(
    image_re,
    concat!(
        r#"!\[([^\]]*)\]\(([^)\s]+)(?:\s+["']([^"']+)["'])?\)"#,
        image_size_attrs!(),
        "?"
    )
);

/// `float()` reads any Unicode decimal digit, and `\d` matches one. Each `Nd`
/// run is ten consecutive code points starting at a zero, so a digit's value
/// is its distance from the start of its run.
fn ascii_digits(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                return c;
            }
            let is_digit = |c: char| decimal_digit().is_match(c.encode_utf8(&mut [0; 4]));
            let mut zero = c as u32;
            while char::from_u32(zero - 1).is_some_and(is_digit) {
                zero -= 1;
            }
            char::from_digit((c as u32 - zero) % 10, 10).held("a digit below ten")
        })
        .collect()
}

/// `parser.py::_parse_image_attrs`: the optional `{width=X height=Y}` of a
/// standalone or inline image.
fn parse_image_attrs(attrs: Option<&str>) -> (Option<f64>, Option<f64>) {
    let (mut width, mut height) = (None, None);
    for caps in image_attr().captures_iter(attrs.unwrap_or_default()) {
        let value: f64 = ascii_digits(&caps[2]).parse().held("the pattern matched digits");
        match caps[1].to_lowercase().as_str() {
            "width" => width = Some(value),
            "height" => height = Some(value),
            _ => {}
        }
    }
    (width, height)
}

/// CPython's `sys.get_int_max_str_digits()` default: `int()` of a longer digit
/// string, and `str()` of a longer int, raise `ValueError`.
pub const PY_INT_MAX_STR_DIGITS: usize = 4300;

/// `str(int(digits))`: leading zeros dropped, `"0"` kept.
fn canonical_decimal(digits: &str) -> String {
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() }
}

pub struct MarkdownParser;

impl MarkdownParser {
    pub fn new() -> Self {
        MarkdownParser
    }

    /// Parse Markdown text into a document AST.
    pub fn parse(&self, text: &str) -> Document {
        if text.chars().all(is_py_space) {
            return Vec::new();
        }
        let lines = split_lines(text);
        self.parse_blocks(&lines)
    }

    /// Parse a list of lines into blocks.
    fn parse_blocks(&self, lines: &[String]) -> Document {
        let mut blocks: Document = Vec::new();
        let mut i = 0usize;

        while let Some(line) = lines.get(i) {

            if line.chars().all(is_py_space) {
                i += 1;
                continue;
            }

            let (block, consumed) = self.try_parse_block(lines, i);

            if let Some(block) = block {
                blocks.push(block);
                i += consumed;
            } else {
                let (para_lines, consumed) = self.collect_paragraph_lines(lines, i);
                if !para_lines.is_empty() {
                    let para_text = para_lines.join(" ");
                    let spans = self.parse_inline(&para_text);
                    blocks.push(AnyBlock::Paragraph(Paragraph { spans }));
                }
                i += consumed;
            }
        }

        blocks
    }

    /// Try to parse a block starting at the given line index.
    fn try_parse_block(&self, lines: &[String], start: usize) -> (Option<AnyBlock>, usize) {
        let line = lines
            .get(start)
            .held("parse_blocks passes a start inside lines");

        // Heading
        if let Some(caps) = heading_pattern().captures(line) {
            let level = caps[1].len() as u8;
            let text = caps[2].trim_matches(is_py_space);
            let spans = self.parse_inline(text);
            return (Some(AnyBlock::Heading(Heading::new(level, spans))), 1);
        }

        // Horizontal rule
        if horizontal_rule().is_match(line) {
            return (Some(AnyBlock::HorizontalRule(HorizontalRule)), 1);
        }

        // Fenced code block
        if let Some(caps) = fenced_code_start().captures(line) {
            let language = caps
                .get(1)
                .map(|m| m.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let mut code_lines: Vec<String> = Vec::new();
            let mut i = start + 1;
            while let Some(current) = lines.get(i) {
                if fenced_code_end().is_match(current) {
                    i += 1;
                    break;
                }
                code_lines.push(current.clone());
                i += 1;
            }
            let code = code_lines.join("\n");
            return (
                Some(AnyBlock::CodeBlock(CodeBlock { code, language })),
                i - start,
            );
        }

        // Indented code block (4 spaces or 1 tab)
        if line.starts_with("    ") || line.starts_with('\t') {
            let mut code_lines_indented: Vec<String> = Vec::new();
            let mut i = start;
            while let Some(current) = lines.get(i) {
                if let Some(rest) = current.strip_prefix("    ") {
                    code_lines_indented.push(rest.to_string());
                } else if let Some(rest) = current.strip_prefix('\t') {
                    code_lines_indented.push(rest.to_string());
                } else if current.chars().all(is_py_space) {
                    code_lines_indented.push(String::new());
                } else {
                    break;
                }
                i += 1;
            }
            while code_lines_indented.last().is_some_and(|s| s.is_empty()) {
                code_lines_indented.pop();
            }
            if !code_lines_indented.is_empty() {
                return (
                    Some(AnyBlock::CodeBlock(CodeBlock {
                        code: code_lines_indented.join("\n"),
                        language: None,
                    })),
                    i - start,
                );
            }
        }

        // Blockquote
        if blockquote_re().is_match(line) {
            let mut quote_lines: Vec<String> = Vec::new();
            let mut i = start;
            while let Some(current) = lines.get(i) {
                if let Some(caps) = blockquote_re().captures(current) {
                    quote_lines.push(caps[1].to_string());
                } else if current.chars().all(is_py_space) {
                    if lines.get(i + 1).is_some_and(|next| blockquote_re().is_match(next)) {
                        quote_lines.push(String::new());
                    } else {
                        break;
                    }
                } else {
                    break;
                }
                i += 1;
            }
            let inner_text = quote_lines.join("\n");
            let inner_blocks = self.parse(&inner_text);
            return (
                Some(AnyBlock::Blockquote(Blockquote {
                    blocks: inner_blocks,
                })),
                i - start,
            );
        }

        // Table
        if table_row().is_match(line) {
            if let (Some(table), consumed) = self.parse_table(lines, start) {
                return (Some(AnyBlock::Table(table)), consumed);
            }
        }

        // Unordered list
        if unordered_list_item().is_match(line) {
            return self.parse_list(lines, start, false);
        }

        // Ordered list
        if ordered_list_item().is_match(line) {
            return self.parse_list(lines, start, true);
        }

        // Image block (standalone)
        if let Some(caps) = image_block_re().captures(line.trim_matches(is_py_space)) {
            let alt = caps[1].to_string();
            let url = caps[2].to_string();
            let title = caps.get(3).map(|m| m.as_str().to_string());

            let (width, height) = parse_image_attrs(caps.get(4).map(|m| m.as_str()));

            return (
                Some(AnyBlock::ImageBlock(ImageBlock {
                    url,
                    alt,
                    title,
                    width,
                    height,
                })),
                1,
            );
        }

        // ::: html fenced block
        if fenced_html_start().is_match(line) {
            let mut html_lines: Vec<String> = Vec::new();
            let mut i = start + 1;
            while let Some(current) = lines.get(i) {
                if fenced_html_end().is_match(current) {
                    i += 1;
                    break;
                }
                html_lines.push(current.clone());
                i += 1;
            }
            return (
                Some(AnyBlock::RawHtmlBlock(RawHtmlBlock {
                    html: html_lines.join("\n"),
                })),
                i - start,
            );
        }

        // HTML block
        if let Some(caps) = html_block_start().captures(line) {
            let tag_name = caps[1].to_string();
            return self.parse_html_block(lines, start, &tag_name);
        }

        (None, 0)
    }

    /// Collect lines that belong to a paragraph.
    fn collect_paragraph_lines(&self, lines: &[String], start: usize) -> (Vec<String>, usize) {
        let mut para_lines: Vec<String> = Vec::new();
        let mut i = start;

        while let Some(line) = lines.get(i) {

            if line.chars().all(is_py_space) {
                break;
            }

            if heading_pattern().is_match(line)
                || horizontal_rule().is_match(line)
                || fenced_code_start().is_match(line)
                || fenced_html_start().is_match(line)
                || blockquote_re().is_match(line)
                || unordered_list_item().is_match(line)
                || ordered_list_item().is_match(line)
                || (table_row().is_match(line) && !para_lines.is_empty())
                || (line.starts_with("    ") && para_lines.is_empty())
                || html_block_start().is_match(line)
            {
                break;
            }

            para_lines.push(normalize_whitespace(line));
            i += 1;
        }

        (para_lines, i - start)
    }

    /// Parse an HTML block starting at the given line.
    ///
    /// Collects lines until the closing tag is found (for paired tags) or
    /// returns a single line (for self-closing / void tags).
    fn parse_html_block(
        &self,
        lines: &[String],
        start: usize,
        tag_name: &str,
    ) -> (Option<AnyBlock>, usize) {
        let tag_lower = tag_name.to_lowercase();
        let first_line = lines
            .get(start)
            .held("parse_blocks passes a start inside lines");

        let closing = format!("</{tag_name}>");
        if HTML_VOID_TAGS.contains(&tag_lower.as_str()) || first_line.contains(&closing) {
            return (
                Some(AnyBlock::RawHtmlBlock(RawHtmlBlock {
                    html: first_line.clone(),
                })),
                1,
            );
        }

        let closing_lower = closing.to_lowercase();
        let mut html_lines: Vec<String> = vec![first_line.clone()];
        let mut i = start + 1;
        while let Some(current) = lines.get(i) {
            html_lines.push(current.clone());
            if current.to_lowercase().contains(&closing_lower) {
                i += 1;
                break;
            }
            i += 1;
        }

        (
            Some(AnyBlock::RawHtmlBlock(RawHtmlBlock {
                html: html_lines.join("\n"),
            })),
            i - start,
        )
    }

    /// Collect body lines for a list item (lines after its marker line).
    ///
    /// Stops at a blank line, the next marker at indent <= base_indent, a
    /// block-starter (heading, HR, fenced code, blockquote, table row, HTML
    /// block) at the same or lower indent, or end of input. Lines with
    /// greater indent are nested content and pass through to the caller.
    ///
    /// A blank line is kept as part of the body -- rather than ending it --
    /// when the next non-blank line is indented deeper than base_indent (a
    /// loose list: the blank sits between a parent item and its
    /// deeper-indented nested content, e.g. a sub-list).
    fn collect_item_body(
        &self,
        lines: &[String],
        start: usize,
        base_indent: usize,
    ) -> (Vec<String>, usize) {
        let mut body: Vec<String> = Vec::new();
        let mut i = start;
        while let Some(line) = lines.get(i) {
            if line.chars().all(is_py_space) {
                let next = lines.iter().skip(i + 1).find(|l| !l.chars().all(is_py_space));
                if next.is_some_and(|l| {
                    l.len() - l.trim_start_matches(is_py_space).len() > base_indent
                }) {
                    body.push(line.clone());
                    i += 1;
                    continue;
                }
                break;
            }
            if let Some(caps) = unordered_list_item().captures(line) {
                if caps[1].len() <= base_indent {
                    break;
                }
            }
            if let Some(caps) = ordered_list_item().captures(line) {
                if caps[1].len() <= base_indent {
                    break;
                }
            }
            let line_indent = line.len() - line.trim_start_matches(is_py_space).len();
            if line_indent <= base_indent {
                let stripped = line.trim_start_matches(is_py_space);
                if heading_pattern().is_match(stripped)
                    || horizontal_rule().is_match(stripped)
                    || fenced_code_start().is_match(stripped)
                    || fenced_html_start().is_match(stripped)
                    || blockquote_re().is_match(stripped)
                    || table_row().is_match(stripped)
                    || html_block_start().is_match(stripped)
                {
                    break;
                }
            }
            body.push(line.clone());
            i += 1;
        }
        (body, i - start)
    }

    /// Parse an unordered or ordered list.
    ///
    /// Each item claims its marker line plus all following body lines up to
    /// the next marker at base indent (see collect_item_body for exactly
    /// where a body ends, including loose-list blank-line handling). Body
    /// lines that are themselves list markers at a deeper indent become
    /// ListItem.children; plain continuation lines are joined with the
    /// marker text into spans.
    fn parse_list(
        &self,
        lines: &[String],
        start: usize,
        is_ordered: bool,
    ) -> (Option<AnyBlock>, usize) {
        let mut items: Vec<ListItem> = Vec::new();
        let mut i = start;
        let mut base_indent: Option<usize> = None;
        let mut start_num = Start::Number("1".to_string());

        while let Some(line) = lines.get(i) {

            if line.chars().all(is_py_space) {
                i += 1;
                continue;
            }

            let caps_opt = if is_ordered {
                ordered_list_item().captures(line)
            } else {
                unordered_list_item().captures(line)
            };

            if let Some(caps) = caps_opt {
                let indent = caps[1].len();

                match base_indent {
                    None => {
                        base_indent = Some(indent);
                        if is_ordered {
                            let digits = ascii_digits(&caps[2]);
                            start_num = if digits.len() > PY_INT_MAX_STR_DIGITS {
                                Start::TooLarge(digits)
                            } else {
                                Start::Number(canonical_decimal(&digits))
                            };
                        }
                    }
                    Some(b) if indent < b => break,
                    Some(b) if indent > b => {
                        // A deeper-indented marker reaching the main loop
                        // (rather than being consumed as nested content by
                        // collect_item_body above) has no item to attach to
                        // -- known lossy edge for malformed/ambiguous
                        // indentation.
                        i += 1;
                        continue;
                    }
                    _ => {}
                }
                // The match above breaks on a shallower marker and skips a deeper one, so every marker reaching here sits
                // at the base indent.
                let base_indent_val = indent;

                let (task, marker_text) = match task_marker().captures(&caps[3]) {
                    Some(t) if !is_ordered => (Some(!t[1].eq(" ")), t[2].to_string()),
                    _ => (None, caps[3].to_string()),
                };
                let (body_lines, body_consumed) =
                    self.collect_item_body(lines, i + 1, base_indent_val);

                // Split body: plain continuation text vs. nested-list content.
                let mut continuation: Vec<String> = Vec::new();
                let mut sub_content: Vec<String> = Vec::new();
                let mut in_sub = false;
                for bl in &body_lines {
                    if in_sub {
                        sub_content.push(bl.clone());
                        continue;
                    }
                    let m_u = unordered_list_item().captures(bl);
                    let m_o = ordered_list_item().captures(bl);
                    let deeper = m_u
                        .as_ref()
                        .is_some_and(|c| c[1].len() > base_indent_val)
                        || m_o.as_ref().is_some_and(|c| c[1].len() > base_indent_val);
                    if deeper {
                        in_sub = true;
                        sub_content.push(bl.clone());
                    } else {
                        continuation.push(bl.trim_matches(is_py_space).to_string());
                    }
                }

                let mut parts: Vec<String> = vec![marker_text];
                for c in continuation {
                    if !c.is_empty() {
                        parts.push(c);
                    }
                }
                let full_text = parts.join(" ");
                let spans = self.parse_inline(&full_text);

                let mut children: Vec<AnyBlock> = Vec::new();
                if !sub_content.is_empty() {
                    let min_ind = sub_content
                        .iter()
                        .filter(|ln| !ln.chars().all(is_py_space))
                        .map(|ln| ln.chars().take_while(|&c| is_py_space(c)).count())
                        .min()
                        .unwrap_or(0);
                    let dedented: Vec<String> = sub_content
                        .iter()
                        .map(|ln| {
                            if ln.chars().all(is_py_space) {
                                ln.clone()
                            } else {
                                ln.chars().skip(min_ind).collect()
                            }
                        })
                        .collect();
                    children = self.parse_blocks(&dedented);
                }

                items.push(ListItem { spans, children, task });
                i += body_consumed + 1;
            } else if !line.starts_with(' ') && !line.starts_with('\t') {
                break;
            } else {
                i += 1;
            }
        }

        let block = if is_ordered {
            AnyBlock::OrderedList(OrderedList {
                items,
                start: start_num,
            })
        } else {
            AnyBlock::UnorderedList(UnorderedList { items })
        };
        (Some(block), i - start)
    }

    /// Parse a GFM-style table.
    fn parse_table(&self, lines: &[String], start: usize) -> (Option<Table>, usize) {
        let (Some(header_line), Some(separator_line)) = (lines.get(start), lines.get(start + 1))
        else {
            return (None, 0);
        };

        if !table_row().is_match(header_line) {
            return (None, 0);
        }
        if !table_separator().is_match(separator_line) {
            return (None, 0);
        }

        let alignments = self.parse_table_alignments(separator_line);

        let header_cells = self.parse_table_row(header_line, &alignments, None);
        let header = TableRow {
            cells: header_cells,
        };

        let mut rows: Vec<TableRow> = Vec::new();
        let mut i = start + 2;

        while let Some(line) = lines.get(i) {
            if !table_row().is_match(line) {
                break;
            }
            let row_cells = self.parse_table_row(line, &alignments, Some(header.cells.len()));
            rows.push(TableRow { cells: row_cells });
            i += 1;
        }

        (Some(Table { header, rows }), i - start)
    }

    /// Parse column alignments from table separator row.
    fn parse_table_alignments(&self, separator: &str) -> Vec<Option<String>> {
        let content = separator.trim_matches(is_py_space).trim_matches('|');
        content
            .split('|')
            .map(|cell| {
                let cell = cell.trim_matches(is_py_space);
                if cell.starts_with(':') && cell.ends_with(':') {
                    Some("center".to_string())
                } else if cell.ends_with(':') {
                    Some("right".to_string())
                } else if cell.starts_with(':') {
                    Some("left".to_string())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Parse a single table row. `columns` is the header's cell count: as in
    /// GFM, a body row drops cells past it and pads a short row with empty
    /// cells. `None` keeps the row's own width (the header).
    fn parse_table_row(
        &self,
        line: &str,
        alignments: &[Option<String>],
        columns: Option<usize>,
    ) -> Vec<TableCell> {
        let content = line.trim_matches(is_py_space).trim_matches('|');
        let mut cells: Vec<TableCell> = content
            .split('|')
            .enumerate()
            .map(|(idx, cell_text)| {
                let cell_text = cell_text.trim_matches(is_py_space);
                let spans = self.parse_inline(cell_text);
                let align = alignments.get(idx).cloned().flatten();
                TableCell { spans, align }
            })
            .collect();
        if let Some(columns) = columns {
            cells.truncate(columns);
            for idx in cells.len()..columns {
                let align = alignments.get(idx).cloned().flatten();
                cells.push(TableCell { spans: Vec::new(), align });
            }
        }
        cells
    }

    /// Parse inline formatting in text: bold, italic, bold+italic, inline
    /// code, links, images.
    fn parse_inline(&self, text: &str) -> Vec<Span> {
        self.parse_hidden(&hide_escapes(text))
            .into_iter()
            .map(|span| Span {
                text: show_escapes(&span.text),
                url: span.url.as_deref().map(show_escapes),
                title: span.title.as_deref().map(show_escapes),
                ..span
            })
            .collect()
    }

    fn parse_hidden(&self, text: &str) -> Vec<Span> {
        if text.is_empty() {
            return Vec::new();
        }

        let mut spans: Vec<Span> = Vec::new();
        let mut remaining = text;

        while !remaining.is_empty() {
            let mut earliest_pos = remaining.len();
            let mut earliest_end = 0usize;
            let mut match_type: Option<&str> = None;
            let mut groups: Vec<Option<String>> = Vec::new();

            macro_rules! consider {
                ($re:expr, $kind:literal) => {
                    if let Some(caps) = $re.captures(remaining) {
                        let m = caps.get(0).held("group 0 always participates");
                        if m.start() < earliest_pos {
                            earliest_pos = m.start();
                            earliest_end = m.end();
                            match_type = Some($kind);
                            groups = (1..caps.len())
                                .map(|i| caps.get(i).map(|g| g.as_str().to_string()))
                                .collect();
                        }
                    }
                };
            }
            macro_rules! consider_emphasis {
                ($re:expr, $kind:literal) => {
                    if let Some(caps) = $re.captures(remaining) {
                        let (start, end, inner) = emphasis_bounds(&caps);
                        if start < earliest_pos {
                            earliest_pos = start;
                            earliest_end = end;
                            match_type = Some($kind);
                            groups = vec![Some(inner)];
                        }
                    }
                };
            }

            // Priority order matches the Python: code, image, link,
            // bold_italic, bold, italic — later checks only win on a
            // strictly earlier start.
            consider!(inline_code(), "code");
            consider!(image_re(), "image");
            consider!(link_re(), "link");
            consider_emphasis!(bold_italic_re(), "bold_italic");
            consider_emphasis!(bold_re(), "bold");
            consider_emphasis!(italic_re(), "italic");
            consider!(strike_re(), "strike");

            let Some(kind) = match_type else {
                if !remaining.is_empty() {
                    spans.push(Span::text(remaining));
                }
                break;
            };

            if earliest_pos > 0 {
                spans.push(Span::text(&remaining[..earliest_pos]));
            }

            match kind {
                "code" => {
                    let [Some(code_text)] = groups.as_slice() else {
                        broken("the code pattern has one group, and it participates")
                    };
                    spans.push(Span::new(code_text.clone(), SpanType::Code, None, None));
                }
                "image" => {
                    let [alt, Some(url), title, attrs] = groups.as_slice() else {
                        broken("the image pattern has four groups, and the url participates")
                    };
                    let (width, height) = parse_image_attrs(attrs.as_deref());
                    spans.push(Span {
                        width,
                        height,
                        ..Span::new(
                            alt.clone().unwrap_or_default(),
                            SpanType::Image,
                            Some(url.clone()),
                            title.clone(),
                        )
                    });
                }
                "link" => {
                    let [Some(link_text), Some(url), title] = groups.as_slice() else {
                        broken("the link pattern has three groups, and the text and url participate")
                    };
                    spans.extend(self.link_spans(link_text, url, title.clone()));
                }
                "bold_italic" | "bold" | "italic" => {
                    let [Some(inner)] = groups.as_slice() else {
                        broken("`consider_emphasis` records the one inner run")
                    };
                    let span_type = match kind {
                        "bold_italic" => SpanType::BoldItalic,
                        "bold" => SpanType::Bold,
                        _ => SpanType::Italic,
                    };
                    spans.extend(self.emphasis_spans(inner, span_type));
                }
                "strike" => {
                    let [Some(inner)] = groups.as_slice() else {
                        broken("the strike pattern has one group, and it participates")
                    };
                    spans.extend(self.parse_hidden(inner).into_iter().map(|span| Span { strike: true, ..span }));
                }
                _ => broken("`kind` is one of the seven patterns considered above"),
            }

            remaining = &remaining[earliest_end..];
        }

        spans
    }
}

// A backslash escape (CommonMark) hides its punctuation mark from the inline
// patterns as a plane-16 private-use stand-in, restored once spans are built
// (`parser.py::_hide_escapes`). One left-to-right pass skips code spans, which
// bind first and take a backslash literally; an escape before a backtick still
// keeps it from opening one. Text that already holds a character of the
// stand-in block keeps it behind `STAND_IN_MARK`, so no text is refused.
const STAND_IN_BASE: u32 = 0x10FF00;
const STAND_IN_MARK: char = '\u{10FF00}';
regex_field!(escape_or_code, r"(`[^`]+`)|\\([!-/:-@\[-`{-~])");
regex_field!(stand_in_block, r"[\x{10FF00}-\x{10FF7F}]");

fn hide_escapes(text: &str) -> String {
    let marked = stand_in_block().replace_all(text, |caps: &regex::Captures| format!("{STAND_IN_MARK}{}", &caps[0]));
    escape_or_code()
        .replace_all(&marked, |caps: &regex::Captures| match (caps.get(1), caps.get(2)) {
            (Some(code), _) => code.as_str().to_string(),
            (None, Some(mark)) => {
                let mark = mark.as_str().chars().next().held("the escaped mark is one character");
                char::from_u32(STAND_IN_BASE + u32::from(mark)).held("the stand-in block is assigned").to_string()
            }
            (None, None) => broken("one of the two alternatives participates"),
        })
        .into_owned()
}

fn show_escapes(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            STAND_IN_MARK => shown.extend(chars.next()),
            c if (STAND_IN_BASE + 0x21..=STAND_IN_BASE + 0x7E).contains(&u32::from(c)) => {
                shown.push(char::from_u32(u32::from(c) - STAND_IN_BASE).held("an ASCII mark"));
            }
            c => shown.push(c),
        }
    }
    shown
}

/// Where an emphasis match starts and ends, and its inner run: the whole
/// match for the `*` form, group 2 (the underscores and what they enclose)
/// for the `_` form, whose pattern also consumes the non-word edges.
fn emphasis_bounds(caps: &regex::Captures) -> (usize, usize, String) {
    match caps.get(2) {
        Some(run) => {
            let inner = caps.get(3).held("the `_` form's inner group participates");
            (run.start(), run.end(), inner.as_str().to_string())
        }
        None => {
            let m = caps.get(0).held("group 0 always participates");
            let inner = caps.get(1).held("the `*` form's inner group participates");
            (m.start(), m.end(), inner.as_str().to_string())
        }
    }
}

fn is_bold(span: &Span) -> bool {
    span.bold || matches!(span.span_type, SpanType::Bold | SpanType::BoldItalic)
}

fn is_italic(span: &Span) -> bool {
    span.italic || matches!(span.span_type, SpanType::Italic | SpanType::BoldItalic)
}

impl MarkdownParser {
    /// `parser.py::_link_spans`: the link spans of a *label*, one per inline
    /// run, keeping its code and emphasis, so neither backticks nor asterisks
    /// reach the page.
    fn link_spans(&self, label: &str, url: &str, title: Option<String>) -> Vec<Span> {
        self.parse_hidden(label)
            .iter()
            .map(|span| Span {
                code: span.span_type == SpanType::Code,
                bold: is_bold(span),
                italic: is_italic(span),
                strike: span.strike,
                ..Span::new(
                    span.text.clone(),
                    SpanType::Link,
                    Some(url.to_string()),
                    title.clone(),
                )
            })
            .collect()
    }

    /// `parser.py::_emphasis_spans`: plain runs take *span_type*; any other
    /// run (code, a link, nested emphasis) keeps its type and inherits the
    /// emphasis.
    fn emphasis_spans(&self, inner: &str, span_type: SpanType) -> Vec<Span> {
        let bold = matches!(span_type, SpanType::Bold | SpanType::BoldItalic);
        let italic = matches!(span_type, SpanType::Italic | SpanType::BoldItalic);
        self.parse_hidden(inner)
            .into_iter()
            .map(|span| {
                if span.span_type == SpanType::Text {
                    Span { span_type, ..span }
                } else {
                    Span {
                        bold: span.bold || bold,
                        italic: span.italic || italic,
                        ..span
                    }
                }
            })
            .collect()
    }
}

impl Default for MarkdownParser {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse Markdown text into a document AST. Convenience function mirroring
/// the Python module-level `parse()`.
pub fn parse(text: &str) -> Document {
    MarkdownParser::new().parse(text)
}

/// Why [`rewrite_text_images`] gave no text: the resolver refused an image, or the rewritten text
/// no longer parses to the blocks the destinations' rewrite gives, which names the first image it resolved
/// (else the text's first 40 characters).
#[derive(Debug, PartialEq)]
pub enum TextImageError<E> {
    Resolve(E),
    Reshaped(String),
}

/// `text` with each image's destination replaced by
/// `resolve`'s URL, for a consumer that reads the text itself (a hash, a warning).
///
/// The parse decides which `![](..)` is an image: each candidate the parser's own image pattern
/// finds is probed (is its destination read back as an image?), so one inside a code span or fence
/// stays text. The result must parse to the blocks that rewriting the parsed destinations gives.
pub fn rewrite_text_images<E>(
    text: &str,
    mut resolve: impl FnMut(&str) -> Result<String, E>,
) -> Result<String, TextImageError<E>> {
    let mut expected = parse(text);
    for url in crate::types::image_urls_mut(&mut expected) {
        *url = resolve(url).map_err(TextImageError::Resolve)?;
    }
    let mut pieces = String::new();
    let mut cursor = 0;
    let mut first_resolved: Option<String> = None;
    for (index, candidate) in image_re().captures_iter(text).enumerate() {
        let destination = candidate.get(2).held("the image pattern's destination group");
        let probe = format!("mdsvg-probe-{index}");
        let probed = format!("{}{probe}{}", &text[..destination.start()], &text[destination.end()..]);
        if !crate::types::image_urls(&parse(&probed)).contains(&probe.as_str()) {
            continue;
        }
        pieces.push_str(&text[cursor..destination.start()]);
        pieces.push_str(&resolve(destination.as_str()).map_err(TextImageError::Resolve)?);
        first_resolved.get_or_insert_with(|| destination.as_str().to_string());
        cursor = destination.end();
    }
    pieces.push_str(&text[cursor..]);
    if parse(&pieces) != expected {
        return Err(TextImageError::Reshaped(first_resolved.unwrap_or_else(|| text.chars().take(40).collect())));
    }
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    include!("parser_tests.rs");

    #[test]
    fn plain_text_reads_the_words_without_the_markup() {
        let doc = parse("# Big **news**\n\n> A *quoted* [link](https://x.test) and ![a chart](data:image/png;base64,AAAA)\n\n- one\n- `two`\n\n---");
        assert_eq!(crate::types::plain_text(&doc), "Big news\nA quoted link and a chart\none\ntwo");
    }

    #[test]
    fn strikethrough_marks_the_struck_words_and_keeps_their_emphasis() {
        let doc = parse("a ~~gone~~ b ~~**bold gone**~~ **~~both~~**");
        let AnyBlock::Paragraph(p) = &doc[0] else { panic!("expected paragraph") };
        let struck: Vec<(&str, SpanType)> =
            p.spans.iter().filter(|s| s.strike).map(|s| (s.text.as_str(), s.span_type)).collect();
        assert_eq!(struck, [("gone", SpanType::Text), ("bold gone", SpanType::Bold), ("both", SpanType::Bold)]);
        assert_eq!(crate::types::plain_text(&doc), "a gone b bold gone both");
    }

    #[test]
    fn task_list_items_lose_their_marker_and_keep_its_state() {
        let doc = parse("- [x] done
- [ ] todo
- plain [x] here
- [x]");
        let AnyBlock::UnorderedList(list) = &doc[0] else { panic!("expected list") };
        let items: Vec<(Option<bool>, String)> = list.items.iter().map(|i| (i.task, item_text(i))).collect();
        assert_eq!(
            items,
            [
                (Some(true), "done".to_string()),
                (Some(false), "todo".to_string()),
                (None, "plain [x] here".to_string()),
                (None, "[x]".to_string()),
            ]
        );
    }

    #[test]
    fn test_split_lines() {
        assert_eq!(split_lines("a\r\nb\rc\nd"), vec!["a", "b", "c", "d"]);
    }
}
