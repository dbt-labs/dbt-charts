//! The author's own time format over a temporal axis' labels.

use crate::context::Context;
use d3rs::calendar::civil_from_days;
use crate::table_dates::{is_time_format, strftime, Moment};

/// An `axis_x.labels.format` that is a d3 time format on a temporal x axis: the
/// label TEXT painted one row per speaking tick
/// (`default_label_expr_for(authored_format=...)`) and
/// measures in the cadence ladder (`cadence_label_text`). The format decides
/// the text only; which ticks speak is still the opener gate and the ladder.
///
/// Validated once at [`AuthoredTimeFormat::parse`], so [`AuthoredTimeFormat::text`]
/// fails only on a date outside the years it can paint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthoredTimeFormat<'a>(&'a str);

/// The engine's compile-time gate (`VEGA_SAFE_TIME_DIRECTIVES`): the directives
/// Vega's `utcFormat` and `portable_strftime` paint
/// byte-identically. A date-bucketed tick is a UTC midnight, so its time-of-day
/// directives read zeros.
const AUTHORED_DIRECTIVES: &str = "aAbBcdeGHIjLmMpqQSuUVwWxXyY";

impl<'a> AuthoredTimeFormat<'a> {
    /// `None` for an absent format or a number format; `Some` for a d3 time
    /// format made only of [`AUTHORED_DIRECTIVES`]; `Err` naming the directive
    /// (or the spec fault) for anything else.
    pub fn parse(context: &Context, family: &str, labels_format: Option<&'a str>) -> Result<Option<Self>, String> {
        let Some(fmt) = labels_format.filter(|f| is_time_format(f)) else {
            return Ok(None);
        };
        let mut chars = fmt.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                continue;
            }
            let mut letter = chars.next();
            if letter == Some('%') {
                continue;
            }
            if matches!(letter, Some('-' | '_' | '0')) {
                letter = chars.next();
            }
            if let Some(l) = letter.filter(|l| l.is_ascii_alphabetic() && !AUTHORED_DIRECTIVES.contains(*l)) {
                return Err(format!("{family}: authored time format {fmt:?} uses %{l}, which the compile-time gate rejects"));
            }
        }
        // The modifier and trailing-`%` faults `portable_strftime` rejects.
        strftime(context, Moment::midnight(2000, 1, 1), fmt)
            .map_err(|e| format!("{family}: authored time format {fmt:?}: {e}"))?;
        Ok(Some(Self(fmt)))
    }

    /// The text one tick paints: `portable_strftime` of the tick's date.
    pub fn text(self, context: &Context, year: i32, month: u8, day: u8) -> String {
        self.text_of(context, Moment::midnight(year as u32, month.into(), day.into()), year)
    }

    /// The text of a tick at an instant in fractional days, its clock included.
    pub fn text_at(self, context: &Context, at: f64) -> String {
        let total = (at * 86_400_000.0).round() as i64;
        let (year, month, day) = civil_from_days(total.div_euclid(86_400_000));
        let ms = total.rem_euclid(86_400_000);
        let moment = Moment::at_clock(
            u32::try_from(year).expect("a plotted instant lies in the years a moment holds"),
            month.into(),
            day.into(),
            (ms / 3_600_000) as u32,
            (ms / 60_000 % 60) as u32,
            (ms / 1000 % 60) as u32,
        );
        self.text_of(context, moment, year)
    }

    /// d3 pads `%Y` to four digits where strftime does not, so a year before
    /// 1000 paints its `%Y` padded (`%-Y` bare, `%_Y` space-padded, `%0Y`
    /// zero-padded).
    fn text_of(self, context: &Context, moment: Moment, year: i32) -> String {
        if year >= 1000 {
            return strftime(context, moment, self.0).expect("the spec was validated at parse");
        }
        let mut spec = String::with_capacity(self.0.len() + 4);
        let mut chars = self.0.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                spec.push(c);
                continue;
            }
            match chars.next() {
                Some('Y') => spec.push_str(&format!("{year:04}")),
                Some(pad @ ('-' | '_' | '0')) if chars.peek() == Some(&'Y') => {
                    chars.next();
                    spec.push_str(&match pad {
                        '-' => year.to_string(),
                        '_' => format!("{year:>4}"),
                        _ => format!("{year:04}"),
                    });
                }
                Some(other) => {
                    spec.push('%');
                    spec.push(other);
                }
                None => spec.push('%'),
            }
        }
        strftime(context, moment, &spec).expect("the spec was validated at parse")
    }
}
