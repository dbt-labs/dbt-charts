//! The day a chart's weekly rows put its weeks on.
//!
//! A board that states a time locale states its first weekday. A board that states none lets rows all on a Sunday or all on
//! a Monday choose theirs and starts the weeks of rows on any other day on a Monday. The engine raises no error for rows
//! off the week start: it floors them into the week that holds them.

use board_model::chart::Chart;
use board_model::ids::ChartId;
use d3rs::calendar::weekday;
use diagnostic::Diagnostic;
use serde_json::Value;

use crate::run::RunResult;
use crate::temporal::{detect_time_unit, TimeUnit};
use crate::time_axis::Dates;
use crate::time_locale::stated_week_start;

/// The weekday (0 = Sunday) of a civil date.
pub fn sunday_based((year, month, day): (i32, u8, u8)) -> u8 {
    (weekday(year, month, day) + 1) % 7
}

/// The day (0 = Sunday) the weekly rows `texts` put their weeks on, `None` when they are not one date a week.
pub fn rows_week_start(texts: &[String]) -> Option<u8> {
    let dates = Dates::read(texts);
    if dates.date.iter().any(Option::is_none) || detect_time_unit(&dates) != Some(TimeUnit::YearWeek) {
        return None;
    }
    Some(week_start_of(sunday_based(dates.civils()[0])))
}

/// The week start a chart whose rows stand on `row_day` (0 = Sunday) draws with: the day the board's time locale states, else
/// the day rows on a Sunday or a Monday stand on, else Monday. The engine floors a week to the board's own first day whatever
/// day the rows are dated on.
pub fn week_start_of(row_day: u8) -> u8 {
    stated_week_start().unwrap_or(if row_day <= 1 { row_day } else { 1 })
}

/// The day (0 = Sunday) the weekly rows of a line, area, bar or scatter chart's x column put its weeks on, `None` for a chart whose
/// x is not one date a week.
pub fn chart_week_start(chart: &Chart, id: &ChartId, run: &RunResult) -> Result<Option<u8>, Diagnostic> {
    let (Chart::Line(_) | Chart::Area(_) | Chart::Bar(_) | Chart::Scatter(_)) = chart else {
        return Ok(None);
    };
    let Some(x_field) = crate::positional::cartesian(chart).and_then(|fields| fields.x.as_ref()).map(|x| x.as_str()) else {
        return Ok(None);
    };
    let dataset = run.rows_of(crate::query_id(chart)?, id)?;
    let texts: Vec<String> = dataset
        .rows
        .iter()
        .filter_map(|row| row.get(x_field))
        .filter(|cell| !cell.is_null())
        .map(|cell| match cell {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .collect();
    Ok(rows_week_start(&texts))
}

#[cfg(test)]
mod tests {
    use super::week_start_of;
    use crate::time_locale::with_stated_week_start;

    /// A stated locale's first weekday wins; with none stated rows on a Sunday or a Monday keep their own day and every other day
    /// starts its weeks on a Monday, where the engine labels them.
    #[test]
    fn the_week_start_is_the_stated_day_else_the_rows_sunday_or_monday_else_monday() {
        let (sunday, monday, wednesday, saturday) = (0, 1, 3, 6);
        assert_eq!([sunday, monday, wednesday, saturday].map(week_start_of), [0, 1, 1, 1]);
        with_stated_week_start(Some(monday), || assert_eq!([sunday, monday, wednesday, saturday].map(week_start_of), [1, 1, 1, 1]));
        with_stated_week_start(Some(sunday), || assert_eq!([sunday, monday, wednesday, saturday].map(week_start_of), [0, 0, 0, 0]));
    }
}
