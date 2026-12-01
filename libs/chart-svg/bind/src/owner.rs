//! Which route speaks for a chart's warning when a host draws with chart-renderer: the one place that says, so no relay dedupes.
//!
//! The engine's draw route is the bind's alone. Where chart-renderer draws every chart (the `legacy` mode, an engine refusal in `auto`)
//! the engine's bind still runs over the board for the diagnostics it decides, and chart-renderer's payload feed
//! (`chart_renderer::label_site::bound_warnings`) raises, for each chart of the families [`PAYLOAD_FED`] names, the codes it lists from the same
//! laws over its resolved payload. That feed sees the card's width and the baked axes of a chart the engine refused, so it speaks for those
//! and the bind stays silent.

use diagnostic::codes;

/// Who raises a code for a chart.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Speaker {
    Bind,
    ChartRenderer,
}

/// The codes chart-renderer's payload feed raises, each with the families of chart it raises it for.
const PAYLOAD_FED: [(&str, &[&str]); 4] = [
    (codes::WARN_ANNOTATION_NOTHING_DRAWN.id, &["bar", "line", "area", "scatter"]),
    (codes::WARN_LEGEND_VALUES_UNRESOLVED.id, &["line", "area"]),
    (codes::WARN_LINE_JOINS_MISSING_PERIODS.id, &["line", "area"]),
    (codes::WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH.id, &["bar", "line", "area", "scatter"]),
];

/// The route that speaks for `code` on a chart of `family` (`board::family`). `renderer_draws` is whether chart-renderer draws the board.
/// Only the `legacy` mode can mix the two feeds over one chart: in `auto` an engine refusal sends the whole board to the fallback,
/// so one route speaks for every chart on it.
pub fn speaker(code: &str, family: &str, renderer_draws: bool) -> Speaker {
    if renderer_draws && PAYLOAD_FED.iter().any(|(fed, families)| *fed == code && families.contains(&family)) {
        Speaker::ChartRenderer
    } else {
        Speaker::Bind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_renderer_speaks_only_for_the_families_it_feeds() {
        let code = codes::WARN_LEGEND_VALUES_UNRESOLVED.id;
        assert_eq!(speaker(code, "line", true), Speaker::ChartRenderer);
        assert_eq!(speaker(code, "line", false), Speaker::Bind);
        assert_eq!(speaker(code, "bar", true), Speaker::Bind);
        assert_eq!(speaker(codes::WARN_TREND_ON_BARS.id, "line", true), Speaker::Bind);
        let layered = codes::WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH.id;
        for family in ["bar", "line", "area", "scatter"] {
            assert_eq!(speaker(layered, family, true), Speaker::ChartRenderer);
            assert_eq!(speaker(layered, family, false), Speaker::Bind);
        }
        assert_eq!(speaker(layered, "pie", true), Speaker::Bind);
        let nothing_drawn = codes::WARN_ANNOTATION_NOTHING_DRAWN.id;
        assert_eq!(speaker(nothing_drawn, "scatter", true), Speaker::ChartRenderer);
        assert_eq!(speaker(nothing_drawn, "scatter", false), Speaker::Bind);
        assert_eq!(speaker(nothing_drawn, "pie", true), Speaker::Bind);
    }
}
