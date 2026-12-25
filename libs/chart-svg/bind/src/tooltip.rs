//! A chart's `tooltip:` columns: the rows each adds to a mark's hover card, after the mark's own.
//!
//! [`resolve`] is the engine's `resolve_tooltip`: each entry's
//! label (its own, else the chart's `field_labels` entry, else the column's derived title) and format,
//! decided by the column's values: all numbers take a number format, all dates a time format, and
//! anything else prints as the text it is. [`Tooltip::rows`] is `tooltip_extra::rows_for`: one row's
//! cells painted with them.

use crate::context::Context;
use column_types::{ColumnType, ColumnTypes};
use d3rs::native::NULL_DISPLAY;
use diagnostic::{diag, Diagnostic};
use pyrepr::{py_str, py_str_repr};
use indexmap::IndexMap;
use serde_json::{Map, Value};

use board_model::board::Board;
use board_model::chart::tooltip::TooltipField;
use board_model::chart::ChartLink;
use board_model::ids::QueryId;

use crate::formats::locale::NumberLocale;
use crate::derived::Placed;
use crate::formats::{hover_register, column_format, is_time_format, resolve_format, Formats, Kind, ResolvedFormat, Tiers, TEXT_NAMES};
use crate::kpi::{authored_format, declared_column_format, declared_named_format};
use crate::table_text_format;
use crate::table_dates::{parse_temporal, strftime, TemporalError};

/// `ROLE_EXTRA`: the invisible code point that marks an authored row of a hover card.
pub const ROLE_EXTRA: char = '\u{200D}';
/// `ROLE_LINK`: follows `ROLE_EXTRA` on a row whose value is a link's href, which the runtime draws as a link a pinned card can follow.
pub const ROLE_LINK: char = '\u{206F}';
/// `ROLE_TEXT`: follows `ROLE_EXTRA` on a row whose value is prose from a string column, which the runtime draws as text rather than a number.
pub const ROLE_TEXT: char = '\u{206E}';
/// `SEMICOLON_ESCAPE`: what a `;` inside a value becomes, since `;` separates a hover card's rows.
pub const SEMICOLON_ESCAPE: char = '\u{E000}';

/// One authored column as its rows print it.
#[derive(Debug, Clone, PartialEq)]
struct Field {
    column: String,
    label: String,
    format: Option<ResolvedFormat>,
    /// Whether the entry's own `format:` states a `spec`, which prints exactly; otherwise the column's format paints at hover precision.
    exact: bool,
    /// `url` or `email` when the column's format links its values.
    link: Option<&'static str>,
}

/// A chart's resolved `tooltip:` columns, in authored order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tooltip {
    fields: Vec<Field>,
}

/// A value kind a tooltip column is resolved for.
fn kind_of(values: &[&Value]) -> Option<Kind> {
    if values.is_empty() {
        None
    } else if values.iter().all(|v| v.is_number()) {
        Some(Kind::Number)
    } else if values.iter().all(|v| v.as_str().is_some_and(crate::display_text::is_temporal_text)) {
        Some(Kind::Time)
    } else {
        None
    }
}

