//! The painter: a value printed through a resolved format
//! under the board's number locale. The d3 digits, an SI letter respelled at the
//! format's notation, then the affix with the sign placed against the prefix. Every
//! painter takes the locale it prints in.

use crate::context::Context;
use diagnostic::Diagnostic;

use super::locale::NumberLocale;
use super::{BareRun, Notation, ResolvedFormat, SignPlacement};
use crate::bound::{AxisLabeling, LabelRun, Rung, Spelling};

impl ResolvedFormat {
    /// `ResolvedFormat.has_affix`.
    pub fn has_affix(&self) -> bool {
        !self.prefix.is_empty() || !self.suffix.is_empty() || self.notation.is_some()
    }

    /// Whether the format authors a prefix or suffix text (no notation).
    pub fn has_affix_text(&self) -> bool {
        !self.prefix.is_empty() || !self.suffix.is_empty()
    }

    /// The keys this format carries beyond its spec, in `ResolvedFormat` order: the ones a
    /// painter must either paint or refuse.
    pub fn carried(&self) -> impl Iterator<Item = &'static str> + '_ {
        [
            ("prefix", !self.prefix.is_empty()),
            ("suffix", !self.suffix.is_empty()),
            ("notation", self.notation.is_some()),
            ("sign_placement", self.sign_placement.is_some()),
            ("repeat", self.repeat.is_some()),
            ("bare_exponent", self.bare.is_some()),
        ]
        .into_iter()
        .filter_map(|(key, set)| set.then_some(key))
    }

