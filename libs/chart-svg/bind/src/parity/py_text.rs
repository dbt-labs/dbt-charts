//! Python's text operations that display text reaches through jinja2 3.1.6 and minijinja lacks: the filters `truncate`,
//! `wordcount`, `center` and `filesizeformat`, and the `str` methods the sandbox calls. Each is the CPython or jinja2
//! source transliterated; an argument shape it does not model is [`Failure::Unported`], named.

use d3rs::py_str::{is_py_space, is_py_word};

/// Why an operation has no answer here.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// Python's `ValueError`, its message.
    Value(String),
    /// A shape this engine does not evaluate, named.
    Unported(String),
}

/// jinja2's `do_truncate`, with the environment's default `leeway` of 5.
pub fn truncate(s: &str, length: i64, killwords: bool, end: &str, leeway: i64) -> Result<String, Failure> {
    let chars: Vec<char> = s.chars().collect();
    let (len, end_len) = (chars.len() as i64, end.chars().count() as i64);
    // jinja2 asserts both, which production raised as no coded error.
    if length < end_len || leeway < 0 {
        return Err(Failure::Unported(format!("`truncate` to {length} with an end of {end_len} and a leeway of {leeway}")));
    }
    if len <= length + leeway {
        return Ok(s.to_string());
    }
    let head: String = chars[..(length - end_len) as usize].iter().collect();
    if killwords {
        return Ok(head + end);
    }
    let kept = head.rsplit_once(' ').map_or(head.as_str(), |(kept, _)| kept);
    Ok(format!("{kept}{end}"))
}

/// jinja2's `do_wordcount`: the runs `\w+` matches.
pub fn wordcount(s: &str) -> usize {
    s.split(|c: char| !is_py_word(c)).filter(|word| !word.is_empty()).count()
}

/// `str.center(width)`: CPython's `pad`, which puts the odd space on the left when `width` is odd. A width past
/// [`crate::parity::py_arith::REPEAT_CAP`] is refused, as a repeat that long is.
pub fn center(s: &str, width: i64) -> Result<String, Failure> {
    let len = s.chars().count() as i64;
    if width <= len {
        return Ok(s.to_string());
    }
    if width > crate::parity::py_arith::REPEAT_CAP as i64 {
        return Err(Failure::Unported(format!("`center` to a width of {width}")));
    }
    let margin = width - len;
    let left = margin / 2 + (margin & width & 1);
    Ok(format!("{}{s}{}", " ".repeat(left as usize), " ".repeat((margin - left) as usize)))
}

/// jinja2's `do_filesizeformat` over `float(value)`.
pub fn filesizeformat(bytes: f64, binary: bool) -> Result<String, Failure> {
    let unported = || Failure::Unported(format!("`filesizeformat` of {bytes}"));
    let base: u128 = if binary { 1024 } else { 1000 };
    let prefixes = if binary { ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB", "ZiB", "YiB"] } else { ["kB", "MB", "GB", "TB", "PB", "EB", "ZB", "YB"] };
    if bytes == 1.0 {
        return Ok("1 Byte".to_string());
    }
    if bytes < base as f64 {
        let whole = bytes.trunc();
        return if whole.abs() < 9.0e18 { Ok(format!("{} Bytes", whole as i64)) } else { Err(unported()) };
    }
    for (i, prefix) in prefixes.iter().enumerate() {
        // Python compares and divides by `base ** (i + 2)`, an exact int; a unit no float holds is not ported.
        let unit = base.pow(i as u32 + 2);
        let float = unit as f64;
        if float as u128 != unit {
            return Err(unported());
        }
        if bytes < float || i + 1 == prefixes.len() {
            // `%.1f` spells a NaN `nan` (and an infinity `inf`, as Rust does).
            let size = base as f64 * bytes / float;
            return Ok(if size.is_nan() { format!("nan {prefix}") } else { format!("{size:.1} {prefix}") });
        }
    }
    Err(unported())
}

/// `str.split(sep, maxsplit)`; `maxsplit` below 0 is no limit.
pub fn split(s: &str, sep: Option<&str>, maxsplit: i64) -> Result<Vec<String>, Failure> {
    let limit = usize::try_from(maxsplit).ok();
    match sep {
        Some("") => Err(Failure::Value("empty separator".to_string())),
        Some(sep) => Ok(match limit {
            Some(limit) => s.splitn(limit + 1, sep).map(str::to_string).collect(),
            None => s.split(sep).map(str::to_string).collect(),
        }),
        None => {
            let mut parts = Vec::new();
            let mut rest = s.trim_start_matches(is_py_space);
            while !rest.is_empty() {
                // The last part keeps its trailing whitespace.
                if limit.is_some_and(|limit| parts.len() == limit) {
                    parts.push(rest.to_string());
                    break;
                }
                let end = rest.find(is_py_space).unwrap_or(rest.len());
                parts.push(rest[..end].to_string());
                rest = rest[end..].trim_start_matches(is_py_space);
            }
            Ok(parts)
        }
    }
}

/// `str.strip(chars)`: whitespace, or any of `chars`.
pub fn strip(s: &str, chars: Option<&str>) -> String {
    match chars {
        Some(chars) => s.trim_matches(|c| chars.contains(c)).to_string(),
        None => s.trim_matches(is_py_space).to_string(),
    }
}

/// `str.replace(old, new, count)`; `count` below 0 replaces every one.
pub fn replace(s: &str, old: &str, new: &str, count: i64) -> String {
    match usize::try_from(count) {
        Ok(count) => s.replacen(old, new, count),
        Err(_) => s.replace(old, new),
    }
}
