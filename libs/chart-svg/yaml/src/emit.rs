//! The text PyYAML's emitter gives a leaf or a block, for the text patcher.
//!
//! Boards written to disk are spelled the way `yaml.dump` spells them, so the
//! bytes an edit adds do not move: [`leaf`] is one line (strings double-quoted,
//! non-ASCII escaped, a list in flow style), [`block_lines`] a nested value
//! (sequences indented under their key, unicode kept, plain scalars where PyYAML
//! writes them plain and double quotes where it would write single ones).

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value as Json;

use crate::resolve::resolves_to_str;

const BREAKS: [char; 4] = ['\n', '\u{85}', '\u{2028}', '\u{2029}'];
const WHITESPACE: [char; 7] = ['\0', ' ', '\t', '\r', '\n', '\u{85}', '\u{2028}'];

struct Analysis {
    empty: bool,
    multiline: bool,
    allow_flow_plain: bool,
    allow_block_plain: bool,
    allow_single_quoted: bool,
}

fn is_ws(c: Option<char>) -> bool {
    c.is_none_or(|c| WHITESPACE.contains(&c) || c == '\u{2029}')
}

/// `Emitter.analyze_scalar`: which styles can spell `text`.
fn analyze(text: &str, allow_unicode: bool) -> Analysis {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Analysis {
            empty: true,
            multiline: false,
            allow_flow_plain: false,
            allow_block_plain: true,
            allow_single_quoted: true,
        };
    }
    let (mut block_ind, mut flow_ind, mut line_breaks, mut special) = (false, false, false, false);
    let (mut leading_space, mut leading_break, mut trailing_space, mut trailing_break) =
        (false, false, false, false);
    let (mut break_space, mut space_break) = (false, false);
    let (mut prev_space, mut prev_break) = (false, false);
    if text.starts_with("---") || text.starts_with("...") {
        block_ind = true;
        flow_ind = true;
    }
    let mut preceded_ws = true;
    let mut followed_ws = chars.len() == 1 || is_ws(chars.get(1).copied());
    let last = chars.len() - 1;
    for (index, &ch) in chars.iter().enumerate() {
        if index == 0 {
            if "#,[]{}&*!|>'\"%@`".contains(ch) {
                flow_ind = true;
                block_ind = true;
            }
            if ch == '?' || ch == ':' {
                flow_ind = true;
                block_ind |= followed_ws;
            }
            if ch == '-' && followed_ws {
                flow_ind = true;
                block_ind = true;
            }
        } else {
            if ",?[]{}".contains(ch) {
                flow_ind = true;
            }
            if ch == ':' {
                flow_ind = true;
                block_ind |= followed_ws;
            }
            if ch == '#' && preceded_ws {
                flow_ind = true;
                block_ind = true;
            }
        }
        if BREAKS.contains(&ch) {
            line_breaks = true;
        }
        if !(ch == '\n' || ('\u{20}'..='\u{7e}').contains(&ch)) {
            let printable = ch == '\u{85}'
                || ('\u{a0}'..='\u{d7ff}').contains(&ch)
                || ('\u{e000}'..='\u{fffd}').contains(&ch)
                || ('\u{10000}'..'\u{10ffff}').contains(&ch);
            if printable && ch != '\u{feff}' {
                special |= !allow_unicode;
            } else {
                special = true;
            }
        }
        if ch == ' ' {
            leading_space |= index == 0;
            trailing_space |= index == last;
            break_space |= prev_break;
            prev_space = true;
            prev_break = false;
        } else if BREAKS.contains(&ch) {
            leading_break |= index == 0;
            trailing_break |= index == last;
            space_break |= prev_space;
            prev_space = false;
            prev_break = true;
        } else {
            prev_space = false;
            prev_break = false;
        }
        preceded_ws = WHITESPACE.contains(&ch) || ch == '\u{2029}';
        followed_ws = index + 2 >= chars.len() || is_ws(chars.get(index + 2).copied());
    }
    let (mut flow_plain, mut block_plain, mut single) = (true, true, true);
    if leading_space || leading_break || trailing_space || trailing_break {
        flow_plain = false;
        block_plain = false;
    }
    if break_space {
        flow_plain = false;
        block_plain = false;
        single = false;
    }
    if space_break || special {
        flow_plain = false;
        block_plain = false;
        single = false;
    }
    if line_breaks {
        flow_plain = false;
        block_plain = false;
    }
    if flow_ind {
        flow_plain = false;
    }
    if block_ind {
        block_plain = false;
    }
    Analysis {
        empty: false,
        multiline: line_breaks,
        allow_flow_plain: flow_plain,
        allow_block_plain: block_plain,
        allow_single_quoted: single,
    }
}

