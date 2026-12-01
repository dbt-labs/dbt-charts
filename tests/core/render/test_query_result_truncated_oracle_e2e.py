"""End-to-end: WARN-QUERY-RESULT-TRUNCATED surfaces from render() on both routes exactly as main's
Python detector gave it: one finding per truncated query, on the chart that owns it or, for a
demand-executed upstream, on the query; a composed result names its upstreams."""

from __future__ import annotations

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-QUERY-RESULT-TRUNCATED"

_TABLE_BOARD = """
title: Probe
charts:
  c:
    query: q
    type: table
    columns:
      - x
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""

_RANGE_BAR = """
title: Probe
queries:
  q:
    sql: SELECT x, x AS y FROM range(10) AS t(x)
    source: db
charts:
  c:
    query: q
    type: bar
    x: x
    y: y
rows:
  - c
"""

_THREE = [{"x": 1}, {"x": 2}, {"x": 3}]

_TABLE: dict[str, Case] = {
    "the row ceiling cuts a scripted result": (
        {"yaml": _TABLE_BOARD, "ceiling": 2},
        _THREE,
    ),
    "a result under the ceiling": ({"yaml": _TABLE_BOARD, "ceiling": 100}, _THREE),
    "a fetch that stopped at the byte budget": (
        {"yaml": _TABLE_BOARD, "stopped": "max_result_bytes"},
        [{"x": 1}, {"x": 2}],
    ),
    "a fetch cut to zero rows by the byte budget": (
        {"yaml": _TABLE_BOARD, "stopped": "max_result_bytes"},
        [],
    ),
    "a real source over the ceiling": (
        {"yaml": _RANGE_BAR, "ceiling": 3, "duckdb": True},
        [],
    ),
    "a persistent-cache warm hit keeps the warning": (
        {
            "yaml": _RANGE_BAR,
            "ceiling": 3,
            "duckdb": True,
            "cache": True,
            "twice": True,
        },
        [],
    ),
    "a truncated upstream no chart owns": (
        {
            "yaml": """
title: Probe
queries:
  upstream:
    sql: SELECT * FROM range(10) AS t(n)
    source: db
    cache: true
  composed:
    sql: SELECT * FROM {{ queries.upstream.cache }} LIMIT 1
    source: db
charts:
  c:
    query: composed
    type: table
    columns:
      - n
rows:
  - c
""",
            "ceiling": 2,
            "duckdb": True,
            "cache": True,
        },
        [],
    ),
    "a chart built from a truncated upstream, fresh then warm": (
        {
            "yaml": """
title: Probe
queries:
  base:
    sql: SELECT x FROM range(10) AS t(x)
    source: db
  row_count:
    sql: SELECT count(*) AS n FROM {{ queries.base.cache }}
    source: db
charts:
  c:
    query: row_count
    type: kpi
    value: n
rows:
  - c
""",
            "ceiling": 3,
            "duckdb": True,
            "cache": True,
            "twice": True,
        },
        [],
    ),
    "only the truncated chart of two warns": (
        {
            "yaml": """
title: Probe
charts:
  big:
    query: many
    type: bar
    x: x
    y: y
  small:
    query: few
    type: bar
    x: x
    y: y
queries:
  many:
    sql: SELECT x, x AS y FROM range(10) AS t(x)
    source: db
  few:
    sql: SELECT x, x AS y FROM range(2) AS t(x)
    source: db
rows:
  - big
  - small
""",
            "ceiling": 3,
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
    assert found(_TABLE[case], _CODE, mode) == recorded("query_result_truncated")[case]
