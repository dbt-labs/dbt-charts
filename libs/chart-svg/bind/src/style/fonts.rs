//! A tier's named fonts, expanded as the engine's `expand_named_fonts` does before it merges a chart's
//! style: the registry font a slot `extends` fills each leaf the slot leaves unset, and the slot no
//! longer names it. The tiers a walk reads are patches the cascade never expanded.

use board_model::style::board::ChartTitleStyle;
use board_model::style::font::NamedFont;
use board_model::style::legend::LegendStyleBase;
use board_model::style::marks::SeriesLabelFontStyle;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::{Engine, Patch, Tri};

use crate::conditional::named_font;

type Registry = IndexMap<String, NamedFont>;

/// Fills the unset leaves of the font patch `$slot` (written at `$at`) from the registry font it extends.
macro_rules! expand_font {
    ($slot:expr, $fonts:expr, $at:expr; engine: [$($e:ident),*]; plain: [$($p:ident),*]) => {{
        let slot = &mut $slot;
        let name = super::set(&slot.extends).cloned();
        if let Some(entry) = named_font(name.as_ref(), $fonts, $at)? {
            $(if slot.$e.is_none() { slot.$e = entry.$e.clone().map(Engine::Value); })*
            $(if slot.$p.is_none() { slot.$p = entry.$p.clone(); })*
            slot.extends = Tri::Unset;
        }
    }};
}

/// The registry as `expand_named_fonts` reads it for a chart's own tier, before the emoji pass that stacks the board's cascade:
/// a family merged straight onto the board's family style (a geo chart's own `legend`) keeps the family as written.
pub fn as_written(fonts: &Registry, emoji: &str) -> Result<Registry, Diagnostic> {
    let mut written = fonts.clone();
    for entry in written.values_mut() {
        if let Some(family) = &entry.family {
            let bare = board_model::style::font::hook::without_emoji(emoji, family.as_ref());
            entry.family = Some(board_model::facet::FontFamily::try_from(bare).map_err(|e| diag::err_internal(format!("a registry family without its emoji family is a family: {e:?}")))?);
        }
    }
    Ok(written)
}

/// `title` with its named fonts expanded; `at` is the authored path of the slot.
pub fn expand_title(title: &Patch<ChartTitleStyle>, fonts: &Registry, at: &str) -> Result<Patch<ChartTitleStyle>, Diagnostic> {
    let mut title = title.clone();
    expand_font!(title.font, fonts, &format!("{at}.font"); engine: [family, size, weight]; plain: [color, style, decoration, case, line_height]);
    expand_font!(title.base.subtitle.font, fonts, &format!("{at}.subtitle.font"); engine: []; plain: [family, color, size, weight, style, decoration, case, line_height]);
    Ok(title)
}

/// `legend` with its named fonts expanded; `at` is the authored path of the slot.
pub fn expand_legend(legend: &Patch<LegendStyleBase>, fonts: &Registry, at: &str) -> Result<Patch<LegendStyleBase>, Diagnostic> {
    let mut legend = legend.clone();
    expand_font!(legend.label.element.font, fonts, &format!("{at}.label.font"); engine: []; plain: [family, color, size, weight, style, decoration, case, line_height]);
    expand_font!(legend.title.element.font, fonts, &format!("{at}.title.font"); engine: []; plain: [family, color, size, weight, style, decoration, case, line_height]);
    Ok(legend)
}

/// A direct key's `font` with its named font expanded; `at` is the authored path of the slot.
pub fn expand_direct_font(font: &Patch<SeriesLabelFontStyle>, fonts: &Registry, at: &str) -> Result<Patch<SeriesLabelFontStyle>, Diagnostic> {
    let mut font = font.clone();
    expand_font!(font.font, fonts, at; engine: []; plain: [family, color, size, weight, style, decoration, case, line_height]);
    Ok(font)
}
