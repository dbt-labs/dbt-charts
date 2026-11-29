//! A value cut into the lanes it draws in (`compile/format_value.py`'s `format_kpi_parts`): the prefix, the
//! number, and the suffix (the magnitude word, a percent sign, an authored suffix). The one copy of the lane
//! law: the KPI, the table, the custom filters and the chart-renderer all paint through it.

use diagnostic::{codes, Diagnostic};

use super::{locale, paint::split_si_suffix, Notation, ResolvedFormat, SignPlacement};

/// A table column's one baked magnitude: its values divide by `10^exponent` and print through the fixed-point
/// `digit_spec`, the magnitude word set once in the suffix lane. `repeat` is the shared scale's
/// `SuffixMode.REPEAT`.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnScale {
    pub exponent: i32,
    pub digit_spec: String,
    pub repeat: bool,
}

impl ResolvedFormat {
    /// The format as `format_kpi_parts` reads it (`resolve_format_parts`).
    pub fn parts(&self) -> FormatParts<'_> {
        FormatParts {
            spec: Some(&self.spec),
            raw: self.raw.as_deref(),
            prefix: &self.prefix,
            suffix: &self.suffix,
            notation: self.notation.map(Notation::as_str),
            placement: self.placement(),
        }
    }
}

impl ColumnScale {
    pub fn scaled(&self) -> ScaledColumn<'_> {
        ScaledColumn { exponent: self.exponent, digit_spec: &self.digit_spec, repeat: self.repeat }
    }
}

/// Python's `str.strip()` / `.lstrip()` / `.rstrip()`: the whitespace set is
/// `str.isspace`, not Rust's `trim`. `format_kpi_parts` merges an affix lane
/// with `.lstrip()` (prefix) and `.rstrip()` (suffix) under `keep_affix_gaps`
/// (`compile/format_value.py:379-382`) and with `.strip()` otherwise; the KPI
/// and the table share these.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(d3rs::py_str::is_py_space)
}

pub fn py_lstrip(s: &str) -> &str {
    s.trim_start_matches(d3rs::py_str::is_py_space)
}

pub fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(d3rs::py_str::is_py_space)
}

/// The affix step of `format_kpi_parts` (`compile/format_value.py:379-390`):
/// the `(prefix, suffix)` lanes of a numeric cell from its authored and
/// d3-embedded pieces. Under `keep_affix_gaps` only the far edge of each lane
/// is stripped (`.lstrip()` / `.rstrip()`), so an authored gap against the
/// number survives; otherwise both edges go and the locale's own gap between
/// digits and its currency or percent sign is put back. The KPI and the table
/// share it.
pub fn merge_affix_lanes(
    explicit_prefix: &str,
    d3_prefix: &str,
    magnitude_suffix: &str,
    d3_suffix: &str,
    explicit_suffix: &str,
    keep_affix_gaps: bool,
) -> (String, String) {
    let prefix = format!("{explicit_prefix}{d3_prefix}");
    let suffix = format!("{magnitude_suffix}{d3_suffix}{explicit_suffix}");
    if keep_affix_gaps {
        return (py_lstrip(&prefix).to_string(), py_rstrip(&suffix).to_string());
    }
    let mut prefix = py_strip(&prefix).to_string();
    let mut suffix = py_strip(&suffix).to_string();
    if !py_strip(d3_prefix).is_empty() {
        prefix.push_str(&d3_prefix[py_rstrip(d3_prefix).len()..]);
    }
    if !py_strip(d3_suffix).is_empty() && py_strip(magnitude_suffix).is_empty() {
        suffix = format!("{}{suffix}", &d3_suffix[..d3_suffix.len() - py_lstrip(d3_suffix).len()]);
    }
    (prefix, suffix)
}

/// The affix step of a native formatter (`format_value.py:272-275`): the
/// authored prefix is `.lstrip()`ped under `keep_affix_gaps` (`.strip()`ped
/// otherwise) and the suffix is the unit followed by the `.rstrip()`ped
/// authored suffix.
pub fn native_affix_lanes(
    explicit_prefix: &str,
    unit: &str,
    explicit_suffix: &str,
    keep_affix_gaps: bool,
) -> (String, String) {
    let prefix = if keep_affix_gaps { py_lstrip(explicit_prefix) } else { py_strip(explicit_prefix) };
    (prefix.to_string(), format!("{unit}{}", py_rstrip(explicit_suffix)))
}

