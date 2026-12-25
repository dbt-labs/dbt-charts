//! A continuous time axis over times of day: the sub-day treatment (`families/subday.rs`,
//! `bare_temporal_ticks`, `with_points`).
//!
//! The plan reads the distinct instants of the data: with a time of day among them, a single clock
//! (all naive, or all absolute; a mix is Vega's own axis) and at least two instants, the axis
//! ticks the finest clock step that fits (a naive column only) and words each tick on the clock
//! face ("Midnight", "6am", ":30"), stacking the date under a midnight where the axis crosses one.
//! Where no clock vocabulary applies (a span of a year or more, or a day-sized tick step against
//! a count too small) the ticks and their d3 text stay the continuous axis's own. Day labels, centered
//! at noon between midnight ticks, replace the clock labels when asked for or when the ticks are
//! a day or more apart (the days of the board zone for an aware column), and the data's first and last instants are named where there is room.
//!
//! A line or area axis names points beside the ticks (`Clock::points`); a scatter builds the
//! same plan but draws only the clock ticks (no end points, no day labels: `scatter_axis.rs:675, 908-934`).
//!
//! What layout cannot see and the engine reads is the caller's to refuse: `labels.values`,
//! `labels.expr`
//! and `scale.continuous.domain` (each keeps Vega's own labels or extent).

use bind::context::Context;
use bind::plot::time::ClockExtent;
use bind::temporal::TimeUnit;
use d3rs::calendar::MS_PER_DAY;
use d3rs::time::Unit;
use diagnostic::{diag, Diagnostic};
use jiff::tz::TimeZone;

use super::intervals::{crowded, intervals, Intervals};
use super::on_ticks::edge_clear;
use super::TimeAxis;
use crate::plot::time_cadence::decision_width;
use crate::time_ladder::{every_instants, ms_of, AuthoredTickCadence};

const SPAN_CEILING_MS: i64 = 365 * DAY_MS;
const TICK_PITCH_PX: f64 = 40.0;
const ESTIMATED_Y_AXIS_CHROME_PX: f64 = 100.0;
const LADDER_PITCH_PX: f64 = 64.0;
/// `sqrt(12 * 24)` hours: where d3's tick ladder steps from hours to days.
const DAY_STEP_BOUNDARY_HOURS: f64 = 16.970_562_748_477_14;
/// `sqrt(30 * 60)` seconds: where d3's tick ladder steps from seconds to minutes.
const MINUTE_STEP_BOUNDARY_SECONDS: f64 = 42.426_406_871_192_85;
/// The card width below which the width tiers call a chart tiny (`typography.width_tier`).
const TINY_MAX_PX: f64 = 352.5;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// A clock-aligned tick step a person reads off a clock face (`subday.rs` `LADDER`).
const LADDER: [(Unit, i64); 10] = [
    (Unit::Minute, 1),
    (Unit::Minute, 5),
    (Unit::Minute, 10),
    (Unit::Minute, 15),
    (Unit::Minute, 30),
    (Unit::Hour, 1),
    (Unit::Hour, 2),
    (Unit::Hour, 3),
    (Unit::Hour, 6),
    (Unit::Hour, 12),
];

/// Day labels over timed data: asked for by `labels.time_unit: yearmonthdate`, or left to the axis,
/// which draws them where its ticks are a day or more apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayLabels {
    Off,
    Authored,
    OnDayTicks,
}

/// What a clock axis reads that the domain does not state. Only a domain with a time of day reads it.
#[derive(Debug, Clone, Copy)]
pub struct Clock<'a> {
    /// `labels.clock` is 24; any other value reads the 12-hour clock.
    pub hours24: bool,
    /// The chart's outer width: below 352.5 px the labels read numerals ("12am") rather than words.
    pub outer_width: f64,
    /// The width the clock ladder is chosen against: the outer width less the endpoint rail's.
    pub available_width: f64,
    /// The day labels a line or area axis derives from `labels.time_unit`,
    /// `labels.align`, `labels.visible` and the formats: `Authored` for `yearmonthdate`, `OnDayTicks` for
    /// an unset or `auto` unit when interval labels are allowed (`interval_labels_allowed`), else `Off`.
    /// Read only where `points` is set.
    pub day_labels: DayLabels,
    /// Midnight and noon in the board language (`bind::time_locale::clock_words`).
    pub words: &'a [String; 2],
    /// Whether the axis names points beside its ticks: day labels and the data's first and last
    /// instants (`with_points`). A line or area axis does (`line/layout.rs:2646`); a
    /// scatter draws only the ticks (`scatter_axis.rs:908-934`).
    pub points: bool,
    /// The data's first and last instants may be named: no authored `scale.continuous.domain`.
    pub edge_points: bool,
    /// Authored `labels.values`: the axis keeps its own ticks and the labels it names.
    pub authored_values: bool,
}

