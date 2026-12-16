"""``email`` / ``url`` cannot be redefined and are rejected in chart slots."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts._engine import CompileError
from dbt_charts.core.board_grammar import board_json_schema
from dbt_charts.core.text.predefined_formats import PREDEFINED_TEXT_NAMES

from ..._run import planned
from .._text_format_board import ROWS, text_format_board

_CHART_PAINTED_PARENTS = frozenset(
    {
        "axis",
        "axis_x",
        "axis_y",
        "axis_band",
        "axis_quantitative",
        "mirror",
        "labels",
        "total_label",
        "total",
        "tooltip",
        "support_table",
    }
)


def _refusal_codes(board: str) -> list[str]:
    with pytest.raises(CompileError) as raised:
        planned(board)
    return [d["code"] for d in raised.value.diagnostics]


def test_style_formats_cannot_redefine_a_text_name() -> None:
    board = text_format_board(ROWS, style="style:\n  formats:\n    email: '.2f'\n")
    assert _refusal_codes(board)[0] == "ERR-FORMAT-TEXT-REDEFINED"


def test_text_name_in_a_chart_slot_is_rejected() -> None:
    chart = (
        "    type: bar\n    x: name\n    y: n\n    style:\n"
        "      axis_y:\n        labels:\n          format: email\n"
    )
    rows = "      - {name: a, n: 1}\n"
    board = text_format_board(rows, chart, formats="      n: integer\n")
    assert _refusal_codes(board)[0] == "ERR-FORMAT-TEXT-IN-CHART-SLOT"


def test_text_name_in_a_tooltip_entry_compiles() -> None:
    chart = (
        "    type: bar\n    x: name\n    y: n\n    tooltip:\n"
        "      - column: site\n        format: url\n"
    )
    rows = "      - {name: a, n: 1, site: 'https://a.io'}\n"
    planned(text_format_board(rows, chart, formats="      n: integer\n"))


def _format_names(format_schema: dict[str, Any]) -> set[str]:
    return {n for arm in format_schema.get("anyOf", []) for n in arm.get("enum", [])}


def _format_slots(schema: dict[str, Any]) -> dict[str, bool]:
    """Map each reachable `format` slot (property path, tagged with whether it sits
    under a number or date field) to whether its enum offers the text names. A
    column's tooltip entry formats any query column, so it offers them."""
    slots: dict[str, bool] = {}
    seen: set[tuple[str, bool]] = set()

    def walk(node: Any, path: str, number_time: bool) -> None:
        if isinstance(node, list):
            for item in node:
                walk(item, path, number_time)
        elif isinstance(node, dict):
            ref = node.get("$ref")
            if ref is not None:
                if (ref, number_time) not in seen:
                    seen.add((ref, number_time))
                    target = schema if ref == "#" else schema["$defs"][ref[8:]]
                    walk(target, path, number_time)
                return
            for name, child in node.get("properties", {}).items():
                if name == "format":
                    names = _format_names(child)
                    if names:  # the timestamp's strftime `format` has no names
                        slots[f"{path}.format:{number_time}"] = (
                            names >= PREDEFINED_TEXT_NAMES
                        )
                else:
                    walk(
                        child,
                        f"{path}.{name}",
                        not (name == "tooltip" and path.endswith(".columns"))
                        and (number_time or name in _CHART_PAINTED_PARENTS),
                    )
            for key, child in node.items():
                # allOf holds cross-field constraints, whose `format` is a
                # condition, not a slot; $defs is reached only through $ref.
                if key not in {"properties", "allOf", "$defs"}:
                    walk(child, path, number_time)

    walk(schema, "", False)
    return slots


def test_schema_offers_text_format_names_only_outside_number_and_date_slots() -> None:
    slots = _format_slots(board_json_schema())
    assert {k.endswith(":True") for k in slots} == {True, False}
    for key, offers in slots.items():
        assert offers == key.endswith(":False"), key
