//! Temporal x-axis cadence for date-valued x axes.
//!
//! Production detects the time-unit grain from the row data at render time,
//! then coarsens the *visible* opener set (never the label text itself) until
//! consecutive labels clear each other. This module ports that logic into
//! Rust so line/area/bar charts can format date labels without Vega-Lite.
//! See [`resolve_label_visibility`] for the format-vs-visibility split.
//!
//! ## Coarsening ladder (in order tried)
//!
//! `YearMonthDate` → `YearWeek` (Monday rung) → `YearMonth` → `YearQuarter` → `Year`
//! `YearWeek`      → `YearMonth` → `YearQuarter` → `Year`
//!
//! The ladder loops (`resolve_temporal_label_visibility`): each rung is
//! measured and the next tried while `overlap.skip` allows; the day/week→month
//! leg is a structural promotion (unconditional once ≥2 months are spanned),
//! not a measured one.
//!
//! ## Label vocabulary (matches production)
//!
//! | Grain           | row1        | row2                           |
//! |-----------------|-------------|--------------------------------|
//! | `Year`          | "2024"      | ""                             |
//! | `YearQuarter`   | "Q1"        | "2024" at anchor / yr-start    |
//! | `YearMonth`     | "Jan"       | "2024" at anchor / Jan         |
//! | `YearWeek`      | "3" (day)   | "Jan'24" / "Jan" / ""          |
//! | `YearMonthDate` | "3" (day)   | "Jan'24" / "Jan" / ""          |
//!
//! An authored time format ([`AuthoredTimeFormat`]) replaces every row above
//! with its own single row of text, at every grain; the ladder measures that
//! text instead.

use crate::plot::time_cadence::{
    LABEL_GAP_SPACES, LABEL_GAP_SPACES_NUMERIC, SPARSE_CEILING_PX, TEMPORAL_LABEL_GAP_PX,
};
use ::bind::table_dates::{strftime, Moment};
use ::bind::time_format::AuthoredTimeFormat;
use ::bind::temporal::{clock_hour, enumerate_continuous_span, floor_to_bucket_start, next_bucket, NamedLabelUnit, TimePart, TimeUnit};
use ::bind::time_axis::Dates;
use d3rs::calendar::{civil_from_days, days_from_civil, weekday};
use serde::Deserialize;
use serde_json::Value;

/// What `resolve_label_time_unit` leaves an ordinal calendar axis to paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelUnit {
    /// A calendar grain's vocabulary: the authored `labels.time_unit`, else the
    /// encoding's own grain.
    Calendar(TimeUnit),
    /// `none` or a time-part grain: no smart `labelExpr`, so Vega paints the
    /// raw band strings. The part names the vocabulary the crowding test
    /// measures instead (`_GENERIC_FORMATTERS`).
    Raw(Option<TimePart>),
}

/// `_GENERIC_FORMATTERS`: the text the crowding test measures for a date.
pub fn part_text(part: TimePart, y: i32, m: u8, d: u8, hour: u32) -> String {
    let moment = || Moment::midnight(y as u32, m.into(), d.into());
    match part {
        TimePart::MonthOfYear => strftime(moment(), "%b").expect("%b is a plain directive"),
        TimePart::DayOfWeek => strftime(moment(), "%a").expect("%a is a plain directive"),
        TimePart::DayOfMonth => d.to_string(),
        TimePart::DayOfYear => (days_from_civil(y, m, d) - days_from_civil(y, 1, 1) + 1).to_string(),
        TimePart::HourOfDay => hour.to_string(),
    }
}

impl LabelUnit {
    /// `resolve_label_time_unit` over `labels.time_unit`: unauthored or `auto`
    /// inherits the encoding grain `data_tu`.
    pub fn resolve(data_tu: TimeUnit, authored: Option<&str>) -> Result<Self, String> {
        Ok(match authored.map(|other| NamedLabelUnit::parse(other).ok_or_else(|| format!("axis_x.labels.time_unit {other:?} is not a label time unit"))).transpose()? {
            None | Some(NamedLabelUnit::Auto) => LabelUnit::Calendar(data_tu),
            Some(NamedLabelUnit::Raw(part)) => LabelUnit::Raw(part),
            Some(NamedLabelUnit::Calendar(unit)) => LabelUnit::Calendar(unit),
        })
    }

    /// The calendar grain the axis's `date_<grain>` redefinition is keyed by.
    pub fn grain(self) -> Option<TimeUnit> {
        match self {
            LabelUnit::Calendar(tu) => Some(tu),
            LabelUnit::Raw(_) => None,
        }
    }

    /// The text a raw-labeled band's crowding is measured on: the author's
    /// format, else the time part's vocabulary, else the band string itself
    /// (`_generic_temporal_labels`).
    pub fn raw_measure_text(
        self,
        band: &str,
        date: Option<(i32, u8, u8)>,
        day: Option<f64>,
        authored: Option<AuthoredTimeFormat>,
    ) -> Result<String, String> {
        let LabelUnit::Raw(part) = self else {
            return Err("raw_measure_text on a calendar label unit".into());
        };
        let Some((y, m, d)) = date else { return Ok(band.to_string()) };
        match (authored, part) {
            (Some(format), _) => Ok(format.text(y, m, d)),
            (None, Some(part)) => Ok(part_text(part, y, m, d, day.map_or(0, clock_hour))),
            (None, None) => Ok(band.to_string()),
        }
    }
}

/// Next-coarser label cadence in the coarsening chain.
/// Returns `None` when already at `Year`.
pub fn next_coarser(tu: TimeUnit) -> Option<TimeUnit> {
    match tu {
        TimeUnit::YearMonthDate | TimeUnit::YearWeek => Some(TimeUnit::YearMonth),
        TimeUnit::YearMonth => Some(TimeUnit::YearQuarter),
        TimeUnit::YearQuarter => Some(TimeUnit::Year),
        TimeUnit::Year => None,
    }
}


// ── Time-unit detection ───────────────────────────────────────────────────────

/// True when `month` (1-12) opens a fiscal period of `period_len` months
/// under a fiscal year starting in `fiscal_start` (1-12). Port of
/// `_opens_fiscal_period` (`time_unit_detect.py`): `fiscal_start == 1`
/// reproduces the plain calendar check.
/// Production's `opens_label_period` gate (`time_unit_detect.py:1870-1912`) on a Vega TICK date: whether a tick of
/// a `data_tu` axis opens a `label_tu` period. Unlike [`is_opener`], the per-ROW predicate, it keeps the gate's own
/// clauses exactly, so a monthly axis carries no day clause (every tick inside an opening month passes) and equal
/// or unlisted grain pairs have no gate at all.
pub fn opens_label_period(y: i32, m: u8, d: u8, data_tu: TimeUnit, label_tu: TimeUnit, fiscal_start: u8) -> bool {
    use TimeUnit::{Year, YearMonth, YearMonthDate, YearQuarter, YearWeek};
    let day_clause = || match data_tu {
        YearWeek => d <= 7,
        YearMonthDate => d == 1,
        _ => true,
    };
    match (label_tu, data_tu) {
        (YearQuarter, YearMonth | YearWeek | YearMonthDate) => opens_fiscal_period(m, 3, fiscal_start) && day_clause(),
        (YearMonth, YearWeek) => d <= 7,
        (YearMonth, YearMonthDate) => d == 1,
        (YearWeek, YearMonthDate) => weekday(y, m, d) == 0,
        (Year, tu) if tu != Year => opens_fiscal_period(m, 12, fiscal_start) && day_clause(),
        _ => true,
    }
}

pub fn opens_fiscal_period(m: u8, period_len: i32, fiscal_start: u8) -> bool {
    (m as i32 - fiscal_start as i32).rem_euclid(period_len) == 0
}

/// True when `(year, month, day)` (data grain `data_tu`) opens a new period
/// at `label_tu`. Mirrors production's `is_label_opener`
/// (`time_unit_detect.py`): same-cadence or unhandled combinations fall
/// through to `true`. `fiscal_start` (1=Jan..12=Dec) shifts the
/// year/yearquarter boundary check — a no-op at the default `1`.
pub fn is_opener(
    y: i32,
    m: u8,
    d: u8,
    data_tu: TimeUnit,
    label_tu: TimeUnit,
    fiscal_start: u8,
) -> bool {
    match label_tu {
        TimeUnit::Year => {
            let year_open = opens_fiscal_period(m, 12, fiscal_start);
            if matches!(data_tu, TimeUnit::YearWeek | TimeUnit::YearMonthDate) {
                year_open && d <= 7
            } else {
                year_open && d == 1
            }
        }
        TimeUnit::YearQuarter => {
            let quarter_open = opens_fiscal_period(m, 3, fiscal_start);
            match data_tu {
                TimeUnit::YearWeek => quarter_open && d <= 7,
                _ => quarter_open && d == 1,
            }
        }
        TimeUnit::YearMonth => match data_tu {
            TimeUnit::YearWeek => d <= 7,
            TimeUnit::YearMonthDate => d == 1,
            _ => true,
        },
        TimeUnit::YearWeek => data_tu != TimeUnit::YearMonthDate || weekday(y, m, d) == 0,
        TimeUnit::YearMonthDate => true,
    }
}

/// Return every domain index that opens a `label_tu` period, deduplicated to
/// one index per period (first occurrence wins — mirrors `build_temporal_labels`'
/// own dedup, factored out so the fit test and the label builder agree on
/// exactly which ticks are "the opener set").
pub fn openers_at(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    label_tu: TimeUnit,
    year_step: i32,
    fiscal_start: u8,
) -> Vec<usize> {
    let mut out = Vec::new();
    let mut prev_key: Option<(i32, u16)> = None;
    for (idx, &(y, m, d)) in dates.iter().enumerate() {
        if !is_opener(y, m, d, data_tu, label_tu, fiscal_start) || y % year_step != 0 {
            continue;
        }
        let key = opener_key(y, m, d, label_tu);
        if prev_key == Some(key) {
            continue;
        }
        prev_key = Some(key);
        out.push(idx);
    }
    out
}

/// True when the date at `(y, m, d)` sits on a native Vega calendar tick for
/// `format_tu` — used only to decide whether the trailing edge of a flushed
/// axis reserves its full label width (mirrors `_is_calendar_tick`).
fn is_calendar_tick(
    y: i32,
    m: u8,
    d: u8,
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    fiscal_start: u8,
) -> bool {
    match format_tu {
        TimeUnit::Year => d == 1 && opens_fiscal_period(m, 12, fiscal_start),
        TimeUnit::YearQuarter => d == 1 && opens_fiscal_period(m, 3, fiscal_start),
        TimeUnit::YearMonth => d == 1,
        TimeUnit::YearWeek => weekday(y, m, d) == 0,
        TimeUnit::YearMonthDate => format_tu == data_tu,
    }
}

