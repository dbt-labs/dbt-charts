"""A chart that resolve rejects is reported with its chart error on the engine."""

from __future__ import annotations

import pytest

from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_ROWS = [
    {
        "category": "a",
        "g": "s",
        "value": 10.0,
        "other": 3.0,
        "neg": -1.0,
        "text": "p",
        "when": "2025-01-01",
    },
    {
        "category": "b",
        "g": "t",
        "value": 20.0,
        "other": None,
        "neg": -2.0,
        "text": "q",
        "when": "2025-02-01",
    },
    {
        "category": "c",
        "g": "s",
        "value": 15.0,
        "other": 5.0,
        "neg": -3.0,
        "text": "r",
        "when": "2025-03-01",
    },
]


def _board(chart: str) -> str:
    body = "".join(f"    {line}\n" for line in chart.strip().splitlines())
    return (
        "queries:\n  q:\n    sql: SELECT * FROM t\n    source: test_source\n"
        f"charts:\n  c:\n    query: q\n{body}rows:\n  - c\nwidth: 400\n"
    )


def _errors(yaml: str) -> list[str]:
    run = Run(yaml, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [e.code for e in rendered.chart_errors]


_BOARDS = {
    "scatter-tooltip-beside-a-date-y": (
        "type: scatter\nx: value\ny: when\ntooltip:\n  - other",
        "ERR-INTERNAL",
    ),
    "table-scale-palette-without-a-table-surface": (
        "type: table\nstyle:\n  columns:\n    value:\n      scale:\n        background:\n          palette: category-6-tonal-blue",
        "ERR-INTERNAL",
    ),
}


@pytest.mark.parametrize("name", sorted(_BOARDS))
def test_the_engine_reports_the_chart_error(
    name: str,
) -> None:
    chart, code = _BOARDS[name]
    assert _errors(_board(chart)) == [code], name
