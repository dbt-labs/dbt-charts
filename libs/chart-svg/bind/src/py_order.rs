//! Python's ordering comparison in an expression minijinja evaluates. minijinja orders
//! values of any two kinds without complaint; jinja2 runs Python's `<`, which raises a
//! `TypeError` across kinds, and its `~` joins `str(operand)`s where minijinja prints its own text.
//! [`with_python_operators`] rewrites each ordering comparison (a chain included) to call
//! [`ORDER`], each `~` operand to pass through [`STR`] and each arithmetic operation to call
//! [`ARITH`]; each slice calls [`SLICE`], as minijinja's slice keeps no list's or tuple's type. A caller registers each and words
//! its errors.

use std::cmp::Ordering::{Equal, Greater, Less};

use minijinja::value::{Value, ValueKind};

/// The function an ordering comparison is rewritten to call.
pub const ORDER: &str = "__dct_order";

/// The function a `~` operand is rewritten to pass through: Python's `str`.
pub const STR: &str = "__dct_str";

/// The function an arithmetic operation is rewritten to call: Python's `+ - * / // % **`.
pub const ARITH: &str = "__dct_arith";

/// The function a slice is rewritten to call: `base`, then `start`, `stop` and `step`, each `none` when left out.
pub const SLICE: &str = "__dct_slice";

/// What a rewritten site is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    Ordering,
    Concat,
    Arithmetic,
    Slice,
}

/// Why a comparison could not be rewritten.
#[derive(Debug, PartialEq)]
pub enum Unrewritable {
    /// The parser's span lies outside the text: a bug, not an authored shape.
    Span,
    Parenthesized,
}

/// `source` with each ordering comparison calling [`ORDER`], each `~` operand passing through
/// [`STR`] and each arithmetic operation calling [`ARITH`]. A chain is Python's: `a < b == c` is `(a < b) and (b == c)`, a link evaluated only if
/// the ones before it held (the operand shared by two links is a pure expression, so it is
/// written into both).
pub fn with_python_operators(
    source: &str,
    orderings: &[template::OperatorSite],
    concats: &[template::OperatorSite],
    arithmetics: &[template::OperatorSite],
    slices: &[template::OperatorSite],
) -> Result<String, Unrewritable> {
    // A part left out sits where the part before it ends, which widening may have moved.
    let slices: Vec<template::OperatorSite> = slices
        .iter()
        .map(|site| {
            let mut operands = site.operands.clone();
            // The last operand is the closing `]`.
            for i in 1..operands.len() - 1 {
                if operands[i].0 == operands[i].1 {
                    operands[i] = (operands[i - 1].1, operands[i - 1].1);
                }
            }
            template::OperatorSite { operands, ops: site.ops.clone() }
        })
        .collect();
    let mut sites: Vec<(&template::OperatorSite, Site)> = orderings
        .iter()
        .map(|s| (s, Site::Ordering))
        .chain(concats.iter().map(|s| (s, Site::Concat)))
        .chain(arithmetics.iter().map(|s| (s, Site::Arithmetic)))
        .chain(slices.iter().map(|s| (s, Site::Slice)))
        .collect();
    // Outer before inner: by start, then the longer first.
    sites.sort_by_key(|(site, _)| (site.operands[0].0, std::cmp::Reverse(site.operands[site.operands.len() - 1].1)));
    rewrite(source, (0, source.len() as u32), &sites)
}

/// `sites` with each operand widened over the parentheses it stands in, which the parser's span
/// leaves out (or half leaves out: a parenthesized expression's span starts at its `(` and stops
/// before its `)`). Without it an operand in parentheses is [`Unrewritable::Parenthesized`].
pub fn widened(source: &str, sites: &[template::OperatorSite]) -> Vec<template::OperatorSite> {
    sites.iter().map(|site| template::OperatorSite { operands: site.operands.iter().map(|&operand| widen(source, operand)).collect(), ops: site.ops.clone() }).collect()
}

