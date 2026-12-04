"""A layer colored by a numeric field draws its own sequential scale."""

from __future__ import annotations

from typing import Any

import yaml

from dbt_charts.core.render import render

from ...._run import Run
from ...._scripted_env import ScriptedBackend, scripted_env

_ROWS: list[dict[str, Any]] = [
    {"x": "N", "y": 100, "z": 40, "lo": 20, "xn": 1, "num": 1, "grp": "a"},
    {"x": "S", "y": 90, "z": 50, "lo": 30, "xn": 2, "num": 2, "grp": "b"},
    {"x": "E", "y": 110, "z": 60, "lo": 10, "xn": 3, "num": 3, "grp": "a"},
]


def test_an_all_null_layer_color_is_refused_by_name() -> None:
    """A values query refuses a column with no value to type, so the rows come from a
    scripted query that declares the column a string."""
    rows = [{**row, "num": None} for row in _ROWS]
    chart = {
        "type": "bar",
        "x": "x",
        "y": "y",
        "layers": [{"type": "line", "y": "z", "color": "num"}],
    }
    board = {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {"c": {**chart, "query": "q"}},
        "rows": ["c"],
        "width": 700,
    }
    run = Run(yaml.safe_dump(board), env=scripted_env(ScriptedBackend(rows)))
    errors = render(run.ctx, run.ledger, format="svg").chart_errors
    assert "ERR-LAYER-COLOR-ALL-NULL" in {e.code for e in errors}
