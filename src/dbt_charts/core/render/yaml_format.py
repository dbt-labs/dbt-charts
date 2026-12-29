"""YAML render output format: the board as re-compilable board YAML.

The engine writes the board as a document (`_engine.Format.Yaml`); this reads that tree and lays it out as board YAML whose
queries are inline `values` rows, so the output can be fed back to the compiler and rendered without a warehouse. The host's
part is only the spelling of the YAML.
"""

from __future__ import annotations

import json
from typing import Any

import yaml

from dbt_charts.core.render.rows_cap import kept_rows_phrase

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document, read by key


def _board_to_yaml_dict(
    board: Json,
    truncation_notes: list[str],
    declared: set[str],
    declared_queries: set[str],
) -> Json:
    """The board YAML of one board of the document.

    A chart placed more than once is declared where it is first placed and only named
    after: every board of a file shares one set of chart names, and of query names.

    Row-cap truncations can't live inside the document (an extra query key
    would break the round-trip re-compile contract), so they're reported as
    note strings appended to ``truncation_notes`` and emitted as comments.
    """
    result: Json = {}

    if board.get("title"):
        result["title"] = board["title"]

    queries: Json = {}
    charts: Json = {}
    layout_refs: list[Any] = []

    for item in board["items"]:
        if item["type"] == "board":
            nested = _board_to_yaml_dict(
                item["board"], truncation_notes, declared, declared_queries
            )
            # The document carries no prose and nothing `visible:` hid, so a board of
            # only those is empty here, and the compiler refuses an empty board.
            if nested:
                layout_refs.append(nested)
            continue
        chart_id = item["id"]
        if chart_id in declared:
            layout_refs.append(chart_id)
            continue
        declared.add(chart_id)
        # A chart that failed carries its error and no chart. Emit it as a callout so the
        # diagnostic survives into the document and the round-trip still re-compiles: a
        # callout takes no `query`, which is what the failed chart no longer has.
        if "error" in item:
            error = item["error"]
            charts[chart_id] = {
                "type": "callout",
                "message": f"{error['code']}: {error['message']}",
                "style": {"tone": "negative"},
            }
        else:
            chart = item["chart"]
            charts[chart_id] = chart
            if "query" in chart and chart["query"] not in declared_queries:
                declared_queries.add(chart["query"])
                queries[chart["query"]] = {"type": "values", "rows": item["data"]}
                if "rows_truncated" in item:
                    truncation_notes.append(
                        f"query {chart['query']} shows "
                        f"{kept_rows_phrase(item['rows_truncated'])}"
                    )
        layout_refs.append(chart_id)

    if queries:
        result["queries"] = queries
    if charts:
        result["charts"] = charts
    if layout_refs:
        result["rows"] = layout_refs
    return result


def _variable_yaml(shown: Json, queries: Json) -> Json:
    """A variable as the board declares it: its options as authored, a query's rows declared beside the
    board's own queries, and its input only where the options or the default do not already say it (a
    restated input is a warning)."""
    variable: Json = {}
    if "options" in shown:
        variable["options"] = shown["options"]
        if "options_rows" in shown:
            name = variable["options"]["query"].removeprefix("queries.")
            queries[name] = {"type": "values", "rows": shown["options_rows"]}
    elif not isinstance(shown.get("default"), bool):
        variable["input"] = shown["input"]
    if "default" in shown:
        variable["default"] = shown["default"]
    return variable


def board_yaml(document: str) -> str:
    """The engine's board document as valid board YAML, each row-cap truncation declared in a
    comment header so the output is explicitly partial, never silently so."""
    tree = json.loads(document)
    truncation_notes: list[str] = []
    yaml_dict = _board_to_yaml_dict(tree, truncation_notes, set(), set())
    declared: Json = tree.get(
        "variables", {}
    )  # type-state: silent_fallback — the document omits an empty variables block
    queries = yaml_dict.setdefault("queries", {})
    variables = {
        name: _variable_yaml(shown, queries) for name, shown in declared.items()
    }
    if not queries:
        del yaml_dict["queries"]
    if variables:
        yaml_dict["variables"] = variables
    body = yaml.safe_dump(
        yaml_dict, default_flow_style=False, sort_keys=False, allow_unicode=True
    )
    header = "".join(f"# rows truncated: {note}\n" for note in truncation_notes)
    return header + body
