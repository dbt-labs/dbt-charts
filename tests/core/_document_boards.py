"""Boards built from authored YAML for the formats the engine writes as documents."""

from __future__ import annotations

from typing import Any

import yaml

from dbt_charts.core.compile import compile
from dbt_charts.core.compile.models.board.normalized import Board


def authored_chart(
    chart_type: str = "bar",
    x: str | None = "x_field",
    y: str | None = "y_field",
    **fields: Any,  # type-state: explicit_any — an authored chart field
) -> dict[str, Any]:
    """An authored chart, with `x`/`y` (or `theta`/`color` for a pie) defaulted as `make_chart` does."""
    chart: dict[str, Any] = {
        "id": fields.pop("id", f"test_{chart_type}"),
        "type": chart_type,
    }
    if chart_type in ("pie", "donut"):
        chart.update(theta=y, color=x)
    elif chart_type not in ("kpi", "callout", "table"):
        chart.update(x=x, y=y)
    chart.update(fields)
    return {k: v for k, v in chart.items() if v is not None}


def board_of(
    charts: list[dict[str, Any]],
    title: str = "Test Board",
    **board: Any,  # type-state: explicit_any — an authored board field
) -> Board:
    """A compiled board placing each chart in a row, every one over the same inline query."""
    named = {}
    for chart in charts:
        spec = {k: v for k, v in chart.items() if k != "id"}
        named[chart["id"]] = (
            spec
            if spec["type"] == "callout"
            else {"query": {"sql": "SELECT 1"}, **spec}
        )
    text = yaml.safe_dump(
        {
            "title": title,
            "source": "test",
            **board,
            "charts": named,
            "rows": list(named),
        }
    )
    compiled = compile(text)
    assert compiled.board is not None, [e.message for e in compiled.errors]
    return compiled.board


def board_from_yaml(text: str) -> Board:
    """A compiled board from authored YAML."""
    compiled = compile(text)
    assert compiled.board is not None, [e.message for e in compiled.errors]
    return compiled.board
