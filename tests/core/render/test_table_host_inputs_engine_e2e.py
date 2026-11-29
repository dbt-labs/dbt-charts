"""End-to-end: a board with a table draws on the whole-board engine with the host inputs the current
renderer gives it: the data freshness stamp, a flat export's fit-to-slot tables, and the open page."""

from __future__ import annotations

import re
from collections.abc import Iterator
from datetime import UTC, datetime, timedelta
from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.compile.models.cache import CachePolicy
from dbt_charts.core.render import engine_router, render
from dbt_charts.core.render.controls import flat_export

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_MODES = [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]

_WIDE_ROWS = [
    {f"column_number_{i}": f"a value that is long {r}" for i in range(12)}
    for r in range(3)
]
_PAGED_ROWS = [{"name": f"row {i:02d}", "val": i} for i in range(30)]

_BOARD = """
width: 400
style:
  timestamp:
    format: "%H:%M %Z"
charts:
  t:
    query: q
    type: table
    style:
      pagination:
        mode: pages
        page_rows: 5
{table_style}rows:
  - t
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _render(
    mode: engine_router.EngineMode,
    rows: list[dict[str, Any]],
    *,
    variables: dict[str, Any] | None = None,
    aged: datetime | None = None,
    flat: bool = False,
    fmt: str = "svg",
    table_style: str = "",
) -> tuple[str, int]:
    """The SVG and how many boards the engine drew while rendering it."""
    engine_router.set_engine_mode(mode)
    result = compile(_BOARD.replace("{table_style}", table_style))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    if aged is not None:
        run.ledger.ages = [("_seeded", aged, CachePolicy(enabled=True, ttl=None), True)]
    before = engine_router.routing_counts()["engine"]
    with flat_export(flat):
        rendered = render(
            result.board,
            run.ctx,
            run.ledger,
            format=fmt,
            variables=variables,
        )
    assert isinstance(rendered.output, str)
    return rendered.output, engine_router.routing_counts()["engine"] - before


def _stamp(svg: str) -> str:
    return " ".join(re.findall(r">(\d\d:\d\d UTC)<", svg))


@pytest.mark.parametrize("mode", _MODES)
def test_the_stamp_is_the_stalest_cache_hit_not_the_render_instant(
    mode: engine_router.EngineMode,
) -> None:
    aged = datetime.now(UTC) - timedelta(hours=2, minutes=17)
    svg, engine = _render(mode, _PAGED_ROWS, aged=aged)
    assert aged.strftime("%H:%M UTC") in _stamp(svg)
    assert engine == (mode is engine_router.EngineMode.AUTO)


_FROZEN = "      column_layout:\n        freeze: 1\n"


@pytest.mark.parametrize("mode", _MODES)
def test_a_wide_table_scrolls_sideways_unless_the_render_is_a_flat_export(
    mode: engine_router.EngineMode,
) -> None:
    scrolls, _ = _render(mode, _WIDE_ROWS, table_style=_FROZEN)
    assert "data-dbt-table-scroll" in scrolls
    fits, engine = _render(mode, _WIDE_ROWS, flat=True, table_style=_FROZEN)
    assert "data-dbt-table-scroll" not in fits
    # A frozen column pins while the table scrolls sideways: a flat export must lift it, not fail on it.
    assert "pins columns" not in fits
    assert engine == (mode is engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("mode", _MODES)
def test_a_table_opens_on_the_page_its_variable_names(
    mode: engine_router.EngineMode,
) -> None:
    first, _ = _render(mode, _PAGED_ROWS, fmt="html")
    assert 'data-dbt-table="t"' in first
    assert 'data-dbt-page="1"' in first
    third, engine = _render(mode, _PAGED_ROWS, variables={"t_page": 3}, fmt="html")
    assert 'data-dbt-page="3"' in third
    assert engine == (mode is engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("mode", _MODES)
@pytest.mark.parametrize(
    ("n_rows", "carries"),
    [(60, "all 12 pages"), (1200, "the first 20 pages")],
)
def test_the_text_format_states_the_static_pages_a_table_carries(
    mode: engine_router.EngineMode, n_rows: int, carries: str
) -> None:
    rows = [{"name": f"row {i}", "val": i} for i in range(n_rows)]
    text, engine = _render(mode, rows, fmt="text")
    pages = n_rows // 5
    assert (
        f"- {n_rows:,} rows, 5 a page, {pages} pages; the static file carries {carries}"
        in text
    )
    assert "STATIC-PAGINATION" not in text
    assert engine == (mode is engine_router.EngineMode.AUTO)
