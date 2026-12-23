//! How a value axis spells its ticks: the ruler and non-compacting `tick_label` a resolved axis
//! carries, the ladder that is labeled with them, and the ghost axis `mirror` asks for.

use bind::context::Context;
use serde::Deserialize;

use ::bind::formats::{suffix_at_register, Notation, Repeat, ResolvedFormat};
use bind::bound::Pad;
use diagnostic::{diag, Diagnostic};
use measure::FontBook;

use super::axis_labels::label_case;
use super::axis_style::AxisStyle;

/// `ResolvedAxisStyle.drawn_tick_values`, the ladder its
/// ruler anchor and its measured `labelPadding` read. A rung a merged scale's
/// nice re-admits is drawn by Vega but never sizes the gutter; a rung past an
/// unbaked edge (`domain_max: None`) sizes it even though Vega drops it.
pub fn drawn_tick_values(ax: &AxisStyle) -> Vec<f64> {
    ax.tick_values
        .iter()
        .copied()
        .filter(|&t| ax.domain_min.is_none_or(|lo| t >= lo) && ax.domain_max.is_none_or(|hi| t <= hi))
        .collect()
}

// ── Ruler overlay ─────────────────────────────────────────────────────────────

pub use ::bind::formats::ruler::RulerConfig;

/// The ghost axis `style.axis_y.mirror` asks for ([`AxisStyle::mirror_ghost`]).
pub struct MirrorGhost {
    /// The ghost's own `format` (`ResolvedMirrorAxis.format`); `None` repeats
    /// the primary's labels.
    pub format: Option<ResolvedFormat>,
    /// The ruler baked for the ghost's own edge when it is not the primary's;
    /// `None` repeats the primary's labels.
    pub ruler: Option<RulerConfig>,
    /// The ladder `format` bakes (`ResolvedMirrorAxis.tick_label`); only ever
    /// beside a `format`.
    pub tick_label: Option<TickLabelConfig>,
    /// The authored Vega expression the ghost's labels are spoken through (`ResolvedMirrorAxis.expr`):
    /// `datum.label` is the label the ghost would otherwise draw.
    pub expr: Option<String>,
    /// The axis's `labels.font.case`, which the ghost's labels wear like the primary's.
    pub case: Option<String>,
    /// The axis the ghost copies: a ghost with an `expr` and no label of its own repeats the primary's
    /// text, and the expression reads it before the case is applied.
    pub(super) primary: Box<AxisStyle>,
}

impl MirrorGhost {
    /// The ghost's own label for each of `ticks`, `None` when it repeats the
    /// primary's: the ghost's `format` paints as a plain value-axis tick
    /// ([`ResolvedFormat::paint_tick`], `compose_axis_format`), its own ruler as
    /// `compose_axis_label_expr` does.
    pub fn labels(&self, context: &Context, ticks: &[f64], primary: &[String]) -> Result<Option<Vec<String>>, String> {
        self.spoken_labels(context, ticks, primary)?
            .map(|labels| labels.iter().map(|label| label_case(self.case.as_deref(), label)).collect())
            .transpose()
    }

