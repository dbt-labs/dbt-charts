//! Python's `strftime` as the board's `portable_strftime` painted it on every host, the one copy of the law;
//! `tests/fixtures/py_strftime.json` is the frozen recording of that Python.
//!
//! Python takes four passes over the format, each ported here in its order:
//!
//! 1. `_expand_composites`: `%c`, `%x` and `%X` (bare or under `-`, `_`, `0`) become the time locale's
//!    patterns until none is left.
//! 2. `_apply_padding_modifiers`: the day, month and period names (`%a %A %b %B %p %P`, under any of
//!    those modifiers) become the locale's words; twelve directives Windows' CRT lacks become their
//!    computed values; a padding modifier on a single numeric directive is resolved in Python.
//! 3. `datetime.strftime`'s `wrap_strftime`: `%z`, `%:z`, `%Z` and `%f` become the instant's offset,
//!    zone name and microseconds.
//! 4. `time.strftime`: each run of ASCII characters is `wcsftime`d, and a run from a non-ASCII
//!    character up to the next `%` is copied as written. The host runs on Linux, so this is
//!    glibc's `__strftime_internal` (`time/strftime_l.c`, 2.39) in the wide build, under the `C`
//!    LC_TIME locale (Python never sets it), over the `struct tm` of `timetuple()`: no zone name and
//!    no offset, so a flagged `%Z` reads the host's zone name and a flagged `%z` an offset of zero,
//!    and `%s` reads the wall clock in the host's zone. The hosts run in UTC ([`HOST_ZONE`]).
//!
//! A year before 1000 is not modeled (`wrap_strftime` pads it): a board's timestamp is a recent instant.
//!
//! parity: deleted at render Phase 5 (delete), with the Python it matches.

use crate::calendar::{civil_from_days, days_from_civil, is_leap_year};
use crate::time_format::Locale;

/// The zone of the hosts, which glibc reads for a flagged `%Z` and `%s`.
pub const HOST_ZONE: &str = "UTC";

/// One instant as `portable_strftime` is handed it: an aware `datetime` in a zone.
#[derive(Debug, Clone, PartialEq)]
pub struct Instant {
    /// Microseconds since the epoch.
    pub utc_us: i64,
    /// The zone's offset from UTC at the instant, in seconds.
    pub offset_s: i64,
    /// `tzname()`: the zone's abbreviation at the instant.
    pub zone: String,
    /// `timetuple().tm_isdst`: whether `dst()` is nonzero, `None` for a tzinfo with no `dst()` (`datetime.timezone.utc`, `tm_isdst == -1`).
    pub dst: Option<bool>,
}

/// The wall clock of an [`Instant`], as `timetuple()` breaks it down.
struct Wall {
    year: i32,
    month: u8,
    day: u8,
    hour: i64,
    minute: i64,
    second: i64,
    micro: i64,
    /// 0 = Sunday, as `tm_wday`.
    wday: i64,
    /// 0-based, as `tm_yday`.
    yday: i64,
    /// `tm_isdst`.
    dst: Option<bool>,
}

impl Wall {
    fn of(instant: &Instant) -> Self {
        let wall_us = instant.utc_us + instant.offset_s * 1_000_000;
        let days = wall_us.div_euclid(86_400_000_000);
        let of_day = wall_us.rem_euclid(86_400_000_000);
        let (year, month, day) = civil_from_days(days);
        Wall {
            year,
            month,
            day,
            hour: of_day / 3_600_000_000,
            minute: of_day / 60_000_000 % 60,
            second: of_day / 1_000_000 % 60,
            micro: of_day % 1_000_000,
            wday: (days + 4).rem_euclid(7),
            yday: days - days_from_civil(year, 1, 1),
            dst: instant.dst,
        }
    }

    fn hour12(&self) -> i64 {
        match self.hour % 12 {
            0 => 12,
            h => h,
        }
    }

