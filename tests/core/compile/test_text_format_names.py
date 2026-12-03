"""``email`` / ``url`` cannot be redefined and are rejected in chart slots."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.compiler import compile as compile_board
from dbt_charts.core.compile.schema.introspection import introspect
from dbt_charts.core.compile.schema.renderers.json_schema import render_yaml_schema
from dbt_charts.core.compile.validate.formats import _CHART_PAINTED_PARENTS
from dbt_charts.core.text.predefined_formats import PREDEFINED_TEXT_NAMES

from .._text_format_board import ROWS, text_format_board


def test_style_formats_cannot_redefine_a_text_name() -> None:
    board = text_format_board(ROWS, style="style:\n  formats:\n    email: '.2f'\n")
    result = compile_board(board)
    assert not result.success
    assert result.errors[0].code == "ERR-FORMAT-TEXT-REDEFINED"


def test_text_name_in_a_chart_slot_is_rejected() -> None:
    chart = (
        "    type: bar\n    x: name\n    y: n\n    style:\n"
        "      axis_y:\n        labels:\n          format: email\n"
    )
    rows = "      - {name: a, n: 1}\n"
    result = compile_board(text_format_board(rows, chart, formats="      n: integer\n"))
    assert not result.success
    assert result.errors[0].code == "ERR-FORMAT-TEXT-IN-CHART-SLOT"


def test_text_name_in_a_tooltip_entry_compiles() -> None:
    chart = (
        "    type: bar\n    x: name\n    y: n\n    tooltip:\n"
        "      - column: site\n        format: url\n"
    )
    rows = "      - {name: a, n: 1, site: 'https://a.io'}\n"
    result = compile_board(text_format_board(rows, chart, formats="      n: integer\n"))
    assert result.success, result.errors


def _format_names(format_schema: dict[str, Any]) -> set[str]:
    return {n for arm in format_schema.get("anyOf", []) for n in arm.get("enum", [])}


def _format_slots(schema: dict[str, Any]) -> dict[str, bool]:
    """Map each reachable `format` slot (property path, tagged with whether it sits
    under a number or date field) to whether its enum offers the text names."""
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
                        number_time or name in _CHART_PAINTED_PARENTS,
                    )
            for key, child in node.items():
                # allOf holds cross-field constraints, whose `format` is a
                # condition, not a slot; $defs is reached only through $ref.
                if key not in {"properties", "allOf", "$defs"}:
                    walk(child, path, number_time)

    walk(schema, "", False)
    return slots


def test_schema_offers_text_format_names_only_outside_number_and_date_slots() -> None:
    slots = _format_slots(render_yaml_schema(introspect()))
    assert {k.endswith(":True") for k in slots} == {True, False}
    for key, offers in slots.items():
        assert offers == key.endswith(":False"), key
