"""TDD tests for endpoint_labels.visible on layered single-series charts.

Regression coverage for: endpoint labels cannot be authored when there is no
color encoding. Before this fix, `EndpointLabelFeature.applies_to()` required
a base-level color channel
in "series" mode — a layered chart with no `color:` (e.g. a bar base +
a line overlay, each single-series) could never reach the endpoint-label
rail, even with `endpoint_labels.visible: true` authored.

The fix treats each layer (the base series plus every overlay layer) as its
own labeled endpoint on the SAME right_pane rail multi-series charts already
use — anchored on the base chart's own y-domain (single shared scale only;
a layer that pins its own axis_y.position is a genuine dual-axis chart and
is refused, see test_dual_axis_layer_raises below).
"""

from __future__ import annotations

from dbt_charts.core.diagnostics.codes_render import (
    ERR_LAYER_AXIS_POSITION_ENDPOINT_LABELS,
)

from ..._engine_render import render_chart_result


def _bar_with_layers_data():
    return [
        {"month": "Jan", "annual": 10.0, "cumulative": 10.0},
        {"month": "Feb", "annual": 20.0, "cumulative": 30.0},
        {"month": "Mar", "annual": 5.0, "cumulative": 35.0},
    ]


# --------------------------------------------------------------------------
# A layer pinning its own axis_y.position is a genuine dual-axis chart —
# the rail anchors on one shared y-scale, so this must raise, not mislabel.
# --------------------------------------------------------------------------


def test_dual_axis_layer_raises():
    chart = {
        "type": "bar",
        "x": "month",
        "y": "annual",
        "layers": [
            {
                "type": "line",
                "y": "cumulative",
                "label": "Cumulative",
                "axis_y": {"position": "right"},
            }
        ],
        "style": {"key": {"type": "direct"}},
    }
    errors = render_chart_result(chart, _bar_with_layers_data(), width=700).chart_errors
    [err] = [
        e for e in errors if e.code == ERR_LAYER_AXIS_POSITION_ENDPOINT_LABELS.code
    ]
    assert "style.key.type" in err.message
