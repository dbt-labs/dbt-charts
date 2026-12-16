"""The terminal render format: the engine's text document, drawn with Plotext and Rich."""

import json
import logging
from typing import Any

import pytest

from dbt_charts import _engine
from dbt_charts.core.diagnostics.ansi import strip_ansi
from dbt_charts.core.render.terminal import board_terminal
from dbt_charts.core.render.terminal_charts import render_chart_terminal
from dbt_charts.core.text.board_text import NULL_DISPLAY

from ._svg_render import render_board_to_terminal

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document


def _chart(
    chart_type: str,
    data: list[Json] | None = None,
    *,
    title: str | None = None,
    channels: Json | None = None,
    authored: Json | None = None,
    kpi: str | None = None,
) -> Json:
    """A chart item as the engine's text document carries it."""
    words: Json = {"chart_type": chart_type}
    if title is not None:
        words["title"] = title
    if channels is not None:
        words["channels"] = channels
    if kpi is not None:
        words["kpi"] = {"value": kpi}
    item: Json = {
        "type": "chart",
        "id": "c",
        "chart": {"type": chart_type, **(authored or {})},
        "text": words,
    }
    if data is not None:
        item["data"] = data
    return item


_EN_US = _engine.number_locale("en-US")


def _chart_terminal(
    item: Json, width: int | None = None, height: int | None = None
) -> str:
    return render_chart_terminal(item, _EN_US, width, height)


_ROWS = [{"region": "east", "revenue": 3}, {"region": "west", "revenue": 5}]
_BARS = {"x": "region", "y": "revenue"}


def test_a_kpi_prints_the_headline_the_engine_drew() -> None:
    output = _chart_terminal(_chart("kpi", title="Revenue", kpi="$1.2M"))

    assert "Revenue" in output
    assert "$1.2M" in output


def test_a_kpi_with_no_title_prints_only_its_headline() -> None:
    output = _chart_terminal(_chart("kpi", kpi="—"))

    assert "—" in output
    assert ":" not in output


def test_a_table_lists_its_rows_under_its_title() -> None:
    output = _chart_terminal(_chart("table", _ROWS, title="Sales"), width=80)

    assert output.startswith("Sales\n")
    assert "Region" in output and "east" in output


def test_a_table_with_no_rows_says_so() -> None:
    assert _chart_terminal(_chart("table", [])) == "Table\n[No results]"


def test_table_cells_print_in_the_boards_number_locale() -> None:
    item = _chart("table", [{"a": 1234.5, "b": 1234567}])

    assert "1,234.50" in _chart_terminal(item, width=80)
    german = render_chart_terminal(item, _engine.number_locale("de-DE"), 80)
    assert "1.234,50" in german and "1.234.567" in german


def test_a_null_cell_prints_the_null_display() -> None:
    output = _chart_terminal(_chart("table", [{"a": None}]), width=80)

    assert NULL_DISPLAY in output


@pytest.mark.parametrize(
    "family", ["geoshape", "point_map", "heatmap", "pie", "callout", "custom"]
)
def test_a_family_plotext_cannot_draw_is_listed_as_a_table(family: str) -> None:
    output = _chart_terminal(_chart(family, _ROWS, title="T", authored=_BARS), width=80)

    assert "east" in output and "Revenue" in output


def test_a_bar_chart_draws_the_channels_the_engine_bound() -> None:
    output = _chart_terminal(
        _chart("bar", _ROWS, title="Bars", channels=_BARS), width=80, height=20
    )

    assert "Bars" in output
    assert "█" in output


def test_a_chart_the_engine_does_not_bind_reads_its_authored_channels() -> None:
    output = _chart_terminal(
        _chart("spark_bar", _ROWS, authored={"x": "revenue", "y": "region"}),
        width=80,
        height=20,
    )

    assert "█" in output


def test_a_bar_chart_with_no_numeric_values_says_so() -> None:
    rows = [{"region": "east", "revenue": "n/a"}]
    output = _chart_terminal(_chart("bar", rows, title="Bars", channels=_BARS))

    assert output == "Bars\n[No numeric values to plot]"


def test_a_chart_with_no_rows_says_no_results() -> None:
    assert (
        _chart_terminal(_chart("line", [], title="L", channels=_BARS))
        == "L\n[No results]"
    )


def test_a_chart_that_names_no_channel_has_no_values_to_plot() -> None:
    output = _chart_terminal(_chart("line", _ROWS, title="L", channels={}))

    assert output == "L\n[No numeric values to plot]"


def test_a_line_chart_draws_a_line_per_color() -> None:
    rows = [
        {"region": "a", "revenue": 1, "kind": "x"},
        {"region": "b", "revenue": 3, "kind": "x"},
        {"region": "a", "revenue": 2, "kind": "y"},
        {"region": "b", "revenue": 4, "kind": "y"},
    ]
    output = _chart_terminal(
        _chart("line", rows, channels={**_BARS, "color": "kind"}),
        width=80,
        height=20,
    )

    assert "x" in output and "y" in output


def test_a_literal_color_groups_nothing() -> None:
    output = _chart_terminal(
        _chart("line", _ROWS, channels={**_BARS, "color": {"value": "red"}}),
        width=80,
        height=20,
    )

    assert "┌" in output


def test_a_gradient_color_is_refused_by_name() -> None:
    gradient = {"column": "revenue", "scale": {"palette": ["red", "blue"]}}

    with pytest.raises(ValueError, match="gradient"):
        _chart_terminal(_chart("bar", _ROWS, channels={**_BARS, "color": gradient}))


