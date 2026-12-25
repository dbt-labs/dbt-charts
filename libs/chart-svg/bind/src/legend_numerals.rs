//! The one place a continuous legend's numbers (a color bar's ticks, a disc ladder, a size key) become text. Every bound
//! and laid-out legend label is a [`LegendNumeral`], which only this module builds, so a legend that formats its own number
//! does not compile.

use crate::bound::{AxisLabeling, Pad, Spelling};
use crate::context::Context;
use crate::families::cartesian::rung_text;
use crate::temporal::TimeUnit;
use crate::formats::{column_format, Formats, Kind, ResolvedFormat, Tiers};
use crate::kpi::declared_column_format;
use board_model::board::Board;
use board_model::ids::QueryId;
use diagnostic::{diag, Diagnostic};

#[derive(Debug, Clone, PartialEq)]
pub struct LegendNumeral {
    spelling: Spelling,
    dated: bool,
}

impl LegendNumeral {
    /// A date scale's label for a value that is not a ladder tick (a pinned or bare end), `%b %d, %Y` on the scale's own clock.
    pub fn date(context: &Context, day: f64, aware: bool) -> Result<Self, Diagnostic> {
        crate::temporal::date_label(context, day, aware, true).map(|text| Self { spelling: Spelling::plain(text), dated: true }).map_err(diag::err_internal)
    }

    /// A date scale's ladder ticks (days, instants when `aware`) as the date axes label theirs ([`crate::temporal::format_label`]):
    /// the grain the ticks fall on (years, months or days from the board's fiscal start), each label's context row folded onto
    /// its line ([`crate::temporal::one_line`]), the first tick and each one opening a fiscal year carrying the year. A tick off midnight has no
    /// calendar grain and prints as a full date.
    pub fn date_ticks(context: &Context, ticks: &[f64], aware: bool) -> Result<Vec<Self>, Diagnostic> {
        let walls = ticks.iter().map(|&tick| if aware { crate::time_zone::wall_day(&context.zone, tick).map_err(diag::err_internal) } else { Ok(tick) }).collect::<Result<Vec<_>, _>>()?;
        if walls.iter().any(|wall| wall.fract() != 0.0) {
            return ticks.iter().map(|&tick| Self::date(context, tick, aware)).collect();
        }
        let dates: Vec<_> = walls.iter().map(|&wall| d3rs::calendar::civil_from_days(wall as i64)).collect();
        let fiscal = context.fiscal_year_start;
        let weekly = walls.len() > 1 && walls.iter().all(|&wall| (wall - walls[0]).rem_euclid(7.0) == 0.0);
        let grain = if dates.iter().any(|&(_, _, d)| d != 1) {
            if weekly { TimeUnit::YearWeek } else { TimeUnit::YearMonthDate }
        } else if dates.iter().all(|&(_, m, _)| m == dates[0].1) && (dates[0].1 == 1 || dates[0].1 == fiscal) {
            TimeUnit::Year
        } else {
            TimeUnit::YearMonth
        };
        Self::periods(context, &dates, grain)
    }

    /// The labels of consecutive `grain` periods opening on `dates`, spelled as [`Self::date_ticks`] spells them.
    pub fn periods(context: &Context, dates: &[(i32, u8, u8)], grain: TimeUnit) -> Result<Vec<Self>, Diagnostic> {
        dates
            .iter()
            .enumerate()
            .map(|(at, &(y, m, d))| {
                let rows = crate::temporal::format_label(context, y, m, d, grain, at == 0, context.fiscal_year_start).map_err(diag::err_internal)?;
                Ok(Self { spelling: Spelling::plain(crate::temporal::one_line(rows, false)), dated: true })
            })
            .collect()
    }
}

impl LegendNumeral {
    /// The padding that stands this numeral in a column beside the others; a row prints it bare.
    pub fn pad(&self) -> Option<&Pad> {
        self.spelling.pad.as_ref()
    }

    /// A date reads from its start; a number stands on its decimal mark.
    pub fn is_date(&self) -> bool {
        self.dated
    }
}

impl AsRef<str> for LegendNumeral {
    fn as_ref(&self) -> &str {
        &self.spelling.text
    }
}

/// The format a legend keys the column `field` of `query` in: the one the query declares for it, over the board's `number`
/// format, as that column's value axis resolves it.
pub(crate) fn column_key_format(board: &Board, query: Option<&QueryId>, field: &str, formats: Formats<'_>) -> Result<ResolvedFormat, Diagnostic> {
    let declared = declared_column_format(board, query, &[field], formats, false)?;
    column_format(Kind::Number, Tiers { column: declared.as_ref(), ..Tiers::default() }, formats, None, None, &[])
}

/// `values`, one legend's ticks, as a value axis running the same way prints that ladder in `format` ([`rung_text`]): a
/// legend is a scale, so it compacts, anchors its affix and spells its magnitude exactly as that axis does. `column_forming`
/// is the axis's own choice: a vertical scale stacks its numerals in a column and anchors its unit once, a scale laid
/// along a row (a strip key) repeats it on every nonzero number.
pub fn legend_numerals(context: &Context, format: &ResolvedFormat, values: &[f64], column_forming: bool) -> Result<Vec<LegendNumeral>, Diagnostic> {
    // The labeling of a value axis: tabular figures, and a literal spec printed as written.
    let labeling = AxisLabeling {
        chart_id: String::new(),
        family: String::new(),
        column_forming,
        reversed: false,
        label_expr: false,
        tabular: true,
        start_anchored: false,
        align: None,
        literal_forced_right: !format.is_house(),
        axis_key: "axis_y",
    };
    // An empty domain's ends are `NaN`, which no ladder holds.
    let ticks: Vec<f64> = values.iter().copied().filter(|value| !value.is_nan()).collect();
    let mut printed = rung_text(context, format, &labeling, &ticks, &ticks)?.into_iter();
    values
        .iter()
        .map(|value| if value.is_nan() { Ok(Spelling::plain("NaN".to_string())) } else { printed.next().ok_or_else(|| diag::err_internal("a rung per tick")) })
        .map(|spelling| spelling.map(|spelling| LegendNumeral { spelling, dated: false }))
        .collect()
}
