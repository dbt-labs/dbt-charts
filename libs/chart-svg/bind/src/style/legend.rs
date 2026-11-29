//! The legend slot's priority list: `chart.key.legend`, `family.key.legend`, then the board's
//! total `charts.key.legend`; `merge_chart_style`'s walk (`resolve/style/chart_style.py`). Every
//! family's legend shares `LegendStyleBase`, whose `limit`, `values`, `columns`, `label.font.size`,
//! `symbol.shape`, `symbol.fill`, `direction` and `title.visible` leaves are walked here
//! (`walked_legend`), the box leaves (`background`, `opacity`, `padding`, `border`, `label.halo`) among them; the placement (`position.edge`, `align`, `overlay`) is walked leaf by leaf over the
//! same tiers (`walked_position`), and whether the key shows at all by `walked_key_visible`.

use board_model::rule::Auto;
use board_model::style::legend::{
    LegendAlign, LegendEdge, LegendPositionStyle, LegendStyleBase, PlacementLeaves,
};
use board_model::style::font::NamedFont;
use diagnostic::Diagnostic;
use indexmap::IndexMap;
use model_core::{Engine, Patch, Tri};

use super::fonts::{as_written, expand_legend};

use super::Tiers;
use crate::walk::{absent, sparse, Ladder, Rung};


/// The ladder over the tiers' legend patches as authored, their named fonts unexpanded.
pub fn legend_ladder<'a>(tiers: &Tiers<'a>) -> Ladder<Rung<'a, LegendStyleBase>> {
    Rung::ladder([tiers.own.legend, tiers.family.legend], &tiers.charts.key.legend.base)
}

/// The board's total legend with every leaf this slot walks taken from the walk, the tiers' named fonts expanded first.
/// `own_as_written` is the emoji family the chart's own tier is expanded without: production merges a geo chart's own
/// legend straight onto the board's family style, so it never takes the emoji pass.
pub fn walked_legend(tiers: &Tiers<'_>, fonts: &IndexMap<String, NamedFont>, (own_at, family_at): (&str, &str), own_as_written: Option<&str>) -> Result<Option<LegendStyleBase>, Diagnostic> {
    let own = match own_as_written {
        Some(emoji) => {
            let written = as_written(fonts, emoji)?;
            tiers.own.legend.map(|p| expand_legend(p, &written, own_at)).transpose()?
        }
        None => tiers.own.legend.map(|p| expand_legend(p, fonts, own_at)).transpose()?,
    };
    let family = tiers.family.legend.map(|p| expand_legend(p, fonts, family_at)).transpose()?;
    let ladder = Rung::ladder([own.as_ref(), family.as_ref()], &tiers.charts.key.legend.base);
    Ok(walk_legend(&ladder, tiers))
}

/// The walk over tiers whose fonts name no registry entry: a pie's or a geoshape's, which refuse an `extends` leaf by name.
pub fn walked_legend_unexpanded(tiers: &Tiers<'_>) -> Option<LegendStyleBase> {
    walk_legend(&legend_ladder(tiers), tiers)
}

