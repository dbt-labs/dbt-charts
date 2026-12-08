//! The language, time locale, week start, number locale, time zone and fiscal year start a board's words, numbers and dates print in,
//! opened for the whole render.
//!
//! All six come from the board's `regional:`, never from the host: a board with none prints in en-US and
//! UTC, the schema's own fills. The thread-locals the readers in `bind` and `layout` consult are only the
//! transport.

use bind::formats::locale::{with_number_locale, NumberLocale};
use board_model::regional::{NumberLocaleChoice, Regional, TimeLocaleChoice};
use model_core::Spell;
use d3rs::time_format::Locale;
use diagnostic::{diag, Diagnostic};
use display_text::language::{language_of_time_locale, with_language, Language};
use jiff::tz::TimeZone;

pub(crate) struct Scope {
    language: Language,
    locale: Locale,
    /// The first weekday a named `locale.time` states, 0 = Sunday; None when the board states no time locale.
    week_start: Option<u8>,
    number: NumberLocale,
    zone: TimeZone,
    /// The month a date axis that states none of its own opens its fiscal year in.
    fiscal_year_start: u8,
}

/// The IANA zone `regional` states; a board with none is UTC.
pub(crate) fn zone_name(regional: Option<&Regional>) -> &str {
    regional.map_or("UTC", |r| r.time_zone.as_str())
}

/// The first weekday (0 = Sunday) of the board's time locale; a board with none is en-US.
pub(crate) fn week_start(regional: Option<&Regional>) -> Result<u8, Diagnostic> {
    match stated_time(regional) {
        Some(TimeLocaleChoice::Definition(definition)) => definition.first_weekday().map_err(diag::err_internal),
        Some(TimeLocaleChoice::Name(name)) => display_text::locale::week_start(name.as_str()).map(|d| d as u8).map_err(diag::err_internal),
        None => display_text::locale::week_start("en-US").map(|d| d as u8).map_err(diag::err_internal),
    }
}

/// The time locale `regional` states: a named one's tag, or a defined one.
fn stated_time(regional: Option<&Regional>) -> Option<&TimeLocaleChoice> {
    regional.and_then(|r| r.locale.as_ref()).and_then(|l| l.time.as_ref())
}

/// `Regional.format_locale`: the board's named or defined number locale, with `regional.currency`'s symbol in its
/// currency template.
pub(crate) fn number_locale(regional: Option<&Regional>) -> Result<NumberLocale, Diagnostic> {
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

/// The scope a board's `regional:` names.
pub(crate) fn of(regional: Option<&Regional>) -> Result<Scope, Diagnostic> {
    let (locale, tag) = match stated_time(regional) {
        None => (named_time("en-US")?, Some("en-US")),
        Some(TimeLocaleChoice::Name(name)) => (named_time(name.as_str())?, Some(name.as_str())),
        Some(TimeLocaleChoice::Definition(definition)) => {
            let (wire, _) = definition.d3_wire().map_err(diag::err_internal)?;
            (serde_json::from_value(wire).map_err(|e| diag::err_internal(e.to_string()))?, None)
        }
    };
    let week = stated_time(regional).map(|_| week_start(regional)).transpose()?;
    let language = regional.and_then(|r| r.language.as_ref()).map(|l| l.as_str());
    let code = language.unwrap_or_else(|| language_of_time_locale(tag));
    Ok(Scope {
        language: Language::new(code).map_err(diag::err_internal)?,
        locale,
        week_start: week,
        number: number_locale(regional)?,
        zone: bind::time_zone::named(zone_name(regional)).map_err(|e| diag::err_internal(e.to_string()))?,
        fiscal_year_start: regional.map_or(1, |r| r.fiscal_year_start_month.spell().as_u64().expect("the model bounds the fiscal start month to 1..=12") as u8),
    })
}

fn named_time(tag: &str) -> Result<Locale, Diagnostic> {
    let definition = display_text::locale::time_locale(tag).map_err(diag::err_internal)?;
    serde_json::from_str(definition).map_err(|e| diag::err_internal(e.to_string()))
}

impl Scope {
    pub(crate) fn within<T>(&self, render: impl FnOnce() -> T) -> T {
        with_language(self.language, || {
            bind::time_locale::with_time_locale(&self.locale, || {
                bind::time_locale::with_stated_week_start(self.week_start, || {
                    bind::time_locale::with_week_start(self.week_start.unwrap_or(0), || with_number_locale(&self.number, || bind::time_zone::with_time_zone(&self.zone, || bind::time_locale::with_fiscal_year_start(self.fiscal_year_start, render))))
                })
            })
        })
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

    fn read(scope: &Scope) -> (String, i64) {
        scope.within(|| (bind::formats::locale::d3_format(",.1f", 1234.5).unwrap(), bind::time_zone::wall_ms(0).unwrap()))
    }

    #[test]
    fn the_stated_number_locale_and_zone_are_the_ones_readers_see() {
        let stated = regional(|r| {
            r["locale"]["number"] = json!("de-DE");
            r["time_zone"] = json!("America/New_York");
        });
        assert_eq!(read(&of(Some(&stated)).unwrap()), ("1.234,5".to_string(), -5 * 3_600_000));
    }

    #[test]
    fn the_time_locales_first_weekday_is_the_one_readers_see() {
        let week = |tag: &str| {
            let stated = regional(|r| r["locale"]["time"] = json!(tag));
            of(Some(&stated)).unwrap().within(bind::time_locale::active_week_start)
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
        let scope = of(Some(&stated)).unwrap();
        let (month, week) = scope.within(|| (bind::time_locale::active_time_locale().unwrap().short_months[0].clone(), bind::time_locale::active_week_start()));
        assert_eq!((month.as_str(), week), ("s1", 1));
    }

    #[test]
    fn a_board_with_no_regional_states_en_us_and_utc() {
        assert_eq!(read(&of(None).unwrap()), ("1,234.5".to_string(), 0));
    }

    #[test]
    fn a_regional_currency_swaps_its_symbol_into_the_locales_template() {
        let money = |locale: &str, currency: &str| {
            let stated = regional(|r| {
                r["locale"]["number"] = json!(locale);
                r["currency"] = json!(currency);
            });
            of(Some(&stated)).unwrap().within(|| bind::formats::locale::d3_format("$,.2f", 1234.5).unwrap())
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
        let scope = of(Some(&defined)).unwrap();
        assert_eq!(scope.within(|| bind::formats::locale::d3_format("$,.1f", 1234.5).unwrap()), "1.234,5 EUR");
        assert_eq!(scope.within(|| bind::formats::locale::active_number_locale().magnitude_word("M", "narrative").unwrap()), Some("mio".to_string()));
    }

    #[test]
    fn a_currency_without_a_minor_unit_prints_whole_units() {
        let full = |currency: &str| {
            let stated = regional(|r| r["currency"] = json!(currency));
            of(Some(&stated)).unwrap().within(|| bind::formats::resolve_format(&bind::formats::AuthoredFormat::named("currency_full"), bind::formats::Formats::new(None)).unwrap())
        };
        assert_eq!(full("JPY"), "$,.0f");
        assert_eq!(full("USD"), "$,.2f");
    }
}
