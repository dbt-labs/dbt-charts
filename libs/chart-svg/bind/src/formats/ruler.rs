//! The magnitude ruler's label law: how a tick of a ladder that compacts is spelled
//! (`vl_field_maps.py`'s ruler `labelExpr`, `ResolvedRulerAxis.suffix_string`). One function
//! for bind's rungs and layout's [`RulerConfig`] labels.

use serde::Deserialize;

use super::locale::active_number_locale;
use super::{suffix_at_register, ResolvedFormat, SignPlacement};

/// Ruler overlay on a continuous axis.
///
/// The anchor tick (last when anchor_at_start=false, first when true) gets the
/// magnitude word at the ruler's register (`"K"` for exponent=3,
/// `ResolvedRulerAxis.suffix_string`, `_base.py:161-163`). All others get the
/// reservation padding string.
#[derive(Deserialize, Clone, PartialEq)]
pub struct RulerConfig {
    pub exponent: i32,
    #[serde(default)]
    pub mode: String,
    pub digit_spec: String,
    pub anchor_at_start: bool,
    /// The measured pad a non-anchor tick reserves for the magnitude word; layout composes it
    /// (`compose_suffix_reservation`), bind never measures, so a bound ladder's rungs hold `""`.
    pub reservation: String,
    /// Currency symbol to render on a tick (production's labelExpr:
    /// `datum.index === <anchor> ? format(v, "$<spec>") : ...`). Carried by
    /// the anchor tick alone or by every non-zero tick — see `prefix_repeats`
    /// below, which decides which. Required on `ResolvedRulerAxis` (a
    /// frozen dataclass field, baked by `ruler_digit_format`) — the empty
    /// string means "no currency".
    pub prefix: String,
    /// Whether the currency `prefix` carries on EVERY non-zero tick
    /// (`compile/resolve/style/scale.py`: `prefix_repeats=not
    /// column_forming`) rather than the anchor tick alone — independent of
    /// `mode`/`suffix_present` (`vl_field_maps.py`'s own `prefix_present`
    /// ternary, gated on `ruler.prefix_repeats`, never `ruler.mode`).
    /// `#[serde(default)]` (anchor-only, the pre-#8803 shape) so the many
    /// hand-built fixtures predating this field keep deserializing; a real
    /// resolved payload always bakes it explicitly.
    #[serde(default)]
    pub prefix_repeats: bool,
    /// The register the magnitude word is spelled in (`_build_ruler`,
    /// `scale.py:149-151`: the authored notation, else analytic for an
    /// ANCHOR-mode scale and narrative for REPEAT), baked on every ruler.
    pub register: String,
}

impl RulerConfig {
    /// The ruler `choice` labels the ladder `drawn` with, anchored at the end `drawn` and the baked
    /// top decide (`ruler_anchor_at_start`). The reservation is measured, so layout fills it.
    pub fn from_choice(choice: &d3rs::numeral_scale::RulerChoice, drawn: &[f64], top_baked: bool) -> Self {
        Self {
            exponent: choice.exponent,
            mode: choice.mode.as_str().to_string(),
            digit_spec: choice.digit_spec.clone(),
            anchor_at_start: d3rs::numeral_scale::ruler_anchor_at_start(drawn, top_baked),
            reservation: String::new(),
            prefix: if choice.currency { "$".to_string() } else { String::new() },
            prefix_repeats: choice.prefix_repeats,
            register: choice.register.clone(),
        }
    }

    /// Whether the ruler's words are analytic (`"K"`) or narrative (`"k"`),
    /// per the baked `register`.
    pub fn analytic(&self) -> Result<bool, String> {
        match self.register.as_str() {
            "analytic" => Ok(true),
            "narrative" => Ok(false),
            other => Err(format!(
                "ruler register {other:?} is neither analytic nor narrative"
            )),
        }
    }
}

