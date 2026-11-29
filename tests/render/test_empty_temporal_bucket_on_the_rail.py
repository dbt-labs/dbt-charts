"""A daily line with two measures draws a day no row fills: its tick, gridline and label, as a single measure does."""

from __future__ import annotations

import re
from datetime import UTC, datetime
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from .._run import Run

_DAYS = [1, 2, 3, 4, 6, 7, 8, 9, 10]

_BOARD = """
queries:
  q:
    type: values
    columns: [created_date, p50, p90]
    values:
{values}
charts:
  c:
    query: q
    type: line
    title: Merge Queue
    x: created_date
    y: {y}
rows: [c]
theme: clarity
style:
  footer:
    visible: false
  timestamp:
    visible: false
"""


def _render(mode: engine_router.EngineMode, y: str, tmp_path: Path) -> str:
    values = "\n".join(
        f"      - ['2026-11-{day:02d}', {10 + day}, {20 + 2 * day}]" for day in _DAYS
    )
    engine_router.set_engine_mode(mode)
    try:
        result = compile_board(_BOARD.format(values=values, y=y))
        assert result.success and result.board is not None, result.errors
        run = Run(
            result.board,
            build_exec_env(FilesystemProject(tmp_path)),
            clock=lambda: datetime(2026, 11, 11, tzinfo=UTC),
        )
        rendered = render(result.board, run.ctx, run.ledger, format="svg")
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    assert "ERR-ENGINE-REFUSED" not in rendered.output, rendered.output[:400]
    return rendered.output


def _x_labels(svg: str) -> list[str]:
    """The x axis's label texts, in document order: the muted-ink text."""
    return re.findall(r'<text[^>]*fill="#626366"[^>]*>([^<]*)</text>', svg)


def _fractions(xs: list[float]) -> list[float]:
    """Positions as fractions of the span they cover: the rail narrows the plot, not the law."""
    lo, hi = min(xs), max(xs)
    return [(x - lo) / (hi - lo) for x in xs]


def _label_xs(svg: str) -> list[float]:
    found = re.findall(
        r'<text[^>]*?\bx="(-?[\d.]+)"[^>]*fill="#626366"[^>]*>[^<]*</text>', svg
    )
    return sorted(float(x) for x in found)


def _gridline_xs(svg: str) -> list[float]:
    """The x of each vertical gridline (the clarity theme draws no tick marks)."""
    xs = []
    for x1, y1, x2, y2 in re.findall(
        r'<line[^>]*\bx1="(-?[\d.]+)"[^>]*\by1="(-?[\d.]+)"[^>]*\bx2="(-?[\d.]+)"[^>]*\by2="(-?[\d.]+)"',
        svg,
    ):
        height = float(y2) - float(y1)
        if x1 == x2 and height > 50:
            xs.append(float(x1))
    return sorted(xs)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.AUTO, engine_router.EngineMode.LEGACY]
)
def test_the_rail_arm_draws_the_day_no_row_fills_as_a_single_measure_does(
    mode: engine_router.EngineMode, tmp_path: Path
) -> None:
    rail_svg = _render(mode, "[p50, p90]", tmp_path)
    fit_svg = _render(mode, "p50", tmp_path)
    rail, fit = _x_labels(rail_svg), _x_labels(fit_svg)
    assert [str(day) for day in range(1, 11)] == [x for x in fit if x.isdigit()], fit
    assert rail == fit, (rail, fit)
    for name, xs in {
        "label": _label_xs,
        "gridline": _gridline_xs,
    }.items():
        rail_xs, fit_xs = xs(rail_svg), xs(fit_svg)
        assert len(rail_xs) == len(fit_xs) >= 10, (name, rail_xs, fit_xs)
        for got, want in zip(_fractions(rail_xs), _fractions(fit_xs), strict=True):
            assert abs(got - want) < 2e-3, (name, rail_xs, fit_xs)
