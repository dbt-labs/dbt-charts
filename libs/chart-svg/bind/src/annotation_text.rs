//! An annotation's `text:` rendered the way the engine does:
//! `{{ value }}`, `{{ series }}` and a `format` filter whose spec is optional, in a strict environment.
//!
//! `value` is the one anchor value a mark prints (y's, else x's) and `format` prints it in the y axis' own
//! format, a date in the board's date format; `format('<spec>')` names its own.

use crate::context::Context;
use std::sync::{Arc, Mutex};

use diagnostic::{diag, Diagnostic};
use pyrepr::py_str_repr;
use column_types::ColumnType;
use minijinja::value::Value;
use minijinja::{Error, ErrorKind};
use template::environment::{environment, Kind};

use crate::bound::AnnotationScalar;
use crate::display_text::temporal_text;
use crate::formats::{Notation, column_format, format_value, paint_parts, is_predefined_name, resolve_format, AuthoredFormat, Formats, Kind as FormatKind, ResolvedFormat, Tiers};

/// Why a text does not render: the engine's `AnnotationTextError` reason, or a diagnostic of its own (a format raising
/// its code from inside the filter).
pub enum Failure {
    Reason(String),
    Diagnostic(Diagnostic),
}

/// What the text reads of its chart.
pub struct Reads<'a> {
    /// The format of the axis the value sits on, which `{{ value | format }}` prints a number in (`None` is the default number's).
    pub number_format: &'a ResolvedFormat,
    pub formats: Formats<'a>,
    /// Whether the chart has a `color:` channel: without one `series` names nothing.
    pub colored: bool,
}

/// `render_annotation_text`: `text` over the mark's `value` and `series`.
pub fn render(context: &Context, text: &str, value: Option<&AnnotationScalar>, series: Option<&str>, reads: &Reads<'_>) -> Result<String, Failure> {
    let reason = |why: String| Failure::Reason(format!("text {}: {why}", py_str_repr(text)));
    if !["{{", "{%", "{#"].iter().any(|open| text.contains(open)) {
        return Ok(text.to_string());
    }
    let info = template::parse(text, Kind::Annotation).map_err(|errors| match errors.first() {
        Some(error) => reason(error.message.clone()),
        None => Failure::Diagnostic(diag::err_internal(format!("parsing text {} failed without an error", py_str_repr(text)))),
    })?;
    if !reads.colored && info.variables.contains("series") {
        return Err(reason("series needs a chart with color".to_string()));
    }
    if let Some(unknown) = info.variables.iter().find(|name| !["value", "series"].contains(&name.as_str())) {
        return Err(reason(format!("'{unknown}' is undefined")));
    }
    let raised = Arc::new(Mutex::new(None));
    let mut env = environment(Kind::Annotation).map_err(|e| reason(e.to_string()))?;
    // `_finalize_none`: a null prints as nothing.
    env.set_formatter(|out, state, value| if value.is_none() { Ok(()) } else { minijinja::escape_formatter(out, state, value) });
    let number_format = reads.number_format.clone();
    // The filter outlives this borrow of the board's aliases, so it owns a copy.
    let aliases = Arc::new(reads.formats.aliases().cloned());
    let sink = raised.clone();
    let context = context.clone();
    env.add_filter("format", move |value: Value, spec: Option<String>| -> Result<String, Error> {
        format_filter(&context, &value, spec.as_deref(), &number_format, Formats::new(&context.number_locale, aliases.as_ref().as_ref())).map_err(|failure| match failure {
            Failure::Reason(why) => Error::new(ErrorKind::InvalidOperation, why),
            Failure::Diagnostic(diagnostic) => {
                *sink.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(diagnostic);
                Error::from(ErrorKind::InvalidOperation)
            }
        })
    });
    let value = match value {
        Some(AnnotationScalar::Number(n)) => Value::from(*n),
        Some(AnnotationScalar::Date(text) | AnnotationScalar::Text(text)) => Value::from(text.as_str()),
        None => Value::from(()),
    };
    let context = minijinja::context! { value, series };
    let rendered = env.render_str(text.strip_suffix('\n').unwrap_or(text), context);
    if let Some(diagnostic) = raised.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        return Err(Failure::Diagnostic(diagnostic));
    }
    let rendered = rendered.map_err(|e| reason(e.detail().map_or_else(|| e.to_string(), str::to_string)))?;
    if rendered.contains(['\n', '\r']) {
        return Err(Failure::Reason(format!("text {} renders a line break", py_str_repr(text))));
    }
    Ok(rendered)
}

/// `format_annotation`: a number in the axis' format (or `spec`), a date in the board's date format (or `spec`).
fn format_filter(context: &Context, value: &Value, spec: Option<&str>, number_format: &ResolvedFormat, formats: Formats<'_>) -> Result<String, Failure> {
    let diagnostic = Failure::Diagnostic;
    let authored = spec.map(AuthoredFormat::named);
    if let Some(iso) = value.as_str() {
        let tiers = Tiers { own: authored.as_ref(), ..Tiers::default() };
        return temporal_text(context, iso, &ColumnType::String, tiers, formats).map_err(diagnostic);
    }
    if let Some(spec) = spec {
        let resolved = resolve_format(&AuthoredFormat::named(spec), formats).map_err(diagnostic)?;
        let named = is_predefined_name(&resolved) || formats.defines(spec);
        if let (false, Err(error)) = (named, d3rs::format_spec::parse(&resolved)) {
            return Err(Failure::Reason(error.message(&resolved, py_str_repr)));
        }
    }
    let number = f64::try_from(value.clone()).map_err(|_| Failure::Reason("format has no value: this annotation has no single anchor value".to_string()))?;
    let locale = &context.number_locale;
    match authored {
        Some(authored) => format_value(number, &authored, formats, locale),
        // An axis with no format of its own prints the default number's (`resolve_format_parts(None)`).
        None if *number_format == ResolvedFormat::default() => {
            let parts = column_format(FormatKind::Number, Tiers::default(), formats, None, Some(Notation::Analytic), &[]).map_err(diagnostic)?;
            paint_parts(number, &parts, formats, locale)
        }
        None => {
            let shared = number_format.with_register(Notation::Analytic).shared_percent(&[number]).and_then(|shared| shared.at_value(number)).map_err(diagnostic)?;
            let alone = if shared.is_house_si() { shared.run_of_one(number).map_err(diagnostic)? } else { shared };
            paint_parts(number, &alone, formats, locale)
        }
    }
    .map_err(diagnostic)
}
