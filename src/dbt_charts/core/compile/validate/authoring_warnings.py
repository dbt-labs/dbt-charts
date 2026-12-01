"""Compile-time authoring-style warnings for verbose YAML."""

from __future__ import annotations

from typing import Any, TypeAlias

import yaml

from dbt_charts.core.compile.models.primitives import LanguageCode
from dbt_charts.core.compile.restated import restated_diagnostic
from dbt_charts.core.diagnostics import (
    WARN_HEADING_MARGIN_REDEFINED,
    WARN_RESTATED_INFERRED,
    Diagnostic,
)
from dbt_charts.core.text.format_d3 import language_scope
from dbt_charts.core.utils import YAML_LOADER

# Query data: a values row's ``label`` column is a value, not a label.
_DATA_KEYS = frozenset({"queries", "query"})

# Precise recursive type for one `yaml.safe_load()` node — every shape PyYAML can
# produce, with no boundary `Any`. Public (no leading underscore): reused by
# compiler.py's cross-file reference resolution, which also walks raw parsed
# YAML. The rest of this module's raw-YAML walk predates this and stays
# untyped `Any`.
YamlScalar: TypeAlias = str | int | float | bool | None
YamlValue: TypeAlias = "YamlScalar | list[YamlValue] | dict[str, YamlValue]"


def detect_authoring_warnings(
    yaml_content: str, language: LanguageCode, inherited_source: str | None
) -> list[Diagnostic]:
    """Return non-fatal warnings for redundant authored YAML.

    ``language`` is the merged board's (meta.yml cascade included): the label a
    variable would print is humanized in it, and the redundancy check reads it
    there. ``inherited_source`` is the board's ``source:`` after the meta
    cascade: the default a nested ``source:`` or a query's must differ from.
    """
    raw = yaml.load(yaml_content, Loader=YAML_LOADER)
    if not isinstance(raw, dict):
        return []

    warnings: list[Diagnostic] = []
    with language_scope(language):
        _walk_board_like_mapping(raw, [], warnings, inherited_source)
    _walk_heading_margins(raw, [], warnings)
    return warnings


_HEADING_MARGIN_MEANING = {
    "margin_top": "it sets the space above H1 and H2 only; H3 to H6 take the paragraph gap.",
    "margin_bottom": (
        "it sets the space below H2 to H6 only; H1 takes the paragraph gap, and "
        "board and section titles take their gap below from style.text.paragraph."
    ),
}


def heading_margin_diagnostic(
    key: str, path: str, source: str | None = None
) -> Diagnostic:
    """WARN-HEADING-MARGIN-REDEFINED for an authored ``style.text.heading`` *key*.

    *source* names the meta.yml or ``extends:`` file that authored it, when it is
    not the board itself.
    """
    message = WARN_HEADING_MARGIN_REDEFINED.message_template.format(
        key=key, meaning=_HEADING_MARGIN_MEANING[key]
    )
    return Diagnostic.from_code(
        WARN_HEADING_MARGIN_REDEFINED,
        path=path if source is None else None,
        message=message if source is None else f"{source}: {message}",
        fix=WARN_HEADING_MARGIN_REDEFINED.fix_template,
        fields={"key": key, "meaning": _HEADING_MARGIN_MEANING[key]},
    )


def _walk_heading_margins(
    node: YamlValue, path: list[str], warnings: list[Diagnostic]
) -> None:
    """Flag an authored ``style.text.heading`` margin, whose meaning moved in place.

    Query data is skipped; any board's own ``style`` block is checked, nested
    boards included.
    """
    if isinstance(node, list):
        for index, item in enumerate(node):
            _walk_heading_margins(item, [*path, str(index)], warnings)
        return
    if not isinstance(node, dict):
        return
    for key, value in node.items():
        if key in _DATA_KEYS:
            continue
        child_path = [*path, str(key)]
        if path[-3:] == ["style", "text", "heading"] and key in _HEADING_MARGIN_MEANING:
            warnings.append(heading_margin_diagnostic(key, ".".join(child_path)))
        _walk_heading_margins(value, child_path, warnings)


def _walk_board_like_mapping(
    node: Any,
    path: list[str],
    warnings: list[Diagnostic],
    inherited_source: str | None,
) -> None:
    if not isinstance(node, dict):
        return

    source = node.get("source")
    if isinstance(source, str) and source == inherited_source and path:
        warnings.append(
            restated_diagnostic(
                WARN_RESTATED_INFERRED,
                ".".join([*path, "source"]),
                source,
                "the enclosing board's source",
                "inherited",
            )
        )
    in_force = source if isinstance(source, str) else inherited_source
    queries = node.get("queries")
    if isinstance(queries, dict):
        for query_name, query in queries.items():
            query_source = query.get("source") if isinstance(query, dict) else None
            if isinstance(query_source, str) and query_source == in_force:
                warnings.append(
                    restated_diagnostic(
                        WARN_RESTATED_INFERRED,
                        ".".join([*path, "queries", str(query_name), "source"]),
                        query_source,
                        "the enclosing board's source",
                        "inherited",
                    )
                )
    for key in ("rows", "cols"):
        value = node.get(key)
        if isinstance(value, list):
            for index, item in enumerate(value):
                _walk_layout_item(item, [*path, key, str(index)], warnings, in_force)

    grid = node.get("grid")
    if isinstance(grid, dict):
        items = grid.get("items")
        if isinstance(items, list):
            for index, item in enumerate(items):
                _walk_layout_item(
                    item,
                    [*path, "grid", "items", str(index)],
                    warnings,
                    in_force,
                )

    tabs = node.get("tabs")
    if isinstance(tabs, dict):
        for label, item in tabs.items():
            _walk_layout_item(
                item,
                [*path, "tabs", label],
                warnings,
                in_force,
            )


def _walk_layout_item(
    item: Any,
    path: list[str],
    warnings: list[Diagnostic],
    inherited_source: str | None,
) -> None:
    if isinstance(item, dict):
        _walk_board_like_mapping(item, path, warnings, inherited_source)
    elif isinstance(item, list):
        for index, child in enumerate(item):
            _walk_layout_item(child, [*path, str(index)], warnings, inherited_source)
