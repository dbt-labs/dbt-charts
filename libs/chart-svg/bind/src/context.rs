//! The time zone, time locale, week start, number locale and fiscal year start a board's numbers and dates print in.
//!
//! All five come from the board's `regional:`, never from the host: a board with none prints in en-US and
//! UTC, the schema's own fills. A [`Context`] is built once per board and passed to everything that formats
//! a number or reads a calendar; a chart over weekly rows carries its own copy with that week start
//! (`bind::weekly`).

use std::sync::Arc;

use board_model::regional::{NumberLocaleChoice, Regional, TimeLocaleChoice};
use d3rs::time_format::Locale;
use diagnostic::{diag, Diagnostic};
use jiff::tz::TimeZone;
use model_core::Spell;

use crate::formats::locale::NumberLocale;

#[derive(Clone, Debug)]
pub struct Context {
    pub zone: TimeZone,
    pub time_locale: Arc<Locale>,
    /// The day weeks start on, 0 = Sunday: the board's time locale's, or what a chart over weekly rows takes.
    pub week_start: u8,
    /// The first weekday the board's time locale states (0 = Sunday); `None` when it states none, which lets
    /// weekly rows on a Sunday or a Monday choose their own.
    pub stated_week_start: Option<u8>,
    pub number_locale: Arc<NumberLocale>,
    /// The month (1 = January) a date axis that states none of its own opens its fiscal year in.
    pub fiscal_year_start: u8,
}

/// The time locale `regional` states: a named one's tag, or a defined one.
pub fn stated_time(regional: Option<&Regional>) -> Option<&TimeLocaleChoice> {
    regional.and_then(|r| r.locale.as_ref()).and_then(|l| l.time.as_ref())
}

/// The IANA zone `regional` states; a board with none is UTC.
pub fn zone_name(regional: Option<&Regional>) -> &str {
    regional.map_or("UTC", |r| r.time_zone.as_str())
}

/// The first weekday (0 = Sunday) of the board's time locale; a board with none is en-US.
pub fn week_start(regional: Option<&Regional>) -> Result<u8, Diagnostic> {
    match stated_time(regional) {
        Some(TimeLocaleChoice::Definition(definition)) => definition.first_weekday().map_err(diag::err_internal),
        Some(TimeLocaleChoice::Name(name)) => display_text::locale::week_start(name.as_str()).map(|d| d as u8).map_err(diag::err_internal),
        None => display_text::locale::week_start("en-US").map(|d| d as u8).map_err(diag::err_internal),
    }
}

/// `Regional.format_locale`: the board's named or defined number locale, with `regional.currency`'s symbol in its
/// currency template.
pub fn number_locale(regional: Option<&Regional>) -> Result<NumberLocale, Diagnostic> {
    let locale = match regional.and_then(|r| r.locale.as_ref()).map(|l| &l.number) {
        None => NumberLocale::named("en-US"),
        Some(NumberLocaleChoice::Name(name)) => NumberLocale::named(name.as_str()),
        Some(NumberLocaleChoice::Definition(definition)) => NumberLocale::defined(definition),
    }
    .map_err(diag::err_internal)?;
    match regional.and_then(|r| r.currency.as_ref()) {
        Some(currency) => locale.with_currency(currency.as_str()).map_err(diag::err_internal),
        None => Ok(locale),
    }
}

fn named_time(tag: &str) -> Result<Locale, Diagnostic> {
    let definition = display_text::locale::time_locale(tag).map_err(diag::err_internal)?;
    serde_json::from_str(definition).map_err(|e| diag::err_internal(e.to_string()))
}

impl Context {
    /// The context a board's `regional:` names.
    pub fn of(regional: Option<&Regional>) -> Result<Context, Diagnostic> {
        let time_locale = match stated_time(regional) {
            None => named_time("en-US")?,
            Some(TimeLocaleChoice::Name(name)) => named_time(name.as_str())?,
            Some(TimeLocaleChoice::Definition(definition)) => {
                let (wire, _) = definition.d3_wire().map_err(diag::err_internal)?;
                serde_json::from_value(wire).map_err(|e| diag::err_internal(e.to_string()))?
            }
        };
        let stated = stated_time(regional).map(|_| week_start(regional)).transpose()?;
        Ok(Context {
            zone: crate::time_zone::named(zone_name(regional)).map_err(|e| diag::err_internal(e.to_string()))?,
            time_locale: Arc::new(time_locale),
            week_start: stated.unwrap_or(0),
            stated_week_start: stated,
            number_locale: Arc::new(number_locale(regional)?),
            fiscal_year_start: regional.map_or(1, |r| r.fiscal_year_start_month.spell().as_u64().expect("the model bounds the fiscal start month to 1..=12") as u8),
        })
    }

    /// This context for a chart whose weekly rows start their weeks on `week_start`.
    pub fn with_week_start(&self, week_start: u8) -> Context {
        Context { week_start, ..self.clone() }
    }
}

