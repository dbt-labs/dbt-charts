//! The one temporal x axis of a chart, built in bind and read by every family that has a time x.
//!
//! Each distinct x value is parsed here once, by the only date parser in the engine (`d3rs::calendar`), into its UTC
//! instant (an offset applied, millisecond precision) and the bucket of its grain. The raw text stays
//! the key rows, links and tooltips join on. The axis sorts a domain by instant, so no family orders
//! or compares dates as text. A value that parses as no date is [`Unreadable`], which every family
//! raises as `ERR-X-VALUE-NOT-A-DATE`. The per-chart `TimeAxis` is shared with

use std::collections::HashMap;

use diagnostic::Diagnostic;
use crate::context::Context;
use crate::temporal::{extent_of, floor_day, floor_to_bucket_start, instant_iso, next_bucket, TimePart, TimeUnit};
use d3rs::calendar::{civil_from_days, days_from_civil, parse_date_part, read_clock};
pub use d3rs::calendar::{clock_fields, date_text_day};

/// A date cell's calendar date on the board's wall clock, `(year, month, day)`: a timestamp carrying `Z` or an
/// offset is an instant, read in the board zone (`crate::time_zone`); a bare date or a naive timestamp is already
/// a wall-clock reading. Accepts `"YYYY-MM-DD"`, `"YYYY-MM"` (day 1), `"YYYY"` (January 1) and a datetime
/// `"YYYY-MM-DD[T ]…"`. `None` for any other shape, a
/// day the month does not have, and an instant whose clock does not parse or that lies outside the years the
/// zone converts.
pub fn parse_iso_date(zone: &jiff::tz::TimeZone, s: &str) -> Option<(i32, u8, u8)> {
    let b = s.as_bytes();
    if b.len() > 10 && (b[10] == b'T' || b[10] == b' ') {
        if !crate::time_zone::is_aware(s) {
            return parse_date_part(&s[..10]);
        }
        let wall = crate::time_zone::wall_day(zone, date_text_day(s)?).ok()?;
        return Some(civil_from_days(wall.floor() as i64));
    }
    parse_date_part(s)
}

/// An x value the axis cannot place.
#[derive(Debug, Clone, PartialEq)]
pub enum Unreadable {
    /// The text parses as no date or timestamp.
    NotADate(String),
    /// A timestamp whose UTC instant leaves years 0001 to 9999, the span the engine's dates print in.
    OutsideYears(String),
}

impl Unreadable {
    /// `ERR-X-VALUE-NOT-A-DATE` for a value that is no date; the years refusal for one the axis cannot print.
    pub fn diagnostic(&self, chart_id: &str, x_field: &str, family: &str) -> Diagnostic {
        match self {
            Self::NotADate(value) => Diagnostic::new(
                &diagnostic::codes::ERR_X_VALUE_NOT_A_DATE,
                [
                    ("chart_id", serde_json::json!(chart_id)),
                    ("value", serde_json::json!(value)),
                    ("x_field", serde_json::json!(x_field)),
                ],
            ),
            // The engine's draw raises on the instant, which is that chart's error card.
            Self::OutsideYears(_) => Diagnostic::from(format!(
                "{family}: a timestamp whose UTC instant falls outside years 0001 to 9999 on a time x axis is not supported"
            ))
            .with_sink_param("raised", serde_json::json!(true)),
        }
    }
}

/// A temporal x value, parsed once. Every date computation reads these fields, never the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Instant {
    /// The UTC instant in days (offset applied, millisecond precision): the ordering tiebreak and the last x.
    pub at: f64,
    /// Where a vertex sits: the grain's floor of the instant's UTC day, the part's cycle position, else `at`.
    pub pos: f64,
    /// The exclusive end of the bucket holding the instant: its grain's next bucket, or the part's span.
    pub end: Option<f64>,
    /// Vega's `timeunit` yields NaN for a year below 100 over a calendar grain.
    pub nan: bool,
    /// The text names an absolute instant: a bare date, or a timestamp carrying `Z` or an offset.
    pub absolute: bool,
    /// The text's wall clock has a nonzero hour, minute or second, whatever its offset.
    pub timed: bool,
    /// The calendar date on the board's wall clock ([`parse_iso_date`]'s reading): an aware instant's in the board
    /// zone, a naive value's as written. The grain detection, the bucket rekey and the date texts of a key read it.
    pub date: (i32, u8, u8),
    /// The text of the instant: a date as written, a timestamp as its UTC `YYYY-MM-DDTHH:MM:SS[.mmm]`.
    pub iso: String,
    /// The text of where the instant sits: the grain's bucket start as a date, a part axis's cycle instant, else `iso`.
    pub key: String,
}

/// The axis's grain: the calendar bucket or time part its values floor to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Grain {
    pub unit: Option<TimeUnit>,
    pub part: Option<TimePart>,
    /// A band x: the grain buckets it but Vega's NaN year rule does not apply.
    pub band: bool,
}

impl Instant {
    /// The instant is its bucket's own start: a calendar date on the bucket's key, with no clock time.
    pub fn starts_its_bucket(&self) -> bool {
        !self.timed && format!("{:04}-{:02}-{:02}", self.date.0, self.date.1, self.date.2) == self.key
    }