    /// The first carried key a value-axis tick painter ([`Self::paint_tick`], or a baked
    /// ladder when `ladder`) leaves unpainted: `repeat` paints only as `every` or on a ladder.
    pub fn unpainted_key(&self, ladder: bool) -> Option<&'static str> {
        let repeat_painted = ladder || self.repeat == Some(super::Repeat::Every);
        self.carried().find(|&key| key == "repeat" && !repeat_painted)
    }

    /// The register a painter spells magnitude letters in: the authored `notation`, else the register the surface
    /// decided for its set of numbers. `None` leaves d3's own letters.
    pub fn spelled(&self) -> Option<Notation> {
        self.notation.or(self.register)
    }

    /// [`Self::spelled`] for a painter whose surface always names a register: a format reaching it with none is a bind bug.
    pub fn registered(&self) -> Result<Notation, Diagnostic> {
        self.spelled().ok_or_else(|| {
            Diagnostic::refused(format!("format {:?} reached a painter that spells its magnitude letters in a register, and its surface decided none", self.raw.as_deref().unwrap_or(&self.spec)))
        })
    }

    /// This format with `register` as its surface's, an authored `notation` still winning.
    pub fn with_register(&self, register: Notation) -> ResolvedFormat {
        ResolvedFormat { register: Some(register), ..self.clone() }
    }

    /// This format's digits alone, as a heat map's color bar prints them: no affix, and no `notation` or register to
    /// respell the spec's magnitude letters.
    pub fn digits_only(&self) -> ResolvedFormat {
        ResolvedFormat { prefix: String::new(), suffix: String::new(), notation: None, register: None, ..self.clone() }
    }

    /// `ResolvedFormat.placement`: the authored placement, else the prefix's default.
    pub fn placement(&self) -> SignPlacement {
        self.sign_placement.unwrap_or_else(|| default_placement(&self.prefix))
    }

    /// The digits the value axis declares the unit of: `value / 10^exponent` with no currency
    /// symbol, magnitude letter or percent sign, grouped. An ordinary label (the run's most common
    /// integer-digit count) pads to the run's places where its own number has them; any other trims
    /// its trailing zeros, up to `decimals`. Every percent label prints the run's places. A nonzero
    /// label below 1 in those units takes one significant digit instead (`0.8`), so the shared
    /// places never print it as `0` or `1`.
    pub fn paint_bare(&self, locale: &NumberLocale, value: f64, run: BareRun) -> Result<String, String> {
        let BareRun { exponent, decimals, ordinary_digits, pad } = run;
        let parts = d3rs::format::parse_parts(&self.spec).map_err(|e| format!("mark label format {:?}: {e}", self.spec))?;
        if !matches!(parts.type_, 's' | '%') {
            return Err(format!("mark label format {:?}: a bare label needs an SI or percent spec", self.spec));
        }
        let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
        let scaled = if exponent >= 0 { value / 10f64.powi(exponent) } else { value * 10f64.powi(-exponent) };
        // Half up on the shortest decimal (`0.15` -> `0.2`), which d3's binary `r` rounds down.
        let (spec, scaled) = if scaled != 0.0 && scaled.abs() < 1.0 {
            let shortest = format!("{:e}", scaled.abs());
            let (mantissa, power) = shortest.split_once('e').ok_or_else(|| format!("{scaled} has no exponent form"))?;
            let mantissa: f64 = mantissa.parse().map_err(|e| format!("{scaled}: {e}"))?;
            let power: i32 = power.parse().map_err(|e| format!("{scaled}: {e}"))?;
            let rounded = (mantissa + 0.5).floor() * 10f64.powi(power);
            (format!("{sign},.{}~f", -power), rounded.copysign(scaled))
        } else if parts.type_ == '%' && scaled != 0.0 {
            (format!("{sign},.{pad}f"), scaled)
        } else if scaled.abs().log10().floor() as i64 + 1 == i64::from(ordinary_digits) {
            (format!("{sign},.{}f", d3rs::numeral_scale::real_places(value, exponent, pad, self.written)), scaled)
        } else if parts.type_ == 's' && self.written > 0 {
            (format!("{sign},.{}f", d3rs::numeral_scale::real_places(value, exponent, decimals, self.written)), scaled)
        } else {
            (format!("{sign},.{decimals}~f"), scaled)
        };
        let painted = super::locale::d3_format(locale, &spec, scaled).map_err(|e| format!("format {spec:?} on {scaled}: {e}"))?;
        Ok(format!("{painted}{}", self.suffix))
    }

    /// The house `percent` / `percent_delta` with its zero-padding spec, as a slot that trims (`40%`, not `40.0%`).
    /// `None` for any other slot, including a redefined name whose spec is not the house one.
    pub fn trimmed_house_percent(&self) -> Option<ResolvedFormat> {
        let raw = self.raw.as_deref().filter(|r| matches!(*r, "percent" | "percent_delta"))?;
        (d3rs::format::predefined_spec(raw).map(|spec| spec.d3) == Some(self.spec.as_str()) && !self.has_affix())
            .then(|| ResolvedFormat { spec: self.spec.replace('%', "~%"), ..self.clone() })
    }

    /// The format value labels with none of their own take from this, their value axis's. `set` is the values the labels
    /// print, `None` where they print something else (normalized shares). A `run` (labels on every mark) beside a visible
    /// house percent axis prints bare percent digits (`percent_run_format`), and beside a house SI one joins the axis's
    /// ladder, which layout decides (the second element). Otherwise the set shares its places: a house SI format each
    /// label with its own letter, a house percent each with its own sign, and a house fixed-point one at the places its
    /// values need (`shared_places`).
    pub fn label_fallback(&self, set: Option<&[f64]>, run: bool, axis_shown: bool) -> Result<(ResolvedFormat, Option<LabelRun>), Diagnostic> {
        let me = &self.with_register(Notation::Narrative);
        let percent = me.is_house() && me.spec.ends_with('%');
        let joins = run && axis_shown;
        if let Some(values) = set.filter(|_| joins && percent) {
            let precision = d3rs::format::parse_parts(&me.spec).map_err(Diagnostic::refused)?.precision;
            if let Some(d3rs::numeral_scale::SetPlaces { decimals, ordinary_digits, pad }) = d3rs::numeral_scale::percent_places(values, precision) {
                return Ok((me.bare_run(Some(BareRun { exponent: -2, decimals, ordinary_digits, pad }))?, None));
            }
            return Ok((me.clone(), None));
        }
        if me.is_house_si() {
            return match set {
                Some(values) if run && axis_shown => Ok((me.clone(), Some(LabelRun { format: me.clone(), values: values.to_vec() }))),
                Some(values) => Ok((me.suffixed_run(values)?, None)),
                None => Ok((me.clone(), None)),
            };
        }
        match set {
            Some(values) if me.is_house() => Ok((me.shared_places(values)?, None)),
            _ => Ok((me.trimmed_house_percent().unwrap_or_else(|| me.clone()), None)),
        }
    }

    /// A pie's slice labels: `values` one set, a house SI format with each label its own letter
    /// ([`Self::suffixed_run`]), any other at the places they share ([`Self::shared_places`]).
    pub fn paint_labels(&self, locale: &NumberLocale, values: &[f64]) -> Result<Vec<String>, Diagnostic> {
        let shared = if self.is_house_si() { self.suffixed_run(values)? } else { self.shared_places(values)? };
        values.iter().map(|&value| shared.paint_label(locale, value)).collect()
    }

    /// A range frame's end labels: `values` one set at the `compact` figures ([`Self::end_values`]), each end in its own
    /// letter, as the axis it stands in for prints its rungs.
    pub fn paint_ends(&self, locale: &NumberLocale, values: &[f64]) -> Result<Vec<String>, Diagnostic> {
        let shared = self.end_format(values, false, d3rs::numeral_scale::Letters::Own)?;
        values.iter().map(|&value| shared.paint_label(locale, value)).collect()
    }

    /// The format a line's end values print in, the set `values`: a house SI format reads at the `compact` format's
    /// figures and the set shares its places (`suffixed_run`); any other is [`Self::label_fallback`]'s.
    pub fn end_values(&self, values: &[f64], axis_shown: bool) -> Result<ResolvedFormat, Diagnostic> {
        self.end_format(values, axis_shown, d3rs::numeral_scale::Letters::Shared)
    }

    fn end_format(&self, values: &[f64], axis_shown: bool, letters: d3rs::numeral_scale::Letters) -> Result<ResolvedFormat, Diagnostic> {
        let me = &self.with_register(Notation::Narrative);
        if !me.is_house_si() {
            return Ok(me.label_fallback(Some(values), false, axis_shown)?.0);
        }
        let compact = d3rs::format::predefined_spec("compact").ok_or_else(|| Diagnostic::refused("no `compact` format".to_string()))?;
        let figures = d3rs::format::parse_parts(compact.d3).map_err(Diagnostic::refused)?.precision.ok_or_else(|| Diagnostic::refused("`compact` has no figures".to_string()))?;
        let spec = d3rs::format::with_precision(&me.spec, figures).map_err(Diagnostic::refused)?;
        ResolvedFormat { spec, keeps_integers: true, ..me.clone() }.lettered_run(values, letters)
    }

    /// This percent or fixed-point format at the places `values` share (`set_places`). A percentage has every digit, so
    /// every label of a percent set prints them all (`41.0%` beside `50.1%`), whole when every value is. A fixed-point
    /// label prints them only where its own number has them ([`Self::at_value`]); its format's own places are a floor,
    /// or a ceiling where it trims them (`,.2~f`: up to two). A set a percent run cannot share keeps the trimmed house
    /// percent, and any other format is unchanged.
    pub fn shared_places(&self, values: &[f64]) -> Result<ResolvedFormat, Diagnostic> {
        // A native format (`duration`, `bytes`) paints its own unit and has no d3 places.
        if d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&self.spec.as_str()) {
            return Ok(self.clone());
        }
        let parts = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?;
        let places = match parts.type_ {
            '%' => d3rs::numeral_scale::percent_places(values, parts.precision).map(|shared| (shared.pad, 0)),
            'f' => match parts.precision {
                Some(own) => {
                    let own = own as u32;
                    let ceiling = d3rs::numeral_scale::Ceiling::Fixed { figures: house_sig_figs()?, cap: parts.trim.then_some(own) };
                    let floor = if parts.trim { 0 } else { own };
                    d3rs::numeral_scale::set_places(values, 0, ceiling, false).map(|shared| (shared.pad.max(floor), floor))
                }
                None => None,
            },
            _ => return Ok(self.clone()),
        };
        let Some((places, floor)) = places else {
            return Ok(self.trimmed_house_percent().unwrap_or_else(|| self.clone()));
        };
        let dot = self.spec.rfind('.').ok_or_else(|| Diagnostic::refused(format!("{:?} has no precision", self.spec)))?;
        let digits = self.spec[dot + 1..].bytes().take_while(u8::is_ascii_digit).count();
        Ok(ResolvedFormat { spec: format!("{}.{places}{}", &self.spec[..dot], self.spec[dot + 1 + digits..].trim_start_matches('~')), places_shared: Some(floor), ..self.clone() })
    }

    /// This house percent as one set prints it: every value at the set's shared places (`41.0%` beside `32.9%`,
    /// `40.0%` beside `3.5%`), whole when every value is (`41% 50%`): a table column, a support row or a KPI value. Any other format is unchanged (a fixed-point format's places
    /// are its author's), and so is a set holding a value out of percent range, whose refusal names the authored spec.
    pub fn shared_percent(&self, values: &[f64]) -> Result<ResolvedFormat, Diagnostic> {
        if !self.is_house() || !self.spec.ends_with('%') || values.iter().any(|&value| value >= super::PERCENT_RANGE_THRESHOLD) {
            return Ok(self.clone());
        }
        let mut shared = self.shared_places(values)?;
        // A column, a support row and a KPI pad a zero with their set.
        if shared.places_shared.is_some() {
            shared.places_shared = d3rs::format::parse_parts(&shared.spec).map_err(Diagnostic::refused)?.precision.map(|places| places as u32);
        }
        Ok(shared)
    }

    /// `run_label_format`: the format a run of labels beside a value axis whose ruler is at `10^exponent` prints in,
    /// without the symbol the axis declares: bare digits in the axis's magnitude at shared decimals when the run joins
    /// it (`run_joins_axis`), else each label with its own letter.
    pub fn si_run(&self, values: &[f64], exponent: i32) -> Result<ResolvedFormat, Diagnostic> {
        if !d3rs::numeral_scale::run_joins_axis(values, exponent) {
            let run = self.suffixed_run(values)?;
            return Ok(ResolvedFormat { suffixed: run.suffixed, floors_under_one: run.floors_under_one, ..self.bare_run(None)? });
        }
        let sig_figs = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?.precision;
        let d3rs::numeral_scale::SetPlaces { decimals, ordinary_digits, pad } = d3rs::numeral_scale::set_places(values, exponent, d3rs::numeral_scale::Ceiling::Figures(sig_figs), true)
            .ok_or_else(|| Diagnostic::refused(format!("a run joining the 10^{exponent} axis has no label in it")))?;
        self.bare_run(Some(BareRun { exponent, decimals, ordinary_digits, pad }))
    }

    /// This format with each label in its own letter: a `labels.field`'s cells, a measure apart from the run whose places
    /// they keep.
    pub fn own_letters(&self) -> ResolvedFormat {
        ResolvedFormat { suffixed: self.suffixed.map(|run| d3rs::numeral_scale::SuffixedRun { letters: d3rs::numeral_scale::Letters::Own, ..run }), ..self.clone() }
    }

    /// This format with `values` sharing the letter and places of the magnitude most of them fall in (`suffixed_run`).
    pub fn suffixed_run(&self, values: &[f64]) -> Result<ResolvedFormat, Diagnostic> {
        self.lettered_run(values, d3rs::numeral_scale::Letters::Shared)
    }

    fn lettered_run(&self, values: &[f64], letters: d3rs::numeral_scale::Letters) -> Result<ResolvedFormat, Diagnostic> {
        let sig_figs = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?.precision;
        let floors = d3rs::numeral_scale::has_strays(values);
        let voters = d3rs::numeral_scale::voters(values, 0, |_| 0);
        let run = sig_figs.and_then(|sig_figs| d3rs::numeral_scale::suffixed_run(&voters, sig_figs, letters));
        let lettered = run.is_some_and(|run| run.tier != 0 || !self.is_house_money());
        Ok(ResolvedFormat { suffixed: run.map(|run| d3rs::numeral_scale::SuffixedRun { written: self.written, ..run }), floors_under_one: self.floors_under_one || (floors && lettered), ..self.clone() })
    }

    /// This format without the symbol or prefix its axis declares, painting `run`'s bare digits or,
    /// when `None`, its own letter.
    fn bare_run(&self, run: Option<BareRun>) -> Result<ResolvedFormat, Diagnostic> {
        Ok(ResolvedFormat { spec: d3rs::format::without_symbol(&self.spec).map_err(Diagnostic::refused)?, prefix: String::new(), bare: run, ..self.clone() })
    }

    /// A value label's text: `paint` of `value`, except that a stray prints as the bound of its set's smallest step
    /// ([`d3rs::numeral_scale::stray_step`]): `<$1` in a [`Self::floors_under_one`] format, `<0.1%` in a shared percent;
    /// any other nonzero value never paints as a zero ([`d3rs::numeral_scale::bounded`]: `<+1`). Hovers and axes paint the
    /// value itself.
    ///
    /// A tiny bar's floor label is one value alone beside its run, so it never takes the run's in-letter step: it bounds
    /// only as a stray (1 prints `1` beside `2,567`, never `<10`).
    pub fn floored<E: From<String>>(&self, value: f64, paint: impl Fn(f64) -> Result<String, E>) -> Result<String, E> {
        match self.stray_step(value)? {
            Some(step) => Ok(d3rs::numeral_scale::bound(value, &paint(step)?)),
            None => d3rs::numeral_scale::bounded(value, paint),
        }
    }

    /// The step a value label of `value` prints as the bound of: in its run's letter, a smaller member under the run's
    /// smallest step ([`d3rs::numeral_scale::SuffixedRun::bound_step`]), else a stray of this format's set.
    fn label_step(&self, value: f64) -> Result<Option<f64>, String> {
        match self.suffixed.and_then(|run| run.bound_step(value)) {
            Some(at) => Ok(Some(at)),
            None => self.stray_step(value),
        }
    }

    /// The step `value` prints as the bound of, as a stray of this format's set ([`Self::floored`]).
    pub fn stray_step(&self, value: f64) -> Result<Option<f64>, String> {
        if self.floors_under_one {
            return Ok(d3rs::numeral_scale::stray_step(value, 0, 0));
        }
        // A percent run beside its axis prints bare digits; its set and its bound are the signed set's.
        if let Some(BareRun { exponent: -2, pad, .. }) = self.bare {
            return Ok(d3rs::numeral_scale::stray_step(value, -2, pad));
        }
        if self.places_shared.is_none() || !self.spec.ends_with('%') {
            return Ok(None);
        }
        let places = d3rs::format::parse_parts(&self.spec)?.precision.ok_or_else(|| format!("shared percent {:?} has no places", self.spec))?;
        Ok(d3rs::numeral_scale::stray_step(value, -2, places as u32))
    }

    /// [`Self::paint_house`] as a value label: a bound where [`Self::label_step`] gives one, else never a zero for a nonzero
    /// value ([`d3rs::numeral_scale::bounded`]).
    pub fn paint_label(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        // A bound's step is no value of the data, so it takes none of its places; a stray under 1 lies under the set's
        // letter, so its step takes none of that either (`<1` beside `412k`, `<0.01k` for 5 beside `1.23k`).
        let step = ResolvedFormat { written: 0, ..self.clone() };
        if let Some(at) = self.label_step(value).map_err(Diagnostic::refused)? {
            let step = if value.abs() < 1.0 { ResolvedFormat { suffixed: None, ..step } } else { step };
            return Ok(d3rs::numeral_scale::bound(value, &step.paint_house(locale, at)?));
        }
        d3rs::numeral_scale::bounded(value, |v| if v == value { self.paint_house(locale, v) } else { step.paint_house(locale, v) })
    }

    /// The value painted through the spec, prefix, suffix, notation and sign placement.
    pub fn paint(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        self.paint_as(locale, &self.at_value(value)?.spec, self.notation, value)
    }

    /// This format as `value` prints it: every shared place (`40.0%` beside `39.8%`), except that a zero
    /// prints only the format's floor (`0` bare). Any other format is unchanged.
    pub fn at_value(&self, value: f64) -> Result<ResolvedFormat, Diagnostic> {
        let Some(floor) = self.places_shared else {
            return self.recorded_at(value);
        };
        let dot = self.spec.rfind('.').ok_or_else(|| Diagnostic::refused(format!("{:?} has no precision", self.spec)))?;
        let digits = self.spec[dot + 1..].bytes().take_while(u8::is_ascii_digit).count();
        let places = self.spec[dot + 1..dot + 1 + digits].parse::<u32>().map_err(|e| Diagnostic::refused(format!("{:?}: {e}", self.spec)))?;
        let exponent = if self.spec.ends_with('%') { -2 } else { 0 };
        // A percentage has every digit; a zero keeps only the format's floor.
        let places = if exponent == -2 && value != 0.0 { places } else { d3rs::numeral_scale::real_places(value, exponent, places, self.written).max(floor) };
        Ok(ResolvedFormat { spec: format!("{}.{places}{}", &self.spec[..dot], &self.spec[dot + 1 + digits..]), ..self.clone() })
    }

    /// A spec that trims (figures under a thousand, or `~f`) as `value`'s recorded places print it: its own reach, the
    /// recorded zeros kept (`9.0` for 9.00 beside 8.90; `12.3`, never `12.30`), money to the cent. Any other format or
    /// value is unchanged.
    fn recorded_at(&self, value: f64) -> Result<ResolvedFormat, Diagnostic> {
        if self.written == 0 || value == 0.0 {
            return Ok(self.clone());
        }
        // No format prints the value's own digits, so the recorded places are all it adds.
        if self.spec.is_empty() {
            let places = d3rs::numeral_scale::real_places(value, 0, self.written, self.written);
            return Ok(ResolvedFormat { spec: format!(".{places}f"), ..self.clone() });
        }
        let parts = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?;
        let reach = match (parts.type_, parts.precision) {
            ('s', Some(figures)) if value.abs() < 1000.0 => (figures as i32 - (value.abs().log10().floor() as i32 + 1)).max(0) as u32,
            ('f', Some(places)) if parts.trim => places as u32,
            _ => return Ok(self.clone()),
        };
        let (symbol, places) = if parts.symbol { ("$", 2) } else { ("", d3rs::numeral_scale::real_places(value, 0, reach, self.written)) };
        let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
        Ok(ResolvedFormat { spec: format!("{sign}{symbol},.{places}f"), ..self.clone() })
    }

    /// A hover's number: one digit past the spec's precision, its trailing zeros trimmed, so a hover tells more than the
    /// axis or a value label and never pads a value past the digits it carries (`80`, not `80.0`). A spec with no
    /// precision, a currency spec (money reads to its cents) or a native one paints as [`Self::paint`].
    pub fn paint_hover(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        self.paint_as(locale, &self.hover_spec(value)?, Some(self.registered()?), value)
    }

    /// A chart's summary sentence: a hover's digits, read as prose in the register the format decided.
    pub fn paint_prose(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        self.paint_as(locale, &self.hover_spec(value)?, Some(self.registered()?), value)
    }

    /// `value` spelled whole at the places the step of the ladder `rungs` needs (`set_places`): a house SI value with its
    /// own letter at `notation` (`10.25k`, never `10.3k`), a house fixed-point or percent one at the step's places (`40%`,
    /// never `40.0%`). A house SI zero, a ladder with no step and any other format print as [`Self::paint_house`].
    pub fn paint_rung(&self, locale: &NumberLocale, rungs: &[f64], value: f64) -> Result<String, Diagnostic> {
        if !self.is_house() || d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&self.spec.as_str()) {
            return self.paint_house(locale, value);
        }
        let parts = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?;
        if rungs.len() > 1 && matches!(parts.type_, 'f' | '%') && parts.precision.is_some_and(|precision| precision > 0) {
            let (prefix, digit_spec, _) = d3rs::numeral_scale::non_compacting_tick_format(&self.spec, rungs).map_err(Diagnostic::refused)?;
            let spec = if prefix.is_empty() { digit_spec } else { d3rs::format::with_symbol(&digit_spec, &prefix) };
            return self.paint_as(locale, &spec, self.spelled(), value);
        }
        if parts.type_ != 's' {
            return self.paint_house(locale, value);
        }
        match d3rs::numeral_scale::rung_places(rungs, value) {
            Some((tier, places)) if value.abs() >= 1.0 => {
                let figures = d3rs::numeral_scale::integer_digit_count(value / 10f64.powi(tier)) + places;
                self.paint_as(locale, &d3rs::format::with_precision(&self.spec, figures as usize).map_err(Diagnostic::refused)?, self.spelled(), value)
            }
            // Under 1, the places as significant digits (`r`), so house money still prints its cents.
            Some((_, places)) if value != 0.0 => {
                let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
                let lead = format!("{sign}{}{}", if parts.symbol { "$" } else { "" }, if parts.comma { "," } else { "" });
                self.paint_as(locale, &format!("{lead}.{}~r", (places as i32 + value.abs().log10().floor() as i32 + 1).max(1)), None, value)
            }
            _ => self.paint_house(locale, value),
        }
    }

    /// [`Self::paint_house`] at a hover's digits ([`Self::paint_hover`]'s spec).
    pub fn paint_house_hover(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        ResolvedFormat { spec: self.hover_spec(value)?, ..self.clone() }.paint_house(locale, value)
    }

    /// `format_mark_label` with the house register: a predefined SI format paints a sub-1 value through its plain
    /// significant-digit sibling, or its exponential one below `SUB_UNIT_SCIENTIFIC_FLOOR`, and
    /// from 1 up at its notation, else the narrative register. Any other format is [`Self::paint`].
    pub fn paint_house(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        if let Some(run) = self.bare {
            return self.paint_bare(locale, value, run).map_err(Diagnostic::refused);
        }
        if !self.is_house_si() {
            return self.paint(locale, value);
        }
        if let Some(painted) = self.paint_in_letter(locale, value)? {
            return Ok(painted);
        }
        if let Some(spec) = self.run_spec(value)? {
            return self.paint_as(locale, &spec, Some(self.registered()?), value);
        }
        // Past a thousand the figures name a tier, where a recorded place has nothing to add.
        if self.written > 0 && value.abs() < 1000.0 {
            return self.paint_as(locale, &self.at_value(value)?.spec, Some(self.registered()?), value);
        }
        if value.abs() < 1.0 {
            return self.paint_as(locale, &self.sub_unit_band(value)?, None, value);
        }
        let spec = if self.keeps_integers { self.whole_spec(value)? } else { self.spec.clone() };
        self.paint_as(locale, &spec, Some(self.registered()?), value)
    }

    /// A member of this [`Self::suffixed_run`] outside its magnitude, in the run's letter
    /// ([`d3rs::numeral_scale::SuffixedRun::in_tier_places`]): `$1,205k` beside `$973k`, `14,700,000` in a run written out.
    fn paint_in_letter(&self, locale: &NumberLocale, value: f64) -> Result<Option<String>, Diagnostic> {
        let Some((run, places)) = self.suffixed.and_then(|run| Some((run, run.in_tier_places(value)?))) else {
            return Ok(None);
        };
        let parts = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?;
        let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
        // Digits written past the letter's three are grouped, whatever the SI spec's own comma (`1,205k`).
        let spec = format!("{sign}{},.{places}f", if parts.symbol { "$" } else { "" });
        let scaled = value / 10f64.powi(run.tier);
        let digits = d3rs::format::format(&locale.locale, &spec, scaled).map_err(|e| Diagnostic::refused(format!("format {spec:?} on {scaled}: {e}")))?;
        let word = if run.tier == 0 { String::new() } else { super::lanes::suffix_at_register(locale, run.tier, self.registered()?).map_err(Diagnostic::refused)? };
        let body = digits.strip_suffix(locale.currency_suffix(&spec)).unwrap_or(&digits);
        let digits = format!("{body}{word}{}", &digits[body.len()..]);
        let (sign, body) = split_sign(&digits);
        Ok(Some(self.wear(self.placement(), sign, body)))
    }

    /// The spec a label of this [`Self::suffixed_run`] prints `value` at ([`d3rs::numeral_scale::SuffixedRun::precision`]),
    /// `None` for a format with no run or a value outside its tier.
    fn run_spec(&self, value: f64) -> Result<Option<String>, Diagnostic> {
        // House money under a thousand prints whole units or cents (`cents_spec`), never a run's tenths.
        let Some((run, (precision, trim))) = self.suffixed.filter(|run| run.tier != 0 || !self.is_house_money()).and_then(|run| Some((run, run.precision(value)?))) else {
            return Ok(None);
        };
        let parts = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?;
        let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
        let symbol = if parts.symbol { "$" } else { "" };
        Ok(Some(match run.unsuffixed_places(value, precision) {
            Some(places) => format!("{sign}{symbol},.{places}f"),
            None => format!("{sign}{symbol}{}.{precision}{}s", if parts.comma { "," } else { "" }, if trim { "~" } else { "" }),
        }))
    }

    /// This SI spec at the figures that keep every integer digit of `value` ([`d3rs::numeral_scale::whole_figures`]).
    fn whole_spec(&self, value: f64) -> Result<String, Diagnostic> {
        let figures = d3rs::format::parse_parts(&self.spec).map_err(Diagnostic::refused)?.precision.ok_or_else(|| Diagnostic::refused(format!("{:?} has no figures", self.spec)))?;
        d3rs::format::with_precision(&self.spec, d3rs::numeral_scale::whole_figures(value, figures)).map_err(Diagnostic::refused)
    }

    /// This SI format as `value` prints it alone, a set of one ([`Self::suffixed_run`]): `1.0k` for 1,002, `1k` for 1,000,
    /// `132k` for 132,400, `996k` for 996,400. Any other format is unchanged.
    pub fn run_of_one(&self, value: f64) -> Result<ResolvedFormat, Diagnostic> {
        if !d3rs::format::parse_parts(&self.spec).is_ok_and(|parts| parts.type_ == 's') {
            return Ok(self.clone());
        }
        let spec = match self.suffixed_run(&[value])?.run_spec(value)? {
            Some(spec) => spec,
            None => self.whole_spec(value)?,
        };
        Ok(ResolvedFormat { spec, ..self.clone() })
    }

    /// The spec a house SI format prints `value` in (`sub_unit_guarded_format`): its own from 1 up,
    /// else its plain significant-digit sibling, or its exponential one below
    /// `SUB_UNIT_SCIENTIFIC_FLOOR`.
    fn sub_unit_band(&self, value: f64) -> Result<String, Diagnostic> {
        if value.abs() >= 1.0 {
            return Ok(self.spec.clone());
        }
        let (digit, scientific) = d3rs::format::sub_unit_specs(&self.spec).map_err(Diagnostic::refused)?;
        Ok(if value != 0.0 && value.abs() < d3rs::format::SUB_UNIT_SCIENTIFIC_FLOOR { scientific } else { digit })
    }

    /// [`Self::paint`] with the digits' spec and notation overridden: the house
    /// register's sub-unit and narrative variants of one format.
    pub fn paint_as(
        &self,
        locale: &NumberLocale,
        spec: &str,
        notation: Option<Notation>,
        value: f64,
    ) -> Result<String, Diagnostic> {
        let digits = self.digits(locale, spec, notation, value)?;
        let (sign, body) = split_sign(&digits);
        Ok(self.wear(self.placement(), sign, body))
    }

    /// A numeric span's `Δ` row (a span tooltip): the unsigned extent when no bar runs backwards
    /// (`rises_only`), else the signed move with its sign against the prefix (`sign_affixed_expr`), at a
    /// hover's digits ([`Self::paint_hover`]).
    pub fn span_difference(&self, locale: &NumberLocale, rises_only: bool, start: f64, end: f64) -> Result<String, Diagnostic> {
        let magnitude = (end - start).abs();
        if rises_only {
            return self.paint_hover(locale, magnitude);
        }
        let digits = self.digits(locale, &self.hover_spec(magnitude)?, Some(self.registered()?), magnitude)?;
        Ok(self.wear(self.placement(), if end >= start { "+" } else { "\u{2212}" }, &digits))
    }

    /// A plain value-axis tick (`compose_axis_format`): the zero
    /// tick bare, without the affix or the spec's own currency symbol; every other tick
    /// is [`Self::paint`].
    pub fn paint_tick(&self, locale: &NumberLocale, value: f64) -> Result<String, Diagnostic> {
        if value != 0.0 {
            return self.paint(locale, value);
        }
        let bare = match self.spec.as_str() {
            "bytes" | "duration" => self.spec.clone(),
            spec => d3rs::format::without_symbol(spec).map_err(Diagnostic::refused)?,
        };
        self.digits(locale, &bare, None, value)
    }

    /// A rung of a ladder the engine does not bake, printed as Vega's axis prints it: `rung` is
    /// the tick of the ladder that wears an anchored affix (`None` for a gutter estimate, which dresses
    /// every candidate). A house SI format's estimate candidate prints at its own magnitude
    /// (`sub_unit_guarded_format`): the SI spec from 1 up, else the plain significant-digit
    /// sibling, or the exponential one below 1e-10, every nonzero one wearing the affix; its drawn
    /// rungs are [`Self::label_unbaked`]'s shared tier. Any other format with an anchored affix
    /// wears it on that tick alone (`affix_tick_label`); without one, every tick prints
    /// [`Self::paint_tick`].
    pub fn paint_unbaked_rung(
        &self,
        locale: &NumberLocale,
        value: f64,
        rung: Option<Option<f64>>,
    ) -> Result<String, Diagnostic> {
        let affixed = !self.prefix.is_empty() || !self.suffix.is_empty();
        let anchored = self.repeat == Some(super::Repeat::Anchor) && affixed;
        if !self.is_house_si() {
            return match rung {
                Some(worn) if anchored => {
                    if worn == Some(value) && value != 0.0 {
                        self.paint_anchored(locale, &self.spec, value, true)
                    } else {
                        self.bare_digits(locale, &self.spec, value)
                    }
                }
                _ => self.paint_tick(locale, value),
            };
        }
        let band = &self.sub_unit_band(value)?;
        if affixed && value != 0.0 {
            return self.paint_anchored(locale, band, value, anchored);
        }
        self.bare_digits(locale, band, value)
    }

    /// The rungs of a numeric x whose domain depends on the plot's width, `ticks` (d3's at Vega's count for its target), each by
    /// [`Self::paint_counted`].
    pub fn counted_rungs(&self, locale: &NumberLocale, ticks: Vec<f64>, labeling: &AxisLabeling) -> Result<Vec<Rung>, Diagnostic> {
        ticks.iter().map(|&value| Ok(Rung::spelled(value, Spelling::plain(self.paint_counted(locale, &ticks, value, labeling)?)))).collect()
    }

    /// `value` on a counted ladder `rungs`: a house SI axis with no `labels.expr` spells it with its own letter ([`Self::paint_rung`]:
    /// `2k`, not a shared tier); any other axis paints [`Self::paint_tick`] at the places of the set `rungs`.
    pub fn paint_counted(&self, locale: &NumberLocale, rungs: &[f64], value: f64, labeling: &AxisLabeling) -> Result<String, Diagnostic> {
        if self.is_house_si() && !labeling.label_expr { self.paint_rung(locale, rungs, value) } else { self.at_set_places(labeling, rungs)?.paint_tick(locale, value) }
    }

    /// `ticks` labeled as Vega's axis labels a ladder the engine does not bake: a house SI ladder
    /// at one shared tier and a house money one as a baked one is, any other format's rungs each
    /// by [`Self::paint_unbaked_rung`].
    pub fn label_unbaked(
        &self, context: &Context,
        locale: &NumberLocale,
        ticks: Vec<f64>,
        labeling: &AxisLabeling,
    ) -> Result<Vec<Rung>, Diagnostic> {
        if self.is_house_si() || self.is_house_fixed_money() {
            // A house SI or money ladder drawn at render time is labeled as a baked one is
            // (`rung_text`), its affix and currency symbol included.
            let texts = crate::families::cartesian::rung_text(context, self, labeling, &ticks, &ticks)?;
            return Ok(ticks.into_iter().zip(texts).map(|(value, spelling)| Rung::spelled(value, spelling)).collect());
        }
        let format = self.at_set_places(labeling, &ticks)?;
        // A column writes it on its topmost label; a row on its last tick.
        let worn = if labeling.column_forming { d3rs::numeral_scale::Anchor::of(true, labeling.reversed).rung(&ticks) } else { ticks.last().copied() };
        ticks
            .into_iter()
            .map(|value| Ok(Rung::spelled(value, Spelling::plain(format.paint_unbaked_rung(locale, value, Some(worn))?))))
            .collect()
    }

    /// A house percent at the places the set `ticks` needs, as a value axis picks them (`decide_tick_label`); any other
    /// format as it is.
    pub(crate) fn at_set_places(&self, labeling: &AxisLabeling, ticks: &[f64]) -> Result<Self, Diagnostic> {
        let mut format = self.clone();
        if self.is_house() && self.spec.ends_with('%') {
            if let Some((_, spec)) = crate::families::cartesian::tick_label_spec(self, labeling, ticks)? {
                format.spec = spec;
            }
        }
        Ok(format)
    }

    /// A ladder tick's affixed digits: `spec` at this format's
    /// notation inside its affix. A prefix written once per ladder, authored or the spec's own
    /// currency symbol, stands ahead of the sign ([`sign_on_digits`]).
    pub fn paint_anchored(
        &self,
        locale: &NumberLocale,
        spec: &str,
        value: f64,
        anchored: bool,
    ) -> Result<String, Diagnostic> {
        let digits = self.digits(locale, spec, self.notation, value)?;
        if anchored {
            return Ok(format!("{}{}{}", self.prefix, sign_on_digits(&digits), self.suffix));
        }
        let (sign, body) = split_sign(&digits);
        Ok(self.wear(self.placement(), sign, body))
    }

    /// A ladder tick's bare digits at this format's notation
    /// (`numeral_vega_expr(datum.value, tick_label.format, fmt.notation)`).
    pub fn bare_digits(&self, locale: &NumberLocale, spec: &str, value: f64) -> Result<String, Diagnostic> {
        self.digits(locale, spec, self.notation, value)
    }

    /// The d3 digits of `value` under `locale`, an SI letter respelled at `notation`.
    pub(super) fn digits(
        &self,
        locale: &NumberLocale,
        spec: &str,
        notation: Option<Notation>,
        value: f64,
    ) -> Result<String, Diagnostic> {
        if spec.is_empty() && (self.has_affix() || notation.is_some()) {
            return Err(Diagnostic::refused(
                "format spec is empty — an affixed or notated format needs a d3 spec",
            ));
        }
        let cents = self.cents_spec(locale, spec, value)?;
        let spec = cents.as_deref().unwrap_or(spec);
        let d3 = |spec: &str, value: f64| d3rs::format::format(&locale.locale, spec, value);
        // The two natives with a Vega arm (`VEGA_ARMS`); `bytes` speaks the board's
        // locale, `duration` has no digits a locale changes.
        if spec == "bytes" {
            let (number, unit) = d3rs::native::bytes(value, d3).map_err(Diagnostic::refused)?;
            return Ok(format!("{number}{unit}"));
        }
        if spec == "duration" {
            let (number, unit) = d3rs::native::predefined_native(spec, value)
                .map_err(Diagnostic::refused)?
                .ok_or_else(|| Diagnostic::refused("duration is not an engine native"))?;
            return Ok(format!("{number}{unit}"));
        }
        let digits = d3(spec, value).map_err(|e| Diagnostic::refused(format!("format {spec:?} on {value}: {e}")))?;
        if d3rs::format::parse_parts(spec).map_err(Diagnostic::refused)?.type_ != 's' {
            return Ok(digits);
        }
        let body = digits.strip_suffix(locale.currency_suffix(spec)).unwrap_or(&digits);
        let (number, letter) = split_si_suffix(body);
        // d3's raw `G` reads as gigabytes: an unnotated SI format spells billions in
        // the analytic register, as the ruler does.
        let notation = match notation {
            Some(notation) => notation,
            None if letter == "G" => Notation::Analytic,
            None => return Ok(digits),
        };
        Ok(match locale.magnitude_word(letter, notation.as_str()).map_err(Diagnostic::refused)? {
            Some(word) => format!("{number}{word}{}", &digits[body.len()..]),
            None => digits,
        })
    }

    /// The two-decimal spec (none under a currency with no minor unit) that replaces a house money
    /// format's significant digits for `value`; `None` where they stand.
    fn cents_spec(&self, locale: &NumberLocale, spec: &str, value: f64) -> Result<Option<String>, Diagnostic> {
        // Recorded places print money to the cent, a whole amount's zeros included.
        let recorded = self.written > 0 && value != 0.0 && value.abs() < 1000.0;
        if !self.is_house_money() || !(recorded || d3rs::format::money_prints_cents(value)) {
            return Ok(None);
        }
        let parts = d3rs::format::parse_parts(spec).map_err(Diagnostic::refused)?;
        // A money column written out (`$,.0f`) takes its cents as its figures do.
        if !matches!(parts.type_, 's' | 'r') && !(parts.type_ == 'f' && parts.precision == Some(0)) {
            return Ok(None);
        }
        let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
        let symbol = if parts.symbol { "$" } else { "" };
        let places = if locale.whole_currency { 0 } else { 2 };
        Ok(Some(format!("{sign}{symbol},.{places}f")))
    }

    /// `affix_signed`: `body` inside the prefix and suffix,
    /// `sign` placed against the prefix.
    fn wear(&self, placement: SignPlacement, sign: &str, body: &str) -> String {
        if self.prefix.is_empty() {
            return format!("{sign}{body}{}", self.suffix);
        }
        match placement {
            SignPlacement::AfterPrefix => format!("{}{sign}{body}{}", self.prefix, self.suffix),
            SignPlacement::BeforePrefix => format!("{sign}{}{body}{}", self.prefix, self.suffix),
        }
    }
}

