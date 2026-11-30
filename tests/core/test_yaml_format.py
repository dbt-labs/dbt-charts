"""Tests for the YAML render format: the engine's board document laid out as board YAML."""

import json
from types import SimpleNamespace
from unittest.mock import MagicMock

import pytest
import yaml

from dbt_charts.core.compile.models.primitives import BoardLinks
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.query_results import QueryResults
from dbt_charts.core.render.yaml_format import board_yaml

from .._lookup import render_via
from .._results import rows_result, rows_schema
from ._svg_render import PINNED_RENDER_TIME


def _document(items: list[dict], **board: object) -> str:
    return json.dumps({"version": 1, "id": "b", "title": "T", "items": items, **board})


def _chart_item(chart_id: str, query: str, rows: list[dict], **item: object) -> dict:
    return {
        "type": "chart",
        "id": chart_id,
        "chart": {"type": "bar", "query": query, "x": "m", "y": "v"},
        "data": rows,
        **item,
    }


def test_queries_become_inline_values_and_the_layout_is_rows() -> None:
    rows = [{"m": "Jan", "v": 1}]
    parsed = yaml.safe_load(board_yaml(_document([_chart_item("rev", "q", rows)])))

    assert parsed["title"] == "T"
    assert parsed["queries"] == {"q": {"type": "values", "rows": rows}}
    assert parsed["charts"]["rev"] == {"type": "bar", "query": "q", "x": "m", "y": "v"}
    assert parsed["rows"] == ["rev"]


def test_a_failed_chart_is_a_callout_that_names_its_error() -> None:
    item = {
        "type": "chart",
        "id": "rev",
        "error": {"code": "ERR-X", "message": "boom", "fields": {}},
    }
    parsed = yaml.safe_load(board_yaml(_document([item])))

    assert parsed["charts"]["rev"]["type"] == "callout"
    assert parsed["charts"]["rev"]["message"] == "ERR-X: boom"
    assert "query" not in parsed["charts"]["rev"]
    assert "queries" not in parsed


def test_a_nested_board_is_inlined_in_the_layout() -> None:
    nested = {
        "type": "board",
        "board": {
            "id": "n",
            "title": "Inner",
            "items": [_chart_item("c", "q", [{"m": "a", "v": 1}])],
        },
    }
    parsed = yaml.safe_load(board_yaml(_document([nested])))

    assert parsed["rows"] == [
        {
            "title": "Inner",
            "queries": {"q": {"type": "values", "rows": [{"m": "a", "v": 1}]}},
            "charts": {"c": {"type": "bar", "query": "q", "x": "m", "y": "v"}},
            "rows": ["c"],
        }
    ]


def test_a_row_cap_is_declared_in_a_comment_header() -> None:
    item = _chart_item(
        "rev",
        "q",
        [{"m": "a", "v": 1}],
        rows_truncated={"head": 1, "tail": 0, "total": 9},
    )
    text = board_yaml(_document([item]))

    assert text.startswith("# rows truncated: query q shows first 1 of 9 rows\n")


def test_variables_keep_their_definition_and_drop_the_value_the_run_used() -> None:
    variables = {
        "region": {
            "input": "select",
            "default": "east",
            "options": {"static": ["east", "west"]},
            "value": "west",
        }
    }
    parsed = yaml.safe_load(board_yaml(_document([], variables=variables)))

    assert parsed["variables"] == {
        "region": {"default": "east", "options": {"static": ["east", "west"]}}
    }


def test_a_variable_whose_options_come_from_a_query_declares_that_query_with_its_rows() -> (
    None
):
    rows = [{"region": "east"}, {"region": "west"}]
    variables = {
        "region": {
            "input": "select",
            "options": {"query": "queries.regions", "column": "region"},
            "options_rows": rows,
            "value": "east",
        }
    }
    parsed = yaml.safe_load(board_yaml(_document([], variables=variables)))

    assert parsed["queries"] == {"regions": {"type": "values", "rows": rows}}
    assert parsed["variables"]["region"]["options"] == {
        "query": "queries.regions",
        "column": "region",
    }