/// How a tick paints: both, a boundary with no label between, a label no tick marks, or the data's first or last instant
/// named where it has room (`with_points`), which never thins the ticks' own labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Both,
    TickOnly,
    LabelOnly,
    EndPoint,
}

/// A tick of the continuous axis before it is placed: its instant, fraction of the extent and the
/// rows it paints. `row2` is `Some("")` off a midnight on an axis with a date row: a scatter's or a bar's draws that
/// empty second row, a line's drops it (`line.rs`, `filter(|row| !row.is_empty())`).
#[derive(Debug, Clone)]
pub(super) struct Bare {
    pub day: f64,
    pub frac: f64,
    pub row1: String,
    pub row2: Option<String>,
    pub mark: Mark,
}

#[derive(Debug, Clone, Copy)]
struct Vocab {
    narrow: bool,
    hours24: bool,
    date_row: bool,
    hour_boundary: bool,
}

/// How a continuous axis over timed values is ticked and labeled (`default_subday_tick_interval`
/// and `default_subday_label_expr_for`), over a pure extent and width.
#[derive(Debug, Clone)]
pub struct ClockPlan {
    ladder: Option<(Unit, i64)>,
    vocab: Option<Vocab>,
    day_labels: DayLabels,
    edge_points: bool,
    words: [String; 2],
}

impl ClockPlan {
    /// `None` where Vega's own ticks and labels are kept: an authored interval (a day or
    /// coarser, so every tick lands on midnight).
    pub fn of(context: &Context,
        extent: &ClockExtent,
        clock: &Clock,
        cadence: Option<AuthoredTickCadence>,
        aware: bool,
    ) -> Result<Option<Self>, Diagnostic> {
        let (first, last, absolute) = (extent.first, extent.last, extent.absolute);
        let span = last - first;
        let (ladder, count, ceiling) = match cadence {
            Some(AuthoredTickCadence::Interval(_)) => return Ok(None),
            Some(AuthoredTickCadence::Count(n) | AuthoredTickCadence::UncappedCount(n)) => {
                (None, Some(n), Some(n))
            }
            None => match default_ladder(span, absolute, clock.available_width)
                .filter(|_| !clock.authored_values)
            {
                Some((step, n)) => (Some(step), Some(n), Some(n)),
                None => {
                    let width = clock.available_width - ESTIMATED_Y_AXIS_CHROME_PX;
                    if width > 0.0 {
                        (
                            None,
                            Some((width / TICK_PITCH_PX).ceil() as usize),
                            Some((clock.available_width / TICK_PITCH_PX).ceil() as usize),
                        )
                    } else {
                        (None, None, None)
                    }
                }
            },
        };
        // An aware column's midnights and hours are the board zone's.
        let wall = |ms: i64| {
            if aware {
                bind::time_zone::wall_ms(&context.zone, ms).map_err(diag::err_internal)
            } else {
                Ok(ms)
            }
        };
        let (first_wall, last_wall) = (wall(first)?, wall(last)?);
        let vocab = count.zip(ceiling).and_then(|(count, ceiling)| {
            let span = span as f64;
            if span >= SPAN_CEILING_MS as f64
                || span >= DAY_STEP_BOUNDARY_HOURS * HOUR_MS as f64 * count as f64
                || span < MINUTE_STEP_BOUNDARY_SECONDS * 1000.0 * ceiling as f64
            {
                return None;
            }
            Some(Vocab {
                narrow: clock.outer_width < TINY_MAX_PX,
                hours24: clock.hours24,
                date_row: midnight_count(first_wall, last_wall) > 1,
                hour_boundary: (first_wall + HOUR_MS - 1).div_euclid(HOUR_MS) * HOUR_MS
                    <= last_wall,
            })
        });
        // Authored ticks or `labels.values` keep the clock axis over day labels.
        let day_labels = if cadence.is_none() && !clock.authored_values {
            clock.day_labels
        } else {
            DayLabels::Off
        };
        Ok(Some(Self {
            ladder,
            vocab,
            day_labels,
            edge_points: clock.edge_points,
            words: clock.words.clone(),
        }))
    }