/// `text` with the sign that leads its currency symbol moved onto its digits (`−$5` as `$−5`), as a table column writes
/// it under a prefix it prints once.
pub fn sign_on_digits(text: &str) -> String {
    let (sign, body) = split_sign(text);
    let at = body.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    format!("{}{sign}{}", &body[..at], &body[at..])
}

/// `default_sign_placement`: a prefix ending in whitespace is a
/// word or code (`CHF −500`), anything else a glued symbol (`−US$500`).
fn default_placement(prefix: &str) -> SignPlacement {
    if prefix.chars().next_back().is_some_and(d3rs::py_str::is_py_space) {
        SignPlacement::AfterPrefix
    } else {
        SignPlacement::BeforePrefix
    }
}

/// Where a painted numeral's digits stand in its text, in chars: how many lead them (a prefix, a minus sign) and how many
/// they span, first digit to last, with the grouping and decimal marks between. What follows is the tail (a suffix, a
/// magnitude word). Lead, run and tail rejoin to the painted text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigitRun {
    pub lead: usize,
    pub len: usize,
}

impl DigitRun {
    /// The run of `text`, or `None` where it holds no digit (`n/a`).
    pub fn of(text: &str) -> Option<DigitRun> {
        let mut digits = text.chars().enumerate().filter(|(_, c)| c.is_ascii_digit()).map(|(at, _)| at);
        let first = digits.next()?;
        let last = digits.last().unwrap_or(first);
        Some(DigitRun { lead: first, len: last + 1 - first })
    }
}

