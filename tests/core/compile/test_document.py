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
from dbt_charts.core.render.nav import nav_content_left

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
    assert got["theme"] is None
    assert [(q["name"], q["origin"]) for q in got["queries"]] == [("q", "board")]
    assert [(c["id"], c["type"], c["query"]) for c in got["charts"]] == [
        ("bars", "bar", "q")
    ]
    assert got["layout"] == {
        "primitive": "rows",
        "items": [{"kind": "chart", "id": "bars"}],
        "tabs": None,
    }


def test_the_document_carries_what_the_empty_filter_and_preset_menus_read(
    tmp_path: Path,
) -> None:
    (tmp_path / "a.yml").write_text(
        "style:\n  variables:\n    presets: [last_7_days]\n"
        "variables:\n"
        "  region:\n    input: select\n    label: Sales region\n"
        "    options:\n      static: [West, East]\n"
        "  period:\n    input: daterange\n    presets: [last_30_days, last_90_days]\n"
        + BOARD.replace(
            "select a, b from orders",
            "select a, b from orders where r = '{{ region }}'",
        ),
        encoding="utf-8",
    )
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n", encoding="utf-8"
    )
    got = parse_document(
        engine_compile(FilesystemProject(tmp_path).path("a.yml")).document_json()
    )
    variables = {v["name"]: v for v in got["variables"]}
    assert variables["region"]["label"] == "Sales region"
    assert variables["region"]["presets"] is None
    assert variables["period"]["label"] is None
    assert variables["period"]["presets"] == ["last_30_days", "last_90_days"]
    assert got["variable_presets"] == ["last_7_days"]
    assert [(c["id"], c["variable_dependencies"]) for c in got["charts"]] == [
        ("bars", ["region"])
    ]


def test_the_document_carries_the_frame_the_board_resolves(tmp_path: Path) -> None:
    (tmp_path / "a.yml").write_text(
        "style:\n  frame:\n    margin: 10\n    card_padding: 4\n" + BOARD,
        encoding="utf-8",
    )
    board = engine_compile(FilesystemProject(tmp_path).path("a.yml"))
    got = parse_document(board.document_json())
    assert got["frame"] == {"margin": 10.0, "card_padding": 4.0}
    assert nav_content_left(got) == "14"
    assert nav_content_left(None) == ""


def test_a_reader_refuses_a_version_it_does_not_know() -> None:
    with pytest.raises(ValueError, match="version 3"):
        parse_document(json.dumps({"version": 3}))


def test_the_document_names_the_theme_the_board_sets(tmp_path: Path) -> None:
    (tmp_path / "a.yml").write_text("theme: paper\n" + BOARD, encoding="utf-8")
    board = engine_compile(FilesystemProject(tmp_path).path("a.yml"))
    assert parse_document(board.document_json())["theme"] == "paper"
