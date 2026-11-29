"""An engine error re-keyed to the chart that holds it reads as production's does."""

from __future__ import annotations

from dbt_charts import _engine
from dbt_charts.core.diagnostics.diagnostic import build_diagnostic
from dbt_charts.core.render.engine import chart_data_error


def test_a_rekeyed_engine_error_keeps_its_cause_text_and_its_chart_id() -> None:
    """A pie's attached table raises under `<pie>__attached_table`; the error is the pie's."""
    cause = (
        'ERR-TABLE-SWATCH-NOT-COLOR: chart_id="p__attached_table", row_index=0, '
        'swatch_column="swatch", value="rgb(10, 20, 30)"'
    )
    exc = _engine.RenderDiagnosticError(cause)
    exc.code = "ERR-TABLE-SWATCH-NOT-COLOR"
    exc.params = {
        "chart_id": "p",
        "row_index": 0,
        "swatch_column": "swatch",
        "value": "rgb(10, 20, 30)",
    }
    exc.cause_params = {**exc.params, "chart_id": "p__attached_table"}
    try:
        raise chart_data_error(exc) from exc
    except Exception as raised:  # noqa: BLE001 — the test reads the raised error whole
        diagnostic = build_diagnostic(raised)
    assert "table 'p__attached_table': column 'swatch'" in diagnostic.message
    assert diagnostic.fields["chart_id"] == "p"
    assert diagnostic.cause == cause
