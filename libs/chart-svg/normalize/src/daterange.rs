//! Daterange presets resolved: the window each names on a board's clock (`template/daterange.py`).

use board_model::preset::{Kind, Preset, Unit};
use jiff::civil::Date as Day;
use jiff::Span;

/// Where the unit holding `d` starts. `week_start` counts from Sunday, `anchor` is the month a
/// year opens in.
fn unit_start(d: Day, unit: Unit, anchor: i64, week_start: i64) -> Result<Day, jiff::Error> {
    match unit {
        Unit::Day => Ok(d),
        Unit::Week => {
            let monday_zero = i64::from(d.weekday().to_monday_zero_offset());
            d.checked_sub(Span::new().try_days((monday_zero - (week_start - 1)).rem_euclid(7))?)
        }
        _ => {
            let since_anchor = (i64::from(d.month()) - anchor).rem_euclid(12);
            d.first_of_month()
                .checked_sub(Span::new().try_months(since_anchor % unit.months())?)
        }
    }
}

/// A window Python's `date` cannot hold.
fn too_far() -> jiff::Error {
    jiff::Error::from_args(format_args!("the window leaves the years 1 to 9999"))
}

fn shift(start: Day, unit: Unit, count: i64) -> Result<Day, jiff::Error> {
    let span = match unit {
        Unit::Day => Span::new().try_days(count)?,
        Unit::Week => Span::new().try_weeks(count)?,
        _ => Span::new().try_months(count.checked_mul(unit.months()).ok_or_else(too_far)?)?,
    };
    start.checked_add(span)
}

/// Python's `date` runs from year 1 to 9999; a day outside it is one Python refuses.
fn in_range(d: Day) -> Result<Day, jiff::Error> {
    if (1..=9999).contains(&d.year()) {
        Ok(d)
    } else {
        Err(too_far())
    }
}

/// The inclusive `(start, end)` `preset` names on `today`, `None` an open end: `before_previous`
/// has no start and `all_time` neither end.
pub fn window(
    preset: Preset,
    today: Day,
    fiscal_start_month: i64,
    week_start: i64,
) -> Result<(Option<Day>, Option<Day>), jiff::Error> {
    let (start, end) = unchecked(preset, today, fiscal_start_month, week_start)?;
    Ok((start.map(in_range).transpose()?, end.map(in_range).transpose()?))
}

fn unchecked(
    preset: Preset,
    today: Day,
    fiscal_start_month: i64,
    week_start: i64,
) -> Result<(Option<Day>, Option<Day>), jiff::Error> {
    let (day, Preset { kind, unit, n, fiscal }) = (Span::new().days(1), preset);
    match kind {
        Kind::Today => return Ok((Some(today), Some(today))),
        Kind::Yesterday => {
            let yesterday = today.checked_sub(day)?;
            return Ok((Some(yesterday), Some(yesterday)));
        }
        Kind::AllTime => return Ok((None, None)),
        // Not calendar-aligned: the N units ending today.
        Kind::Trailing => {
            return Ok((Some(shift(today, unit, -n)?.checked_add(day)?), Some(today)));
        }
        _ => {}
    }
    let anchor = if fiscal { fiscal_start_month } else { 1 };
    let start = unit_start(today, unit, anchor, week_start)?;
    Ok(match kind {
        Kind::ToDate => (Some(start), Some(today)),
        Kind::This => (Some(start), Some(shift(start, unit, 1)?.checked_sub(day)?)),
        Kind::Last => (Some(shift(start, unit, 1 - n)?), Some(today)),
        Kind::Previous => (Some(shift(start, unit, -n)?), Some(start.checked_sub(day)?)),
        _ => (None, Some(shift(start, unit, -n)?.checked_sub(day)?)),
    })
}