/// A format's fields as `format_kpi_parts` reads them (`resolve_format_parts`);
/// the default is no format.
#[derive(Default)]
pub struct FormatParts<'a> {
    pub spec: Option<&'a str>,
    /// The predefined name the spec was resolved from (`ResolvedFormat.raw`);
    /// the house rules (analytic notation, the sub-unit floor) key on it.
    pub raw: Option<&'a str>,
    pub prefix: &'a str,
    pub suffix: &'a str,
    pub notation: Option<&'a str>,
    pub placement: SignPlacement,
}

/// A table column's shared magnitude as one row sees it
/// (`ResolvedColumnSharedScale`). Production's authored
/// `notation` overrides the scale's register (`format_value.py:319-323`):
/// `FormatParts.notation` picks the word's register over the mode's.
pub struct ScaledColumn<'a> {
    pub exponent: i32,
    pub digit_spec: &'a str,
    /// `SuffixMode.REPEAT` picks the narrative register; else analytic. Every
    /// nonzero row paints the word either way: a magnitude changes the value.
    pub repeat: bool,
}

/// `format_kpi_parts`' switches.
#[derive(Default)]
pub struct PartsOptions<'a> {
    /// d3's raw SI letter stays the magnitude suffix (`native=`).
    pub native: bool,
    pub keep_affix_gaps: bool,
    pub sign_in_prefix: bool,
    /// The column declares its unit once, so a `$` leads the digits whatever
    /// the locale's placement (`anchored=`).
    pub anchored: bool,
    pub shared_scale: Option<ScaledColumn<'a>>,
    /// The board's plain-digit sibling of each adaptive member (`currency`,
    /// `number`), resolved against its `style.formats`
    /// (`board_style.sub_unit_specs`); a member without an entry refuses. None
    /// reads the engine's predefined siblings.
    pub sub_unit_specs: Option<&'a std::collections::BTreeMap<String, String>>,
    /// The cell's own JSON number, for a caller whose production twin keeps an
    /// integer cell an `int` (the table; the KPI coerces to float first). A
    /// refusal quotes it as that type's `repr`.
    pub cell: Option<&'a serde_json::Number>,
}

/// `format_kpi_parts`' lanes, and the same pieces as `format_value` wraps
/// them (`format_d3(value, spec, prefix, suffix)`): the authored affixes raw,
/// outer whitespace included, around the number and its magnitude word, which
/// is what a width measurement reads.
#[derive(Debug, Clone, PartialEq)]
pub struct KpiParts {
    pub prefix: String,
    pub number: String,
    pub suffix: String,
    pub measured_prefix: String,
    pub measured_suffix: String,
}

