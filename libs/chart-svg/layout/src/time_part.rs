//! A time-part axis's own laws (`axis_x.time_unit: monthofyear` .. `hourofday`): Vega's ticks over the part's cycle and the
//! band texts its crowding test measures. One copy, read by the layout's time axis.

use bind::context::Context;
use bind::table_dates::{strftime, Moment};
use bind::temporal::{clock_hour, NamedLabelUnit, TimePart, TimeUnit};
use bind::time_axis::Dates;
use bind::time_format::AuthoredTimeFormat;
use d3rs::calendar::{civil_from_days, days_from_civil, weekday};

use crate::time_labels::{month_abbr, part_text};
use crate::time_ladder::{min_step_ticks, zone_instants};

/// What Vega-Lite's own axis format paints at a tick of the part's scale
/// (`timeUnitSpecifier`): `%b`, `%a`, `%d`, `%j`, `%H:00`.
pub fn part_tick_text(context: &Context, part: TimePart, instant: f64) -> Result<String, String> {
    let (y, m, d) = civil_from_days(instant.floor() as i64);
    Ok(match part {
        TimePart::MonthOfYear => month_abbr(context, m)?,
        TimePart::DayOfWeek => weekday_abbr(context, weekday(y, m, d) as usize)?,
        TimePart::DayOfMonth => format!("{d:02}"),
        TimePart::DayOfYear => format!("{:03}", days_from_civil(y, m, d) - days_from_civil(y, 1, 1) + 1),
        TimePart::HourOfDay => format!("{:02}:00", clock_hour(instant)),
    })
}


/// Vega-Lite's default `tickCount` for the part's axis: none for the
/// parts whose unit it exempts, else `ceil(plot_w / 40)`.
pub fn part_default_tick_count(part: TimePart, plot_w: f64) -> Option<usize> {
    match part {
        TimePart::MonthOfYear | TimePart::DayOfWeek | TimePart::HourOfDay => None,
        TimePart::DayOfMonth | TimePart::DayOfYear => {
            Some(((plot_w / 40.0).ceil() as usize).max(1))
        }
    }
}


/// The `tickMinStep` Vega-Lite compiles for the part's unit, in days.
pub fn part_min_step_days(part: TimePart) -> Option<f64> {
    match part {
        TimePart::MonthOfYear => Some(31.0),
        TimePart::DayOfWeek => None,
        TimePart::DayOfMonth | TimePart::DayOfYear => Some(1.0),
        TimePart::HourOfDay => Some(1.0 / 24.0),
    }
}

/// The labels whose widths the crowding test measures on a time-part axis:
/// one text per band, a band being the distinct
/// text of the label vocabulary (the axis's part, an authored part, or an
/// authored calendar grain's single row); an authored format repaints each
/// band's first date.
pub fn part_band_texts(context: &Context, 
    values: &Dates,
    axis_part: TimePart,
    labels_unit: Option<NamedLabelUnit>,
    authored: Option<AuthoredTimeFormat>,
) -> Result<Vec<String>, String> {
    let vocabulary = |(y, m, d): (i32, u8, u8), hour: u32| -> Result<String, String> {
        match labels_unit {
            None | Some(NamedLabelUnit::Auto | NamedLabelUnit::Raw(None)) => Ok(part_text(context, axis_part, y, m, d, hour)),
            Some(NamedLabelUnit::Raw(Some(part))) => Ok(part_text(context, part, y, m, d, hour)),
            Some(NamedLabelUnit::Calendar(tu)) => pinned_label_text(context, (y, m, d), tu, None),
        }
    };
    let mut bands: Vec<(String, (i32, u8, u8))> = Vec::new();
    for (value, day) in values.text.iter().zip(&values.day) {
        let day = day.ok_or_else(|| format!("x value {value:?} is not an ISO date"))?;
        let date = civil_from_days(day.floor() as i64);
        let label = vocabulary(date, clock_hour(day))?;
        if !bands.iter().any(|(seen, _)| *seen == label) {
            bands.push((label, date));
        }
    }
    bands
        .into_iter()
        .map(|(label, (y, m, d))| match authored {
            Some(format) => Ok(format.text(context, y, m, d)),
            None => Ok(label),
        })
        .collect()
}

/// `labels.time_unit` as authored, which names the vocabulary a part axis's band texts are measured in.
pub fn named_label_unit(name: Option<&str>) -> Result<Option<NamedLabelUnit>, String> {
    name.map(|name| NamedLabelUnit::parse(name).ok_or_else(|| format!("axis_x.labels.time_unit {name:?} is not a label time unit"))).transpose()
}

/// [`LabelGrain`](crate::plot::time_axis::LabelGrain) as the `labels.time_unit` it was authored as.
pub fn named_label_unit_of(grain: crate::plot::time_axis::LabelGrain) -> Option<NamedLabelUnit> {
    use crate::plot::time_axis::LabelGrain;
    match grain {
        LabelGrain::Absent => None,
        LabelGrain::Auto => Some(NamedLabelUnit::Auto),
        LabelGrain::Calendar(unit) => Some(NamedLabelUnit::Calendar(unit)),
        LabelGrain::Raw(part) => Some(NamedLabelUnit::Raw(part)),
    }
}

/// One tick of a time-part axis.
pub struct PartTick {
    /// The tick's instant, in days since the epoch.
    pub at: f64,
    /// Its position as a fraction of the scale domain.
    pub frac: f64,
    pub text: String,
}