/// d3's leading sign and the digits after it.
fn split_sign(digits: &str) -> (&str, &str) {
    match digits.chars().next() {
        Some(c @ ('\u{2212}' | '+' | '-')) => digits.split_at(c.len_utf8()),
        _ => ("", digits),
    }
}

/// A d3 SI string split after its last digit: the number and the SI letter (`12.3M`).
pub fn split_si_suffix(s: &str) -> (&str, &str) {
    match s.char_indices().rev().find(|(_, c)| c.is_ascii_digit()) {
        Some((i, _)) => s.split_at(i + 1),
        None => (s, ""),
    }
}

/// A hover's share of its whole (`%: 49.5%`), a card printing the share beside its value: the `.0%` a share's axis reads,
/// one place past it. `shares` are the set it belongs to (a stack's column, a pie's slices): each prints the digits its ratio
/// has up to the places the set takes ([`d3rs::numeral_scale::percent_places`]), so 38 of 115 prints `33.0%` beside
/// `19.1%`. A set that shares no places prints each share alone ([`ResolvedFormat::paint_hover`]).
pub fn hover_share(locale: &NumberLocale, share: f64, shares: &[f64]) -> Result<String, Diagnostic> {
    let format = ResolvedFormat { spec: ".0%".into(), register: Some(super::hover_register(2)), ..ResolvedFormat::default() };
    match d3rs::numeral_scale::percent_places(shares, Some(1)) {
        Some(places) => ResolvedFormat { spec: format!(".{}%", places.pad), ..format }.paint(locale, share),
        None => format.paint_hover(locale, share),
    }
}

