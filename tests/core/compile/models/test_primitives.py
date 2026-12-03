"""A stroke's `dasharray` is held to the list render reads, so `dct validate` and render agree on it."""

import pytest
from pydantic import ValidationError

from dbt_charts.core.compile.compiler import compile
from dbt_charts.core.compile.models.primitives import (
    FontColorStrokeStyle,
    StrokeStyle,
)


@pytest.mark.parametrize(
    "dasharray", ["6 4", "6,4", " 6, 4 ,2 ", ".5 1e2 1_0", "6\t4", ""]
)
def test_a_dash_list_render_reads_is_accepted(dasharray: str) -> None:
    assert StrokeStyle.model_validate({"dasharray": dasharray}).dasharray == dasharray


@pytest.mark.parametrize("dasharray", ["5;4", "a b", "6 x"])
def test_a_dash_list_render_refuses_is_refused_naming_the_accepted_form(
    dasharray: str,
) -> None:
    with pytest.raises(
        ValidationError, match="dasharray must be numbers such as '6 3'"
    ):
        StrokeStyle.model_validate({"dasharray": dasharray})


def test_a_conditional_rules_stroke_dasharray_is_held_to_the_same_list() -> None:
    result = compile(
        "queries:\n  q:\n    columns: [m, v]\n    values: [[a, 1]]\n"
        "charts:\n  c:\n    type: line\n    query: q\n    x: m\n    y: v\n"
        "    style:\n      conditional:\n        v:\n          - lt: 5\n"
        "            marks:\n              line:\n                stroke:\n"
        "                  dasharray: 'a b'\nrows: [c]\n"
    )
    assert not result.success
    assert "dasharray must be numbers such as '6 3'" in result.errors[0].message


@pytest.mark.parametrize("stroke", [StrokeStyle, FontColorStrokeStyle])
def test_every_stroke_slot_refuses_an_unreadable_dash_list(
    stroke: type[StrokeStyle],
) -> None:
    with pytest.raises(
        ValidationError, match="dasharray must be numbers such as '6 3'"
    ):
        stroke.model_validate({"dasharray": "solid"})
