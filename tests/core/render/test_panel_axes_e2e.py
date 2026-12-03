"""A faceted bar's `ChartFacts.panel_axes` is the engine's bind export."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render, renderer
from dbt_charts.core.render.warnings.chart_facts import ChartFacts

from ..._run import Run

_ROWS = [
    ["a", 1, "paid", "us"],
    ["a", 2, "free", "us"],
    ["b", 3, "paid", "eu"],
    ["b", 4, "free", "eu"],
]

_YAML = f"""
title: Probe
charts:
  split:
    query: q
    type: bar
    x: x
    y: y
    multiples:
      rows: tier
      columns: region
queries:
  q:
    type: values
    columns: [x, y, tier, region]
    values: {_ROWS!r}
rows:
  - split
"""


def _panel_axes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> tuple[tuple[str, tuple[str, ...]], ...]:
    seen: list[dict[str, ChartFacts]] = []
    build = renderer.with_drawn_charts

    def spy(*args: object, **kwargs: object) -> dict[str, ChartFacts]:
        charts = build(*args, **kwargs)  # type: ignore[arg-type]  # forwards the seam's own arguments
        seen.append(charts)
        return charts

    monkeypatch.setattr(renderer, "with_drawn_charts", spy)
    result = compile(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    render(result.board, run.ctx, run.ledger, format="svg")
    (charts,) = seen
    return tuple((axis.field, axis.values) for axis in charts["split"].panel_axes)


def test_a_faceted_bars_panel_axes_are_the_rows_values_in_panel_order(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    assert _panel_axes(tmp_path, monkeypatch) == (
        ("tier", ('"paid"', '"free"')),
        ("region", ('"us"', '"eu"')),
    )
