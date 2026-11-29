//! `pygments.lexers.data.JsonLexer` (Pygments 2.21.0, `data.py:436-698`).
//!
//! A hand-written `Lexer.get_tokens_unprocessed` over one pass of
//! characters, not a `RegexLexer`: each flag below is the Python local of the
//! same name, and the branches keep `data.py`'s `if`/`elif` order, whose
//! fall-through to the dispatch is what splits a token at its first foreign
//! character. A string waits in `queue` until the next significant character
//! says whether it was an object key (`Name.Tag`) or a value.

use crate::pygments_lexer::{Span, Tok, ERROR, WHITESPACE};

const KEYWORD_CONSTANT: Tok = "Token.Keyword.Constant";
const NUMBER_FLOAT: Tok = "Token.Literal.Number.Float";
const NUMBER_INTEGER: Tok = "Token.Literal.Number.Integer";
const PUNCTUATION: Tok = "Token.Punctuation";
const COMMENT_SINGLE: Tok = "Token.Comment.Single";
const COMMENT_MULTILINE: Tok = "Token.Comment.Multiline";
const STRING_DOUBLE: Tok = "Token.Literal.String.Double";
const NAME_TAG: Tok = "Token.Name.Tag";

fn is_integer(c: char) -> bool {
    c == '-' || c.is_ascii_digit()
}

fn is_float(c: char) -> bool {
    matches!(c, '.' | 'e' | 'E' | '+')
}

fn is_constant(c: char) -> bool {
    "truefalsenull".contains(c)
}

fn is_punctuation(c: char) -> bool {
    matches!(c, '{' | '}' | '[' | ']' | ',')
}

fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\r' | '\t')
}

/// Tokenize `text` into `(token type, start byte, end byte)` spans.
pub fn tokenize(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut queue: Vec<Span> = Vec::new();
    let mut in_string = false;
    let mut in_escape = false;
    let mut in_unicode_escape = 0;
    let mut in_whitespace = false;
    let mut in_constant = false;
    let mut in_number = false;
    let mut in_float = false;
    let mut in_punctuation = false;
    let mut in_comment_single = false;
    let mut in_comment_multiline = false;
    let mut expecting_second_comment_opener = false;
    let mut expecting_second_comment_closer = false;
    let mut start = 0;

    for (stop, character) in text.char_indices() {
        let after = stop + character.len_utf8();
        if in_string {
            if in_unicode_escape > 0 {
                if character.is_ascii_hexdigit() {
                    in_unicode_escape -= 1;
                    if in_unicode_escape == 0 {
                        in_escape = false;
                    }
                } else {
                    in_unicode_escape = 0;
                    in_escape = false;
                }
            } else if in_escape {
                if character == 'u' {
                    in_unicode_escape = 4;
                } else {
                    in_escape = false;
                }
            } else if character == '\\' {
                in_escape = true;
            } else if character == '"' {
                queue.push((STRING_DOUBLE, start, after));
                in_string = false;
                in_escape = false;
                in_unicode_escape = 0;
            }
            continue;
        } else if in_whitespace {
            if is_whitespace(character) {
                continue;
            }
            let sink = if queue.is_empty() { &mut out } else { &mut queue };
            sink.push((WHITESPACE, start, stop));
            in_whitespace = false;
        } else if in_constant {
            if is_constant(character) {
                continue;
            }
            out.push((KEYWORD_CONSTANT, start, stop));
            in_constant = false;
        } else if in_number {
            if is_integer(character) {
                continue;
            } else if is_float(character) {
                in_float = true;
                continue;
            }
            out.push((if in_float { NUMBER_FLOAT } else { NUMBER_INTEGER }, start, stop));
            in_number = false;
            in_float = false;
        } else if in_punctuation {
            if is_punctuation(character) {
                continue;
            }
            out.push((PUNCTUATION, start, stop));
            in_punctuation = false;
        } else if in_comment_single {
            if character != '\n' {
                continue;
            }
            let sink = if queue.is_empty() { &mut out } else { &mut queue };
            sink.push((COMMENT_SINGLE, start, stop));
            in_comment_single = false;
        } else if in_comment_multiline {
            if character == '*' {
                expecting_second_comment_closer = true;
            } else if expecting_second_comment_closer {
                expecting_second_comment_closer = false;
                if character == '/' {
                    let sink = if queue.is_empty() { &mut out } else { &mut queue };
                    sink.push((COMMENT_MULTILINE, start, after));
                    in_comment_multiline = false;
                }
            }
            continue;
        } else if expecting_second_comment_opener {
            expecting_second_comment_opener = false;
            if character == '/' {
                in_comment_single = true;
                continue;
            } else if character == '*' {
                in_comment_multiline = true;
                continue;
            }
            out.append(&mut queue);
            out.push((ERROR, start, stop));
        }

        start = stop;

        if character == '"' {
            in_string = true;
        } else if is_whitespace(character) {
            in_whitespace = true;
        } else if matches!(character, 'f' | 'n' | 't') {
            out.append(&mut queue);
            in_constant = true;
        } else if is_integer(character) {
            out.append(&mut queue);
            in_number = true;
        } else if character == ':' {
            for (token, from, to) in queue.drain(..) {
                out.push((if token == STRING_DOUBLE { NAME_TAG } else { token }, from, to));
            }
            in_punctuation = true;
        } else if is_punctuation(character) {
            out.append(&mut queue);
            in_punctuation = true;
        } else if character == '/' {
            expecting_second_comment_opener = true;
        } else {
            out.append(&mut queue);
            out.push((ERROR, start, after));
        }
    }

    out.append(&mut queue);
    let rest = text.len();
    if in_string {
        out.push((ERROR, start, rest));
    } else if in_float {
        out.push((NUMBER_FLOAT, start, rest));
    } else if in_number {
        out.push((NUMBER_INTEGER, start, rest));
    } else if in_constant {
        out.push((KEYWORD_CONSTANT, start, rest));
    } else if in_whitespace {
        out.push((WHITESPACE, start, rest));
    } else if in_punctuation {
        out.push((PUNCTUATION, start, rest));
    } else if in_comment_single {
        out.push((COMMENT_SINGLE, start, rest));
    } else if in_comment_multiline || expecting_second_comment_opener {
        out.push((ERROR, start, rest));
    }
    out
}