impl ResolvedFormat {
    /// The spec at one place past its precision for `value` alone, trailing zeros trimmed (`,.1f` -> `,.2~f`;
    /// `.3~s` -> `.4~s`): [`Self::paint_hover`]'s spec. A house SI value takes its places from `set_places` and prints
    /// `.4~f` under a thousand, where a label carries no SI letter; an authored SI spec keeps its letter. A spec with no
    /// precision, a currency spec or a native one is its own; one d3 cannot read fails where it paints.
    fn hover_spec(&self, value: f64) -> Result<String, Diagnostic> {
        use d3rs::numeral_scale::{run_tier, set_places, Ceiling};
        let spec = self.spec.as_str();
        if matches!(spec, "bytes" | "duration") || spec.contains('$') {
            return Ok(spec.to_string());
        }
        // The precision is the spec's last `.` with digits after it: a `.` fill sits ahead of the precision and has none.
        let Some(dot) = spec.rfind('.') else { return Ok(spec.to_string()) };
        let digits = spec[dot + 1..].bytes().take_while(u8::is_ascii_digit).count();
        let Ok(precision) = spec[dot + 1..dot + 1 + digits].parse::<usize>() else { return Ok(spec.to_string()) };
        let head = &spec[..dot];
        let tail = spec[dot + 1 + digits..].trim_start_matches('~');
        // Recorded places are digits of the number, which a hover never trims.
        let kept = if value == 0.0 { 0 } else { d3rs::numeral_scale::real_places(value, 0, precision as u32 + 1, self.written) };
        if self.written > 0 && kept > 0 && (tail.is_empty() || tail == "f" || (tail == "s" && value.abs() < 1000.0)) {
            return Ok(format!("{head}.{kept}f"));
        }
        // One place past the format is rule 10 itself: a lone value has no set to vote, so only a house SI hover takes its places (and its letter) from `set_places`.
        let Some(tier) = run_tier(value).filter(|_| value.is_finite() && tail == "s" && self.is_house_si()) else {
            return Ok(format!("{head}.{}~{tail}", precision + 1));
        };
        // Zero votes for nothing and prints `0` at any precision.
        let Some(places) = set_places(&[value], tier, Ceiling::Figures(Some(precision + 1)), true) else { return Ok(spec.to_string()) };
        Ok(if tier == 0 { format!("{head}.{}~f", places.decimals) } else { format!("{head}.{}~s", places.ordinary_digits + places.decimals) })
    }
}

