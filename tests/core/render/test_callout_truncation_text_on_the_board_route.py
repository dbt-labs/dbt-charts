"""A callout cut to its line cap reports its text as written on the board route, the
image path the author wrote and not the `data:` URI the engine draws."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.core.board import render_dashboard
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router

from ...conftest import InMemoryProject

_SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>'
_YAML = f"""
title: Probe
charts:
  note:
    type: callout
    message: "![m](/shot.svg) {"word " * 200}"
rows:
  - note
width: 200
"""


@pytest.fixture(autouse=True)
def _auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def test_a_cut_callout_with_an_image_reports_the_text_as_written() -> None:
    project = InMemoryProject(
        Path("/proj"), {"sales.yml": _YAML, "charts/shot.svg": _SVG}
    )
    before = engine_router.routing_counts()["engine"]
    result = render_dashboard(
        board=project.path("sales.yml").read_board(),
        variables=None,
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )
    assert engine_router.routing_counts()["engine"] == before + 1
    (warning,) = [w for w in result.warnings if w.code == "WARN-CALLOUT-TEXT-TRUNCATED"]
    assert "![m](/shot.svg)" in warning.message
    assert "data:" not in warning.message
