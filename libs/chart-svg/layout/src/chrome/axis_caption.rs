//! Vega's axis ARIA caption (`vega-scenegraph` `util/aria.js` `axisCaption`,
//! `vega-scale` `caption.js` `domainCaption`): the `aria-label` a screen
//! reader announces on an axis group. One function describes every family's
//! axis; a family supplies only what Vega reads: the rendered title, the
//! scale's type and final domain, and the axis's `format`.

use ::bind::context::Context;
use ::bind::table_dates::{strftime, Moment};
use d3rs::format::format;

use crate::contract::{axis_description, span_description, AxisChannel};


/// How many values a discrete domain lists before it elides the middle
/// (`domainCaption`'s `maxlen`, 7).
const MAX_LISTED_VALUES: usize = 7;

/// What the scale behind an axis is, as `domainCaption` reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum CaptionScale {
    /// A band, point or ordinal scale: its domain values in scale order.
    /// `format` is the axis's d3 number `format`, which Vega applies to the
    /// value read as a number.
    Discrete { values: Vec<String>, format: Option<String> },
    /// A `time` (local) or `utc` scale over millisecond instants. `format` is
    /// the axis's strftime `format`.
    /// `aware`: the instants print their wall clock in the board zone.
    Time { utc: bool, aware: bool, domain: (f64, f64), format: Option<String> },
}

/// One axis's caption inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisCaption {
    /// The title text Vega drew (lines joined by a space); `None` when the
    /// axis draws no title.
    pub title: Option<String>,
    pub scale: CaptionScale,
    /// Vega-Lite drops an axis none of whose parts is on: the group wrapper
    /// is left out and nothing it held is lost.
    pub bare: bool,
}

impl AxisCaption {
    /// Vega's caption for the axis on `channel`.
    pub fn describe(&self, context: &bind::context::Context, channel: AxisChannel) -> Result<String, String> {
        let xy = match channel {
            AxisChannel::X => "X",
            AxisChannel::Y => "Y",
        };
        let (kind, domain) = match &self.scale {
            CaptionScale::Discrete { values, format } => ("discrete", discrete_caption(context, values, format.as_deref())?),
            CaptionScale::Time { utc, aware, domain, format } => {
                (if *utc { "utc" } else { "time" }, span_caption(domain, |v| time_text(context, *utc, *aware, format.as_deref(), v))?)
            }
        };
        Ok(axis_description(xy, self.title.as_deref(), kind, &domain))
    }
}

/// A wrapped title's lines as Vega's caption reads them: one line, joined by a space.
pub fn caption_title(text: &str) -> String {
    text.split('\n').collect::<Vec<_>>().join(" ")
}

fn span_caption(domain: &(f64, f64), text: impl Fn(&f64) -> Result<String, String>) -> Result<String, String> {
    Ok(span_description(&text(&domain.0)?, &text(&domain.1)?))
}

fn discrete_caption(context: &bind::context::Context, values: &[String], format: Option<&str>) -> Result<String, String> {
    // Vega holds a midnight datetime as the date-only text its data carries.
    let values: Vec<String> =
        values.iter().map(|v| v.strip_suffix("T00:00:00").unwrap_or(v).to_string()).collect();
    // A time format on a category axis is its field's `formatType: time`, which
    // Vega applies to dates the scale does not hold: the values print as given.
    let text = |value: &str| match format.filter(|spec| !d3rs::format_spec::is_time_format(spec)) {
        None => Ok(value.to_string()),
        Some(spec) => format_js_number(context, spec, value),
    };
    let listed = if values.len() > MAX_LISTED_VALUES {
        let head = values[..MAX_LISTED_VALUES - 2].iter().map(|v| text(v)).collect::<Result<Vec<_>, _>>()?;
        format!("{}, ending with {}", head.join(", "), text(&values[values.len() - 1])?)
    } else {
        values.iter().map(|v| text(v)).collect::<Result<Vec<_>, _>>()?.join(", ")
    };
    let n = values.len();
    Ok(format!("{n} value{}: {listed}", if n == 1 { "" } else { "s" }))
}

/// `locale.format(spec)(value)` on a domain value Vega holds as a string: d3
/// reads it as a number (`+value`), so a non-numeric string prints NaN.
fn format_js_number(context: &bind::context::Context, spec: &str, value: &str) -> Result<String, String> {
    let number = value.trim().parse::<f64>().unwrap_or(f64::NAN);
    format(&context.number_locale.locale, spec, number)
}