    /// The instants the clock ladder ticks, `None` where the axis keeps d3's own.
    pub fn ticks(&self, lo: f64, hi: f64) -> Option<Result<Vec<f64>, String>> {
        // Only a naive column steps a clock ladder, so its clock is UTC's.
        self.ladder
            .map(|(unit, step)| every_instants(unit, step, &TimeZone::UTC, lo, hi))
    }

    /// Whether every label stacks a date row under its text.
    pub fn stacked(&self) -> bool {
        self.vocab.is_some_and(|v| v.date_row)
    }

    /// Whether the labels name each midnight-bounded day.
    pub fn day_labels(&self) -> DayLabels {
        self.day_labels
    }

    /// The text of the tick at wall instant `at` (days), `index` counting the ticks drawn: one row, and the
    /// date row where the axis crosses a midnight. `None` where no clock vocabulary applies.
    pub fn label(
        &self, context: &Context,
        at: f64,
        index: usize,
    ) -> Result<Option<(String, Option<String>)>, Diagnostic> {
        self.vocab
            .map(|vocab| vocab.label(context, at, index, &self.words))
            .transpose()
    }

    /// The instants of the ladder's grid (its unit, an hour or a minute) at or before and at or after `at`, or `at` itself
    /// with no ladder.
    pub fn grid_around(&self, at: f64) -> (f64, f64) {
        let unit = match self.ladder {
            Some((Unit::Hour, _)) => HOUR_MS,
            Some((Unit::Minute, _)) => MINUTE_MS,
            _ => return (at, at),
        };
        let floor = ms_of(at).div_euclid(unit).saturating_mul(unit);
        let ceil = if floor == ms_of(at) { floor } else { floor.saturating_add(unit) };
        (floor as f64 / MS_PER_DAY, ceil as f64 / MS_PER_DAY)
    }

    /// An instant no tick marks (`Vocab::point_label`), and the date row where the axis crosses a midnight.
    /// `None` where the axis names no end point: no clock vocabulary or ladder, or an authored domain.
    pub fn point_label(
        &self, context: &Context,
        at: f64,
        with_date: bool,
    ) -> Result<Option<(String, Option<String>)>, Diagnostic> {
        match self.vocab {
            Some(vocab) if self.ladder.is_some() && self.edge_points => {
                vocab.point_label(context, at, with_date, &self.words).map(Some)
            }
            _ => Ok(None),
        }
    }
}

/// `default_subday_tick_interval`: the finest clock step that fits the width, with the count of ticks it draws.
fn default_ladder(span: i64, absolute: bool, available_width: f64) -> Option<((Unit, i64), usize)> {
    let max_ticks = ((available_width - ESTIMATED_Y_AXIS_CHROME_PX) / LADDER_PITCH_PX).floor();
    if absolute || span >= SPAN_CEILING_MS {
        return None;
    }
    LADDER.into_iter().find_map(|(unit, step)| {
        let step_ms = step
            * if unit == Unit::Minute {
                MINUTE_MS
            } else {
                HOUR_MS
            };
        let count = (span + step_ms - 1).div_euclid(step_ms);
        (2 <= count && count as f64 <= max_ticks).then_some(((unit, step), count as usize))
    })
}

/// The distinct days' midnights inside `[first, last]` (`last` past `first`), a
/// wrapped day (opening and closing on a midnight) not counting its closing one. The wrap needs no
/// guard on `last > first`
/// and no floor of the count at 0: only `> 1` reads the count here, `last` is
/// past `first` (two distinct instants), and a count below 1 is no date row either way.
fn midnight_count(first: i64, last: i64) -> i64 {
    let start = (first + DAY_MS - 1).div_euclid(DAY_MS);
    let mut end = last.div_euclid(DAY_MS);
    if first.rem_euclid(DAY_MS) == 0 && last.rem_euclid(DAY_MS) == 0 {
        end -= 1;
    }
    end - start + 1
}