    /// `date.isocalendar()`: (ISO year, week, weekday 1 = Monday).
    fn iso(&self) -> (i32, i64, i64) {
        let weekday = (self.wday + 6) % 7 + 1;
        let thursday = days_from_civil(self.year, self.month, self.day) - weekday + 4;
        let (iso_year, _, _) = civil_from_days(thursday);
        let week = (thursday - days_from_civil(iso_year, 1, 1)) / 7 + 1;
        (iso_year, week, weekday)
    }

    /// Seconds since the epoch of the wall clock read in [`HOST_ZONE`], glibc's `mktime` for `%s`: a
    /// `tm_isdst` the zone has no rule for moves the clock back the hour summer time would add.
    fn host_epoch_s(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400 + self.hour * 3600 + self.minute * 60 + self.second - 3600 * i64::from(self.dst == Some(true))
    }
}

/// `portable_strftime(instant, format)` in the board's time `locale`. Errors on a locale whose
/// composite patterns expand into themselves (compile rejects such a locale).
pub fn portable_strftime(format: &str, instant: &Instant, locale: &Locale) -> Result<String, String> {
    let wall = Wall::of(instant);
    let expanded = expand_composites(format, locale)?;
    let padded = apply_padding_modifiers(&expanded, &wall, instant, locale);
    let wrapped = wrap_strftime(&padded, &wall, instant);
    Ok(time_strftime(&wrapped, &wall))
}

/// `_expand_composites`: `%%|%[-_0]?([cxX])`, replaced until nothing changes.
fn expand_composites(format: &str, locale: &Locale) -> Result<String, String> {
    let mut current = format.to_string();
    // Each round replaces at least one composite or ends; a pattern that nests deeper than this
    // expands into itself, where Python would never return.
    for _ in 0..64 {
        let chars: Vec<char> = current.chars().collect();
        let mut out = String::new();
        let mut at = 0;
        while let Some(&c) = chars.get(at) {
            let next = chars.get(at + 1).copied();
            if c != '%' {
                out.push(c);
                at += 1;
                continue;
            }
            if next == Some('%') {
                out.push_str("%%");
                at += 2;
                continue;
            }
            let letter_at = if next.is_some_and(|m| "-_0".contains(m)) { at + 2 } else { at + 1 };
            let pattern = match chars.get(letter_at) {
                Some('c') => Some(&locale.date_time),
                Some('x') => Some(&locale.date),
                Some('X') => Some(&locale.time),
                _ => None,
            };
            match pattern {
                Some(pattern) => {
                    out.push_str(pattern);
                    at = letter_at + 1;
                }
                // The regex's optional modifier backtracks: a `%` with no composite is copied alone.
                None => {
                    out.push('%');
                    at += 1;
                }
            }
        }
        if out == current {
            return Ok(out);
        }
        current = out;
    }
    Err(format!("the time locale's %c, %x and %X patterns expand into themselves: {format:?}"))
}

/// `_PADDED_NUMERIC_DIRECTIVES`: where Python resolves a `-`, `_` or `0` modifier itself.
const PADDED_NUMERIC: &str = "CdeGHIjklLmMqQSuUVwWyY";

/// `_DIRECTIVE_COMPUTERS`: the directives Python computes before strftime sees them.
fn computed(letter: char, wall: &Wall, instant: &Instant) -> Option<String> {
    Some(match letter {
        'C' => format!("{:02}", wall.year / 100),
        'e' => format!("{:2}", wall.day),
        'G' => format!("{:04}", wall.iso().0),
        'j' => format!("{:03}", wall.yday + 1),
        'k' => format!("{:2}", wall.hour),
        'l' => format!("{:2}", wall.hour12()),
        'L' => format!("{:03}", wall.micro / 1000),
        'q' => ((wall.month - 1) / 3 + 1).to_string(),
        'Q' => instant.utc_us.div_euclid(1000).to_string(),
        'u' => wall.iso().2.to_string(),
        'V' => format!("{:02}", wall.iso().1),
        'W' => {
            // `_week_monday_first`: week 00 before the year's first Monday.
            let jan1_weekday = (days_from_civil(wall.year, 1, 1) + 3).rem_euclid(7);
            let to_first_monday = (7 - jan1_weekday) % 7;
            if wall.yday < to_first_monday { "00".to_string() } else { format!("{:02}", (wall.yday - to_first_monday) / 7 + 1) }
        }
        _ => return None,
    })
}