    fn read(context: &Context, text: &str, grain: Grain) -> Result<Self, Unreadable> {
        let (at, timed, written) = read_clock(text).ok_or_else(|| Unreadable::NotADate(text.to_string()))?;
        let absolute = text.len() <= 10 || crate::time_zone::is_aware(text);
        let (wall, timed, date) = if crate::time_zone::is_aware(text) {
            let wall = crate::time_zone::wall_day(&context.zone, at).map_err(|_| Unreadable::OutsideYears(text.to_string()))?;
            (wall, ((wall * 86_400_000.0).round() as i64).rem_euclid(86_400_000) >= 1000, civil_from_days(wall.floor() as i64))
        } else {
            (at, timed, written)
        };
        let floor = grain.unit.map(|tu| floor_day(context.week_start, wall.floor() as i64, tu));
        let pos = match (floor, grain.part) {
            (Some(day), _) => day as f64,
            (None, Some(part)) => part.instant(wall),
            (None, None) => at,
        };
        let nan = !grain.band && floor.is_some_and(|day| civil_from_days(day).0 < 100);
        let end = match (grain.unit, grain.part) {
            (Some(tu), _) => Some(day_after(pos, tu)),
            (None, Some(TimePart::HourOfDay)) => Some(pos + 1.0 / 24.0),
            (None, Some(TimePart::MonthOfYear)) => Some(day_after(pos, TimeUnit::YearMonth)),
            (None, Some(_)) => Some(pos + 1.0),
            (None, None) => None,
        };
        let iso = canonical_text(text, at)?;
        let key = match (grain.unit, grain.part) {
            (Some(_), _) => instant_iso_day(pos),
            (None, Some(_)) => instant_iso(pos),
            (None, None) => iso.clone(),
        };
        Ok(Self { at, pos, end, nan, absolute, timed, date, iso, key })
    }
}

/// The first day of the bucket after the one `start` opens.
fn day_after(start: f64, tu: TimeUnit) -> f64 {
    let (y, m, d) = next_bucket(civil_from_days(start as i64), tu);
    days_from_civil(y, m, d) as f64
}

/// `text` as the axis keys its instant: a date as it was written, a timestamp as its UTC clock.
fn canonical_text(text: &str, at: f64) -> Result<String, Unreadable> {
    if text.len() <= 10 {
        return Ok(text.to_string());
    }
    let (y, ..) = civil_from_days(at.floor() as i64);
    if !(1..=9999).contains(&y) {
        return Err(Unreadable::OutsideYears(text.to_string()));
    }
    Ok(timestamp_text(at))
}

