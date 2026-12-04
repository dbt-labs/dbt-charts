"""Regression: implicit chart layout and orphan-chart cases.

When no explicit layout is present, charts render as implicit rows. Compile
still warns on charts defined but never referenced from an explicit layout.
"""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.engine.compile import wire_diagnostic
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.render_result import RenderResult

from ..._run import Run, planned


def _warnings(yaml_content: str) -> list[Diagnostic]:
    return [wire_diagnostic(w) for w in planned(yaml_content).compiled.diagnostics()]


def _render(
    yaml_content: str, local_project: Callable[..., FilesystemProject]
) -> RenderResult:
    run = Run(yaml_content, env=build_exec_env(local_project(Path.cwd())))
    return render(run.ctx, run.ledger, format="svg")


def _chart_order(rendered: RenderResult) -> list[str]:
    """The authored charts of the render, in the order the board draws them."""
    assert isinstance(rendered.output, str)
    paths = re.findall(r'data-authored-path="charts\.([^"]+)"', rendered.output)
    return list(dict.fromkeys(paths))


def test_charts_without_layout_compile_as_implicit_rows(
    local_project: Callable[..., FilesystemProject],
):
    yaml_content = """
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  c1:
    query: q
    type: bar
    x: x
    y: y
"""
    assert _warnings(yaml_content) == []
    assert _chart_order(_render(yaml_content, local_project)) == ["c1"]


def test_text_and_charts_without_layout_render(
    local_project: Callable[..., FilesystemProject],
):
    yaml_content = """
title: Has Implicit Chart Layout
text: |
  some prose
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  c1:
    query: q
    type: bar
    x: x
    y: y
"""
    rendered = _render(yaml_content, local_project)
    assert rendered.output
    assert rendered.board_error is None


def test_multiple_charts_without_layout_keep_authored_order(
    local_project: Callable[..., FilesystemProject],
):
    yaml_content = """
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  first:
    query: q
    type: bar
    x: x
    y: y
  second:
    query: q
    type: line
    x: x
    y: y
"""
    assert _warnings(yaml_content) == []
    assert _chart_order(_render(yaml_content, local_project)) == ["first", "second"]


def test_explicit_empty_layout_with_charts_still_render_errors(
    local_project: Callable[..., FilesystemProject],
):
    yaml_content = """
title: Explicit Empty Layout
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  c1:
    query: q
    type: bar
    x: x
    y: y
rows: []
"""
    assert [w.chart for w in _warnings(yaml_content)] == ["c1"]
    executor = Run(
        yaml_content,
        env=build_exec_env(local_project(Path.cwd())),
    )
    with pytest.raises(RenderError, match="defines charts.*no layout"):
        render(executor.ctx, executor.ledger)


def test_orphan_chart_in_layout_warns():
    # Two charts defined; only one referenced. Other is an orphan.
    yaml_content = """
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  used:
    query: q
    type: bar
    x: x
    y: y
  unused:
    query: q
    type: bar
    x: x
    y: y
rows:
  - used
"""
    orphan_warnings = [
        w for w in _warnings(yaml_content) if w.code == "WARN-UNREFERENCED-CHART"
    ]
    assert len(orphan_warnings) == 1
    assert orphan_warnings[0].chart == "unused"


def test_chart_defined_on_parent_referenced_from_nested_board_is_not_orphan():
    # Parent defines `c1`; nested board's layout references it. The orphan
    # walker resolves chart references globally — c1 should not be flagged.
    yaml_content = """
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  c1:
    query: q
    type: bar
    x: x
    y: y
rows:
  - rows:
      - c1
"""
    assert _warnings(yaml_content) == []


def test_content_only_board_still_allowed(
    local_project: Callable[..., FilesystemProject],
):
    yaml_content = """
title: Pure content
text: |
  Just some markdown.
"""
    assert _warnings(yaml_content) == []
    assert _chart_order(_render(yaml_content, local_project)) == []


def test_charts_referenced_from_rows_is_fine(
    local_project: Callable[..., FilesystemProject],
):
    yaml_content = """
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  c1:
    query: q
    type: bar
    x: x
    y: y
rows:
  - c1
"""
    assert _warnings(yaml_content) == []
    assert _chart_order(_render(yaml_content, local_project)) == ["c1"]