def test_a_chart_placed_in_two_boards_is_declared_once_and_named_after() -> None:
    item = _chart_item("rev", "q", [{"m": "a", "v": 1}])
    nested = {"type": "board", "board": {"id": "n", "title": "Inner", "items": [item]}}
    parsed = yaml.safe_load(board_yaml(_document([item, nested])))

    assert list(parsed["charts"]) == ["rev"]
    assert parsed["rows"] == ["rev", {"title": "Inner", "rows": ["rev"]}]


def _make_executor(data: list[dict]) -> MagicMock:
    executor = MagicMock(spec=QueryResults, board=SimpleNamespace(links=BoardLinks()))
    executor.render_with_range_filters.return_value = None
    executor.execute_query_result.return_value = ResultRows(data, rows_schema(data))
    executor.cache_hit_ats = []
    executor.rendered_at = PINNED_RENDER_TIME
    return executor


@pytest.mark.parametrize(
    "source_yaml",
    [
        pytest.param(
            """
source: test
charts:
  combo:
    query: {sql: "SELECT 1 AS m, 2 AS v"}
    type: bar
    x: m
    y: v
    layers:
      - type: line
        x: m
        y: v
rows: [combo]
""",
            id="layered-cartesian",
        ),
        pytest.param(
            """
source: test
charts:
  note:
    type: callout
    message: hello
rows: [note]
""",
            id="callout",
        ),
        pytest.param(
            """
source: test
charts:
  card:
    query: {sql: "SELECT 1 AS v"}
    type: kpi
    value: v
    style:
      variant: inline
rows: [card]
""",
            id="kpi-variant",
        ),
        pytest.param(
            """
source: test
charts:
  grid:
    query: {sql: "SELECT 1 AS m, 'a' AS lbl, 2 AS v"}
    type: table
    rows: [m]
    columns: [lbl]
    values: [v]
rows: [grid]
""",
            id="pivot-table",
        ),
        pytest.param(
            """
source: test
charts:
  rev:
    query: {sql: "SELECT 1 AS m, 2 AS v"}
    type: bar
    x: m
    y: v
    support_table:
      - source: v
        format: ",.0f"
      - source: v
        aggregate: sum
        format:
          spec: ",.0f"
          prefix: "EUR "
rows: [rev]
""",
            id="support-table-formats",
        ),
        pytest.param(
            """
source: test
charts:
  card:
    query: {sql: "SELECT 1 AS v, 2 AS s"}
    type: kpi
    value: v
    support:
      value: s
      format:
        prefix: "EUR "
rows: [card]
""",
            id="kpi-formats",
        ),
    ],
)
def test_round_trip_compiles_across_families(source_yaml):
    """Every projected field must survive re-compile, on every family.

    The plain-bar case above cannot catch a field that only exists on
    another family — `layers` shipped resolved mark styles for exactly that
    reason. These compile real YAML first so the resolved models are the
    real ones, not hand-built fixtures.
    """
    from dbt_charts.core.compile import compile

    compiled = compile(source_yaml)
    assert compiled.board is not None, [e.message for e in compiled.errors]

    executor = _make_executor([{"m": 1, "v": 2}])
    executor.execute_query_result.return_value = rows_result([{"m": 1, "v": 2}])
    result = render_via(executor, compiled.board, format="yaml").output

    recompiled = compile(result)
    assert not recompiled.errors, (
        f"Round-trip compile failed: {[e.message for e in recompiled.errors]}"
    )


def test_a_board_with_a_variable_round_trips_without_a_warning(tmp_path):
    from pathlib import Path

    from dbt_charts.agent_api.validate import validate_paths
    from dbt_charts.cli.filesystem_project import FilesystemProject

    variables = {
        "region": {
            "input": "select",
            "default": "east",
            "options": {"static": ["east", "west"]},
            "value": "east",
        },
        "on": {"input": "checkbox", "default": True, "value": True},
    }
    text = board_yaml(
        _document([_chart_item("c", "q", [{"a": 1}])], variables=variables)
    )
    (tmp_path / "dbt_charts.yml").write_text("# project\n")
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "out.yml").write_text(text)

    (result,) = validate_paths(
        [Path("charts/out.yml")], project=FilesystemProject(tmp_path)
    )

    assert result.errors == [], [e.message for e in result.errors]
    assert [w.code for w in result.warnings] == []