fn instant_iso_day(day: f64) -> String {
    let (y, m, d) = civil_from_days(day.floor() as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `YYYY-MM-DDTHH:MM:SS[.mmm]` of a UTC instant.
fn timestamp_text(at: f64) -> String {
    let millis = (at * 86_400_000.0).round() as i64;
    let (day, ms) = (millis.div_euclid(86_400_000), millis.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(day);
    let fraction = if ms % 1000 == 0 { String::new() } else { format!(".{:03}", ms % 1000) };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{fraction}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60)
}

/// The distinct x values of a chart, each read once. Keyed by the raw text, which is what rows, links
/// and tooltips carry; sorted by instant on demand.
#[derive(Clone, Debug)]
pub struct TimeAxis {
    /// The zone its aware instants read in and the day its weeks start on.
    context: Context,
    grain: Grain,
    /// A labeled bucket or year the x-type law rewrote to its ISO start; the raw label stays the key.
    rewritten: HashMap<String, String>,
    instants: HashMap<String, Instant>,
    /// The date of a key the axis cannot place whose date part reads (`2024-01-01 00:00:00 UTC`): no instant, but
    /// [`parse_iso_date`] names its date, which a category's date texts read.
    dates_only: HashMap<String, (i32, u8, u8)>,
}

impl TimeAxis {
    pub fn new(context: Context, grain: Grain, rewritten: HashMap<String, String>) -> Self {
        Self { context, grain, rewritten, instants: HashMap::new(), dates_only: HashMap::new() }
    }

    pub fn grain(&self) -> Grain {
        self.grain
    }

    /// More labeled buckets and years the law rewrote, those of a layer's own x column.
    pub fn rewrite(&mut self, labels: impl IntoIterator<Item = (String, String)>) {
        self.rewritten.extend(labels);
    }

    /// Reads `key` unless it is held already.
    pub fn add(&mut self, key: &str) -> Result<(), Unreadable> {
        if self.instants.contains_key(key) {
            return Ok(());
        }
        let text = self.rewritten.get(key).map_or(key, String::as_str);
        let instant = Instant::read(&self.context, text, self.grain).map_err(|e| {
            if let Some(date) = parse_iso_date(&self.context.zone, text) {
                self.dates_only.insert(key.to_string(), date);
            }
            match e {
                Unreadable::NotADate(_) => Unreadable::NotADate(key.to_string()),
                other => other,
            }
        })?;
        self.instants.insert(key.to_string(), instant);
        Ok(())
    }

    /// The instant of a key `add` read.
    pub fn get(&self, key: &str) -> Option<&Instant> {
        self.instants.get(key)
    }

    /// The calendar date a text leads with, read by the axis's own parser; `None` for text that leads with none.
    pub fn leading_date(zone: &jiff::tz::TimeZone, text: &str) -> Option<(i32, u8, u8)> {
        parse_iso_date(zone, text)
    }

    /// The UTC instant of a key read already; `None` for one the axis could not read.
    pub fn at(&self, key: &str) -> Option<f64> {
        self.get(key).map(|instant| instant.at)
    }

    /// The date of a key read already ([`Instant::date`]), or of one whose date part reads though its clock does not.
    pub fn date(&self, key: &str) -> Option<(i32, u8, u8)> {
        self.get(key).map(|instant| instant.date).or_else(|| self.dates_only.get(key).copied())
    }

    /// An axis of no grain over `texts`, for a domain no chart axis holds: a text that names no date stays unread.
    pub fn over(context: Context, texts: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut axis = Self::new(context, Grain::default(), HashMap::new());
        for text in texts {
            axis.add(text.as_ref()).ok();
        }
        axis
    }

    /// Reads `key` and returns its instant.
    pub fn read(&mut self, key: &str) -> Result<&Instant, Unreadable> {
        self.add(key)?;
        Ok(&self.instants[key])
    }

    /// The start of the bucket of `tu` holding the UTC day of `key`, as a date.
    pub fn floor(&mut self, key: &str, tu: TimeUnit) -> Result<String, Unreadable> {
        let week_start = self.context.week_start;
        let day = floor_day(week_start, self.read(key)?.at.floor() as i64, tu);
        Ok(instant_iso_day(day as f64))
    }

    /// The UTC day of a key read already.
    pub fn day(&self, key: &str) -> f64 {
        self.instants[key].at
    }

    /// The day the bucket holding a key read already starts: its floor to the grain, else its instant.
    pub fn day_of_bucket(&self, key: &str) -> f64 {
        self.instants[key].pos
    }

    /// [`civil`](Self::civil) for a key read already.
    pub fn civil_of(&self, key: &str) -> (i32, u8, u8) {
        civil_from_days(self.instants[key].at.floor() as i64)
    }

    /// The civil date of the UTC day `key` falls on.
    pub fn civil(&mut self, key: &str) -> Result<(i32, u8, u8), Unreadable> {
        Ok(civil_from_days(self.read(key)?.at.floor() as i64))
    }

    /// The start of the bucket after the one `start` opens, as a date: the end a bar spans.
    pub fn bucket_end(&mut self, start: &str, tu: TimeUnit) -> Result<String, Unreadable> {
        let (y, m, d) = next_bucket(self.civil(start)?, tu);
        Ok(format!("{y:04}-{m:02}-{d:02}"))
    }

    /// The instant an hour after `key`, a folded hour-of-day bar's end.
    pub fn hour_end(&mut self, key: &str) -> Result<String, Unreadable> {
        let at = self.read(key)?.at + 1.0 / 24.0;
        let (y, m, d) = civil_from_days(at.floor() as i64);
        Ok(format!("{y:04}-{m:02}-{d:02}T{:02}:00:00", ((at - at.floor()) * 24.0).round() as i64))
    }

    /// By instant alone, whatever the grain or cycle a vertex sits on: the order of the dates themselves. Spellings of
    /// one instant keep the order their text sorts in, so rows in any order seat the same. Every key is read already.
    pub fn sort_by_instant(&self, domain: &mut [String]) {
        domain.sort_by(|a, b| self.instants[a].at.total_cmp(&self.instants[b].at).then_with(|| a.cmp(b)));
    }

    /// Left to right: by vertex position, then by instant. Every key is read already.
    pub fn sort(&self, domain: &mut [String]) {
        domain.sort_by(|a, b| {
            let (a, b) = (&self.instants[a], &self.instants[b]);
            a.pos.total_cmp(&b.pos).then(a.at.total_cmp(&b.at))
        });
    }

    pub fn dates(&self, keys: &[String]) -> Dates {
        Dates {
            text: keys.to_vec(),
            day: keys.iter().map(|key| self.at(key)).collect(),
            date: keys.iter().map(|key| self.date(key)).collect(),
        }
    }

    /// The instants of `domain`, index-aligned with it; `None` when a key was never read.
    pub fn columns(&self, domain: &[String]) -> Option<TimeColumns> {
        let grain = self.grain;
        let entries = domain.iter().map(|key| self.instants.get(key)).collect::<Option<Vec<_>>>()?;
        Some(TimeColumns {
            part: grain.part.is_some(),
            at: entries.iter().map(|i| i.at).collect(),
            pos: entries.iter().map(|i| i.pos).collect(),
            nan: entries.iter().map(|i| i.nan).collect(),
            end: entries.iter().map(|i| i.end).collect(),
            iso: entries.iter().map(|i| if grain.part.is_some() { i.key.clone() } else { i.iso.clone() }).collect(),
        })
    }
}

/// The instants of an x domain, index-aligned with it.
#[derive(Clone)]
pub struct TimeColumns {
    /// `iso` names each value's cycle instant (`pos`) rather than its instant (`at`).
    part: bool,
    pub at: Vec<f64>,
    pub pos: Vec<f64>,
    pub nan: Vec<bool>,
    pub end: Vec<Option<f64>>,
    pub iso: Vec<String>,
}

impl TimeColumns {
    /// The scale's extent over the rows that have a position; `None` for under two or a zero span.
    pub fn extent(&self) -> Option<(f64, f64)> {
        let finite: Vec<f64> = self.pos.iter().zip(&self.nan).filter(|&(_, &nan)| !nan).map(|(&pos, _)| pos).collect();
        extent_of(&finite)
    }

    /// The domain with one more instant at its end (the end of the last bucket a bar occupies).
    pub fn extended(&self, end_day: f64, end_iso: String) -> Self {
        let mut out = self.clone();
        out.at.push(end_day);
        out.pos.push(end_day);
        out.nan.push(false);
        out.end.push(None);
        out.iso.push(end_iso);
        out
    }

    /// The domain's texts with the instant each names.
    pub fn dates(&self) -> Dates {
        let days = if self.part { &self.pos } else { &self.at };
        let mut dates = Dates::default();
        for (text, &day) in self.iso.iter().zip(days) {
            dates.push(text.clone(), Some(day));
        }
        dates
    }
}

/// Entries a numeric point scale gains for annotations past its ends: stepping
/// from each end by the data's median gap, then the anchor itself, so spacing
/// stays proportional. Ascending, unique, as the text a domain entry carries.
/// Numbers inside the span interpolate and add none; more than `MAX_STEPS` in
/// one direction is an error.
pub fn x_numbers_outside(domain: &[String], anchors: impl IntoIterator<Item = f64>) -> Result<Vec<String>, String> {
    const MAX_STEPS: usize = 500;
    let mut numbers: Vec<f64> = domain.iter().filter_map(|v| v.parse().ok()).collect();
    numbers.sort_by(f64::total_cmp);
    numbers.dedup();
    let (Some(&lo), Some(&hi)) = (numbers.first(), numbers.last()) else { return Ok(Vec::new()) };
    let mut gaps: Vec<f64> = numbers.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let step = gaps.get(gaps.len() / 2).copied();
    let anchors: Vec<f64> = anchors.into_iter().collect();
    let reach = |edge: f64, far: f64, sign: f64| -> Result<Vec<f64>, String> {
        let Some(step) = step else { return Ok(vec![far]) };
        let count = ((far - edge).abs() / step).ceil() as usize;
        if count > MAX_STEPS {
            return Err(format!("an annotation at x {far} is {count} steps past the data; at most {MAX_STEPS}"));
        }
        let at = |k: usize| ((edge + sign * step * k as f64) * 1e9).round() / 1e9;
        Ok((1..count).map(at).chain([far]).collect())
    };
    let mut out = Vec::new();
    if let Some(far) = anchors.iter().copied().filter(|&n| n < lo).reduce(f64::min) {
        out.extend(reach(lo, far, -1.0)?);
    }
    if let Some(far) = anchors.iter().copied().filter(|&n| n > hi).reduce(f64::max) {
        out.extend(reach(hi, far, 1.0)?);
    }
    out.sort_by(f64::total_cmp);
    Ok(out.into_iter().map(number_text).collect())
}

/// `temporal_range_domain`: the days a proven date range (`range`, ISO dates; `execute/date_range_axis.py::proven_range`) pins a
/// time axis to. A bucketed axis runs from where Vega-Lite draws the bucket holding the range's start to the end of the one holding
/// its end (a week mark sits on the Sunday on or before its bucket); an unbucketed one over the range's whole days. `None` when a
/// data date (`dates`) would fall outside it, which leaves the axis as the data made it rather than clipping a mark.
pub fn range_domain(axis: &mut TimeAxis, range: [&str; 2], grain: Option<TimeUnit>, dates: &[&str], fiscal: u8) -> Result<Option<(i64, i64)>, Unreadable> {
    let (start, end) = (axis.read(range[0])?.at.floor() as i64, axis.read(range[1])?.at.floor() as i64);
    let instants = dates.iter().map(|d| axis.read(d).map(|instant| instant.at)).collect::<Result<Vec<_>, _>>()?;
    let Some(anchor) = instants.iter().copied().reduce(f64::min).map(f64::floor) else { return Ok(None) };
    let (lower, upper, marks) = match grain {
        Some(tu) => {
            let enclosing = |day: i64| match tu {
                TimeUnit::YearWeek => anchor as i64 + 7 * (day - anchor as i64).div_euclid(7),
                _ => {
                    let (y, m, d) = civil_from_days(day);
                    let (fy, fm, fd) = floor_to_bucket_start((y, m, d), tu, fiscal);
                    days_from_civil(fy, fm, fd)
                }
            };
            let position = |day: i64| if tu == TimeUnit::YearWeek { day - (day + 4).rem_euclid(7) } else { day };
            let (lower, upper) = (position(enclosing(start)), position(enclosing(end)));
            let (ny, nm, nd) = civil_from_days(upper);
            let (ey, em, ed) = next_bucket((ny, nm, nd), tu);
            let upper = days_from_civil(ey, em, ed);
            (lower, upper, instants.iter().map(|&at| position(enclosing(at.floor() as i64)) as f64).collect::<Vec<_>>())
        }
        None => (start, end + 1, instants),
    };
    Ok(marks.iter().all(|&mark| (lower as f64..=upper as f64).contains(&mark)).then_some((lower, upper)))
}

/// A number as the text a domain entry or an aria label carries: an integer without its point.
pub fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { n.to_string() }
}

/// The earliest and latest of `days` (the dates annotations place on x), as ISO dates, that fall before or after
/// every day in `data` (the days of the axis's dates): they extend a bucket scaffold as data does. A day inside the
/// data maps onto its existing bucket and adds none.
pub fn dates_outside(data: &[f64], days: impl IntoIterator<Item = f64>) -> Dates {
    let mut out = Dates::default();
    let (Some(lo), Some(hi)) = (data.iter().copied().reduce(f64::min), data.iter().copied().reduce(f64::max)) else {
        return out;
    };
    let days: Vec<i64> = days.into_iter().flat_map(|d| [d.floor() as i64, d.ceil() as i64]).collect();
    let before = days.iter().copied().filter(|&d| (d as f64) < lo.floor()).min();
    let after = days.iter().copied().filter(|&d| d as f64 > hi).max();
    for day in [before, after].into_iter().flatten() {
        let (y, m, d) = civil_from_days(day);
        out.push(format!("{y:04}-{m:02}-{d:02}"), Some(day as f64));
    }
    out
}

/// A temporal x extent in whole days, widened to every one of `days`: point anchors join the axis domain as data
/// does.
pub fn widen_extent(extent: (f64, f64), days: impl IntoIterator<Item = f64>) -> (f64, f64) {
    days.into_iter().flat_map(|d| [d.floor(), d.ceil()]).fold(extent, |(lo, hi), d| (lo.min(d), hi.max(d)))
}

/// Texts of an x domain beside the UTC instant (in days) each names and its date ([`Instant::date`]), index-aligned.
/// A text that names no date has neither; one whose date part reads though its clock does not, or whose UTC instant
/// leaves years 0001 to 9999, has a date alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dates {
    pub text: Vec<String>,
    pub day: Vec<Option<f64>>,
    pub date: Vec<Option<(i32, u8, u8)>>,
}

