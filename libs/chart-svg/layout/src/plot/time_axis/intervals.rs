//! The interval axis (`interval_axis` and `IntervalAxis::crowded`, `temporal.rs`): ticks on
//! the boundaries of a calendar period, each label centered on the slice of its period in view. The
//! grained axis whose labels name a coarser period and the clock axis's day labels both read it.

use bind::context::Context;
use bind::temporal::{floor_to_bucket_start, next_bucket, TimeUnit};
use d3rs::calendar::{civil_from_days, days_from_civil};
use diagnostic::{diag, Diagnostic};

use crate::plot::time_cadence::{label_rows, Date, Rows, Words, LABEL_GAP_SPACES};

/// What an interval axis reads of its host: the extent in days (or instants), the words that print its labels and
/// `size`, a text's extent along the scale (its width on a horizontal one, its height on an upright one).
pub(crate) struct Frame<'a> {
    pub extent: (f64, f64),
    pub words: Words<'a>,
    pub size: &'a dyn Fn(&str) -> Result<f64, Diagnostic>,
}

/// A period's label and the slice of the extent it centers on.
pub(crate) struct Span {
    pub date: Date,
    pub rows: Rows,
    pub lo: f64,
    pub hi: f64,
}

/// The tick days and the labeled spans of an interval axis.
pub(crate) struct Intervals {
    pub ticks: Vec<f64>,
    pub spans: Vec<Span>,
}

/// The interval axis over the extent in `period`s from the fiscal start, judged against a plot
/// `clip_width` across: a period clipped by the extent's ends loses its label when the text plus a
/// space does not fit its slice. Periods are never thinned (the caller bails first on a thinned
/// layout). `None` where no boundary falls past the extent's start: the labels stay on their ticks.
/// `zoned`: the extent is instants and the periods are the board zone's, their boundaries and
/// spans returned as instants.
pub(crate) fn intervals(
    frame: &Frame, context: &Context,
    period: TimeUnit,
    fiscal_start: u8,
    clip_width: f64,
    zoned: bool,
) -> Result<Option<Intervals>, Diagnostic> {
    let (lo, hi) = frame.extent;
    let at = |wall: f64| -> Result<f64, Diagnostic> {
        if zoned {
            bind::time_zone::instant_day(&context.zone, wall).map_err(diag::err_internal)
        } else {
            Ok(wall)
        }
    };
    let (wall_lo, wall_hi) = if zoned {
        (
            bind::time_zone::wall_day(&context.zone, lo).map_err(diag::err_internal)?,
            bind::time_zone::wall_day(&context.zone, hi).map_err(diag::err_internal)?,
        )
    } else {
        (lo, hi)
    };
    let (y, m, d) = civil_from_days(wall_lo.floor() as i64);
    let mut start = floor_to_bucket_start((y, m, d), period, fiscal_start);
    let mut periods = Vec::new();
    while days_from_civil(start.0, start.1, start.2) as f64 <= wall_hi {
        let end = next_bucket(start, period);
        periods.push((
            start,
            at(days_from_civil(start.0, start.1, start.2) as f64)?,
            at(days_from_civil(end.0, end.1, end.2) as f64)?,
        ));
        start = end;
    }
    let ticks: Vec<f64> = periods
        .iter()
        .map(|p| p.1)
        .filter(|&from| from >= lo)
        .collect();
    if !ticks.iter().any(|&day| day > lo) {
        return Ok(None);
    }
    let decided = |text: &str| (frame.size)(text);
    let gap = LABEL_GAP_SPACES * decided(" ")?;
    let mut spans: Vec<Span> = Vec::new();
    for &(date, from, to) in &periods {
        let (slice_lo, slice_hi) = (from.max(lo), to.min(hi));
        if slice_hi <= slice_lo {
            continue;
        }
        let rows = label_rows(context,
            date,
            period,
            spans.is_empty(),
            fiscal_start,
            &frame.words,
        )?;
        let clipped = slice_lo != from || slice_hi != to;
        let width = decided(&rows.0)?.max(if rows.1.is_empty() {
            0.0
        } else {
            decided(&rows.1)?
        });
        if clipped && width + gap > (slice_hi - slice_lo) / (hi - lo) * clip_width {
            continue;
        }
        spans.push(Span {
            date,
            rows,
            lo: slice_lo,
            hi: slice_hi,
        });
    }
    Ok(Some(Intervals { ticks, spans }))
}

/// `IntervalAxis::crowded`: whether a label comes closer than a space to its neighbor across a plot
/// `plot_w` wide, the layout a cadence ladder would thin.
pub(crate) fn crowded(frame: &Frame, spans: &[Span], plot_w: f64) -> Result<bool, Diagnostic> {
    let (lo, hi) = frame.extent;
    let gap = LABEL_GAP_SPACES * (frame.size)(" ")?;
    let per_day = plot_w / (hi - lo);
    let mut placed = Vec::with_capacity(spans.len());
    for span in spans {
        let (row1, row2) = &span.rows;
        let width = (frame.size)(row1)?.max(if row2.is_empty() {
            0.0
        } else {
            (frame.size)(row2)?
        });
        placed.push(((span.lo + span.hi) / 2.0 * per_day, width));
    }
    Ok(placed
        .windows(2)
        .any(|p| p[1].0 - p[0].0 < (p[0].1 + p[1].1) / 2.0 + gap))
}
