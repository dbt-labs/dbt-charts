//! The x axis's ARIA caption as the x-type law resolved it, over
//! `layout::chrome::axis_caption`, the caption law every family shares.

use ::bind::temporal::{TimeUnit, VegaType};
use ::bind::time_axis::{Grain as AxisGrain, TimeAxis};
use ::bind::x_type::{Grain, XResolution};
use ::layout::time_labels::LabelUnit;
use super::temporal::{axis_time_format, time_unit_specifier};
use crate::common::AxisStyle;

pub(crate) use ::layout::chrome::axis_caption::{
    category_axis_caption, date_value_caption, slot_format, value_axis_caption, vega_axis_format, AxisCaption,
    CaptionScale, NumericScale, MS_PER_DAY,
};

/// The caption of an x axis as the x-type law resolved it: a category for an
/// ordinal or nominal type, a `utc` scale over the bucket starts under a
/// calendar grain, a `time` scale over the raw instants without one, and a
/// numeric scale for a quantitative type. `domain` is the axis's x values,
/// year-shaped values already read as dates, and for a category the scale's
/// own order. `aware`: the column's values are instants, which an unbucketed
/// axis captions in the board zone.
pub fn x_axis_caption(
    text: &str,
    axis: &AxisStyle,
    resolution: &XResolution,
    domain: &[String],
    plot_w: f64,
    aware: bool,
) -> Result<AxisCaption, String> {
    match resolution.vl_type {
        VegaType::Ordinal | VegaType::Nominal => {
            let dates = ::bind::time_axis::Dates::read(domain);
            let values: Vec<String> = domain.iter().zip(&dates.date).map(|(v, &date)| bucket_text(v, date, resolution.grain)).collect();
            category_axis_caption(text, axis, &values)
        }
        VegaType::Temporal => {
            let grain = match resolution.grain {
                Grain::Calendar(unit) => Some(unit),
                Grain::None | Grain::Part(_) => None,
            };
            let format = match (authored_time_format(axis, grain)?, resolution.grain) {
                (Some(format), _) => Some(format),
                (None, Grain::Calendar(unit)) => Some(time_unit_specifier(unit).to_string()),
                (None, Grain::Part(part)) => Some(part.format_spec().to_string()),
                (None, Grain::None) => None,
            };
            // The axis read every date of the domain; one that is no date has no place on it.
            let mut time = TimeAxis::new(AxisGrain { unit: grain, part: None, band: false }, std::collections::HashMap::new());
            for date in domain {
                time.add(date).map_err(|_| format!("axis aria: x value {date:?} is not a date"))?;
            }
            let bucket_day = |date: &str| if grain.is_some() { time.day_of_bucket(date) } else { time.day(date) };
            // Vega's timeunit transform reads a year below 100 as NaN, which stays out of the domain.
            let finite = |d: &&String| !(grain.is_some() && time.get(d).is_some_and(|instant| instant.nan));
            let mut days: Vec<f64> = domain.iter().filter(finite).map(|d| bucket_day(d)).filter(|d| !d.is_nan()).collect();
            if days.is_empty() {
                // Every date is NaN to Vega, which prints it as `NaN`: name the dates instead.
                days = domain.iter().map(|d| bucket_day(d)).filter(|d| !d.is_nan()).collect();
            }
            let extent = if days.is_empty() {
                (f64::NAN, f64::NAN)
            } else {
                (
                    days.iter().copied().fold(f64::INFINITY, f64::min),
                    days.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                )
            };
            let (lo, hi) = super::scatter_axis::authored_day_domain(axis, "axis aria")?.unwrap_or(extent);
            let pad = axis.scale.get("padding").and_then(|p| p.as_f64()).unwrap_or(0.0);
            let (lo, hi) = padded_day_domain((lo, hi), plot_w, pad);
            let scale = CaptionScale::Time {
                utc: grain.is_some(),
                // A bucket start is a UTC-midnight date, not an instant: it prints as written.
                aware: resolution.grain == Grain::None && aware,
                domain: (lo * MS_PER_DAY, hi * MS_PER_DAY),
                format,
            };
            Ok(AxisCaption::new(text, &axis.title, scale).bare_if_undrawn(axis))
        }
        VegaType::Quantitative => {
            let numbers = domain
                .iter()
                .map(|v| super::line::bind::x_number(v).ok_or_else(|| format!("axis aria: x value {v:?} is not a number")))
                .collect::<Result<Vec<_>, _>>()?;
            let lo = numbers.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            value_axis_caption(text, &axis.title, axis, (lo, hi), false)
        }
    }
}

/// The strftime spec an axis labels its dates with: the authored time
/// `labels.format`, else the name a board redefined for the label grain.
pub fn authored_time_format(axis: &AxisStyle, grain: Option<TimeUnit>) -> Result<Option<String>, String> {
    let label_grain = match grain {
        Some(unit) => LabelUnit::resolve(unit, axis.labels.time_unit.as_deref())?.grain(),
        None => None,
    };
    Ok(axis_time_format(axis.labels.spec(), &axis.grain_formats, label_grain).map(str::to_string))
}

/// A date scale's domain in days, widened by `scale.padding` pixels over a
/// range `plot_w` wide; Dates keep whole milliseconds.
pub fn padded_day_domain(domain: (f64, f64), plot_w: f64, pad: f64) -> (f64, f64) {
    let (lo, hi) = crate::vega_fit::pad_domain(domain, plot_w, pad, d3rs::scale::Transform::Identity);
    let whole_ms = |day: f64| (day * MS_PER_DAY + 1e-3).trunc() / MS_PER_DAY;
    (whole_ms(lo), whole_ms(hi))
}