impl Dates {
    /// The instants of a domain no chart axis holds ([`TimeAxis::over`]).
    pub fn read(context: &Context, texts: &[String]) -> Self {
        TimeAxis::over(context.clone(), texts).dates(texts)
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// An entry whose text is written on the UTC day of its instant: a date, or a canonical UTC timestamp.
    pub fn push(&mut self, text: String, day: Option<f64>) {
        self.text.push(text);
        self.day.push(day);
        self.date.push(day.map(|day| civil_from_days(day.floor() as i64)));
    }

    /// Entry `i` of `from`, as it is.
    pub fn push_from(&mut self, from: &Dates, i: usize) {
        self.text.push(from.text[i].clone());
        self.day.push(from.day[i]);
        self.date.push(from.date[i]);
    }

    pub fn extend(&mut self, other: Dates) {
        self.text.extend(other.text);
        self.day.extend(other.day);
        self.date.extend(other.date);
    }

    /// The entries `keep` holds by index.
    pub fn filtered(&self, keep: impl Fn(usize) -> bool) -> Dates {
        let kept: Vec<usize> = (0..self.len()).filter(|&i| keep(i)).collect();
        Dates {
            text: kept.iter().map(|&i| self.text[i].clone()).collect(),
            day: kept.iter().map(|&i| self.day[i]).collect(),
            date: kept.iter().map(|&i| self.date[i]).collect(),
        }
    }

    pub fn civil(&self, i: usize) -> Option<(i32, u8, u8)> {
        self.date[i]
    }

    /// Each entry that names a date, with its index and civil date, in domain order.
    pub fn dated(&self) -> Vec<(usize, (i32, u8, u8))> {
        (0..self.len()).filter_map(|i| self.civil(i).map(|date| (i, date))).collect()
    }

    pub fn civils(&self) -> Vec<(i32, u8, u8)> {
        (0..self.len()).filter_map(|i| self.civil(i)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(context: &crate::context::Context, unit: Option<TimeUnit>) -> TimeAxis {
        TimeAxis::new(context.clone(), Grain { unit, part: None, band: false }, HashMap::new())
    }

    fn read(axis: &mut TimeAxis, key: &str) -> Instant {
        axis.add(key).unwrap_or_else(|e| panic!("{key}: {e:?}"));
        axis.get(key).unwrap().clone()
    }

    /// One parser per row shape: every spelling of an instant reads as the same UTC day fraction.
    #[test]
    fn every_row_shape_reads_as_its_utc_instant() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, None);
        let noon = days_from_civil(2024, 3, 5) as f64 + 0.5;
        for text in [
            "2024-03-05T12:00",
            "2024-03-05 12:00:00",
            "2024-03-05T12:00:00Z",
            "2024-03-05T12:00:00.000",
            "2024-03-05T12:00:00,0",
            "2024-03-05T17:30:00+05:30",
            "2024-03-05T07:00:00-0500",
            "2024-03-05T13:00:00+01:00",
        ] {
            assert_eq!(read(&mut axis, text).at, noon, "{text}");
        }
        let midnight = days_from_civil(2024, 3, 1) as f64;
        for text in ["2024-03-01", "2024-03", "2024-03-01T00:00", "2024-03-01T00:00:00Z", "2024-02-29T19:00:00-05:00"] {
            assert_eq!(read(&mut axis, text).at, midnight, "{text}");
        }
        assert_eq!(read(&mut axis, "2024-03-05T12:00:00.250").at, noon + 0.25 / 86_400.0);
        assert_eq!(read(&mut axis, "2024").at, days_from_civil(2024, 1, 1) as f64);
    }

    /// Equal instants are equal floats, whatever their spelling.
    #[test]
    fn every_spelling_of_an_instant_is_the_same_float() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, None);
        let reference = read(&mut axis, "2024-03-05T10:17:33.123Z").at;
        for text in ["2024-03-05 10:17:33.123", "2024-03-05T15:47:33.123+05:30", "2024-03-05T05:17:33,123-0500", "2024-03-05T10:17:33.1230"] {
            assert_eq!(read(&mut axis, text).at.to_bits(), reference.to_bits(), "{text}");
        }
    }

    #[test]
    fn a_value_that_is_no_date_is_unreadable_by_its_own_text() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, None);
        for text in ["nope", "", "2024-02-30", "2023-02-29", "2024-13-01", "2024-03-01T25:00", "2024-03-01X10:00", "2024-03-01T10:00+", "2024-3-1"] {
            assert_eq!(axis.add(text), Err(Unreadable::NotADate(text.to_string())), "{text}");
        }
        assert!(axis.add("2024-02-29").is_ok(), "a leap day is a date");
    }

    #[test]
    fn a_domain_sorts_by_instant_not_by_text() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, None);
        // As text "2024-03-05T13:00:00+05:00" sorts last; as an instant (08:00Z) it is first.
        let mut domain: Vec<String> = ["2024-03-05T09:00:00Z", "2024-03-05T13:00:00+05:00", "2024-03-04", "2024-03-05T10:00"].map(String::from).to_vec();
        for key in &domain {
            axis.add(key).unwrap();
        }
        axis.sort(&mut domain);
        assert_eq!(domain, ["2024-03-04", "2024-03-05T13:00:00+05:00", "2024-03-05T09:00:00Z", "2024-03-05T10:00"]);
    }

    #[test]
    fn two_spellings_of_one_instant_stay_two_keys() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, None);
        let (a, b) = (read(&mut axis, "2024-03-01"), read(&mut axis, "2024-03-01T00:00:00Z"));
        assert_eq!(a.at, b.at);
        assert_eq!((a.iso.as_str(), b.iso.as_str()), ("2024-03-01", "2024-03-01T00:00:00"));
    }

    /// The bucket is the UTC instant's: a timestamp late in the evening west of Greenwich opens the next day.
    #[test]
    fn a_grain_buckets_the_utc_instant() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, Some(TimeUnit::YearMonthDate));
        let late = read(&mut axis, "2024-03-01T23:30:00-05:00");
        assert_eq!((late.pos, late.end), (days_from_civil(2024, 3, 2) as f64, Some(days_from_civil(2024, 3, 3) as f64)));
        let mut months = self::axis(context, Some(TimeUnit::YearMonth));
        let edge = read(&mut months, "2024-01-31T22:00:00-05:00");
        assert_eq!((edge.pos, edge.end), (days_from_civil(2024, 2, 1) as f64, Some(days_from_civil(2024, 3, 1) as f64)));
        assert_eq!(edge.iso, "2024-02-01T03:00:00");
    }

    #[test]
    fn a_part_axis_sits_on_its_cycle() {
    let context = &crate::context::Context::default();
        let mut axis = TimeAxis::new(context.clone(), Grain { unit: None, part: Some(TimePart::MonthOfYear), band: false }, HashMap::new());
        let march = read(&mut axis, "2023-03-17");
        assert_eq!((march.pos, march.end), (days_from_civil(2012, 3, 1) as f64, Some(days_from_civil(2012, 4, 1) as f64)));
        assert_eq!(march.at, days_from_civil(2023, 3, 17) as f64);
        let mut hours = TimeAxis::new(context.clone(), Grain { unit: None, part: Some(TimePart::HourOfDay), band: false }, HashMap::new());
        let nine = read(&mut hours, "2024-03-01T09:00:00-05:00");
        assert_eq!(nine.pos, days_from_civil(2012, 1, 1) as f64 + 14.0 / 24.0);
        assert_eq!(nine.end, Some(nine.pos + 1.0 / 24.0));
    }

    #[test]
    fn an_aware_timestamp_prints_on_its_board_zone_date() {
        let context = &crate::context::Context::in_zone("America/New_York");
        let dates = testing::dates(context, &["2024-03-10T03:00:00Z", "2024-03-10T03:00:00"]);
        assert_eq!((dates.civil(0), dates.civil(1)), (Some((2024, 3, 9)), Some((2024, 3, 10))));
    }

    /// A key's date is the one the parser reads, beside its UTC instant: an aware instant's date on the board's
    /// wall clock, a naive value's as written. Tokyo's midnight of February 1 is still January 31 in UTC.
    #[test]
    fn a_date_reads_on_the_board_wall_clock_beside_its_utc_instant() {
        let context = &crate::context::Context::in_zone("Asia/Tokyo");
        let texts: Vec<String> = [
            "2024-01-31T15:00:00Z",
            "2024-02-01T00:00:00",
            "2024-02-01",
            "2024-01-31T23:30:00-05:00",
            "2024-02-01 00:00:00 UTC",
            "2024-02-01T24:00:00",
            "2024-02",
            "2024-02-30",
            "Q1",
        ]
        .map(String::from)
        .to_vec();
        let dates = Dates::read(context, &texts);
        assert_eq!(dates.civil(0), Some((2024, 2, 1)));
        assert_eq!(dates.day[0], Some(days_from_civil(2024, 1, 31) as f64 + 15.0 / 24.0));
        assert_eq!((dates.civil(4), dates.day[4]), (Some((2024, 2, 1)), None));
        let outside = Dates::read(context, &["0000-06-01T12:00:00".to_string()]);
        assert_eq!((outside.civil(0), outside.day[0]), (Some((0, 6, 1)), None));
        for (i, text) in texts.iter().enumerate() {
            assert_eq!((dates.civil(i), dates.day[i]), (parse_iso_date(&context.zone, text), date_text_day(text)), "{text}");
        }
    }

    #[test]
    fn a_labeled_bucket_reads_as_its_start_under_its_own_key() {
    let context = &crate::context::Context::default();
        let mut axis = TimeAxis::new(context.clone(), Grain::default(), HashMap::from([("2024-Q2".to_string(), "2024-04-01".to_string())]));
        let q2 = read(&mut axis, "2024-Q2");
        assert_eq!((q2.at, q2.iso.as_str()), (days_from_civil(2024, 4, 1) as f64, "2024-04-01"));
    }

    #[test]
    fn a_year_below_100_has_no_position_over_a_calendar_grain() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, Some(TimeUnit::YearMonth));
        assert!(read(&mut axis, "0050-03-01").nan);
        assert!(!read(&mut self::axis(context, None), "0050-03-01").nan);
    }

    #[test]
    fn a_timestamp_the_years_cannot_print_is_refused() {
    let context = &crate::context::Context::default();
        let mut axis = axis(context, None);
        let err = axis.add("9999-12-31T23:00:00-05:00").unwrap_err();
        assert!(matches!(err, Unreadable::OutsideYears(_)));
        assert!(err.diagnostic("c", "x", "bar").to_string().contains("outside years 0001 to 9999"));
    }

    /// One reading of a date cell for every family: clock as the day's fraction
    /// (V8's millisecond precision), an offset applied, any other shape unread.
    #[test]
    fn a_date_text_is_its_day_with_the_clock_as_the_fraction() {
        let jan_first = 19723.0;
        assert_eq!(date_text_day("2024-01-01"), Some(jan_first));
        assert_eq!(date_text_day("2024-01"), Some(jan_first));
        assert_eq!(date_text_day("2024-01-01T12:00:00"), Some(jan_first + 0.5));
        assert_eq!(date_text_day("2024-01-01 06:00"), Some(jan_first + 0.25));
        assert_eq!(date_text_day("2024-01-01T12:00:00Z"), Some(jan_first + 0.5));
        assert_eq!(date_text_day("2024-01-01T12:00:00+06:00"), Some(jan_first + 0.25));
        assert_eq!(date_text_day("2024-01-01T12:00:00-06:00"), Some(jan_first + 0.75));
        assert_eq!(date_text_day("2024-01-01T12:00:00.5"), Some(jan_first + 0.5 + 0.5 / 86_400.0));
        assert_eq!(date_text_day("2024-01-01T12:00:00Z05:00"), None);
        assert_eq!(date_text_day("2024-01-01T12:00:00."), None);
        // Every clock and offset `datetime.fromisoformat` takes, as `x_type::parse_date` does.
        assert_eq!(date_text_day("2024-01-01T12"), Some(jan_first + 0.5));
        assert_eq!(date_text_day("2024-01-01T120000"), Some(jan_first + 0.5));
        assert_eq!(date_text_day("2024-01-01 00:00:00+05"), Some(jan_first - 5.0 / 24.0));
        assert_eq!(date_text_day("2024-01-01T12:00:00+0600"), Some(jan_first + 0.25));
        assert_eq!(date_text_day("2024-01-01T12:00:00.123456"), Some(jan_first + 0.5 + 0.123 / 86_400.0));
        for unread in ["soon", "2024-01-01T", "2024/01/05", "2024-01-01T24:00:00", "2024-01-01T1:00", "2024-01-01T12:00:00+6", "2024-01-01T12:00:00.x", "2024-01-01T12:00:00Zulu"] {
            assert_eq!(date_text_day(unread), None, "{unread}");
        }
    }

    // ── parse_iso_date ─────────────────────────────────────────────────────

    #[test]
    fn parse_full_date() {
    let context = &crate::context::Context::default();
        assert_eq!(parse_iso_date(&context.zone, "2024-03-15"), Some((2024, 3, 15)));
    }

    #[test]
    fn parse_yearmonth() {
    let context = &crate::context::Context::default();
        assert_eq!(parse_iso_date(&context.zone, "2024-03"), Some((2024, 3, 1)));
    }

    #[test]
    fn parse_year_only() {
    let context = &crate::context::Context::default();
        assert_eq!(parse_iso_date(&context.zone, "2024"), Some((2024, 1, 1)));
    }

    #[test]
    fn parse_invalid() {
    let context = &crate::context::Context::default();
        assert_eq!(parse_iso_date(&context.zone, "not-a-date"), None);
        assert_eq!(parse_iso_date(&context.zone, "Jan"), None);
        assert_eq!(parse_iso_date(&context.zone, "2025-01-06X00:00:00"), None);
        assert_eq!(parse_iso_date(&context.zone, "2025-1-06 00:00:00"), None);
    }

    #[test]
    fn parse_datetime_takes_date_part() {
    let context = &crate::context::Context::default();
        // The ISO datetime pattern accepts "YYYY-MM-DD" followed by "T"
        // or " "; grain detection uses the date part.
        assert_eq!(parse_iso_date(&context.zone, "2025-01-06 00:00:00"), Some((2025, 1, 6)));
        assert_eq!(parse_iso_date(&context.zone, "2025-01-06T12:30:00"), Some((2025, 1, 6)));
    }

    fn domain(context: &crate::context::Context, range: [&str; 2], unit: Option<TimeUnit>, dates: &[&str]) -> Option<(String, String)> {
        let iso = |day: i64| {
            let (y, m, d) = civil_from_days(day);
            format!("{y:04}-{m:02}-{d:02}")
        };
        range_domain(&mut axis(context, None), range, unit, dates, 1).unwrap().map(|(lower, upper)| (iso(lower), iso(upper)))
    }

    #[test]
    fn a_bucketed_range_runs_from_the_start_bucket_to_the_end_of_the_end_bucket() {
    let context = &crate::context::Context::default();
        let dates = ["2024-01-01", "2024-02-01", "2024-05-01"];
        assert_eq!(domain(context, ["2024-01-15", "2024-05-20"], Some(TimeUnit::YearMonth), &dates), Some(("2024-01-01".into(), "2024-06-01".into())));
    }

    #[test]
    fn an_unbucketed_range_runs_over_its_whole_days() {
    let context = &crate::context::Context::default();
        assert_eq!(domain(context, ["2024-02-10", "2024-04-20"], None, &["2024-02-10", "2024-04-20"]), Some(("2024-02-10".into(), "2024-04-21".into())));
    }

    #[test]
    fn a_range_a_date_falls_outside_is_left_to_the_data() {
    let context = &crate::context::Context::default();
        assert_eq!(domain(context, ["2024-02-10", "2024-04-20"], None, &["2024-01-01", "2024-03-01"]), None);
    }

    /// A week's mark sits on the Sunday on or before its bucket, and the week buckets step 7 days from the data's first day.
    #[test]
    fn a_weekly_range_floors_its_marks_to_sundays() {
    let context = &crate::context::Context::default();
        let dates = ["2024-01-03", "2024-01-10", "2024-01-17"];
        assert_eq!(domain(context, ["2024-01-03", "2024-01-17"], Some(TimeUnit::YearWeek), &dates), Some(("2023-12-31".into(), "2024-01-21".into())));
    }
}