/// Rendered width (px) of the label's own row 1 at `dates[pos]` in
/// `format_tu`'s vocabulary — port of `_cadence_token_width`
/// (`time_unit_detect.py:235-284`). `yearmonth`/`yearquarter` return row 1
/// ALONE: their row 2 (the stacked year-context line) paints as a separate
/// text line and is checked as its own, independent clearance by
/// [`year_row_width`]/`pair_clears`, never folded into this width via
/// `max()`. `yearmonthdate` still folds its row 2 in here — production
/// leaves that grain unsplit too (`time_unit_detect.py:260-284`, an explicit
/// `max()` with its own docstring: the day path's row 2 is a three-way shape
/// `_pair_clears` has no independent check for). `yearweek` folds its row 2
/// here too, but production does NOT: `time_unit_detect.py:258-259` measures
/// `W%V` alone, no `max()`, no row 2 — a pre-existing over-reservation on
/// this grain (the old `label_token_width` folded identically), not
/// introduced here and not fixed here.
pub fn cadence_token_width(
    dates: &[(i32, u8, u8)],
    pos: usize,
    format_tu: TimeUnit,
    is_first: bool,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<f64, String> {
    let (y, m, d) = dates[pos];
    let (row1, row2) = label_rows(y, m, d, format_tu, is_first, fiscal_start, authored)?;
    let w1 = measure(&row1)?;
    match format_tu {
        TimeUnit::YearMonth | TimeUnit::YearQuarter => Ok(w1),
        _ => {
            // `yearweek`/`yearmonthdate`: see the doc comment above.
            let w2 = if row2.is_empty() { 0.0 } else { measure(&row2)? };
            Ok(w1.max(w2))
        }
    }
}

/// Rendered width (px) of the stacked year-context row at `dates[pos]`, or
/// `None` when this tick doesn't carry one — port of `_year_row_width`,
/// gated exactly the way `_pair_clears` gates it (`format_tu` stacks a year
/// row at all only for `yearmonth`/`yearquarter`; even then, only some of
/// their ticks carry it — `format_label`'s row 2 is already empty on the
/// ticks that don't).
fn year_row_width(
    dates: &[(i32, u8, u8)],
    pos: usize,
    format_tu: TimeUnit,
    is_first: bool,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<Option<f64>, String> {
    if !matches!(format_tu, TimeUnit::YearMonth | TimeUnit::YearQuarter) {
        return Ok(None);
    }
    let (y, m, d) = dates[pos];
    let (_, row2) = label_rows(y, m, d, format_tu, is_first, fiscal_start, authored)?;
    if row2.is_empty() {
        Ok(None)
    } else {
        Ok(Some(measure(&row2)?))
    }
}

/// How far labels `wi` and `wj` wide at domain indices `i < j` reach toward
/// each other: half of each, except a genuinely flushed domain edge, which
/// reaches its full width (`text-anchor: start`/`end` doubles its reach from
/// the edge instead of centering). The first date is flushed on a flushed
/// axis; the last date only where it stands on a calendar tick of `format_tu`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pair_reach(
    i: usize,
    j: usize,
    wi: f64,
    wj: f64,
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    edge_labels_flushed: bool,
    fiscal_start: u8,
) -> f64 {
    let left_flush = edge_labels_flushed && i == 0;
    let (yj, mj, dj) = dates[j];
    let right_flush = edge_labels_flushed
        && j == dates.len() - 1
        && is_calendar_tick(yj, mj, dj, data_tu, format_tu, fiscal_start);
    let reach = |width: f64, flush: bool| if flush { width } else { width / 2.0 };
    reach(wi, left_flush) + reach(wj, right_flush)
}

/// True when labeled buckets at `labeled[a]`/`labeled[b]` (domain indices
/// `i < j`) sit at least [`TEMPORAL_LABEL_GAP_PX`] apart. Port of `_pair_clears`:
/// clearance is `(j - i) * band` against each side's [`pair_reach`]. Row 1
/// and the stacked year row are two independent clearances, not one
/// `max()`'d width (`_pair_clears:359-366`): row 1 of one tick can only ever
/// collide with row 1 of its neighbor; the year row only with a
/// neighbor's year row, and only when both ticks actually carry one.
fn pair_clears(
    labeled_pos_i: usize,
    i: usize,
    j: usize,
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    band: f64,
    edge_labels_flushed: bool,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<bool, String> {
    let is_first_i = labeled_pos_i == 0;
    let clearance = (j - i) as f64 * band;
    let reach = |wi, wj| pair_reach(i, j, wi, wj, dates, data_tu, format_tu, edge_labels_flushed, fiscal_start);

    let wi = cadence_token_width(dates, i, format_tu, is_first_i, fiscal_start, authored, measure)?;
    let wj = cadence_token_width(dates, j, format_tu, false, fiscal_start, authored, measure)?;
    if reach(wi, wj) + TEMPORAL_LABEL_GAP_PX > clearance {
        return Ok(false);
    }

    let year_row_i = year_row_width(dates, i, format_tu, is_first_i, fiscal_start, authored, measure)?;
    let year_row_j = year_row_width(dates, j, format_tu, false, fiscal_start, authored, measure)?;
    if let (Some(year_row_i), Some(year_row_j)) = (year_row_i, year_row_j) {
        if reach(year_row_i, year_row_j) + TEMPORAL_LABEL_GAP_PX > clearance {
            return Ok(false);
        }
    }

    Ok(true)
}

/// True when every consecutive pair of `labeled` positions clears the gap
/// (port of `temporal_visibility_fits`).
pub(crate) fn visibility_fits(
    labeled: &[usize],
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    band: f64,
    edge_labels_flushed: bool,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<bool, String> {
    if labeled.len() < 2 {
        return Ok(true);
    }
    for pos in 0..labeled.len() - 1 {
        if !pair_clears(
            pos,
            labeled[pos],
            labeled[pos + 1],
            dates,
            data_tu,
            format_tu,
            band,
            edge_labels_flushed,
            fiscal_start,
            authored,
            measure,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Visibility coarsening once `format_tu` is fixed at a bucketed calendar
/// grain: [`resolve_visibility_loop`]'s ladder, with the vocabulary promoted
/// to the bare year at year cadence (`_temporal_layout`'s
/// `promoted_format_time_unit`). Returns `(format_tu, visibility_tu)`; tilt
/// and parity handle the remainder in production and are out of scope here.
fn resolve_visibility(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    band: f64,
    edge_labels_flushed: bool,
    fiscal_start: u8,
    skip: bool,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<(TimeUnit, TimeUnit, i32), String> {
    let (visibility_tu, year_step, _fits) = resolve_visibility_loop(
        dates,
        data_tu,
        format_tu,
        band,
        edge_labels_flushed,
        fiscal_start,
        skip,
        authored,
        measure,
    )?;
    let promoted = if visibility_tu == TimeUnit::Year { TimeUnit::Year } else { format_tu };
    Ok((promoted, visibility_tu, year_step))
}

/// Resolve `(format_tu, visibility_tu)` from the data grain and measured
/// label widths. Port of `_temporal_layout`'s bucketed-calendar branches.
///
/// An authored `axis_x.labels.time_unit` pins `format_tu` outright and skips
/// the day/week native/Monday-rung candidates below (production only tries
/// those when `axis.labels.time_unit in (None, "auto")`) — but it does
/// **not** skip [`resolve_visibility`]'s coarsening: production always runs
/// `resolve_temporal_label_visibility` on whatever `format_tu` it lands on,
/// authored or not (`_temporal_layout`'s generic bucketed branch has no
/// "authored, so skip" gate). An authored `yearmonthdate` format on a domain
/// too wide for daily labels still thins to month openers — it just never
/// gets promoted to `yearweek`/`yearmonth` text. `skip` is the axis's
/// `labels.overlap.skip`: the ladder steps coarser only under it.
///
/// An authored time format (`authored`) replaces the text and skips the same
/// native/Monday-rung candidates (`authored_format is None` gates both
/// branches), so day/week data enters the ladder at its own grain.
///
/// Without an authored format, weekly/daily data first tries its own native
/// cadence flat (every bucket labeled). When the axis is `bucket_aligned`, or
/// `continuous_temporal` over daily data (`_label_overlap.py:570-573`), that
/// check is [`submonth_candidate_fits`] (day and context rows clear apart)
/// and daily also tries a Monday-only rung (`:576-598`); otherwise it is one
/// gapped width per label. Neither is a coarsening *step*: they're read
/// as-is, only promoting to `yearmonth` when the domain spans ≥2 months.
/// [`resolve_visibility`]'s `pair_clears` carries [`TEMPORAL_LABEL_GAP_PX`] instead.
///
/// `bucket_aligned` mirrors production's `bucket_aligned_temporal` flag
/// (`curve == "step"`, `_cartesian.py:503`): bar's discrete/ordinal x-scale
/// always passes `true`; line/area pass `false` for every curve this Rust
/// port supports, since it never emits `step`.
///
/// `continuous_temporal` mirrors `vl_type == "temporal"`
/// (`_cartesian.py:505`, `bar.py:987`): line/area's utc-scale axis. It adds
/// the Monday rung to a daily axis and changes what is measured: every
/// calendar bucket between the extremes, whether or not a row falls in it
/// (`enumerated_axis_values`, `time_unit_detect.py:1132`;
/// `_label_overlap.py:539-546`), where an ordinal axis keeps one band per row
/// ([`enumerate_continuous_span`]).
pub fn resolve_label_visibility(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    authored_label_tu: Option<TimeUnit>,
    plot_width: f64,
    edge_labels_flushed: bool,
    bucket_aligned: bool,
    continuous_temporal: bool,
    fiscal_start: u8,
    skip: bool,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<(TimeUnit, TimeUnit, i32), String> {
    let span;
    let dates = if continuous_temporal {
        span = enumerate_continuous_span(dates, data_tu, fiscal_start);
        span.as_slice()
    } else {
        dates
    };
    if dates.len() < 2 {
        let tu = authored_label_tu.unwrap_or(data_tu);
        return Ok((tu, tu, 1));
    }
    let band = plot_width / dates.len() as f64;

    if authored_label_tu.is_none()
        && authored.is_none()
        && matches!(data_tu, TimeUnit::YearWeek | TimeUnit::YearMonthDate)
    {
        if bucket_aligned || (continuous_temporal && data_tu == TimeUnit::YearMonthDate) {
            let candidates: &[TimeUnit] =
                if data_tu == TimeUnit::YearMonthDate { &[TimeUnit::YearMonthDate, TimeUnit::YearWeek] } else { &[TimeUnit::YearWeek] };
            for &candidate in candidates {
                if submonth_candidate_fits(dates, data_tu, candidate, fiscal_start, plot_width, edge_labels_flushed, measure)? {
                    return Ok((candidate, candidate, 1));
                }
            }
        } else {
            // One measured space per label: production's `_fits_flat` over
            // gapped native widths (`_label_overlap.py:620-650`).
            let gap = measure(" ")?;
            let mut gapped = |s: &str| -> Result<f64, String> { Ok(measure(s)? + gap) };
            let native = openers_at(dates, data_tu, data_tu, 1, fiscal_start);
            if visibility_fits(
                &native,
                dates,
                data_tu,
                data_tu,
                band,
                edge_labels_flushed,
                fiscal_start,
                None,
                &mut gapped,
            )? {
                return Ok((data_tu, data_tu, 1));
            }
        }
        let month_openers = openers_at(dates, data_tu, TimeUnit::YearMonth, 1, fiscal_start);
        if month_openers.len() < 2 {
            return Ok((data_tu, data_tu, 1));
        }
        return resolve_visibility(
            dates,
            data_tu,
            TimeUnit::YearMonth,
            band,
            edge_labels_flushed,
            fiscal_start,
            skip,
            None,
            measure,
        );
    }

    let format_tu = authored_label_tu.unwrap_or(data_tu);
    resolve_visibility(
        dates,
        data_tu,
        format_tu,
        band,
        edge_labels_flushed,
        fiscal_start,
        skip,
        authored,
        measure,
    )
}

/// One shared entry point for line/bar/area: measured widths + plot width →
/// the formatted x-axis label sequence.
///
/// `edge_labels_flushed` is `flush_threshold`'s verdict on the axis: `true` only
/// when the author opted into inset end labels (`axis_x.labels.flush: true` or a
/// threshold). A flushed axis's literal first tick sits against the plot's left
/// edge, so that tick reserves its *full* measured width in the fit test rather
/// than half; a centered axis reserves half.
/// Returns the label sequence plus the visibility grain the ladder settled
/// on — `visibility_tu != data_tu` is production's "labels grew sparser than
/// buckets" fact (`visibility_thinned` / `label_tick_cadence` in
/// type_inference.py), which the bar family reads to restore its tick marks;
/// a `year_step` above 1 (every 5th/10th year) is the same fact at `year` grain.
pub fn resolve_temporal_labels(
    domain: &Dates,
    data_tu: TimeUnit,
    authored_label_tu: Option<TimeUnit>,
    plot_width: f64,
    edge_labels_flushed: bool,
    bucket_aligned: bool,
    continuous_temporal: bool,
    fiscal_start: u8,
    skip: bool,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<(Vec<TemporalLabel>, TimeUnit, i32), String> {
    let dates = domain.civils();
    let (format_tu, visibility_tu, year_step) = resolve_label_visibility(
        &dates,
        data_tu,
        authored_label_tu,
        plot_width,
        edge_labels_flushed,
        bucket_aligned,
        continuous_temporal,
        fiscal_start,
        skip,
        authored,
        measure,
    )?;
    Ok((
        build_temporal_labels(domain, data_tu, format_tu, visibility_tu, year_step, fiscal_start, authored)?,
        visibility_tu,
        year_step,
    ))
}

// ── Vega-arm overlap remedies (L1-L5) ───────────────────────────────────────
//
// The functions above (`resolve_label_visibility`/`resolve_temporal_labels`)
// stay untouched — they are what the legacy margin arm and bar's bucketed
// axis call, and both must keep drawing every label with no thinning
// (AGENTS.md: "the legacy margin arms draw every label"). Everything below
// is additive, called only from line/area's fit and rail-concat arms.

/// L2: fold a two-row temporal label onto one row for a steep tilt
/// (`abs(angle) >= 90`) — port of `_day_number_label`/`_year_context_row`
/// with `inline=True`. Day/week labels put the day number first
/// (`"1 Jan'24"`); month/quarter labels put the year context first
/// (`"2024 Jan"`, `"2024 Q1"`). A label with no context row (row2 empty,
/// e.g. an inner tick, or the bare `year` vocabulary) is returned as-is.
pub fn inline_label(label: &TemporalLabel, format_tu: TimeUnit) -> String {
    if label.row2.is_empty() {
        return label.row1.clone();
    }
    match format_tu {
        TimeUnit::YearWeek | TimeUnit::YearMonthDate => format!("{} {}", label.row1, label.row2),
        _ => format!("{} {}", label.row2, label.row1),
    }
}

/// Production's `steep_tilt`: an authored angle of 90 degrees or more.
pub fn is_steep_tilt(angle: f64) -> bool {
    angle.abs() >= 90.0
}

/// A steep authored angle flows each label's context row inline on one row.
pub fn fold_steep(labels: Vec<TemporalLabel>, angle: Option<f64>, format_tu: TimeUnit) -> Vec<TemporalLabel> {
    if !angle.is_some_and(is_steep_tilt) {
        return labels;
    }
    labels.into_iter().map(|l| TemporalLabel { row1: inline_label(&l, format_tu), row2: String::new(), ..l }).collect()
}

/// What decides whether a continuous axis whose calendar grain was dropped labels by the curated ladder
/// (`keeps_dropped_grain_ladder`): it must have dropped the grain for the scaffold budget (`calendar_fill`: the
/// law's fill grain is still a calendar one), and name none of its own ticks.
#[derive(Debug, Clone, Copy, Default)]
pub struct DroppedGrain {
    pub calendar_fill: bool,
    /// An authored `ticks.time_unit` or `ticks.count`.
    pub cadence: bool,
    /// An authored time `labels.format`.
    pub time_format: bool,
    /// The axis keeps a clock plan.
    pub clock: bool,
    /// `labels.time_unit: none`.
    pub label_unit_none: bool,
    /// An authored `labels.angle`.
    pub angle: bool,
    /// An authored continuous domain.
    pub authored_domain: bool,
}

impl DroppedGrain {
    pub fn keeps_ladder(self) -> bool {
        self.calendar_fill
            && !(self.cadence || self.time_format || self.clock || self.label_unit_none || self.angle || self.authored_domain)
    }
}

/// Where the curated ladder's label `index`, opening at `day`, ticks a continuous axis over `(lo, hi)`: its day and
/// fraction. The ladder's first label is `enumerate_continuous_span`'s floored opener, which sits before the domain
/// minimum when the data starts mid-bucket; its clearance to its neighbor was judged at the left edge, so it
/// pins there. Any other label off the domain has no tick.
pub fn ladder_tick(index: usize, day: f64, (lo, hi): (f64, f64)) -> Option<(f64, f64)> {
    let frac = if hi == lo { 0.5 } else { (day - lo) / (hi - lo) };
    if index == 0 && frac < 0.0 {
        Some((lo, 0.0))
    } else {
        (0.0..=1.0).contains(&frac).then_some((day, frac))
    }
}

/// An authored `labels.expr` rewrites each label's text from the raw band
/// (`datum.value`): one row, no calendar vocabulary. `datum.index` counts the buckets of the axis's ticks: the
/// whole domain, or only the labels the ladder kept.
pub fn rewrite_with_expr(
    labels: Vec<TemporalLabel>,
    domain: &[String],
    expr: &crate::labels_expr::Expr,
    bands: ExprBands,
    env: &crate::labels_expr::EvalEnv,
) -> Result<Vec<TemporalLabel>, String> {
    let count = match bands {
        ExprBands::AllBuckets => domain.len(),
        ExprBands::KeptByLadder => labels.len(),
    };
    labels
        .into_iter()
        .enumerate()
        .map(|(kept, l)| {
            let index = match bands {
                ExprBands::AllBuckets => l.domain_idx,
                ExprBands::KeptByLadder => kept,
            };
            Ok(TemporalLabel { row1: expr.rewrite_band(&domain[l.domain_idx], index, count, env)?, row2: String::new(), ..l })
        })
        .collect()
}

/// The crowding remedies an axis's `labels.overlap` may apply; absent disables both.
#[derive(Deserialize, Clone, Default)]
pub struct LabelOverlap {
    #[serde(default)]
    pub skip: bool,
    #[serde(default)]
    pub tilt: bool,
}

/// Which buckets an authored `labels.expr` rewrites on an ordinal date axis.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExprBands {
    /// Every bucket `values` keeps, ungated: a bar rewrites each bucket's label.
    AllBuckets,
    /// The ticks the cadence ladder keeps: a heatmap collapses `values` to them.
    KeptByLadder,
}

/// The labels an ordinal calendar-grain x paints, as `build_cartesian_x_encoding`
/// and `resolve_axis_x_overlap` decide them: `none` and the time-part grains paint
/// the raw band strings (crowded by `_generic_layout` over the author's format or
/// the time part's vocabulary), an authored `labels.angle` returns before the
/// cadence ladder, and an authored `labels.expr` rewrites the text of `expr_bands`.
pub struct OrdinalDateLabels {
    pub labels: Vec<TemporalLabel>,
    /// The axis ticks under each painted label once its labels grow sparser than its buckets.
    pub ticks_restored: bool,
    /// The tilt the crowding remedies picked; an authored angle wins over it.
    pub angle: Option<f64>,
    /// Vega's `labelOverlap: parity` is asked for: label text only, never ticks.
    pub parity: bool,
    /// The calendar period the labels name once the cadence ladder has stepped up; the data grain for raw labels.
    pub visibility_tu: TimeUnit,
    /// At `year` cadence, only the years divisible by this are labeled.
    pub year_step: i32,
}

#[allow(clippy::too_many_arguments)]
pub fn ordinal_date_labels(
    domain: &Dates,
    data_tu: TimeUnit,
    unit: LabelUnit,
    // The authored axis `labels`: its angle, crowding remedies, tilt ladder, cadence override and kept dates.
    angle: Option<f64>,
    overlap: Option<&LabelOverlap>,
    tilt_increments: Option<&[f64]>,
    time_unit: Option<&str>,
    values: Option<&[Value]>,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
    // The width the cadence ladder measures against, and the chart's own width
    // that the crowding remedies scale by `label_usable_ratio`.
    ladder_w: f64,
    chart_w: f64,
    usable_ratio: Option<f64>,
    expr: Option<&crate::labels_expr::Expr>,
    expr_bands: ExprBands,
    env: &crate::labels_expr::EvalEnv,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
    font_size: f64,
) -> Result<OrdinalDateLabels, String> {
    let skip = overlap.is_some_and(|o| o.skip);
    let (mut labels, ticks_restored, angle, parity, visibility_tu, year_step) = match unit {
        LabelUnit::Raw(_) => {
            let (mut angle, mut parity) = (None, false);
            if let (None, Some(overlap)) = (angle, overlap) {
                let ratio = usable_ratio.ok_or("label_usable_ratio absent (theme required for overlap)")?;
                let gap = measure(" ")?;
                let widths = domain
                    .text
                    .iter()
                    .enumerate()
                    .map(|(i, band)| unit.raw_measure_text(band, domain.date[i], domain.day[i], authored).and_then(|t| measure(&t).map(|w| w + gap)))
                    .collect::<Result<Vec<_>, _>>()?;
                let layout = generic_layout(
                    &widths,
                    chart_w * ratio,
                    overlap.skip,
                    overlap.tilt,
                    tilt_increments,
                    font_size,
                )?;
                (angle, parity) = (Some(layout.angle), layout.parity);
            }
            let labels = domain
                .text
                .iter()
                .enumerate()
                .map(|(domain_idx, band)| TemporalLabel { domain_idx, row1: band.clone(), row2: String::new() })
                .collect();
            (labels, false, angle, parity, data_tu, 1)
        }
        LabelUnit::Calendar(label_tu) if angle.is_some() => {
            let labels = build_temporal_labels(domain, data_tu, label_tu, label_tu, 1, fiscal_start, authored)?;
            (fold_steep(labels, angle, label_tu), label_tu != data_tu, None, false, label_tu, 1)
        }
        LabelUnit::Calendar(label_tu) => {
            let authored_label_tu = time_unit.filter(|u| *u != "auto").map(|_| label_tu);
            let (labels, visibility_tu, year_step) = resolve_temporal_labels(
                domain,
                data_tu,
                authored_label_tu,
                ladder_w,
                // An ordinal axis is never `vl_type == "temporal"`, so
                // `temporal_edge_labels_flushed` is false for it.
                false,
                true, // discrete/ordinal x-scale: bucket-aligned
                false,
                fiscal_start,
                skip,
                authored,
                measure,
            )?;
            (labels, visibility_tu != data_tu || year_step > 1, None, false, visibility_tu, year_step)
        }
    };
    if let Some(expr) = expr {
        labels = match (unit, expr_bands) {
            (_, ExprBands::KeptByLadder) => labels,
            (LabelUnit::Calendar(label_tu), ExprBands::AllBuckets) if label_tu != data_tu => {
                build_temporal_labels(domain, data_tu, label_tu, label_tu, 1, fiscal_start, authored)?
            }
            _ => (0..domain.len())
                .map(|domain_idx| TemporalLabel { domain_idx, row1: String::new(), row2: String::new() })
                .collect(),
        };
        labels = rewrite_with_expr(labels, &domain.text, expr, expr_bands, env)?;
    }
    // An authored `labels.values` blanks the label of every band outside the set.
    if let Some(values) = values {
        let listed: Vec<f64> = values.iter().filter_map(|v| v.as_str().and_then(iso_format_day)).collect();
        labels.retain(|l| domain.day[l.domain_idx].is_none_or(|day| is_listed(Some(&listed), day)));
    }
    Ok(OrdinalDateLabels { labels, ticks_restored, angle, parity, visibility_tu, year_step })
}

/// L1's outcome once a native/bucketed cadence is chosen: whether Vega's
/// parity thinning is requested (`overlap.skip` fired and the flat test
/// failed) and the tilt angle (0 when untilted).
pub struct GenericLayout {
    pub parity: bool,
    pub angle: f64,
    /// `AxisLabelLayout.label_block_height`.
    pub block_height: f64,
    /// The labels measured when every enabled strategy was tried and they
    /// still collide (`AxisLabelLayout.collision_label_count`).
    pub collision: Option<usize>,
}

/// Port of `_generic_layout` (`emitters/_label_overlap.py`): flat first: if
/// `widths` clears `usable_width` (`_fits_flat` — mean-of-adjacent-pair vs
/// band, no flushed-edge doubling), draw every label flat. Otherwise, under
/// `overlap.skip`, halve to alternating labels and retry flat; failing that
/// (or with `overlap.skip` off), under `overlap.tilt` walk the ladder on
/// whatever's still under consideration (halved or full).
pub fn generic_layout(
    widths: &[f64],
    usable_width: f64,
    skip: bool,
    tilt: bool,
    tilt_increments: Option<&[f64]>,
    font_size: f64,
) -> Result<GenericLayout, String> {
    if widths.is_empty() {
        return Ok(GenericLayout { parity: false, angle: 0.0, block_height: font_size, collision: None });
    }
    let band0 = usable_width / widths.len() as f64;
    if crate::plot::tilt::fits_flat(widths, band0) {
        return Ok(GenericLayout { parity: false, angle: 0.0, block_height: font_size, collision: None });
    }
    let mut parity = false;
    let mut considered: Vec<f64> = widths.to_vec();
    if skip {
        parity = true;
        let halved: Vec<f64> = widths.iter().step_by(2).copied().collect();
        let band1 = usable_width / halved.len().max(1) as f64;
        if crate::plot::tilt::fits_flat(&halved, band1) {
            return Ok(GenericLayout { parity, angle: 0.0, block_height: font_size, collision: None });
        }
        considered = halved;
    }
    if tilt {
        let increments = tilt_increments
            .ok_or("line: labels.tilt_increments absent (theme required for overlap.tilt)")?;
        let band = usable_width / considered.len().max(1) as f64;
        let tilt = crate::plot::tilt::pick_tilt(&considered, band, increments, font_size);
        return Ok(GenericLayout {
            parity,
            angle: tilt.angle,
            block_height: tilt.block_height,
            collision: (!tilt.fits).then_some(considered.len()),
        });
    }
    Ok(GenericLayout { parity, angle: 0.0, block_height: font_size, collision: Some(considered.len()) })
}

/// L4: the bucketed cadence ladder LOOPS — port of
/// `resolve_temporal_label_visibility`. Steps `next_coarser` repeatedly
/// (only when `allow_skip`, mirroring production's `overlap.skip` gate on
/// the loop itself — coarsening the label set is its own kind of thinning)
/// until a rung's own openers clear each other, preferring the finest rung
/// whose average spacing lands within [`SPARSE_CEILING_PX`] but accepting a
/// sparser clearing rung over none at all. Returns `(visibility_tu, fits)`.
pub fn resolve_visibility_loop(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    band: f64,
    edge_labels_flushed: bool,
    fiscal_start: u8,
    allow_skip: bool,
    authored: Option<AuthoredTimeFormat>,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<(TimeUnit, i32, bool), String> {
    walk_label_cadence_ladder(dates, data_tu, format_tu, band, fiscal_start, allow_skip, &mut |labeled, vocab_tu| {
        visibility_fits(
            labeled,
            dates,
            data_tu,
            vocab_tu,
            band,
            edge_labels_flushed,
            fiscal_start,
            authored,
            measure,
        )
    })
}

/// `walk_label_cadence_ladder` (`time_unit_detect.py`): walks the label
/// cadence from `format_tu` coarser until `fits(labeled, vocab_tu)` clears,
/// preferring the finest rung no sparser than [`SPARSE_CEILING_PX`]. At
/// `year` cadence the clearance test itself uses the bare-year vocabulary
/// (every visible tick is a January, so measuring the ORIGINAL format_tu's
/// two-row shape there would test text nothing draws); every other rung keeps
/// `format_tu`. Direction-agnostic: the horizontal axis measures widths, the
/// vertical one heights.
pub fn walk_label_cadence_ladder<E>(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    band: f64,
    fiscal_start: u8,
    allow_skip: bool,
    fits: &mut dyn FnMut(&[usize], TimeUnit) -> Result<bool, E>,
) -> Result<(TimeUnit, i32, bool), E> {
    let mut unit = format_tu;
    let mut sparse_fit: Option<TimeUnit> = None;
    loop {
        let labeled = openers_at(dates, data_tu, unit, 1, fiscal_start);
        let vocab_tu = if unit == TimeUnit::Year { TimeUnit::Year } else { format_tu };
        if fits(&labeled, vocab_tu)? {
            let spacing = if labeled.len() >= 2 {
                band * (labeled[labeled.len() - 1] - labeled[0]) as f64 / (labeled.len() - 1) as f64
            } else {
                0.0
            };
            if spacing <= SPARSE_CEILING_PX {
                return Ok((unit, 1, true));
            }
            if sparse_fit.is_none() {
                sparse_fit = Some(unit);
            }
        }
        let next_unit = if allow_skip { next_coarser(unit) } else { None };
        let Some(next_unit) = next_unit else {
            return match sparse_fit {
                Some(u) => Ok((u, 1, true)),
                None => year_step_rung(dates, data_tu, unit, fiscal_start, allow_skip, fits),
            };
        };
        let next_labeled = openers_at(dates, data_tu, next_unit, 1, fiscal_start);
        if next_labeled.len() < 2 {
            return match sparse_fit {
                Some(u) => Ok((u, 1, true)),
                None => year_step_rung(dates, data_tu, unit, fiscal_start, allow_skip, fits),
            };
        }
        unit = next_unit;
    }
}

/// Calendar-year steps a dense year axis climbs after every year's label has
/// failed to clear: readers group on multiples of 5 and 10, so a step keeps
/// only the years divisible by it, trying each coarser round step before any tilt.
pub const YEAR_STEPS: [i32; 5] = [5, 10, 25, 50, 100];

/// The rung past the last grain: at `year` cadence, label only the years that
/// are multiples of each round step in turn (5 up to 100). `(unit, 1, false)` when even 100 collides.
fn year_step_rung<E>(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    unit: TimeUnit,
    fiscal_start: u8,
    allow_skip: bool,
    fits: &mut dyn FnMut(&[usize], TimeUnit) -> Result<bool, E>,
) -> Result<(TimeUnit, i32, bool), E> {
    if allow_skip && unit == TimeUnit::Year {
        for step in YEAR_STEPS {
            let labeled = openers_at(dates, data_tu, unit, step, fiscal_start);
            if labeled.len() >= 2 && fits(&labeled, unit)? {
                return Ok((unit, step, true));
            }
        }
    }
    Ok((unit, 1, false))
}

/// The tick label of a date measure (`_DATE_TICK_LABEL_EXPR`): the coarsest boundary the tick sits on, `2026` on a
/// January 1, `Feb` on any other month start, `Feb 9` mid-month.
pub fn date_tick_label(day: i64) -> Result<String, String> {
    let (y, m, d) = d3rs::calendar::civil_from_days(day);
    Ok(if d != 1 {
        format!("{} {d}", month_abbr(m)?)
    } else if m != 1 {
        month_abbr(m)?
    } else {
        y.to_string()
    })
}

/// The board time locale's short month name (`%b`).
pub fn month_abbr(m: u8) -> Result<String, String> {
    Ok(::bind::time_locale::active_time_locale()?.short_months[(m - 1) as usize].clone())
}

/// L5: `labels.time_unit: "none"` disables dbt charts' smart labelExpr —
/// production emits no `labelExpr`/`values`, so Vega falls back to its own
/// per-timeUnit default single-row format (`type_inference.py:256`; probe-
/// pinned in `test_vl_probe.py::vl_default_temporal_format_by_grain`). Every
/// bucket keeps a label (no cadence coarsening — visibility stays at
/// `data_tu`).
pub fn vl_default_format(y: i32, m: u8, d: u8, tu: TimeUnit) -> Result<String, String> {
    match tu {
        TimeUnit::Year => Ok(format!("{y:04}")),
        TimeUnit::YearQuarter => display_text::language::tr(
            "time.year_quarter",
            None,
            &[("year", &format!("{y:04}")), ("n", &((m - 1) / 3 + 1).to_string())],
        ),
        TimeUnit::YearMonth => Ok(format!("{} {y:04}", month_abbr(m)?)),
        TimeUnit::YearMonthDate => Ok(format!("{} {d:02}, {y:04}", month_abbr(m)?)),
        // A week bucket starts on a Sunday, and Vega-Lite names it `%Y W%U`.
        TimeUnit::YearWeek => {
            let day = days_from_civil(y, m, d);
            let (y, m, d) = civil_from_days(day - (day + 4).rem_euclid(7));
            Ok(AuthoredTimeFormat::parse("vega-lite", Some("%Y W%U"))?.expect("%Y W%U is a time format").text(y, m, d))
        }
    }
}

/// The single row Vega paints at a date on a `labels.time_unit: none` axis:
/// the author's format, else the grain's own [`vl_default_format`].
pub fn none_label_text(y: i32, m: u8, d: u8, tu: TimeUnit, authored: Option<AuthoredTimeFormat>) -> Result<String, String> {
    match authored {
        Some(fmt) => Ok(fmt.text(y, m, d)),
        None => vl_default_format(y, m, d, tu),
    }
}

/// The labels of a `labels.time_unit: none` bucketed axis on Vega's interval
/// ticks: no `labelExpr`, so every tick speaks in [`none_label_text`], an
/// empty bucket's included. `TemporalLabel.domain_idx` indexes `tick_days`.
pub fn none_tick_labels(
    tick_days: &[i64],
    data_tu: TimeUnit,
    authored: Option<AuthoredTimeFormat>,
) -> Result<Vec<TemporalLabel>, String> {
    tick_days
        .iter()
        .enumerate()
        .map(|(domain_idx, &day)| {
            let (y, m, d) = civil_from_days(day);
            Ok(TemporalLabel { domain_idx, row1: none_label_text(y, m, d, data_tu, authored)?, row2: String::new() })
        })
        .collect()
}

/// A formatted two-row x-axis label.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TemporalLabel {
    /// 0-based index into the x domain at which this label is placed.
    pub domain_idx: usize,
    /// Primary label row (always non-empty for visible ticks).
    pub row1: String,
    /// Context row — year or "Mon'YY" anchor, empty for inner ticks.
    pub row2: String,
}

impl TemporalLabel {
    /// The lines the label paints on: its two rows, or the lines an authored `labels.expr` returned (which has no
    /// context row).
    pub fn rows(&self) -> usize {
        if self.row2.is_empty() { crate::text::line_count(&self.row1) } else { 2 }
    }
}

/// Build the label sequence for a temporal x-axis.
///
/// Returns one `TemporalLabel` per opener position in `domain` at
/// `visibility_tu` (see [`resolve_label_visibility`] for why visibility and
/// text format are separate grains). Domain entries that are not openers at
/// `visibility_tu` are silently skipped (no label emitted at those x
/// positions); the ones that survive are rendered in `format_tu`'s
/// vocabulary — a label names the tick it sits on, never the coarser
/// interval `visibility_tu` may have stepped to. `year_step` keeps only the
/// years divisible by it (1 keeps every year).
pub fn build_temporal_labels(
    domain: &Dates,
    data_tu: TimeUnit,
    format_tu: TimeUnit,
    visibility_tu: TimeUnit,
    year_step: i32,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
) -> Result<Vec<TemporalLabel>, String> {
    // Keep each date's real position in `domain` — entries that name no date
    // are dropped, but `TemporalLabel.domain_idx` must still name the original
    // domain slot, not a position in the filtered-down date list.
    let dated = domain.dated();
    let dates: Vec<(i32, u8, u8)> = dated.iter().map(|&(_, d)| d).collect();
    let openers = openers_at(&dates, data_tu, visibility_tu, year_step, fiscal_start);
    label_openers(&dated, &dates, &openers, format_tu, fiscal_start, authored)
}

pub fn label_openers(
    dated: &[(usize, (i32, u8, u8))],
    dates: &[(i32, u8, u8)],
    openers: &[usize],
    format_tu: TimeUnit,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
) -> Result<Vec<TemporalLabel>, String> {
    let anchor = chronological_first(dates, openers);
    openers
        .iter()
        .enumerate()
        .map(|(pos, &p)| {
            let (domain_idx, (y, m, d)) = dated[p];
            let (row1, row2) = label_rows(y, m, d, format_tu, pos == anchor, fiscal_start, authored)?;
            Ok(TemporalLabel { domain_idx, row1, row2 })
        })
        .collect()
}

/// Position within `labeled` of the earliest date: the tick that carries the
/// year-context row, wherever a descending domain paints it.
pub fn chronological_first(dates: &[(i32, u8, u8)], labeled: &[usize]) -> usize {
    (0..labeled.len()).min_by_key(|&k| dates[labeled[k]]).unwrap_or(0)
}

/// Deduplication key for a cadence opener. Only the bucketed grains
/// (`year`/`yearquarter`/`yearmonth`) collapse multiple data points into one
/// period — `yearweek`/`yearmonthdate` are the finest grains this module
/// ever labels at, so every date that opens one is its own period (a week's
/// worth of daily data collapsing to a single Monday would be a second,
/// unwanted coarsening step hiding inside "dedup").
fn opener_key(year: i32, month: u8, day: u8, label_tu: TimeUnit) -> (i32, u16) {
    match label_tu {
        TimeUnit::Year => (year, 0),
        TimeUnit::YearQuarter => (year, (month - 1) as u16 / 3),
        TimeUnit::YearMonth => (year, month as u16),
        TimeUnit::YearWeek | TimeUnit::YearMonthDate => (year, month as u16 * 100 + day as u16),
    }
}

/// The rows one tick paints: the author's own format on one row (no stacked
/// context row — `cadence_label_text`, `_authored_format_label`), else
/// [`format_label`]'s per-grain vocabulary.
pub fn label_rows(
    year: i32,
    month: u8,
    day: u8,
    label_tu: TimeUnit,
    is_first: bool,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
) -> Result<(String, String), String> {
    match authored {
        Some(format) => Ok((format.text(year, month, day), String::new())),
        None => format_label(year, month, day, label_tu, is_first, fiscal_start),
    }
}

/// Format a single cadence-opener date into (row1, row2).
///
/// Matches the production label vocabulary described in `time_unit_detect.py`:
/// - `year`:         ("2024", "")
/// - `yearquarter`:  ("Q1",   "2024" at anchor/yr-start, else "")
/// - `yearmonth`:    ("Jan",  "2024" at anchor/Jan, else "")
/// - `yearweek`/`yearmonthdate`:
///                   (day_of_month, "Jan'24" at anchor/yr-start opener,
///                                  "Jan" at other month openers, else "")
pub fn format_label(
    year: i32,
    month: u8,
    day: u8,
    label_tu: TimeUnit,
    is_first: bool,
    fiscal_start: u8,
) -> Result<(String, String), String> {
    // Mirrors `_fiscal_month_is_year_start`: true when `month` falls in the
    // fiscal year's first month. A no-op at the default `fiscal_start == 1`.
    let is_year_start = opens_fiscal_period(month, 12, fiscal_start);
    let year2 = year % 100;

    Ok(match label_tu {
        TimeUnit::Year => (format!("{year:04}"), String::new()),

        TimeUnit::YearQuarter => {
            // Mirrors `_quarter_label`'s `_fiscal_month_expr`: shift the
            // 0-indexed calendar month so 0 lines up with `fiscal_start`.
            let offset = fiscal_start as i32 - 1;
            let fiscal_month = (month as i32 - 1 - offset).rem_euclid(12);
            let q = fiscal_month / 3 + 1;
            let row1 = display_text::language::tr("time.quarter", None, &[("n", &q.to_string())])?;
            let row2 = if is_first || is_year_start {
                format!("{year:04}")
            } else {
                String::new()
            };
            (row1, row2)
        }

        TimeUnit::YearMonth => {
            let row1 = month_abbr(month)?;
            let row2 = if is_first || is_year_start {
                format!("{year:04}")
            } else {
                String::new()
            };
            (row1, row2)
        }

        TimeUnit::YearWeek | TimeUnit::YearMonthDate => {
            let row1 = format!("{day}");
            // Row 2: "Mon'YY" at anchor or (month-opener AND year-start), "Mon" at other month openers
            let opens_month = match label_tu {
                TimeUnit::YearWeek => day <= 7,
                _ => day == 1,
            };
            let row2 = if is_first || (opens_month && is_year_start) {
                // Anchor or fiscal-year-opening month opener: "Jan'24"
                let mon = month_abbr(month)?;
                format!("{mon}'{year2:02}")
            } else if opens_month {
                // Other month openers: bare month name
                month_abbr(month)?
            } else {
                String::new()
            };
            (row1, row2)
        }
    })
}

/// Port of `_submonth_candidate_indices` (`_label_overlap.py:254-259`): the
/// buckets a daily axis labels at the weekly candidate are its Mondays.
pub fn submonth_candidate_indices(dates: &[(i32, u8, u8)], data_tu: TimeUnit, candidate: TimeUnit) -> Vec<usize> {
    if data_tu == TimeUnit::YearMonthDate && candidate == TimeUnit::YearWeek {
        (0..dates.len()).filter(|&i| weekday(dates[i].0, dates[i].1, dates[i].2) == 0).collect()
    } else {
        (0..dates.len()).collect()
    }
}

/// Port of `_submonth_candidate_fits` (`_label_overlap.py:262-297`): whether
/// `candidate`'s labels over daily/weekly `dates` clear each other. Each of
/// the day-number row and the context row is its own clearance, so a row's
/// neighbors only compete with each other; the clearance between two labels
/// is the calendar distance of their indices times the per-bucket band, and
/// a pair needs its [`pair_reach`] plus one gap.
pub fn submonth_candidate_fits(
    dates: &[(i32, u8, u8)],
    data_tu: TimeUnit,
    candidate: TimeUnit,
    fiscal_start: u8,
    usable_width: f64,
    edge_labels_flushed: bool,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<bool, String> {
    let indices = submonth_candidate_indices(dates, data_tu, candidate);
    if indices.is_empty() {
        return Ok(false);
    }
    let band = usable_width / dates.len() as f64;
    let space = measure(" ")?;
    let mut day_row: Vec<(usize, String)> = Vec::with_capacity(indices.len());
    let mut context_row: Vec<(usize, String)> = Vec::new();
    for (position, &index) in indices.iter().enumerate() {
        let (y, m, d) = dates[index];
        let (day, context) = format_label(y, m, d, candidate, position == 0, fiscal_start)?;
        day_row.push((index, day));
        if !context.is_empty() {
            context_row.push((index, context));
        }
    }
    for (row, gap) in [
        (day_row, LABEL_GAP_SPACES_NUMERIC * space),
        (context_row, LABEL_GAP_SPACES * space),
    ] {
        for pair in row.windows(2) {
            let (&(i, ref left), &(j, ref right)) = (&pair[0], &pair[1]);
            let (wi, wj) = (measure(left)?, measure(right)?);
            let reach = pair_reach(i, j, wi, wj, dates, data_tu, candidate, edge_labels_flushed, fiscal_start);
            if reach + gap > (j - i) as f64 * band {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the label at `day` is one an authored `labels.values` (read into `listed`, in days) keeps; every label is
/// kept where none is authored.
pub fn is_listed(listed: Option<&[f64]>, day: f64) -> bool {
    listed.is_none_or(|days| days.iter().any(|d| (d - day).abs() < 1e-9))
}

/// A date as `datetime.fromisoformat` reads it, in days: the extended form
/// [`date_text_day`] reads, the basic `YYYYMMDD`, or an ISO week date.
pub fn iso_format_day(text: &str) -> Option<f64> {
    if let Some(day) = ::bind::time_axis::date_text_day(text) {
        return Some(day);
    }
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<i64>().ok()).flatten();
    if text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit()) {
        let (y, m, d) = (digits(&text[..4])?, digits(&text[4..6])?, digits(&text[6..])?);
        return ::bind::time_axis::parse_iso_date(&format!("{y:04}-{m:02}-{d:02}")).map(|(y, m, d)| days_from_civil(y, m, d) as f64);
    }
    let rest = text.replace('-', "");
    let (year, week, day) = (digits(rest.get(..4)?)?, digits(rest.get(5..7)?)?, rest.get(7..8).map_or(Some(1), digits)?);
    if rest.get(4..5)? != "W" {
        return None;
    }
    let jan4 = days_from_civil(year as i32, 1, 4);
    let week1_monday = jan4 - (jan4 + 3).rem_euclid(7);
    Some((week1_monday + (week - 1) * 7 + day - 1) as f64)
}

/// A date band axis read top to bottom: the calendar labels that survive the
/// height-budgeted cadence, and whether that cadence cleared.
pub struct VerticalTemporalLabels {
    pub labels: Vec<TemporalLabel>,
    /// False when even the coarsest rung collides: production then hands the
    /// leftovers to Vega's `labelOverlap: greedy`.
    pub fits: bool,
}

/// `resolve_axis_y_overlap` (`emitters/_label_overlap.py`): the vertical twin
/// of the x cadence for a date-valued band axis. Two adjacent visible labels
/// clear when their band spacing covers half of each text block plus
/// `min_gap`. A block is `font_size` per row: two on the anchor and on a
/// year-opening month/quarter tick, two on every day/week tick, else one;
/// an authored time format paints one row everywhere.
/// `plot_height` is the chart height times `label_usable_ratio`.
pub fn resolve_vertical_temporal_labels(
    domain: &Dates,
    data_tu: TimeUnit,
    plot_height: f64,
    fiscal_start: u8,
    skip: bool,
    font_size: f64,
    min_gap: f64,
    authored: Option<AuthoredTimeFormat>,
) -> Result<VerticalTemporalLabels, String> {
    let dates = domain.civils();
    let band = plot_height / dates.len() as f64;
    let (visibility_tu, year_step, fits) = walk_label_cadence_ladder::<String>(
        &dates,
        data_tu,
        data_tu,
        band,
        fiscal_start,
        skip,
        &mut |labeled, vocab_tu| {
            let anchor = chronological_first(&dates, labeled);
            let heights: Vec<f64> = labeled
                .iter()
                .enumerate()
                .map(|(k, &i)| {
                    let (y, m, d) = dates[i];
                    let rows = match vocab_tu {
                        _ if authored.is_some() => 1,
                        TimeUnit::Year => 1,
                        TimeUnit::YearWeek | TimeUnit::YearMonthDate => 2,
                        _ if k == anchor || is_opener(y, m, d, data_tu, TimeUnit::Year, fiscal_start) => 2,
                        _ => 1,
                    };
                    font_size * rows as f64
                })
                .collect();
            Ok(labeled.windows(2).enumerate().all(|(k, pair)| {
                (pair[1] - pair[0]) as f64 * band >= (heights[k] + heights[k + 1]) / 2.0 + min_gap
            }))
        },
    )?;
    let format_tu = if visibility_tu == TimeUnit::Year { TimeUnit::Year } else { data_tu };
    let labels = build_temporal_labels(domain, data_tu, format_tu, visibility_tu, year_step, fiscal_start, authored)?;
    Ok(VerticalTemporalLabels { labels, fits })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_labels_name_the_coarsest_boundary() {
        let _locale = ::bind::time_locale::en_us_scope();
        let day = |y, m, d| d3rs::calendar::days_from_civil(y, m, d);
        assert_eq!(date_tick_label(day(2026, 1, 1)).unwrap(), "2026");
        assert_eq!(date_tick_label(day(2026, 2, 1)).unwrap(), "Feb");
        assert_eq!(date_tick_label(day(2026, 2, 9)).unwrap(), "Feb 9");
    }

    use d3rs::calendar::civil_from_days;
    use ::bind::time_axis::testing::dates as on_axis;

    fn char_measure(s: &str) -> Result<f64, String> {
        Ok(s.chars().count() as f64 * 7.0)
    }

    fn iso_range(start: (i32, u8, u8), step_days: i64, count: usize) -> Vec<String> {
        (0..count)
            .map(|i| {
                let (y, m, d) = civil_from_days(days_from_civil(start.0, start.1, start.2) + i as i64 * step_days);
                format!("{y:04}-{m:02}-{d:02}")
            })
            .collect()
    }

    fn month_domain(first_year: i32, count: usize) -> Vec<String> {
        (0..count)
            .map(|i| format!("{:04}-{:02}-01", first_year + (i / 12) as i32, i % 12 + 1))
            .collect()
    }

    fn authored(fmt: &str) -> Option<AuthoredTimeFormat<'_>> {
        AuthoredTimeFormat::parse("bar", Some(fmt)).unwrap()
    }

    /// yearmonth cadence: first label gets year row, others only on January.
    #[test]
    fn yearmonth_labels_anchor_and_jan() {
        let _locale = ::bind::time_locale::en_us_scope();
        // Jan 2024 (first) → "Jan" / "2024"
        let (r1, r2) = format_label(2024, 1, 1, TimeUnit::YearMonth, true, 1).unwrap();
        assert_eq!(r1, "Jan");
        assert_eq!(r2, "2024");

        // Feb 2024 (inner) → "Feb" / ""
        let (r1, r2) = format_label(2024, 2, 1, TimeUnit::YearMonth, false, 1).unwrap();
        assert_eq!(r1, "Feb");
        assert_eq!(r2, "");

        // Jan 2025 (year boundary, not first) → "Jan" / "2025"
        let (r1, r2) = format_label(2025, 1, 1, TimeUnit::YearMonth, false, 1).unwrap();
        assert_eq!(r1, "Jan");
        assert_eq!(r2, "2025");
    }

    /// yearquarter cadence: Q labels with year at anchor / Q1.
    #[test]
    fn yearquarter_labels() {
        let (r1, r2) = format_label(2024, 1, 1, TimeUnit::YearQuarter, true, 1).unwrap();
        assert_eq!(r1, "Q1");
        assert_eq!(r2, "2024");

        let (r1, r2) = format_label(2024, 4, 1, TimeUnit::YearQuarter, false, 1).unwrap();
        assert_eq!(r1, "Q2");
        assert_eq!(r2, "");

        let (r1, r2) = format_label(2025, 1, 1, TimeUnit::YearQuarter, false, 1).unwrap();
        assert_eq!(r1, "Q1");
        assert_eq!(r2, "2025");
    }

    /// year cadence: plain year, no row2.
    #[test]
    fn year_labels() {
        let (r1, r2) = format_label(2024, 1, 1, TimeUnit::Year, true, 1).unwrap();
        assert_eq!(r1, "2024");
        assert_eq!(r2, "");
    }

    /// fiscal_year_start_month shifts the quarter boundary: with a fiscal
    /// year starting in March (production's `xaxis-cadence-ladder` board),
    /// March opens Q1, so June/September/December are Q2/Q3/Q4 and January/
    /// February fall in the *previous* fiscal year's Q4. Deleting the
    /// `fiscal_start` shift (falling back to the calendar convention) would
    /// paint every one of these as the plain-calendar quarter instead —
    /// this test goes red under that regression.
    #[test]
    fn yearquarter_labels_honor_fiscal_year_start_month() {
        let fiscal_start = 3; // March

        // March is the fiscal year's first month → Q1, with year row (fiscal
        // year opener, mirrors the `is_first`/year-start OR in production).
        let (r1, r2) = format_label(2024, 3, 1, TimeUnit::YearQuarter, false, fiscal_start).unwrap();
        assert_eq!(r1, "Q1");
        assert_eq!(r2, "2024");

        // June/September/December step through Q2/Q3/Q4.
        let (r1, _) = format_label(2024, 6, 1, TimeUnit::YearQuarter, false, fiscal_start).unwrap();
        assert_eq!(r1, "Q2");
        let (r1, _) = format_label(2024, 9, 1, TimeUnit::YearQuarter, false, fiscal_start).unwrap();
        assert_eq!(r1, "Q3");
        let (r1, _) = format_label(2024, 12, 1, TimeUnit::YearQuarter, false, fiscal_start).unwrap();
        assert_eq!(r1, "Q4");

        // January/February still belong to the fiscal year that opened the
        // previous March — still Q4, and NOT a fiscal year-start month, so
        // no year row.
        let (r1, r2) = format_label(2025, 1, 1, TimeUnit::YearQuarter, false, fiscal_start).unwrap();
        assert_eq!(r1, "Q4");
        assert_eq!(r2, "");
    }

    /// is_opener honors fiscal_year_start_month for both the yearquarter and
    /// year cadences — the same boundary shift `format_label` above pins for
    /// text, here pinned for which domain positions actually open a period.
    #[test]
    fn is_opener_honors_fiscal_year_start_month() {
        let fiscal_start = 3; // March
        assert!(is_opener(2024, 3, 1, TimeUnit::YearMonthDate, TimeUnit::YearQuarter, fiscal_start));
        assert!(!is_opener(2024, 1, 1, TimeUnit::YearMonthDate, TimeUnit::YearQuarter, fiscal_start));
        assert!(is_opener(2024, 3, 1, TimeUnit::YearMonthDate, TimeUnit::Year, fiscal_start));
        assert!(!is_opener(2024, 1, 1, TimeUnit::YearMonthDate, TimeUnit::Year, fiscal_start));
    }

    /// yearmonthdate cadence: day number, two-row at month/year openers.
    #[test]
    fn yearmonthdate_labels_anchor_and_openers() {
        let _locale = ::bind::time_locale::en_us_scope();
        // First label (Jan 1): "1" / "Jan'24"
        let (r1, r2) = format_label(2024, 1, 1, TimeUnit::YearMonthDate, true, 1).unwrap();
        assert_eq!(r1, "1");
        assert_eq!(r2, "Jan'24");

        // Feb 1 (month opener, not year start): "1" / "Feb"
        let (r1, r2) = format_label(2024, 2, 1, TimeUnit::YearMonthDate, false, 1).unwrap();
        assert_eq!(r1, "1");
        assert_eq!(r2, "Feb");

        // Jan 1 2025 (year boundary, not first): "1" / "Jan'25"
        let (r1, r2) = format_label(2025, 1, 1, TimeUnit::YearMonthDate, false, 1).unwrap();
        assert_eq!(r1, "1");
        assert_eq!(r2, "Jan'25");

        // Inner day: "15" / ""
        let (r1, r2) = format_label(2024, 3, 15, TimeUnit::YearMonthDate, false, 1).unwrap();
        assert_eq!(r1, "15");
        assert_eq!(r2, "");
    }

    /// build_temporal_labels produces month-opener labels for daily data.
    #[test]
    fn temporal_labels_daily_at_month_cadence() {
        let _locale = ::bind::time_locale::en_us_scope();
        // 60 daily data points: Jan + Feb 2024
        let domain: Vec<String> = (0..60)
            .map(|i| {
                let m = if i < 31 { 1u8 } else { 2 };
                let d = if i < 31 { i + 1 } else { i - 30 };
                format!("2024-{m:02}-{d:02}")
            })
            .collect();
        let labels = build_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            TimeUnit::YearMonth,
            TimeUnit::YearMonth,
            1,
            1,
            None,
        )
        .unwrap();
        // Should produce: Jan (first, with 2024 context) and Feb
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].row1, "Jan");
        assert_eq!(labels[0].row2, "2024");
        assert_eq!(labels[1].row1, "Feb");
        assert_eq!(labels[1].row2, "");
    }

    /// 52 ISO weekly Mondays from 2025-01-06, at a wide (~1128px) plot: every
    /// week's day number ("6, 3, 3, 7…") does not fit — production coarsens
    /// straight to month openers, Jan..Dec, year on the first label only.
    #[test]
    fn wk_52_coarsens_to_month_openers() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 1, 6), 7, 52);
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearWeek,
            None,
            1128.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        let row1s: Vec<&str> = labels.iter().map(|l| l.row1.as_str()).collect();
        assert_eq!(
            row1s,
            vec![
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"
            ]
        );
        assert_eq!(labels[0].row2, "2025");
        assert!(labels[1..].iter().all(|l| l.row2.is_empty()));
    }

    /// 90 daily points from 2025-01-01 at a half-width (~460px) slot: daily
    /// numbers don't fit, but the Monday rung does — day number stays on row
    /// one, month (or "Jan'25" at the anchor) lands on row two only at each
    /// month-opening Monday.
    #[test]
    fn dy_90_coarsens_to_monday_rung() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 1, 1), 1, 90);
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            None,
            460.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(labels[0].row1, "6");
        assert_eq!(labels[0].row2, "Jan'25");
        let month_context: Vec<&str> =
            labels.iter().filter(|l| !l.row2.is_empty()).map(|l| l.row2.as_str()).collect();
        assert_eq!(month_context, vec!["Jan'25", "Feb", "Mar"]);
        // Every labeled tick is a Monday — day-of-week cadence, not daily.
        for label in &labels {
            let (y, m, d) = on_axis(&domain).civil(label.domain_idx).unwrap();
            assert_eq!(weekday(y, m, d), 0, "{label:?} at {y}-{m}-{d} is not a Monday");
        }
    }

    /// 12 monthly points at a generous width: native monthly cadence already
    /// fits, so no coarsening happens — every month gets its own label.
    #[test]
    fn monthly_data_needs_no_coarsening() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain: Vec<String> = (1u8..=12).map(|m| format!("2024-{m:02}-01")).collect();
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonth,
            None,
            1200.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(labels.len(), 12);
        assert_eq!(labels[0].row1, "Jan");
        assert_eq!(labels[0].row2, "2024");
        assert_eq!(labels[11].row1, "Dec");
        assert_eq!(labels[11].row2, "");
    }

    /// Month labels 21px wide on a 25px band leave 4px between neighbors:
    /// they don't overlap, but they read as one run of text, so the axis
    /// coarsens to quarters. At 29px the 8px gap fits and every month stays.
    #[test]
    fn neighbors_closer_than_the_label_gap_coarsen_the_axis() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain: Vec<String> = (1u8..=12).map(|m| format!("2024-{m:02}-01")).collect();
        let count = |band: f64| {
            resolve_temporal_labels(&on_axis(&domain), TimeUnit::YearMonth, None, 12.0 * band, false, true, false, 1, true, None, &mut char_measure)
                .unwrap()
                .0
                .len()
        };
        assert_eq!(count(25.0), 4);
        assert_eq!(count(29.0), 12);
    }

    /// 12 monthly points where every label's OWN row ("Jan".."Dec", all 3
    /// chars) clears pairwise at this band — but the anchor tick (Jan) also
    /// stacks a "2024" year row, 1 char wider than any row 1. Folding that
    /// year row into the anchor's reserved width via `max()` (the bug) pads
    /// the anchor-adjacent pair past the band and coarsens the whole axis to
    /// quarters; production's `_cadence_token_width` reserves row 1 ALONE
    /// (`time_unit_detect.py:243-257`) and checks the year row as its own,
    /// independent clearance (`_pair_clears:394-400`) — which never fires
    /// here, since no other tick in this domain also carries a year row.
    #[test]
    fn monthly_row1_fits_despite_wider_anchor_year_row() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain: Vec<String> = (1u8..=12).map(|m| format!("2024-{m:02}-01")).collect();
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonth,
            None,
            12.0 * 30.0, // band = 30px: row1-only clears (21 + 8 <= 30), folded doesn't (24.5 + 8 > 30)
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(
            labels.len(),
            12,
            "row 1 alone clears at this band; folding the year row into it should not coarsen"
        );
    }

    /// Consecutive Dec→Jan tick pair where BOTH carry a year row (Dec is the
    /// domain's anchor, so its row 2 is a bare year per `format_label`'s
    /// `is_first` branch; Jan opens the next year). Row 1 ("Dec"/"Jan")
    /// clears easily, but the two year rows ("2024"/"2025", same width)
    /// alone do not at this band — production's independent year-row check
    /// (`_pair_clears:394-400`, gated on `i_carries_year_row &&
    /// j_carries_year_row`) must still coarsen the axis even though row 1
    /// fits; deleting that check would wrongly leave it flat.
    #[test]
    fn year_row_own_independent_clearance_still_coarsens() {
        let _locale = ::bind::time_locale::en_us_scope();
        let mut domain = vec!["2024-12-01".to_string()];
        for m in 1u8..=11 {
            domain.push(format!("2025-{m:02}-01"));
        }
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonth,
            None,
            12.0 * 27.0, // band = 27px: row1 pair clears (21), year-row pair does not (28)
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert!(
            labels.len() < 12,
            "the Dec/Jan year-row collision must coarsen the axis even though row 1 fits"
        );
    }

    /// 130 weekly points (~2.5 years): month cadence itself doesn't clear at
    /// this width either, so visibility steps one more rung to quarter
    /// openers — but the *text* stays month names ("Jan Apr Jul Oct"), never
    /// "Q1 Q2 Q3 Q4" — a label names the tick, not the coarser interval.
    #[test]
    fn wk_130_visibility_steps_to_quarter_openers_with_month_text() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 1, 6), 7, 130);
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearWeek,
            None,
            460.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        let row1s: Vec<&str> = labels.iter().map(|l| l.row1.as_str()).collect();
        assert_eq!(row1s, vec!["Jan", "Apr", "Jul", "Oct", "Jan", "Apr", "Jul", "Oct", "Jan", "Apr"]);
        assert!(row1s.iter().all(|s| !s.starts_with('Q')));
    }

    /// Authored `axis_x.labels.time_unit` pins format and visibility to the
    /// same grain — no auto-coarsening runs at all.
    #[test]
    fn authored_label_time_unit_skips_coarsening() {
        let _locale = ::bind::time_locale::en_us_scope();
        // Wide enough that all 52 weekly labels clear each other — authored
        // format used as-is, no visibility thinning needed.
        let domain = iso_range((2025, 1, 6), 7, 52);
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearWeek,
            Some(TimeUnit::YearWeek),
            5200.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(labels.len(), 52);
    }

    /// An authored format that matches the native grain still has its
    /// *visibility* thinned when the width doesn't hold every label —
    /// production runs the same coarsening on an authored format
    /// as it does on an auto-detected one (only the day/week
    /// native/Monday-rung candidates are auto-only). Port of the
    /// `native_day` fixture ("Encoding: yearmonthdate · labels:
    /// yearmonthdate"): thins to month openers, but the surviving ticks
    /// still read as day numbers, never month names.
    #[test]
    fn authored_native_format_still_thins_visibility() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 1, 1), 1, 90);
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            Some(TimeUnit::YearMonthDate),
            460.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(labels.len(), 3); // one opener per month: Jan, Feb, Mar
        assert_eq!(labels[0].row1, "1");
        assert_eq!(labels[0].row2, "Jan'25");
        assert!(labels[1..].iter().all(|l| l.row1 == "1"));
    }

    /// A short continuous daily domain that fits flat needs no promotion —
    /// the Monday rung only matters when native doesn't fit.
    #[test]
    fn continuous_axis_keeps_native_daily_cadence_when_it_fits() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 1, 20), 1, 6);
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            None,
            1200.0,
            true,
            false,
            true,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(labels.len(), 6);
        assert!(labels.iter().all(|l| l.row1.parse::<u32>().is_ok()));
    }

    /// 150 daily points from 2025-02-19 at a 900px plot: daily labels (21px
    /// each at a 6px band) cannot fit, the Monday rung (42px pitch) can. A
    /// continuous axis takes that rung before it falls to month openers
    /// (`_label_overlap.py:570-598`), measured over every calendar day.
    #[test]
    fn continuous_daily_axis_takes_the_weekly_rung_before_month_openers() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 2, 19), 1, 150);
        let (labels, (format_tu, visibility_tu)) = {
            let dates = on_axis(&domain).civils();
            let tus = resolve_label_visibility(
                &dates,
                TimeUnit::YearMonthDate,
                None,
                900.0,
                true,
                false,
                true,
                1,
                true,
                None,
                &mut char_measure,
            )
            .unwrap();
            (build_temporal_labels(&on_axis(&domain), TimeUnit::YearMonthDate, tus.0, tus.1, tus.2, 1, None).unwrap(), (tus.0, tus.1))
        };
        assert_eq!((format_tu, visibility_tu), (TimeUnit::YearWeek, TimeUnit::YearWeek));
        assert_eq!(labels[0].row1, "24");
        assert_eq!(labels[0].row2, "Feb'25");
        for label in &labels {
            let (y, m, d) = on_axis(&domain).civil(label.domain_idx).unwrap();
            assert_eq!(weekday(y, m, d), 0, "{label:?} at {y}-{m}-{d} is not a Monday");
        }
    }

    /// 20 daily bars at a 29px band: the day row clears (`10`/`11` need 28px),
    /// and the opener's `Mar'26` context row has no neighbor on its line, so
    /// every day keeps its label (`_submonth_candidate_fits`).
    #[test]
    fn bucket_aligned_daily_axis_checks_the_day_and_context_rows_apart() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2026, 3, 2), 1, 20);
        let (labels, visibility_tu, year_step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            None,
            580.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(visibility_tu, TimeUnit::YearMonthDate);
        assert_eq!(labels.len(), 20);
    }

    /// The same domain and width with neither gate set (not bucket-aligned,
    /// not continuous) jumps from the native misfit straight to month openers.
    #[test]
    fn daily_axis_without_either_gate_keeps_month_openers() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = iso_range((2025, 2, 19), 1, 150);
        let (labels, visibility_tu, year_step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            None,
            900.0,
            true,
            false,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(visibility_tu, TimeUnit::YearMonth);
        let row1s: Vec<&str> = labels.iter().map(|l| l.row1.as_str()).collect();
        assert_eq!(row1s, ["Mar", "Apr", "May", "Jun", "Jul"]);
    }

    /// A continuous axis measures every calendar day between its extremes
    /// (`enumerated_axis_values`, `_label_overlap.py:539-546`), whether or not
    /// the rows cover each day: dropping a day from the domain leaves the
    /// visibility and the label texts unchanged.
    #[test]
    fn continuous_daily_axis_with_a_missing_day_resolves_like_the_full_domain() {
        let _locale = ::bind::time_locale::en_us_scope();
        let full = iso_range((2025, 2, 19), 1, 150);
        let mut gapped = full.clone();
        gapped.remove(10);
        let resolve = |domain: &[String]| {
            let (labels, visibility_tu, year_step) = resolve_temporal_labels(
                &on_axis(domain),
                TimeUnit::YearMonthDate,
                None,
                900.0,
                true,
                false,
                true,
                1,
                true,
                None,
                &mut char_measure,
            )
            .unwrap();
            let rows: Vec<(String, String)> = labels.into_iter().map(|l| (l.row1, l.row2)).collect();
            (visibility_tu, rows)
        };
        let (full_visibility, full_rows) = resolve(&full);
        assert_eq!(full_visibility, TimeUnit::YearWeek);
        assert_eq!(resolve(&gapped), (full_visibility, full_rows));
    }

    /// Rows Jan–Jun 2022 and Dec 2023: per-row, seven monthly labels clear;
    /// over the 24 months a continuous axis measures
    /// (`enumerated_axis_values`), the band is too narrow for them, so the
    /// ladder coarsens. Without `continuous_temporal` the rows alone decide.
    #[test]
    fn continuous_monthly_axis_measures_the_gap_between_rows() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain: Vec<String> = ["2022-01-01", "2022-02-01", "2022-03-01", "2022-04-01", "2022-05-01", "2022-06-01", "2023-12-01"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let visibility = |continuous_temporal: bool| {
            resolve_temporal_labels(
                &on_axis(&domain),
                TimeUnit::YearMonth,
                None,
                480.0,
                false,
                false,
                continuous_temporal,
                1,
                true,
                None,
                &mut char_measure,
            )
            .unwrap()
            .1
        };
        assert_eq!(visibility(false), TimeUnit::YearMonth);
        assert_ne!(visibility(true), TimeUnit::YearMonth);
    }

    /// Regression for `playground/xaxis-cadence-ladder`'s `nov_line`: 16
    /// monthly points (Nov 2024 – Feb 2026) on a continuous (line) axis at a
    /// half-width plot. Measured against the real render: `band=28.2`,
    /// `"Nov"`/`"Dec"` each ~21px wide. With `edge_labels_flushed=true`, the
    /// domain's first tick ("Nov", flushed to the plot's left edge) reserves
    /// its *full* width rather than half, so `Nov`→`Dec` fails to clear and
    /// the ladder promotes visibility straight to quarter
    /// openers — matching production exactly. Deletion counterfactual:
    /// hardcoding `edge_labels_flushed=false` here (the pre-fix behavior)
    /// makes every month "fit" and this test fails with 16 monthly labels
    /// instead of 5 quarterly ones.
    #[test]
    fn flushed_continuous_axis_coarsens_month_to_quarter_on_first_pair_overflow() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain: Vec<String> = (0..16)
            .map(|i| {
                let total = 10 + i; // Nov = 0-based month index 10
                let year = 2024 + total / 12;
                let month = total % 12 + 1;
                format!("{year:04}-{month:02}-01")
            })
            .collect();
        let (labels, _vt, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonth,
            None,
            28.2 * 16.0,
            true,
            false,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        let row1s: Vec<&str> = labels.iter().map(|l| l.row1.as_str()).collect();
        assert_eq!(row1s, vec!["Jan", "Apr", "Jul", "Oct", "Jan"], "coarsens to quarter openers");
    }

    /// L2: a steep tilt inlines the two-row label onto one row, day-number
    /// first for day/week vocab; month/quarter vocab puts the year first.
    /// A label with no context row is unaffected.
    #[test]
    fn inline_label_orders_day_first_month_orders_year_first() {
        let day = TemporalLabel { domain_idx: 0, row1: "1".into(), row2: "Jan'24".into() };
        assert_eq!(inline_label(&day, TimeUnit::YearMonthDate), "1 Jan'24");
        let month = TemporalLabel { domain_idx: 0, row1: "Jan".into(), row2: "2024".into() };
        assert_eq!(inline_label(&month, TimeUnit::YearMonth), "2024 Jan");
        let quarter = TemporalLabel { domain_idx: 0, row1: "Q1".into(), row2: "2024".into() };
        assert_eq!(inline_label(&quarter, TimeUnit::YearQuarter), "2024 Q1");
        let inner = TemporalLabel { domain_idx: 5, row1: "15".into(), row2: String::new() };
        assert_eq!(inline_label(&inner, TimeUnit::YearMonthDate), "15");
    }

    #[test]
    fn a_number_format_or_no_format_is_not_an_authored_time_format() {
        assert!(AuthoredTimeFormat::parse("bar", None).unwrap().is_none());
        assert!(AuthoredTimeFormat::parse("bar", Some(",.0f")).unwrap().is_none());
        assert!(AuthoredTimeFormat::parse("bar", Some("100%%")).unwrap().is_none());
    }

    /// A letter outside production's compile-time gate is a payload fault; so
    /// are a modifier on a non-numeric directive and a trailing `%`.
    #[test]
    fn an_authored_format_names_what_production_gates_out() {
        for letter in ['g', 'Z', 'z', 's', 'F', 'C'] {
            let fmt = format!("%b %{letter}");
            let err = AuthoredTimeFormat::parse("bar", Some(&fmt)).expect_err(&fmt);
            assert!(err.starts_with("bar: authored time format"), "{err}");
            assert!(err.contains(&format!("uses %{letter}")), "{fmt}: {err}");
        }
        for (fmt, named) in [("%-b", "%-b"), ("%Y%", "trailing")] {
            let err = AuthoredTimeFormat::parse("bar", Some(fmt)).expect_err(fmt);
            assert!(err.contains(named), "{fmt}: {err}");
        }
    }

    /// Every directive of the gate paints: a bucket is a UTC midnight, and an
    /// instant within a day carries its clock.
    #[test]
    fn iso_format_day_reads_the_basic_and_week_forms() {
        let feb1 = days_from_civil(2024, 2, 1) as f64;
        assert_eq!(iso_format_day("2024-02-01"), Some(feb1));
        assert_eq!(iso_format_day("20240201"), Some(feb1));
        assert_eq!(iso_format_day("2024-W05-4"), Some(feb1));
        assert_eq!(iso_format_day("2024W054"), Some(feb1));
        assert_eq!(iso_format_day("soon"), None);
    }

    #[test]
    fn the_label_unit_reads_none_and_the_time_parts_as_raw_bands() {
        use TimeUnit::{Year, YearMonth};
        assert_eq!(LabelUnit::resolve(YearMonth, None), Ok(LabelUnit::Calendar(YearMonth)));
        assert_eq!(LabelUnit::resolve(YearMonth, Some("auto")), Ok(LabelUnit::Calendar(YearMonth)));
        assert_eq!(LabelUnit::resolve(YearMonth, Some("year")), Ok(LabelUnit::Calendar(Year)));
        assert_eq!(LabelUnit::resolve(YearMonth, Some("none")), Ok(LabelUnit::Raw(None)));
        assert_eq!(
            LabelUnit::resolve(YearMonth, Some("dayofweek")),
            Ok(LabelUnit::Raw(Some(TimePart::DayOfWeek)))
        );
        assert!(LabelUnit::resolve(YearMonth, Some("fortnight")).is_err());
        assert_eq!(LabelUnit::Calendar(Year).grain(), Some(Year));
        assert_eq!(LabelUnit::Raw(None).grain(), None);
    }

    /// A raw band's crowding is measured on the author's format first, then the
    /// time part's vocabulary, then the band string itself.
    #[test]
    fn a_raw_band_measures_the_format_then_the_time_part_then_itself() {
        let _locale = ::bind::time_locale::en_us_scope();
        let format = AuthoredTimeFormat::parse("bar", Some("%b %Y")).unwrap();
        let none = LabelUnit::Raw(None);
        assert_eq!(none.raw_measure_text("2024-03-05", on_axis(&["2024-03-05"]).date[0], on_axis(&["2024-03-05"]).day[0], format).unwrap(), "Mar 2024");
        assert_eq!(none.raw_measure_text("2024-03-05", on_axis(&["2024-03-05"]).date[0], on_axis(&["2024-03-05"]).day[0], None).unwrap(), "2024-03-05");
        let part = |p| LabelUnit::Raw(Some(p)).raw_measure_text("2024-03-05", on_axis(&["2024-03-05"]).date[0], on_axis(&["2024-03-05"]).day[0], None).unwrap();
        assert_eq!(part(TimePart::MonthOfYear), "Mar");
        assert_eq!(part(TimePart::DayOfWeek), "Tue");
        assert_eq!(part(TimePart::DayOfMonth), "5");
        assert_eq!(part(TimePart::DayOfYear), "65");
        assert_eq!(part(TimePart::HourOfDay), "0");
        assert_eq!(LabelUnit::Raw(None).raw_measure_text("Core", on_axis(&["Core"]).date[0], on_axis(&["Core"]).day[0], format).unwrap(), "Core");
        assert!(LabelUnit::Calendar(TimeUnit::Year).raw_measure_text("2024-03-05", on_axis(&["2024-03-05"]).date[0], on_axis(&["2024-03-05"]).day[0], None).is_err());
    }

    /// 36 months on a 400px plot (11px bands): "Jan 2022" (8 chars at 7px) does
    /// not clear at the monthly or quarterly rung, so the ladder loops to the
    /// yearly openers and paints the author's text there — not the bare year
    /// the built-in vocabulary promotes to (`cadence_label_text`).
    #[test]
    fn an_authored_format_is_measured_by_the_ladder_and_painted_at_the_cadence_it_lands_on() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = month_domain(2022, 36);
        let (labels, vis, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonth,
            None,
            400.0,
            false,
            true,
            false,
            1,
            true,
            authored("%b %Y"),
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(vis, TimeUnit::Year);
        let rows: Vec<(&str, &str)> = labels.iter().map(|l| (l.row1.as_str(), l.row2.as_str())).collect();
        assert_eq!(rows, [("Jan 2022", ""), ("Jan 2023", ""), ("Jan 2024", "")]);
    }

    /// The same domain with no authored format stops at the quarterly rung,
    /// where "Jan" (21px) and the stacked year row (28px) clear 33px: the
    /// format changes the cadence only through the text it measures.
    #[test]
    fn the_built_in_vocabulary_clears_a_rung_the_authored_text_does_not() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = month_domain(2022, 36);
        let (labels, vis, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonth,
            None,
            400.0,
            false,
            true,
            false,
            1,
            true,
            None,
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(vis, TimeUnit::YearQuarter);
        assert_eq!(labels[0].row2, "2022");
    }

    /// `overlap.skip` off: the ladder never steps coarser (`allow_skip`), so the
    /// authored text paints at every month even where it collides.
    #[test]
    fn the_ladder_steps_coarser_only_under_overlap_skip() {
        let _locale = ::bind::time_locale::en_us_scope();
        let domain = month_domain(2022, 36);
        let (labels, vis, _step) = resolve_temporal_labels(
            &on_axis(&domain), TimeUnit::YearMonth, None, 400.0, false, true, false, 1, false, authored("%b %Y"),
            &mut char_measure,
        )
        .unwrap();
        assert_eq!(vis, TimeUnit::YearMonth);
        assert_eq!(labels.len(), 36);
    }

    /// An authored format skips the native day/week candidates
    /// (`authored_format is None` gates both branches), so daily data enters
    /// the ladder at the day grain: 45 days at 24px bands never promote to
    /// month openers by structure, only by failing to clear.
    #[test]
    fn an_authored_format_on_daily_data_enters_the_ladder_at_the_day_grain() {
        let domain = iso_range((2024, 1, 1), 1, 45);
        let (labels, vis, _step) = resolve_temporal_labels(
            &on_axis(&domain),
            TimeUnit::YearMonthDate,
            None,
            1080.0,
            false,
            true,
            false,
            1,
            true,
            authored("%-d"),
            &mut char_measure,
        )
        .unwrap();
        // "31" is 14px: with the 8px gap it clears a 24px band, so every day paints.
        assert_eq!(vis, TimeUnit::YearMonthDate);
        assert_eq!(labels.len(), 45);
        assert!(labels.iter().all(|l| l.row2.is_empty()));
        assert_eq!(labels[31].row1, "1");
    }
}

