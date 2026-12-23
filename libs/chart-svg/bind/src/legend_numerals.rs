//! The one place a continuous legend's numbers (a color bar's ticks, a disc ladder, a size key) become text. Every bound
//! and laid-out legend label is a [`LegendNumeral`], which only this module builds, so a legend that formats its own number
//! does not compile.

use crate::bound::{AxisLabeling, Pad, Spelling};
use crate::context::Context;
use crate::families::cartesian::rung_text;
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
    /// A date scale's label, `%b %d, %Y` on the scale's own clock.
    pub fn date(context: &Context, day: f64, aware: bool) -> Result<Self, Diagnostic> {
        crate::temporal::date_label(context, day, aware, true).map(|text| Self { spelling: Spelling::plain(text), dated: true }).map_err(diag::err_internal)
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

/// `values`, one legend's ticks, as the value axis prints that ladder in `format` ([`rung_text`]): a legend is a scale in a
/// column, so it compacts, anchors its affix and spells its magnitude exactly as that axis does.
pub fn legend_numerals(context: &Context, format: &ResolvedFormat, values: &[f64]) -> Result<Vec<LegendNumeral>, Diagnostic> {
    // The labeling of a value axis: a column of tabular figures, and a literal spec printed as written.
    let labeling = AxisLabeling {
        chart_id: String::new(),
        family: String::new(),
        column_forming: true,
        label_expr: false,
        tabular: true,
        start_anchored: false,
        align: None,
        literal_forced_right: !format.is_house(),
        axis_key: "axis_y",
    };
    // An empty domain's ends are `NaN`, which no ladder holds.
    let ticks: Vec<f64> = values.iter().copied().filter(|value| !value.is_nan()).collect();
    let mut printed = rung_text(context, format, &labeling, &ticks, &ticks, true)?.into_iter();
    values
        .iter()
        .map(|value| if value.is_nan() { Ok(Spelling::plain("NaN".to_string())) } else { printed.next().ok_or_else(|| diag::err_internal("a rung per tick")) })
        .map(|spelling| spelling.map(|spelling| LegendNumeral { spelling, dated: false }))
        .collect()
}
