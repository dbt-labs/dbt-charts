"""WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS reaches RenderResult.warnings.

The engine measures the formatted center total against the hole the wheel draws
and warns when the total is wider; the warning anchors on the total's format.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_NARROW_ROWS = [{"category": "a", "amount": 113135}, {"category": "b", "amount": 1}]
_WIDE_ROWS = [{"category": "a", "amount": 5}]
# 1,000,000 integer-formats to "1,000,000" but compacts to "1M".
_MILLION_ROWS = [{"category": "a", "amount": 1000000}]

_CODE = "WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS"

_FORMAT = """
          format: {total_format}"""

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  c1:
    query: q
    type: donut
    theta: amount
    color: category
    total:
      label: Total
    style:
      inner_radius: 0.6
      marks:
        slice:
          labels:
            where: "false"
      total:
        value:{format_line}
          font:
            size: 18
rows:
  - c1
width: {width}
"""


def _warnings(
    rows: list[dict[str, Any]], width: int, total_format: str | None = "integer"
) -> list[Diagnostic]:
    format_line = (
        "" if total_format is None else _FORMAT.format(total_format=total_format)
    )
    run = Run(
        _BOARD.format(format_line=format_line, width=width),
        env=scripted_env(ScriptedBackend(rows)),
    )
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_fires_when_total_overflows_hole() -> None:
    (warning,) = _warnings(_NARROW_ROWS, 200)
    assert warning.chart == "c1"
    assert "113,136" in warning.message
    assert warning.fix


def test_anchors_on_the_total_format_an_author_can_set() -> None:
    (warning,) = _warnings(_NARROW_ROWS, 200)
    assert warning.path == "charts.c1.style.total.value.format"
    assert warning.field == "format"


def test_no_fire_when_total_fits() -> None:
    assert _warnings(_WIDE_ROWS, 400) == []


def test_compact_format_fits() -> None:
    """The warning measures the formatted string: "1M" fits where "1,000,000"
    would not."""
    assert _warnings(_MILLION_ROWS, 200, total_format="number") == []
    assert len(_warnings(_MILLION_ROWS, 200)) == 1


def test_unauthored_total_measures_the_default_format() -> None:
    """A donut with no format authored measures the comma-grouped integer
    preset, never a raw float repr."""
    (warning,) = _warnings(_MILLION_ROWS, 200, total_format=None)
    assert "1,000,000" in warning.message
    assert "1000000.0" not in warning.message
