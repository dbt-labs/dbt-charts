"""TDD tests for the endpoint-labels primitive on the bar family.

Mirrors the line/area implementation: a multi-series column chart with
``style.bar.legend.position.edge: endpoints`` emits an ``hconcat`` with the
chart pane on the left and a series-label pane on the right. Anchor
computation is per-family:

- Stacked column (stack mode None / "zero"): segment midpoint of each
  series in the rightmost x column.
- 100% stacked (stack mode "normalize"): segment midpoint expressed on
  the 0..1 normalized scale.

Tests use synthetic data so the expected anchor y values are computable
by hand without pinning any theme literals.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics.codes_render import (
    ERR_ENDPOINT_LABELS_NEGATIVE_STACK,
)

from ..._engine_render import render_chart_result

# ---------------------------------------------------------------------------
# Label-pane structure (mirrors the line/area shape)
# ---------------------------------------------------------------------------


def test_negative_values_raise_registered_code_not_err_internal() -> None:
    """A stacked chart whose author asked for direct labels but whose data goes
    negative fails with the registered code, and its fix names the field's full
    authored path (`style.key.type`)."""
    result = render_chart_result(
        {
            "type": "bar",
            "x": "date",
            "y": "value",
            "color": "series",
            "style": {"stack": "zero", "key": {"type": "direct"}},
        },
        [
            {"date": "2024-01-01", "value": 10, "series": "A"},
            {"date": "2024-01-01", "value": -20, "series": "B"},
        ],
        width=700,
    )
    [err] = result.chart_errors
    assert err.code == ERR_ENDPOINT_LABELS_NEGATIVE_STACK.code
    assert "style.key.type" in err.message
