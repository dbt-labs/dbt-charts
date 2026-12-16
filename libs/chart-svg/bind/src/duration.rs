//! A date measure's durations: the one unit a span chart reads its lengths in and the date its hover prints
//! (`_DURATION_UNITS`, `span_duration_unit`).

use crate::context::Context;
use d3rs::calendar::civil_from_days;

/// A duration reads in the coarsest unit that keeps it a readable number
/// (`_DURATION_UNITS`): days up to three weeks, weeks up to
/// eight, months beyond.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DurationUnit {
    Day,
    Week,
    Month,
}

impl DurationUnit {
    const ALL: [DurationUnit; 3] = [Self::Day, Self::Week, Self::Month];

    fn message_id(self) -> &'static str {
        match self {
            Self::Day => "duration.day",
            Self::Week => "duration.week",
            Self::Month => "duration.month",
        }
    }

    fn days(self) -> f64 {
        match self {
            Self::Day => 1.0,
            Self::Week => 7.0,
            Self::Month => 30.4375,
        }
    }

    /// The longest length, in days, still read in this unit.
    fn limit(self) -> f64 {
        match self {
            Self::Day => 21.0,
            Self::Week => 56.0,
            Self::Month => f64::INFINITY,
        }
    }

    fn format(self) -> &'static str {
        match self {
            Self::Day => ".0f",
            Self::Week | Self::Month => ".1~f",
        }
    }

    /// The length in this unit, its word in the board
    /// language chosen by the PRINTED number (1.04 weeks prints "1 week").
    pub fn text(self, locale: &crate::formats::locale::NumberLocale, days: f64) -> Result<String, String> {
        let scaled = days / self.days();
        let number = crate::formats::locale::d3_format(locale, self.format(), scaled)
            .map_err(|e| format!("bar: duration format {:?}: {e}", self.format()))?;
        // The word follows the number as printed (0.95 prints "0.9").
        let printed = crate::formats::locale::parse_printed(locale, &number)?;
        display_text::language::tr_value(self.message_id(), printed, &[("n", &number)])
    }

    /// One unit for every duration on a chart, picked from the median length
    /// (`span_duration_unit`), so rows compare at a glance.
    pub fn of_median(mut lengths: Vec<f64>) -> Self {
        lengths.sort_by(f64::total_cmp);
        let median = lengths.get(lengths.len() / 2).copied().unwrap_or(0.0);
        Self::ALL.into_iter().find(|u| median <= u.limit()).expect("the month limit is infinite")
    }

    /// The row's own natural unit, when it differs from the chart's: shown
    /// muted beneath the duration (`span_tooltip_rows`' native-duration row).
    pub fn native_text(self, locale: &crate::formats::locale::NumberLocale, days: f64) -> Result<String, String> {
        let natural = Self::ALL.into_iter().find(|u| days <= u.limit()).expect("the month limit is infinite");
        if natural == self {
            Ok(String::new())
        } else {
            natural.text(locale, days)
        }
    }
}

/// `5 Jan 2026` (`PredefinedTimeFormat.date_short`, `%-d %b %Y`): the house
/// date every span tooltip prints.
pub fn tooltip_date(context: &Context, day: f64) -> Result<String, String> {
    let (y, m, d) = civil_from_days(day.floor() as i64);
    Ok(format!("{d} {} {y}", context.time_locale.short_months[(m - 1) as usize].clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_length_picks_the_charts_one_unit() {
        // `composed-chart-shapes`' gantt: 18, 32, 60, 32, 11 days -> median 32.
        assert_eq!(DurationUnit::of_median(vec![18.0, 32.0, 60.0, 32.0, 11.0]), DurationUnit::Week);
        assert_eq!(DurationUnit::of_median(vec![3.0, 9.0, 21.0]), DurationUnit::Day);
        assert_eq!(DurationUnit::of_median(vec![90.0, 120.0, 400.0]), DurationUnit::Month);
        // The limits are inclusive: 21 days is still days, 56 still weeks.
        assert_eq!(DurationUnit::of_median(vec![21.0]), DurationUnit::Day);
        assert_eq!(DurationUnit::of_median(vec![56.0]), DurationUnit::Week);
    }

    #[test]
    fn a_duration_reads_arabic_digits_back_to_pick_its_word() {
        let mut wire = crate::formats::locale::en_us_wire();
        wire["decimal"] = serde_json::json!("\u{66b}");
        wire["numerals"] = serde_json::json!(
            ["\u{660}", "\u{661}", "\u{662}", "\u{663}", "\u{664}", "\u{665}", "\u{666}", "\u{667}", "\u{668}", "\u{669}"]
        );
        let arabic: crate::formats::locale::NumberLocale = serde_json::from_value(wire).unwrap();
        assert_eq!(DurationUnit::Week.text(&arabic, 18.0).unwrap(), "\u{662}\u{66b}\u{666} weeks");
        assert_eq!(DurationUnit::Week.text(&arabic, 7.3).unwrap(), "\u{661} week");
    }

    #[test]
    fn a_duration_is_singular_by_its_printed_number() {
    let context = &Context::default();
        assert_eq!(DurationUnit::Week.text(&context.number_locale, 18.0).unwrap(), "2.6 weeks");
        // The word follows the board language and the PRINTED number's CLDR
        // plural category: Russian "5 недель" / "2 недели" / "1 неделя".
        let ru = |days: f64| {
            display_text::language::with_language(display_text::language::Language::new("ru").unwrap(), || {
                DurationUnit::Week.text(&context.number_locale, days)
            })
            .unwrap()
        };
        assert_eq!(ru(35.0), "5 недель");
        assert_eq!(ru(14.0), "2 недели");
        assert_eq!(ru(7.0), "1 неделя");
        // 7.3 days is 1.04 weeks, which prints "1".
        assert_eq!(DurationUnit::Week.text(&context.number_locale, 7.3).unwrap(), "1 week");
        // 0.25 weeks prints "0.3": the word reads the printed number.
        assert_eq!(DurationUnit::Week.text(&context.number_locale, 1.75).unwrap(), "0.3 weeks");
        assert_eq!(DurationUnit::Week.text(&context.number_locale, 7.04).unwrap(), "1 week");
        // A span ending before it starts counts by magnitude.
        assert_eq!(DurationUnit::Week.text(&context.number_locale, -7.0).unwrap(), "−1 week");
        assert_eq!(DurationUnit::Day.text(&context.number_locale, 1.0).unwrap(), "1 day");
        assert_eq!(DurationUnit::Month.text(&context.number_locale, 60.0).unwrap(), "2 months");
    }

    #[test]
    fn a_rows_native_unit_shows_only_when_it_differs_from_the_charts() {
    let context = &Context::default();
        // Reference tooltips: 18 days reads "18 days" beneath "2.6 weeks", 32
        // days adds nothing, 60 days reads "2 months".
        assert_eq!(DurationUnit::Week.native_text(&context.number_locale, 18.0).unwrap(), "18 days");
        assert_eq!(DurationUnit::Week.native_text(&context.number_locale, 32.0).unwrap(), "");
        assert_eq!(DurationUnit::Week.native_text(&context.number_locale, 60.0).unwrap(), "2 months");
    }

}
