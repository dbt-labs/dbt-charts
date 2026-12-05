//! The font slots of `models/primitives.py`: `FontStyle` (with leading) and
//! `SingleLineFontStyle` (a one-line slot, KPI), and `SymbolShape`.

use crate::facet::{Color, FontFamily, FontFeature, FontWeightValue};
use crate::string_enum;
use model_derive::Model;

string_enum!(
    /// The named symbols Vega draws for a mark or a legend glyph.
    SymbolShape {
        Circle = "circle",
        Square = "square",
        Cross = "cross",
        Diamond = "diamond",
        TriangleUp = "triangle-up",
        TriangleDown = "triangle-down",
        TriangleRight = "triangle-right",
        TriangleLeft = "triangle-left",
        Stroke = "stroke",
        Arrow = "arrow",
        Wedge = "wedge",
        Triangle = "triangle",
    }
);

string_enum!(
    /// Upright or slanted type.
    FontSlant { Normal = "normal", Italic = "italic" }
);

string_enum!(
    /// Line drawn on the text.
    TextDecoration { None = "none", LineThrough = "line-through", Underline = "underline" }
);

string_enum!(
    /// Letter-case transform applied at render time.
    LetterCase {
        None = "none",
        Sentence = "sentence",
        Title = "title",
        Upper = "upper",
        Lower = "lower",
        Slug = "slug",
        Camel = "camel",
    }
);

/// Text appearance, including leading for text that wraps. Merged as a unit.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(shorthand = "extends", constraint(range(size, gt = 0)))]
pub struct FontStyle {
    /// Name of a `style.fonts` entry this slot starts from; the fields set beside it override that entry.
    #[model(absent = "no named font")]
    pub extends: Option<String>,
    /// Font family or CSS stack; single-quote multiword names: "'Source Serif 4', serif".
    pub family: FontFamily,
    /// OpenType features to turn on, as four-letter tags (tnum, onum).
    pub features: Vec<FontFeature>,
    /// Text color as a CSS color string.
    pub color: Color,
    /// Font size in pixels.
    pub size: f64,
    /// How heavy the type is drawn (e.g., 'bold', 400, 700).
    pub weight: FontWeightValue,
    /// Upright or slanted type (normal or italic).
    pub style: FontSlant,
    /// Line drawn on the text (underline, line-through, or none).
    pub decoration: TextDecoration,
    /// Letter-case transform applied at render time.
    pub case: LetterCase,
    /// Line height as a unitless multiple of font size.
    pub line_height: f64,
}

/// Text appearance for a slot that always paints one line: [`FontStyle`] without leading.
///
/// A copy of `FontStyle` less `line_height`: a flatten cannot drop a field.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(shorthand = "extends", constraint(range(size, gt = 0)))]
pub struct SingleLineFontStyle {
    /// Name of a `style.fonts` entry this slot starts from; the fields set beside it override that entry.
    #[model(absent = "no named font")]
    pub extends: Option<String>,
    /// Font family or CSS stack; single-quote multiword names: "'Source Serif 4', serif".
    pub family: FontFamily,
    /// OpenType features to turn on, as four-letter tags (tnum, onum).
    pub features: Vec<FontFeature>,
    /// Text color as a CSS color string.
    pub color: Color,
    /// Font size in pixels.
    pub size: f64,
    /// How heavy the type is drawn (e.g., 'bold', 400, 700).
    pub weight: FontWeightValue,
    /// Upright or slanted type (normal or italic).
    pub style: FontSlant,
    /// Line drawn on the text (underline, line-through, or none).
    pub decoration: TextDecoration,
    /// Letter-case transform applied at render time.
    pub case: LetterCase,
}

