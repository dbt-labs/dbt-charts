"""Pie theta values must be validated before they reach share math or labels.

Regression for the wheel-first labeling gauntlet (2026-07-20): a NULL theta
value silently coerced to a zero share in ``compute_shares``, then crashed
formatting ``None`` with ``'{:,.0f}'.format(value)`` in the default per-slice
label template — a raw ``TypeError: unsupported format string passed to
NoneType.__format__`` reaching the CLI instead of a diagnostic naming the
chart and column. A negative theta is a sibling defect: a pie slice cannot
represent a negative share of the whole.

Drives the real end-to-end path (``render_dashboard``, in-process static
data — no warehouse needed) so the resolve/emit wiring is pinned too, not
just a validator called in isolation.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import BoardRenderResult, render_dashboard
from dbt_charts.core.diagnostics.diagnostic import Diagnostic
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import InMemoryBoard


def _render_pie(
    tmp_path: Path, rows: list[tuple[str, Any]], *, chart_type: str = "pie"
) -> BoardRenderResult:
    project = FilesystemProject(tmp_path)
    registry = build_exec_env(project, read_only=False)
    values = json.dumps([list(row) for row in rows])
    yaml_content = f"""
title: pie theta validation
queries:
  data:
    columns: [k, v]
    values: {values}
charts:
  c:
    type: {chart_type}
    query: data
    color: k
    theta: v
rows:
  - c
"""
    return render_dashboard(
        board=InMemoryBoard(yaml_content, path=project.path("charts/_t.yml")),
        project=project,
        env=registry,
        result_cache=None,
    )


def _diagnostic(result: BoardRenderResult) -> Diagnostic:
    """The single diagnostic wherever the render pipeline surfaced it."""
    if result.board_error is not None:
        return result.board_error
    assert result.chart_errors, f"expected an error, got status={result.status!r}"
    return result.chart_errors[0]


class TestNullTheta:
    def test_null_theta_raises_clean_diagnostic_not_raw_typeerror(
        self, tmp_path: Path
    ) -> None:
        result = _render_pie(tmp_path, [("A", None), ("B", 12), ("C", 7)])

        diagnostic = _diagnostic(result)
        assert diagnostic.code == "ERR-PIE-NULL-THETA"
        assert "c" in (diagnostic.chart or diagnostic.message)
        assert "v" in diagnostic.message


class TestNegativeTheta:
    def test_negative_theta_raises_clean_diagnostic(self, tmp_path: Path) -> None:
        result = _render_pie(tmp_path, [("A", -5), ("B", 12), ("C", 7)])

        diagnostic = _diagnostic(result)
        assert diagnostic.code == "ERR-PIE-NEGATIVE-THETA"
        assert "v" in diagnostic.message


class TestAcceptedShapes:
    """Ordinary, valid pie data must still render — no false-positive guard."""

    def test_all_positive_pie_renders(self, tmp_path: Path) -> None:
        result = _render_pie(tmp_path, [("A", 50), ("B", 30), ("C", 20)])
        assert result.status == "ok"
        assert not result.chart_errors

    def test_genuine_zero_slice_renders(self, tmp_path: Path) -> None:
        """A zero share is valid data; must not be conflated with null."""
        result = _render_pie(tmp_path, [("A", 50), ("B", 0), ("C", 50)])
        assert result.status == "ok"
        assert not result.chart_errors

    def test_single_slice_pie_renders(self, tmp_path: Path) -> None:
        result = _render_pie(tmp_path, [("A", 100)])
        assert result.status == "ok"
        assert not result.chart_errors

    def test_donut_renders(self, tmp_path: Path) -> None:
        result = _render_pie(
            tmp_path, [("A", 50), ("B", 30), ("C", 20)], chart_type="donut"
        )
        assert result.status == "ok"
        assert not result.chart_errors

    def test_null_in_a_non_theta_column_renders(self, tmp_path: Path) -> None:
        """Null in `color`, not `theta`, must not trip the theta guard."""
        result = _render_pie(tmp_path, [(None, 50), ("B", 30), ("C", 20)])
        assert result.status == "ok"
        assert not result.chart_errors