/// `spec` of the wall instant `at` (days) in the board's time locale, as strftime reads it.
fn clock_text(context: &Context, spec: &str, at: f64) -> Result<String, Diagnostic> {
    let locale = &context.time_locale;
    d3rs::time_format::format(spec, ms_of(at) as f64, 0.0, locale).map_err(diag::err_internal)
}

/// `%p` lowered.
fn meridiem(context: &Context, at: f64) -> Result<String, Diagnostic> {
    Ok(clock_text(context, "%p", at)?.to_lowercase())
}

impl Vocab {
    /// The label of the tick at wall instant `at` (days), `index` counting the ticks drawn: one row,
    /// and the date row where the axis crosses a midnight (empty off one).
    fn label(
        self, context: &Context,
        at: f64,
        index: usize,
        words: &[String; 2],
    ) -> Result<(String, Option<String>), Diagnostic> {
        let ms = ms_of(at).rem_euclid(DAY_MS);
        let (hour, minute) = (ms / HOUR_MS, ms / MINUTE_MS % 60);
        let core = if self.hours24 {
            clock_text(context, "%H:%M", at)?
        } else if minute != 0 && !self.hour_boundary && index == 0 {
            format!("{}{}", clock_text(context, "%-I:%M", at)?, meridiem(context, at)?)
        } else if minute != 0 {
            clock_text(context, ":%M", at)?
        } else if self.narrow {
            format!("{}{}", clock_text(context, "%-I", at)?, meridiem(context, at)?)
        } else {
            match hour {
                0 => words[0].clone(),
                12 => words[1].clone(),
                _ => format!("{}{}", clock_text(context, "%-I", at)?, meridiem(context, at)?),
            }
        };
        let row2 = self
            .date_row
            .then(|| {
                if hour == 0 {
                    clock_text(context, "%b %-d", at)
                } else {
                    Ok(String::new())
                }
            })
            .transpose()?;
        Ok((core, row2))
    }

    /// An instant no tick marks, and the date row where the axis crosses a midnight. It prints no more precisely than
    /// the ticks: on the hour in their own words (`11pm`), between hours to the minute, which the ticks' style
    /// cannot say.
    fn point_label(self, context: &Context, at: f64, with_date: bool, words: &[String; 2]) -> Result<(String, Option<String>), Diagnostic> {
        let on_the_hour = ms_of(at).rem_euclid(HOUR_MS) == 0;
        let text = if self.hours24 {
            clock_text(context, "%H:%M", at)?
        } else if on_the_hour {
            self.label(context, at, 1, words)?.0
        } else {
            format!("{}{}", clock_text(context, "%-I:%M", at)?, meridiem(context, at)?)
        };
        let row2 = (self.date_row && with_date)
            .then(|| clock_text(context, "%b %-d", at))
            .transpose()?;
        Ok((text, row2))
    }
}

