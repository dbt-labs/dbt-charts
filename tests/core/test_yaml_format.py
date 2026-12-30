"""Tests for the YAML render format: the engine's board document laid out as board YAML."""

import json
from unittest.mock import MagicMock

import yaml

from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.query_results import QueryResults
from dbt_charts.core.render.yaml_format import board_yaml

from .._results import rows_schema
from .._run import Run
from .._scripted_env import ScriptedBackend, scripted_env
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


def test_a_nested_board_with_nothing_in_it_is_left_out() -> None:
    """A board holding only prose, or one `visible:` hid, is empty in the document,
    and the compiler refuses an empty board."""
    hidden = {"type": "board", "board": {"id": "n", "items": []}}
    item = _chart_item("rev", "q", [{"m": "a", "v": 1}])
    parsed = yaml.safe_load(board_yaml(_document([hidden, item])))

    assert parsed["rows"] == ["rev"]


def test_a_row_cap_is_declared_in_a_comment_header() -> None:
    item = _chart_item(
        "rev",
        "q",
        [{"m": "a", "v": 1}],
        rows_truncated={"head": 1, "tail": 0, "total": 9},
    )
    text = board_yaml(_document([item]))

    assert text.startswith("# rows truncated: query q shows first 1 of 9 rows\n")


def test_a_layer_s_own_query_is_declared_beside_the_chart_s() -> None:
    item = _chart_item(
        "rev",
        "q",
        [{"m": "a", "v": 1}],
        layer_data={
            "targets": {
                "rows": [{"m": "a", "t": 2}],
                "rows_truncated": {"head": 1, "tail": 0, "total": 9},
            }
        },
    )
    item["chart"]["layers"] = [{"type": "line", "query": "targets", "y": "t"}]
    text = board_yaml(_document([item]))

    assert text.startswith("# rows truncated: query targets shows first 1 of 9 rows\n")
    parsed = yaml.safe_load(text)
    assert parsed["queries"] == {
        "q": {"type": "values", "rows": [{"m": "a", "v": 1}]},
        "targets": {"type": "values", "rows": [{"m": "a", "t": 2}]},
    }
    assert parsed["charts"]["rev"]["layers"] == item["chart"]["layers"]


def test_a_query_a_nested_layer_and_a_variable_read_is_declared_once_and_whole() -> (
    None
):
    item = _chart_item("rev", "q", [{"m": "a", "v": 1}])
    item["chart"]["layers"] = [{"type": "line", "query": "targets", "y": "t"}]
    truncated = {"head": 1, "tail": 0, "total": 2}
    item["layer_data"] = {
        "targets": {"rows": [{"m": "a", "t": 2}], "rows_truncated": truncated}
    }
    nested = {"type": "board", "board": {"id": "n", "title": None, "items": [item]}}
    every = [{"m": "a", "t": 2}, {"m": "b", "t": 3}]
    pick = {
        "input": "select",
        "options": {"query": "targets", "column": "m"},
        "options_rows": every,
        "value": "a",
    }
    text = board_yaml(_document([nested], variables={"pick": pick}))

    assert "rows truncated" not in text
    parsed = yaml.safe_load(text)
    assert parsed["queries"] == {"targets": {"type": "values", "rows": every}}
    assert list(parsed["rows"][0]["queries"]) == ["q"]


def test_a_chart_with_a_layer_query_renders_the_same_rows_from_its_yaml() -> None:
    board = """
queries:
  q:
    columns: [m, v]
    values: [[a, 1]]
  targets:
    columns: [m, t]
    values: [[a, 2]]
charts:
  rev:
    type: bar
    query: q
    x: m
    y: v
    layers:
      - type: line
        query: targets
        y: t
  goal:
    type: line
    query: targets
    x: m
    y: t
rows:
  - rows: [goal]
  - rev
  - rows: [goal]
"""
    env = scripted_env(ScriptedBackend([]))

    def item(text: str) -> dict:
        return json.loads(Run(text, env=env).render(format="json").output)["items"][1]

    again = item(Run(board, env=env).render(format="yaml").output)

    assert again == item(board)
    assert again["layer_data"] == {"targets": {"rows": [{"m": "a", "t": 2}]}}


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


def test_a_query_two_boards_read_is_declared_once() -> None:
    rows = [{"m": "a", "v": 1}]
    boards = [
        {
            "type": "board",
            "board": {
                "id": chart_id,
                "items": [
                    _chart_item(
                        chart_id,
                        "q",
                        rows,
                        rows_truncated={"head": 1, "tail": 0, "total": 9},
                    )
                ],
            },
        }
        for chart_id in ("first", "second")
    ]
    text = board_yaml(_document(boards))
    first, second = yaml.safe_load(text)["rows"]

    assert list(first["queries"]) == ["q"]
    assert "queries" not in second
    assert text.count("# rows truncated") == 1


def _make_executor(data: list[dict]) -> MagicMock:
    executor = MagicMock(spec=QueryResults)
    executor.render_with_range_filters.return_value = None
    executor.execute_query_result.return_value = ResultRows(data, rows_schema(data))
    executor.cache_hit_ats = []
    executor.rendered_at = PINNED_RENDER_TIME
    return executor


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
