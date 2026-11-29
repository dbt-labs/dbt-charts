//! Sub-day continuous time axes: the clock vocabulary, the clock-aligned tick ladder and the tooltip
//! header production gives a temporal x whose values carry a time of day
//! (`time_unit_detect.py`'s `default_subday_label_expr_for`, `default_subday_tick_interval`,
//! `subday_header_for`).

use super::temporal::{end_labels_fit, BareMark, BareTick};
use ::layout::time_labels::{interval_axis, LabelPeriods};
use layout::plot::time_axis::{Clock, ClockPlan, DayLabels};
use layout::time_ladder::AuthoredTickCadence;

use ::bind::temporal::TimeUnit;
use crate::common::AxisStyle;
use ::bind::plot::time::{ClockExtent, ClockHeader};
use ::bind::time_axis::TimeAxis;

/// The clock the instants of an axis are read on: an offset or a bare date is an absolute instant, a bare
/// timestamp is local time (the render pins the zone, so both read alike), and a mix has no single reader.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    Naive,
    Absolute,
    Mixed,
}

const DAY_MS: i64 = 86_400_000;

/// The distinct instants of a temporal x column, in milliseconds since the epoch.
#[derive(Clone, Debug)]
pub struct SubdaySource {
    instants: Vec<i64>,
    zone: Zone,
    timed: bool,
    /// Every timestamp carries an offset: the clock prints in the board zone.
    aware: bool,
}

impl SubdaySource {
    /// The column's own values, as the axis read them: one it did not read, or a short date form, is skipped.
    pub(crate) fn of<'a>(axis: &TimeAxis, values: impl IntoIterator<Item = &'a str>) -> Self {
        let mut instants = Vec::new();
        let (mut absolute, mut naive, mut timed, mut read) = (false, false, false, Vec::new());
        for text in values {
            let Some(instant) = axis.get(text).filter(|_| text.len() >= 10) else { continue };
            instants.push((instant.at * DAY_MS as f64).round() as i64);
            timed |= instant.timed;
            read.push(text);
            if instant.absolute {
                absolute = true;
            } else {
                naive = true;
            }
        }
        instants.sort_unstable();
        instants.dedup();
        let zone = match (absolute, naive) {
            (true, true) => Zone::Mixed,
            (_, true) => Zone::Naive,
            _ => Zone::Absolute,
        };
        Self { instants, zone, timed, aware: ::bind::time_zone::all_aware(read) }
    }

    /// Whether the column's instants print their clock in the board zone.
    pub fn aware(&self) -> bool {
        self.aware
    }

    /// `subday_header_for`: the tooltip header of timed rows within two days, `None` without a time of day among
    /// them or past two days.
    pub fn header(&self, clock: Option<i64>) -> Result<Option<ClockHeader>, String> {
        let Some(extent) = self.extent(None) else { return Ok(None) };
        let seconds = self.instants.iter().any(|ms| ms.rem_euclid(MINUTE) / 1000 != 0);
        ClockHeader::of(extent.first, extent.last, seconds, self.aware, clock == Some(24))
    }

    /// `_subday_instants`: the sorted distinct instants the axis spans, and whether they read as absolute ones.
    /// `domain` is an authored scale domain, which decides the extent once set. `None` without a time of day, with
    /// a mix of clocks, or with fewer than two instants.
    fn extent(&self, domain: Option<[&str; 2]>) -> Option<ClockExtent> {
        if !self.timed {
            return None;
        }
        let (instants, zone) = match domain {
            None => (self.instants.clone(), self.zone),
            Some(pair) => {
                let mut bounds = TimeAxis::new(::bind::time_axis::Grain::default(), std::collections::HashMap::new());
                for text in pair {
                    bounds.add(text).ok()?;
                }
                let bound = Self::of(&bounds, pair);
                let zone = match (self.zone, bound.zone) {
                    (a, b) if a == b => a,
                    _ => Zone::Mixed,
                };
                (bound.instants, zone)
            }
        };
        if zone == Zone::Mixed || instants.len() < 2 {
            return None;
        }
        Some(ClockExtent { first: instants[0], last: *instants.last().expect("two instants"), absolute: zone == Zone::Absolute })
    }
}

