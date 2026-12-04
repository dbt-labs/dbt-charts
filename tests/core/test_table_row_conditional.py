"""``style.row.conditional``: a table rule keyed by any query column paints the row.

The key is the tested column (hidden ones included); the body paints every visible
cell of the matching row (``background``, ``font``) or named cells
(``columns.<col>``, which alone may take ``glyph``, ``glyph_color`` and ``tone``).
Evaluation is the column rules' (every match applies, the later wins per key,
``default`` only when nothing matched). A cell rule beats a row rule, and ``scale``
paints over a row rule on its own cell.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from dbt_charts._engine import CompileError

from .._run import planned
from ._engine_render import one_chart_board, render_chart_result, render_chart_svg

_ROWS = [
    {"name": "Acme", "status": "churned", "profit": -5},
    {"name": "Bolt", "status": "active", "profit": 7},
]


def _authored(
    conditional: dict[str, Any], style: dict[str, Any] | None = None, **kwargs: Any
) -> dict[str, Any]:
    return {
        "type": "table",
        "style": {**(style or {}), "row": {"conditional": conditional}},
        **kwargs,
    }


def _refusal(chart: dict[str, Any], data: list[dict[str, Any]] = _ROWS) -> str:
    """The text the engine refuses `chart` with, at compile or at render."""
    try:
        result = render_chart_result(chart, data, width=600)
    except CompileError as refusal:
        return str(refusal)
    errors = [*result.chart_errors, *filter(None, [result.board_error])]
    assert errors, "neither the compile nor the render raised anything"
    return " ".join(error.message for error in errors)


def _compile_refusal(chart: dict[str, Any]) -> str:
    with pytest.raises(CompileError) as raised:
        planned(one_chart_board(chart, _ROWS))
    return str(raised.value)


def _render(
    conditional: dict[str, Any],
    data: list[dict[str, Any]] = _ROWS,
    style: dict[str, Any] | None = None,
) -> str:
    style = style or {}
    row = {**style.get("row", {}), "conditional": conditional}
    chart = {"type": "table", "style": {**style, "row": row}}
    return render_chart_svg(chart, data, width=600)


def _fills(svg: str, color: str) -> int:
    return len(re.findall(rf'fill="{color}"', svg))


def test_a_row_rule_paints_every_visible_cell() -> None:
    svg = _render({"status": [{"eq": "churned", "background": "#abcdef"}]})
    assert _fills(svg, "#abcdef") == 3


def test_a_row_rule_paints_the_font_of_every_cell() -> None:
    svg = _render(
        {"status": [{"eq": "churned", "font": {"decoration": "line-through"}}]}
    )
    assert svg.count("line-through") == 3


def test_a_row_rule_on_a_hidden_flag_column_paints_the_row() -> None:
    data = [{"name": "Acme", "_flag": True}, {"name": "Bolt", "_flag": False}]
    svg = _render({"_flag": [{"eq": True, "background": "#abcdef"}]}, data)
    assert _fills(svg, "#abcdef") == 1


def test_a_row_rule_paints_a_named_cell_not_the_row() -> None:
    svg = _render(
        {
            "profit": [
                {"lt": 0, "columns": {"name": {"background": "#abcdef"}}},
            ]
        }
    )
    assert _fills(svg, "#abcdef") == 1


def test_a_cell_target_takes_glyph_and_tone() -> None:
    svg = _render(
        {
            "profit": [
                {"lt": 0, "columns": {"name": {"glyph": "▼", "tone": "negative"}}},
            ]
        }
    )
    assert svg.count("▼") == 1


def test_a_cell_rule_beats_a_row_rule_on_the_same_cell() -> None:
    svg = _render(
        {"status": [{"eq": "churned", "background": "#1a2b3c"}]},
        style={
            "columns": {"profit": {"conditional": [{"lt": 0, "background": "#2a3b4c"}]}}
        },
    )
    assert _fills(svg, "#1a2b3c") == 2
    assert _fills(svg, "#2a3b4c") == 1


def test_a_scale_paints_over_a_row_rule_on_its_own_cell() -> None:
    scale = {"background": {"palette": ["#fff7d6", "#92400e"]}}
    svg = _render(
        {"status": [{"eq": "churned", "background": "#1a2b3c"}]},
        style={"columns": {"profit": {"scale": scale}}},
    )
    assert _fills(svg, "#1a2b3c") == 2


def test_the_later_rule_wins_per_key_and_default_waits() -> None:
    svg = _render(
        {
            "profit": [
                {"lt": 10, "background": "#1a2b3c", "font": {"weight": "bold"}},
                {"lt": 0, "background": "#2a3b4c"},
                {"default": True, "background": "#3a4b5c"},
            ]
        }
    )
    assert _fills(svg, "#2a3b4c") == 3
    assert _fills(svg, "#1a2b3c") == 3
    assert _fills(svg, "#3a4b5c") == 0


def test_a_row_rule_applies_to_a_summary_row() -> None:
    data = [
        {"name": "Acme", "kind": "row", "profit": 1},
        {"name": "Total", "kind": "total", "profit": 1},
    ]
    svg = _render(
        {"profit": [{"eq": 1, "background": "#abcdef"}]},
        data,
        style={"row": {"role": "kind"}},
    )
    assert _fills(svg, "#abcdef") == 4


def test_unknown_tested_column_is_refused() -> None:
    chart = _authored({"nope": [{"eq": 1, "background": "#fff"}]})
    assert re.search(r"style\.row\.conditional.*'nope'.*Available", _refusal(chart))


def test_cell_target_that_is_not_a_query_column_is_refused() -> None:
    chart = _authored(
        {"status": [{"eq": "x", "columns": {"nope": {"background": "#fff"}}}]}
    )
    assert re.search(r"columns\.nope.*visible query column", _refusal(chart))


def test_cell_target_that_is_hidden_is_refused() -> None:
    chart = _authored(
        {"status": [{"eq": "x", "columns": {"profit": {"background": "#fff"}}}]},
        style={"columns": {"profit": {"visible": False}}},
    )
    assert re.search(r"columns\.profit.*visible query column", _refusal(chart))


def test_cell_target_that_is_underscore_hidden_is_refused() -> None:
    data = [{"name": "Acme", "_flag": 1}]
    chart = _authored(
        {"name": [{"eq": "x", "columns": {"_flag": {"background": "#fff"}}}]}
    )
    assert re.search(r"columns\._flag.*visible query column", _refusal(chart, data))


def _row_rule_board(cell: str, column: str = "") -> str:
    return f"""
