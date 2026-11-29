//! `compile/resolve/style/legend_position.py`: the concrete placement a legend takes from the leaves someone
//! placed (`decide_legend_position`), and the placements no one draws (`validate_cartesian_position`). Every
//! family and layout reads a placement from here; none derives its own.

use board_model::rule::Auto;
use board_model::style::legend::{LegendAlign, LegendEdge, PlacementLeaves};
use diagnostic::{diag, Diagnostic};
use model_core::Engine;

/// `SUPPORTED_PLACEMENTS`: the placements `validate_cartesian_position` accepts, as its error's `supported` param joins them.
pub const SUPPORTED_PLACEMENTS: [&str; 3] = [
    "any edge, `align: start|center`, `overlay: false`",
    "`edge: top|bottom`, `align: start|end`, `overlay: true`",
    "any edge, `align: center`, `overlay: true`",
];

/// A legend's decided placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub edge: LegendEdge,
    pub align: LegendAlign,
    pub overlay: bool,
}

impl Placement {
    /// The strip at the start of the right edge, where a Vega legend stands unplaced.
    pub const RIGHT: Self = Self { edge: LegendEdge::Right, align: LegendAlign::Start, overlay: false };

    /// Whether the legend reserves a strip and stands at the start of its edge, where an unplaced one does.
    pub fn starts_reserved(&self) -> bool {
        self.align == LegendAlign::Start && !self.overlay
    }
}

/// An authored edge leaf: `auto` reads as unset, so the engine decides.
pub fn placed_edge(edge: &Engine<LegendEdge, Auto>) -> Option<LegendEdge> {
    match edge {
        Engine::Value(edge) => Some(*edge),
        Engine::Rule(Auto::Auto) => None,
    }
}

/// `decide_legend_position` of the leaves someone placed, `None` where the engine decides (`placed_edge`, `placed_align` and
/// `placed_overlay`: `auto` and unset). A family that asks for a `top_strip` puts the legend there
/// whatever edge was placed (production turns the strip off when the author moves the edge, so callers pass it only for an
/// unplaced one); a `radial` family (pie, donut) never overlays; a floating legend with no edge anchors to the top, and any
/// other to the right.
pub fn decide_placed(edge: Option<LegendEdge>, align: Option<LegendAlign>, overlay: Option<bool>, top_strip: bool, radial: bool) -> Placement {
    let overlay = !radial && overlay.unwrap_or(false);
    let edge = match edge {
        _ if top_strip => LegendEdge::Top,
        Some(edge) => edge,
        None if overlay => LegendEdge::Top,
        None => LegendEdge::Right,
    };
    Placement { edge, align: align.unwrap_or(LegendAlign::Start), overlay }
}

/// [`decide_placed`] of a style's edge and [`PlacementLeaves`].
pub fn decide(edge: &Engine<LegendEdge, Auto>, leaves: &PlacementLeaves, top_strip: bool, radial: bool) -> Placement {
    let align = match leaves.align {
        Engine::Value(align) => Some(align),
        Engine::Rule(Auto::Auto) => None,
    };
    let overlay = match leaves.overlay {
        Engine::Value(overlay) => Some(overlay),
        Engine::Rule(Auto::Auto) => None,
    };
    decide_placed(placed_edge(edge), align, overlay, top_strip, radial)
}

/// The corners a floating legend tries in order (`decide_legend_position`'s `corners`): an edge and an alignment the author left to the engine
/// each search both of theirs, the edge unless a top strip forced it. Any other legend has just its own.
pub fn corners(edge: &Engine<LegendEdge, Auto>, leaves: &PlacementLeaves, placement: Placement, top_strip: bool) -> Vec<(LegendEdge, LegendAlign)> {
    if !(placement.overlay && matches!(placement.edge, LegendEdge::Top | LegendEdge::Bottom)) {
        return vec![(placement.edge, placement.align)];
    }
    let edges = if top_strip || placed_edge(edge).is_some() { vec![placement.edge] } else { vec![LegendEdge::Top, LegendEdge::Bottom] };
    let aligns = if matches!(leaves.align, Engine::Value(_)) { vec![placement.align] } else { vec![LegendAlign::Start, LegendAlign::End] };
    edges.into_iter().flat_map(|edge| aligns.iter().map(move |&align| (edge, align))).collect()
}

