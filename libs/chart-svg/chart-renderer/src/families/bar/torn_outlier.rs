//! `style.outliers` on a the engine bar: the payload's resolved style and break read into
//! `layout::plot::torn_outlier`, which holds the one law of the tear and its caps.

use measure::FontBook;
use serde::Deserialize;

use super::BarResolved;
use super::labels::{LabelLayer, label_font, label_text};
pub(super) use ::layout::plot::torn_outlier::{Caps, Seg, Torn, retrace};
use ::layout::plot::torn_outlier::CapLabels;

/// How a torn bar is drawn (`style.outliers.variant`).
#[derive(Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum Variant {
    Torn,
    TornWithCap,
}

/// What hover redraws at true length (`style.outliers.reveal`).
#[derive(Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reveal {
    Bar,
    Chart,
    None,
}

impl Reveal {
    /// The `data-dbt-*` value the hover runtime reads, or `None` when hover draws nothing.
    pub(super) fn published(self) -> Option<&'static str> {
        match self {
            Reveal::Bar => Some("bar"),
            Reveal::Chart => Some("chart"),
            Reveal::None => None,
        }
    }
}

/// The cap's size (`style.outliers.cap`). The tear itself is torn paper sized to the bars
/// (`torn::ragged`), so the payload's tooth settings are not read.
#[derive(Deserialize)]
pub(super) struct CapSize {
    /// The fraction of the plot's value-axis length the cap band takes beyond the tear.
    band: f64,
    /// A cap's length along the value axis, as a multiple of the bar's thickness.
    length: f64,
}

/// The resolved `style.outliers`.
#[derive(Deserialize)]
pub(super) struct Style {
    pub(super) variant: Variant,
    pub(super) reveal: Reveal,
    cap: CapSize,
}

/// `None` unless the chart chose the cap variant and resolve found an outlier to break at. Resolve
/// refuses every shape the cap cannot draw, so a `torn_break` here is drawable.
/// Ribbons join each bar's full extent, which a tear cuts off the plot, so they refuse.
pub(super) fn torn_of(r: &BarResolved, horizontal: bool) -> Result<Option<Torn>, String> {
    let (Some(style), Some(break_value)) = (r.style.outliers.as_ref().filter(|s| s.variant == Variant::TornWithCap), r.torn_break) else {
        return Ok(None);
    };
    if r.style.mark.ribbons.visible() {
        return Err(diagnostic::refuse!("bar: chart {:?} sets style.outliers.variant torn_with_cap with ribbons, which is not supported", r.id).into());
    }
    Ok(Some(Torn::new(break_value, horizontal, style.cap.band, style.cap.length)))
}

/// An end above the break prints on its cap, so a plain label anchored there prints nothing.
pub(super) fn mute(torn: &mut Torn, layers: &mut [LabelLayer]) {
    let sites = layers.iter_mut().flat_map(|layer| layer.sites.iter_mut().zip(layer.widths.iter_mut()).map(|(site, width)| (&mut site.at, &mut site.blank, width)));
    torn.mute(sites);
}

/// Runs `f` with the labels' face and text of chart `r`.
pub(super) fn with_labels<T>(r: &BarResolved, board_style: Option<&crate::BoardStyle>, fonts: &FontBook, f: impl FnOnce(&CapLabels) -> Result<T, String>) -> Result<T, String> {
    let ml = r.style.mark.labels.as_ref().ok_or_else(|| "torn chart missing style.mark.labels".to_string())?;
    let font = label_font(ml, board_style)?;
    let text = |value: f64| label_text(ml, r.style.label_is_house, value, None);
    let width = |text: &str| fonts.measure(text, &font.family, font.size);
    f(&CapLabels { family: &font.family, size: font.size, weight: &font.weight, color: Some(font.color.as_deref().unwrap_or(&font.ink)), ink: &font.ink, canvas: &r.canvas, text: &text, width: &width })
}

pub(super) fn label_room(torn: &Torn, ends: impl Iterator<Item = f64>, r: &BarResolved, board_style: Option<&crate::BoardStyle>, fonts: &FontBook) -> Result<f64, String> {
    with_labels(r, board_style, fonts, |labels| torn.label_room(ends, labels.text, labels.width))
}

pub(super) fn caps(torn: &Torn, caps: Caps, linear: &d3rs::scale::Continuous, r: &BarResolved, board_style: Option<&crate::BoardStyle>, fonts: &FontBook) -> Result<Vec<scene::Node>, String> {
    with_labels(r, board_style, fonts, |labels| torn.caps(caps, linear, labels))
}