/// The label periods a cadence ladder settled on.
#[derive(Clone, Copy, Debug)]
pub struct LabelPeriods {
    pub format_tu: TimeUnit,
    pub visibility_tu: TimeUnit,
    /// The labels fit only by hiding some (every nth year, parity), tilting or colliding. An interval axis names
    /// every span in view, so it never takes a thinned layout: the labels stay on their ticks.
    pub thinned: bool,
}

impl LabelPeriods {
    pub const fn unthinned(format_tu: TimeUnit, visibility_tu: TimeUnit) -> Self {
        Self { format_tu, visibility_tu, thinned: false }
    }
}

/// A continuous time axis whose labels name a calendar period coarser than the
/// data: ticks sit on the period boundaries, each label at the midpoint of its
/// period clipped to the visible extent. `TemporalLabel.domain_idx` indexes
/// `label_spans`, the visible slice (start, end in days) each label centers on.
pub struct IntervalAxis {
    pub tick_days: Vec<f64>,
    pub label_spans: Vec<(f64, f64)>,
    pub labels: Vec<TemporalLabel>,
}

impl IntervalAxis {
    /// Whether a label comes closer than a space to its neighbor across `plot_w` over `extent`, the layout a
    /// cadence ladder would thin.
    pub fn crowded(&self, extent: (f64, f64), plot_w: f64, measure: &mut dyn FnMut(&str) -> Result<f64, String>) -> Result<bool, String> {
        let gap = LABEL_GAP_SPACES * measure(" ")?;
        let per_day = plot_w / (extent.1 - extent.0);
        let mut placed = Vec::with_capacity(self.labels.len());
        for (tl, &(from, to)) in self.labels.iter().zip(&self.label_spans) {
            let width = measure(&tl.row1)?.max(if tl.row2.is_empty() { 0.0 } else { measure(&tl.row2)? });
            placed.push(((from + to) / 2.0 * per_day, width));
        }
        Ok(placed.windows(2).any(|pair| pair[1].0 - pair[0].0 < (pair[0].1 + pair[1].1) / 2.0 + gap))
    }
}