impl RulerConfig {
    /// The label of tick `idx` of `total`, without its reservation, and the byte offset at which
    /// the reservation pad sits in it (`None`: the tick reserves nothing). A repeat ruler's every
    /// non-zero tick wears the word; an anchor ruler's anchor does, and every other tick (the
    /// anchor too, at zero) pads for it, between its digits and any trailing currency or affix.
    pub fn paint(
        &self,
        value: f64,
        idx: usize,
        total: usize,
        labels_format: Option<&ResolvedFormat>,
    ) -> Result<(String, Option<usize>), String> {
        let divisor = 10f64.powi(self.exponent);
        let is_anchor = if self.anchor_at_start {
            idx == 0
        } else {
            idx + 1 == total
        };
        // Production's `digit_expr_combined` gates the currency symbol on
        // `prefix_present` (`vl_field_maps.py:722-726`): `datum.value !== 0`
        // when `self.prefix_repeats`, else `datum.value !== 0 && datum.index
        // === anchor` — independent of `mode`/`suffix_present` (below), which
        // is what the OLD unconditional `is_anchor` gate here missed (#8803:
        // "Plain-digit currency axis prefix ignores column_forming on
        // horizontal bar measure axis"). The "$" goes INTO the d3 spec, exactly
        // as the expr writes it, so a negative anchor renders "−$1.5", never
        // "$−1.5".
        let carries_prefix = value != 0.0 && (self.prefix_repeats || is_anchor);
        // A currency the locale places after the digits goes around the magnitude
        // word ("12.4M €", not "12.4 €M"): `composed_currency`'s lead precedes the
        // digits of the anchor tick, its trail follows the word. An authored affix
        // has no d3 slot: its prefix leads the anchor's digits, its suffix trails
        // the word ("12.4 M EUR"), both on the ticks the currency rides.
        let (lead, trail) =
            active_number_locale().composed_currency(&self.prefix, self.prefix_repeats);
        let composed = !lead.is_empty() || !trail.is_empty();
        let authored =
            labels_format.filter(|slot| !slot.prefix.is_empty() || !slot.suffix.is_empty());
        let authored_prefix = authored.map_or("", |slot| slot.prefix.as_str());
        let authored_suffix = authored.map_or("", |slot| slot.suffix.as_str());
        let scaled = value / divisor;
        let numeral = if carries_prefix && (!lead.is_empty() || !authored_prefix.is_empty()) {
            // The anchored prefix leads the sign (`painted_sign_placement`).
            let spec = if !self.prefix.is_empty() && !composed {
                d3rs::format::with_symbol(&self.digit_spec, &self.prefix)
            } else {
                self.digit_spec.clone()
            };
            let slot = ResolvedFormat {
                spec,
                prefix: format!("{authored_prefix}{lead}"),
                notation: authored.and_then(|slot| slot.notation),
                sign_placement: Some(if self.prefix_repeats {
                    authored.map_or(SignPlacement::BeforePrefix, ResolvedFormat::placement)
                } else {
                    SignPlacement::AfterPrefix
                }),
                ..ResolvedFormat::default()
            };
            slot.paint(&active_number_locale(), scaled)
                .map_err(|e| format!("ruler anchor spec {:?}: {e}", slot.spec))?
        } else if carries_prefix && !self.prefix.is_empty() && !composed {
            let spec = d3rs::format::with_symbol(&self.digit_spec, &self.prefix);
            super::locale::d3_format(&spec, scaled)
                .map_err(|e| format!("ruler anchor spec {spec:?}: {e}"))?
        } else {
            super::locale::d3_format(&self.digit_spec, scaled)
                .map_err(|e| format!("ruler digit_spec {:?}: {e}", self.digit_spec))?
        };
        let trail = if carries_prefix { trail } else { String::new() };
        let tail = if carries_prefix { authored_suffix } else { "" };
        let word = suffix_at_register(self.exponent, self.analytic()?)?;
        if self.mode == "repeat" {
            // Repeat mode's `suffix_present` is `datum.value !== 0` — every
            // non-zero tick, not just the anchor — at the ruler's own register
            // (`ResolvedRulerAxis.suffix_string`).
            return Ok((
                if value == 0.0 {
                    numeral
                } else {
                    format!("{numeral}{word}{trail}{tail}")
                },
                None,
            ));
        }
        if is_anchor {
            // The anchor's unit suffix yields to the reservation padding when
            // the anchor value is 0 — mirroring the labelExpr `(index === a ?
            // format(v, "$<spec>") : format(v, "<spec>")) + (v !== 0 && index
            // === a ? "<suffix_string>" : "<pad>")`.
            if value == 0.0 {
                let at = numeral.len();
                Ok((numeral, Some(at)))
            } else {
                Ok((format!("{numeral}{word}{trail}{tail}"), None))
            }
        } else {
            let at = numeral.len();
            Ok((format!("{numeral}{trail}{tail}"), Some(at)))
        }
    }
}
