"""A bar chart's conditional rules live at ``style.conditional``.

Each rule is one predicate plus a bar chart style restricted to the fields a rule may set:
``marks.bar.{color, opacity, border}`` and
``marks.text.font.{color, weight}``. Rules evaluate in order, every matching rule
applies its keys, the later match wins per key, and ``default`` applies only when
nothing else matched. They bind the base layer, one bar (or stack segment) at a time.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from dbt_charts._engine import CompileError

from .._run import planned
from ._engine_render import one_chart_board, render_chart_result, render_chart_svg

RED = "#c62828"
GREEN = "#2e7d32"
BLUE = "#1565c0"

_ROWS: list[dict[str, Any]] = [
    {"region": "North", "profit": 40, "margin": 0.4, "tier": "gold"},
    {"region": "South", "profit": -25, "margin": -0.2, "tier": "tin"},
    {"region": "East", "profit": 10, "margin": 0.1, "tier": "tin"},
]


def _svg(conditional: dict[str, Any], data: list[dict[str, Any]], **kw: Any) -> str:
    return render_chart_svg(_authored(conditional, **kw), data, width=600)


def _authored(conditional: dict[str, Any], **kw: Any) -> dict[str, Any]:
    style = kw.pop("style", {})
    return {
        "type": "bar",
        "x": kw.pop("x", "region"),
        "y": kw.pop("y", "profit"),
        "style": {"conditional": conditional, **style},
        **kw,
    }


def _refusal(chart: dict[str, Any], data: list[dict[str, Any]]) -> str:
    """The text the engine refuses `chart` with, at compile or at render."""
    try:
        result = render_chart_result(chart, data, width=600)
    except CompileError as refusal:
        return str(refusal)
    errors = [*result.chart_errors, *filter(None, [result.board_error])]
    assert errors, "neither the compile nor the render raised anything"
    return " ".join(error.message for error in errors)


def _compile_refusal(conditional: dict[str, Any]) -> str:
    with pytest.raises(CompileError) as raised:
        planned(one_chart_board(_authored(conditional), _ROWS))
    return str(raised.value)


def _bars(color: str) -> dict[str, Any]:
    return {"marks": {"bar": {"color": color}}}


def test_a_negative_bar_takes_the_rule_color_with_no_color_channel() -> None:
    svg = _svg({"profit": [{"lt": 0, **_bars(RED)}]}, _ROWS)
    assert svg.count(RED) == 1


def test_default_does_not_fire_beside_a_match() -> None:
    svg = _svg(
        {"profit": [{"lt": 0, **_bars(RED)}, {"default": True, **_bars(BLUE)}]},
        _ROWS,
    )
    assert svg.count(RED) == 1
    assert svg.count(BLUE) == 2


def test_overlapping_rules_apply_together_and_the_later_wins_per_key() -> None:
    svg = _svg(
        {
            "profit": [
                {"gt": 0, "marks": {"bar": {"color": RED, "opacity": 0.5}}},
                {"gt": 20, **_bars(GREEN)},
            ]
        },
        _ROWS,
    )
    assert svg.count(GREEN) == 1
    assert svg.count(RED) == 1
    assert svg.count('fill-opacity="0.5"') == 2


def test_a_rule_on_another_column_tests_that_columns_value() -> None:
    svg = _svg({"tier": [{"eq": "gold", **_bars(GREEN)}]}, _ROWS)
    assert svg.count(GREEN) == 1


def test_a_rule_on_two_columns_for_different_properties_coexists() -> None:
    svg = _svg(
        {
            "profit": [{"lt": 0, **_bars(RED)}],
            "tier": [{"eq": "gold", "marks": {"bar": {"opacity": 0.4}}}],
        },
        _ROWS,
    )
    assert svg.count(RED) == 1
    assert svg.count('fill-opacity="0.4"') == 1


def test_a_stacked_segment_is_tested_against_its_own_row() -> None:
    rows = [
        {"month": "Jan", "kind": "a", "amount": 5},
        {"month": "Jan", "kind": "b", "amount": -3},
        {"month": "Feb", "kind": "a", "amount": 7},
        {"month": "Feb", "kind": "b", "amount": 2},
    ]
    svg = _svg(
        {"amount": [{"lt": 0, **_bars(RED)}]},
        rows,
        x="month",
        y="amount",
        color="kind",
        style={"stack": "zero"},
    )
    assert svg.count(RED) == 1


def test_a_horizontal_bar_takes_the_rule_color() -> None:
    svg = _svg(
        {"profit": [{"lt": 0, **_bars(RED)}]},
        _ROWS,
        style={"orientation": "horizontal"},
    )
    assert svg.count(RED) == 1


def test_a_rule_font_color_paints_that_bars_value_label() -> None:
    svg = _svg(
        {
            "profit": [
                {
                    "lt": 0,
                    "marks": {"text": {"font": {"color": RED, "weight": "700"}}},
                }
            ]
        },
        _ROWS,
        style={"marks": {"bar": {"labels": {"visible": True}}}},
    )
    labels = re.findall(r"<text[^>]*>", svg)
    assert sum(RED in tag and 'font-weight="700"' in tag for tag in labels) == 1


def test_an_unknown_column_is_refused_by_name() -> None:
    message = _refusal(_authored({"nope": [{"eq": 1, **_bars(RED)}]}), _ROWS)
    assert re.search("nope.*not in the query result", message)


def test_two_columns_patching_the_same_property_are_refused_naming_both() -> None:
    chart = _authored(
        {
            "profit": [{"lt": 0, **_bars(RED)}],
            "tier": [{"eq": "gold", **_bars(GREEN)}],
        }
    )
    assert re.search(r"profit.*tier.*marks\.bar\.color", _refusal(chart, _ROWS))


_WIDE_ROWS: list[dict[str, Any]] = [
    {"region": "North", "q1": 40, "q2": 30, "tier": "gold"},
    {"region": "South", "q1": -25, "q2": 15, "tier": "tin"},
]


def test_a_plotted_and_an_unplotted_column_may_not_set_one_property() -> None:
    rules = {"q1": [{"lt": 0, **_bars(RED)}], "tier": [{"eq": "gold", **_bars(GREEN)}]}
    chart = _authored(rules, y=["q1", "q2"])
    assert re.search(r"q1.*tier.*marks\.bar\.color", _refusal(chart, _WIDE_ROWS))


@pytest.mark.parametrize(
    "body",
    [
        {"orientation": "horizontal"},
        {"marks": {"bar": {"band_width": 0.5}}},
        {"marks": {"bar": {"labels": {"visible": True}}}},
        {"marks": {"text": {"font": {"size": 12}}}},
    ],
    ids=["orientation", "band-width", "labels", "font-size"],
)
def test_a_style_that_cannot_vary_per_row_is_refused(body: dict[str, Any]) -> None:
    assert "Unknown field" in _compile_refusal({"profit": [{"lt": 0, **body}]})


def test_a_rule_with_no_style_is_refused() -> None:
    assert "at least one style to apply" in _compile_refusal({"profit": [{"lt": 0}]})
