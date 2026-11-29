"""A table drawn from a result the row limit cut says so on the page."""

from __future__ import annotations

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from .._run import Run
from .._scripted_env import ScriptedBackend, scripted_env

BOARD = """\
title: Probe
charts:
  c:
    query: q
    type: table
    style:
      pagination:
        mode: pages
        page_rows: 2
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""


def _svg(
    monkeypatch: pytest.MonkeyPatch,
    row_ceiling: int,
    board: str = BOARD,
    fmt: str = "svg",
) -> str:
    monkeypatch.setenv("DCT_MAX_ROWS_CEILING", str(row_ceiling))
    compiled = compile(board)
    assert compiled.success and compiled.board is not None, compiled.errors
    env = scripted_env(
        ScriptedBackend(
            [
                {"x": i, "label": f"a fairly long label {i}", "note": "n" * 40}
                for i in range(6)
            ]
        )
    )
    run = Run(compiled.board, env=env)
    return str(render(compiled.board, run.ctx, run.ledger, format=fmt).output)


def test_a_table_cut_by_the_row_limit_says_so_in_its_pager(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    svg = _svg(monkeypatch, 5)
    assert "1–2 / 5+ · truncated by row limit" in svg


def test_an_uncut_table_reads_its_exact_total(monkeypatch: pytest.MonkeyPatch) -> None:
    svg = _svg(monkeypatch, 100)
    assert "1–2 / 6<" in svg
    assert "+ ·" not in svg


def test_the_engine_draws_a_table_cut_by_the_row_limit(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    svg = _svg(monkeypatch, 5)
    after = engine_router.routing_counts()
    assert "1–2 / 5+ · truncated by row limit" in svg
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


def _on_the_engine(svg: str, before: dict[str, int], after: dict[str, int]) -> None:
    assert after["engine"] == before["engine"] + 1, svg[:200]
    assert after["fallback"] == before["fallback"]


def test_a_scrolling_table_cut_by_the_row_limit_names_the_cut_in_its_template(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    svg = _svg(monkeypatch, 5, BOARD.replace("mode: pages", "mode: scroll"))
    _on_the_engine(svg, before, engine_router.routing_counts())
    assert "{total}+ \u00b7 truncated by row limit" in svg


def test_a_cut_page_runtime_table_words_its_range_with_the_cut(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    html = _svg(monkeypatch, 5, fmt="html")
    _on_the_engine(html, before, engine_router.routing_counts())
    assert "{total}+" in html


def test_a_note_that_does_not_fit_beside_the_pages_leaves_the_total_alone(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    svg = _svg(
        monkeypatch, 5, BOARD.replace("title: Probe", "title: Probe\nwidth: 260")
    )
    _on_the_engine(svg, before, engine_router.routing_counts())
    assert "5+" in svg
    assert "truncated by" not in svg


def test_a_pooled_scrolling_table_counts_its_pages_by_the_viewport(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Three viewport pages need a wider sequence than the one page the pool's
    own page size would count, so the note no longer fits beside it."""
    board = BOARD.replace("mode: pages", "mode: scroll").replace(
        "title: Probe", "title: Probe\nwidth: 320"
    )
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = _svg(monkeypatch, 5, board, "html")
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    html = _svg(monkeypatch, 5, board, "html")
    _on_the_engine(html, before, engine_router.routing_counts())
    assert "{total}+" in html
    assert "truncated by" not in html
    assert "truncated by" not in legacy