/// A category date as its calendar bucket's date-only text: the ordinal
/// scaffold keys every row by `bucket.isoformat()`. `date` is the date the
/// axis read `value` as written on.
pub fn bucket_text(value: &str, date: Option<(i32, u8, u8)>, grain: Grain) -> String {
    match (grain, date) {
        (Grain::Calendar(_), Some((y, m, d))) => format!("{y:04}-{m:02}-{d:02}"),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::bind::formats::locale::{with_number_locale, NumberLocale};
    use ::bind::time_locale::{en_us, with_time_locale};
    use ::layout::contract::AxisChannel;

    fn axis(patch: serde_json::Value) -> AxisStyle {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/line_single.json")).expect("fixture parses");
        let mut axis = fixture["resolved"]["style"]["axis_y"].clone();
        axis.as_object_mut().expect("an axis object").extend(patch.as_object().expect("a patch object").clone());
        serde_json::from_value(axis).expect("axis_y")
    }

    fn plain(mut axis: AxisStyle) -> AxisStyle {
        axis.labels.format = None;
        axis
    }

    fn x_caption(axis: &AxisStyle, vl_type: VegaType, grain: Grain, domain: &[&str]) -> String {
        let resolution = XResolution { vl_type, from_data: vl_type, grain, fill_grain: grain };
        let domain: Vec<String> = domain.iter().map(|d| d.to_string()).collect();
        let aware = ::bind::time_zone::all_aware(domain.iter().map(String::as_str));
        let caption = x_axis_caption("", axis, &resolution, &domain, 600.0, aware).expect("a caption");
        with_number_locale(&NumberLocale::en_us(), || {
            with_time_locale(&en_us(), || caption.describe(AxisChannel::X).expect("describes"))
        })
    }
    #[test]
    fn a_calendar_grain_names_its_bucket_starts_in_the_time_unit_format() {
        let axis = plain(axis(serde_json::json!({})));
        let month = Grain::Calendar(TimeUnit::YearMonth);
        assert_eq!(
            x_caption(&axis, VegaType::Temporal, month, &["2026-06-01", "2026-01-01", "2026-03-01"]),
            "X-axis for a utc scale with values from January 2026 to June 2026"
        );
        let week = Grain::Calendar(TimeUnit::YearWeek);
        assert_eq!(
            x_caption(&axis, VegaType::Temporal, week, &["2024-01-03", "2024-01-17"]),
            "X-axis for a utc scale with values from 2023 W53 to 2024 W02"
        );
    }

    #[test]
    fn a_year_below_a_thousand_pads_to_four_digits_and_below_a_hundred_leaves_the_domain() {
        let axis = plain(axis(serde_json::json!({})));
        let year = Grain::Calendar(TimeUnit::Year);
        assert_eq!(
            x_caption(&axis, VegaType::Temporal, year, &["0099-01-01", "0100-01-01", "0102-01-01"]),
            "X-axis for a utc scale with values from 0100 to 0102"
        );
    }

    #[test]
    fn aware_instants_caption_in_the_board_zone_and_bucket_on_its_calendar() {
        let _zone = ::bind::time_zone::zone_scope("America/New_York");
        let axis = plain(axis(serde_json::json!({})));
        let instants = x_caption(&axis, VegaType::Temporal, Grain::None, &["2024-03-10T07:30:00Z", "2024-03-10T09:30:00Z"]);
        assert!(instants.contains("3:30:00 AM") && instants.contains("5:30:00 AM"), "{instants}");
        let new_year = x_caption(&axis, VegaType::Temporal, Grain::None, &["2024-01-01T02:00:00Z", "2024-01-01T04:00:00Z"]);
        assert!(new_year.contains("31 December 2023"), "the year is the printed clock's: {new_year}");
        let month = Grain::Calendar(TimeUnit::YearMonth);
        assert_eq!(
            x_caption(&axis, VegaType::Temporal, month, &["2024-03-01T00:00:00+00:00", "2024-05-01T00:00:00+00:00"]),
            "X-axis for a utc scale with values from February 2024 to April 2024",
            "UTC midnights are New York's previous evenings"
        );
    }

    #[test]
    fn dates_without_a_grain_are_a_time_scale_and_a_gap_filled_axis_is_discrete() {
        let axis = plain(axis(serde_json::json!({})));
        assert_eq!(
            x_caption(&axis, VegaType::Temporal, Grain::None, &["2024-03-05", "2024-03-06"]),
            "X-axis for a time scale with values from Tuesday, 05 March 2024, 12:00:00 AM \
             to Wednesday, 06 March 2024, 12:00:00 AM"
        );
        assert_eq!(
            x_caption(
                &axis,
                VegaType::Ordinal,
                Grain::Calendar(TimeUnit::YearMonthDate),
                &["2025-01-20T00:00:00", "2025-01-21"]
            ),
            "X-axis for a discrete scale with 2 values: 2025-01-20, 2025-01-21"
        );
    }

    #[test]
    fn a_time_part_is_a_time_scale_under_its_own_format() {
        let axis = plain(axis(serde_json::json!({})));
        let part = Grain::Part(::bind::temporal::TimePart::MonthOfYear);
        assert_eq!(
            x_caption(&axis, VegaType::Temporal, part, &["2024-02-10", "2024-07-04"]),
            "X-axis for a time scale with values from February to July"
        );
    }
}
