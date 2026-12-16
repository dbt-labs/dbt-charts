//! The time vocabulary of the board being drawn: a d3 `timeFormatLocale`
//! definition, the engine's `regional.locale.time`: the month, weekday and period names and
//! the `%c %x %X` patterns that `d3rs::time_format` and `table_dates::strftime` print.
//! A board's lives on its [`Context`](crate::context::Context); this module holds the
//! language's clock words and the test builders.

#[cfg(any(test, feature = "test-support"))]
use d3rs::time_format::Locale;

/// The board language's words for 00:00 and 12:00: size-free text a clock axis places.
pub fn clock_words() -> Result<[String; 2], String> {
    let word = |id: &str| display_text::language::tr(id, None, &[]);
    Ok([word("axis.midnight")?, word("axis.noon")?])
}

#[cfg(any(test, feature = "test-support"))]
pub fn en_us() -> Locale {
    serde_json::from_str(display_text::locale::time_locale("en-US").unwrap())
        .expect("en-US is a valid time locale")
}

/// en-US in the payload's wire shape (test and harness payload builders).
pub fn en_us_wire() -> serde_json::Value {
    serde_json::from_str(display_text::locale::time_locale("en-US").unwrap()).expect("valid JSON")
}

#[cfg(any(test, feature = "test-support"))]
pub fn de_de() -> Locale {
    serde_json::from_str(display_text::locale::time_locale("de-DE").unwrap())
        .expect("de-DE is a valid time locale")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_words_are_the_board_languages() {
        assert_eq!(clock_words().unwrap(), ["Midnight", "Noon"]);
        let german: display_text::language::Language = serde_json::from_str("\"de\"").unwrap();
        let words = display_text::language::with_language(german, || clock_words().unwrap());
        assert_eq!(words, ["Mitternacht", "Mittag"]);
    }

    #[test]
    fn a_locale_with_the_wrong_number_of_months_fails_to_parse() {
        let mut wire: serde_json::Value =
            serde_json::from_str(display_text::locale::time_locale("en-US").unwrap()).unwrap();
        wire["months"].as_array_mut().unwrap().pop();
        assert!(serde_json::from_value::<Locale>(wire).is_err());
    }
}
