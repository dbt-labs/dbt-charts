"""The pie and color-series data warnings reach `RenderResult.warnings` from the compiled
facts on both routes: the whole-board engine and the current renderer."""

from __future__ import annotations

from collections.abc import Iterator
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_MANY = [[i, i, f"s{i}"] for i in range(40)]
_DOMINANT = [["a", 990], ["b", 10]]

_YAML = f"""
title: Probe
charts:
  series:
    query: many
    type: line
    x: x
    y: val
    color: series
  share:
    query: dominant
    type: pie
    theta: val
    color: cat
  shares:
    query: counts
    type: bar
    x: x
    y: val
    color: series
    style:
      stack: normalize
      axis_y:
        labels:
          format: ".0%"
queries:
  many:
    type: values
    columns: [x, val, series]
    values: {_MANY!r}
  counts:
    type: values
    columns: [x, series, val]
    values: [[a, p, 20], [a, q, 60], [b, p, 40], [b, q, 40]]
  dominant:
    type: values
    columns: [cat, val]
    values: {_DOMINANT!r}
rows:
  - series
  - share
  - shares
"""


def _codes(tmp_path: Path, mode: engine_router.EngineMode) -> set[str]:
    engine_router.set_engine_mode(mode)
    result = compile(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return {w.code for w in rendered.warnings}


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_the_data_warnings_of_the_facets_lane_reach_the_result(
    tmp_path: Path, mode: engine_router.EngineMode
) -> None:
    codes = _codes(tmp_path, mode)
    assert "WARN-TOO-MANY-COLOR-CATEGORIES" in codes
    assert "WARN-PIE-DOMINANT-SEGMENT" in codes
    assert "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE" in codes
