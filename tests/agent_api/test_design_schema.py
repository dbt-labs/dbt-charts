"""The grammar's fields as the Design verb reads them, off the engine's annotated schema."""

from __future__ import annotations

import pytest

from dbt_charts.agent_api import design_schema as grammar
from dbt_charts.core.board_grammar import board_grammar


def _field(model: str, name: str) -> grammar.Field:
    return next(f for f in grammar.model_fields(model) if f.name == name)


def test_every_chart_tag_selects_a_model_the_schema_defines() -> None:
    chart_models = board_grammar()["chart_models"]
    assert set(chart_models) == set(board_grammar()["chart_types"])
    assert all(grammar.is_model(model) for model in chart_models.values())
    assert grammar.chart_model("histogram") == grammar.chart_model("bar") == "BarChart"


def test_a_union_lists_its_arms_and_leaves_a_models_own_shorthand_out() -> None:
    y = _field("BarChart", "y")
    assert y.arms == ("str", "list[str]")
    assert y.container is None
    # `border: "1px solid red"` is the model written short, not a second shape.
    border = _field("Style", "border")
    assert border.arms == border.models == ("BorderStyle",)


def test_a_closed_arm_carries_its_values_beside_the_scalar_arms() -> None:
    zero = _field("ScaleContinuousStyle", "zero")
    assert zero.arms == ("one of: auto", "bool")
    assert zero.enum_values == ("auto",)


def test_facets_and_bounds_come_off_the_field() -> None:
    assert _field("BarChart", "y").facets == ("channel",)
    assert _field("BarChart", "x").facets == ("channel",)
    assert _field("SparkBarChart", "y").facets == ("channel",)
    assert "color" in _field("Style", "background").facets
    assert _field("BarChart", "height").bounds == {"gt": 0}


def test_a_default_reads_as_a_human_writes_it() -> None:
    assert _field("Variable", "input").default_repr == '"auto"'
    assert _field("Board", "card_gap").default_repr == "false"


def test_the_theme_shorthand_is_a_key_that_extends() -> None:
    assert grammar.keys_that_extend("Board") == ("extends", "theme")


def test_a_group_the_panel_cannot_create_one_key_at_a_time_is_not_empty_valid() -> None:
    assert grammar.empty_is_valid("Style")
    assert not grammar.empty_is_valid("BoardDetails")
    assert not grammar.empty_is_valid("MultiplesConfig")


def test_the_schema_judges_a_document_by_the_rules_it_states() -> None:
    assert grammar.accepts("BarChart", {"type": "bar", "support_table": ["x"]})
    assert not grammar.accepts(
        "BarChart", {"type": "histogram", "support_table": ["x"]}
    )
    assert grammar.refusal(grammar.ROOT_MODEL, {"title": "T", "rows": []}) is None
    assert "card_gap" in (
        grammar.refusal(grammar.ROOT_MODEL, {"title": "T", "card_gap": "x"}) or ""
    )


@pytest.mark.parametrize("model", grammar.model_names())
def test_every_model_reads(model: str) -> None:
    for field in grammar.model_fields(model):
        assert field.name
        assert field.container in (None, "list", "dict")