/// `d.strftime(f"%{letter}")` for a padded numeric directive Python does not compute.
fn single(letter: char, wall: &Wall) -> String {
    match letter {
        'd' => format!("{:02}", wall.day),
        'H' => format!("{:02}", wall.hour),
        'I' => format!("{:02}", wall.hour12()),
        'm' => format!("{:02}", wall.month),
        'M' => format!("{:02}", wall.minute),
        'S' => format!("{:02}", wall.second),
        'U' => format!("{:02}", (wall.yday - wall.wday + 7) / 7),
        'w' => wall.wday.to_string(),
        'y' => format!("{:02}", wall.year.rem_euclid(100)),
        _ => wall.year.to_string(),
    }
}

/// `_locale_word`: a name directive in the board's locale, `%` escaped for strftime.
fn locale_word(letter: char, wall: &Wall, locale: &Locale) -> String {
    let weekday = wall.wday as usize;
    let month = usize::from(wall.month) - 1;
    let period = usize::from(wall.hour >= 12);
    let word = match letter {
        'a' => locale.short_days.get(weekday).cloned(),
        'A' => locale.days.get(weekday).cloned(),
        'b' => locale.short_months.get(month).cloned(),
        'B' => locale.months.get(month).cloned(),
        'p' => locale.periods.get(period).cloned(),
        _ => locale.periods.get(period).map(|p| p.to_lowercase()),
    };
    word.unwrap_or_default().replace('%', "%%")
}

/// `_apply_padding_modifiers` over `%%|%([-_0])?([A-Za-z])`.
fn apply_padding_modifiers(format: &str, wall: &Wall, instant: &Instant, locale: &Locale) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        if c != '%' {
            out.push(c);
            at += 1;
            continue;
        }
        let next = chars.get(at + 1).copied();
        if next == Some('%') {
            out.push_str("%%");
            at += 2;
            continue;
        }
        let modified = next.filter(|m| "-_0".contains(*m)).filter(|_| chars.get(at + 2).is_some_and(char::is_ascii_alphabetic));
        let letter = match modified {
            Some(_) => chars.get(at + 2).copied(),
            None => next.filter(char::is_ascii_alphabetic),
        };
        let Some(letter) = letter else {
            out.push('%');
            at += 1;
            continue;
        };
        at += if modified.is_some() { 3 } else { 2 };
        let original = || modified.map_or_else(|| format!("%{letter}"), |m| format!("%{m}{letter}"));
        if "aAbBpP".contains(letter) {
            out.push_str(&locale_word(letter, wall, locale));
            continue;
        }
        let Some(modifier) = modified else {
            out.push_str(&computed(letter, wall, instant).unwrap_or_else(original));
            continue;
        };
        if !PADDED_NUMERIC.contains(letter) {
            out.push_str(&original());
            continue;
        }
        let padded = computed(letter, wall, instant).unwrap_or_else(|| single(letter, wall));
        let stripped = padded.trim().trim_start_matches('0');
        let value = if stripped.is_empty() { "0" } else { stripped };
        let width = padded.chars().count();
        match modifier {
            '-' => out.push_str(value),
            '_' => out.push_str(&format!("{value:>width$}")),
            _ => out.push_str(&format!("{value:0>width$}")),
        }
    }
    out
}

/// `format_utcoffset`: `+HHMM`, `+HHMMSS` with a seconds part, `sep` between the fields.
fn utc_offset(offset_s: i64, sep: &str) -> String {
    let sign = if offset_s < 0 { '-' } else { '+' };
    let magnitude = offset_s.abs();
    let (hours, minutes, seconds) = (magnitude / 3600, magnitude / 60 % 60, magnitude % 60);
    if seconds != 0 {
        format!("{sign}{hours:02}{sep}{minutes:02}{sep}{seconds:02}")
    } else {
        format!("{sign}{hours:02}{sep}{minutes:02}")
    }
}

