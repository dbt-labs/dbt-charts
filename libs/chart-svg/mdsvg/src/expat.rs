//! The error expat gives for an XML payload (`xml.etree.ElementTree.ParseError`: `<reason>: line L, column C`, the column
//! in characters from 0), for the payloads this scan models. `images.py::_parse_svg_dimensions` raises it for an SVG data URI
//! it cannot parse, and the engine words that error the same way.
//!
//! The scan follows expat's own order: a token is scanned whole before the parser reads it, so a token cut off by the end of
//! the text is "unclosed token" at its start, a character no token can continue with is "not well-formed (invalid token)" at
//! that character, and the structural errors of a start tag (an undefined entity, a repeated attribute, an unbound prefix)
//! come after the tag is scanned. A payload it does not model (a DOCTYPE, CDATA section or processing instruction, a carriage
//! return, a non-ASCII name, an `xmlns` binding other than a plain one) is [`Scan::Unsure`], never guessed.

use std::collections::HashSet;

use crate::{expat_codecs, expat_names};

/// What the scan found.
#[derive(Debug, PartialEq, Eq)]
pub enum Scan {
    /// Expat accepts the payload; the root element's attributes as `ElementTree` reads them: each written one with its value
    /// normalized, and the DTD's defaults for the ones the tag omits.
    Valid(Vec<(String, String)>),
    /// Expat's message, `<reason>: line L, column C`.
    Error(String),
    /// The scan does not model the payload.
    Unsure,
    /// Production raises this message, as `ValueError` or `LookupError`, for the declared encoding.
    Raised(String),
    /// Production raises an exception whose message the engine does not word.
    Refused(&'static str),
}

/// The reason and where, or a payload the scan does not model.
enum Stop {
    At(&'static str, usize),
    /// A reason that names what it found.
    Text(String, usize),
    Unsure,
}

/// An attribute default a DTD declares: its element, its attribute and its value.
type Default = (String, String, String);

/// What a pseudo-attribute of an XML declaration is: its name, where its value starts, the value and where it ends.
type Pseudo = (String, usize, String, usize);

/// A declared encoding and where its name starts.
type Declared = (String, usize);

/// A token of the DTD, where it starts and where it ends.
type Located = (Tok, usize, usize);

/// A start tag's attribute: its name, where it starts, a problem with a reference in its value (and where), a problem with the
/// namespace it binds, and its value.
type Attribute = (String, usize, Option<(&'static str, usize)>, Option<&'static str>, String);

/// A token of XML's prolog and DTD.
#[derive(Debug, Clone, PartialEq)]
enum Tok {
    S,
    Comment,
    Pi,
    XmlDecl,
    DeclOpen(String),
    DeclClose,
    OpenBracket,
    CloseBracket,
    CondOpen,
    CondClose,
    Name(String),
    /// A name with a colon in it.
    Prefixed(String),
    Nmtoken,
    NameSuffix(String, char),
    Literal,
    PeRef,
    Percent,
    Pound(String),
    OpenParen,
    CloseParen(char),
    Verbar,
    Comma,
    Instance,
}

const INVALID: &str = "not well-formed (invalid token)";
const UNCLOSED: &str = "unclosed token";

/// Expat reads a carriage return, alone or before a line feed, as one line break; one that ends the text stays, as the
/// start of a break it has not seen the end of.
fn normalized(chars: impl Iterator<Item = char>) -> Vec<char> {
    let mut out = Vec::new();
    let mut chars = chars.peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek().is_some() {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

pub fn scan(text: &str) -> Scan {
    let chars = normalized(text.chars());
    run(&chars, usize::from(chars.first() == Some(&'\u{FEFF}')), false, false, (0, 0))
}

/// `chars` scanned from `start`, after the byte-order mark. `skew` is where a document that changed to a one-byte encoding left
/// its UTF-16 head, and how many columns more than characters the head was: expat counts it in the new encoding, a byte at a
/// time.
fn run(chars: &[char], start: usize, partial: bool, wide_text: bool, skew: (usize, usize)) -> Scan {
    let result = Scanner::new(chars).document(start);
    let missing = |reason: &str| reason == UNCLOSED || reason == "no element found";
    let located = |reason: &str, at: usize| located(chars, reason, at, skew);
    // What cuts a character off: its first byte of several in UTF-8, the odd byte of a UTF-16 unit.
    let cut = if wide_text { UNCLOSED } else { "partial character" };
    match result {
        Ok(attributes) if !partial => Scan::Valid(attributes),
        Ok(_) => Scan::Error(located(cut, chars.len())),
        Err(Stop::Unsure) => Scan::Unsure,
        Err(Stop::At(reason, at)) if partial && missing(reason) => Scan::Error(located(cut, at)),
        Err(Stop::At(reason, at)) => Scan::Error(located(reason, at)),
        Err(Stop::Text(reason, at)) => Scan::Error(located(&reason, at)),
    }
}

/// How a document's bytes are first read, before any encoding it declares: UTF-8, or UTF-16 when a byte-order mark or the first
/// two bytes say so (a NUL first, or a NUL second).
#[derive(Clone, Copy, PartialEq)]
enum Wide {
    Le,
    Be,
}

/// `data` as expat reads it. `partial` is a character cut off by the end; a byte that is no character is `U+FFFF`, which no XML
/// text holds, so the scan meets it as the invalid token it is.
fn decode(data: &[u8]) -> (Vec<char>, Option<Wide>, bool) {
    let wide = match data {
        [0xFE, 0xFF, ..] => Some(Wide::Be),
        [0xFF, 0xFE, ..] => Some(Wide::Le),
        [0x00, ..] => Some(Wide::Be),
        [first, 0x00, ..] if *first != 0xEF => Some(Wide::Le),
        _ => None,
    };
    match wide {
        Some(wide) => {
            let units = data.as_chunks::<2>().0.iter().map(|pair| match wide {
                Wide::Le => u16::from_le_bytes(*pair),
                Wide::Be => u16::from_be_bytes(*pair),
            });
            let chars = char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFF}')).collect();
            (chars, Some(wide), data.len() % 2 == 1)
        }
        None => {
            let mut chars = Vec::new();
            let mut rest = data;
            loop {
                match std::str::from_utf8(rest) {
                    Ok(text) => {
                        chars.extend(text.chars());
                        return (chars, None, false);
                    }
                    Err(error) => {
                        let (valid, after) = rest.split_at(error.valid_up_to());
                        chars.extend(std::str::from_utf8(valid).unwrap_or_default().chars());
                        match error.error_len() {
                            None => return (chars, None, true),
                            Some(n) => {
                                chars.push('\u{FFFF}');
                                rest = after.get(n..).unwrap_or_default();
                            }
                        }
                    }
                }
            }
        }
    }
}

/// `encodings.normalize_encoding` over the lower-cased name: each run of characters that are no ASCII letter, digit or dot
/// becomes one underscore, none at the ends.
fn normalized_encoding(name: &str) -> String {
    let mut out = String::new();
    let mut punct = false;
    for c in name.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '.' {
            if punct && !out.is_empty() {
                out.push('_');
            }
            if c.is_ascii() {
                out.push(c);
            }
            punct = false;
        } else {
            punct = true;
        }
    }
    out
}

/// The table of the single-byte codec Python knows under `name`, if it has one.
fn codec(name: &str) -> Option<&'static [u16; 256]> {
    let find = |key: &str| {
        let at = expat_codecs::NAMES.binary_search_by(|(known, _)| (*known).cmp(key)).ok()?;
        expat_codecs::TABLES.get(expat_codecs::NAMES.get(at)?.1)
    };
    let key = normalized_encoding(name);
    find(&key).or_else(|| find(&key.replace('.', "_")))
}

fn listed_name(list: &[&str], name: &str) -> bool {
    let key = normalized_encoding(name);
    list.binary_search(&key.as_str()).is_ok() || list.binary_search(&key.replace('.', "_").as_str()).is_ok()
}

/// What pyexpat's unknown-encoding handler raises for a name it makes no table of.
fn raised_for(name: &str) -> Scan {
    if listed_name(expat_codecs::MULTI_BYTE, name) {
        Scan::Raised("multi-byte encodings are not supported".to_string())
    } else if listed_name(expat_codecs::NON_TEXT, name) {
        Scan::Raised(format!("'{name}' is not a text encoding; use codecs.decode() to handle arbitrary codecs"))
    } else if listed_name(expat_codecs::OTHER, name) {
        Scan::Refused("SVG in an encoding whose codec raises an exception")
    } else {
        Scan::Raised(format!("unknown encoding: {name}"))
    }
}

/// The document `data` holds, read as expat reads it: in the encoding its first bytes show, then in the one its XML declaration
/// names.
pub fn scan_bytes(data: &[u8]) -> Scan {
    let (decoded, wide, partial) = decode(data);
    let chars = normalized(decoded.iter().copied());
    let start = usize::from(chars.first() == Some(&'\u{FEFF}'));
    let declared = (chars.get(start..).is_some_and(|rest| rest.starts_with(&['<', '?', 'x', 'm', 'l'])) && !chars.get(start + 5).is_some_and(|c| name_char(*c)))
        .then(|| Scanner::new(&chars).xml_declaration(start).ok().map(|(end, _, encoding)| (end, encoding)))
        .flatten();
    let Some((end, Some((name, at)))) = declared else { return run(&chars, start, partial, wide.is_some(), (0, 0)) };
    let lower = name.to_ascii_lowercase();
    let incorrect = || Scan::Error(located(&chars, "encoding specified in XML declaration is incorrect", at, (0, 0)));
    let table: Vec<u32> = match (wide, lower.as_str()) {
        (Some(_), "utf-16") | (None, "utf-8") => return run(&chars, start, partial, wide.is_some(), (0, 0)),
        (Some(Wide::Le), "utf-16le") | (Some(Wide::Be), "utf-16be") => return run(&chars, start, partial, wide.is_some(), (0, 0)),
        (Some(_), "utf-16le" | "utf-16be" | "utf-8" | "us-ascii" | "iso-8859-1") | (None, "utf-16" | "utf-16le" | "utf-16be") => return incorrect(),
        (_, "iso-8859-1") => (0..256).collect(),
        (_, "us-ascii") => (0..256).map(|b| if b < 128 { b } else { u32::from(expat_codecs::INVALID) }).collect(),
        _ => match codec(&name) {
            Some(table) => table.iter().map(|c| u32::from(*c)).collect(),
            None => return raised_for(&name),
        },
    };
    let read = |bytes: &[u8]| bytes.iter().map(|b| table.get(*b as usize).and_then(|c| char::from_u32(*c)).unwrap_or('\u{FFFF}')).collect::<Vec<char>>();
    // The rest of the document is read one byte to a character, from where the declaration ends.
    let (mut head, body): (Vec<char>, &[u8]) = match wide {
        Some(_) => {
            let raw = raw_index(&decoded, end);
            (decoded.get(..raw).unwrap_or_default().to_vec(), data.get(2 * raw..).unwrap_or_default())
        }
        None => match data.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            Some(body) => (vec!['\u{FEFF}'; 3], body),
            None => (Vec::new(), data),
        },
    };
    let from = head.len();
    head.extend(read(body));
    let chars = normalized(head.into_iter());
    match wide {
        Some(_) => run(&chars, start, false, true, (from, from)),
        None => run(&chars, from, false, false, (0, 0)),
    }
}

/// Where `normalized` index `end` stands in the characters before their line breaks were normalized.
fn raw_index(decoded: &[char], end: usize) -> usize {
    let (mut raw, mut seen) = (0, 0);
    while seen < end && raw < decoded.len() {
        raw += if decoded.get(raw) == Some(&'\r') && decoded.get(raw + 1) == Some(&'\n') { 2 } else { 1 };
        seen += 1;
    }
    raw
}

fn located(chars: &[char], reason: &str, at: usize, (head, extra): (usize, usize)) -> String {
    let before = chars.get(..at).unwrap_or_default();
    let row = before.iter().filter(|c| **c == '\n').count() + 1;
    let column = before.iter().rev().take_while(|c| **c != '\n').count();
    let column = if at >= head && !chars.get(..head).unwrap_or_default().contains(&'\n') && !chars.get(head..at).unwrap_or_default().contains(&'\n') { column + extra } else { column };
    format!("{reason}: line {row}, column {column}")
}

struct Scanner<'a> {
    c: &'a [char],
    /// The prefixes each open element binds, innermost last.
    scopes: Vec<Vec<String>>,
    /// The DTD: whether an undefined entity is skipped rather than an error (an external subset or a parameter entity reference
    /// stands where the entity could be declared, and the document is not standalone).
    lenient: std::cell::Cell<bool>,
    /// The root element's written attributes, as its start tag is scanned.
    root: Option<Vec<(String, String)>>,
    /// The prefixes the root element binds.
    root_bound: Vec<String>,
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// The first character of a name; a colon starts no name, as in a namespace-aware parse.
fn name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || (!c.is_ascii() && listed(expat_names::NAME_START, c))
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-' | '.') || (!c.is_ascii() && listed(expat_names::NAME_CONTINUE, c))
}

