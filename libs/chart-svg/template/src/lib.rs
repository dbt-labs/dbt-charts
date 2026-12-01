//! The shared template crate: one minijinja environment definition for all
//! user text (`environment`) and parse-only analysis. Compile parses Jinja and
//! never renders it; rendering stays where the values are.

mod deps;
pub use deps::{AttrSite, OperatorSite};
pub mod environment;
pub mod mask;

use std::collections::BTreeSet;
use std::ops::Range;

use minijinja::machinery::{parse as parse_stmts, parse_expr};
use serde::Serialize;

pub use environment::Kind;

/// A syntax finding. `span` is a byte range into the source as written (for a
/// `where:` clause, into the whole clause, braces included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub message: String,
    pub line: Option<usize>,
    pub span: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilterCall {
    pub function: String,
    /// The column when it is a string literal.
    pub column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Listing {
    pub function: String,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TemplateInfo {
    /// Names read but never assigned, minus the runtime helpers and dbt
    /// builtins that are only ever called.
    pub variables: BTreeSet<String>,
    /// Query names read as `queries.NAME` / `queries['NAME']`.
    pub queries: BTreeSet<String>,
    /// `queries` is used in a form other than a literal-name read.
    pub queries_nonliteral: bool,
    pub filter_calls: Vec<FilterCall>,
    /// A filter helper is used other than by calling it by name (aliased,
    /// passed, or bound), so `filter_calls` may be incomplete.
    pub filter_nonliteral: bool,
    pub listings: BTreeSet<Listing>,
    /// A listing function is used other than as a call with one string literal.
    pub listings_nonliteral: bool,
    /// The custom chart header's YAML text (`Kind::Svg` only).
    pub header: Option<String>,
    /// A construct the dependency walk does not model; the dependency fields
    /// above are then not to be trusted.
    pub unanalyzed: Option<&'static str>,
    /// `format` is applied as a filter or named as a constant (`map('format', …)`).
    pub format: bool,
    /// Each arithmetic operation (`+ - * / // % **`), with its two operands' byte ranges.
    pub arithmetics: Vec<OperatorSite>,
    /// Each `~` join (a run of `~` is one), with its operands' byte ranges.
    pub concats: Vec<OperatorSite>,
    /// Each comparison with an ordering operator (a chain is one), with its operands' byte ranges.
    pub orderings: Vec<OperatorSite>,
    /// Each `==`, `!=` or `in` comparison that is no ordering (a chain of `==`/`!=` is one).
    pub equalities: Vec<OperatorSite>,
    /// Each `base._name` attribute read with an underscore name that is no dunder, in walk order.
    pub underscore_attrs: Vec<AttrSite>,
    /// The name of every test (`is <name>`) applied.
    pub tests: BTreeSet<String>,
    /// The name of every filter (`| <name>`) applied.
    pub filters: BTreeSet<String>,
    /// How many `{{ }}` expressions the template prints.
    pub emitted: usize,
    /// Each constant spec a `format` filter is given, in source order.
    pub format_specs: Vec<String>,
}

fn diagnostic(e: &minijinja::Error, offset: usize, source: &str) -> Diagnostic {
    // minijinja reports end-of-input errors one byte past the end.
    let span = e
        .range()
        .map(|r| (r.start + offset).min(source.len())..(r.end + offset).min(source.len()));
    // A `where:` clause is parsed without its braces, so minijinja's own line
    // is relative to the clause; the span indexes the whole source.
    let line = match &span {
        Some(r) => source.get(..r.start).map(|p| p.matches('\n').count() + 1),
        None => e.line(),
    };
    Diagnostic {
        message: e.detail().map_or_else(|| e.to_string(), str::to_string),
        line,
        span,
    }
}

fn plain(message: &str) -> Vec<Diagnostic> {
    vec![Diagnostic {
        message: message.to_string(),
        line: None,
        span: None,
    }]
}

/// Parses `source` as `kind` and reports its dependencies, or every syntax
/// diagnostic. Never renders.
pub fn parse(source: &str, kind: Kind) -> Result<TemplateInfo, Vec<Diagnostic>> {
    let header = if kind == Kind::Svg {
        header(source)?
    } else {
        None
    };
    let d = if kind == Kind::Where {
        let (clause, offset) = where_clause(source)?;
        let expr = parse_expr(clause).map_err(|e| vec![diagnostic(&e, offset, source)])?;
        deps::analyze_expr(&expr)
    } else {
        let syntax = environment::syntax(kind).map_err(|e| vec![diagnostic(&e, 0, source)])?;
        let masked;
        let text = if kind == Kind::Markdown {
            masked = mask::mask_fenced_code(source);
            masked.as_str()
        } else {
            source
        };
        let root = parse_stmts(text, "<template>", syntax, Default::default())
            .map_err(|e| vec![diagnostic(&e, 0, source)])?;
        if let Some(d) = jinja2_refusal(&root, text) {
            return Err(vec![d]);
        }
        deps::analyze(&root)
    };
    Ok(TemplateInfo {
        variables: d.variables,
        queries: d.queries,
        queries_nonliteral: d.queries_nonliteral,
        filter_calls: d.filter_calls,
        filter_nonliteral: d.filter_nonliteral,
        listings: d.listings,
        listings_nonliteral: d.listings_nonliteral,
        header,
        unanalyzed: d.unanalyzed,
        format: d.format,
        arithmetics: d.arithmetics,
        concats: d.concats,
        orderings: d.orderings,
        equalities: d.equalities,
        underscore_attrs: d.underscore_attrs,
        tests: d.tests,
        filters: d.filters,
        emitted: d.emitted,
        format_specs: d.format_specs,
    })
}

/// The first `format` spec using the `(` sign flag in a label template that prints more than one value, or `None`
/// (`labels_env.py::accounting_spec_beside_secondary`): a secondary value is written in parens, so an accounting value beside
/// it would read `((8,774))`.
pub fn accounting_spec_beside_secondary(source: &str) -> Result<Option<String>, Vec<Diagnostic>> {
    let info = parse(source, Kind::Label)?;
    // `(?:.?[<>=^])?\(` matched at the start: an optional fill and align, then the sign flag.
    let accounting = |spec: &str| {
        let mut chars = spec.chars();
        let (a, b, c) = (chars.next(), chars.next(), chars.next());
        let align = |ch: Option<char>| ch.is_some_and(|ch| "<>=^".contains(ch));
        a == Some('(') || (align(a) && b == Some('(')) || (a.is_some_and(|ch| ch != '\n') && align(b) && c == Some('('))
    };
    Ok(info.format_specs.into_iter().find(|spec| info.emitted >= 2 && accounting(spec)))
}

/// Whether display text reads query results, lists boards, or uses the render-only `format`
/// (`jinja.py::text_needs_render_data`), outside fenced code. Text that does not parse counts.
pub fn reads_render_data(text: &str) -> bool {
    let masked = mask::mask_fenced_code(text);
    if !["queries", "format", "glob_"].iter().any(|word| masked.contains(word)) {
        return false;
    }
    parse(&masked, Kind::Text).map_or(true, |info| {
        info.queries_nonliteral || info.listings_nonliteral || info.format || !info.queries.is_empty() || !info.listings.is_empty()
    })
}

/// The words a template draws whatever its data (`jinja.py::template_literal_text`): every raw
/// text node, both branches of an `if` kept. A template that does not parse is returned as written.
pub fn literal_text(source: &str) -> String {
    use minijinja::machinery::ast::Stmt;
    fn collect(stmt: &Stmt<'_>, out: &mut String) {
        let kids: Vec<&Stmt<'_>> = match stmt {
            Stmt::EmitRaw(r) => {
                out.push_str(r.raw);
                return;
            }
            Stmt::Template(t) => t.children.iter().collect(),
            Stmt::ForLoop(f) => f.body.iter().chain(&f.else_body).collect(),
            Stmt::IfCond(i) => i.true_body.iter().chain(&i.false_body).collect(),
            Stmt::WithBlock(w) => w.body.iter().collect(),
            Stmt::SetBlock(s) => s.body.iter().collect(),
            Stmt::AutoEscape(a) => a.body.iter().collect(),
            Stmt::FilterBlock(f) => f.body.iter().collect(),
            Stmt::Block(b) => b.body.iter().collect(),
            Stmt::Macro(m) => m.body.iter().collect(),
            Stmt::CallBlock(c) => c.macro_decl.body.iter().collect(),
            _ => Vec::new(),
        };
        kids.into_iter().for_each(|kid| collect(kid, out));
    }
    match parse_stmts(source, "<template>", Default::default(), Default::default()) {
        Ok(root) if jinja2_refusal(&root, source).is_none() => {
            let mut out = String::new();
            collect(&root, &mut out);
            out
        }
        _ => source.to_string(),
    }
}

/// `{#---\n<yaml>\n---#}` leading a custom chart template.
fn header(source: &str) -> Result<Option<String>, Vec<Diagnostic>> {
    let Some(rest) = source.trim_start().strip_prefix("{#---") else {
        return Ok(None);
    };
    let body = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'));
    let close = body.and_then(|b| {
        let end = b.find("\n---#}")?;
        Some(b.get(..end)?.strip_suffix('\r').unwrap_or(b.get(..end)?))
    });
    match close {
        Some(yaml) => Ok(Some(yaml.to_string())),
        None => Err(plain(
            "template header must open with `{#---` on its own line and close with `---#}` on its own line",
        )),
    }
}

/// A `where:` source's bare expression and its byte offset in `source`: one outer `{{ }}`
/// pair is dropped (`labels_env.py::strip_jinja_braces`), a nested pair refused.
pub fn where_clause(source: &str) -> Result<(&str, usize), Vec<Diagnostic>> {
    let lead = source.len() - source.trim_start().len();
    let s = source.trim();
    let Some(inner) = s.strip_prefix("{{").and_then(|r| r.strip_suffix("}}")) else {
        return Ok((s, lead));
    };
    if inner.contains("{{") || inner.contains("}}") {
        return Err(plain(
            "where: expression contains nested {{ ... }}; use a bare expression",
        ));
    }
    let skipped = inner.len() - inner.trim_start().len();
    Ok((inner.trim(), lead + 2 + skipped))
}

/// Constructs minijinja parses but jinja2's plain environment refuses: the
/// shared environment refuses them too, so the two agree on what is a template.
fn jinja2_refusal(root: &minijinja::machinery::ast::Stmt<'_>, text: &str) -> Option<Diagnostic> {
    use minijinja::machinery::ast::{Expr, Stmt};
    fn find(stmt: &Stmt<'_>) -> Option<(&'static str, Range<usize>)> {
        let kids: &[Stmt<'_>] = match stmt {
            Stmt::Do(d) => {
                return Some((
                    "unknown tag 'do' (jinja2 has no do-extension here)",
                    span_of(d),
                ))
            }
            Stmt::Set(s) => {
                return match &s.target {
                    Expr::GetAttr(g) if !matches!(g.expr, Expr::Var(_)) => Some((
                        "a set target may name one attribute at most (`ns.attr`)",
                        span_of(s),
                    )),
                    _ => None,
                }
            }
            Stmt::Template(t) => &t.children,
            Stmt::ForLoop(f) => return f.body.iter().chain(&f.else_body).find_map(find),
            Stmt::IfCond(i) => return i.true_body.iter().chain(&i.false_body).find_map(find),
            Stmt::WithBlock(w) => &w.body,
            Stmt::SetBlock(s) => &s.body,
            Stmt::AutoEscape(a) => &a.body,
            Stmt::FilterBlock(f) => &f.body,
            Stmt::Block(b) => &b.body,
            Stmt::Macro(m) => &m.body,
            Stmt::CallBlock(c) => &c.macro_decl.body,
            _ => return None,
        };
        kids.iter().find_map(find)
    }
    let (message, span) = find(root)?;
    let line = text.get(..span.start).map(|p| p.matches('\n').count() + 1);
    Some(Diagnostic {
        message: message.to_string(),
        line,
        span: Some(span),
    })
}

fn span_of<T>(node: &minijinja::machinery::ast::Spanned<T>) -> Range<usize> {
    let s = node.span();
    s.start_offset as usize..s.end_offset as usize
}