/// `operand` with its parentheses (see [`widened`]); parentheses inside a string literal are text.
fn widen(source: &str, (mut start, mut end): (u32, u32)) -> (u32, u32) {
    // A span that stops before its `)` leaves a bracket open; one that starts after its `(` closes one it never opened.
    let opens = |start: u32, end: u32| source.get(start as usize..end as usize).and_then(brackets).unwrap_or(0);
    let next = |at: u32, c: char| source.get(at as usize..).map(|rest| (rest.len() - rest.trim_start().len(), rest.trim_start().starts_with(c)));
    while opens(start, end) > 0 {
        match next(end, ')') {
            Some((gap, true)) => end += gap as u32 + 1,
            _ => return (start, end),
        }
    }
    loop {
        let before = source.get(..start as usize).map(str::trim_end);
        match (before, next(end, ')')) {
            (Some(b), Some((gap, true))) if b.ends_with('(') && opens(start, end) == 0 => {
                start = b.len() as u32 - 1;
                end += gap as u32 + 1;
            }
            _ => return (start, end),
        }
    }
}

/// `range` of `source` with the `sites` inside it rewritten, each site's operands rewritten in turn.
fn rewrite(source: &str, range: (u32, u32), sites: &[(&template::OperatorSite, Site)]) -> Result<String, Unrewritable> {
    let span = |(start, end): (u32, u32)| source.get(start as usize..end as usize).ok_or(Unrewritable::Span);
    let mut out = String::new();
    let mut at = range.0;
    let mut rest = sites;
    while let Some((&(site, kind), after)) = rest.split_first() {
        let (start, end) = (site.operands[0].0, site.operands[site.operands.len() - 1].1);
        if start < at || end > range.1 {
            return Err(Unrewritable::Span);
        }
        let inside = after.iter().take_while(|(inner, _)| inner.operands[0].0 < end).count();
        let (nested, outer) = after.split_at(inside);
        // A `not in` link is `not (a in b)`: a lone one is named `in` with the `not` in the gap, one in a chain `not in`.
        let mut negations = Vec::with_capacity(site.ops.len());
        let mut spelled_apart = Vec::with_capacity(site.ops.len());
        for (i, op) in site.ops.iter().enumerate() {
            let apart = *op == "in" && span((site.operands[i].1, site.operands[i + 1].0))?.trim() == "not in";
            spelled_apart.push(apart);
            negations.push(*op == "not in" || apart);
        }
        let mut operands = Vec::with_capacity(site.operands.len());
        let mut gaps = Vec::with_capacity(site.ops.len());
        for (i, &operand) in site.operands.iter().enumerate() {
            // Only the operator and whitespace may sit between operands, and each operand's
            // text must balance: a parenthesized operand is not rewritten. A `~` run keeps its gaps,
            // which may hold the parentheses of a run the parser flattened into it.
            let text = span(operand)?;
            let gap = match site.operands.get(i + 1) {
                Some(next) => span((operand.1, next.0))?,
                None => "",
            };
            let misplaced = match kind {
                Site::Concat => false,
                Site::Slice => gap.contains(|c: char| !"[:]".contains(c) && !c.is_whitespace()),
                _ => i < site.ops.len() && gap.trim() != site.ops[i] && !spelled_apart[i],
            };
            if !balanced(text) || misplaced {
                return Err(Unrewritable::Parenthesized);
            }
            let within: Vec<_> = nested.iter().filter(|(inner, _)| inner.operands[0].0 >= operand.0 && inner.operands[inner.operands.len() - 1].1 <= operand.1).copied().collect();
            operands.push(rewrite(source, operand, &within)?);
            gaps.push(gap);
        }
        out.push_str(span((at, start))?);
        out.push_str(&match kind {
            Site::Ordering => chain(&site.ops, &operands, &negations),
            Site::Concat => join(&operands, &gaps),
            // A site with no left operand is a unary minus.
            Site::Arithmetic if operands[0].is_empty() => format!("{ARITH}(none, \"neg\", ({}))", operands[1]),
            Site::Arithmetic => format!("{ARITH}(({}), {:?}, ({}))", operands[0], site.ops[0], operands[1]),
            Site::Slice => {
                let part = |text: &String| if text.is_empty() { "none".to_string() } else { format!("({text})") };
                format!("{SLICE}(({}), {}, {}, {})", operands[0], part(&operands[1]), part(&operands[2]), part(&operands[3]))
            }
        });
        at = end;
        rest = outer;
    }
    out.push_str(span((at, range.1))?);
    Ok(out)
}

