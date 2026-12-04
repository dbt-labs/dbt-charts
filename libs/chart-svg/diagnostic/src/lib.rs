//! Structured diagnostics: a registered code plus the params its message is
//! rendered from. The registry is data: `codes/<domain>.yaml` (code, level,
//! title, template, fix, doc, docs topic, optional hint id, which `Code::hint`
//! carries) is the only place a code is authored, and
//! `chart_svg_dev/gen_diagnostic_codes.py` generates from it `src/codes.rs`
//! (every domain's `Code`s), `src/diag.rs` (a typed constructor per code,
//! `diag::err_unknown_chart(chart, available)`, so a placeholder mismatch does
//! not compile), the Python `codes_<domain>.py` (hint callables stay in
//! `hints.py`, named by hint id), `compile/src/codes.rs` and
//! `tests/it/messages.json` (the text Python renders per code, which
//! `Diagnostic::message` must reproduce). `tests/test_diagnostic_codes.py`
//! fails on drift.
//!
//! `Diagnostic { code, params, range, path, related, hint, cause }`, the warning sink
//! and `refuse!` live here. `hint` is built in `Diagnostic::new` by
//! `hints.rs`; `message.rs` fills the compiled-in template.
//!
//! Every crate that raises or carries a diagnostic depends on this one. The
//! `test-support` feature adds the text helpers unit tests compare a refusal
//! with.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;

#[rustfmt::skip]
pub mod codes;
#[rustfmt::skip]
pub mod diag;
pub mod channels;
pub mod hints;
mod message;
pub mod annotation_reason;
pub mod result_column;
mod restated;
use d3rs::py_float::float_repr;
pub use message::MessageError;
pub use restated::restated_text;

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

impl Level {
    /// The wire spelling, as Python's `Diagnostic.level`.
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
        }
    }
}

/// A registered diagnostic code: its level, title, message template and the
/// template params (sorted) it formats; instances come only from the generated
/// `codes.rs`. `fix` is a template for a warning and verbatim text for an error.
/// `hint` names the Python generator that writes the diagnostic's hint from its fields;
/// Rust cannot run it, so a surface that shows hints refuses a code that has one.
/// `docs_topic` names the docs reference page the code is documented on
/// (`reference/<errors|warnings>/<docs_topic>/`).
pub struct Code {
    pub id: &'static str,
    pub level: Level,
    pub title: &'static str,
    pub params: &'static [&'static str],
    pub template: &'static str,
    pub fix: Option<&'static str>,
    pub hint: Option<&'static str>,
    pub docs_topic: &'static str,
}

/// A byte range into the source text of the file a diagnostic is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SourceRange {
    pub start: usize,
    pub end: usize,
    /// The range stands for whole lines: a mark that names no columns even where it sits on one
    /// line (a container collapsed to its key line).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lines_only: bool,
}

impl SourceRange {
    pub fn new(start: usize, end: usize) -> Self {
        SourceRange {
            start,
            end,
            lines_only: false,
        }
    }
}

/// Another place a finding names: a range, or a model path the host resolves to one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Related {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<SourceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<ModelPath>,
    pub message: String,
}

/// What only some diagnostics carry, behind one thin pointer: a `Diagnostic` is the `Err` of most results in the
/// spine, and clippy's `result_large_err` measures it against 128 bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
struct Rider {
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    /// The error this one stands for (Python's `Diagnostic.cause`, built from `__cause__`).
    #[serde(skip_serializing_if = "Option::is_none")]
    cause: Option<Diagnostic>,
    /// The data column the finding is about (Python's `Diagnostic.field`).
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    /// The fix a warning's producer words from its own data, where the code's template is the generic one
    /// (Python's `Diagnostic.fix`, which `WARN-AREA-UNSTACKED-READS-AS-STACKED` sets per occurrence).
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
    /// The host step whose failure the warehouse's text came back from, which leads that text.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<Operation>,
}

/// The host step a failed query was run through, whose own wording leads the warehouse's text on the error card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    FileSource,
}

impl Operation {
    /// The wire name a host sends and [`Operation::lead`]'s wording is keyed by.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "file_source" => Some(Self::FileSource),
            _ => None,
        }
    }

    /// The words ahead of the warehouse's text.
    pub fn lead(self) -> &'static str {
        match self {
            Self::FileSource => "File-source execution failed: ",
        }
    }
}