/// `resolve_tooltip`: each of `entries` (a numeric column printing `rows_per_column` rows on its card: one per gathered mark) against the chart's `field_labels`, the query `query`'s
/// declared `formats:` on `board`, the board's format table `formats`, and the rows it draws.
#[allow(clippy::too_many_arguments)]
pub fn resolve(
    entries: &[TooltipField],
    field_labels: &IndexMap<String, String>,
    board: &Board,
    query: Option<&QueryId>,
    rows: &[Map<String, Value>],
    formats: Formats,
    chart_id: &str,
    rows_per_column: usize,
) -> Result<Tooltip, Diagnostic> {
    let fields = entries
        .iter()
        .map(|entry| {
            let column = entry.column.as_str();
            let present: Vec<&Value> = rows.iter().filter_map(|row| row.get(column)).filter(|v| !v.is_null()).collect();
            let own = entry.format.as_ref().map(authored_format);
            let link = link_name(own.as_ref(), board, query, column, formats)?;
            if let Some(name) = link {
                let at_chart = |error: Diagnostic| error.with_sink_param("chart_id", chart_id.into());
                if present.iter().any(|value| value.is_number()) {
                    return Err(at_chart(table_text_format::numbers_under_text_name(name)));
                }
                let place = format!("Chart {} tooltip column {}", py_str_repr(chart_id), py_str_repr(column));
                for value in &present {
                    table_text_format::text_format_link(name, &py_str(value), &place).map_err(at_chart)?;
                }
            }
            let format = match kind_of(&present).filter(|_| link.is_none()) {
                Some(kind) => {
                    let declared = declared_column_format(board, query, &[column], formats, kind == Kind::Time)?;
                    let values: Vec<f64> = present.iter().filter_map(|v| v.as_f64()).collect();
                    let tiers = Tiers { own: own.as_ref(), column: declared.as_ref(), ..Tiers::default() };
                    Some(column_format(kind, tiers, formats, None, (kind == Kind::Number).then_some(hover_register(rows_per_column)), if kind == Kind::Number { &values } else { &[] })?)
                }
                None if link.is_none() && !present.is_empty() && (own.is_some() || declared_column_format(board, query, &[column], formats, false)?.is_some() || declared_column_format(board, query, &[column], formats, true)?.is_some()) => {
                    return Err(Diagnostic::raised_by_resolve(format!(
                        "Chart {} tooltip column {} holds text or mixed values, so a format has nothing to format (authored, or declared in the query's formats:). Drop the format, or tooltip a numeric or date column.",
                        py_str_repr(chart_id),
                        py_str_repr(column)
                    ))
                    .with_sink_param("chart_id", chart_id.into()));
                }
                None => None,
            };
            let label = match &entry.label {
                Some(label) => label.as_str().to_string(),
                None => match field_labels.get(column) {
                    Some(label) => label.clone(),
                    None => display_text::slug_to_text(column).map_err(diag::err_internal)?,
                },
            };
            if label.contains(':') || label.contains(';') {
                return Err(Diagnostic::raised_by_resolve(format!(
                    "Chart {} tooltip column {} has the label {}; a tooltip label cannot contain ':' or ';'.",
                    py_str_repr(chart_id),
                    py_str_repr(column),
                    py_str_repr(&label)
                ))
                .with_sink_param("chart_id", chart_id.into()));
            }
            Ok(Field { column: column.to_string(), label, format, exact: own.as_ref().is_some_and(|own| own.spec.is_some()), link })
        })
        .collect::<Result<_, Diagnostic>>()?;
    Ok(Tooltip { fields })
}

/// `url` or `email` when the entry's format (its own, else the one the query declares for the column) links its values.
fn link_name(own: Option<&crate::formats::AuthoredFormat>, board: &Board, query: Option<&QueryId>, column: &str, formats: Formats) -> Result<Option<&'static str>, Diagnostic> {
    let declared;
    let name = match own {
        Some(own) => own,
        None => {
            declared = declared_named_format(board, query, &[column])?;
            let Some(declared) = declared.as_ref() else { return Ok(None) };
            declared
        }
    };
    let resolved = resolve_format(name, formats)?;
    Ok(TEXT_NAMES.iter().copied().find(|text| *text == resolved))
}

/// A tooltip error the engine raises as the chart's own card: a link beside the chart's `link:`, a number under a text name, a value
/// that is no absolute URL.
pub fn is_chart_error(error: &Diagnostic) -> bool {
    [diagnostic::codes::ERR_TOOLTIP_LINK_BESIDE_CHART_LINK.id, diagnostic::codes::ERR_TABLE_FORMAT_KIND_MISMATCH.id, diagnostic::codes::ERR_URL_VALUE_NOT_ABSOLUTE.id].contains(&error.code)
}

/// The host's automatic link for the chart (`links::automatic`), none when its tooltip holds a link (`_dispatch.resolve`'s
/// `automatic_link_candidate = None`), and the error of a tooltip link beside an authored `link:` (`tooltip_links`).
pub fn automatic_link<'a>(entries: &[TooltipField], base: &board_model::chart::ChartBase, placed: &Placed<'_>, board: &Board, run: &'a crate::run::RunResult) -> Result<Option<&'a str>, Diagnostic> {
    let query = match &base.query {
        Some(board_model::chart::ChartQuery::Hoisted(query)) => Some(query),
        _ => None,
    };
    Ok(if links(entries, placed, base.link.as_ref(), board, query)? { None } else { crate::links::automatic(run, placed.public_id) })
}

/// `tooltip_links`: whether the hover card holds a link, which makes a click pin it, and so takes the host's automatic link
/// from the chart. A click cannot both pin the card and follow the chart's own `link:`, so the two are an error (`link: false`
/// is no link).
pub fn links(entries: &[TooltipField], placed: &Placed<'_>, authored: Option<&ChartLink>, board: &Board, query: Option<&QueryId>) -> Result<bool, Diagnostic> {
    let context = placed.context;
    let aliases = crate::formats::aliases(&placed.style.formats);
    let formats = Formats::new(&context.number_locale, Some(&aliases));
    for entry in entries {
        let own = entry.format.as_ref().map(authored_format);
        if link_name(own.as_ref(), board, query, entry.column.as_str(), formats)?.is_some() {
            return match authored {
                Some(ChartLink::On(_)) => Err(diag::err_tooltip_link_beside_chart_link(placed.public_id, entry.column.as_str())),
                _ => Ok(true),
            };
        }
    }
    Ok(false)
}

