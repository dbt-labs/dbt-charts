"""The board grammar the engine owns: its JSON Schema, its Markdown reference and the facts hosts read off it."""

from __future__ import annotations

import functools
import json
from typing import Literal, TypedDict

from dbt_charts import _engine
from dbt_charts.core.schema_catalog import (
    JsonObject as JsonObject,
    JsonValue as JsonValue,
)

Facet = Literal["channel", "display_text", "markdown", "url"]
BoardRole = Literal["content", "extends"]


class BoardGrammar(TypedDict):
    top_level_keys: list[str]
    chart_types: list[str]
    chart_models: dict[str, str]
    variable_input_types: list[str]
    facet_keys: dict[str, list[str]]
    board_keys_by_role: dict[str, list[str]]
    rules: dict[str, list[str]]


@functools.cache
def board_json_schema() -> JsonObject:
    """The JSON Schema 2020-12 of a board file."""
    return json.loads(_engine.board_json_schema())


@functools.cache
def board_design_schema() -> JsonObject:
    """`board_json_schema` with the `x-dbt-*` annotations: each field's facet and each model's shorthand arm."""
    return json.loads(_engine.board_design_schema())


@functools.cache
def board_reference() -> str:
    """The Markdown reference of every model a board reaches: one section per model, a table of its fields."""
    return _engine.board_reference()


@functools.cache
def board_grammar() -> BoardGrammar:
    grammar: BoardGrammar = json.loads(_engine.board_grammar())
    return grammar


@functools.cache
def keys_with(facet: Facet) -> frozenset[str]:
    """Field names carrying *facet* anywhere in the grammar.

    Names, not paths: the consumers walk raw YAML of unknown depth and match
    keys by name, so ``text`` on a tab is the same fact as ``text`` on a board.
    """
    return _declared(facet, board_grammar()["facet_keys"][facet])


@functools.cache
def board_keys_with(role: BoardRole) -> frozenset[str]:
    """A board's own top-level field names with *role*.

    These callers classify a board's top-level mapping, where a name that only
    exists deeper in the graph (a chart's ``title``) would misfire.
    """
    return _declared(role, board_grammar()["board_keys_by_role"][role])


def _declared(name: str, keys: list[str]) -> frozenset[str]:
    """Reject a facet or role no field declares: an empty set disables the gate reading it."""
    if not keys:
        raise ValueError(
            f"{name} is declared on no field: a gate reading it would "
            "classify everything the same way."
        )
    return frozenset(keys)