fn chain(ops: &[&str], operands: &[String], negations: &[bool]) -> String {
    let links: Vec<_> = ops
        .iter()
        .zip(operands.windows(2))
        .zip(negations)
        .map(|((op, pair), &negated)| {
            let op = if *op == "not in" { "in" } else { op };
            let link = format!("{ORDER}(({}), {op:?}, ({}))", pair[0], pair[1]);
            if negated { format!("(not {link})") } else { link }
        })
        .collect();
    if links.len() == 1 { links.concat() } else { format!("({})", links.join(" and ")) }
}

fn join(operands: &[String], gaps: &[&str]) -> String {
    let printed: String = operands.iter().zip(gaps).map(|(operand, gap)| format!("{STR}(({operand})){gap}")).collect();
    format!("({printed})")
}

/// Whether every bracket in `text` closes, outside string literals.
fn balanced(text: &str) -> bool {
    brackets(text).is_some_and(|depth| depth == 0)
}

/// The brackets `text` leaves open (negative: closes more than it opens, at some point or at the end),
/// not counting those inside a string literal; `None` once it closes a bracket it never opened.
fn brackets(text: &str) -> Option<i64> {
    let mut depth = 0i64;
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            (None, _) => {}
        }
        if depth < 0 {
            return None;
        }
    }
    Some(depth)
}

/// Python's ordering of two scalars: numbers (a bool among them) by value, strings by
/// code point; NaN is in no order. `None` for a pair Python does not order, `None` itself included.
pub fn order(left: &Value, op: &str, right: &Value) -> Option<bool> {
    if left.is_none() || right.is_none() {
        return None;
    }
    let numeric = |v: &Value| matches!(v.kind(), ValueKind::Number | ValueKind::Bool);
    let ordering = match (left.as_str(), right.as_str()) {
        (Some(a), Some(b)) => a.cmp(b),
        _ if numeric(left) && numeric(right) => {
            let number = |v: &Value| match v.kind() {
                ValueKind::Bool => Value::from(i64::from(v.is_true())),
                _ => v.clone(),
            };
            let nan = |v: &Value| f64::try_from(v.clone()).is_ok_and(f64::is_nan);
            if nan(left) || nan(right) {
                return Some(false);
            }
            number(left).partial_cmp(&number(right)).unwrap_or(Equal)
        }
        _ => return None,
    };
    Some(match op {
        "<" => ordering == Less,
        "<=" => ordering != Greater,
        ">" => ordering == Greater,
        _ => ordering != Less,
    })
}

/// Python's `str(value)` of a scalar (`jinja2.runtime.str_join`, which `~` compiles to): `None`,
/// `True`/`False`, an int, `repr` of a float, a string as it is. `None` for any other kind and for
/// an undefined name, which the caller words.
pub fn py_str(value: &Value) -> Option<String> {
    if let Some(cell) = crate::py_cell::cell(value) {
        return Some(cell.py_str());
    }
    match value.kind() {
        ValueKind::None => Some("None".to_string()),
        ValueKind::Bool => Some(if value.is_true() { "True" } else { "False" }.to_string()),
        ValueKind::String => value.as_str().map(str::to_string),
        ValueKind::Number if value.is_integer() => Some(value.to_string()),
        ValueKind::Number => f64::try_from(value.clone()).ok().map(d3rs::py_float::float_repr),
        _ => None,
    }
}