fn listed(table: &[(u32, u32)], c: char) -> bool {
    let at = table.partition_point(|(_, hi)| *hi < c as u32);
    table.get(at).is_some_and(|(lo, _)| *lo <= c as u32)
}

/// Whether a character may appear in XML text at all.
fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')
}

impl<'a> Scanner<'a> {
    fn new(c: &'a [char]) -> Self {
        Self {
            c,
            scopes: vec![vec!["xml".to_string()]],
            lenient: std::cell::Cell::new(false),
            root: None,
            root_bound: Vec::new(),
        }
    }

    /// The characters from `from` up to `to`.
    fn text(&self, from: usize, to: usize) -> String {
        self.c.get(from..to).unwrap_or_default().iter().collect()
    }

    fn at(&self, i: usize) -> Option<char> {
        self.c.get(i).copied()
    }

    fn starts(&self, i: usize, word: &str) -> bool {
        word.chars()
            .enumerate()
            .all(|(k, w)| self.at(i + k) == Some(w))
    }

    fn skip_space(&self, mut i: usize) -> usize {
        while self.at(i).is_some_and(is_space) {
            i += 1;
        }
        i
    }

    /// The end of the name that starts at `i`; a non-ASCII character in it is not modeled. A namespace-aware parse reads at most
    /// one colon, followed by the start of the local name: any other colon, or a character that cannot start one, is invalid.
    fn name(&self, i: usize) -> Result<usize, Stop> {
        self.scan_name(i, true)
    }

