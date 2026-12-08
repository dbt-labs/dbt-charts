//! Python's `repr`, the one copy: the text a message or a printed value quotes. A leaf crate with no
//! workspace dependency, so every crate may read it, `diagnostic` included.
//!
//! parity: deleted at spine Phase 7 (delete the Python compile models) and render Phase 5 (delete),
//! when no message quotes a value as a Python program would have printed it.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

pub mod unicode_unassigned;

/// The digits and decimal exponent of a `{:e}` rendering: `"1.25e-7"` is `("125", -7)`.
#[allow(clippy::expect_used, reason = "LowerExp always writes an integer exponent")]
fn sci_parts(sci: &str) -> (String, i32) {
    let (mantissa, exp) = sci.split_once('e').expect("LowerExp always has an exponent");
    (mantissa.chars().filter(|c| *c != '.').collect(), exp.parse().expect("LowerExp exponent is an integer"))
}

/// `repr(float)`: the shortest round-tripping digits, laid out as CPython's
/// `format_float_short` does for `'r'`: scientific when the decimal point
/// sits at or before `-4` or after `16` digits.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    // `{:e}` yields the shortest round-tripping digits but breaks an exact tie between two equally
    // short candidates upward; CPython takes the correctly rounded one, half-even. Re-render at the
    // same digit count in exact mode, keeping the shortest form if the rounded one does not
    // round-trip (a power-of-two boundary).
    let shortest = format!("{:e}", x.abs());
    let (shortest_digits, _) = sci_parts(&shortest);
    let rounded = format!("{:.*e}", shortest_digits.len() - 1, x.abs());
    let sci = if rounded.parse::<f64>() == Ok(x.abs()) { rounded } else { shortest };
    let (digits, exp) = sci_parts(&sci);
    let decpt = exp + 1;
    let ndigits = digits.len() as i32;
    let body = if decpt <= -4 || decpt > 16 {
        let (head, tail) = digits.split_at(1);
        let point = if tail.is_empty() { "" } else { "." };
        let e = decpt - 1;
        format!("{head}{point}{tail}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
    } else if decpt <= 0 {
        format!("0.{}{digits}", "0".repeat((-decpt) as usize))
    } else if decpt >= ndigits {
        format!("{digits}{}.0", "0".repeat((decpt - ndigits) as usize))
    } else {
        let (whole, fraction) = digits.split_at(decpt as usize);
        format!("{whole}.{fraction}")
    };
    format!("{sign}{body}")
}

/// Python's `str.isprintable()` for one character: the space, or a character in a letter, mark,
/// number, punctuation or symbol category. Every other category (`Cc`, `Cf`, `Cs`, `Co`, `Cn`, `Zl`,
/// `Zp`, `Zs`) is non-printable; `Cn` is the interpreter's own assignment (`is_unassigned`), not the
/// regex crate's.
#[allow(clippy::expect_used, reason = "a static pattern")]
fn is_printable(c: char) -> bool {
    static PRINTABLE: OnceLock<Regex> = OnceLock::new();
    let printable = PRINTABLE.get_or_init(|| Regex::new(r"^[\p{L}\p{M}\p{N}\p{P}\p{S}]$").expect("static pattern"));
    c == ' ' || (!unicode_unassigned::is_unassigned(c) && printable.is_match(c.encode_utf8(&mut [0; 4])))
}

/// `repr(str)`: single-quoted (double-quoted when the text holds `'` and no `"`), with the quote, `\\`,
/// `\t`, `\n` and `\r` escaped and every non-printable character written as `\xNN`, `\uNNNN` or
/// `\UNNNNNNNN`.
pub fn py_str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            c if c == quote || c == '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if is_printable(c) => out.push(c),
            c if (c as u32) < 0x100 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push(quote);
    out
}

