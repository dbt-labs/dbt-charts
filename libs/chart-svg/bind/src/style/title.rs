//! The chart title slot's priority list: `chart.title`, `family.title`, then the board's
//! total `charts.title`; `merge_chart_style`'s walk
//! (`resolve/style/chart_style.py`). The subtitle is a leaf group of the same slot
//! (`title.subtitle`), so one ladder serves both.

use board_model::style::board::ChartTitleStyle;

use board_model::style::font::NamedFont;
use diagnostic::Diagnostic;
use indexmap::IndexMap;
use model_core::Tri;

use super::fonts::expand_title;

use super::Tiers;
use crate::walk::{absent, sparse, Ladder, Rung};

pub fn title_ladder<'a>(tiers: &Tiers<'a>) -> Ladder<Rung<'a, ChartTitleStyle>> {
    Rung::ladder([tiers.own.title, tiers.family.title], &tiers.charts.title)
}

/// The board's total title with every leaf the chart's own tier, its family's or the board's can set, each taken from
/// the walk (production's `merge_unset` of the board's `charts.title`, the family's, then the chart's own), the tiers' named fonts expanded first.
pub fn walked_title(tiers: &Tiers<'_>, fonts: &IndexMap<String, NamedFont>, (own_at, family_at): (&str, &str)) -> Result<Option<ChartTitleStyle>, Diagnostic> {
    let own = tiers.own.title.map(|p| expand_title(p, fonts, own_at)).transpose()?;
    let family = tiers.family.title.map(|p| expand_title(p, fonts, family_at)).transpose()?;
    let ladder = Rung::ladder([own.as_ref(), family.as_ref()], &tiers.charts.title);
    Ok(walk_title(&ladder, tiers))
}

fn walk_title(ladder: &Ladder<Rung<'_, ChartTitleStyle>>, tiers: &Tiers<'_>) -> Option<ChartTitleStyle> {
    let mut title = tiers.charts.title.clone();
    macro_rules! walk {
        ($($($path:ident).+),* $(,)?) => {$(
            title.$($path).+ = ladder.leaf(|p| sparse(&p.$($path).+), |t| Tri::Value(&t.$($path).+))?.clone();
        )*};
    }
    walk!(
        base.min_height, base.compact_weight, base.max_lines, base.level,
        base.width_offsets.tiny, base.width_offsets.narrow, base.width_offsets.medium, base.width_offsets.wide,
        base.position.anchor, base.position.angle, base.position.baseline,
        base.subtitle.max_lines,
        base.subtitle.font.family, base.subtitle.font.color, base.subtitle.font.size, base.subtitle.font.weight,
        base.subtitle.font.style, base.subtitle.font.decoration, base.subtitle.font.case, base.subtitle.font.line_height,
        font.size, font.family, font.weight, font.color, font.style, font.decoration, font.case, font.line_height,
    );
    // An unset offset is Vega-Lite's default: a state of its own, so the board's total ends the walk with it.
    title.base.position.offset = ladder.leaf(|p| super::set(&p.base.position.offset).map_or(Tri::Unset, Tri::Value), |t| absent(&t.base.position.offset)).copied();
    Some(title)
}