/// Format a numeric cell into its `(prefix, number, suffix)` lanes.
///
/// Mirrors `format_kpi_parts` (`compile/format_value.py:194-391`), the one
/// reading of the lane law for the KPI (`kpi.py:364-371`: no shared scale, no
/// anchor, the sign placed into the prefix) and the table's numeric lanes
/// (`table.py:2618-2626`: `keep_affix_gaps`, `anchored`, the column's shared
/// scale). The currency and percent affixes are the active locale's: d3 never
/// sees the `$`, so a suffix currency (`1.235 €`) and a percent with a gap
/// (`50,0 %`) land in the suffix lane with their gap.
pub fn format_kpi_parts(value: f64, f: &FormatParts, o: &PartsOptions) -> Result<KpiParts, Diagnostic> {
    let (explicit_prefix, explicit_suffix) = (f.prefix, f.suffix);
    // The spec is resolved; the house rules key on the predefined name it was
    // resolved from (`parts.raw` / `is_house`, format_value.py:255-256).
    let is_house = f.raw.is_some_and(d3rs::format_spec::is_number_name);
    let mut format_spec = f.spec.unwrap_or("").to_string();

    // A shared scale has baked the column's one magnitude, so a per-row
    // decision would second-guess that vote (format_value.py:258-262).
    if o.shared_scale.is_none() {
        if let Some((raw, fallback)) = f.raw.and_then(|raw| Some((raw, d3rs::format::sub_unit_fallback(raw)?))) {
            let sibling = match o.sub_unit_specs {
                Some(siblings) => siblings
                    .get(raw)
                    .map(String::as_str)
                    .ok_or_else(|| format!("payload carries no sub-unit spec for {raw:?}"))?,
                None => d3rs::format::sub_unit_engine_spec(fallback),
            };
            format_spec = d3rs::format::sub_unit_spec_for_value(&format_spec, sibling, value)?;
        }
    }

    // format_value.py:264-275: a native formatter knows its own unit; the
    // authored affix rides around number-and-unit.
    if let Some((number, unit)) = d3rs::native::predefined_native(&format_spec, value).map_err(Diagnostic::refused)? {
        let (prefix, number) = if o.sign_in_prefix {
            let (prefix, _, number) = sign_into_prefix(explicit_prefix, "", &number, f.placement);
            (prefix, number)
        } else {
            (explicit_prefix.to_string(), number)
        };
        let (prefix_lane, suffix_lane) = native_affix_lanes(&prefix, &unit, explicit_suffix, o.keep_affix_gaps);
        return Ok(KpiParts {
            prefix: prefix_lane,
            number,
            suffix: suffix_lane,
            measured_prefix: explicit_prefix.to_string(),
            measured_suffix: format!("{unit}{explicit_suffix}"),
        });
    }

    check_percent_range(value, o.cell, &format_spec)?;

    let locale = locale::active_number_locale();
    let mut d3_prefix = String::new();
    // As `format_value` prints it, gap included; the lanes carry it stripped.
    let mut magnitude_word = String::new();
    let mut d3_suffix = String::new();
    let mut number_str;
    if format_spec.is_empty() {
        // format_value.py:363-372: no spec is exact digits, an integral value
        // below 1e15 through d3's `,d` (a negative zero is `0`) and every
        // other float through `,.2f`, under the board's locale; d3 supplies
        // the house minus.
        number_str = if value == value.trunc() && value.abs() < 1e15 {
            locale::d3_format(",d", if value == 0.0 { 0.0 } else { value })?
        } else {
            locale::d3_format(d3rs::format::SUB_UNIT_NUMBER_SPEC, value)?
        };
    } else {
        if format_spec.contains('$') {
            [d3_prefix, d3_suffix] =
                if o.anchored { [locale.currency_front(), String::new()] } else { locale.locale.currency.clone() };
        }
        let format_spec_clean = format_spec.replace('$', "");
        let effective_notation: Option<String> = f.notation.map(str::to_string).or_else(|| {
            if is_house {
                Some("analytic".to_string())
            } else {
                None
            }
        });
        if let Some(scale) = &o.shared_scale {
            // The column's one baked magnitude, never the value's own SI
            // letter (format_value.py:300-331).
            number_str = locale::d3_format(scale.digit_spec, value / 10_f64.powi(scale.exponent))?;
            if value != 0.0 && !number_str.chars().any(|c| ('1'..='9').contains(&c)) {
                // Too small for the column's decimals: the grid's smallest
                // step as a bound, never a bare zero.
                let decimals = d3rs::format::parse_parts(scale.digit_spec)?
                    .precision
                    .ok_or_else(|| format!("baked digit spec {:?} has no precision", scale.digit_spec))?;
                let step = 10_f64.powi(-(decimals as i32)).copysign(value);
                let bound = if value > 0.0 { "<" } else { ">" };
                number_str = format!("{bound}{}", locale::d3_format(scale.digit_spec, step)?);
            }
            if value != 0.0 {
                let analytic = match f.notation {
                    None => !scale.repeat,
                    Some("analytic") => true,
                    Some("narrative") => false,
                    Some(other) => {
                        return Err(Diagnostic::refused(format!(
                            "format notation {other:?} is neither analytic nor narrative"
                        )))
                    }
                };
                magnitude_word = suffix_at_register(scale.exponent, analytic)?;
            }
        } else if format_spec_clean.ends_with('s') {
            let raw_formatted = locale::d3_format(&format_spec_clean, value)?;
            let (num_part, si_char) = split_si_suffix(&raw_formatted);
            number_str = num_part.to_string();
            if !MAGNITUDE_CHARS.contains(&si_char) {
                // Not a recognized magnitude prefix (e.g. milli/micro) — stays
                // glued to the number string, matching production's loop that
                // only substitutes for a key it has a table entry for
                // (the locale's `magnitudes`). Checked before the
                // native/notation branch below: an unrecognized char must stay
                // glued regardless of notation, not just on the native path.
                number_str = raw_formatted;
            } else if o.native || effective_notation.is_none() {
                magnitude_word = si_char.to_string();
            } else {
                magnitude_word = printed_magnitude_word(si_char, effective_notation.as_deref().unwrap_or(""))?;
            }
        } else {
            number_str = locale::d3_format(&format_spec_clean, value)?;
        }
        if format_spec.contains('%') {
            if let Some(stripped) = number_str.strip_suffix(locale.locale.percent.as_str()) {
                d3_suffix = locale.locale.percent.clone();
                number_str = stripped.to_string();
            }
        }
    }

    // The lane drops the word's leading gap: the painter carries it as
    // geometry (format_value.py's `.strip()`).
    let magnitude_suffix = py_strip(&magnitude_word);
    let measured_prefix = format!("{explicit_prefix}{d3_prefix}");
    let measured_suffix = format!("{magnitude_word}{d3_suffix}{explicit_suffix}");
    // format_value.py:374-391.
    let (explicit_prefix, d3_prefix, number) = if o.sign_in_prefix {
        sign_into_prefix(explicit_prefix, &d3_prefix, py_strip(&number_str), f.placement)
    } else {
        (explicit_prefix.to_string(), d3_prefix, py_strip(&number_str).to_string())
    };
    let (prefix, suffix) = merge_affix_lanes(
        &explicit_prefix,
        &d3_prefix,
        magnitude_suffix,
        &d3_suffix,
        explicit_suffix,
        o.keep_affix_gaps,
    );
    Ok(KpiParts { prefix, number, suffix, measured_prefix, measured_suffix })
}

