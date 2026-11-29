"""`CompiledBoard.document_json` reaches Python through one TypedDict reader."""

import json
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile.document import (
    DOCUMENT_VERSION,
    Document,
    parse_document,
)
from dbt_charts.core.compile.engine import engine_compile

BOARD = """\
title: Sales
queries:
  q:
    source: wh
    sql: select a, b from orders
charts:
  bars:
    type: bar
    query: q
    x: a
    y: b
rows:
  - bars
"""


def document(tmp_path: Path) -> Document:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n", encoding="utf-8"
    )
    (tmp_path / "a.yml").write_text(BOARD, encoding="utf-8")
    board = engine_compile(FilesystemProject(tmp_path).path("a.yml"))
    return parse_document(board.document_json())


def test_the_document_carries_the_boards_queries_charts_and_layout(
    tmp_path: Path,
) -> None:
    got = document(tmp_path)
    assert got["version"] == DOCUMENT_VERSION
    assert got["title"] == "Sales"
    assert [(q["name"], q["origin"]) for q in got["queries"]] == [("q", "board")]
    assert [(c["id"], c["type"], c["query"]) for c in got["charts"]] == [
        ("bars", "bar", "q")
    ]
    assert got["layout"] == {
        "primitive": "rows",
        "items": [{"kind": "chart", "id": "bars"}],
    }


def test_a_reader_refuses_a_version_it_does_not_know() -> None:
    with pytest.raises(ValueError, match="version 2"):
        parse_document(json.dumps({"version": 2}))
