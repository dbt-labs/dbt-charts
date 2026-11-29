//! The resolved chart title's style: its font, placement, subtitle slot and line limit.

use board_model::primitives::LineLimit;
use serde::Deserialize;

use super::font::Font;

#[derive(Deserialize, Clone)]
pub struct TitleStyle {
    pub font: Font,
    /// Resolved title placement (`title_style.position`) — `offset` is the
    /// gap Vega leaves between the title ink and the view bounds (VL
    /// `title.offset`, themed at 10.0).
    #[serde(default)]
    pub position: Option<TitlePosition>,
    /// Resolved subtitle slot (`title_style.subtitle`).
    #[serde(default)]
    pub subtitle: Option<SubtitleStyle>,
    /// Line limit for the title text (`title_style.max_lines`; production defaults
    /// to two lines — title_overflow.py `DEFAULT_TITLE_OVERFLOW`).
    #[serde(default)]
    pub max_lines: Option<LineLimit>,
}

#[derive(Deserialize, Clone)]
pub struct SubtitleStyle {
    pub font: Font,
    /// Line limit for the subtitle (same vocabulary as the title's).
    #[serde(default)]
    pub max_lines: Option<LineLimit>,
}

#[derive(Deserialize, Clone)]
pub struct TitlePosition {
    #[serde(default)]
    pub offset: Option<f64>,
}

/// The title style a family should actually read.
///
/// An OBJECT title is sized by the width of its own card, never by board
/// nesting — a 342px card titles at 11px/600 Inter where the un-tiered
/// `title_style.font` still reads 18px serif, and `_NARROW_MAX` switches
/// the FAMILY too (`resolve_title_font` returns the body family below it).
/// Production resolves all of that (`chart_title_spec`) and hands the answer
/// over in `style.title_font`; everything else — position, subtitle,
/// overflow — stays with `title_style`.
///
/// Returns `None` when the envelope carries no resolved font, so callers
/// fall back with `.or(r.title_style.as_ref())`.
pub fn effective_title_style(
    title_font: Option<&Font>,
    title_style: Option<&TitleStyle>,
) -> Option<TitleStyle> {
    Some(TitleStyle {
        font: title_font?.clone(),
        position: title_style.and_then(|ts| ts.position.clone()),
        subtitle: title_style.and_then(|ts| ts.subtitle.clone()),
        max_lines: title_style.and_then(|ts| ts.max_lines),
    })
}