    /// A name where no namespace rule applies: in an end tag, the prolog and the epilog a colon is a name character.
    fn plain_name(&self, i: usize) -> Result<usize, Stop> {
        self.scan_name(i, false)
    }

    fn scan_name(&self, mut i: usize, namespaced: bool) -> Result<usize, Stop> {
        let mut colon = false;
        while let Some(c) = self.at(i) {
            if c == ':' && namespaced {
                if colon {
                    return Err(Stop::At(INVALID, i));
                }
                if !self.at(i + 1).is_none_or(name_start) {
                    return Err(self.invalid(i + 1));
                }
                colon = true;
                i += 1;
            } else if name_char(c) {
                i += 1;
            } else {
                break;
            }
        }
        Ok(i)
    }

    fn document(&mut self, start: usize) -> Result<Vec<(String, String)>, Stop> {
        let mut i = start;
        let mut standalone = false;
        if self.starts(i, "<?xml") && !self.at(i + 5).is_some_and(name_char) {
            let (end, decl_standalone, _) = self.xml_declaration(i)?;
            standalone = decl_standalone;
            i = end;
        }
        let (root, defaults) = self.prolog(i, standalone)?;
        let root_name = self.text(root + 1, self.plain_name(root + 1)?);
        let end = self.element(root)?;
        let mut attributes = self.root.take().unwrap_or_default();
        for (element, attribute, value) in defaults {
            if element != root_name {
                continue;
            }
            if let Some((prefix, _)) = attribute.split_once(':') {
                if prefix != "xml" && !self.root_bound.iter().any(|bound| bound == prefix) {
                    return Err(Stop::At("unbound prefix", root));
                }
            }
            if !attributes.iter().any(|(name, _)| *name == attribute) && !attribute.contains(':') {
                attributes.push((attribute, value));
            }
        }
        // The epilog: space, comments and instructions only.
        let mut i = end;
        loop {
            if self.at(i).is_none() {
                return Ok(attributes);
            }
            let (token, next) = self.ptok(i)?;
            match token {
                Tok::S | Tok::Comment | Tok::Pi => i = next,
                _ => return Err(Stop::At("junk after document element", i)),
            }
        }
    }

    /// An invalid token at the character `i`, which must be ASCII for the scan to know expat rejects it.
    fn invalid(&self, i: usize) -> Stop {
        Stop::At(INVALID, i)
    }

    /// The end of the processing instruction that opens at `i`, and whether it is an XML declaration (a target of exactly `xml`).
    fn instruction(&self, i: usize) -> Result<(usize, bool), Stop> {
        if !self.at(i + 2).is_some_and(name_start) {
            return Err(match self.at(i + 2) {
                None => Stop::At(UNCLOSED, i),
                Some(_) => self.invalid(i + 2),
            });
        }
        let end = self.plain_name(i + 2)?;
        let target: String = self.text(i + 2, end);
        let declaration = target == "xml";
        if !declaration && target.eq_ignore_ascii_case("xml") {
            return Err(Stop::At(INVALID, end));
        }
        if let Some(colon) = target.find(':') {
            return Err(Stop::At(INVALID, i + 2 + colon));
        }
        let mut j = end;
        match self.at(j) {
            None => return Err(Stop::At(UNCLOSED, i)),
            Some(c) if is_space(c) => {}
            Some('?') => {
                return match self.at(j + 1) {
                    None => Err(Stop::At(UNCLOSED, i)),
                    Some('>') => Ok((j + 2, declaration)),
                    Some(_) => Err(self.invalid(j + 1)),
                }
            }
            Some(_) => return Err(self.invalid(j)),
        }
        loop {
            match self.at(j) {
                None => return Err(Stop::At(UNCLOSED, i)),
                Some('?') if self.at(j + 1) == Some('>') => return Ok((j + 2, declaration)),
                Some(c) if !xml_char(c) => return Err(self.invalid(j)),
                Some(_) => j += 1,
            }
        }
    }

