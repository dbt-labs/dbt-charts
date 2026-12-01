//! `auto` names a line's series inside its plot where every name finds a clear spot, and beside the plot otherwise
//! (production's `named_layout`): the chart is laid out with its names inside the plot, and that layout is kept only when it
//! is `Ok`; the plane with its rail is laid out when it is not.

use bind::bound::{self, Cartesian, DirectPlacement, Family as BoundFamily, Mark};
use board_model::style::font::FontSlant;
use measure::shaped::FontBook;

use crate::families::plot::PlotCard;
use crate::families::Decisions;
use crate::family::{Constraints, Layout};
use crate::tier::WidthTier;
use crate::plot::legend::key_row_width;
use board_model::style::legend::LegendEdge;
use diagnostic::{codes, diag, Diagnostic};

/// Layouts a keyed chart may take: no key, the key the first asked for, and that key moved to the side.
const KEY_PASSES: usize = 3;

/// The layout of `card` with its names inside the plot, where its plane asks `auto` and that layout holds; `None` where the
/// plane's rail stands. A tiny card names its series in a compact top legend whatever `auto` picks, and only a line is named
/// inside its plot so far.
pub(crate) fn named(card: &PlotCard, c: &Constraints<Decisions>, book: &FontBook, strip_hidden: bool) -> Result<Option<Layout<Decisions>>, Diagnostic> {
    let Ok(BoundFamily::Cartesian(Cartesian::Plane(plane))) = &card.chart.family else { return Ok(None) };
    let placement = plane.direct_placement();
    if placement == DirectPlacement::End || !matches!(plane.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_)) | Some(Mark::Areas(bound::AreaStyle { stacked: true, .. }))) {
        return Ok(None);
    }
    // Production names inside the plot only where several series stand (`is_multi`); a lone series keeps its rail. A value axis of any
    // scale is attempted (forced-legacy renders of a log-y line name its series in the plot).
    if plane.series().len() < 2 || plane.panels() != &bound::Panels::Single {
        return Ok(None);
    }
    let tier = WidthTier::of(c.width);
    // An attempt the engine cannot bind is refused, never drawn as the rail: production attempts it. A real chart error discards the attempt, as
    // production's `attempted.ok()` does.
    let attempt = match plane.overlay_attempt().filter(|_| tier != WidthTier::Tiny) {
        None => return Ok(None),
        Some(Err(error)) if error.code == codes::ERR_ENGINE_REFUSED.id => return Err(error.clone()),
        Some(Err(error)) if placement == DirectPlacement::Overlay => return Err(error.clone()),
        Some(Err(_)) => return Ok(None),
        Some(Ok(attempt)) => attempt,
    };
    let Some(font) = attempt.names_in_plot() else { return Ok(None) };
    // A slanted face is not yet checked against production, so the rail stands. A narrow card names its series at the compact size and
    // weight, as its rail does (`endpoint_rail::Face::of`).
    if font.font.style != FontSlant::Normal {
        return Ok(None);
    }
    let mut face = font.clone();
    if tier == WidthTier::Narrow {
        face.font.size = face.compact_size;
        face.font.weight = face.compact_weight.clone();
    }
    let attempt = &attempt.clone().named_in_plot(face);
    // Production's `keyed_layout`: the series the plot leaves unnamed are listed in a key (above the plot where its row fits the
    // card, else beside it), which changes the plot and so what it can name; three layouts, the last one the key's settled.
    let laid_with = |plane: &bound::Plane| {
        let chart = bound::Chart { title: card.chart.title.clone(), subtitle: card.chart.subtitle.clone(), frame: card.chart.frame.clone(), family: Ok(BoundFamily::Cartesian(Cartesian::Plane(Box::new(plane.clone())))) };
        PlotCard { chart: &chart, draws: None, ..*card }.laid(c, book, strip_hidden)
    };
    let mut keyed: Option<bound::Plane> = None;
    let mut key: Vec<String> = Vec::new();
    for _ in 0..KEY_PASSES {
        // A refusal of the keyed layout surfaces as the attempt's own do; any other error discards the attempt, as production's does.
        let (laid, unnamed) = match laid_with(keyed.as_ref().unwrap_or(attempt)) {
            Ok(laid) => laid,
            Err(error) if error.code == codes::ERR_ENGINE_REFUSED.id || placement == DirectPlacement::Overlay => return Err(error),
            Err(_) => return Ok(None),
        };
        if unnamed.len() == key.len() {
            return Ok(Some(laid));
        }
        key = unnamed;
        let top = attempt.clone().with_key(&key, LegendEdge::Top);
        // Production's `key_row_fits` room: the card less its own padding and the chart's (`additive_padding`).
        let chart_padding = card.chart.frame.as_ref().map_or(0.0, |frame| frame.padding.left + frame.padding.right);
        let row = c.width - 2.0 * card.card_padding - chart_padding;
        let fits = key_row_width(&top.naming().authored.style.base, &key, book)? <= row;
        keyed = Some(if fits { top } else { attempt.clone().with_key(&key, LegendEdge::Right) });
    }
    // `overlay` keeps the plot whatever the key settled on; `auto` falls back to the rail.
    match placement {
        DirectPlacement::Overlay => Err(diag::err_internal(format!("line: the series {key:?} left unnamed by the plot did not settle in a key"))),
        _ => Ok(None),
    }
}
