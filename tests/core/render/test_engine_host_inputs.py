"""The host inputs the router feeds the engine: a table's foreign-key drill links and the
directory builtins."""

from __future__ import annotations

from types import SimpleNamespace
from typing import Any

import pytest

from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.link_schema import UnplannedLinkSchemaError
from dbt_charts.core.render import dir_context, engine_cell
from dbt_charts.core.render.chart import automatic_link

_BOARD = """
links:
  auto: true
source: dw
queries:
  q:
    source: dw
    sql: "SELECT id, customer_id FROM main.orders"
{extra_query}
charts:
  t:
    query: q
    type: table
{extra_chart}
{layout}
"""


def _board(layout: str, extra_query: str = "", extra_chart: str = "") -> Any:
    result = compile_board(
        _BOARD.format(layout=layout, extra_query=extra_query, extra_chart=extra_chart)
    )
    assert result.board is not None, result.errors
    return result.board


_RESULTS = SimpleNamespace(
    execute_query=lambda name, variables: [], link_schema=object()
)


def _patch(
    monkeypatch: pytest.MonkeyPatch,
    links: dict[str, str],
    identity: list[dict[str, str]],
) -> None:
    monkeypatch.setattr(automatic_link, "fk_column_links", lambda q, s: links)
    monkeypatch.setattr(
        automatic_link, "fetch_column_rows_for_link", lambda s, q: identity
    )


def test_a_table_gets_its_drill_links_except_on_its_one_identity_column(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    _patch(
        monkeypatch,
        {"id": "/data/x/{{ id }}", "customer_id": "/data/c/{{ customer_id }}"},
        [{"name": "id", "actual_type": "integer"}],
    )
    links, failed = engine_cell.fk_table_links(_board("rows:\n  - t"), _RESULTS, {})
    assert links == {"t": {"customer_id": "/data/c/{{ customer_id }}"}}
    assert failed == {}


def test_a_lookup_that_raises_fails_that_table_only(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def raises(query: object, schema: object) -> dict[str, str]:
        raise UnplannedLinkSchemaError("not planned")

    monkeypatch.setattr(automatic_link, "fk_column_links", raises)
    links, failed = engine_cell.fk_table_links(_board("rows:\n  - t"), _RESULTS, {})
    assert links == {}
    assert list(failed) == ["t"]
    assert isinstance(failed["t"], UnplannedLinkSchemaError)


def test_a_table_no_drawn_chart_shows_is_never_looked_up(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def raises(query: object, schema: object) -> dict[str, str]:
        raise UnplannedLinkSchemaError("not planned")

    monkeypatch.setattr(automatic_link, "fk_column_links", raises)
    board = _board(
        "rows:\n  - t",
        extra_chart="    visible: false",
    )
    links, failed = engine_cell.fk_table_links(board, _RESULTS, {})
    assert (links, failed) == ({}, {})


def test_a_lazy_listing_is_read_only_where_the_boards_text_names_it() -> None:
    scans: list[str] = []

    def lazy(name: str) -> object:
        def thunk() -> list[str]:
            scans.append(name)
            return [name]

        return dir_context._Lazy(thunk)  # noqa: SLF001

    builtins = {
        "this_dir": {"name": "r"},
        "siblings": lazy("siblings"),
        "tree": lazy("tree"),
    }
    values = dir_context.engine_values(builtins, lambda: "text: {{ siblings }}")
    assert values == {"this_dir": {"name": "r"}, "siblings": ["siblings"]}
    assert scans == ["siblings"]


def test_a_table_whose_rows_failed_is_not_looked_up(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def raises(query: object, schema: object) -> dict[str, str]:
        raise UnplannedLinkSchemaError("not planned")

    def failed(name: str, variables: object) -> list[object]:
        raise RuntimeError("the query failed")

    monkeypatch.setattr(automatic_link, "fk_column_links", raises)
    results = SimpleNamespace(execute_query=failed, link_schema=object())
    links, failed_tables = engine_cell.fk_table_links(
        _board("rows:\n  - t"), results, {}
    )
    assert (links, failed_tables) == ({}, {})