const TOOLTIP_SPAN_MS: i64 = 2 * DAY_MS;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;

/// A line's bare axis `ticks` over `domain` (days) with the labels that name more than a tick: a day label per
/// midnight-bounded day, centered at noon between midnight ticks, and otherwise the data's first and last
/// instants labeled where [`end_labels_fit`] past the outermost tick.
pub fn with_points(
    plan: &ClockPlan,
    ticks: Vec<BareTick>,
    domain: (f64, f64),
    plot_w: f64,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<Vec<BareTick>, String> {
    let (lo, hi) = domain;
    let day_labels = plan.day_labels();
    let day_ticks = ticks.len() >= 2 && ticks.windows(2).all(|pair| pair[1].day - pair[0].day >= 0.5);
    if day_labels == DayLabels::Authored || day_labels == DayLabels::OnDayTicks && day_ticks {
        let Some(days) = interval_axis(domain, &|day| day, None, LabelPeriods::unthinned(TimeUnit::YearMonthDate, TimeUnit::YearMonthDate), plot_w, 1, measure)?
        else {
            return Ok(ticks);
        };
        if days.crowded(domain, plot_w, measure)? {
            return Ok(ticks);
        }
        let at = |day: f64, text: String, row2: String, mark| BareTick {
            day,
            frac: (day - lo) / (hi - lo),
            text,
            row2: (!row2.is_empty()).then_some(row2),
            mark,
        };
        let boundaries = days.tick_days.iter().map(|&day| at(day, String::new(), String::new(), BareMark::TickOnly));
        let labels = days.labels.into_iter().zip(&days.label_spans).map(|(tl, &(from, to))| {
            at((from + to) / 2.0, tl.row1, tl.row2, BareMark::LabelOnly)
        });
        return Ok(boundaries.chain(labels).collect());
    }
    let n = ticks.len();
    if n < 2 || (hi - lo) <= 0.0 {
        return Ok(ticks);
    }
    let mut width = |t: &BareTick| -> Result<f64, String> {
        Ok(measure(&t.text)?.max(match &t.row2 {
            Some(row) if !row.is_empty() => measure(row)?,
            _ => 0.0,
        }))
    };
    let point = |at: f64, with_date: bool, frac: f64| -> Result<Option<BareTick>, String> {
        let label = plan.point_label(at, with_date).map_err(|d| d.to_string())?;
        Ok(label.map(|(text, row2)| BareTick { day: at, frac, text, row2, mark: BareMark::LabelOnly }))
    };
    let (Some(first), Some(last)) = (point(lo, true, 0.0)?, point(hi, false, 1.0)?) else { return Ok(ticks) };
    let fracs: Vec<f64> = ticks.iter().map(|t| t.frac).collect();
    let (keep_first, keep_last) = end_labels_fit(
        plot_w,
        &fracs,
        (width(&first)?, width(&last)?),
        [Some((ticks[0].frac, width(&ticks[0])?)), Some((ticks[n - 1].frac, width(&ticks[n - 1])?))],
    );
    let mut out = Vec::with_capacity(n + 2);
    if keep_first {
        out.push(first);
    }
    out.extend(ticks);
    if keep_last {
        out.push(last);
    }
    Ok(out)
}

/// The authored `scale.continuous.domain` endpoints as text: `None` when absent, `Some(None)` when an endpoint is
/// not text (production reads no instants off a number).
pub fn authored_domain(ax_x: &AxisStyle) -> Option<Option<[String; 2]>> {
    let pair = ax_x.scale.get("continuous").and_then(|c| c.get("domain")).and_then(serde_json::Value::as_array)?;
    Some(match &pair[..] {
        [serde_json::Value::String(lo), serde_json::Value::String(hi)] => Some([lo.clone(), hi.clone()]),
        _ => None,
    })
}

/// The sub-day treatment of the x axis `ax_x` over `source`, `available` wide of a chart `outer` wide: `None` where
/// production keeps Vega's own ticks and labels (an authored format or expression, an authored domain that names no
/// instants, no time of day among the values, or an authored interval).
pub fn plan_for(
    source: &SubdaySource,
    ax_x: &AxisStyle,
    cadence: Option<AuthoredTickCadence>,
    authored_format: bool,
    available: f64,
    outer: f64,
) -> Result<Option<ClockPlan>, String> {
    if authored_format || ax_x.labels.expr.is_some() {
        return Ok(None);
    }
    let domain = authored_domain(ax_x);
    if matches!(domain, Some(None)) {
        return Ok(None);
    }
    let domain = domain.flatten();
    let Some(extent) = source.extent(domain.as_ref().map(|[lo, hi]| [lo.as_str(), hi.as_str()])) else {
        return Ok(None);
    };
    let words = ::bind::time_locale::clock_words()?;
    let clock = Clock {
        hours24: ax_x.labels.clock == Some(24),
        outer_width: outer,
        available_width: available,
        day_labels: match ax_x.labels.time_unit.as_deref() {
            Some("yearmonthdate") => DayLabels::Authored,
            None | Some("auto") if crate::families::temporal::interval_labels_allowed(&ax_x.labels, cadence.is_some(), authored_format) => {
                DayLabels::OnDayTicks
            }
            _ => DayLabels::Off,
        },
        words: &words,
        points: true,
        edge_points: domain.is_none(),
        authored_values: ax_x.labels.values.is_some(),
    };
    ClockPlan::of(&extent, &clock, cadence, source.aware).map_err(|d| d.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::bind::time_axis::testing::day;
    use d3rs::calendar::civil_from_days;

    fn setup(outer_width: f64) -> Clock<'static> {
        static WORDS: std::sync::LazyLock<[String; 2]> = std::sync::LazyLock::new(|| ::bind::time_locale::clock_words().unwrap());
        Clock {
            hours24: false,
            outer_width,
            available_width: outer_width,
            day_labels: DayLabels::Off,
            words: &WORDS,
            points: true,
            edge_points: true,
            authored_values: false,
        }
    }

    fn plan_of(source: &SubdaySource, clock: &Clock, cadence: Option<AuthoredTickCadence>) -> Option<ClockPlan> {
        ClockPlan::of(&source.extent(None)?, clock, cadence, source.aware).unwrap()
    }

    fn source_of(values: &[&str]) -> SubdaySource {
        let mut axis = TimeAxis::new(::bind::time_axis::Grain::default(), std::collections::HashMap::new());
        for text in values {
            let _ = axis.add(text);
        }
        SubdaySource::of(&axis, values.iter().copied())
    }

    /// A timestamp per hour of `day`.
    fn day_hours(day: &str, count: usize) -> Vec<String> {
        (0..count).map(|h| format!("{day}T{h:02}:00:00")).collect()
    }

    fn plan_over_days(values: &[String], width: f64) -> (ClockPlan, f64, f64) {
        plan_over_with(values, &Clock { day_labels: DayLabels::Authored, ..setup(width) })
    }

    fn plan_over(values: &[String], width: f64) -> (ClockPlan, f64, f64) {
        plan_over_with(values, &setup(width))
    }

    fn plan_over_with(values: &[String], clock: &Clock) -> (ClockPlan, f64, f64) {
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        let source = source_of(&refs);
        let (lo, hi) = (day(&values[0]), day(values.last().unwrap()));
        (plan_of(&source, clock, None).expect("a sub-day plan"), lo, hi)
    }

    #[test]
    fn a_day_of_hours_ticks_every_six_and_reads_the_clock_words() {
        let _locale = ::bind::time_locale::en_us_scope();
        let (plan, lo, hi) = plan_over(&day_hours("2024-03-05", 24), 600.0);
        let ticks = plan.ticks(lo, hi).expect("the clock ladder fits").unwrap();
        let texts: Vec<String> = ticks.iter().enumerate().map(|(i, &at)| plan.label(at, i).unwrap().unwrap().0).collect();
        assert_eq!(texts, ["Midnight", "6am", "Noon", "6pm"]);
        assert!(!plan.stacked(), "one midnight draws no date row");
    }

    #[test]
    fn crossing_midnights_stacks_the_date_under_each_midnight() {
        let _locale = ::bind::time_locale::en_us_scope();
        let values: Vec<String> = day_hours("2024-03-05", 24).into_iter().chain(day_hours("2024-03-06", 24)).collect();
        let (plan, lo, hi) = plan_over(&values, 600.0);
        assert!(plan.stacked());
        let at = |h: f64| plan.label(lo + h / 24.0, 1).unwrap().unwrap();
        assert_eq!(at(0.0), ("Midnight".to_string(), Some("Mar 5".to_string())));
        assert_eq!(at(12.0), ("Noon".to_string(), Some(String::new())));
        assert!(hi > lo);
    }

    #[test]
    fn an_aware_span_stacks_its_date_row_on_the_board_zones_midnights() {
        // 2024-03-09 20:00 to 03-11 04:00 in Los Angeles: two local midnights, one UTC midnight.
        let values = ["2024-03-10T04:00:00Z", "2024-03-10T20:00:00Z", "2024-03-11T11:00:00Z"];
        let source = source_of(&values);
        assert!(!plan_of(&source, &setup(600.0), None).expect("a plan").stacked());
        let _la = ::bind::time_zone::zone_scope("America/Los_Angeles");
        assert!(plan_of(&source, &setup(600.0), None).expect("a plan").stacked());
    }

    #[test]
    fn a_narrow_card_reads_numerals_and_the_24_hour_clock_its_own() {
        let _locale = ::bind::time_locale::en_us_scope();
        let values = day_hours("2024-03-05", 24);
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        let source = source_of(&refs);
        let narrow = plan_of(&source, &setup(340.0), None).expect("a plan");
        assert_eq!(narrow.label(day(&values[0]), 0).unwrap().unwrap().0, "12am");
        let plan = plan_of(&source, &Clock { hours24: true, ..setup(600.0) }, None).expect("a plan");
        assert_eq!(plan.label(day(&values[6]) + 0.5 / 24.0, 1).unwrap().unwrap().0, "06:30");
    }

    #[test]
    fn a_span_of_days_keeps_vega_s_own_labels_and_an_offset_its_own_ticks() {
        let _locale = ::bind::time_locale::en_us_scope();
        let wide: Vec<String> = (0..400).map(|d| format!("{}T12:00:00", civil_text(day("2024-01-01") + d as f64))).collect();
        let refs: Vec<&str> = wide.iter().map(String::as_str).collect();
        let plan = plan_of(&source_of(&refs), &setup(600.0), None).expect("a plan");
        assert!(plan.label(day(&wide[3]), 0).unwrap().is_none(), "a year or more spans no vocabulary");
        let utc: Vec<String> = day_hours("2024-03-05", 24).into_iter().map(|t| format!("{t}Z")).collect();
        let refs: Vec<&str> = utc.iter().map(String::as_str).collect();
        let plan = plan_of(&source_of(&refs), &setup(600.0), None).expect("a plan");
        assert!(plan.ticks(0.0, 1.0).is_none(), "an absolute instant keeps Vega's ticks");
        assert!(plan.label(day(&utc[6]), 0).unwrap().is_some());
    }

    fn civil_text(day: f64) -> String {
        let (y, m, d) = civil_from_days(day as i64);
        format!("{y:04}-{m:02}-{d:02}")
    }

    #[test]
    fn untimed_dates_have_no_clock_to_read() {
        let days: Vec<&str> = vec!["2024-03-05", "2024-03-06"];
        let source = source_of(&days);
        assert!(plan_of(&source, &setup(600.0), None).is_none());
    }
    fn marks(ticks: &[BareTick]) -> Vec<(BareMark, &str)> {
        ticks.iter().map(|t| (t.mark, t.text.as_str())).collect()
    }

    #[test]
    fn day_labels_over_hourly_data_sit_at_noon_between_midnight_ticks() {
        let _locale = ::bind::time_locale::en_us_scope();
        let values: Vec<String> = (5..8).flat_map(|d| day_hours(&format!("2024-03-0{d}"), 24)).collect();
        let (plan, lo, hi) = plan_over_days(&values, 600.0);
        let ticks = super::super::temporal::bare_temporal_ticks((lo, hi), 600.0, None, None, Some(&plan), false).unwrap();
        let ticks = with_points(&plan, ticks, (lo, hi), 600.0, &mut |t| Ok(t.chars().count() as f64 * 6.0)).unwrap();
        let boundaries: Vec<f64> = ticks.iter().filter(|t| t.mark == BareMark::TickOnly).map(|t| t.day).collect();
        assert_eq!(boundaries, [lo, lo + 1.0, lo + 2.0]);
        let labels: Vec<(f64, &str)> = ticks.iter().filter(|t| t.mark == BareMark::LabelOnly).map(|t| (t.day - lo, t.text.as_str())).collect();
        let clipped_mid = (2.0 + (hi - lo)) / 2.0;
        assert_eq!(labels.iter().map(|l| l.1).collect::<Vec<_>>(), ["5", "6", "7"]);
        assert_eq!(labels[..2], [(0.5, "5"), (1.5, "6")]);
        assert!((labels[2].0 - clipped_mid).abs() < 1e-9, "the last day is centered on its visible slice");
    }

    /// Forty days of hours leave each day too narrow to name: the day labels give way to the clock axis rather than
    /// drawing a midnight gridline under every other label.
    #[test]
    fn day_labels_too_crowded_to_name_every_day_keep_the_clock_axis() {
        let _locale = ::bind::time_locale::en_us_scope();
        let first = ::bind::time_axis::testing::day("2024-03-01");
        let values: Vec<String> = (0..40).flat_map(|d| day_hours(&civil_text(first + d as f64), 24)).collect();
        let (plan, lo, hi) = plan_over_days(&values, 600.0);
        let ticks = super::super::temporal::bare_temporal_ticks((lo, hi), 600.0, None, None, Some(&plan), false).unwrap();
        let ticks = with_points(&plan, ticks, (lo, hi), 600.0, &mut |t| Ok(t.chars().count() as f64 * 6.0)).unwrap();
        assert!(ticks.iter().all(|t| t.mark != BareMark::TickOnly), "{:?}", marks(&ticks));
    }

    /// Noon day labels replace the authored ticks and hide under `labels.values`, so either override keeps the clock axis.
    #[test]
    fn authored_ticks_or_label_values_keep_the_clock_axis_over_day_labels() {
        let values = day_hours("2024-03-05", 24);
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        let source = source_of(&refs);
        let plan = |cadence, authored_values| plan_of(&source, &Clock { day_labels: DayLabels::Authored, authored_values, ..setup(600.0) }, cadence).expect("a plan");
        assert_eq!(plan(None, false).day_labels(), DayLabels::Authored);
        assert_eq!(plan(Some(AuthoredTickCadence::Count(4)), false).day_labels(), DayLabels::Off);
        assert_eq!(plan(None, true).day_labels(), DayLabels::Off);
    }

    /// Five-minute data from `from` with 6-hour ticks.
    fn five_minute_day(from: &str, width: f64) -> Vec<(BareMark, String)> {
        let _locale = ::bind::time_locale::en_us_scope();
        let values: Vec<String> = (0..).map(|k| 5 * k).take_while(|m| *m < 24 * 60).map(|m| format!("2024-03-05T{:02}:{:02}:00", m / 60, m % 60)).filter(|v| v.as_str() >= from).collect();
        let (plan, lo, hi) = plan_over(&values, width);
        let ticks = super::super::temporal::bare_temporal_ticks((lo, hi), width, None, None, Some(&plan), false).unwrap();
        let ticks = with_points(&plan, ticks, (lo, hi), width, &mut |t| Ok(t.chars().count() as f64 * 6.0)).unwrap();
        ticks.into_iter().map(|t| (t.mark, t.text)).collect()
    }

    #[test]
    fn the_first_and_last_instants_are_labeled_with_room_beside_their_neighbor() {
        let labels = five_minute_day("2024-03-05T00:35:00", 600.0);
        assert_eq!(labels.first(), Some(&(BareMark::LabelOnly, "12:35am".to_string())));
        assert_eq!(labels.last(), Some(&(BareMark::LabelOnly, "11:55pm".to_string())));
        assert_eq!(labels.iter().filter(|(mark, _)| *mark == BareMark::Both).count(), 3);
    }

    #[test]
    fn an_end_instant_crowding_its_neighbor_stays_unlabeled() {
        let labels = five_minute_day("2024-03-05T04:35:00", 600.0);
        assert_ne!(labels.first().map(|l| l.0), Some(BareMark::LabelOnly));
    }

}
