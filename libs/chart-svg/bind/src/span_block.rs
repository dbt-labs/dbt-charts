//! The one hover a ranged bar and the layers over its rows all carry:
//! each named layer's value under its own name, then the bar's start and
//! end and their difference. A nested ranged bar layer reads its open, the bar's high, low and its own close instead, with
//! its own difference. An end a named layer already reads is not repeated.

use crate::context::Context;
use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value};

use crate::bound::{TooltipEntry, SWATCH};
use crate::families::cartesian::unsupported;
use crate::formats::locale::NumberLocale;
use crate::formats::ResolvedFormat;
use crate::rows::row_num;

/// Where a ranged bar's two ends live and what the hover calls them.
pub struct Ends<'a> {
    pub end: &'a str,
    pub end_title: String,
    pub start: &'a str,
    pub start_title: String,
}

/// One value row of the block: a column of the datum's row under a title, swatched when every named layer claims one paint.
#[derive(Clone)]
pub struct BlockRow<'a> {
    pub title: String,
    pub field: &'a str,
    pub swatch: Option<String>,
}

pub struct SpanBlock<'a> {
    rows: Vec<BlockRow<'a>>,
    change_swatch: Option<String>,
    change_ends: (&'a str, &'a str),
    rises_only: bool,
    /// A date measure prints its values as dates and the change as a duration in this unit.
    duration: Option<crate::duration::DurationUnit>,
}

impl<'a> SpanBlock<'a> {
    /// `named` are the layers' rows, `inner` a nested ranged bar's ends; `bar_swatch` keys the bar's own rows to its paint
    /// when the layers are named.
    pub fn new(data: &[Map<String, Value>], base: &Ends<'a>, named: Vec<BlockRow<'a>>, inner: Option<&Ends<'a>>, bar_swatch: Option<&str>, date: bool) -> Self {
        let own = |title: &str, field: &'a str| BlockRow { title: title.to_string(), field, swatch: bar_swatch.map(str::to_string) };
        let (tail, change): (Vec<BlockRow<'a>>, &Ends<'a>) = match inner {
            Some(inner) => (
                vec![own(&inner.start_title, inner.start), own(&base.end_title, base.end), own(&base.start_title, base.start), own(&inner.end_title, inner.end)],
                inner,
            ),
            None => (
                [(&base.start_title, base.start), (&base.end_title, base.end)].into_iter().filter(|(_, field)| named.iter().all(|row| row.field != *field)).map(|(title, field)| own(title, field)).collect(),
                base,
            ),
        };
        let rises_only = crate::value_labels::span_rises_only(data.iter().map(|row| (row_num(row, change.end), row_num(row, change.start))));
        // A date measure reads every length in the one unit of the change ends' median (`span_duration_unit`).
        let duration = date.then(|| crate::duration::DurationUnit::of_median(data.iter().filter_map(|row| Some(row_num(row, change.end)? - row_num(row, change.start)?)).collect()));
        Self { rows: named.into_iter().chain(tail).collect(), change_swatch: bar_swatch.map(str::to_string), change_ends: (change.end, change.start), rises_only, duration }
    }

    /// One datum's rows. A row short of a value fails the render at the first mark that reads it (`label_of`).
    /// `layer_bar` is a ranged bar layer's mark, whose date duration reads in milliseconds.
    pub fn entries(&self, context: &Context, row: &Map<String, Value>, format: &ResolvedFormat, locale: &NumberLocale, layer_bar: bool) -> Result<Vec<TooltipEntry>, Diagnostic> {
        let number = |field: &str| row_num(row, field).ok_or_else(|| unsupported(format!("bar: tooltip block: row has no numeric {field:?}")));
        let titled = |title: &str, swatch: &Option<String>| match swatch {
            Some(color) => format!("{SWATCH}{color}{SWATCH}{title}"),
            None => title.to_string(),
        };
        let mut entries = Vec::with_capacity(self.rows.len() + 1);
        for block in &self.rows {
            let value = number(block.field)?;
            let value = match self.duration {
                Some(_) => crate::duration::tooltip_date(context, value).map_err(diag::err_internal)?,
                None => format.paint_hover(locale, value)?,
            };
            entries.push(TooltipEntry { title: titled(&block.title, &block.swatch), value });
        }
        let (end, start) = (number(self.change_ends.0)?, number(self.change_ends.1)?);
        match self.duration {
            Some(unit) => {
                let days = end - start;
                let length = if layer_bar { format.paint_hover(locale, days * 86_400_000.0)? } else { unit.text(&context.number_locale, days).map_err(diag::err_internal)? };
                let duration = display_text::language::tr("tooltip.duration", None, &[]).map_err(diag::err_internal)?;
                entries.push(TooltipEntry { title: titled(&duration, &self.change_swatch), value: length });
                entries.push(TooltipEntry { title: format!("{}{}", crate::pie::MUTED, titled("", &self.change_swatch)), value: unit.native_text(&context.number_locale, days).map_err(diag::err_internal)? });
            }
            None => entries.push(TooltipEntry { title: titled("\u{394}", &self.change_swatch), value: format.span_difference(locale, self.rises_only, start, end)? }),
        }
        Ok(entries)
    }
}