/// `repr()` of a JSON value as Python prints the value it came from: containers print their elements'
/// `repr`s, a float through `float_repr`, an integer as written.
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => py_str_repr(s),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        Value::Number(n) => match n.as_f64() {
            Some(x) if n.is_f64() => float_repr(x),
            _ => n.to_string(),
        },
        Value::Array(items) => format!("[{}]", items.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(fields) => format!(
            "{{{}}}",
            fields.iter().map(|(key, value)| format!("{}: {}", py_str_repr(key), py_repr(value))).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// `str()` of a JSON value: the string itself, else its `repr()`.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn str_repr_quotes_and_escapes_as_python_does() {
        assert_eq!(py_str_repr("red;}"), "'red;}'");
        assert_eq!(py_str_repr("it's"), "\"it's\"");
        assert_eq!(py_str_repr("say \"x\""), "'say \"x\"'");
        assert_eq!(py_str_repr("it's \"q\""), "'it\\'s \"q\"'");
        assert_eq!(py_str_repr("a\\b"), "'a\\\\b'");
        assert_eq!(py_str_repr("tab\t nl\n cr\r"), "'tab\\t nl\\n cr\\r'");
        assert_eq!(py_str_repr("\x7f\x00\x1f"), "'\\x7f\\x00\\x1f'");
        assert_eq!(py_str_repr("é😀"), "'é😀'");
    }

    /// The table `str.isprintable` reads: separators, format and private-use characters, and
    /// code points unassigned in the interpreter's Unicode data, which the regex crate's newer data
    /// would call letters.
    #[test]
    fn str_repr_escapes_what_isprintable_rejects() {
        assert_eq!(py_str_repr("\u{a0}\u{ad}\u{2028}\u{200b}\u{e000}\u{10ffff}"), "'\\xa0\\xad\\u2028\\u200b\\ue000\\U0010ffff'");
        assert_eq!(py_str_repr("\u{378}"), "'\\u0378'");
        assert_eq!(py_str_repr("a\u{7}"), "'a\\x07'");
    }

    #[test]
    fn repr_prints_a_container_with_its_elements_reprs() {
        assert_eq!(py_repr(&serde_json::json!([1, "a", null, [true], 2.5])), "[1, 'a', None, [True], 2.5]");
        assert_eq!(py_repr(&serde_json::json!({"k": [1, 2], "o'k": {}})), "{'k': [1, 2], \"o'k\": {}}");
        assert_eq!(py_repr(&serde_json::json!({"a": [{"b": 1e-7}]})), "{'a': [{'b': 1e-07}]}");
    }

    #[test]
    fn str_is_the_string_itself_else_its_repr() {
        assert_eq!(py_str(&serde_json::json!("it's")), "it's");
        assert_eq!(py_str(&serde_json::json!(["it's"])), "[\"it's\"]");
    }

    #[test]
    fn float_repr_matches_cpython_layouts() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (0.1, "0.1"),
            (1234.5, "1234.5"),
            (100.0, "100.0"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1.5e16, "1.5e+16"),
            (123456789012345680.0, "1.2345678901234568e+17"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1e-7, "1e-07"),
            (1.5e-7, "1.5e-07"),
            (5e-324, "5e-324"),
            (1e300, "1e+300"),
            (0.30000000000000004, "0.30000000000000004"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ];
        for (x, want) in cases {
            assert_eq!(float_repr(*x), *want, "repr({x:e})");
        }
    }

    #[test]
    #[allow(clippy::unwrap_used, reason = "a test")]
    fn float_repr_breaks_exact_ties_half_even_like_cpython() {
        for (text, want) in [
            ("718102875569663.25", "718102875569663.2"),
            ("199608136375041.625", "199608136375041.62"),
            ("1801514316094494.2", "1801514316094494.2"),
            ("-912024360763169.25", "-912024360763169.2"),
        ] {
            let x: f64 = text.parse().unwrap();
            assert_eq!(float_repr(x), want, "{text}");
        }
    }

    /// `fixtures/float_repr_battery.txt` is CPython's own `repr()` of every
    /// double it lists (`tests/test_float_repr_battery.py` keeps it current).
    #[test]
    #[allow(clippy::expect_used, reason = "a test")]
    fn float_repr_is_cpython_repr_across_the_battery() {
        let battery = include_str!("../../fixtures/float_repr_battery.txt");
        let misses: Vec<String> = battery
            .lines()
            .filter_map(|line| {
                let (bits, want) = line.split_once(' ').expect("`<bits> <repr>`");
                let x = f64::from_bits(u64::from_str_radix(bits, 16).expect("hex bits"));
                let got = float_repr(x);
                (got != want).then(|| format!("{bits}: {got} want {want}"))
            })
            .collect();
        assert!(battery.lines().count() > 7000);
        assert!(misses.is_empty(), "{} misses:\n{}", misses.len(), misses.join("\n"));
    }
}