    fn spoken_labels(&self, context: &Context, ticks: &[f64], primary: &[String]) -> Result<Option<Vec<String>>, String> {
        let own = self.own_labels(context, ticks)?;
        let Some(src) = &self.expr else { return Ok(own) };
        let base = match own {
            Some(own) => own,
            None => self.uncased_primary(context, ticks, primary)?,
        };
        ticks
            .iter()
            .zip(&base)
            .enumerate()
            .map(|(i, (&tv, label))| {
                crate::labels_expr::speak_value(context, "y", src, tv, label, i, ticks.len(), &crate::labels_expr::env()).map_err(|e| format!("axis_y.mirror.expr: {e}"))
            })
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// The primary's labels before `labels.font.case`, which `primary` (painted, cased) no longer shows.
    /// A label the primary's own formatter does not reproduce (a normalized percent, a hidden log
    /// mantissa) is carried as painted: those hold no letters for the case to change.
    fn uncased_primary(&self, context: &Context, ticks: &[f64], primary: &[String]) -> Result<Vec<String>, String> {
        let axis = &*self.primary;
        let case = self.case.as_deref();
        if !matches!(case, Some("upper" | "lower")) {
            return Ok(primary.to_vec());
        }
        ticks
            .iter()
            .zip(primary)
            .enumerate()
            .map(|(i, (&tv, painted))| {
                let label = format_y_label(context, tv, axis.ruler.as_ref(), axis.tick_label.as_ref(), axis.labels.format.as_ref(), i, ticks.len())?;
                let raw = axis.labels.apply_expr_uncased(context, "y", tv, label, i, ticks.len())?;
                Ok(if label_case(case, &raw)? == *painted { raw } else { painted.clone() })
            })
            .collect()
    }

    /// The labels the ghost's own `format` or ruler bake; `None` when it repeats the primary's.
    fn own_labels(&self, context: &Context, ticks: &[f64]) -> Result<Option<Vec<String>>, String> {
        if let Some(slot) = &self.format {
            return ticks
                .iter()
                .enumerate()
                .map(|(i, &tv)| {
                    match &self.tick_label {
                        Some(tl) => format_y_label(context, tv, None, Some(tl), Some(slot), i, ticks.len()),
                        None => slot.paint_tick(&context.number_locale, tv).map_err(|e| e.to_string()),
                    }
                    .map_err(|e| format!("axis_y.mirror.format: {e}"))
                })
                .collect::<Result<_, _>>()
                .map(Some);
        }
        let Some(ruler) = &self.ruler else { return Ok(None) };
        ticks
            .iter()
            .enumerate()
            .map(|(i, &tv)| format_y_label(context, tv, Some(ruler), None, None, i, ticks.len()))
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// [`Self::labels`], falling back to the `primary` labels it repeats.
    pub fn texts(&self, context: &Context, ticks: &[f64], primary: &[String]) -> Result<Vec<String>, String> {
        match self.labels(context, ticks, primary)? {
            Some(labels) => Ok(labels),
            None => primary.iter().map(|label| label_case(self.case.as_deref(), label)).collect(),
        }
    }

    /// The width of each ghost label, `primary_ws` when it repeats the primary's.
    pub fn widths(
        &self, context: &Context,
        ticks: &[f64],
        primary: &[String],
        primary_ws: &[f64],
        measure: impl Fn(&str) -> Result<f64, String>,
    ) -> Result<Vec<f64>, String> {
        match self.labels(context, ticks, primary)? {
            Some(labels) => labels.iter().map(|label| measure(label)).collect(),
            None => Ok(primary_ws.to_vec()),
        }
    }
}

/// Non-compacting tick-label decision — `ruler`'s sibling for a ladder that
/// does NOT abbreviate (Python's `ResolvedTickLabel`). Mutually exclusive with
/// `RulerConfig`: a resolved axis carries at most one of the two, and is
/// baked ONLY for the unauthored plain-digit default — an author who writes
/// their own non-SI format (e.g. `axis_y.labels.format: currency_whole` →
/// `"$,.0f"`) gets no `tick_label` at all; `labels.format`
/// (`axis.format` on the VL spec) is read directly in that case (measured:
/// charts/line-graphs_2's revenue_formatted).
/// `prefix`/`anchor_at_start` mirror `RulerConfig`'s pair for the
/// non-compacting case: when the author's format carries a currency symbol,
/// the symbol paints on the anchor tick only. `tick_label.anchor_at_start`
/// follows the ruler's sign-aware rule over the drawn ticks (largest positive
/// tick when any exist, else most-negative — baked at resolve; the ruler alone
/// keeps the largest-magnitude tick on an unbaked top edge) and is set only
/// when `prefix` is non-empty (None otherwise).
#[derive(Deserialize, Clone)]
pub struct TickLabelConfig {
    pub format: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub anchor_at_start: Option<bool>,
    /// One pad string per possible trimmed-decimal missing length
    /// (`ResolvedTickLabel.decimal_pad_table`) — appended so every label has
    /// equal rendered advance under a tabular font. Empty when the axis is
    /// non-column-forming or every tick sits at the same decimal depth.
    #[serde(default)]
    pub decimal_pad_table: Vec<String>,
    /// Set only for a ladder-less axis (no baked `tick_values`), where
    /// `format` alone would flatten every tick to plain digits and trade
    /// away k/M compaction. Mutually exclusive with the
    /// prefix/anchor/decimal-pad machinery above — see
    /// `sub_unit_guarded_format`.
    #[serde(default)]
    pub si_format: Option<String>,
    /// The sub-`SUB_UNIT_SCIENTIFIC_FLOOR` register `si_format` falls back
    /// to. It is required whenever `si_format` is set, but `sub_unit_guarded_format` still
    /// treats it as optional.
    #[serde(default)]
    pub scientific_format: Option<String>,
    /// Whether this ladder-less axis's ticks stack into a column (a vertical value axis): the
    /// ladder drawn at render time is labeled at one shared tier, anchored on the top tick when
    /// they do, repeated on every tick when they do not. Set with `si_format`.
    #[serde(default)]
    pub column_forming: Option<bool>,
}

/// The ruler and `tick_label` a ladder is labeled with.
#[derive(Clone, Default)]
pub struct Labeling {
    pub ruler: Option<RulerConfig>,
    pub tick_label: Option<TickLabelConfig>,
}

impl AxisStyle {
    /// How the ladder `ticks` is labeled. The baked ruler and `tick_label` describe the ladder resolve
    /// saw; on an axis a legend view refit ([`Self::refit`]) they are decided again for the ladder
    /// drawn, by the functions resolve decides with (`d3rs::numeral_scale::decide_ruler` and
    /// `decide_tick_label`) over the same inputs. Resolve baked nothing for a format the author wrote
    /// themselves, and that stays as written.
    pub fn labeling(&self, context: &Context, ticks: &[f64], fonts: &FontBook) -> Result<Labeling, String> {
        let baked = Labeling { ruler: self.ruler.clone(), tick_label: self.tick_label.clone() };
        // A ladder-less axis (its ticks are drawn at render time) is labeled as a baked one: one
        // shared tier for the whole ladder.
        let ladderless = self.tick_label.as_ref().filter(|tl| tl.si_format.is_some()).and_then(|tl| tl.column_forming);
        let refitted = self.refit && (self.ruler.is_some() || self.tick_label.is_some());
        let Some(format) = self.labels.format.as_ref().filter(|_| ticks.len() >= 2 && (refitted || ladderless.is_some())) else {
            return Ok(baked);
        };
        let column_forming = ladderless.unwrap_or(self.column_forming);
        let parts = d3rs::format::parse_parts(&format.spec).map_err(|e| format!("{}: {e}", format.spec))?;
        let case = self.labels.font.case.as_deref().unwrap_or("none");
        let edge = self.position.as_deref().filter(|position| matches!(*position, "left" | "right"));
        let fallback = d3rs::numeral_scale::label_align_fallback_fires(self.labels.align.as_deref(), edge, case);
        let inputs = d3rs::numeral_scale::LabelInputs {
            si_format: (parts.type_ == 's').then_some(format.spec.as_str()),
            fixed_decimal_format: (format.is_house() && matches!(parts.type_, 'f' | '%') && parts.precision.is_some_and(|p| p > 0)).then_some(format.spec.as_str()),
            format_is_house: format.is_house(),
            format_affixed: format.has_affix_text(),
            notation: format.notation.map(Notation::as_str),
            repeat: format.repeat.map(Repeat::as_str),
            label_expr_authored: self.labels.expr.is_some(),
            column_forming,
            start_anchored: d3rs::numeral_scale::render_align(self.labels.align.as_deref(), edge, fallback) == Some("left"),
            tabular: self.labels.font.tabular_figures,
        };
        let family = self.labels.font.family.as_deref().unwrap_or_default();
        let drawn: Vec<f64> =
            ticks.iter().copied().filter(|&tick| self.domain_min.is_none_or(|lo| tick >= lo) && self.domain_max.is_none_or(|hi| tick <= hi)).collect();
        let ruler = if self.ruler.is_some() || ladderless.is_some() {
            d3rs::numeral_scale::decide_ruler(&inputs, &drawn).map_err(|e| match e {
                d3rs::numeral_scale::LabelError::ColumnNeedsTabularFont => "a column-forming axis needs a tabular label font".to_string(),
                d3rs::numeral_scale::LabelError::Other(message) => message,
            })?
        } else {
            None
        };
        if let Some(choice) = &ruler {
            // The same magnitude and end keep the ruler resolve baked; another takes its word and width.
            let anchor_at_start = d3rs::numeral_scale::ruler_anchor_at_start(&drawn, self.domain_max.is_some());
            let mut rescaled = match &self.ruler {
                Some(baked_ruler) => {
                    if choice.exponent == baked_ruler.exponent && anchor_at_start == baked_ruler.anchor_at_start {
                        return Ok(baked);
                    }
                    baked_ruler.clone()
                }
                None => RulerConfig::from_choice(choice, &drawn, self.domain_max.is_some()),
            };
            rescaled.anchor_at_start = anchor_at_start;
            rescaled.exponent = choice.exponent;
            rescaled.mode = choice.mode.as_str().to_string();
            rescaled.register = choice.register.clone();
            if choice.reserve {
                rescaled.reservation = measure::reservation::compose_suffix_reservation(
                    &*fonts.measurer(family)?,
                    &suffix_at_register(&context.number_locale, choice.exponent, rescaled.register()?)?,
                    family,
                    &self.labels.font.features,
                )?;
            }
            return Ok(Labeling { ruler: Some(rescaled), tick_label: None });
        }
        if ladderless.is_some() && d3rs::numeral_scale::shared_scale_for_ladder(ticks).is_some() {
            // A compacting ladder the ruler declined (a start-anchored column) stays as resolve baked it.
            return Ok(baked);
        }
        let Some(choice) = d3rs::numeral_scale::decide_tick_label(&inputs, ticks, &drawn)? else {
            // A ruler that no longer applies to a literal format leaves its ticks to the format as written.
            return Ok(Labeling { ruler: None, tick_label: self.tick_label.clone() });
        };
        let pad_table = match choice.precision {
            Some(precision) if choice.pad_decimals => decimal_pad_table(context, &choice.digit_spec, precision, ticks, (family, &self.labels.font.features), fonts)?,
            _ => Vec::new(),
        };
        Ok(Labeling {
            ruler: None,
            tick_label: Some(TickLabelConfig {
                format: choice.digit_spec,
                prefix: choice.prefix,
                anchor_at_start: choice.anchor_at_start,
                decimal_pad_table: pad_table,
                si_format: None,
                scientific_format: None,
                column_forming: None,
            }),
        })
    }
}

/// The pad table that aligns the decimals of `values` printed with `digit_spec`; empty when every
/// value carries the same number of decimals.
fn decimal_pad_table(context: &Context, digit_spec: &str, precision: usize, values: &[f64], (family, features): (&str, &[String]), fonts: &FontBook) -> Result<Vec<String>, String> {
    if !::bind::formats::locale::mixed_fraction_depths(&context.number_locale, digit_spec, values)? {
        return Ok(Vec::new());
    }
    let (digit_unit, dot_unit) = measure::reservation::compose_decimal_units(&*fonts.measurer(family)?, family, features)?;
    Ok(d3rs::numeral_pad::build_decimal_pad_table(precision, &digit_unit, &dot_unit))
}

/// Format a y-axis tick label using the ruler discipline.
///
/// mode "repeat": every non-zero tick carries the magnitude word at the
/// ruler's register ("50k", or "50K" under an authored analytic
/// notation); zero stays bare.
/// mode "anchor" (default): the anchor tick gets the word, the others the
/// invisible reservation padding, so the column width is constant.
/// The exact per-tick choice of a ladder-less axis's `labelExpr`, so both the drawn label
/// (`format_y_label`) and its gutter
/// estimate (`estimated_quantitative_tick_labels`) measure the
/// same string the axis actually paints: magnitude >= 1 takes `si_format`
/// (k/M compaction); below 1 and below `SUB_UNIT_SCIENTIFIC_FLOOR` (and
/// nonzero) takes `scientific_format`; everything else, including zero,
/// takes the plain `format_spec`; `scientific_format` is optional,
/// though it is set whenever `si_format` is.
///
/// `affix` is `Some(anchored)` to wear the authored `labels.format` prefix and suffix on a
/// nonzero tick (`anchored`: the ladder baked an anchor, which fixes the sign placement), and
/// `None` for the bare digits.
pub fn sub_unit_guarded_format(context: &Context,
    value: f64,
    format_spec: &str,
    si_format: &str,
    scientific_format: Option<&str>,
    labels_format: Option<&ResolvedFormat>,
    affix: Option<bool>,
) -> Result<String, String> {
    let sub_unit_sci = scientific_format.filter(|_| value != 0.0 && value.abs() < d3rs::format::SUB_UNIT_SCIENTIFIC_FLOOR);
    let band_spec = if value.abs() >= 1.0 { si_format } else { sub_unit_sci.unwrap_or(format_spec) };
    if let (Some(anchored), Some(slot)) = (affix, labels_format.filter(|s| s.has_affix_text())) {
        if value != 0.0 {
            return slot
                .paint_anchored(&context.number_locale, band_spec, value, anchored)
                .map_err(|e| format!("tick_label affixed spec {band_spec:?}: {e}"));
        }
    }
    if value.abs() >= 1.0 {
        // Only the SI arm takes the format's notation (`numeral_vega_expr(..,
        // tick_label.si_format, fmt.notation)`).
        return match labels_format {
            Some(slot) => slot.bare_digits(&context.number_locale, si_format, value).map_err(|e| e.to_string()),
            None => ::bind::formats::locale::d3_format(&context.number_locale, si_format, value),
        }
        .map_err(|e| format!("tick_label si_format {si_format:?}: {e}"));
    }
    ::bind::formats::locale::d3_format(&context.number_locale, band_spec, value).map_err(|e| format!("tick_label format {band_spec:?}: {e}"))
}


pub fn format_y_label(context: &Context,
    value: f64,
    ruler: Option<&RulerConfig>,
    tick_label: Option<&TickLabelConfig>,
    labels_format: Option<&ResolvedFormat>,
    idx: usize,
    total: usize,
) -> Result<String, String> {
    let Some(ruler) = ruler else {
        // Non-ruler axes: `tick_label.format` is baked only for the
        // *unauthored* default ladder (plain digits, "," grouped — measured:
        // charts/line-graphs_0's revenue_trend_minimal). An author who wrote
        // their own non-SI format (e.g. `axis_y.labels.format: currency_whole` →
        // `"$,.0f"`) gets NO `tick_label` bake at all — the VL spec
        // relies on `labels.format` (`axis.format`) directly in that case
        // (measured: charts/line-graphs_2's revenue_formatted — `tick_label`
        // is `None`, `labels.format` is `"$,.0f"`, no `labelExpr`). So the
        // precedence here mirrors the two real resolve-time outcomes:
        // `tick_label` (baked default) first, then `labels.format` (authored
        // literal). Bar and line always bake one of the two
        // (`_base.yaml:220-232`); scatter's resolve path does not (measured:
        // charts/point-charts_2's team_response_dots resolves with `ruler`,
        // `tick_label`, and `labels.format` all `None`) — that gap is a
        // scatter-specific resolve-time fact, not something this renderer
        // can close, so the plain VL default below is a real fallback for
        // scatter, not dead code.
        if let Some(tl) = tick_label {
            // `si_format` is a THIRD, mutually exclusive shape from the
            // prefix/anchor/decimal-pad machinery below (the
            // house-format docstring): handled first, no ladder to derive a fixed
            // spec from, so magnitude alone (not a baked tick position)
            // picks the register.
            if let Some(si) = tl.si_format.as_deref() {
                let guarded = |affix| sub_unit_guarded_format(context, value, &tl.format, si, tl.scientific_format.as_deref(), labels_format, affix);
                let bare = guarded(None)?;
                // The authored affix wraps the band's digits
                // on every tick, or on the anchor alone once resolve bakes one;
                // zero stays the bare digits.
                let affixed_text = guarded(Some(tl.anchor_at_start.is_some()))?;
                return Ok(match tl.anchor_at_start {
                    None => affixed_text,
                    Some(at_start) if idx == if at_start { 0 } else { total - 1 } => affixed_text,
                    Some(_) => bare,
                });
            }
            // The ladder's affix — the baked currency symbol (`tl.prefix`,
            // folded into the d3 spec so the sign leads it, "−$500") and the
            // authored `labels.format` prefix/suffix — paints on the anchor
            // tick alone (`anchor_at_start` baked: `datum.index === {0|1}`,
            // the first or last drawn tick) or, with `anchor_at_start: None`,
            // on every non-zero tick (`inject_axis_numeral_expr`'s
            // `prefix_present`); a zero tick never wears one.
            let affixed_slot = labels_format.filter(|s| s.has_affix_text());
            let anchor_spec = if tl.prefix.is_empty() {
                tl.format.clone()
            } else {
                d3rs::format::with_symbol(&tl.format, &tl.prefix)
            };
            let anchored = tl.anchor_at_start.is_some();
            let on_anchor = value != 0.0
                && match tl.anchor_at_start {
                    Some(true) => idx == 0,
                    Some(false) => idx + 1 == total,
                    None => true,
                };
            let text = match affixed_slot {
                Some(slot) if on_anchor => slot
                    .paint_anchored(&context.number_locale, &anchor_spec, value, anchored)
                    .map_err(|e| format!("tick_label affixed spec {anchor_spec:?}: {e}"))?,
                Some(slot) => slot
                    .bare_digits(&context.number_locale, &tl.format, value)
                    .map_err(|e| format!("tick_label format {:?}: {e}", tl.format))?,
                None if on_anchor && !tl.prefix.is_empty() => ::bind::formats::locale::d3_format(&context.number_locale, &anchor_spec, value)
                    .map_err(|e| format!("tick_label anchor spec {anchor_spec:?}: {e}"))?,
                None => ::bind::formats::locale::d3_format(&context.number_locale, &tl.format, value)
                    .map_err(|e| format!("tick_label format {:?}: {e}", tl.format))?,
            };
            if tl.decimal_pad_table.is_empty() {
                return Ok(text);
            }
            // The pad slot follows the painted text's own
            // fractional digits, the anchor's
            // symbol and an authored affix included, then the ternary chain
            // selects table[i] on an exact match for i in 0..len-1 and the
            // LAST entry for everything else.
            let (number, suffix) = text.split_at(d3rs::numeral_pad::digits_end(&text, affixed_slot.map_or("", |slot| slot.suffix.as_str())));
            return Ok(format!("{number}{}{suffix}", axis_decimal_pad(context, &tl.decimal_pad_table, number)));
        }
        if let Some(slot) = labels_format {
            return slot.paint_tick(&context.number_locale, value).map_err(|e| format!("labels.format: {e}"));
        }
        // The default (no ruler, no explicit format) axis emits
        // labelExpr `format(datum.value, ",.0~f")` — render exactly that
        // spec (U+2212 minus and all), not a hand-rolled approximation.
        return ::bind::formats::locale::d3_format(&context.number_locale, ",.0~f", value)
            .map_err(|e| format!("default axis format ,.0~f: {e}"));
    };
    let (text, at, reserves) = ruler.paint(&context.number_locale, value, idx, total, labels_format)?;
    Ok(if reserves { format!("{}{}{}", &text[..at], ruler.reservation, &text[at..]) } else { text })
}

/// `text`, one entry of a column of numbers, with its padding composed in the face it paints in: the decimals it lacks of the
/// column's deepest, then the width of the magnitude word it does not wear, both where its digits end.
pub fn column_text(context: &Context, text: &str, pad: Option<&Pad>, (family, features): (&str, &[String]), book: &measure::shaped::FontBook) -> Result<String, Diagnostic> {
    let Some(pad) = pad else { return Ok(text.to_string()) };
    let (number, rest) = text.split_at(pad.at);
    let measurer = book.stack_measurer(family);
    let decimals = if pad.precision == 0 {
        String::new()
    } else {
        let (digit_unit, dot_unit) = measure::reservation::compose_decimal_units(&measurer, family, features).map_err(diag::err_internal)?;
        axis_decimal_pad(context, &d3rs::numeral_pad::build_decimal_pad_table(pad.precision, &digit_unit, &dot_unit), number).to_string()
    };
    let reservation = match &pad.reserve {
        Some(word) => measure::reservation::compose_suffix_reservation(&measurer, word, family, features).map_err(diag::err_internal)?,
        None => String::new(),
    };
    Ok(format!("{number}{decimals}{reservation}{rest}"))
}

/// The entry of a baked pad table an axis label wears: the slot follows the painted text's own
/// fractional digits, an affix included, and the ternary chain takes `table[i]` on an exact match for `i` below the last index and
/// the LAST entry for everything else, a text deeper than the table was built for among them.
pub fn axis_decimal_pad<'a>(context: &Context, table: &'a [String], text: &str) -> &'a str {
    let precision = table.len() as i64 - 2;
    let frac = count_decimals(context, text) as i64;
    let missing = if frac == 0 { precision + 1 } else { precision - frac };
    let last = table.len() - 1;
    usize::try_from(missing).ok().filter(|missing| *missing < last).map_or(table[last].as_str(), |missing| table[missing].as_str())
}

/// The digits after the
/// active locale's decimal mark. Only digits count, so a trailing non-digit
/// (an accounting `)`) does not corrupt the depth.
pub fn count_decimals(context: &Context, s: &str) -> usize {
    d3rs::numeral_pad::fractional_digit_count(s, &context.number_locale.locale.decimal)
}
