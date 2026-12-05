//! A resolved font slot and the two ways text is measured in it.

use measure::FontBook;
use serde::Deserialize;
use serde_json::Value;

/// Vega's shaped width of a line of text in the first served face of a CSS family stack at a size:
/// what the facet composer and an axis title's reach measure with. It is measured with the engine's one measurer, `measure::shaped`, at each face's default instance (no
/// weight). The engine's run neither splits lines nor
/// stays in the first face, which matters only for a multi-line text or a glyph that face lacks.
pub trait ShapedWidth {
    fn shaped_width(&self, text: &str, face: measure::Typeface, size: f64) -> Result<f64, String>;
}

impl ShapedWidth for FontBook {
    fn shaped_width(&self, text: &str, face: measure::Typeface, size: f64) -> Result<f64, String> {
        self.measure_shaped_featured(text, face.family, face.features, size)
    }
}

impl ShapedWidth for measure::shaped::FontBook {
    fn shaped_width(&self, text: &str, face: measure::Typeface, size: f64) -> Result<f64, String> {
        Ok(self.run(text, &measure::shaped::Font { family: face.family, size, weight: None, italic: false, features: face.features })?.advance)
    }
}

/// The raw width of a line of text: the face its first family entry names, the sum of the
/// glyphs' advances at the default instance, no kerning (`FontBook::measure`). A width baked
/// into the spec (a title's overflow wrap, its reserved ink) is this one.
pub trait RawWidth {
    fn raw_width(&self, text: &str, family: &str, size: f64) -> Result<f64, String>;
}

impl RawWidth for FontBook {
    fn raw_width(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        self.measure(text, family, size)
    }
}

impl RawWidth for measure::shaped::FontBook {
    fn raw_width(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        text.split(measure::LINE_SEP).try_fold(0.0_f64, |widest, line| Ok(widest.max(self.raw_advance(line, &measure::shaped::Font { family, size, weight: None, italic: false, features: &[] })?)))
    }
}

/// Both widths a chart's Vega title takes: the pre-pass's raw wrap and Vega's own shaped clip.
pub trait TitleWidths: RawWidth + ShapedWidth {}

impl<T: RawWidth + ShapedWidth> TitleWidths for T {}

#[derive(Deserialize, Clone, Default)]
pub struct Font {
    pub family: Option<String>,
    /// OpenType features the slot turns on, painted as `font-feature-settings` and measured with. A
    /// partial slot (a compact header's weight) sets none: its `null` is the empty list.
    #[serde(default, deserialize_with = "features_or_none")]
    pub features: Vec<String>,
    pub color: Option<String>,
    pub size: Option<f64>,
    /// Arrives as "400" on some models and 400.0 on others.
    #[serde(default)]
    pub weight: Option<Value>,
    pub line_height: Option<f64>,
    #[serde(default)]
    pub case: Option<String>,
    /// `normal` / `italic`: a text mark writes `font-style` only when the
    /// resolved font carries one (`apply_label_font`'s `fontStyle`).
    #[serde(default)]
    pub style: Option<String>,
    /// The face's digits share one width, so a column of them aligns.
    #[serde(default)]
    pub tabular_figures: bool,
}

/// A slot's `features` where the wire carries `null` for a slot that sets none.
pub fn features_or_none<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(deserializer)?.unwrap_or_default())
}

/// A `font-weight` as printed: a number truncated to its integer, a name as written, and 400
/// where none is set.
pub fn weight_css(weight: Option<&Value>) -> String {
    match weight {
        // `as_f64()` only returns `None` for a `Number` this crate cannot produce (`arbitrary_precision` is
        // off in Cargo.toml, so every `Number` is backed by an i64/u64/f64 that always converts) — a silent
        // 400 here would be a made-up value, not a real fallback.
        Some(Value::Number(n)) => format!("{}", n.as_f64().expect("serde_json Number without arbitrary_precision always converts") as i64),
        Some(Value::String(s)) => s.clone(),
        _ => "400".into(),
    }
}

impl Font {
    pub fn weight_str(&self) -> String {
        weight_css(self.weight.as_ref())
    }
    /// `text`'s width at this font's own painted weight
    /// ([`measure_at_css_weight`]). The resolved style always carries the
    /// weight, so an absent or non-CSS one is a malformed payload, not a 400.
    pub fn measure_weighted(
        &self,
        fonts: &FontBook,
        text: &str,
        size: f64,
    ) -> Result<f64, String> {
        if !matches!(self.weight, Some(Value::Number(_) | Value::String(_))) {
            return Err(format!(
                "font.weight must be a CSS weight string or a number to measure {text:?}, got {:?}",
                self.weight
            ));
        }
        fonts.measure_at_weight_featured(
            text,
            measure::stand_in_family(self.family_or("sans-serif")),
            &self.features,
            size,
            measure::fonts::css_weight_axis(&self.weight_str())?,
        )
    }
    /// The height of this font's capitals at `size`, read from the face the text paints in.
    pub fn cap_height(&self, fonts: &FontBook, size: f64) -> Result<f64, String> {
        let family = self.family_or("sans-serif");
        let measurer = fonts.measurer_at_weight(measure::stand_in_family(family), &self.weight_str())?;
        let cap = measurer.cap_height_em().ok_or_else(|| format!("font {family:?} declares no capital height"))?;
        Ok(cap * size)
    }
    /// `text`'s width measured `how`.
    pub fn measure_as(
        &self,
        how: MeasuredAs,
        fonts: &FontBook,
        text: &str,
        size: f64,
    ) -> Result<f64, String> {
        match how {
            MeasuredAs::Vega => fonts.measure_shaped(text, self.family_or("sans-serif"), size),
            MeasuredAs::Painted => self.measure_weighted(fonts, text, size),
        }
    }
    pub fn size_or(&self, d: f64) -> f64 {
        self.size.unwrap_or(d)
    }
    pub fn family_or<'a>(&'a self, d: &'a str) -> &'a str {
        self.family.as_deref().unwrap_or(d)
    }
}

/// The weighted measurer, `get_weighted_font_measurer(family,
/// css_weight).measure(text, size)` (`core/font_measure.py`): the family
/// resolves through the same file `measure::stand_in_family` names, instanced at
/// the painted CSS weight. A weight that is neither keyword nor number (`semibold`) is one a browser
/// ignores and paints at the default weight, so it measures at the default instance. A width baked into the layout is
/// measured this way; a width Vega measures stays on `FontBook::measure`,
/// which vl-convert does not re-instance.
pub fn measure_at_css_weight(
    fonts: &FontBook,
    text: &str,
    family: &str,
    size: f64,
    css_weight: &str,
) -> Result<f64, String> {
    fonts.measure_at_weight(
        text,
        measure::stand_in_family(family),
        size,
        measure::fonts::css_weight_axis(css_weight)?,
    )
}

/// How a run of text is measured (`docs/laws-shared.md`, the law that a layout of the engine's own
/// takes the painted weight). A family whose layout keeps parity
/// with Vega's (bar, line, area, scatter, heatmap) measures as vl-convert did, shaped at
/// the default instance, because vl-convert never re-instanced a variable font; a family
/// whose layout is its own (the pie) measures at the weight the text paints at, so the
/// room the layout reserves is the room the ink takes. A helper that serves both takes
/// it as an argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasuredAs {
    Vega,
    Painted,
}