    /// The XML declaration at `at`, which opens the payload: its end, and whether it declares the document standalone. Expat reads
    /// its pseudo-attributes in order, `version`, `encoding`, `standalone`, each one a quoted run of letters, digits and `._-`.
    fn xml_declaration(&self, at: usize) -> Result<(usize, bool, Option<Declared>), Stop> {
        let (end, _) = self.instruction(at)?;
        let stop = end - 2;
        let bad = |i: usize| Stop::At("XML declaration not well-formed", i);
        // The next pseudo-attribute from `i`: its name, value and where it ends; `None` at the end of the declaration.
        let pseudo = |i: usize| -> Result<Option<Pseudo>, Stop> {
            if i >= stop {
                return Ok(None);
            }
            if !self.at(i).is_some_and(is_space) {
                return Err(bad(i));
            }
            let mut i = self.skip_space(i);
            if i >= stop {
                return Ok(None);
            }
            let name_at = i;
            loop {
                if i >= stop {
                    return Err(bad(i));
                }
                match self.at(i) {
                    Some('=') => break,
                    Some(c) if is_space(c) => {
                        i = self.skip_space(i);
                        if self.at(i) != Some('=') {
                            return Err(bad(i));
                        }
                        break;
                    }
                    Some(c) if c.is_ascii() => i += 1,
                    _ => return Err(bad(i)),
                }
            }
            let name_end = (name_at..i).rev().find(|k| !self.at(*k).is_some_and(is_space)).map_or(name_at, |k| k + 1);
            if name_end == name_at {
                return Err(bad(i));
            }
            let name = self.text(name_at, name_end);
            i = self.skip_space(i + 1);
            let quote = match self.at(i) {
                Some(q @ ('"' | '\'')) => q,
                _ => return Err(bad(i)),
            };
            let value_at = i + 1;
            i = value_at;
            loop {
                match self.at(i) {
                    Some(c) if c == quote => break,
                    Some(c) if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') => i += 1,
                    _ => return Err(bad(i)),
                }
            }
            Ok(Some((name, value_at, self.text(value_at, i), i + 1)))
        };
        let Some((name, name_at, _, mut next)) = pseudo(at + 5)? else { return Err(bad(at + 5)) };
        if name != "version" {
            return Err(bad(self.skip_space(at + 5).min(name_at)));
        }
        let mut standalone = false;
        let mut encoding = None;
        while let Some((name, value_at, value, after)) = pseudo(next)? {
            let name_at = self.skip_space(next);
            if name == "encoding" && encoding.is_none() {
                if !value.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    return Err(bad(value_at));
                }
                encoding = Some((value, value_at));
                next = after;
                continue;
            }
            if name != "standalone" {
                return Err(bad(name_at));
            }
            standalone = match value.as_str() {
                "yes" => true,
                "no" => false,
                _ => return Err(bad(value_at)),
            };
            let tail = self.skip_space(after);
            if tail != stop {
                return Err(bad(tail));
            }
            return Ok((end, standalone, encoding));
        }
        Ok((end, standalone, encoding))
    }

    /// The token that starts at `i`, which must be a character: what XML's prolog and its DTD are read as, and where it ends. A
    /// token that expat only completes at the end of the text is read as complete there.
    fn ptok(&self, i: usize) -> Result<(Tok, usize), Stop> {
        let Some(c) = self.at(i) else { return Err(Stop::At("no element found", i)) };
        let after = |j: usize| self.at(j);
        match c {
            '"' | '\'' => {
                let mut j = i + 1;
                loop {
                    match self.at(j) {
                        None => return Err(Stop::At(UNCLOSED, i)),
                        Some(q) if q == c => break,
                        Some(c) if !xml_char(c) => return Err(self.invalid(j)),
                        Some(_) => j += 1,
                    }
                }
                match after(j + 1) {
                    None => Err(Stop::At(UNCLOSED, i)),
                    Some(f) if is_space(f) || matches!(f, '>' | '%' | '[') => Ok((Tok::Literal, j + 1)),
                    Some(_) => Err(self.invalid(j + 1)),
                }
            }
            '<' => match after(i + 1) {
                None => Err(Stop::At(UNCLOSED, i)),
                Some('!') => self.declaration_token(i),
                Some('?') => {
                    let (end, declaration) = self.instruction(i)?;
                    Ok((if declaration { Tok::XmlDecl } else { Tok::Pi }, end))
                }
                Some(n) if name_start(n) || !n.is_ascii() => Ok((Tok::Instance, i)),
                Some(_) => Err(self.invalid(i + 1)),
            },
            '%' => match after(i + 1) {
                None => Err(Stop::At(UNCLOSED, i)),
                Some(n) if is_space(n) || n == '%' => Ok((Tok::Percent, i + 1)),
                Some(n) if name_start(n) => {
                    let mut j = i + 1;
                    while self.at(j).is_some_and(name_char) {
                        j += 1;
                    }
                    match self.at(j) {
                        Some(';') => Ok((Tok::PeRef, j + 1)),
                        None => Err(Stop::At(UNCLOSED, i)),
                        Some(_) => Err(self.invalid(j)),
                    }
                }
                Some(_) => Err(self.invalid(i + 1)),
            },
            '#' => match after(i + 1) {
                None => Err(Stop::At(UNCLOSED, i)),
                Some(n) if name_start(n) => {
                    let mut end = i + 2;
                    while self.at(end).is_some_and(|c| name_char(c) && c != ':') {
                        end += 1;
                    }
                    match self.at(end) {
                        None => Ok((Tok::Pound(self.text(i + 1, end)), end)),
                        Some(f) if is_space(f) || matches!(f, ')' | '>' | '%' | '|') => Ok((Tok::Pound(self.text(i + 1, end)), end)),
                        Some(_) => Err(self.invalid(end)),
                    }
                }
                Some(_) => Err(self.invalid(i + 1)),
            },
            _ if is_space(c) => Ok((Tok::S, self.skip_space(i))),
            ',' => Ok((Tok::Comma, i + 1)),
            '|' => Ok((Tok::Verbar, i + 1)),
            '>' => Ok((Tok::DeclClose, i + 1)),
            '[' => Ok((Tok::OpenBracket, i + 1)),
            '(' => Ok((Tok::OpenParen, i + 1)),
            ']' => match (after(i + 1), after(i + 2)) {
                (Some(']'), None) => Err(Stop::At(UNCLOSED, i)),
                (Some(']'), Some('>')) => Ok((Tok::CondClose, i + 3)),
                _ => Ok((Tok::CloseBracket, i + 1)),
            },
            ')' => match after(i + 1) {
                None => Ok((Tok::CloseParen('\0'), i + 1)),
                Some(m @ ('*' | '?' | '+')) => Ok((Tok::CloseParen(m), i + 2)),
                Some(f) if is_space(f) || matches!(f, '>' | ',' | '|' | ')') => Ok((Tok::CloseParen('\0'), i + 1)),
                Some(_) => Err(self.invalid(i + 1)),
            },
            c if name_start(c) || c == ':' || c.is_ascii_digit() || matches!(c, '.' | '-') || name_char(c) => {
                let token = name_start(c) || c == ':';
                let end = self.plain_name(i)?;
                let text = self.text(i, end);
                // A name with a colon is a qualified name only when one colon separates two names; any other is a name token no
                // declaration takes for a name.
                let named = |text: String| match text.split_once(':') {
                    None => Tok::Name(text),
                    Some((prefix, local)) if !prefix.is_empty() && local.starts_with(name_start) && !local.contains(':') => Tok::Prefixed(text),
                    Some(_) => Tok::Nmtoken,
                };
                let token = token && !text.starts_with(':');
                match self.at(end) {
                    None => Ok((if token { named(text) } else { Tok::Nmtoken }, end)),
                    Some(f) if is_space(f) || matches!(f, '>' | ')' | ',' | '|' | '[' | '%') => Ok((if token { named(text) } else { Tok::Nmtoken }, end)),
                    Some(m @ ('+' | '*' | '?')) if token => Ok((Tok::NameSuffix(text, m), end + 1)),
                    Some(_) => Err(self.invalid(end)),
                }
            }
            _ => Err(self.invalid(i)),
        }
    }

    /// The token `<!` opens at `i`: a comment, a conditional section's opening, or a declaration's keyword.
    fn declaration_token(&self, i: usize) -> Result<(Tok, usize), Stop> {
        match self.at(i + 2) {
            None => Err(Stop::At(UNCLOSED, i)),
            Some('-') => match self.at(i + 3) {
                None => Err(Stop::At(UNCLOSED, i)),
                Some('-') => Ok((Tok::Comment, self.comment(i)?)),
                Some(_) => Err(self.invalid(i + 3)),
            },
            Some('[') => Ok((Tok::CondOpen, i + 3)),
            Some(n) if n.is_ascii_alphabetic() || n == '_' => {
                let mut j = i + 3;
                while self.at(j).is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
                    j += 1;
                }
                match self.at(j) {
                    None => Err(Stop::At(UNCLOSED, i)),
                    Some('%') => match self.at(j + 1) {
                        None => Err(Stop::At(UNCLOSED, i)),
                        Some(f) if is_space(f) || f == '%' => Err(Stop::At(INVALID, j)),
                        Some(_) => Ok((Tok::DeclOpen(self.text(i + 2, j)), j)),
                    },
                    Some(f) if is_space(f) => Ok((Tok::DeclOpen(self.text(i + 2, j)), j)),
                    Some(_) => Err(self.invalid(j)),
                }
            }
            Some(_) => Err(self.invalid(i + 2)),
        }
    }

    /// The prolog from `i`: where the root element opens, and the attribute defaults its DTD declares (element, attribute, value).
    fn prolog(&mut self, mut i: usize, standalone: bool) -> Result<(usize, Vec<Default>), Stop> {
        let mut defaults = Vec::new();
        let mut doctype = false;
        loop {
            let (token, next) = self.ptok(i)?;
            match token {
                Tok::S | Tok::Comment | Tok::Pi => i = next,
                Tok::XmlDecl => return Err(Stop::At("XML or text declaration not at start of entity", i)),
                Tok::Instance => return Ok((i, defaults)),
                Tok::DeclOpen(name) if name == "DOCTYPE" && !doctype => {
                    doctype = true;
                    let (end, found) = self.doctype(next, standalone)?;
                    defaults = found;
                    i = end;
                }
                Tok::PeRef => return Err(Stop::Unsure),
                _ => return Err(Stop::At("syntax error", i)),
            }
        }
    }

    /// The document type declaration whose keyword ends at `i`: where it ends, the attribute defaults it declares, and whether
    /// it leaves an entity free to be declared elsewhere (an external subset, a parameter entity reference).
    fn doctype(&self, mut i: usize, standalone: bool) -> Result<(usize, Vec<Default>), Stop> {
        let syntax = |at: usize| Stop::At("syntax error", at);
        let mut defaults: Vec<Default> = Vec::new();
        // The tokens of one declaration at a time, space between them skipped.
        let mut next = |i: &mut usize| -> Result<Located, Stop> {
            loop {
                let (token, end) = self.ptok(*i)?;
                if token == Tok::S {
                    *i = end;
                    continue;
                }
                let start = *i;
                *i = end;
                return Ok((token, start, end));
            }
        };
        let (name, at, _) = next(&mut i)?;
        if !matches!(name, Tok::Name(_) | Tok::Prefixed(_)) {
            return Err(syntax(at));
        }
        let (mut token, mut at, _) = next(&mut i)?;
        if let Tok::Name(word) = &token {
            match word.as_str() {
                "PUBLIC" => {
                    let (literal, lit_at, _) = next(&mut i)?;
                    if literal != Tok::Literal {
                        return Err(syntax(lit_at));
                    }
                    self.public_id(lit_at)?;
                }
                "SYSTEM" => {}
                _ => return Err(syntax(at)),
            }
            let (literal, lit_at, _) = next(&mut i)?;
            if literal != Tok::Literal {
                return Err(syntax(lit_at));
            }
            self.lenient.set(!standalone);
            (token, at, _) = next(&mut i)?;
        }
        match token {
            Tok::DeclClose => return Ok((i, defaults)),
            Tok::OpenBracket => {}
            _ => return Err(syntax(at)),
        }
        let mut keep = !self.lenient.get();
        loop {
            let (token, at, _) = next(&mut i)?;
            match token {
                Tok::Comment | Tok::Pi => {}
                Tok::XmlDecl => return Err(Stop::At("XML or text declaration not at start of entity", at)),
                Tok::PeRef => {
                    self.lenient.set(!standalone);
                    keep = standalone;
                }
                Tok::CloseBracket => {
                    let (close, close_at, _) = next(&mut i)?;
                    return match close {
                        Tok::DeclClose => Ok((i, defaults)),
                        _ => Err(syntax(close_at)),
                    };
                }
                Tok::DeclOpen(word) => match word.as_str() {
                    "ATTLIST" => self.attlist(&mut i, &mut next, keep, &mut defaults)?,
                    "ELEMENT" => self.element_decl(&mut i, &mut next)?,
                    "NOTATION" => self.notation(&mut i, &mut next)?,
                    "ENTITY" => return Err(Stop::Unsure),
                    _ => return Err(syntax(at)),
                },
                _ => return Err(syntax(at)),
            }
        }
    }

    /// A public identifier holds only letters, digits, space, line breaks and `-'()+,./:=?;!*#@$_%`.
    fn public_id(&self, literal: usize) -> Result<(), Stop> {
        let mut j = literal + 1;
        while let Some(c) = self.at(j) {
            if self.at(literal) == Some(c) {
                break;
            }
            if !(c.is_ascii_alphanumeric() || matches!(c, ' ' | '\n' | '\r' | '-' | '\'' | '(' | ')' | '+' | ',' | '.' | '/' | ':' | '=' | '?' | ';' | '!' | '*' | '#' | '@' | '$' | '_' | '%')) {
                return Err(Stop::At("illegal character(s) in public id", j));
            }
            j += 1;
        }
        Ok(())
    }

    /// `<!ATTLIST element (attribute type default)*>`, its keyword read.
    fn attlist(&self, i: &mut usize, next: &mut impl FnMut(&mut usize) -> Result<Located, Stop>, keep: bool, defaults: &mut Vec<Default>) -> Result<(), Stop> {
        let syntax = |at: usize| Stop::At("syntax error", at);
        let (element, at, _) = next(i)?;
        let (Tok::Name(element) | Tok::Prefixed(element)) = element else { return Err(syntax(at)) };
        loop {
            let (token, at, _) = next(i)?;
            let attribute = match token {
                Tok::DeclClose => return Ok(()),
                Tok::Name(attribute) | Tok::Prefixed(attribute) => attribute,
                _ => return Err(syntax(at)),
            };
            let (kind, at, _) = next(i)?;
            let mut cdata = false;
            match kind {
                Tok::Name(word) if word == "NOTATION" => {
                    let (open, at, _) = next(i)?;
                    if open != Tok::OpenParen {
                        return Err(syntax(at));
                    }
                    loop {
                        let (member, at, _) = next(i)?;
                        if !matches!(member, Tok::Name(_)) {
                            return Err(syntax(at));
                        }
                        let (follow, at, _) = next(i)?;
                        match follow {
                            Tok::Verbar => {}
                            Tok::CloseParen('\0') => break,
                            _ => return Err(syntax(at)),
                        }
                    }
                }
                Tok::Name(word) if matches!(word.as_str(), "CDATA" | "ID" | "IDREF" | "IDREFS" | "ENTITY" | "ENTITIES" | "NMTOKEN" | "NMTOKENS") => cdata = word == "CDATA",
                Tok::OpenParen => loop {
                    let (member, at, _) = next(i)?;
                    if !matches!(member, Tok::Name(_) | Tok::Prefixed(_) | Tok::Nmtoken) {
                        return Err(syntax(at));
                    }
                    let (follow, at, _) = next(i)?;
                    match follow {
                        Tok::Verbar => {}
                        Tok::CloseParen('\0') => break,
                        _ => return Err(syntax(at)),
                    }
                },
                _ => return Err(syntax(at)),
            }
            let (default, at, end) = next(i)?;
            let literal = match default {
                Tok::Pound(word) if matches!(word.as_str(), "IMPLIED" | "REQUIRED") => continue,
                Tok::Pound(word) if word == "FIXED" => {
                    let (literal, lit_at, lit_end) = next(i)?;
                    if literal != Tok::Literal {
                        return Err(syntax(lit_at));
                    }
                    (lit_at, lit_end)
                }
                Tok::Literal => (at, end),
                _ => return Err(syntax(at)),
            };
            let value = self.default_value(literal.0, literal.1 - 1, cdata)?;
            if keep && !defaults.iter().any(|(e, a, _)| *e == element && *a == attribute) {
                defaults.push((element.clone(), attribute, value));
            }
        }
    }

    /// The value an attribute default's literal (opening at `literal`, closing at `close`) gives its attribute: references read,
    /// white space made a space and, but for a text attribute, collapsed.
    fn default_value(&self, literal: usize, close: usize, cdata: bool) -> Result<String, Stop> {
        let mut value = String::new();
        let mut j = literal + 1;
        while j < close {
            match self.at(j) {
                Some('<') => return Err(Stop::At(INVALID, j)),
                Some('&') => {
                    // The literal's text ends at its closing quote, so a reference cut off by it is invalid at its `&`.
                    let (next, problem) = match self.reference(j, literal, true) {
                        Err(Stop::At(_, at)) if at >= close => return Err(Stop::At(INVALID, j)),
                        found => found?,
                    };
                    if let Some(reason) = problem {
                        if !self.lenient.get() {
                            return Err(Stop::At(reason, literal));
                        }
                    }
                    value.push_str(&self.referenced(j, next));
                    j = next;
                }
                Some(c) => {
                    value.push(if is_space(c) { ' ' } else { c });
                    j += 1;
                }
                None => return Err(Stop::At(UNCLOSED, literal)),
            }
        }
        Ok(if cdata { value } else { value.split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ") })
    }

    /// What the reference at `from..to` stands for: a character, a predefined entity's, or nothing for one skipped.
    fn referenced(&self, from: usize, to: usize) -> String {
        let name = self.text(from + 1, to - 1);
        if let Some(number) = name.strip_prefix('#') {
            let code = match number.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            return code.ok().and_then(char::from_u32).map(String::from).unwrap_or_default();
        }
        match name.as_str() {
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" => "'",
            _ => "",
        }
        .to_string()
    }

    /// `<!ELEMENT name content>`, its keyword read: the content model is checked as expat's role machine reads it.
    fn element_decl(&self, i: &mut usize, next: &mut impl FnMut(&mut usize) -> Result<Located, Stop>) -> Result<(), Stop> {
        let syntax = |at: usize| Stop::At("syntax error", at);
        let (name, at, _) = next(i)?;
        if !matches!(name, Tok::Name(_) | Tok::Prefixed(_)) {
            return Err(syntax(at));
        }
        let (token, at, _) = next(i)?;
        let close = |i: &mut usize, next: &mut dyn FnMut(&mut usize) -> Result<Located, Stop>| -> Result<(), Stop> {
            let (token, at, _) = next(i)?;
            if token == Tok::DeclClose {
                Ok(())
            } else {
                Err(syntax(at))
            }
        };
        match token {
            Tok::Name(word) if word == "EMPTY" || word == "ANY" => close(i, next),
            Tok::OpenParen => {
                let (first, at, _) = next(i)?;
                match first {
                    Tok::Pound(word) if word == "PCDATA" => {
                        let (follow, at, _) = next(i)?;
                        match follow {
                            Tok::CloseParen('\0' | '*') => return close(i, next),
                            Tok::Verbar => {}
                            _ => return Err(syntax(at)),
                        }
                        loop {
                            let (member, at, _) = next(i)?;
                            if !matches!(member, Tok::Name(_) | Tok::Prefixed(_)) {
                                return Err(syntax(at));
                            }
                            let (follow, at, _) = next(i)?;
                            match follow {
                                Tok::CloseParen('*') => return close(i, next),
                                Tok::Verbar => {}
                                _ => return Err(syntax(at)),
                            }
                        }
                    }
                    Tok::OpenParen | Tok::Name(_) | Tok::Prefixed(_) | Tok::NameSuffix(..) => {
                        let mut level = 1usize;
                        let mut token = first;
                        let mut at = at;
                        loop {
                            // A group's open or an item.
                            match token {
                                Tok::OpenParen => level += 1,
                                Tok::Name(_) | Tok::Prefixed(_) | Tok::NameSuffix(..) => {
                                    // After an item: a separator opens the next one, a close ends the group.
                                    loop {
                                        let (follow, follow_at, _) = next(i)?;
                                        match follow {
                                            Tok::Comma | Tok::Verbar => break,
                                            Tok::CloseParen(_) => {
                                                level -= 1;
                                                if level == 0 {
                                                    return close(i, next);
                                                }
                                            }
                                            _ => return Err(syntax(follow_at)),
                                        }
                                    }
                                }
                                _ => return Err(syntax(at)),
                            }
                            (token, at, _) = next(i)?;
                        }
                    }
                    _ => Err(syntax(at)),
                }
            }
            _ => Err(syntax(at)),
        }
    }

    /// `<!NOTATION name SYSTEM literal>` or `PUBLIC literal [literal]`, its keyword read.
    fn notation(&self, i: &mut usize, next: &mut impl FnMut(&mut usize) -> Result<Located, Stop>) -> Result<(), Stop> {
        let syntax = |at: usize| Stop::At("syntax error", at);
        let (name, at, _) = next(i)?;
        if !matches!(name, Tok::Name(_)) {
            return Err(syntax(at));
        }
        let (word, at, _) = next(i)?;
        let Tok::Name(word) = word else { return Err(syntax(at)) };
        let (literal, at, _) = next(i)?;
        match word.as_str() {
            "SYSTEM" => {
                if literal != Tok::Literal {
                    return Err(syntax(at));
                }
            }
            "PUBLIC" => {
                if literal != Tok::Literal {
                    return Err(syntax(at));
                }
                self.public_id(at)?;
                let (follow, at, _) = next(i)?;
                match follow {
                    Tok::Literal => {}
                    Tok::DeclClose => return Ok(()),
                    _ => return Err(syntax(at)),
                }
            }
            _ => return Err(syntax(at)),
        }
        let (close, at, _) = next(i)?;
        if close == Tok::DeclClose {
            Ok(())
        } else {
            Err(syntax(at))
        }
    }

    /// The end of the CDATA section that opens at `i` (`<![`).
    fn cdata(&self, i: usize) -> Result<usize, Stop> {
        let body = i + 3;
        if self.at(body + 5).is_none() {
            return Err(Stop::At(UNCLOSED, i));
        }
        for (k, expected) in "CDATA[".chars().enumerate() {
            if self.at(body + k) != Some(expected) {
                return Err(self.invalid(body + k));
            }
        }
        let mut j = body + 6;
        loop {
            match self.at(j) {
                None => return Err(Stop::At("unclosed CDATA section", j)),
                Some(']') => {
                    if self.starts(j, "]]>") {
                        return Ok(j + 3);
                    }
                    if self.at(j + 1).is_none() || (self.at(j + 1) == Some(']') && self.at(j + 2).is_none()) {
                        return Err(Stop::At("unclosed CDATA section", j));
                    }
                    j += 1;
                }
                Some(c) if !xml_char(c) => return Err(self.invalid(j)),
                Some(_) => j += 1,
            }
        }
    }

    /// `<!` that opens neither a comment nor a section: expat expects `--` and names the character that is not one.
    fn bang(&self, i: usize) -> Stop {
        match self.at(i + 2) {
            None => Stop::At(UNCLOSED, i),
            Some('-') => match self.at(i + 3) {
                None => Stop::At(UNCLOSED, i),
                Some(_) => self.invalid(i + 3),
            },
            Some(_) => self.invalid(i + 2),
        }
    }

    /// The end of the comment that opens at `i`.
    fn comment(&self, i: usize) -> Result<usize, Stop> {
        let mut j = i + 4;
        loop {
            match self.at(j) {
                None => return Err(Stop::At(UNCLOSED, i)),
                Some(c) if !xml_char(c) => return Err(self.invalid(j)),
                Some('-') if self.at(j + 1) == Some('-') => {
                    return match self.at(j + 2) {
                        None => Err(Stop::At(UNCLOSED, i)),
                        Some('>') => Ok(j + 3),
                        Some(_) => Err(self.invalid(j + 2)),
                    };
                }
                Some(_) => j += 1,
            }
        }
    }

    /// The end of the element that opens at `open`, its content and end tag read.
    fn element(&mut self, open: usize) -> Result<usize, Stop> {
        let mut stack: Vec<String> = Vec::new();
        let mut i = open;
        loop {
            match self.at(i) {
                None => return Err(Stop::At("no element found", i)),
                Some('<') => match self.at(i + 1) {
                    None => return Err(Stop::At(UNCLOSED, i)),
                    Some('/') => {
                        let name_at = i + 2;
                        if !self.at(name_at).is_some_and(name_start) {
                            return Err(match self.at(name_at) {
                                None => Stop::At(UNCLOSED, i),
                                Some(_) => self.invalid(name_at),
                            });
                        }
                        let end = self.plain_name(name_at)?;
                        let close = self.skip_space(end);
                        match self.at(close) {
                            None => return Err(Stop::At(UNCLOSED, i)),
                            Some('>') => {}
                            Some(_) => return Err(self.invalid(close)),
                        }
                        let name: String = self.text(name_at, end);
                        if stack.pop().as_deref() != Some(name.as_str()) {
                            return Err(Stop::At("mismatched tag", name_at));
                        }
                        self.scopes.pop();
                        i = close + 1;
                        if stack.is_empty() {
                            return Ok(i);
                        }
                    }
                    Some('!') if self.starts(i, "<!--") => i = self.comment(i)?,
                    Some('!') if self.at(i + 2) == Some('[') => i = self.cdata(i)?,
                    Some('!') => return Err(self.bang(i)),
                    Some('?') => {
                        let (end, declaration) = self.instruction(i)?;
                        if declaration {
                            return Err(Stop::At("XML or text declaration not at start of entity", i));
                        }
                        i = end;
                    }
                    Some(n) if name_start(n) => {
                        let (end, name, closed) = self.start_tag(i)?;
                        i = end;
                        if closed {
                            self.scopes.pop();
                            if stack.is_empty() {
                                return Ok(i);
                            }
                        } else {
                            stack.push(name);
                        }
                    }
                    Some(_) => return Err(self.invalid(i + 1)),
                },
                Some('&') => i = self.reference(i, i, false)?.0,
                Some(']') if self.starts(i, "]]>") => return Err(self.invalid(i + 2)),
                Some(c) if !xml_char(c) => return Err(self.invalid(i)),
                Some(_) => i += 1,
            }
        }
    }

    /// A start tag at `open`: where it ends, the element's name, and whether it closes itself. Its prefixes are bound for the
    /// content that follows.
    fn start_tag(&mut self, open: usize) -> Result<(usize, String, bool), Stop> {
        let name_end = self.name(open + 1)?;
        let name: String = self.text(open + 1, name_end);
        let mut attributes: Vec<Attribute> =
            Vec::new();
        let mut i = name_end;
        let mut spaced = false;
        let closed = loop {
            let after = self.skip_space(i);
            spaced = spaced || after > i;
            i = after;
            let Some(c) = self.at(i) else {
                return Err(Stop::At(UNCLOSED, open));
            };
            match c {
                '>' => break false,
                '/' => match self.at(i + 1) {
                    None => return Err(Stop::At(UNCLOSED, open)),
                    Some('>') => {
                        i += 1;
                        break true;
                    }
                    Some(_) => return Err(self.invalid(i + 1)),
                },
                _ if !spaced => {
                    return Err(self.invalid(i))
                }
                _ if name_start(c) => {
                    let end = self.name(i)?;
                    let attribute: String = self.text(i, end);
                    let eq = self.skip_space(end);
                    match self.at(eq) {
                        None => return Err(Stop::At(UNCLOSED, open)),
                        Some('=') => {}
                        Some(_) => return Err(self.invalid(eq)),
                    }
                    let quote_at = self.skip_space(eq + 1);
                    let quote = match self.at(quote_at) {
                        None => return Err(Stop::At(UNCLOSED, open)),
                        Some(q @ ('"' | '\'')) => q,
                        Some(_) => return Err(self.invalid(quote_at)),
                    };
                    let mut j = quote_at + 1;
                    let mut pending = None;
                    loop {
                        match self.at(j) {
                            None => return Err(Stop::At(UNCLOSED, open)),
                            Some(q) if q == quote => break,
                            Some('<') => return Err(self.invalid(j)),
                            Some('&') => {
                                let (next, problem) = self.reference(j, open, true)?;
                                pending = pending.or(problem.map(|reason| (reason, if reason == "undefined entity" { open } else { j })));
                                j = next;
                            }
                            Some(c) if !xml_char(c) => return Err(self.invalid(j)),
                            Some(_) => j += 1,
                        }
                    }
                    let value = self.decode(quote_at + 1, j);
                    let binding = self.binding(&attribute, &value)?;
                    attributes.push((attribute, i, pending, binding, value));
                    i = j + 1;
                    spaced = false;
                }
                _ => {
                    return Err(self.invalid(i))
                }
            }
        };
        // The tag is scanned whole: its attributes' values are read in order, then its prefixes resolved.
        let mut seen = HashSet::new();
        for (attribute, at, pending, binding, _) in &attributes {
            if let Some((reason, found)) = pending {
                return Err(Stop::At(reason, *found));
            }
            if !seen.insert(attribute.as_str()) {
                return Err(Stop::At("duplicate attribute", *at));
            }
            if let Some(reason) = binding {
                return Err(Stop::At(reason, open));
            }
        }
        let bound: Vec<String> = attributes
            .iter()
            .filter_map(|(a, _, _, _, _)| a.strip_prefix("xmlns:"))
            .map(str::to_string)
            .collect();
        if self.root.is_none() {
            self.root_bound = bound.clone();
            self.root = Some(attributes.iter().filter(|(a, ..)| !a.contains(':') && a != "xmlns").map(|(a, _, _, _, v)| (a.clone(), v.clone())).collect());
        }
        self.scopes.push(bound);
        let prefixes = std::iter::once(name.as_str()).chain(
            attributes
                .iter()
                .map(|(a, _, _, _, _)| a.as_str())
                .filter(|a| *a != "xmlns" && !a.starts_with("xmlns:")),
        );
        for qualified in prefixes {
            if let Some((prefix, local)) = qualified.split_once(':') {
                if prefix.is_empty() || local.is_empty() || local.contains(':') {
                    return Err(Stop::Unsure);
                }
                if !self.scopes.iter().flatten().any(|bound| bound == prefix) {
                    return Err(Stop::At("unbound prefix", open));
                }
            }
        }
        Ok((i + 1, name, closed))
    }

    /// What an `xmlns` attribute breaks: an empty prefix binding or the reserved `xml` prefix bound to another namespace. A value
    /// with a reference, or a binding of the reserved `xmlns` prefix, is not modeled.
    fn binding(&self, attribute: &str, value: &str) -> Result<Option<&'static str>, Stop> {
        const XML: &str = "http://www.w3.org/XML/1998/namespace";
        const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
        let prefix = match attribute.strip_prefix("xmlns:") {
            Some(prefix) => Some(prefix),
            None if attribute == "xmlns" => None,
            None => return Ok(None),
        };
        Ok(if prefix == Some("xmlns") {
            Some("reserved prefix (xmlns) must not be declared or undeclared")
        } else if prefix.is_some() && value.is_empty() {
            Some("must not undeclare prefix")
        } else if prefix == Some("xml") && value != XML {
            Some("reserved prefix (xml) must not be undeclared or bound to another namespace name")
        } else if prefix != Some("xml") && (value == XML || value == XMLNS) {
            Some("prefix must not be bound to one of the reserved namespace names")
        } else {
            None
        })
    }

    /// An attribute value's text as a parser hands it on: references read, white space a space.
    fn decode(&self, from: usize, to: usize) -> String {
        let mut value = String::new();
        let mut j = from;
        while j < to {
            match self.at(j) {
                Some('&') => {
                    let end = (j..to).find(|k| self.at(*k) == Some(';')).map_or(to, |k| k + 1);
                    value.push_str(&self.referenced(j, end));
                    j = end;
                }
                Some(c) => {
                    value.push(if is_space(c) { ' ' } else { c });
                    j += 1;
                }
                None => break,
            }
        }
        value
    }

    /// The reference at `at` and where it ends. A problem with what it names is `Some` inside an attribute value, where expat
    /// reports it with the tag, and an error in content.
    fn reference(
        &self,
        at: usize,
        tag: usize,
        in_value: bool,
    ) -> Result<(usize, Option<&'static str>), Stop> {
        let cut = if in_value { tag } else { at };
        let mut i = at + 1;
        let hash = self.at(i) == Some('#');
        if hash {
            i += 1;
        }
        let hex = hash && self.at(i) == Some('x');
        if hex {
            i += 1;
        }
        let from = i;
        if hash {
            while self.at(i).is_some_and(|c| {
                if hex {
                    c.is_ascii_hexdigit()
                } else {
                    c.is_ascii_digit()
                }
            }) {
                i += 1;
            }
            if i == from {
                return Err(match self.at(i) {
                    None => Stop::At(UNCLOSED, cut),
                    Some(_) => self.invalid(i),
                });
            }
        } else {
            match self.at(i) {
                None => return Err(Stop::At(UNCLOSED, cut)),
                Some(c) if name_start(c) => {
                    while self.at(i).is_some_and(|c| name_char(c) && c != ':') {
                        i += 1;
                    }
                }
                Some(_) => return Err(self.invalid(i)),
            }
        }
        match self.at(i) {
            None => return Err(Stop::At(UNCLOSED, cut)),
            Some(';') => {}
            Some(_) => return Err(self.invalid(i)),
        }
        let problem = if hash {
            let digits: String = self.text(from, i);
            let code = u32::from_str_radix(&digits, if hex { 16 } else { 10 })
                .ok()
                .and_then(char::from_u32);
            if code.is_some_and(xml_char) {
                None
            } else {
                Some("reference to invalid character number")
            }
        } else {
            let name: String = self.text(from, i);
            (!matches!(name.as_str(), "amp" | "lt" | "gt" | "quot" | "apos"))
                .then_some("undefined entity")
        };
        match (problem, in_value) {
            (Some("undefined entity"), false) if self.lenient.get() => Err(Stop::Text(format!("undefined entity &{};", self.text(from, i)), at)),
            (Some("undefined entity"), true) if self.lenient.get() => Ok((i + 1, None)),
            (Some(reason), false) => Err(Stop::At(reason, at)),
            (Some("undefined entity"), true) => Ok((i + 1, problem)),
            (Some(reason), true) => Ok((i + 1, Some(reason))),
            (None, _) => Ok((i + 1, None)),
        }
    }
}