/// The significant figures a house value label carries: the house `number` format's.
fn house_sig_figs() -> Result<usize, Diagnostic> {
    let spec = d3rs::format::predefined_spec("number").ok_or_else(|| Diagnostic::refused("the house `number` format is missing".to_string()))?;
    d3rs::format::parse_parts(spec.d3).map_err(Diagnostic::refused)?.precision.ok_or_else(|| Diagnostic::refused(format!("the house `number` format {:?} sets no figures", spec.d3)))
}

#[cfg(test)]
mod suffixed_run_tests {
    use super::*;
    use crate::formats::locale::NumberLocale;

    const DAILY30: [f64; 6] = [4920.0, 5100.0, 5700.0, 10830.0, 11010.0, 9990.0];

    fn house(spec: &str) -> ResolvedFormat {
        ResolvedFormat { spec: spec.to_string(), raw: Some("number".to_string()), register: Some(Notation::Narrative), ..ResolvedFormat::default() }
    }

    fn painted(format: &ResolvedFormat, values: &[f64]) -> Vec<String> {
        values.iter().map(|value| format.paint_house(&NumberLocale::en_us(), *value).unwrap()).collect()
    }

    #[test]
    fn a_suffixed_run_beside_no_axis_prints_the_runs_places_and_keeps_a_larger_labels_own_zero() {
        let (format, _) = house(".3~s").label_fallback(Some(&DAILY30), true, false).unwrap();
        assert_eq!(painted(&format, &DAILY30), ["4.92k", "5.10k", "5.70k", "10.8k", "11.0k", "9.99k"]);
    }

