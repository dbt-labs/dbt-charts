//! What production refuses of a mirrored y axis (`MirrorAxisFeature.apply`, `mirror_axis.py`): the ghost repeats one
//! shared y scale on the far edge, so a chart whose y is several scales, or that stands an endpoint rail there, has none.

use diagnostic::{diag, Diagnostic};

/// The chart's facts a mirror's refusals read.
pub struct Facts<'a> {
    pub chart_id: &'a str,
    pub multiples: bool,
    /// The chart has `layers:`.
    pub layered: bool,
    /// A layer pins its own y axis (`axis_y.position`), or the measure runs along x: neither shares the base's scale.
    pub own_scale: bool,
    /// The measures of a list `y:`, which fold into one series each.
    pub measures: &'a [String],
    pub rail: bool,
}

/// Production's error for a mirrored axis the chart cannot mirror, in the order it raises them.
pub fn check(facts: &Facts<'_>) -> Result<(), Diagnostic> {
    if facts.layered && facts.own_scale {
        return Err(diag::err_mirror_layers(facts.chart_id));
    }
    if !facts.measures.is_empty() {
        return Err(diag::err_mirror_multi_series(facts.chart_id, facts.measures.join(", ")));
    }
    if facts.rail {
        return Err(if facts.multiples { diag::err_multiples_endpoint_labels(facts.chart_id) } else { diag::err_mirror_endpoint_labels(facts.chart_id) });
    }
    Ok(())
}

/// Production raises `ERR-MULTIPLES-INDEPENDENT-SCALE-MIRROR` while it resolves the chart: the card takes the board's width.
pub fn is_resolve_error(error: &Diagnostic) -> bool {
    error.code == diagnostic::codes::ERR_MULTIPLES_INDEPENDENT_SCALE_MIRROR.id
}

/// The errors of [`check`], which production raises while it renders the plot: the card takes the plot's slot.
pub fn is_render_error(error: &Diagnostic) -> bool {
    use diagnostic::codes;
    [&codes::ERR_MIRROR_LAYERS, &codes::ERR_MIRROR_MULTI_SERIES, &codes::ERR_MIRROR_ENDPOINT_LABELS, &codes::ERR_MULTIPLES_ENDPOINT_LABELS, &codes::ERR_MIRROR_UNMEASURABLE_ALIGN].iter().any(|code| error.code == code.id)
}