/// Vega's ticks of a time-part axis: d3's local-time ladder over the part's
/// `domain` (days, fractional for a clock), `authored` replacing Vega-Lite's
/// default `tickCount` and both capped by the unit's `tickMinStep`
/// (vega-scale `tickCount`); `format` replaces the part's own text.
pub fn time_part_ticks(context: &Context, 
    domain: (f64, f64),
    plot_w: f64,
    part: TimePart,
    authored: Option<usize>,
    format: Option<AuthoredTimeFormat>,
) -> Result<Vec<PartTick>, String> {
    let (lo, hi) = domain;
    let text = |at: f64| -> Result<String, String> {
        let (y, m, d) = civil_from_days(at.floor() as i64);
        match format {
            Some(f) => Ok(f.text(context, y, m, d)),
            None => part_tick_text(context, part, at),
        }
    };
    if lo == hi {
        return Ok(vec![PartTick { at: lo, frac: 0.5, text: text(lo)? }]);
    }
    // Vega asks d3 for ten ticks when no `tickCount` reaches the axis.
    let count = authored.or_else(|| part_default_tick_count(part, plot_w)).unwrap_or(10);
    let count = part_min_step_days(part).map_or(count, |step| count.min(min_step_ticks(hi - lo, step)));
    zone_instants(context, lo, hi, count, None)?
        .into_iter()
        .map(|at| Ok(PartTick { at, frac: (at - lo) / (hi - lo), text: text(at)? }))
        .collect()
}

/// The text one band paints in the single-row
/// vocabulary (`cadence_label_text` and the `yearmonthdate` form), what
/// is measured for a tilt the author pinned.
pub fn pinned_label_text(context: &Context, 
    (y, m, d): (i32, u8, u8),
    format_tu: TimeUnit,
    authored: Option<AuthoredTimeFormat>,
) -> Result<String, String> {
    if let Some(format) = authored {
        return Ok(format.text(context, y, m, d));
    }
    let spec = match format_tu {
        TimeUnit::Year => return Ok(format!("{y:04}")),
        TimeUnit::YearQuarter => return Ok(format!("Q{}", (m - 1) / 3 + 1)),
        TimeUnit::YearMonth => "%b",
        TimeUnit::YearWeek => "W%V",
        TimeUnit::YearMonthDate => "%-d %b",
    };
    strftime(context, Moment::midnight(y as u32, m.into(), d.into()), spec)
}

/// The board time locale's short weekday (`%a`) for a Monday-first index.
fn weekday_abbr(context: &Context, monday_first: usize) -> Result<String, String> {
    Ok(context.time_locale.short_days[(monday_first + 1) % 7].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crowding test measures one text per band of the part's vocabulary:
    /// every 15th is one band, and an authored format repaints its first date.
    #[test]
    fn a_part_axis_measures_one_text_per_band() {
    let context = &Context::default();
        let dates: Vec<String> = ["2023-01-15", "2024-02-15", "2024-03-02"].map(String::from).to_vec();
        let texts = part_band_texts(context, &Dates::read(context, &dates), TimePart::DayOfMonth, None, None).unwrap();
        assert_eq!(texts, ["15", "2"]);
        let authored = AuthoredTimeFormat::parse(context, "scatter", Some("%d.%m.%Y")).unwrap();
        assert_eq!(part_band_texts(context, &Dates::read(context, &dates), TimePart::DayOfMonth, None, authored).unwrap(), ["15.01.2023", "02.03.2024"]);
    }

    fn part_texts(ticks: &[PartTick]) -> Vec<&str> {
        ticks.iter().map(|t| t.text.as_str()).collect()
    }

    /// Vega asks d3 for ten ticks, but `tickMinStep` (a month is 31 days)
    /// caps that at `floor(span / 31) + 1`: five over Feb..Jul, so the month rung.
    #[test]
    fn a_month_part_axis_ticks_month_starts_under_its_min_step() {
        let context = &Context::default();
        let lo = days_from_civil(2012, 2, 1) as f64;
        let hi = days_from_civil(2012, 7, 1) as f64;
        let ticks = time_part_ticks(context, (lo, hi), 455.0, TimePart::MonthOfYear, None, None).unwrap();
        assert_eq!(part_texts(&ticks), ["Feb", "Mar", "Apr", "May", "Jun", "Jul"]);
        assert_eq!(ticks[0].frac, 0.0);
        assert_eq!(ticks[5].frac, 1.0);
    }

    /// An hour part spans one hour here: the one-hour min step caps the ten
    /// ticks at two, which d3 answers with the 30-minute rung.
    #[test]
    fn an_hour_part_axis_over_one_hour_ticks_the_half_hour() {
    let context = &Context::default();
        let lo = days_from_civil(2012, 1, 1) as f64 + 9.0 / 24.0;
        let ticks = time_part_ticks(context, (lo, lo + 1.0 / 24.0), 445.0, TimePart::HourOfDay, None, None).unwrap();
        assert_eq!(part_texts(&ticks), ["09:00", "09:00", "10:00"]);
    }

    /// A day part has no `tickMinStep`; its default count is Vega's ten, so a
    /// four-day span ticks every 12 hours.
    #[test]
    fn a_weekday_part_axis_ticks_every_half_day() {
        let context = &Context::default();
        let lo = days_from_civil(2012, 1, 1) as f64;
        let ticks = time_part_ticks(context, (lo, lo + 4.0), 455.0, TimePart::DayOfWeek, None, None).unwrap();
        assert_eq!(part_texts(&ticks), ["Sun", "Sun", "Mon", "Mon", "Tue", "Tue", "Wed", "Wed", "Thu"]);
    }
}