queries:
  q:
    columns: [name, status]
    values:
      - [Acme, churned]
charts:
  t:
    type: table
    query: q
    style:
      columns:
        name: {{{column}}}
      row:
        conditional:
          status:
            - eq: churned
              columns:
                name: {{{cell}}}
rows:
  - t
"""


@pytest.mark.parametrize("ink", ["tone: positive", "glyph_color: '#ff00aa'"])
def test_a_glyph_ink_without_a_glyph_is_refused_at_compile(ink: str) -> None:
    with pytest.raises(CompileError) as raised:
        planned(_row_rule_board(ink))
    refusal = raised.value
    assert [d["code"] for d in refusal.diagnostics] == [
        "ERR-TABLE-GLYPH-INK-WITHOUT-GLYPH"
    ]
    message = str(refusal)
    assert "style.row.conditional.status" in message
    assert "style.columns.name" in message


@pytest.mark.parametrize(
    ("cell", "column"),
    [("tone: positive, glyph: '▼'", ""), ("tone: positive", "glyph: '●'")],
)
def test_a_glyph_ink_with_a_glyph_compiles(cell: str, column: str) -> None:
    planned(_row_rule_board(cell, column))


def test_a_glyph_color_paints_the_column_glyph() -> None:
    svg = _render(
        {
            "status": [
                {"eq": "churned", "columns": {"name": {"glyph_color": "#ff00aa"}}}
            ]
        },
        style={"columns": {"name": {"glyph": "●"}}},
    )
    assert _fills(svg, "#ff00aa") == 1


def test_a_tone_paints_the_column_glyph() -> None:
    plain = _render({}, style={"columns": {"name": {"glyph": "●"}}})
    toned = _render(
        {"status": [{"eq": "churned", "columns": {"name": {"tone": "negative"}}}]},
        style={"columns": {"name": {"glyph": "●"}}},
    )
    assert toned != plain


@pytest.mark.parametrize("key", ["glyph", "glyph_color", "tone"])
def test_a_row_level_glyph_key_is_unrepresentable(key: str) -> None:
    value = "negative" if key == "tone" else "#fff" if key == "glyph_color" else "▲"
    chart = _authored({"status": [{"eq": "x", key: value}]})
    assert re.search(rf"row\.conditional.*{key}", _compile_refusal(chart))


def test_two_tested_columns_patching_one_property_are_refused() -> None:
    chart = _authored(
        {
            "status": [{"eq": "churned", "background": "#1a2b3c"}],
            "profit": [{"lt": 0, "background": "#2a3b4c"}],
        }
    )
    assert re.search(r"'status' and 'profit'.*both patch", _refusal(chart))


def test_two_tested_columns_patching_different_targets_are_accepted() -> None:
    chart = _authored(
        {
            "status": [{"eq": "churned", "background": "#1a2b3c"}],
            "profit": [{"lt": 0, "columns": {"name": {"background": "#2a3b4c"}}}],
        }
    )
    render_chart_svg(chart, _ROWS, width=600)


def test_a_rule_with_no_style_is_refused() -> None:
    assert "at least one style" in _compile_refusal(
        _authored({"status": [{"eq": "x"}]})
    )


def test_pivot_tables_refuse_row_rules() -> None:
    data = [{"region": "N", "quarter": "Q1", "sales": 1}]
    chart = _authored(
        {"region": [{"eq": "N", "background": "#fff"}]},
        rows=["region"],
        columns=["quarter"],
        values=["sales"],
    )
    assert re.search(r"style\.row\.conditional.*pivot", _refusal(chart, data))


def test_transposed_tables_refuse_row_rules() -> None:
    chart = _authored(
        {"status": [{"eq": "x", "background": "#fff"}]}, style={"transpose": True}
    )
    assert re.search(r"style\.row\.conditional.*transpose", _refusal(chart))


def test_a_hidden_column_cell_rule_hints_at_row_rules() -> None:
    chart = {
        "type": "table",
        "style": {
            "columns": {
                "a": {
                    "visible": False,
                    "conditional": [{"eq": 1, "background": "#fff"}],
                }
            }
        },
    }
    assert re.search(r"style\.row\.conditional", _compile_refusal(chart))


def test_only_a_table_takes_row_rules() -> None:
    chart = {
        "type": "bar",
        "style": {"row": {"conditional": {"a": [{"eq": 1, "background": "#fff"}]}}},
    }
    assert "row" in _compile_refusal(chart)