    #[test]
    fn a_suffixed_run_beside_an_axis_it_does_not_join_prints_the_same_places() {
        let format = house(".3~s").si_run(&DAILY30, 6).unwrap();
        assert_eq!(painted(&format, &DAILY30), ["4.92k", "5.10k", "5.70k", "10.8k", "11.0k", "9.99k"]);
    }

    #[test]
    fn a_value_under_one_prints_as_the_bound_beside_an_axis_it_does_not_join_as_it_does_beside_none() {
        let values = [412_000.0, 380_000.0, 455_000.0, 0.4];
        let locale = NumberLocale::en_us();
        let beside_axis = house(".3~s").si_run(&values, 6).unwrap();
        let (beside_none, _) = house(".3~s").label_fallback(Some(&values), true, false).unwrap();
        assert_eq!(beside_axis.paint_label(&locale, 0.4).unwrap(), "<1");
        assert_eq!(beside_none.paint_label(&locale, 0.4).unwrap(), "<1");
    }

    #[test]
    fn shared_fixed_places_print_only_where_the_raw_value_has_them() {
        let values = [40.5, 30.0, 29.25];
        let locale = NumberLocale::en_us();
        let shared = house(",.2~f").shared_places(&values).unwrap();
        assert_eq!(values.map(|v| shared.paint(&locale, v).unwrap()), ["40.5", "30", "29.3"]);
        let floored = house(",.1f").shared_places(&values).unwrap();
        assert_eq!(floored.paint(&locale, 30.0).unwrap(), "30.0", "an untrimmed spec's own places are a floor");
    }