/// `Emitter.write_double_quoted` at unbounded width.
fn double_quoted(text: &str, allow_unicode: bool) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        let direct = ('\u{20}'..='\u{7e}').contains(&ch)
            || (allow_unicode
                && (('\u{a0}'..='\u{d7ff}').contains(&ch)
                    || ('\u{e000}'..='\u{fffd}').contains(&ch)));
        if direct && !"\"\\\u{85}\u{2028}\u{2029}\u{feff}".contains(ch) {
            out.push(ch);
            continue;
        }
        let short = match ch {
            '\0' => Some('0'),
            '\u{7}' => Some('a'),
            '\u{8}' => Some('b'),
            '\t' => Some('t'),
            '\n' => Some('n'),
            '\u{b}' => Some('v'),
            '\u{c}' => Some('f'),
            '\r' => Some('r'),
            '\u{1b}' => Some('e'),
            '"' => Some('"'),
            '\\' => Some('\\'),
            '\u{85}' => Some('N'),
            '\u{a0}' => Some('_'),
            '\u{2028}' => Some('L'),
            '\u{2029}' => Some('P'),
            _ => None,
        };
        match (short, ch as u32) {
            (Some(s), _) => {
                out.push('\\');
                out.push(s);
            }
            (None, c) if c <= 0xff => out.push_str(&format!("\\x{c:02X}")),
            (None, c) if c <= 0xffff => out.push_str(&format!("\\u{c:04X}")),
            (None, c) => out.push_str(&format!("\\U{c:08X}")),
        }
    }
    out.push('"');
    out
}

/// `Emitter.write_single_quoted` at unbounded width: a line break is written as
/// a blank line, and the text after it at `indent`.
fn single_quoted(text: &str, indent: usize) -> String {
    let mut out = String::from("'");
    let mut previous_break = false;
    for ch in text.chars() {
        if BREAKS.contains(&ch) {
            if !previous_break && ch == '\n' {
                out.push('\n');
            }
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(ch);
            }
            previous_break = true;
            continue;
        }
        if previous_break {
            out.push_str(&" ".repeat(indent));
            previous_break = false;
        }
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    if previous_break {
        out.push_str(&" ".repeat(indent));
    }
    out.push('\'');
    out
}

#[derive(Clone, Copy)]
struct Context {
    flow: bool,
    simple_key: bool,
    allow_unicode: bool,
    /// The indent a continuation line of a scalar is written at.
    indent: usize,
}

/// `Emitter.choose_scalar_style` for a string with no forced style.
fn string(text: &str, cx: Context) -> Result<String, String> {
    let a = analyze(text, cx.allow_unicode);
    if cx.simple_key && (a.empty || a.multiline || text.chars().count() >= 128) {
        return Err(format!(
            "Cannot write the key {}: an empty, multi-line or 128-character key needs YAML's \
             complex key form.",
            diagnostic::py_str_repr(text)
        ));
    }
    let plain = if cx.flow { a.allow_flow_plain } else { a.allow_block_plain };
    if resolves_to_str(text) && plain {
        return Ok(text.to_string());
    }
    if a.allow_single_quoted && !(cx.simple_key && a.multiline) {
        return Ok(single_quoted(text, cx.indent));
    }
    Ok(double_quoted(text, cx.allow_unicode))
}

/// A scalar or an empty collection as `yaml.dump` spells it inside a document.
fn atom(value: &Json, cx: Context) -> Result<String, String> {
    match value {
        Json::Null => Ok("null".into()),
        Json::Bool(b) => Ok(b.to_string()),
        Json::Number(n) => match n.as_f64().filter(|_| n.is_f64()) {
            Some(f) => Ok(float(f)),
            None => Ok(n.to_string()),
        },
        Json::String(s) => string(s, cx),
        Json::Array(items) => {
            let flow = Context { flow: true, ..cx };
            let items = items
                .iter()
                .map(|item| atom(item, flow))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(format!("[{}]", items.join(", ")))
        }
        Json::Object(map) => {
            let flow = Context { flow: true, ..cx };
            let key_cx = Context { simple_key: true, ..flow };
            let pairs = map
                .iter()
                .map(|(k, v)| Ok(format!("{}: {}", string(k, key_cx)?, atom(v, flow)?)))
                .collect::<Result<Vec<_>, String>>()?;
            Ok(format!("{{{}}}", pairs.join(", ")))
        }
    }
}