/// A location in the board model, one segment per key or index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelPath(pub Vec<String>);

impl fmt::Display for ModelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&dotted(&self.0))
    }
}

impl ModelPath {
    /// The segments of `path`, Python's `split_path`: the inverse of [`dotted`]. `None` for a malformed path.
    pub fn parse(path: &str) -> Option<Self> {
        let mut segments = Vec::new();
        let mut rest = path;
        while !rest.is_empty() {
            if let Some(quoted) = rest.strip_prefix("[\"") {
                let mut chars = quoted.char_indices();
                let end = loop {
                    match chars.next()? {
                        (_, '\\') => {
                            chars.next()?;
                        }
                        (i, '"') => break i,
                        _ => {}
                    }
                };
                segments.push(serde_json::from_str(&format!("\"{}\"", quoted.get(..end)?)).ok()?);
                rest = quoted.get(end + 1..)?.strip_prefix(']')?;
            } else {
                let end = rest.find(['.', '[']).unwrap_or(rest.len());
                if end == 0 {
                    return None;
                }
                let (segment, after) = rest.split_at_checked(end)?;
                segments.push(segment.to_string());
                rest = after;
            }
            if let Some(after) = rest.strip_prefix('.') {
                if after.is_empty() {
                    return None;
                }
                rest = after;
            } else if !rest.is_empty() && !rest.starts_with('[') {
                return None;
            }
        }
        Some(Self(segments))
    }
}

/// An authored path from its segments, as Python's `join_path` writes it: a segment is bare
/// (`rows.0`) unless it is empty or holds `.`, `[`, `]`, `"`, `\`, a space or a control
/// character; then it is a JSON string in brackets (`tabs["Q1.5 / Q2"]`).
pub fn dotted<S: AsRef<str>>(segments: &[S]) -> String {
    let mut out = String::new();
    for segment in segments.iter().map(AsRef::as_ref) {
        if !segment.is_empty() && !segment.chars().any(|c| matches!(c, '.' | '[' | ']' | '"' | '\\') || c <= ' ') {
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(segment);
        } else {
            out.push('[');
            out.push_str(&Value::String(segment.to_owned()).to_string());
            out.push(']');
        }
    }
    out
}

/// The level comes from the code; `range` and `path` say where, and `related`
/// carries the other spans the finding names.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diagnostic {
    pub code: &'static str,
    pub params: BTreeMap<&'static str, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<SourceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<ModelPath>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<Related>,
    /// The hint, for the codes whose Python `hint_generator` is ported ([`hints::PORTED`]) or a producer
    /// that set one, and the cause. Boxed to keep a `Diagnostic` under clippy's `result_large_err` size, which
    /// every `Result<_, Diagnostic>` is measured by; read them with [`Diagnostic::hint`] and [`Diagnostic::cause`].
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    rider: Option<Box<Rider>>,
}

