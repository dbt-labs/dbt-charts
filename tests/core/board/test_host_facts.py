"""`CompiledBoard.host_facts_json` reaches Python through one TypedDict reader."""

import json
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.engine.compile import engine_compile
from dbt_charts.core.engine.host_facts import (
    HOST_FACTS_VERSION,
    HostFacts,
    parse_host_facts,
)
from dbt_charts.core.link_targets import check_link_targets

BOARD = """\
queries:
  q:
    source: wh
    sql: select a, b from {{ ref('orders') }}
    ignore:
      - WARN-FANOUT-RISK
charts:
  bars:
    type: bar
    query: q
    x: a
    y: b
    link: /boards/x
    warnings_ignore:
      - WARN-DOUBLE-HEADER
  bare:
    type: pie
    query: q
rows:
  - bars
  - bare
"""


def facts(tmp_path: Path) -> HostFacts:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n", encoding="utf-8"
    )
    (tmp_path / "a.yml").write_text(BOARD, encoding="utf-8")
    board = engine_compile(FilesystemProject(tmp_path).path("a.yml"))
    return parse_host_facts(board.host_facts_json())


def test_the_facts_carry_each_query_chart_link_and_suppression(
    tmp_path: Path,
) -> None:
    got = facts(tmp_path)
    assert got["version"] == HOST_FACTS_VERSION
    assert got["queries"]["q"] == {
        "label": "q",
        "name": "q",
        "authored": True,
        "type": "sql",
        "source": "wh",
        "sql": "select a, b from {{ ref('orders') }}",
        "setup_sql": None,
        "dialect": None,
        "formats": {},
    }
    assert got["links_auto"] is False
    assert got["column_refs"] == {"bars": [["q", "x", "a"], ["q", "y", "b"]]}
    assert got["unbound_charts"] == [
        {"chart": "bare", "type": "pie", "query": "q", "side_columns": {}}
    ]
    assert got["links"] == [["charts.bars.link", "/boards/x", False]]
    assert got["warnings_ignore"] == {"bars": ["WARN-DOUBLE-HEADER"]}


def test_the_facts_carry_what_the_render_shell_reads_of_the_board(
    tmp_path: Path,
) -> None:
    got = facts(tmp_path)
    assert got["regional"]["language"] == "en"
    assert got["regional"]["zone"] == "UTC"
    assert got["regional"]["week_start"] == 0
    assert json.loads(got["regional"]["format_locale"])["decimal"] == "."
    assert json.loads(got["regional"]["time_locale"])["days"][0] == "Sunday"
    assert got["variables"] == []
    assert list(got["charts"]) == ["bars", "bare"]
    assert got["charts"]["bars"] == {
        "type": "bar",
        "query": "q",
        "link": "/boards/x",
        "base_dir": "",
        "source_path": "charts.bars",
        "foreign_layers": False,
        "positional_channels": {"2": ["x", "y"], "3": ["x", "color", "y"]},
    }
    assert got["charts"]["bare"]["positional_channels"] == {}
    assert got["charts"]["bare"]["link"] is None
    assert [
        (
            board["base_dir"],
            board["title"],
            board["text"],
            board["details_variable"],
            board["hidden"],
        )
        for board in got["boards"]
    ] == [("", "", "", None, False)]


def test_a_reader_refuses_a_version_it_does_not_know() -> None:
    with pytest.raises(ValueError, match="version 1"):
        parse_host_facts('{"version": 1}')


NESTED = """\
source: wh
queries:
  q:
    sql: select 1 as a
charts:
  c:
    type: bar
    query: q
    x: a
rows:
  - style:
      footer:
        link: /nowhere
    rows:
      - c
  - style:
      footer:
        link: /user-360
    rows:
      - c
"""


def test_a_nested_boards_style_links_warn_for_the_missing_target_only(
    tmp_path: Path,
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n",
        encoding="utf-8",
    )
    (tmp_path / "charts").mkdir(exist_ok=True)
    (tmp_path / "charts" / "user-360.yml").write_text("rows: []\n", encoding="utf-8")
    (tmp_path / "charts" / "a.yml").write_text(NESTED, encoding="utf-8")
    project = FilesystemProject(tmp_path)
    from_engine = parse_host_facts(
        engine_compile(project.path("charts/a.yml")).host_facts_json()
    )["links"]
    got = [
        d.model_dump() for d in check_link_targets(from_engine, project, "charts/a.yml")
    ]
    assert [d["field"] for d in got] == ["style.footer.link"]


def test_a_schema_query_carries_the_relation_it_inspects(tmp_path: Path) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n", encoding="utf-8"
    )
    (tmp_path / "a.yml").write_text(
        "queries:\n  cols:\n    type: schema\n    source: wh\n"
        "    schema: analytics\n    table: events\n"
        "charts:\n  t:\n    type: table\n    query: cols\nrows:\n  - t\n",
        encoding="utf-8",
    )
    board = engine_compile(FilesystemProject(tmp_path).path("a.yml"))
    query = parse_host_facts(board.host_facts_json())["queries"]["cols"]
    assert query["type"] == "schema"
    assert (query["schema"], query["table"]) == ("analytics", "events")