/// How coarse a label or data period is; a day label over timed data is the one day-sized interval label.
pub fn period_rank(tu: Option<TimeUnit>) -> u8 {
    match tu {
        None => 0,
        Some(TimeUnit::YearMonthDate) => 1,
        Some(TimeUnit::YearWeek) => 2,
        Some(TimeUnit::YearMonth) => 3,
        Some(TimeUnit::YearQuarter) => 4,
        Some(TimeUnit::Year) => 5,
    }
}

/// Whether a label of `tu` names a span rather than an instant: a month or coarser, or a day over timed data. A week
/// or a day over daily data names an instant, so it stays on its tick.
pub fn names_span(data_tu: Option<TimeUnit>, tu: TimeUnit) -> bool {
    let rank = period_rank(Some(tu));
    rank >= period_rank(Some(TimeUnit::YearMonth)) || (data_tu.is_none() && rank == period_rank(Some(TimeUnit::YearMonthDate)))
}

/// The interval-centered axis over `extent` (day numbers), or `None` where labels stay on their ticks.
///
/// Labels are never thinned (the caller steps `visibility_tu` up, and a `thinned` layout stays on its ticks); a
/// clipped edge period loses its label when the
/// text plus [`LABEL_GAP_SPACES`] does not fit its visible slice of `plot_w`, measured through `coord` (a monotone
/// day-to-position map).
#[allow(clippy::too_many_arguments)]
pub fn interval_axis(
    extent: (f64, f64),
    coord: &dyn Fn(f64) -> f64,
    data_tu: Option<TimeUnit>,
    periods: LabelPeriods,
    plot_w: f64,
    fiscal_start: u8,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<Option<IntervalAxis>, String> {
    let LabelPeriods { format_tu, visibility_tu, thinned } = periods;
    if thinned
        || !names_span(data_tu, format_tu)
        || !names_span(data_tu, visibility_tu)
        || period_rank(Some(visibility_tu)) <= period_rank(data_tu)
    {
        return Ok(None);
    }
    let (lo, hi) = extent;
    let (y, m, d) = civil_from_days(lo.floor() as i64);
    let mut start = floor_to_bucket_start((y, m, d), visibility_tu, fiscal_start);
    let mut periods = Vec::new();
    while (days_from_civil(start.0, start.1, start.2) as f64) <= hi {
        let end = next_bucket(start, visibility_tu);
        periods.push((start, days_from_civil(start.0, start.1, start.2) as f64, days_from_civil(end.0, end.1, end.2) as f64));
        start = end;
    }
    let tick_days: Vec<f64> = periods.iter().map(|&(_, from, _)| from).filter(|&from| from >= lo).collect();
    if !tick_days.iter().any(|&day| day > lo) {
        return Ok(None);
    }
    let gap = LABEL_GAP_SPACES * measure(" ")?;
    let (mut label_spans, mut labels) = (Vec::new(), Vec::new());
    for &((y, m, d), from, to) in &periods {
        let (slice_lo, slice_hi) = (from.max(lo), to.min(hi));
        // A period `coord` collapses (a gap in a band domain, or one starting at `hi`) has no room for a label.
        if coord(slice_hi) <= coord(slice_lo) {
            continue;
        }
        let (row1, row2) = format_label(y, m, d, visibility_tu, labels.is_empty(), fiscal_start)?;
        let clipped = slice_lo != from || slice_hi != to;
        let text_w = measure(&row1)?.max(if row2.is_empty() { 0.0 } else { measure(&row2)? });
        if clipped && text_w + gap > (coord(slice_hi) - coord(slice_lo)) / (coord(hi) - coord(lo)) * plot_w {
            continue;
        }
        labels.push(TemporalLabel { domain_idx: labels.len(), row1, row2 });
        label_spans.push((slice_lo, slice_hi));
    }
    Ok(Some(IntervalAxis { tick_days, label_spans, labels }))
}

/// [`interval_axis`] over a band scale of ascending buckets: ticks and label slices in bucket
/// coordinates (bucket `i` spans `i..i + 1`, a gap between buckets collapses to its edge), so the
/// caller maps them onto whatever bands it draws.
pub struct BandIntervals {
    pub ticks: Vec<f64>,
    pub labels: Vec<TemporalLabel>,
    pub label_spans: Vec<(f64, f64)>,
}

pub fn band_interval_axis(
    domain: &Dates,
    data_tu: TimeUnit,
    periods: LabelPeriods,
    plot_w: f64,
    fiscal_start: u8,
    measure: &mut dyn FnMut(&str) -> Result<f64, String>,
) -> Result<Option<BandIntervals>, String> {
    let dates = domain.civils();
    let starts: Vec<f64> = dates.iter().map(|&(y, m, d)| days_from_civil(y, m, d) as f64).collect();
    if dates.len() != domain.len() || !starts.windows(2).all(|w| w[0] < w[1]) || starts.is_empty() {
        return Ok(None);
    }
    let ends: Vec<f64> = dates.iter().map(|&date| next_bucket(date, data_tu)).map(|(y, m, d)| days_from_civil(y, m, d) as f64).collect();
    let extent = (starts[0], ends[ends.len() - 1]);
    let coord = |day: f64| match ends.iter().position(|&end| end > day) {
        Some(i) if day >= starts[i] => i as f64 + (day - starts[i]) / (ends[i] - starts[i]),
        Some(i) => i as f64,
        None => domain.len() as f64,
    };
    let Some(axis) = interval_axis(extent, &coord, Some(data_tu), periods, plot_w, fiscal_start, measure)? else {
        return Ok(None);
    };
    Ok(Some(BandIntervals {
        ticks: {
            let mut ticks: Vec<f64> = axis.tick_days.iter().map(|&day| coord(day)).collect();
            ticks.dedup();
            ticks
        },
        label_spans: axis.label_spans.iter().map(|&(from, to)| (coord(from), coord(to))).collect(),
        labels: axis.labels,
    }))
}


/// [`build_temporal_labels`] for an unthinned axis: every domain entry is a
/// tick that speaks, whatever the opener rule would say of it (production
/// keeps `values` at the full bucket list until the labels thin).
pub fn build_all_temporal_labels(
    domain: &Dates,
    format_tu: TimeUnit,
    fiscal_start: u8,
    authored: Option<AuthoredTimeFormat>,
) -> Result<Vec<TemporalLabel>, String> {
    let dated = domain.dated();
    let dates: Vec<(i32, u8, u8)> = dated.iter().map(|&(_, d)| d).collect();
    let all: Vec<usize> = (0..dated.len()).collect();
    label_openers(&dated, &dates, &all, format_tu, fiscal_start, authored)
}
