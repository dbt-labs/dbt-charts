//! Python's `clock_hides_zone`: a `style.timestamp.format` that prints a clock time must show the
//! board's zone, or the footer's time reads as nobody's.

use board_model::style::style::Style;
use d3rs::py_strftime::{portable_strftime, Instant};
use diagnostic::{diag, Diagnostic, ModelPath};
use jiff::{civil, tz::TimeZone, Timestamp};

const CLOCK_HIDES_ZONE: &str = "style.timestamp.format prints a clock time but never shows the board's zone; add %Z or %z, e.g. '%H:%M %Z'";

/// The refusal when the root's timestamp format prints a clock time without naming `zone`.
pub(crate) fn check(style: &Style, zone: &str) -> Result<(), Diagnostic> {
    let format = style.timestamp.format.as_str();
    if format == "auto" {
        return Ok(());
    }
    let zone = TimeZone::get(zone).map_err(|e| diag::err_internal(e.to_string()))?;
    let locale = serde_json::from_str(display_text::locale::time_locale("en-US").map_err(diag::err_internal)?)
        .map_err(|e| diag::err_internal(e.to_string()))?;
    for month in [1, 7] {
        let wall = civil::date(2026, month, 1).at(9, 30, 0, 0);
        let probe = zone.to_ambiguous_zoned(wall).compatible().map_err(|e| diag::err_internal(e.to_string()))?.timestamp();
        let shown = at(format, probe, &zone, &locale)?;
        let later = Timestamp::from_second(probe.as_second() + 3600).map_err(|e| diag::err_internal(e.to_string()))?;
        if shown == at(format, later, &zone, &locale)? {
            return Ok(());
        }
        let info = zone.to_offset_info(probe);
        let seconds = info.offset().seconds();
        let sign = if seconds < 0 { '-' } else { '+' };
        let minutes = seconds.unsigned_abs() / 60;
        let mut names = vec![info.abbreviation().to_string(), format!("{sign}{:02}{:02}", minutes / 60, minutes % 60)];
        if seconds == 0 {
            names.extend(["UTC".to_string(), "GMT".to_string()]);
        }
        let shown = shown.to_uppercase();
        if !names.iter().any(|name| !name.is_empty() && shown.contains(name.as_str())) {
            return Err(diag::err_validation_field("style.timestamp.format", CLOCK_HIDES_ZONE)
                .at_path(ModelPath(["style", "timestamp", "format"].map(String::from).to_vec())));
        }
    }
    Ok(())
}

fn at(format: &str, instant: Timestamp, zone: &TimeZone, locale: &d3rs::time_format::Locale) -> Result<String, Diagnostic> {
    let info = zone.to_offset_info(instant);
    let py = Instant {
        utc_us: instant.as_microsecond(),
        offset_s: i64::from(info.offset().seconds()),
        zone: info.abbreviation().to_string(),
        dst: Some(info.dst().is_dst()),
    };
    portable_strftime(format, &py, locale).map_err(diag::err_internal)
}