#[cfg(test)]
mod widening_tests {
    use super::testing::day;
    use super::{dates_outside, widen_extent};

    #[test]
    fn only_dates_past_the_data_extend_it() {
        let data = ["2024-01-01", "2024-06-01", "2025-12-01"].map(day);
        assert!(dates_outside(&data, ["2024-06-01", "2025-12-01"].map(day)).is_empty());
        assert_eq!(dates_outside(&data, ["2030-01-01", "2020-03-05", "2024-01-01"].map(day)).text, ["2020-03-05", "2030-01-01"]);
        assert!(dates_outside(&data, []).is_empty());
    }

    #[test]
    fn the_extent_takes_the_whole_days_around_each_date() {
        let extent = (day("2026-05-01"), day("2026-10-01"));
        assert_eq!(widen_extent(extent, [day("2026-06-01")]), extent);
        assert_eq!(widen_extent(extent, [day("2026-12-01"), day("2026-10-01") + 0.5]), (extent.0, day("2026-12-01")));
        assert_eq!(widen_extent(extent, [day("2026-10-01") + 0.5]), (extent.0, day("2026-10-02")));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    /// The UTC day of a date text, for a test that states its instants as text.
    pub fn day(text: &str) -> f64 {
        super::date_text_day(text).unwrap_or_else(|| panic!("{text:?} is no date"))
    }

    /// Date texts with their instants, for a test that hands the ladder a domain.
    pub fn dates<T: AsRef<str>>(context: &crate::context::Context, texts: &[T]) -> super::Dates {
        super::Dates::read(context, &texts.iter().map(|t| t.as_ref().to_string()).collect::<Vec<_>>())
    }

    /// An axis of no grain over texts, for a test that hands a mark its axis.
    pub fn axis<T: AsRef<str>>(context: &crate::context::Context, texts: &[T]) -> super::TimeAxis {
        super::TimeAxis::over(context.clone(), texts)
    }

    /// Every positioning attribute of an SVG, in document order: the drawn geometry with the
    /// texts that name a row (tooltips, aria labels) left out, so two spellings of one instant
    /// compare equal when they draw the same marks.
    pub fn geometry(svg: &str) -> Vec<String> {
        const POSITIONING: [&str; 13] =
            ["d", "x", "y", "x1", "x2", "y1", "y2", "cx", "cy", "width", "height", "transform", "points"];
        let mut out = Vec::new();
        for tag in svg.split('<').skip(1) {
            let tag = tag.split('>').next().unwrap_or_default();
            let mut rest = tag;
            while let Some(eq) = rest.find("=\"") {
                let name = rest[..eq].rsplit(' ').next().unwrap_or_default();
                let value_and_rest = &rest[eq + 2..];
                let end = value_and_rest.find('"').unwrap_or(value_and_rest.len());
                if POSITIONING.contains(&name) {
                    out.push(format!("{name}={}", &value_and_rest[..end]));
                }
                rest = value_and_rest.get(end + 1..).unwrap_or_default();
            }
        }
        out
    }
}