/// `wrap_strftime`: each `%` and the character after it, with `%z`, `%:z`, `%Z` and `%f` replaced.
fn wrap_strftime(format: &str, wall: &Wall, instant: &Instant) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        if c != '%' || at + 1 == chars.len() {
            out.push(c);
            at += 1;
            continue;
        }
        let next = chars.get(at + 1).copied();
        match next {
            Some('z') => out.push_str(&utc_offset(instant.offset_s, "")),
            Some(':') if chars.get(at + 2) == Some(&'z') => {
                out.push_str(&utc_offset(instant.offset_s, ":"));
                at += 1;
            }
            Some('Z') => out.push_str(&instant.zone.replace('%', "%%")),
            Some('f') => out.push_str(&format!("{:06}", wall.micro)),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
        at += 2;
    }
    out
}

/// `time.strftime`: each ASCII run through glibc, the rest up to the next `%` as written.
fn time_strftime(format: &str, wall: &Wall) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let start = at;
        while chars.get(at).is_some_and(|&c| c != '\0' && c.is_ascii()) {
            at += 1;
        }
        if at > start {
            let run: Vec<char> = chars.get(start..at).unwrap_or_default().to_vec();
            out.push_str(&glibc(&run, wall));
        }
        let verbatim = at;
        while chars.get(at).is_some_and(|&c| c != '%') {
            at += 1;
        }
        out.extend(chars.get(verbatim..at).unwrap_or_default());
    }
    out
}

const C_SHORT_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const C_DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const C_SHORT_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const C_MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// glibc's `iso_week_days`: days since the Monday of the ISO week holding `yday`'s Thursday's week.
fn iso_week_days(yday: i64, wday: i64) -> i64 {
    let big_enough_multiple_of_7 = (366 / 7 + 2) * 7;
    yday - (yday - wday + 4 + big_enough_multiple_of_7) % 7 + 4 - 1
}

/// glibc's output buffer with the `add` macro's width padding.
struct Out {
    text: Vec<char>,
}

impl Out {
    /// `add(n, f)`: `width - n` pad characters (zeros under the `0` flag, else spaces), then `chars`.
    fn add(&mut self, width: i64, pad: char, chars: &[char]) {
        let delta = width - chars.len() as i64;
        for _ in 0..delta.max(0) {
            self.text.push(if pad == '0' { '0' } else { ' ' });
        }
        self.text.extend_from_slice(chars);
    }

    /// `cpy(n, s)`: `add` with the case flags applied (C-locale case, ASCII here).
    fn cpy(&mut self, width: i64, pad: char, text: &str, lower: bool, upper: bool) {
        let chars: Vec<char> = text
            .chars()
            .map(|c| if lower { c.to_ascii_lowercase() } else if upper { c.to_ascii_uppercase() } else { c })
            .collect();
        self.add(width, pad, &chars);
    }
}