impl Diagnostic {
    /// Panics when `params` names differ from the code's template params:
    /// a mismatch is a programming error that Python would turn into a
    /// `KeyError` while formatting.
    pub fn new(code: &Code, params: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
        let params: BTreeMap<_, _> = params.into_iter().collect();
        assert!(
            params.keys().copied().eq(code.params.iter().copied()),
            "{}: params {:?} differ from its template params {:?}",
            code.id,
            params.keys().collect::<Vec<_>>(),
            code.params,
        );
        let rider = hints::generate(code.id, &params).map(|hint| Box::new(Rider { hint: Some(hint), ..Rider::default() }));
        Diagnostic {
            code: code.id,
            params,
            range: None,
            path: None,
            related: Vec::new(),
            rider,
        }
    }

    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.rider_mut().field = Some(field.into());
        self
    }

    /// A hint a producer sets at its raise site; it wins over the code's generator.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.rider_mut().hint = Some(hint.into());
        self
    }

    /// This error without the hint it was given.
    pub fn without_hint(mut self) -> Self {
        self.rider_mut().hint = None;
        self
    }

    /// A fix a producer words from the occurrence's data; it replaces the code's generic one.
    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.rider_mut().fix = Some(fix.into());
        self
    }

    /// The occurrence's own fix, if its producer set one.
    pub fn fix(&self) -> Option<&str> {
        self.rider.as_deref().and_then(|rider| rider.fix.as_deref())
    }

    /// The fix a warning tells its author: the occurrence's own, else the code's template filled from its params; `None` for a code
    /// that has none.
    pub fn fix_text(&self) -> Result<Option<String>, MessageError> {
        if let Some(fix) = self.fix() {
            return Ok(Some(fix.to_string()));
        }
        let code = self.registered().ok_or(MessageError::UnknownCode(self.code))?;
        code.fix.map(|template| message::render(code.level, template, &self.params)).transpose()
    }

    /// The hint, if there is one.
    pub fn hint(&self) -> Option<&str> {
        self.rider.as_deref().and_then(|rider| rider.hint.as_deref())
    }

    /// The data column this finding is about, if it names one.
    pub fn field(&self) -> Option<&str> {
        self.rider.as_deref().and_then(|rider| rider.field.as_deref())
    }

    /// The error this one stands for, if there is one.
    pub fn cause(&self) -> Option<&Diagnostic> {
        self.rider.as_deref().and_then(|rider| rider.cause.as_ref())
    }

    /// The host step whose failure this is, when its text leads the warehouse's.
    pub fn operation(&self) -> Option<Operation> {
        self.rider.as_deref().and_then(|rider| rider.operation)
    }

    /// This error as the failure of `operation`: its message is the operation's lead over the `detail` param, whatever
    /// the code's template says; the code, which a caller classifies by, stays.
    pub fn during(mut self, operation: Operation) -> Self {
        self.rider_mut().operation = Some(operation);
        self
    }

    fn rider_mut(&mut self) -> &mut Rider {
        self.rider.get_or_insert_with(|| Box::new(Rider::default()))
    }

    /// This error as the one the finding named by `chart_id` raises: the same code, with `chart_id` its chart (and
    /// `charts.<chart_id>` its path), and this error as its cause. Its message stays this one's.
    pub fn rekeyed(self, chart_id: &str) -> Diagnostic {
        let mut keyed = self.clone();
        keyed.params.insert("chart_id", Value::String(chart_id.to_string()));
        keyed.path = Some(ModelPath(vec!["charts".to_string(), chart_id.to_string()]));
        // The cause is the error as the code raises it: a param the sink added reads as the chart's, not the cause's.
        let mut cause = self;
        if let Some(code) = cause.registered() {
            cause.params.retain(|name, _| code.params.contains(name));
        }
        keyed.rider_mut().cause = Some(cause);
        keyed
    }

    pub fn at(mut self, range: SourceRange) -> Self {
        self.range = Some(range);
        self
    }

    pub fn at_path(mut self, path: ModelPath) -> Self {
        self.path = Some(path);
        self
    }

    pub fn relating(mut self, range: SourceRange, label: impl Into<String>) -> Self {
        self.related.push(Related {
            range: Some(range),
            path: None,
            message: label.into(),
        });
        self
    }

    /// Names another place by its model path; the stamping pass resolves it to a range.
    pub fn relating_path(mut self, path: ModelPath, label: impl Into<String>) -> Self {
        self.related.push(Related {
            range: None,
            path: Some(path),
            message: label.into(),
        });
        self
    }

    /// The registered code; `None` only for a diagnostic not built by `new`.
    pub fn registered(&self) -> Option<&'static Code> {
        codes::lookup(self.code)
    }

    /// The message rendered from the code's compiled-in template. A cause is set only by [`Diagnostic::rekeyed`], so an
    /// error with one is re-keyed and says what its cause does.
    pub fn message(&self) -> Result<String, MessageError> {
        if let Some(cause) = self.cause() {
            return cause.message();
        }
        if let Some(operation) = self.operation() {
            let Some(Value::String(detail)) = self.params.get("detail") else {
                return Err(MessageError::UnknownCode(self.code));
            };
            return Ok(format!("{}{detail}", operation.lead()));
        }
        let code = self
            .registered()
            .ok_or(MessageError::UnknownCode(self.code))?;
        message::render(code.level, code.template, &self.params)
    }

    /// Adds a param the Python sink reads but the code's templates never
    /// print (e.g. a flag that tells a recorded fact from a user warning).
    pub fn with_sink_param(mut self, name: &'static str, value: Value) -> Self {
        self.params.insert(name, value);
        if self.hint().is_none() {
            if let Some(hint) = hints::generate(self.code, &self.params) {
                self.rider_mut().hint = Some(hint);
            }
        }
        self
    }

    /// A refusal gains `context` ahead of its message; a registered code is
    /// the finding itself and passes through unchanged.
    pub fn in_context(self, context: &str) -> Self {
        if self.code == codes::ERR_ENGINE_REFUSED.id {
            Diagnostic::refused(format!("{context}: {self}"))
        } else {
            self
        }
    }

    pub fn refused(message: impl Into<String>) -> Self {
        Diagnostic::new(
            &codes::ERR_ENGINE_REFUSED,
            [("message", Value::String(message.into()))],
        )
    }

    /// The exception a chart's resolve raises (a bare `ValueError`, which the render
    /// turns into that chart's `ERR-INTERNAL` card): `message` is the card's text, exception name included. The flag is what
    /// tells it from an engine bug, which is an `ERR-INTERNAL` without it.
    pub fn raised_by_resolve(message: impl Into<String>) -> Self {
        Diagnostic::new(
            &codes::ERR_INTERNAL,
            [("message", Value::String(message.into()))],
        )
        .with_sink_param(RAISED_BY_RESOLVE, Value::Bool(true))
    }

    /// Whether this is [`Diagnostic::raised_by_resolve`]'s.
    pub fn is_raised_by_resolve(&self) -> bool {
        self.code == codes::ERR_INTERNAL.id
            && self.params.get(RAISED_BY_RESOLVE) == Some(&Value::Bool(true))
    }
}