impl TimeAxis<'_> {
    /// `bare_temporal_ticks` over a clock plan, then `SubdayPlan::with_points`.
    pub(super) fn clock_ticks(
        &self, context: &Context,
        plan: &ClockPlan,
        instants: &[f64],
        plot_w: f64,
    ) -> Result<Vec<Bare>, Diagnostic> {
        let (lo, hi) = self.extent;
        let locale = &context.time_locale;
        let ticks = instants
            .iter()
            .enumerate()
            .map(|(index, &day)| {
                let wall = if self.aware {
                    bind::time_zone::wall_day(&context.zone, day).map_err(diag::err_internal)?
                } else {
                    day
                };
                let (row1, row2) = match plan.label(context, wall, index)? {
                    Some(rows) => rows,
                    None => (
                        d3rs::time_format::multi_format((wall * MS_PER_DAY).round(), 0.0, locale)
                            .map_err(diag::err_internal)?,
                        None,
                    ),
                };
                Ok(Bare {
                    day,
                    frac: (day - lo) / (hi - lo),
                    row1,
                    row2,
                    mark: Mark::Both,
                })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        self.with_points(context, plan, ticks, plot_w)
    }

    /// A row's width as the clearance tests read it.
    fn decided(&self, text: &str) -> Result<f64, Diagnostic> {
        decision_width(self.book, text, &self.labels.font)
    }

    /// The widest row of a tick.
    fn widest(&self, tick: &Bare) -> Result<f64, Diagnostic> {
        Ok(self.decided(&tick.row1)?.max(self.decided(tick.row2.as_deref().unwrap_or_default())?))
    }

    /// `SubdayPlan::with_points`: a label per midnight-bounded day, centered between midnight ticks,
    /// and otherwise the data's first and last instants labeled where there is room past the outermost tick.
    fn with_points(
        &self, context: &Context,
        plan: &ClockPlan,
        ticks: Vec<Bare>,
        plot_w: f64,
    ) -> Result<Vec<Bare>, Diagnostic> {
        if !self.labels.clock.points {
            return Ok(ticks);
        }
        let (lo, hi) = self.extent;
        let day_ticks = ticks.len() >= 2 && ticks.windows(2).all(|p| p[1].day - p[0].day >= 0.5);
        if plan.day_labels == DayLabels::Authored
            || plan.day_labels == DayLabels::OnDayTicks && day_ticks
        {
            return match self.day_intervals(context, plot_w)? {
                Some(days) => Ok(days),
                None => Ok(ticks),
            };
        }
        let n = ticks.len();
        if n < 2 {
            return Ok(ticks);
        }
        let point = |at: f64, with_date: bool, frac: f64| -> Result<Option<Bare>, Diagnostic> {
            Ok(plan.point_label(context, at, with_date)?.map(|(row1, row2)| Bare {
                day: at,
                frac,
                row1,
                row2,
                mark: Mark::EndPoint,
            }))
        };
        // An end label is one more real tick of the ladder's grid inside the plot, worded and placed as a tick: the first grid
        // instant at or after the data's first, the last at or before its last.
        let (start, end) = (plan.grid_around(lo).1, plan.grid_around(hi).0);
        let frac_of = |at: f64| if hi > lo { (at - lo) / (hi - lo) } else { 1.0 };
        let (Some(first), Some(last)) = (point(start, true, frac_of(start))?, point(end, false, frac_of(end))?) else {
            return Ok(ticks);
        };
        let pitch = (
            ticks[1].frac - ticks[0].frac,
            ticks[n - 1].frac - ticks[n - 2].frac,
        );
        let keep_first = start < ticks[0].day
            && edge_clear(
            plot_w,
            (first.frac, self.widest(&first)?),
            Some((ticks[0].frac, self.widest(&ticks[0])?)),
            pitch.0,
        );
        let keep_last = end > ticks[n - 1].day
            && edge_clear(
                plot_w,
                (1.0 - last.frac, self.widest(&last)?),
                Some((1.0 - ticks[n - 1].frac, self.widest(&ticks[n - 1])?)),
                pitch.1,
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

    /// The day labels (`interval_axis` over days, fiscal year from January): a tick on every midnight and a
    /// label centered on each day's visible slice. `None` where the extent holds no midnight past its
    /// start, or the labels crowd: the clock axis stays.
    fn day_intervals(&self, context: &Context, plot_w: f64) -> Result<Option<Vec<Bare>>, Diagnostic> {
        let (lo, hi) = self.extent;
        let size = |text: &str| self.decided_width(text);
        let frame = self.interval_frame(&size);
        let Some(Intervals { ticks, spans }) =
            intervals(&frame, context, TimeUnit::YearMonthDate, 1, plot_w, self.aware)?
        else {
            return Ok(None);
        };
        if crowded(&frame, &spans, plot_w)? {
            return Ok(None);
        }
        let frac = |day: f64| (day - lo) / (hi - lo);
        let boundaries = ticks.into_iter().map(|day| Bare {
            day,
            frac: frac(day),
            row1: String::new(),
            row2: None,
            mark: Mark::TickOnly,
        });
        let labels = spans.into_iter().map(|span| {
            let day = (span.lo + span.hi) / 2.0;
            Bare {
                day,
                frac: frac(day),
                row1: span.rows.0,
                row2: (!span.rows.1.is_empty()).then_some(span.rows.1),
                mark: Mark::LabelOnly,
            }
        });
        Ok(Some(boundaries.chain(labels).collect()))
    }
}