/// `Representer.represent_float`.
fn float(f: f64) -> String {
    let text = d3rs::py_float::float_repr(f).to_lowercase();
    if !text.contains('.') && text.contains('e') {
        text.replacen('e', ".0e", 1)
    } else {
        text
    }
}

/// One line that loads back as `value`. A string is always
/// double-quoted, and ASCII; a list is a flow sequence.
pub fn leaf(value: &Json) -> Result<String, String> {
    let multiline = |v: &Json| matches!(v, Json::String(s) if s.contains('\n'));
    let parts = match value {
        Json::Array(items) => items.iter().any(multiline),
        other => multiline(other),
    };
    if parts {
        return Err(format!(
            "Cannot set a multi-line value ({}) -- this setter only supports single-line \
             scalar leaves.",
            py_json_repr(value)
        ));
    }
    let cx = Context {
        flow: true,
        simple_key: false,
        allow_unicode: false,
        indent: 0,
    };
    match value {
        Json::String(s) => Ok(double_quoted(s, false)),
        other => atom(other, cx),
    }
}

/// Python's `repr` of a leaf, for a refusal's message.
fn py_json_repr(value: &Json) -> String {
    match value {
        Json::Null => "None".into(),
        Json::Bool(true) => "True".into(),
        Json::Bool(false) => "False".into(),
        Json::String(s) => diagnostic::py_str_repr(s),
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(py_json_repr).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_string(),
    }
}

fn indented(value: &Json, indent: usize, out: &mut Vec<String>) -> Result<(), String> {
    let pad = " ".repeat(indent);
    let block = |inner: &Json| match inner {
        Json::Object(m) => !m.is_empty(),
        Json::Array(a) => !a.is_empty(),
        _ => false,
    };
    let scalar_cx = Context {
        flow: false,
        simple_key: false,
        allow_unicode: true,
        indent: indent + 2,
    };
    match value {
        Json::Object(map) => {
            for (key, inner) in map {
                let key_cx = Context {
                    simple_key: true,
                    ..scalar_cx
                };
                let key = string(key, key_cx)?;
                if block(inner) {
                    out.push(format!("{pad}{key}:"));
                    indented(inner, indent + 2, out)?;
                } else {
                    push_text(out, &format!("{pad}{key}: {}", atom(inner, scalar_cx)?));
                }
            }
        }
        Json::Array(items) => {
            for item in items {
                if block(item) {
                    let mut nested = Vec::new();
                    indented(item, indent + 2, &mut nested)?;
                    for (i, line) in nested.into_iter().enumerate() {
                        if i == 0 {
                            out.push(format!("{pad}- {}", line.get(indent + 2..).unwrap_or("")));
                        } else {
                            out.push(line);
                        }
                    }
                } else {
                    push_text(out, &format!("{pad}- {}", atom(item, scalar_cx)?));
                }
            }
        }
        other => push_text(out, &atom(other, scalar_cx)?),
    }
    Ok(())
}

fn push_text(out: &mut Vec<String>, text: &str) {
    out.extend(text.split('\n').map(str::to_string));
}

fn single_quoted_value() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?m)^(\s*(?:- |[^\s:][^:]*: ))'([^'"\\\n]*)'$"#).ok()
    })
    .as_ref()
}

/// `block_lines`: `value` as the block YAML lines under a key at `key_indent`,
/// a single-quoted scalar with nothing to escape respelled in double quotes.
pub fn block_lines(value: &Json, key_indent: usize) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    indented(value, 0, &mut lines)?;
    let block = lines.join("\n");
    let block = match single_quoted_value() {
        Some(re) => re.replace_all(&block, "${1}\"${2}\"").into_owned(),
        None => return Err("the single-quote respelling failed to build".into()),
    };
    let pad = " ".repeat(key_indent + 2);
    Ok(block.split('\n').map(|line| format!("{pad}{line}")).collect())
}
