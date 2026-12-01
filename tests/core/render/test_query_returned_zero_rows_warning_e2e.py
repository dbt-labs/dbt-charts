"""End-to-end: WARN-QUERY-RETURNED-ZERO-ROWS surfaces from render() on both routes exactly as main's
Python detector gave it: every chart whose query came back empty, except a result truncated to nothing."""

from __future__ import annotations

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-QUERY-RETURNED-ZERO-ROWS"


def _board(
    chart: str = "type: bar\n    x: x\n    y: y", queries: str = "SELECT * FROM t"
) -> str:
    return f"""
title: Probe
charts:
  c:
    query: q
    {chart}
queries:
  q:
    sql: {queries}
    source: test_source
rows:
  - c
"""


_ONE = [{"x": "a", "y": 1}]

_TABLE: dict[str, Case] = {
    "a bar over zero rows": ({"yaml": _board()}, []),
    "a bar over one row": ({"yaml": _board()}, _ONE),
    "a kpi over zero rows": ({"yaml": _board("type: kpi\n    value: y")}, []),
    "a table over zero rows": (
        {"yaml": _board("type: table\n    columns:\n      - x")},
        [],
    ),
    "a line over zero rows": ({"yaml": _board("type: line\n    x: x\n    y: y")}, []),
    "zero rows because the byte budget cut them all": (
        {"yaml": _board(), "stopped": "max_result_bytes"},
        [],
    ),
    "only the empty chart of two warns": (
        {
            "yaml": """
title: Probe
charts:
  empty:
    query: none
    type: bar
    x: x
    y: y
  full:
    query: some
    type: bar
    x: x
    y: y
queries:
  none:
    sql: SELECT x, x AS y FROM range(10) AS t(x) WHERE x > 100
    source: db
  some:
    sql: SELECT x, x AS y FROM range(3) AS t(x)
    source: db
rows:
  - empty
  - full
""",
            "duckdb": True,
        },
        [],
    ),
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert (
        found(_TABLE[case], _CODE, mode) == recorded("query_returned_zero_rows")[case]
    )