def test_a_histogram_draws_the_bars_of_its_x_column() -> None:
    rows = [{"v": float(n)} for n in range(10)]
    output = _chart_terminal(
        _chart("histogram", rows, channels={"x": "v"}), width=80, height=20
    )

    assert "█" in output


def test_a_scatter_with_a_text_x_falls_back_to_bars() -> None:
    output = _chart_terminal(
        _chart("scatter", _ROWS, channels=_BARS), width=80, height=20
    )

    assert "█" in output


def test_a_second_y_series_is_dropped_with_a_warning(
    caplog: pytest.LogCaptureFixture,
) -> None:
    rows = [{"region": "east", "a": 1, "b": 2}]
    with caplog.at_level(logging.WARNING):
        _chart_terminal(_chart("bar", rows, channels={"x": "region", "y": ["a", "b"]}))

    assert "only supports one y series" in caplog.text


def _board(items: list[Json], kind: str = "rows", **layout: Any) -> Json:
    return {
        "id": "b",
        "title": None,
        "layout": {"kind": kind, **layout},
        "items": items,
    }


def _nested(board: Json, **extra: Any) -> Json:
    return {"type": "board", "board": board, **extra}


def _kpi(name: str) -> Json:
    return {**_chart("kpi", title=name, kpi="1"), "id": name}


def _kpi_lines(output: str) -> list[str]:
    """The KPI lines of `output`, without their ANSI styling and padding."""
    return [
        line.strip()
        for line in strip_ansi(output).splitlines()
        if line.strip()[:1] in "abc" and ": 1" in line
    ]


def _render(board: Json, width: int = 84, height: int = 40) -> str:
    return board_terminal(json.dumps(board), _EN_US, width, height)


def test_the_board_title_is_ruled_off_above_the_items() -> None:
    lines = _render({**_board([_kpi("a")]), "title": "Sales"}).splitlines()

    assert lines[:3] == ["=" * 80, " Sales", "=" * 80]
    assert "a: 1" in strip_ansi(lines[4])


def test_rows_stack_their_items() -> None:
    assert _kpi_lines(_render(_board([_kpi("a"), _kpi("b")]))) == ["a: 1", "b: 1"]


def test_cols_put_items_side_by_side_only_when_each_has_room() -> None:
    board = _board([_kpi("a"), _kpi("b")], "cols")

    assert len(_kpi_lines(_render(board, 160))) == 1
    assert len(_kpi_lines(_render(board, 60))) == 2


def test_cols_stack_when_one_item_is_a_table() -> None:
    board = _board([_chart("table", _ROWS), _kpi("b")], "cols")

    assert not [
        line
        for line in _render(board, 160).splitlines()
        if "east" in line and "b: 1" in line
    ]


def test_a_grid_wraps_after_its_column_count() -> None:
    board = _board([_kpi("a"), _kpi("b"), _kpi("c")], "grid", columns=2)

    assert len(_kpi_lines(_render(board, 160))) == 2


def test_tabs_print_every_tab_under_its_label_and_skip_a_hidden_one() -> None:
    tabs = _board(
        [
            _nested(_board([_kpi("a")]), tab="First"),
            _nested(_board([_kpi("b")]), tab="Second"),
            _nested(_board([_kpi("c")]), tab="Gone"),
        ],
        "tabs",
        hidden=[2],
    )

    output = _render(tabs)
    assert "┌─ First " in output and "┌─ Second " in output
    assert "Gone" not in output


def test_a_nested_board_prints_its_title_over_its_items() -> None:
    inner = {**_board([_kpi("a")]), "title": "Inner"}

    assert "─ Inner ─" in _render(_board([_nested(inner)]))


def test_an_item_the_layout_hides_prints_nothing() -> None:
    board = _board([_kpi("a"), _kpi("b")], hidden=[0])

    assert _kpi_lines(_render(board)) == ["b: 1"]


def test_a_failed_chart_prints_its_error_in_place() -> None:
    failed = {"type": "chart", "id": "bad", "error": {"message": "boom" * 100}}

    (line,) = _render(_board([failed])).splitlines()[:1]
    assert line.startswith("[Error rendering bad: boomboom")
    assert len(line) < 230


def test_a_chart_that_cannot_be_drawn_prints_its_error_in_place() -> None:
    gradient = {"column": "revenue", "scale": {"palette": ["red", "blue"]}}
    chart = _chart("bar", _ROWS, channels={**_BARS, "color": gradient})

    assert "[Error rendering c: Terminal renderer does not support" in _render(
        _board([chart])
    )


_BOARD = """
title: Report for {{ region }}
variables:
  region:
    input: select
    options:
      static: [east, west]
    default: west
queries:
  q:
    type: values
    columns: [name, total]
    values:
      - [a, 1]
      - [b, 5]
  states:
    type: values
    columns: [id, total]
    values:
      - [6, 1]
      - [48, 5]
charts:
  hidden_kpi: {query: q, type: kpi, value: total, label: Hidden, visible: false}
  shown: {query: q, type: bar, x: name, y: total, title: "Totals {{ region }}"}
  map: {query: states, type: geoshape, geo: us-states, lookup: id, value: total, title: "Map {{ region }}"}
rows:
  - hidden_kpi
  - shown
  - map
"""


def test_a_board_prints_filled_titles_and_leaves_out_what_visible_hides() -> None:
    output = render_board_to_terminal(_BOARD)

    assert " Report for west" in output
    assert "Totals west" in output
    assert "Hidden" not in output


def test_a_map_prints_its_filled_title() -> None:
    assert "Map west\n" in render_board_to_terminal(_BOARD)