impl Tooltip {
    /// `rows_for`: the rows `row` adds to its hover card, each `ROLE_EXTRA label: value`.
    pub fn rows(&self, context: &Context, row: &Map<String, Value>, schema: &ColumnTypes, locale: &NumberLocale) -> Result<Vec<String>, Diagnostic> {
        Ok(self.entries(context, row, schema, locale)?.into_iter().map(|entry| format!("{}: {}", entry.title, entry.value)).collect())
    }

    /// The same rows as hover entries, each titled `ROLE_EXTRA label`.
    pub fn entries(&self, context: &Context, row: &Map<String, Value>, schema: &ColumnTypes, locale: &NumberLocale) -> Result<Vec<crate::bound::TooltipEntry>, Diagnostic> {
        self.fields
            .iter()
            .map(|field| {
                let (value, role) = field.value(context, row, schema, locale)?;
                Ok(crate::bound::TooltipEntry { title: format!("{ROLE_EXTRA}{}{}", role.map(String::from).unwrap_or_default(), field.label), value })
            })
            .collect()
    }
}

impl Field {
    /// `TooltipField.value` and `tooltip_extra::row`: a cell printed with its column's format, `;` escaped, and its row's role. A `url` or
    /// `email` cell is the href it implies and its row a link row (`ROLE_LINK`); a blank one is an empty value, no link. A string column's
    /// cell that no format paints is a text row (`ROLE_TEXT`).
    fn value(&self, context: &Context, row: &Map<String, Value>, schema: &ColumnTypes, locale: &NumberLocale) -> Result<(String, Option<char>), Diagnostic> {
        let wrong = |why: String| diag::err_internal(format!("tooltip column {:?}: {why}", self.column));
        let cell = row.get(&self.column).ok_or_else(|| wrong("missing from the row".into()))?;
        let mut role = None;
        let text = match (cell, &self.format) {
            (Value::Null, _) => NULL_DISPLAY.to_string(),
            (cell, _) if self.link.is_some() => {
                let name = self.link.expect("the guard names a text format");
                match table_text_format::text_format_link(name, &py_str(cell), &format!("tooltip column {:?}", self.column))? {
                    Some(href) => {
                        role = Some(ROLE_LINK);
                        href
                    }
                    None => String::new(),
                }
            }
            (Value::Number(n), Some(format)) if !is_time_format(&format.spec) => {
                let value = n.as_f64().ok_or_else(|| wrong(format!("{n} is not a finite number")))?;
                if self.exact { format.paint_house(locale, value)? } else { format.paint_house_hover(locale, value)? }
            }
            (Value::String(text), Some(format)) if is_time_format(&format.spec) => {
                let declared: &ColumnType = schema.get(&self.column).map_err(wrong)?;
                match parse_temporal(text.trim(), declared) {
                    Ok(Some(moment)) => strftime(context, moment, &format.spec).map_err(wrong)?,
                    Ok(None) => return Err(wrong(format!("{text:?} is not a date"))),
                    Err(TemporalError::Invalid(why) | TemporalError::Unported(why)) => return Err(wrong(why)),
                }
            }
            (_, Some(format)) => return Err(wrong(format!("{cell} does not fit the format {:?}", format.spec))),
            (Value::String(text), None) => {
                if *schema.get(&self.column).map_err(wrong)? == ColumnType::String {
                    role = Some(ROLE_TEXT);
                }
                text.clone()
            }
            (Value::Number(_) | Value::Bool(_), None) => cell.to_string(),
            (_, None) => return Err(wrong(format!("{cell} is not a scalar"))),
        };
        Ok((escape_semicolons(&text, &format!("tooltip column {:?}", self.column))?, role))
    }
}

/// `text` as one hover row's value: each `;` becomes `SEMICOLON_ESCAPE`, and a text holding the escape itself refuses, naming `at`.
pub fn escape_semicolons(text: &str, at: &str) -> Result<String, Diagnostic> {
    if text.contains(SEMICOLON_ESCAPE) {
        return Err(Diagnostic::refused(format!("{at}: {text:?} holds the character reserved to escape ';'")));
    }
    Ok(text.replace(';', &SEMICOLON_ESCAPE.to_string()))
}