fn walk_legend(ladder: &Ladder<Rung<'_, LegendStyleBase>>, tiers: &Tiers<'_>) -> Option<LegendStyleBase> {
    let mut base = tiers.charts.key.legend.base.clone();
    base.limit = ladder.leaf(|p| p.limit.as_ref(), |t| absent(&t.limit)).copied();
    base.values = ladder.leaf(|p| p.values.as_ref(), |t| absent(&t.values)).cloned();
    base.columns = *ladder.leaf(|p| sparse(&p.columns), |t| Tri::Value(&t.columns))?;
    // A family block that sets any of `title` or `label` arrives with every unset font leaf filled from
    // `charts.font` (the generated inherit), so a leaf-by-leaf walk takes the block's whole font, and
    // the board's `charts.legend` font where the block is unset.
    macro_rules! walk_font {
        ($($element:ident . $leaf:ident),*) => {$(
            base.$element.element.font.$leaf = ladder
                .leaf(|p| sparse(&p.$element.element.font.$leaf), |t| Tri::Value(&t.$element.element.font.$leaf))?
                .clone();
        )*};
    }
    walk_font!(
        label.family, label.color, label.size, label.weight, label.style, label.decoration, label.case, label.line_height,
        title.family, title.color, title.size, title.weight, title.style, title.decoration, title.case, title.line_height
    );
    base.compact_columns = *ladder.leaf(|p| sparse(&p.compact_columns), |t| Tri::Value(&t.compact_columns))?;
    base.symbol.size = *ladder.leaf(|p| sparse(&p.symbol.size), |t| Tri::Value(&t.symbol.size))?;
    base.entry_gap = *ladder.leaf(|p| sparse(&p.entry_gap), |t| Tri::Value(&t.entry_gap))?;
    base.label.element.padding = *ladder.leaf(|p| sparse(&p.label.element.padding), |t| Tri::Value(&t.label.element.padding))?;
    base.title.element.padding = *ladder.leaf(|p| sparse(&p.title.element.padding), |t| Tri::Value(&t.title.element.padding))?;
    base.label.max_width = ladder.leaf(|p| p.label.max_width.as_ref(), |t| absent(&t.label.max_width)).copied();
    base.symbol.shape = ladder.leaf(|p| sparse(&p.symbol.shape), |t| Tri::Value(&t.symbol.shape))?.clone();
    base.symbol.fill = ladder.leaf(|p| sparse(&p.symbol.fill), |t| Tri::Value(&t.symbol.fill))?.clone();
    base.title.visible = ladder.leaf(|p| sparse(&p.title.visible), |t| Tri::Value(&t.title.visible))?.clone();
    base.direction = ladder.leaf(|p| sparse(&p.direction), |t| Tri::Value(&t.direction))?.clone();
    base.background = ladder.leaf(|p| sparse(&p.background), |t| Tri::Value(&t.background))?.clone();
    base.opacity = *ladder.leaf(|p| sparse(&p.opacity), |t| Tri::Value(&t.opacity))?;
    base.padding = ladder.leaf(|p| sparse(&p.padding), |t| Tri::Value(&t.padding))?.clone();
    base.label.halo = *ladder.leaf(|p| sparse(&p.label.halo), |t| Tri::Value(&t.label.halo))?;
    base.border.width = *ladder.leaf(|p| sparse(&p.border.width), |t| Tri::Value(&t.border.width))?;
    base.border.color = ladder.leaf(|p| sparse(&p.border.color), |t| Tri::Value(&t.border.color))?.clone();
    base.border.radius = *ladder.leaf(|p| sparse(&p.border.radius), |t| Tri::Value(&t.border.radius))?;
    base.border.dash_array = ladder.leaf(|p| p.border.dash_array.as_ref(), |t| absent(&t.border.dash_array)).cloned();
    base.border.line_cap = ladder.leaf(|p| p.border.line_cap.as_ref(), |t| absent(&t.border.line_cap)).copied();
    base.border.dash_offset = ladder.leaf(|p| p.border.dash_offset.as_ref(), |t| absent(&t.border.dash_offset)).copied();
    Some(base)
}

/// What one tier says about the legend's placement, each leaf set or not.
#[derive(Default, Clone, Copy)]
pub struct PositionTier<'a> {
    edge: Option<&'a Engine<LegendEdge, Auto>>,
    align: Option<&'a Engine<LegendAlign, Auto>>,
    overlay: Option<&'a Engine<bool, Auto>>,
}

impl<'a> PositionTier<'a> {
    pub fn of(p: &'a Patch<LegendPositionStyle>) -> Self {
        Self { edge: p.edge.as_ref(), align: p.leaves.align.as_ref(), overlay: p.leaves.overlay.as_ref() }
    }
}

/// The legend's edge, align and overlay: the chart's own tier, its family's, then the board's total
/// `charts.key.legend` that ends each leaf's walk.
pub fn walked_position(tiers: &Tiers<'_>) -> LegendPositionStyle {
    let total = &tiers.charts.key.legend.position;
    let ladder = Ladder::new(vec![tiers.own.position, tiers.family.position]);
    LegendPositionStyle {
        edge: ladder.find_map(|t| t.edge).map_or_else(|| total.edge.clone(), Clone::clone),
        leaves: PlacementLeaves {
            align: ladder.find_map(|t| t.align).unwrap_or(&total.leaves.align).clone(),
            overlay: ladder.find_map(|t| t.overlay).unwrap_or(&total.leaves.overlay).clone(),
        },
    }
}

/// Whether the key is shown at all: `key.visible`, the chart's own tier first, then its family's,
/// then the board's.
pub fn walked_key_visible(tiers: &Tiers<'_>) -> bool {
    tiers.own.visible.or(tiers.family.visible).unwrap_or(tiers.charts.key.visible)
}