/// `validate_cartesian_position`: a placement no one draws is production's error, never moved to a nearby one.
pub fn validate_cartesian_position(placement: Placement, chart_id: &str) -> Result<(), Diagnostic> {
    let Placement { edge, align, overlay } = placement;
    let along = matches!(edge, LegendEdge::Top | LegendEdge::Bottom);
    let drawn = if overlay { align == LegendAlign::Center || (along && align != LegendAlign::Center) } else { align != LegendAlign::End };
    if drawn {
        return Ok(());
    }
    Err(diag::err_legend_position_unsupported(chart_id, edge.as_str(), align.as_str(), overlay.to_string(), SUPPORTED_PLACEMENTS.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTO: Engine<LegendEdge, Auto> = Engine::Rule(Auto::Auto);
    const UNPLACED: PlacementLeaves = PlacementLeaves { align: Engine::Rule(Auto::Auto), overlay: Engine::Rule(Auto::Auto) };

    fn leaves(align: LegendAlign, overlay: bool) -> PlacementLeaves {
        PlacementLeaves { align: Engine::Value(align), overlay: Engine::Value(overlay) }
    }

    #[test]
    fn an_unplaced_legend_sits_at_the_start_of_the_right_edge() {
        assert_eq!(decide(&AUTO, &UNPLACED, false, false), Placement { edge: LegendEdge::Right, align: LegendAlign::Start, overlay: false });
    }

    #[test]
    fn a_floating_legend_with_no_edge_anchors_to_the_top() {
        assert_eq!(decide(&AUTO, &leaves(LegendAlign::Start, true), false, false).edge, LegendEdge::Top);
        assert_eq!(decide(&Engine::Value(LegendEdge::Left), &leaves(LegendAlign::Start, true), false, false).edge, LegendEdge::Left);
    }

    #[test]
    fn a_floating_legend_with_nothing_placed_searches_every_top_and_bottom_corner() {
        let placed = decide(&AUTO, &leaves(LegendAlign::Start, true), false, false);
        assert_eq!(corners(&AUTO, &leaves(LegendAlign::Start, true), placed, false), [(LegendEdge::Top, LegendAlign::Start), (LegendEdge::Bottom, LegendAlign::Start)]);
        let unaligned = PlacementLeaves { align: Engine::Rule(Auto::Auto), overlay: Engine::Value(true) };
        let placed = decide(&AUTO, &unaligned, false, false);
        assert_eq!(corners(&AUTO, &unaligned, placed, false).len(), 4);
        assert_eq!(corners(&AUTO, &unaligned, placed, true), [(LegendEdge::Top, LegendAlign::Start), (LegendEdge::Top, LegendAlign::End)]);
    }

    #[test]
    fn a_radial_legend_never_floats() {
        let placed = decide(&AUTO, &leaves(LegendAlign::End, true), false, true);
        assert_eq!(placed, Placement { edge: LegendEdge::Right, align: LegendAlign::End, overlay: false });
    }

    #[test]
    fn a_top_strip_wins_over_a_placed_edge() {
        assert_eq!(decide(&Engine::Value(LegendEdge::Left), &UNPLACED, true, false).edge, LegendEdge::Top);
    }

    #[test]
    fn production_draws_the_three_supported_placements_and_raises_for_the_rest() {
        let at = |edge, align, overlay| validate_cartesian_position(Placement { edge, align, overlay }, "c");
        for (edge, align, overlay) in [
            (LegendEdge::Left, LegendAlign::Start, false),
            (LegendEdge::Right, LegendAlign::Center, false),
            (LegendEdge::Bottom, LegendAlign::End, true),
            (LegendEdge::Left, LegendAlign::Center, true),
        ] {
            assert!(at(edge, align, overlay).is_ok(), "{edge:?} {align:?} {overlay}");
        }
        for (edge, align, overlay) in [(LegendEdge::Right, LegendAlign::End, false), (LegendEdge::Left, LegendAlign::Start, true), (LegendEdge::Right, LegendAlign::End, true)] {
            assert!(at(edge, align, overlay).unwrap_err().to_string().contains("ERR-LEGEND-POSITION-UNSUPPORTED"), "{edge:?} {align:?} {overlay}");
        }
    }
}