// SI prefixes production splits out of a magnitude suffix (format_d3.py's
// _D3_TO_ANALYTIC/_D3_TO_NARRATIVE keys). Anything else stays glued to the
// number string, unstripped — matches the production loop, which only
// recognizes these characters.
const MAGNITUDE_CHARS: [&str; 8] = ["k", "M", "G", "T", "P", "E", "Z", "Y"];

/// `_check_percent_range` (`format_value.py:78-93`): a `%` spec that does not
/// open with `+` (the delta formats) is fed ratios, so a value of 10 or more
/// is a forgotten division by 100 and refuses; a negative value is a real loss ratio and never does. The refusal quotes the value
/// as production holds it (`{value!r}`): the cell's own number when the caller
/// kept it, else the float compared.
pub fn check_percent_range(
    value: f64,
    cell: Option<&serde_json::Number>,
    format_spec: &str,
) -> Result<(), Diagnostic> {
    let ratio_shaped = value >= 10.0;
    if !format_spec.ends_with('%') || format_spec.starts_with('+') || !ratio_shaped {
        return Ok(());
    }
    let quoted = cell.map_or_else(|| serde_json::json!(value), |n| serde_json::Value::Number(n.clone()));
    Err(Diagnostic::new(&codes::ERR_PERCENT_RANGE, [("format_spec", serde_json::json!(format_spec)), ("value", quoted)]))
}

/// `_sign_into_prefix` (`format_value.py:178-191`): the number's leading sign
/// (`split_leading_sign`, `text/format_d3.py:539-543`: `−`, `+` or `-`) moves
/// ahead of both prefixes, or, `after_prefix` with an authored prefix, sits
/// between it and d3's `$`, which joins the number lane. No prefix: untouched.
fn sign_into_prefix(
    explicit_prefix: &str,
    d3_prefix: &str,
    number: &str,
    placement: SignPlacement,
) -> (String, String, String) {
    if explicit_prefix.is_empty() && d3_prefix.is_empty() {
        return (String::new(), String::new(), number.to_string());
    }
    let (sign, digits) = match number.chars().next() {
        Some(c @ ('\u{2212}' | '+' | '-')) => number.split_at(c.len_utf8()),
        _ => ("", number),
    };
    if !explicit_prefix.is_empty() && placement == SignPlacement::AfterPrefix {
        return (explicit_prefix.to_string(), String::new(), format!("{sign}{d3_prefix}{digits}"));
    }
    (format!("{sign}{explicit_prefix}"), d3_prefix.to_string(), digits.to_string())
}

/// The magnitude word for a shared-scale exponent at a register
/// (`numeral_scale.py::suffix_at_register`): the active locale's word, which
/// carries its own gap, none for en-US (analytic `"K"`, narrative `"k"`). An
/// exponent outside the four tiers a shared scale can land on is refused by
/// name.
pub fn suffix_at_register(exponent: i32, analytic: bool) -> Result<String, String> {
    let letter = match exponent {
        3 => "k",
        6 => "M",
        9 => "G",
        12 => "T",
        _ => return Err(format!("magnitude exponent {exponent} is not a shared-scale tier (3/6/9/12)")),
    };
    let notation = if analytic { "analytic" } else { "narrative" };
    Ok(locale::active_number_locale()
        .magnitude_word(letter, notation)?
        .expect("k, M, G and T are magnitude letters"))
}

/// The active locale's magnitude word for d3's SI letter at `notation`, as
/// `format_value` prints it, behind the gap it carries (a no-break space or
/// none; `display-text/locale/magnitude_words.json`). Any other letter is returned as is.
fn printed_magnitude_word(d3_suffix: &str, notation: &str) -> Result<String, String> {
    Ok(locale::active_number_locale().magnitude_word(d3_suffix, notation)?.unwrap_or_else(|| d3_suffix.to_string()))
}