fn time_text(context: &bind::context::Context, utc: bool, aware: bool, spec: Option<&str>, value: &f64) -> Result<String, String> {
    if !value.is_finite() {
        return Ok("NaN".to_string());
    }
    let spec = match spec {
        Some(spec) => spec.replace("%a", "%A").replace("%b", "%B"),
        None if utc => "%A, %d %B %Y, %X UTC".to_string(),
        None => "%A, %d %B %Y, %X".to_string(),
    };
    let ms = value.round() as i64;
    let moment = Moment::from_epoch_millis(ms)?;
    // d3-time-format pads `%Y` to four digits; strftime does not below 1000. The year is the printed clock's.
    let year = if aware { Moment::from_epoch_millis(::bind::time_zone::wall_ms(&context.zone, ms)?)?.year() } else { moment.year() };
    let text = |context: &Context| strftime(context, moment, &spec.replace("%Y", &format!("{year:04}")));
    if aware {
        return text(context);
    }
    // A naive axis holds wall clocks on the UTC reckoning: they print as written.
    text(&Context { zone: ::bind::time_zone::utc(), ..context.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn describe(scale: CaptionScale, title: Option<&str>) -> String {
        let caption = AxisCaption { title: title.map(String::from), scale, bare: false };
        caption.describe(&Context::default(), AxisChannel::X).unwrap()
    }

    fn words(values: &[&str]) -> CaptionScale {
        CaptionScale::Discrete { values: values.iter().map(|v| v.to_string()).collect(), format: None }
    }

    // Expected strings come from `vega-scale`'s own `domainCaption` and
    // `vega-scenegraph`'s `axisCaption` (vega 6.2).

    #[test]
    fn utc_names_its_domain_through_the_axis_format() {
        let scale = CaptionScale::Time {
            utc: true,
            aware: false,
            domain: (1_767_225_600_000.0, 1_780_272_000_000.0),
            format: Some("%b %Y".into()),
        };
        assert_eq!(describe(scale, None), "X-axis for a utc scale with values from January 2026 to June 2026");
    }

    #[test]
    fn time_and_utc_without_a_format_spell_out_the_instant() {
        let utc = CaptionScale::Time { utc: true, aware: false, domain: (1_767_225_600_000.0, 1_780_272_000_000.0), format: None };
        assert_eq!(
            describe(utc, None),
            "X-axis for a utc scale with values from Thursday, 01 January 2026, 12:00:00 AM UTC \
             to Monday, 01 June 2026, 12:00:00 AM UTC"
        );
        let local = CaptionScale::Time { utc: false, aware: false, domain: (0.0, 1_000_000_000_000.0), format: None };
        assert_eq!(
            describe(local, None),
            "X-axis for a time scale with values from Thursday, 01 January 1970, 12:00:00 AM \
             to Sunday, 09 September 2001, 1:46:40 AM"
        );
    }

    #[test]
    fn discrete_lists_every_value_up_to_seven() {
        assert_eq!(describe(words(&["a", "b", "c"]), None), "X-axis for a discrete scale with 3 values: a, b, c");
        assert_eq!(describe(words(&["EMEA"]), None), "X-axis for a discrete scale with 1 value: EMEA");
        let seven = ["a", "b", "c", "d", "e", "f", "g"];
        assert_eq!(
            describe(words(&seven), None),
            "X-axis for a discrete scale with 7 values: a, b, c, d, e, f, g"
        );
    }

    #[test]
    fn discrete_over_seven_ends_with_the_last_value() {
        let eight = ["a", "b", "c", "d", "e", "f", "g", "h"];
        assert_eq!(
            describe(words(&eight), Some("Letter")),
            "X-axis titled 'Letter' for a discrete scale with 8 values: a, b, c, d, e, ending with h"
        );
    }


    #[test]
    fn a_number_format_on_a_discrete_axis_reads_each_value_as_a_number() {
        let scale = CaptionScale::Discrete {
            values: vec!["2".into(), "East".into()],
            format: Some(",.0f".into()),
        };
        assert_eq!(describe(scale, None), "X-axis for a discrete scale with 2 values: 2, NaN");
    }
}
