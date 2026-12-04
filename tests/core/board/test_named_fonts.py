"""style.fonts registry and the name / extends forms on every font slot."""

from __future__ import annotations

import json
from typing import Any


def test_a_ramp_font_on_one_chart_s_title_still_renders() -> None:
    from .._svg_render import render_board_svg_result

    board = (
        "charts:\n  c1:\n    type: bar\n    title: Hi\n"
        "    query:\n      columns: [a, b]\n      values: [[1, 2]]\n"
        "    x: a\n    y: b\n"
        "    style:\n      title:\n        font: heading\nrows: [c1]\n"
    )
    assert render_board_svg_result(board).chart_errors == []


_CHART_BOARD = """
style:
  fonts:
    mine:
      size: 23
      family: Zork
      color: "#ff0000"
queries:
  q1:
    type: values
    rows:
      - {{month: Jan, revenue: 100}}
      - {{month: Feb, revenue: 150}}
charts:
  c1:
    query: q1
    type: bar
    x: month
    y: revenue
    style:
      axis:
        labels:
          font: {font}
rows:
  - c1
"""


def test_chart_local_font_name_reaches_the_rendered_chart() -> None:
    from .._svg_render import render_board_to_svg

    svg = render_board_to_svg(_CHART_BOARD.format(font="mine"))
    assert "Zork" in svg
    assert "#ff0000" in svg


def test_chart_local_unknown_font_name_fails_the_chart() -> None:
    from .._svg_render import render_board_svg_result

    [error] = render_board_svg_result(_CHART_BOARD.format(font="nope")).chart_errors
    assert "Unknown font 'nope' at charts.c1.style.axis.labels.font" in error.message


_TITLED_BOARD = """
queries:
  q1:
    type: values
    rows:
      - {{month: Jan, revenue: 100}}
charts:
  c1:
    query: q1
    type: bar
    title: Revenue
    x: month
    y: revenue
    style:
      title:
        font:
          extends: {font}
rows:
  - c1
"""


def test_a_charts_own_title_font_extending_a_named_font_renders() -> None:
    from .._svg_render import render_board_svg_result

    result = render_board_svg_result(_TITLED_BOARD.format(font="secondary"))
    assert result.board_error is None
    assert not result.chart_errors


def test_a_charts_own_title_font_naming_an_unknown_font_fails_that_chart() -> None:
    from .._svg_render import render_board_svg_result

    result = render_board_svg_result(_TITLED_BOARD.format(font="nope"))
    assert result.board_error is None
    [error] = result.chart_errors
    assert error.code == "ERR-FONT-UNKNOWN"
    assert "Unknown font 'nope' at charts.c1.style.title.font" in error.message


def _shipped_schema() -> dict[str, Any]:
    from dbt_charts.core.board_grammar import board_json_schema

    return board_json_schema()


def _definition(schema: dict[str, Any], name: str) -> dict[str, Any]:
    return schema["$defs"][name]


def test_shipped_schema_font_slot_accepts_a_name() -> None:
    schema = _shipped_schema()
    arms = _definition(schema, "ChartTitleStyle")["properties"]["font"]["anyOf"]
    assert {"type": "string"} in arms


def test_shipped_schema_registry_entries_take_extends_and_a_name() -> None:
    schema = _shipped_schema()
    assert "extends" in _definition(schema, "NamedFont")["properties"]
    registry = _definition(schema, "Style")["properties"]["fonts"]
    assert {"type": "string"} in registry["additionalProperties"]["anyOf"]


def test_font_alias_is_described_as_a_font_name() -> None:
    schema = _shipped_schema()
    extends = _definition(schema, "NamedFont")["properties"]["extends"]
    assert "style.fonts" in json.dumps(extends)


def test_shipped_schema_root_font_takes_no_name() -> None:
    schema = _shipped_schema()
    slot = _definition(schema, "Style")["properties"]["font"]
    assert {"type": "string"} not in slot.get("anyOf", [])
    assert "extends" not in _definition(schema, "RootFontStyle")["properties"]


def test_schema_rejects_auto_outside_a_chart_title_font() -> None:
    defs = _shipped_schema()["$defs"]
    lookahead = "^(?!auto$)"
    for name in ("FontStyle", "NamedFont"):
        assert defs[name]["properties"]["weight"]["pattern"] == lookahead, name
        assert defs[name]["properties"]["family"]["pattern"].startswith(lookahead), name
    title_font = defs["ChartTitleFontStyle"]["properties"]
    assert "pattern" not in title_font["weight"]
    assert not title_font["family"]["pattern"].startswith(lookahead)