/// What a board with no `regional:` prints in: en-US numbers and dates, in UTC, weeks starting on Sunday.
impl Default for Context {
    fn default() -> Self {
        Context::of(None).expect("en-US is a valid locale")
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Context {
    /// This context speaking `locale` for dates.
    pub fn with_time_locale(self, locale: Locale) -> Context {
        Context { time_locale: Arc::new(locale), ..self }
    }

    /// This context speaking `locale` for numbers.
    pub fn with_number_locale(self, locale: NumberLocale) -> Context {
        Context { number_locale: Arc::new(locale), ..self }
    }

    /// en-US, with the instants printed in the bundled IANA zone `zone`.
    pub fn in_zone(zone: &str) -> Context {
        Context { zone: TimeZone::get(zone).expect("a bundled zone"), ..Context::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use board_model::fixtures as fixture;
    use serde_json::json;

    fn regional(edit: impl FnOnce(&mut serde_json::Value)) -> Regional {
        let mut value = json!({"time_zone": "UTC", "fiscal_year_start_month": 1, "locale": {"number": "en-US", "time": "en-US"}});
        edit(&mut value);
        fixture::build(&value).unwrap()
    }

    fn read(context: &Context) -> (String, i64) {
        (crate::formats::locale::d3_format(&context.number_locale, ",.1f", 1234.5).unwrap(), crate::time_zone::wall_ms(&context.zone, 0).unwrap())
    }

    #[test]
    fn the_stated_number_locale_and_zone_are_the_ones_readers_see() {
        let stated = regional(|r| {
            r["locale"]["number"] = json!("de-DE");
            r["time_zone"] = json!("America/New_York");
        });
        assert_eq!(read(&Context::of(Some(&stated)).unwrap()), ("1.234,5".to_string(), -5 * 3_600_000));
    }

    #[test]
    fn the_time_locales_first_weekday_is_the_one_readers_see() {
        let week = |tag: &str| {
            let stated = regional(|r| r["locale"]["time"] = json!(tag));
            Context::of(Some(&stated)).unwrap().week_start
        };
        assert_eq!((week("en-US"), week("de-DE")), (0, 1));
    }

    #[test]
    fn a_defined_time_locales_names_and_first_weekday_are_the_ones_readers_see() {
        let stated = regional(|r| {
            r["locale"]["time"] = json!({
                "date_time": "%x, %X", "date": "%-m/%-d/%Y", "time": "%-I:%M:%S %p", "periods": ["vorm", "nachm"],
                "days": ["a", "b", "c", "d", "e", "f", "g"], "short_days": ["a", "b", "c", "d", "e", "f", "g"],
                "months": ["m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9", "m10", "m11", "m12"],
                "short_months": ["s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "s12"],
                "week_start": "monday"
            });
        });
        let context = Context::of(Some(&stated)).unwrap();
        assert_eq!((context.time_locale.short_months[0].as_str(), context.week_start, context.stated_week_start), ("s1", 1, Some(1)));
    }

    #[test]
    fn a_board_with_no_regional_states_en_us_and_utc() {
        let context = Context::of(None).unwrap();
        assert_eq!(read(&context), ("1,234.5".to_string(), 0));
        assert_eq!((context.week_start, context.stated_week_start), (0, None));
    }

    #[test]
    fn a_regional_currency_swaps_its_symbol_into_the_locales_template() {
        let money = |locale: &str, currency: &str| {
            let stated = regional(|r| {
                r["locale"]["number"] = json!(locale);
                r["currency"] = json!(currency);
            });
            crate::formats::locale::d3_format(&Context::of(Some(&stated)).unwrap().number_locale, "$,.2f", 1234.5).unwrap()
        };
        assert_eq!(money("en-US", "EUR"), "€1,234.50");
        assert_eq!(money("de-DE", "USD"), "1.234,50\u{a0}$");
        assert_eq!(money("en-US", "CHF"), "CHF\u{a0}1,234.50");
    }

    #[test]
    fn a_defined_number_locale_prints_its_own_marks_and_words() {
        let defined = regional(|r| {
            r["locale"]["number"] = json!({"decimal": ",", "thousands": ".", "grouping": [3], "currency": ["", " EUR"], "analytic": [" Tsd", " Mn", " Mrd", " Bn"], "narrative": ["tsd", "mio", "mrd", "bio"]})
        });
        let context = Context::of(Some(&defined)).unwrap();
        assert_eq!(crate::formats::locale::d3_format(&context.number_locale, "$,.1f", 1234.5).unwrap(), "1.234,5 EUR");
        assert_eq!(context.number_locale.magnitude_word("M", "narrative").unwrap(), Some("mio".to_string()));
    }

    #[test]
    fn a_currency_without_a_minor_unit_prints_whole_units() {
        let full = |currency: &str| {
            let stated = regional(|r| r["currency"] = json!(currency));
            let context = Context::of(Some(&stated)).unwrap();
            crate::formats::resolve_format(&crate::formats::AuthoredFormat::named("currency_full"), crate::formats::Formats::new(&context.number_locale, None)).unwrap()
        };
        assert_eq!(full("JPY"), "$,.0f");
        assert_eq!(full("USD"), "$,.2f");
    }
}