/// A `style.fonts` registry entry: a font other slots reference by name.
///
/// Every field is optional: an entry is never resolved on its own, a slot that extends it takes
/// the entry's set fields over its own cascade. A copy of `FontStyle` plus `sizes`: a flatten
/// cannot carry the bare-name shorthand.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(
    shorthand = "extends",
    font_registry = "family, features, color, size, weight, style, decoration, case, line_height",
    constraint(range(size, gt = 0))
)]
pub struct NamedFont {
    /// Name of a `style.fonts` entry this slot starts from; the fields set beside it override that entry.
    #[model(absent = "no named font")]
    pub extends: Option<String>,
    /// Font family or CSS stack; single-quote multiword names: "'Source Serif 4', serif".
    #[model(absent = "the extending slot's family")]
    pub family: Option<FontFamily>,
    /// OpenType features to turn on, as four-letter tags (tnum, onum).
    #[model(absent = "the extending slot's features")]
    pub features: Option<Vec<FontFeature>>,
    /// Text color as a CSS color string.
    #[model(absent = "the extending slot's color")]
    pub color: Option<Color>,
    /// Font size in pixels.
    #[model(absent = "the extending slot's size")]
    pub size: Option<f64>,
    /// How heavy the type is drawn (e.g., 'bold', 400, 700).
    #[model(absent = "the extending slot's weight")]
    pub weight: Option<FontWeightValue>,
    /// Upright or slanted type (normal or italic).
    #[model(absent = "the extending slot's style")]
    pub style: Option<FontSlant>,
    /// Line drawn on the text (underline, line-through, or none).
    #[model(absent = "the extending slot's decoration")]
    pub decoration: Option<TextDecoration>,
    /// Letter-case transform applied at render time.
    #[model(absent = "the extending slot's case")]
    pub case: Option<LetterCase>,
    /// Line height as a unitless multiple of font size.
    #[model(absent = "the extending slot's line height")]
    pub line_height: Option<f64>,
    /// A size ramp: H1–H6 on `heading` (board headline and markdown headings), H2–H6 section titles on `section`, and chart titles on `chart_title`, six sizes by title level. Valid only on those three fonts.
    #[model(absent = "no ramp")]
    pub sizes: Option<Vec<f64>>,
}

/// The registry pass `cascade::expand` calls after folding each `extends` chain.
pub mod hook {
    use super::NamedFontPatch;
    use crate::style::board::EmojiMode;
    use crate::style::style::StylePatch;
    use indexmap::IndexMap;
    use model_core::{Refused, Tri};

    /// The leaf [`family_ctx`] reads.
    pub const FAMILY_FROM: &[&str] = &["font.emoji"];

    /// The emoji family the board's `font.emoji` mode puts in every font stack.
    pub fn family_ctx(style: &StylePatch) -> Option<&'static str> {
        style.font.emoji.as_ref().and_then(emoji_family)
    }

    /// `_EMOJI_MODE_TO_FAMILY`: the bundled emoji family `mode` draws with; `system-default` and
    /// `disabled` add none.
    pub fn emoji_family(mode: &EmojiMode) -> Option<&'static str> {
        match mode {
            EmojiMode::Monochrome => Some("Noto Emoji"),
            EmojiMode::SystemDefault | EmojiMode::Disabled => None,
        }
    }

    /// `insert_emoji_family`: `family` with `emoji` quoted after its primary font, or appended to a
    /// stack of one font; `None` for a stack that already names it. Commas are read as separators,
    /// never as part of a quoted name.
    pub fn family(emoji: &str, family: &str) -> Option<String> {
        if family.contains(emoji) {
            return None;
        }
        let mut out = String::with_capacity(family.len() + emoji.len() + 4);
        let (primary, rest) = family
            .split_once(',')
            .map_or((family, None), |(primary, rest)| (primary, Some(rest)));
        out.push_str(primary);
        out.push_str(", '");
        out.push_str(emoji);
        out.push('\'');
        if let Some(rest) = rest {
            out.push(',');
            out.push_str(rest);
        }
        Some(out)
    }

    /// `family` as it was before [`family`] put `emoji` in it: the entry a font registry holds as authored.
    pub fn without_emoji(emoji: &str, family: &str) -> String {
        family.replacen(&format!(", '{emoji}'"), "", 1)
    }

    /// Python's `_RAMP_LEVELS`: these entries take a `sizes` ramp, never a `size`.
    const RAMPS: [(&str, &str); 3] = [("heading", "H1-H6"), ("section", "H2-H6"), ("chart_title", "H1-H6")];

    /// `extended` is each entry that named a parent, with that parent's name.
    pub fn registry(
        fonts: &IndexMap<String, NamedFontPatch>,
        extended: &[(String, String)],
        refused: &mut Vec<Refused>,
    ) {
        for (name, from) in extended {
            let Some((_, ramp)) = RAMPS.iter().find(|(n, _)| n == name) else {
                continue;
            };
            if let Some(Tri::Value(size)) = fonts.get(name).map(|e| &e.size) {
                refused.push(Refused::other(
                    "fonts",
                    format!(
                        "The '{name}' font takes sizes ({ramp}), not size, but inherits size {size:?} from '{from}'."
                    ),
                ));
            }
        }
    }
}