/// The param that marks an `ERR-INTERNAL` as a chart's own resolve error
/// (`Diagnostic::raised_by_resolve`).
pub const RAISED_BY_RESOLVE: &str = "raised_by_resolve";

/// Declines a shape the renderer does not draw. The text names the shape and ends "... is not supported".
#[macro_export]
macro_rules! refuse {
    ($($arg:tt)*) => {{
        let message = format!($($arg)*);
        debug_assert!(
            message.contains("not supported"),
            "refusal outside the ledger form: {message}"
        );
        message
    }};
}

/// Unit tests compare a refusal by its text.
#[cfg(any(test, feature = "test-support"))]
impl Diagnostic {
    pub fn contains(&self, needle: &str) -> bool {
        self.to_string().contains(needle)
    }

    pub fn starts_with(&self, prefix: &str) -> bool {
        self.to_string().starts_with(prefix)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PartialEq<String> for Diagnostic {
    fn eq(&self, other: &String) -> bool {
        format!("{self}") == *other
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PartialEq<&str> for Diagnostic {
    fn eq(&self, other: &&str) -> bool {
        format!("{self}") == *other
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code == codes::ERR_ENGINE_REFUSED.id {
            if let Some(Value::String(message)) = self.params.get("message") {
                return f.write_str(message);
            }
        }
        write!(f, "{}", self.code)?;
        for (i, (name, value)) in self.params.iter().enumerate() {
            write!(f, "{} {name}={value}", if i == 0 { ":" } else { "," })?;
        }
        Ok(())
    }
}

/// A diagnostic carried through a `String`-error path (chart-renderer's payload families) as its
/// `Display`, which starts with the code.
impl From<Diagnostic> for String {
    fn from(diagnostic: Diagnostic) -> Self {
        diagnostic.to_string()
    }
}

impl From<String> for Diagnostic {
    fn from(message: String) -> Self {
        Diagnostic::refused(message)
    }
}

impl From<&str> for Diagnostic {
    fn from(message: &str) -> Self {
        Diagnostic::refused(message)
    }
}

/// `repr()` of a JSON cell as Python prints the value it came from.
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
        Value::Object(fields) => format!("{{{}}}", fields.iter().map(|(key, value)| format!("{}: {}", py_str_repr(key), py_repr(value))).collect::<Vec<_>>().join(", ")),
    }
}

/// `repr(str)`. A character `str.isprintable()` rejects prints escaped; the
/// control, space-separator and format characters are covered, not every
/// unassigned or private-use code point (`mdsvg::css::python_repr` has the
/// full table).
pub fn py_str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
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
            c if !is_printable(c) => match c as u32 {
                n if n < 0x100 => out.push_str(&format!("\\x{n:02x}")),
                n if n < 0x10000 => out.push_str(&format!("\\u{n:04x}")),
                n => out.push_str(&format!("\\U{n:08x}")),
            },
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn is_printable(c: char) -> bool {
    !(c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c as u32, 0xad | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0xfeff))
}

/// `str()` of a JSON cell: the string itself, else its `repr()`.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// A rendered SVG, the warnings it was drawn with, and the height it takes
/// when given no slot height (`None` for a family whose height core does not
/// read from the render).
#[derive(Debug)]
pub struct RenderOutput {
    pub svg: String,
    pub warnings: Vec<Diagnostic>,
    /// The finished lines the plain-text rendering adds about the chart (`(chart id, line)`).
    pub text_lines: Vec<(String, String)>,
    pub natural_height: Option<f64>,
}

thread_local! {
    static SINK: RefCell<Option<Vec<Diagnostic>>> = const { RefCell::new(None) };
}

/// Record a warning into the innermost open `collect`; a no-op when none is
/// open, like Python's contextvar sinks. A warning with the same code and
/// params as one already recorded is the same finding, not a second one.
pub fn warn(diagnostic: Diagnostic) {
    SINK.with(|sink| {
        if let Some(open) = sink.borrow_mut().as_mut() {
            if !open.contains(&diagnostic) {
                open.push(diagnostic);
            }
        }
    });
}

/// Run `render`, returning its result and the warnings it recorded. Nested
/// calls each collect their own.
pub fn collect<T>(render: impl FnOnce() -> T) -> (T, Vec<Diagnostic>) {
    let outer = SINK.with(|sink| sink.replace(Some(Vec::new())));
    let result = render();
    let warnings = SINK.with(|sink| sink.replace(outer)).unwrap_or_default();
    (result, warnings)
}

thread_local! {
    static TEXT_LINES: RefCell<Option<Vec<(String, String)>>> = const { RefCell::new(None) };
}

/// Record a finished line of the board's plain-text rendering about `chart` into the innermost open `collect_text_lines`; a
/// no-op when none is open. The host places the text verbatim.
pub fn text_line(chart: &str, line: String) {
    TEXT_LINES.with(|sink| {
        if let Some(open) = sink.borrow_mut().as_mut() {
            let entry = (chart.to_string(), line);
            if !open.contains(&entry) {
                open.push(entry);
            }
        }
    });
}

/// Run `render`, returning its result and the `(chart, line)` pairs it recorded. Nested calls each collect their own.
pub fn collect_text_lines<T>(render: impl FnOnce() -> T) -> (T, Vec<(String, String)>) {
    let outer = TEXT_LINES.with(|sink| sink.replace(Some(Vec::new())));
    let result = render();
    let lines = TEXT_LINES
        .with(|sink| sink.replace(outer))
        .unwrap_or_default();
    (result, lines)
}

#[cfg(test)]
mod py_repr_containers {
    use super::*;

    #[test]
    fn a_list_and_an_object_print_as_python_does() {
        assert_eq!(py_repr(&serde_json::json!([1, "a", null, [true], 2.5])), "[1, 'a', None, [True], 2.5]");
        assert_eq!(py_repr(&serde_json::json!({"k": [1, 2], "o'k": {}})), "{'k': [1, 2], \"o'k\": {}}");
    }
}

#[cfg(test)]
mod model_path_parse {
    use super::*;

    #[test]
    fn a_path_reads_back_as_the_segments_it_was_written_from() {
        for segments in [
            vec!["charts", "c1", "style", "axis_y"],
            vec!["tabs", "Q1.5 / Q2", "rows", "0"],
            vec!["a\"b", "c\\d", ""],
        ] {
            let text = dotted(&segments);
            let expected = ModelPath(segments.iter().map(ToString::to_string).collect());
            assert_eq!(ModelPath::parse(&text), Some(expected), "{text}");
        }
    }

    #[test]
    fn a_malformed_path_is_none() {
        for bad in ["a..b", "a.", ".a", "a[0]x", "a[\"b]", "[\"b\""] {
            assert_eq!(ModelPath::parse(bad), None, "{bad}");
        }
    }
}