/// glibc's `__strftime_internal` (wide build, `C` locale) over one run of ASCII characters.
fn glibc(format: &[char], wall: &Wall) -> String {
    let mut out = Out { text: Vec::new() };
    let mut f = 0;
    while let Some(&c) = format.get(f) {
        if c != '%' {
            out.text.push(c);
            f += 1;
            continue;
        }
        let start = f;
        let mut pad = '\0';
        let mut to_upper = false;
        let mut to_lower = false;
        let mut change_case = false;
        f += 1;
        while let Some(&flag) = format.get(f) {
            match flag {
                '_' | '-' | '0' => pad = flag,
                '^' => to_upper = true,
                '#' => change_case = true,
                _ => break,
            }
            f += 1;
        }
        let mut width: i64 = -1;
        if format.get(f).is_some_and(char::is_ascii_digit) {
            width = 0;
            while let Some(digit) = format.get(f).and_then(|d| d.to_digit(10)) {
                width = (width * 10 + i64::from(digit)).min(i64::from(i32::MAX));
                f += 1;
            }
        }
        let modifier = match format.get(f) {
            Some(&m @ ('E' | 'O')) => {
                f += 1;
                Some(m)
            }
            _ => None,
        };
        let format_char = format.get(f).copied();
        // `bad_format`: the directive as written, from its `%` (the nearest one back) through its last character.
        let bad = |out: &mut Out, end: usize, to_lower: bool, to_upper: bool| {
            let from = format.get(..=end).and_then(|head| head.iter().rposition(|&c| c == '%')).unwrap_or(start);
            let text: String = format.get(from..=end).unwrap_or_default().iter().collect();
            out.cpy(width, pad, &text, to_lower, to_upper);
        };
        let Some(format_char) = format_char else {
            // `case '\0'`: a `%` at the end of the run, written as it stands.
            bad(&mut out, f - 1, to_lower, to_upper);
            break;
        };
        let e = modifier == Some('E');
        let o = modifier == Some('O');
        let number = |out: &mut Out, digits: i64, value: i64, pad: char| number(out, width, pad, digits, value, to_lower, to_upper);
        let space_padded = |pad: char| if pad != '0' && pad != '-' { '_' } else { pad };
        let subformat = |out: &mut Out, pattern: &str, to_upper: bool| {
            let text = glibc(&pattern.chars().collect::<Vec<_>>(), wall);
            let text = if to_upper { text.to_ascii_uppercase() } else { text };
            out.add(width, pad, &text.chars().collect::<Vec<_>>());
        };
        let iso = || {
            let (wday, yday) = (wall.wday, wall.yday);
            let mut year = wall.year;
            let mut days = iso_week_days(yday, wday);
            if days < 0 {
                year -= 1;
                days = iso_week_days(yday + 365 + i64::from(is_leap_year(year)), wday);
            } else {
                let next = iso_week_days(yday - (365 + i64::from(is_leap_year(year))), wday);
                if next >= 0 {
                    year += 1;
                    days = next;
                }
            }
            (year, days)
        };
        match format_char {
            '%' if modifier.is_none() => out.add(width, pad, &['%']),
            'a' | 'A' if modifier.is_none() => {
                if change_case {
                    to_upper = true;
                    to_lower = false;
                }
                let names = if format_char == 'a' { &C_SHORT_DAYS } else { &C_DAYS };
                out.cpy(width, pad, names.get(wall.wday as usize).copied().unwrap_or_default(), to_lower, to_upper);
            }
            'b' | 'h' | 'B' if !e => {
                if change_case {
                    to_upper = true;
                    to_lower = false;
                }
                let names = if format_char == 'B' { &C_MONTHS } else { &C_SHORT_MONTHS };
                out.cpy(width, pad, names.get(usize::from(wall.month) - 1).copied().unwrap_or_default(), to_lower, to_upper);
            }
            'c' if !o => subformat(&mut out, "%a %b %e %H:%M:%S %Y", to_upper),
            'C' => number(&mut out, 1, i64::from(wall.year / 100 - i32::from(wall.year % 100 < 0)), pad),
            'x' if !o => subformat(&mut out, "%m/%d/%y", to_upper),
            'D' if modifier.is_none() => subformat(&mut out, "%m/%d/%y", to_upper),
            'd' if !e => number(&mut out, 2, i64::from(wall.day), pad),
            'e' if !e => number(&mut out, 2, i64::from(wall.day), space_padded(pad)),
            'F' if modifier.is_none() => subformat(&mut out, "%Y-%m-%d", to_upper),
            'H' if !e => number(&mut out, 2, wall.hour, pad),
            'I' if !e => number(&mut out, 2, wall.hour12(), pad),
            'k' if !e => number(&mut out, 2, wall.hour, space_padded(pad)),
            'l' if !e => number(&mut out, 2, wall.hour12(), space_padded(pad)),
            'j' if !e => number(&mut out, 3, wall.yday + 1, pad),
            'M' if !e => number(&mut out, 2, wall.minute, pad),
            'm' if !e => number(&mut out, 2, i64::from(wall.month), pad),
            'n' => out.add(width, pad, &['\n']),
            'P' | 'p' => {
                if format_char == 'P' {
                    to_lower = true;
                }
                if change_case {
                    to_upper = false;
                    to_lower = true;
                }
                out.cpy(width, pad, if wall.hour >= 12 { "PM" } else { "AM" }, to_lower, to_upper);
            }
            'R' => subformat(&mut out, "%H:%M", to_upper),
            'r' => subformat(&mut out, "%I:%M:%S %p", to_upper),
            'S' if !e => number(&mut out, 2, wall.second, pad),
            's' => number(&mut out, 1, wall.host_epoch_s(), pad),
            'X' if !o => subformat(&mut out, "%H:%M:%S", to_upper),
            'T' => subformat(&mut out, "%H:%M:%S", to_upper),
            't' => out.add(width, pad, &['\t']),
            'u' => number(&mut out, 1, (wall.wday - 1 + 7) % 7 + 1, pad),
            'U' if !e => number(&mut out, 2, (wall.yday - wall.wday + 7) / 7, pad),
            'V' | 'g' | 'G' if !e => {
                let (year, days) = iso();
                match format_char {
                    'g' => number(&mut out, 2, i64::from((year % 100 + 100) % 100), pad),
                    'G' => number(&mut out, 1, i64::from(year), pad),
                    _ => number(&mut out, 2, days / 7 + 1, pad),
                }
            }
            'W' if !e => number(&mut out, 2, (wall.yday - (wall.wday - 1 + 7) % 7 + 7) / 7, pad),
            'w' if !e => number(&mut out, 1, wall.wday, pad),
            'Y' if !o => number(&mut out, 1, i64::from(wall.year), pad),
            'y' => number(&mut out, 2, i64::from((wall.year % 100 + 100) % 100), pad),
            'Z' => {
                // The wide build copies the zone with no case change, padded by zeros under `0` (or
                // `+`), by nothing under `-`. `tm_zone` is unset, so the zone is the host's.
                let w = if pad == '-' || width < 0 { 0 } else { width };
                let fill = if pad == '0' || pad == '+' { '0' } else { ' ' };
                // glibc names no zone for `tm_isdst < 0`.
                let zone: Vec<char> = if wall.dst.is_none() { Vec::new() } else { HOST_ZONE.chars().collect() };
                for _ in 0..(w - zone.len() as i64).max(0) {
                    out.text.push(fill);
                }
                out.text.extend(zone);
            }
            // glibc prints no offset for `tm_isdst < 0`.
            'z' if wall.dst.is_none() => {}
            'z' => {
                // `tm_gmtoff` is unset: the offset glibc prints is zero.
                out.add(width, pad, &['+']);
                number(&mut out, 4, 0, pad);
            }
            _ => bad(&mut out, f, to_lower, to_upper),
        }
        f += 1;
    }
    out.text.into_iter().collect()
}

/// `do_number` and `do_number_sign_and_padding`: `value` in at least `digits` digits (`width` when
/// wider), zero padded by default, space padded under `_`, unpadded under `-`, then `cpy`'d at the
/// width left over.
fn number(out: &mut Out, width: i64, pad: char, digits: i64, value: i64, to_lower: bool, to_upper: bool) {
    let digits = digits.max(width);
    let mut body = value.unsigned_abs().to_string();
    let negative = value < 0;
    let mut width = width;
    if pad != '-' {
        let padding = digits - body.chars().count() as i64 - i64::from(negative);
        if padding > 0 {
            if pad == '_' {
                for _ in 0..padding {
                    out.text.push(' ');
                }
                width = if width > padding { width - padding } else { 0 };
            } else {
                if negative {
                    out.text.push('-');
                }
                for _ in 0..padding {
                    out.text.push('0');
                }
                width = 0;
                out.cpy(width, pad, &body, to_lower, to_upper);
                return;
            }
        }
    }
    if negative {
        body.insert(0, '-');
    }
    out.cpy(width, pad, &body, to_lower, to_upper);
}