    #[test]
    fn a_suffixed_run_shortens_a_stray_and_trims_its_zeros() {
        let values = [412_000.0, 380_000.0, 455_000.0, 8040.0];
        let (format, _) = house("$.3~s").label_fallback(Some(&values), true, false).unwrap();
        assert_eq!(painted(&format, &values), ["$412k", "$380k", "$455k", "$8k"]);
    }
}

#[cfg(test)]
mod numeric_x_percent_tests {
    use super::*;

    fn labels(raw: Option<&str>, ticks: &[f64]) -> Vec<String> {
        let format = ResolvedFormat { spec: ".1%".into(), raw: raw.map(str::to_string), ..ResolvedFormat::default() };
        let labeling = AxisLabeling { chart_id: "c".into(), family: "scatter".into(), column_forming: false, reversed: false, label_expr: false, tabular: true, start_anchored: false, align: None, literal_forced_right: false, axis_key: "axis_x" };
        format.counted_rungs(&NumberLocale::en_us(), ticks.to_vec(), &labeling).unwrap().into_iter().map(|rung| rung.text).collect()
    }

    /// One rung that needs a decimal gives it to every label in the set; a set of whole percents drops `.0`.
    #[test]
    fn a_house_percent_takes_the_places_its_set_needs() {
        assert_eq!(labels(Some("percent"), &[0.4, 0.425, 0.45]), ["40.0%", "42.5%", "45.0%"]);
        assert_eq!(labels(Some("percent"), &[0.4, 0.45, 0.5]), ["40%", "45%", "50%"]);
    }

    #[test]
    fn a_hand_written_percent_prints_as_written() {
        assert_eq!(labels(None, &[0.4, 0.45, 0.5]), ["40.0%", "45.0%", "50.0%"]);
    }
}
